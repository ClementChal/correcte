use std::{
    env,
    ffi::{OsString, c_void},
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
    slice,
};
use windows_sys::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_LocalAppData, FOLDERID_RoamingAppData, KF_FLAG_DONT_VERIFY,
            SHGetKnownFolderPath,
        },
    },
    core::GUID,
};

mod cache;
pub(crate) use cache::{
    CacheDirectoryGuard, create_private_cache_directory, open_cache_file, private_cache_directory,
    prompt_cache_file_identity, publish_cache_directory,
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
