use std::{
    env,
    fs::{self, DirBuilder, File, Metadata, OpenOptions},
    io,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

fn xdg_path(
    xdg_home: Option<&Path>,
    home: Option<&Path>,
    default_subdirectory: &str,
) -> Option<PathBuf> {
    xdg_home
        .filter(|path| path.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| {
            home.filter(|path| path.is_absolute())
                .map(|path| path.join(default_subdirectory))
        })
}

fn resolve_config(xdg_home: Option<&Path>, home: Option<&Path>) -> io::Result<PathBuf> {
    xdg_path(xdg_home, home, ".config")
        .map(|directory| directory.join("correcte/config.toml"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no absolute XDG_CONFIG_HOME or HOME",
            )
        })
}

pub(crate) fn config_file() -> io::Result<PathBuf> {
    resolve_config(
        env::var_os("XDG_CONFIG_HOME").as_deref().map(Path::new),
        env::var_os("HOME").as_deref().map(Path::new),
    )
}

fn resolve_models(xdg_home: Option<&Path>, home: Option<&Path>) -> io::Result<PathBuf> {
    xdg_path(xdg_home, home, ".local/share")
        .map(|directory| directory.join("correcte/models"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no absolute XDG_DATA_HOME or HOME"))
}

pub(crate) fn model_directory() -> io::Result<PathBuf> {
    resolve_models(
        env::var_os("XDG_DATA_HOME").as_deref().map(Path::new),
        env::var_os("HOME").as_deref().map(Path::new),
    )
}

fn resolve_logs(xdg_home: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    xdg_path(xdg_home, home, ".local/state").map(|directory| directory.join("correcte/logs"))
}

pub(crate) fn log_directory() -> Option<PathBuf> {
    resolve_logs(
        env::var_os("XDG_STATE_HOME").as_deref().map(Path::new),
        env::home_dir().as_deref(),
    )
}

pub(crate) fn prompt_cache_directory() -> Option<PathBuf> {
    xdg_path(
        env::var_os("XDG_CACHE_HOME").as_deref().map(Path::new),
        env::var_os("HOME").as_deref().map(Path::new),
        ".cache",
    )
    .map(|directory| directory.join("correcte"))
}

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

fn private_cache_file(file: &File) -> io::Result<()> {
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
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
    if private {
        private_cache_file(&file)?;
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

pub(crate) fn engine_executable() -> io::Result<PathBuf> {
    Ok(PathBuf::from(
        option_env!("CORRECTE_PACKAGED_LLAMA_SERVER").unwrap_or("llama-server"),
    ))
}

#[cfg(test)]
#[path = "../../../tests/unit/platform/paths_linux.rs"]
mod tests;
