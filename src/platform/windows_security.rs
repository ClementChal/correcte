use std::{
    ffi::c_void,
    io,
    mem::{MaybeUninit, size_of},
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr::{NonNull, null_mut},
};

use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

pub(crate) fn security_descriptor(sddl: &str) -> io::Result<LocalAllocation> {
    let sddl: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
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

pub(crate) fn current_user_sid() -> io::Result<String> {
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
    // SAFETY: The first TOKEN_USER and its SID pointer were initialized in the successful query.
    unsafe { sid_string(buffer[0].assume_init_ref().User.Sid) }
}

/// The SID must remain valid for the duration of this call.
pub(crate) unsafe fn sid_string(sid: *mut c_void) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: The caller guarantees that sid is valid.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _allocation = LocalAllocation::new(text.cast())?;
    // SAFETY: The conversion provides a live, NUL-terminated UTF-16 string.
    unsafe {
        let length = (0..).take_while(|&i| *text.add(i) != 0).count();
        Ok(String::from_utf16_lossy(std::slice::from_raw_parts(
            text, length,
        )))
    }
}

pub(crate) struct LocalAllocation(NonNull<c_void>);

impl LocalAllocation {
    pub(crate) fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }

    pub(crate) fn new(pointer: *mut c_void) -> io::Result<Self> {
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
