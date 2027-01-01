use std::{
    fs::{self, DirBuilder, File, Metadata, OpenOptions},
    io,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Component, Path},
    time::{Duration, UNIX_EPOCH},
};

pub(crate) struct CacheDirectoryGuard;

pub(crate) fn create_private_cache_directory(path: &Path) -> io::Result<CacheDirectoryGuard> {
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let ancestors: Vec<_> = parent.ancestors().collect();
    for ancestor in ancestors.into_iter().rev() {
        let metadata = match fs::symlink_metadata(ancestor) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match DirBuilder::new().mode(0o700).create(ancestor) {
                    Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                        return Err(error);
                    }
                    _ => {}
                }
                fs::symlink_metadata(ancestor)?
            }
            result => result?,
        };
        let user = nix::unistd::geteuid().as_raw();
        if !metadata.is_dir()
            || !matches!(metadata.uid(), 0) && metadata.uid() != user
            || metadata.mode() & 0o022 != 0 && metadata.mode() & 0o1000 == 0
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => (),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
        Err(error) => return Err(error),
    }
    private_cache_directory(path)?;
    Ok(CacheDirectoryGuard)
}

pub(crate) fn private_cache_directory(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    private_cache_permissions(&metadata)
}

fn private_cache_permissions(metadata: &Metadata) -> io::Result<()> {
    if metadata.uid() != nix::unistd::geteuid().as_raw() || metadata.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub(crate) fn open_cache_file(path: &Path, private: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.nlink() != 1
        || metadata.uid() != nix::unistd::geteuid().as_raw()
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if private && metadata.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

pub(crate) fn prompt_cache_file_identity(path: &Path) -> Option<Vec<u8>> {
    use nix::sys::statfs::{
        BTRFS_SUPER_MAGIC, EXT4_SUPER_MAGIC, F2FS_SUPER_MAGIC, OVERLAYFS_SUPER_MAGIC, TMPFS_MAGIC,
        XFS_SUPER_MAGIC, fstatfs,
    };
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.ino() == 0 || metadata.ctime() == 0 {
        return None;
    }
    // A cached inode timestamp can lag wall time by a kernel tick.
    let change_time = UNIX_EPOCH.checked_add(Duration::new(
        metadata.ctime().try_into().ok()?,
        metadata.ctime_nsec().try_into().ok()?,
    ))?;
    if change_time.elapsed().ok()? < Duration::from_millis(100) {
        return None;
    }
    if ![
        BTRFS_SUPER_MAGIC,
        EXT4_SUPER_MAGIC,
        F2FS_SUPER_MAGIC,
        OVERLAYFS_SUPER_MAGIC,
        TMPFS_MAGIC,
        XFS_SUPER_MAGIC,
    ]
    .contains(&fstatfs(&file).ok()?.filesystem_type())
    {
        return None;
    }
    Some(
        [
            metadata.dev().to_le_bytes(),
            metadata.ino().to_le_bytes(),
            metadata.len().to_le_bytes(),
            metadata.mtime().to_le_bytes(),
            metadata.mtime_nsec().to_le_bytes(),
            metadata.ctime().to_le_bytes(),
            metadata.ctime_nsec().to_le_bytes(),
        ]
        .concat(),
    )
}

pub(crate) fn publish_cache_directory(from: &Path, to: &Path) -> io::Result<()> {
    File::open(from)?.sync_all()?;
    let from_parent = File::open(from.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let to_parent = File::open(to.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    nix::fcntl::renameat2(
        &from_parent,
        from.file_name().ok_or(io::ErrorKind::InvalidInput)?,
        &to_parent,
        to.file_name().ok_or(io::ErrorKind::InvalidInput)?,
        nix::fcntl::RenameFlags::RENAME_NOREPLACE,
    )?;
    from_parent.sync_all()?;
    to_parent.sync_all()
}
