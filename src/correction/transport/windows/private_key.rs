use std::{
    ffi::c_void,
    fs::File,
    io::{self, Write},
    mem::{MaybeUninit, size_of},
    os::windows::{
        ffi::OsStrExt,
        io::{FromRawHandle, OwnedHandle},
    },
    ptr::{NonNull, null_mut},
};

use tempfile::TempPath;
use windows_sys::Win32::{
    Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_TEMPORARY},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

pub(super) fn write(token: &str) -> io::Result<TempPath> {
    let descriptor = user_descriptor()?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0.as_ptr(),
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

fn user_descriptor() -> io::Result<LocalAllocation> {
    let sid = current_user_sid()?;
    // The DACL is protected from inheritance and has exactly one allow ACE.
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut descriptor = null_mut();
    // SAFETY: sddl is terminated and descriptor is a valid out parameter.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    LocalAllocation::new(descriptor)
}

fn current_user_sid() -> io::Result<String> {
    let mut token = null_mut();
    // SAFETY: GetCurrentProcess returns a valid pseudo-handle and token is writable.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: OpenProcessToken transferred ownership of the handle.
    let _token_owner = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut bytes = 0;
    // SAFETY: A null buffer of size zero queries the required allocation size.
    unsafe { GetTokenInformation(token, TokenUser, null_mut(), 0, &mut bytes) };
    if (bytes as usize) < size_of::<TOKEN_USER>() {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![
        MaybeUninit::<TOKEN_USER>::uninit();
        (bytes as usize).div_ceil(size_of::<TOKEN_USER>())
    ];
    // SAFETY: buffer is aligned and at least bytes long. The token handle is live.
    if unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut sid = null_mut();
    // SAFETY: The first TOKEN_USER and its SID pointer were initialized in the successful query.
    if unsafe { ConvertSidToStringSidW(buffer[0].assume_init_ref().User.Sid, &mut sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _sid_owner = LocalAllocation::new(sid.cast())?;
    // SAFETY: ConvertSidToStringSidW returns a null-terminated wide string in this allocation.
    let length = unsafe { (0..).take_while(|&index| *sid.add(index) != 0).count() };
    // SAFETY: length excludes the terminator and stays inside the still-live allocation.
    Ok(String::from_utf16_lossy(unsafe {
        std::slice::from_raw_parts(sid, length)
    }))
}

struct LocalAllocation(NonNull<c_void>);

impl LocalAllocation {
    fn new(pointer: *mut c_void) -> io::Result<Self> {
        NonNull::new(pointer)
            .map(Self)
            .ok_or_else(|| io::Error::other("missing security data"))
    }
}

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // SAFETY: This allocation was transferred from a security conversion API.
        unsafe { LocalFree(self.0.as_ptr()) };
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/correction/transport/private_key.rs"]
mod tests;
