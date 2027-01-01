use std::{
    fs::File,
    io::{self, Write},
    mem::size_of,
    os::windows::{ffi::OsStrExt, io::FromRawHandle},
    ptr::null_mut,
};

use tempfile::TempPath;
use windows_sys::Win32::{
    Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE},
    Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_TEMPORARY},
};

use crate::platform::windows_security::{current_user_sid, security_descriptor};

pub(super) fn write(token: &str) -> io::Result<TempPath> {
    let sid = current_user_sid()?;
    let descriptor = security_descriptor(&format!("D:P(A;;GA;;;{sid})"))?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.as_ptr(),
        bInheritHandle: 0,
    };
    let mut file = tempfile::Builder::new()
        .prefix("correcte-key-")
        .make(|path| {
            let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: path is terminated and attributes refers to a live security descriptor.
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    GENERIC_WRITE,
                    0,
                    &attributes,
                    CREATE_NEW,
                    FILE_ATTRIBUTE_TEMPORARY,
                    null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: CreateFileW transferred ownership of a valid file handle on success.
            Ok(unsafe { File::from_raw_handle(handle) })
        })?;
    writeln!(file, "{token}")?;
    Ok(file.into_temp_path())
}

#[cfg(test)]
#[path = "../../../../tests/unit/correction/transport/private_key.rs"]
mod tests;
