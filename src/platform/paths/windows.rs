use std::{
    env,
    ffi::{OsString, c_void},
    fs::{self, File, OpenOptions},
    io,
    mem::size_of,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    ptr::null_mut,
    slice,
};

use windows_sys::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        Security::{
            ACCESS_ALLOWED_ACE,
            Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
            CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, GetAce, GetSecurityDescriptorControl,
            OBJECT_INHERIT_ACE, OWNER_SECURITY_INFORMATION, SE_DACL_PROTECTED, SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{
            CreateDirectoryW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO,
            FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_STANDARD_INFO, FileBasicInfo, FileIdInfo,
            FileStandardInfo, GetDriveTypeW, GetFileInformationByHandleEx,
            GetVolumeInformationByHandleW, MOVEFILE_WRITE_THROUGH, MoveFileExW, READ_CONTROL,
        },
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_LocalAppData, FOLDERID_RoamingAppData, KF_FLAG_DONT_VERIFY,
            SHGetKnownFolderPath,
        },
    },
    core::GUID,
};

fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    let mut path = null_mut();
    // SAFETY: SHGetKnownFolderPath allocates a terminated UTF-16 string with the COM allocator.
    let result =
        unsafe { SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut path) };
    let folder = if result < 0 {
        Err(io::Error::other(format!(
            "SHGetKnownFolderPath failed ({result:#x})"
        )))
    } else if path.is_null() {
        Err(io::Error::from(io::ErrorKind::NotFound))
    } else {
        // SAFETY: A successful call supplies readable UTF-16 up to its terminator.
        let wide = unsafe {
            let length = (0..).take_while(|&index| *path.add(index) != 0).count();
            slice::from_raw_parts(path, length)
        };
        Ok(PathBuf::from(OsString::from_wide(wide)))
    };
    // SAFETY: The returned allocation must be freed even on error. Null is accepted.
    unsafe { CoTaskMemFree(path.cast::<c_void>()) };
    folder
}

fn application_path(base: &Path, relative_path: &str) -> io::Result<PathBuf> {
    if !base.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Known Folder is not absolute",
        ));
    }
    Ok(base.join("Correcte").join(relative_path))
}

pub(crate) fn config_file() -> io::Result<PathBuf> {
    application_path(&known_folder(&FOLDERID_RoamingAppData)?, "config.toml")
}

pub(crate) fn model_directory() -> io::Result<PathBuf> {
    application_path(&known_folder(&FOLDERID_LocalAppData)?, "models")
}

pub(crate) fn log_directory() -> Option<PathBuf> {
    application_path(&known_folder(&FOLDERID_LocalAppData).ok()?, "logs").ok()
}

pub(crate) fn prompt_cache_directory() -> Option<PathBuf> {
    application_path(&known_folder(&FOLDERID_LocalAppData).ok()?, "cache").ok()
}

use crate::platform::windows_security::{
    LocalAllocation, current_user_sid, security_descriptor, sid_string,
};

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub(crate) struct CacheDirectoryGuard {
    _directories: Vec<File>,
}

pub(crate) fn create_private_cache_directory(path: &Path) -> io::Result<CacheDirectoryGuard> {
    use std::path::Component;

    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let ancestors: Vec<_> = parent.ancestors().collect();
    let mut directories = Vec::with_capacity(ancestors.len() + 1);
    // Keep every path component in place while the worker and its child use cache paths.
    for ancestor in ancestors.into_iter().rev() {
        let handle = match pin_cache_directory(ancestor) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match fs::create_dir(ancestor) {
                    Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                        return Err(error);
                    }
                    _ => {}
                }
                pin_cache_directory(ancestor)?
            }
            result => result?,
        };
        directories.push(handle);
    }
    let sid = current_user_sid()?;
    let descriptor = security_descriptor(&format!("O:{sid}D:P(A;OICI;FA;;;{sid})"))?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.as_ptr(),
        bInheritHandle: 0,
    };
    let wide = wide_path(path);
    // SAFETY: The path and security descriptor are valid for the duration of the call.
    if unsafe { CreateDirectoryW(wide.as_ptr(), &attributes) } == 0 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::AlreadyExists {
            return Err(error);
        }
    }
    let directory = pin_cache_directory(path)?;
    private_cache_permissions(&directory, true)?;
    directories.push(directory);
    Ok(CacheDirectoryGuard {
        _directories: directories,
    })
}

fn pin_cache_directory(path: &Path) -> io::Result<File> {
    let directory = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let metadata = directory.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(directory)
}

pub(crate) fn private_cache_directory(path: &Path) -> io::Result<()> {
    private_cache_permissions(&open_cache_path(path, true)?, false)
}

fn private_cache_file(file: &File) -> io::Result<()> {
    let mut info = FILE_STANDARD_INFO::default();
    // SAFETY: The handle is live and the buffer has the size required for FileStandardInfo.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStandardInfo,
            (&raw mut info).cast(),
            size_of::<FILE_STANDARD_INFO>() as u32,
        )
    } == 0
        || info.NumberOfLinks != 1
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    private_cache_permissions(file, false)
}

fn private_cache_permissions(file: &File, protected_root: bool) -> io::Result<()> {
    let mut owner = null_mut();
    let mut acl = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: The file handle is live and all supplied out-pointers are writable.
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let descriptor = LocalAllocation::new(descriptor)?;
    let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
    let mut ace = null_mut();
    let mut control = 0;
    let mut revision = 0;
    // SAFETY: The returned ACL stays live with the descriptor. GetAce supplies the ACE pointer.
    if owner.is_null()
        || acl.is_null()
        || unsafe { (*acl).AceCount != 1 || GetAce(acl, 0, &mut ace) == 0 }
        || ace.is_null()
        || (protected_root
            && unsafe {
                GetSecurityDescriptorControl(descriptor.as_ptr(), &mut control, &mut revision) == 0
                    || control & SE_DACL_PROTECTED == 0
            })
    {
        return Err(denied());
    }
    // SAFETY: Read the common header first and access the remaining ACE fields only for allow ACEs.
    let header = unsafe { &*ace.cast::<windows_sys::Win32::Security::ACE_HEADER>() };
    if header.AceType != 0
        || (protected_root
            && u32::from(header.AceFlags) != (CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE))
    {
        return Err(denied());
    }
    // SAFETY: This is a validated allow ACE held by the live security descriptor.
    let ace = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
    let sid = current_user_sid()?;
    // SAFETY: Both SIDs are from the live security descriptor.
    if ace.Mask != FILE_ALL_ACCESS
        || unsafe {
            sid_string(owner)? != sid
                || sid_string((&raw const ace.SidStart).cast_mut().cast())? != sid
        }
    {
        return Err(denied());
    }
    Ok(())
}

fn open_cache_path(path: &Path, directory: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let metadata = file.metadata()?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || if directory {
            !metadata.is_dir()
        } else {
            !metadata.is_file()
        }
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}

pub(crate) fn open_cache_file(path: &Path, _private: bool) -> io::Result<File> {
    let file = open_cache_path(path, false)?;
    private_cache_file(&file)?;
    Ok(file)
}

pub(crate) fn prompt_cache_file_identity(path: &Path) -> Option<Vec<u8>> {
    use std::path::{Component, Prefix};
    let canonical = path.canonicalize().ok()?;
    let Some(Component::Prefix(prefix)) = canonical.components().next() else {
        return None;
    };
    let Prefix::VerbatimDisk(letter) = prefix.kind() else {
        return None;
    };
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    const DRIVE_FIXED: u32 = 3;
    // SAFETY: root is a NUL-terminated drive root, for example C:\.
    if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
        return None;
    }
    let file = File::open(canonical).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() == 0 {
        return None;
    }
    let handle = file.as_raw_handle();
    let mut basic = FILE_BASIC_INFO::default();
    let mut id = FILE_ID_INFO::default();
    let mut filesystem = [0; 8];
    // SAFETY: Each output buffer is sized for its requested information class.
    if unsafe {
        GetVolumeInformationByHandleW(
            handle,
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            filesystem.as_mut_ptr(),
            filesystem.len() as u32,
        ) == 0
            || GetFileInformationByHandleEx(
                handle,
                FileBasicInfo,
                (&raw mut basic).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) == 0
            || GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                (&raw mut id).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            ) == 0
    } || !["NTFS", "ReFS"]
        .iter()
        .any(|name| filesystem.starts_with(&name.encode_utf16().chain([0]).collect::<Vec<_>>()))
        || basic.ChangeTime == 0
        || id.FileId.Identifier == [0; 16]
    {
        return None;
    }
    Some(
        [
            &id.VolumeSerialNumber.to_le_bytes()[..],
            &id.FileId.Identifier,
            &metadata.len().to_le_bytes(),
            &basic.CreationTime.to_le_bytes(),
            &basic.LastWriteTime.to_le_bytes(),
            &basic.ChangeTime.to_le_bytes(),
        ]
        .concat(),
    )
}

pub(crate) fn publish_cache_directory(from: &Path, to: &Path) -> io::Result<()> {
    let from = wide_path(from);
    let to = wide_path(to);
    // SAFETY: Both paths are NUL-terminated and remain live during the call.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn installed_engine(executable: &Path) -> PathBuf {
    executable.with_file_name("llama-server.exe")
}

pub(crate) fn engine_executable() -> io::Result<PathBuf> {
    let packaged = installed_engine(&env::current_exe()?);
    if cfg!(debug_assertions) && !packaged.is_file() {
        return Ok(PathBuf::from("llama-server.exe"));
    }
    Ok(packaged)
}

#[cfg(test)]
#[path = "../../../tests/unit/platform/paths_windows.rs"]
mod tests;
