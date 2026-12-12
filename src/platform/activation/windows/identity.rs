use std::{
    env,
    ffi::{OsString, c_void},
    fs, io,
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, OwnedHandle},
    },
    path::PathBuf,
    ptr::null_mut,
    slice,
};

use windows_sys::Win32::{
    Foundation::{
        ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER, HANDLE, LocalFree, WAIT_OBJECT_0,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        GetTokenInformation, TOKEN_GROUPS, TOKEN_QUERY, TokenLogonSid,
    },
    System::{
        Pipes::GetNamedPipeServerProcessId,
        Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
            WaitForSingleObject,
        },
    },
};

use super::{has_code, owned_handle, wide};

pub(super) struct Identity {
    pub(super) logon_sid: String,
    executable: PathBuf,
}

impl Identity {
    pub(super) fn current() -> io::Result<Self> {
        // SAFETY: GetCurrentProcess yields a borrowed pseudo-handle.
        let logon_sid = logon_sid(unsafe { GetCurrentProcess() })?;
        let executable = fs::canonicalize(env::current_exe()?)?;
        Ok(Self {
            logon_sid,
            executable,
        })
    }

    pub(super) fn verified_server(&self, pipe: &OwnedHandle) -> io::Result<VerifiedServer> {
        self.verified_server_at_pid(pipe, server_pid(pipe)?)
    }

    pub(super) fn verified_server_at_pid(
        &self,
        pipe: &OwnedHandle,
        pid: u32,
    ) -> io::Result<VerifiedServer> {
        // SAFETY: Keep a handle to the process for validation and until after granting foreground access.
        let process = owned_handle(unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        })
        .map_err(|error| {
            // The PID came from the kernel for this pipe and is nonzero.
            // An invalid PID here means the process vanished before OpenProcess.
            if has_code(&error, ERROR_INVALID_PARAMETER) {
                stale_server()
            } else {
                error
            }
        })?;
        let (executable, logon_sid) = process_identity(&process).map_err(|error| {
            if process_exited(&process) {
                stale_server()
            } else {
                error
            }
        })?;
        if executable != self.executable || logon_sid != self.logon_sid || server_pid(pipe)? != pid
        {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        if process_exited(&process) {
            return Err(stale_server());
        }
        Ok(VerifiedServer {
            pid,
            _process: process,
        })
    }
}

fn stale_server() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "activation server exited during verification",
    )
}

fn process_exited(process: &OwnedHandle) -> bool {
    // SAFETY: The live process handle has SYNCHRONIZE access. A zero timeout only polls.
    let wait = unsafe { WaitForSingleObject(process.as_raw_handle(), 0) };
    wait == WAIT_OBJECT_0
}

fn process_identity(process: &OwnedHandle) -> io::Result<(PathBuf, String)> {
    let mut name = vec![0u16; 32_768];
    let mut length = name.len() as u32;
    // SAFETY: The API writes at most name.len() UTF-16 code units.
    if unsafe {
        QueryFullProcessImageNameW(
            process.as_raw_handle(),
            PROCESS_NAME_WIN32,
            name.as_mut_ptr(),
            &mut length,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let executable = fs::canonicalize(OsString::from_wide(&name[..length as usize]))?;
    Ok((executable, logon_sid(process.as_raw_handle())?))
}

pub(super) struct VerifiedServer {
    pid: u32,
    _process: OwnedHandle,
}

impl VerifiedServer {
    pub(super) fn pid(&self) -> u32 {
        self.pid
    }
}

fn server_pid(pipe: &OwnedHandle) -> io::Result<u32> {
    let mut pid = 0;
    // SAFETY: The pipe handle is live and pid provides writable output storage.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if pid == 0 {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    Ok(pid)
}

fn logon_sid(process: HANDLE) -> io::Result<String> {
    let mut token = null_mut();
    // SAFETY: Open only the rights needed to inspect the process token.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = owned_handle(token)?;

    let mut size = 0;
    // SAFETY: The first call supplies the buffer length, including the SID storage.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenLogonSid,
            null_mut(),
            0,
            &mut size,
        )
    };
    let error = io::Error::last_os_error();
    if !has_code(&error, ERROR_INSUFFICIENT_BUFFER) || (size as usize) < size_of::<TOKEN_GROUPS>() {
        return Err(error);
    }

    let mut buffer = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
    // SAFETY: usize alignment covers TOKEN_GROUPS. The allocation is at least size bytes.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenLogonSid,
            buffer.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: TokenLogonSid returns TOKEN_GROUPS with its single SID inside buffer.
    let groups = unsafe { &*buffer.as_ptr().cast::<TOKEN_GROUPS>() };
    if groups.GroupCount != 1 || groups.Groups[0].Sid.is_null() {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let mut sid = null_mut();
    // SAFETY: The output string is allocated by LocalAlloc and has a UTF-16 terminator.
    if unsafe { ConvertSidToStringSidW(groups.Groups[0].Sid, &mut sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let allocation = LocalAllocation(sid.cast());
    let text = unsafe {
        let length = (0..).take_while(|&index| *sid.add(index) != 0).count();
        slice::from_raw_parts(sid, length)
    };
    let result =
        String::from_utf16(text).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
    drop(allocation);
    result
}

pub(super) struct PipeSecurity(LocalAllocation);

impl PipeSecurity {
    pub(super) fn for_logon_sid(sid: &str) -> io::Result<Self> {
        // Limit the owner's implicit access to reading the descriptor. A token
        // for the same account in another logon cannot rewrite the pipe ACL.
        let sddl = wide(&format!("D:P(A;;RC;;;OW)(A;;GA;;;{sid})"));
        let mut descriptor = null_mut();
        // SAFETY: The converted self-relative descriptor remains owned until pipe creation.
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
        Ok(Self(LocalAllocation(descriptor)))
    }

    pub(super) fn descriptor(&self) -> *mut c_void {
        self.0.0
    }
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // SAFETY: The conversion APIs transferred a LocalAlloc allocation.
        unsafe { LocalFree(self.0) };
    }
}
