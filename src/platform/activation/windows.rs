use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_NO_DATA,
        ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING, ERROR_PIPE_NOT_CONNECTED,
        GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    },
    Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile,
        SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
    },
    System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_NOWAIT,
        PIPE_REJECT_REMOTE_CLIENTS, SetNamedPipeHandleState,
    },
    UI::WindowsAndMessaging::AllowSetForegroundWindow,
};

mod identity;
use identity::{Identity, PipeSecurity};

const ACTIVATION: u8 = 1;
const ACCEPTED: u8 = 2;
const POLL: Duration = Duration::from_millis(10);
const CLIENT_TIMEOUT: Duration = Duration::from_millis(500);
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(3);

pub(crate) struct ActivationListener {
    pending: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    worker: Option<JoinHandle<io::Result<()>>>,
}

pub(crate) fn listen_or_activate() -> io::Result<Option<ActivationListener>> {
    let identity = Identity::current()?;
    let name = format!(r"\\.\pipe\Correcte-{}", identity.logon_sid);
    listen_or_activate_at(&name, &identity)
}

fn listen_or_activate_at(
    name: &str,
    identity: &Identity,
) -> io::Result<Option<ActivationListener>> {
    let name = wide(name);
    let security = PipeSecurity::for_logon_sid(&identity.logon_sid)?;
    let deadline = Instant::now() + LAUNCH_TIMEOUT;
    loop {
        match create_listener(&name, &security) {
            Ok(pipe) => return ActivationListener::start(pipe).map(Some),
            Err(error)
                if has_code(&error, ERROR_ACCESS_DENIED) || has_code(&error, ERROR_PIPE_BUSY) => {}
            Err(error) => return Err(error),
        }

        let attempt = connect(&name).and_then(|pipe| notify(&pipe, identity, deadline));
        match attempt {
            Ok(()) => return Ok(None),
            Err(error) if Instant::now() < deadline && can_retry_launch(&error) => {
                thread::sleep(POLL);
            }
            Err(error) => return Err(error),
        }
    }
}

impl ActivationListener {
    fn start(pipe: OwnedHandle) -> io::Result<Self> {
        let pending = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let worker_pending = Arc::clone(&pending);
        let worker_stopped = Arc::clone(&stopped);
        let worker = thread::Builder::new()
            .name("activation-listener".into())
            .spawn(move || listen(&pipe, &worker_pending, &worker_stopped))?;
        Ok(Self {
            pending,
            stopped,
            worker: Some(worker),
        })
    }

    pub(crate) fn activation_pending(&self) -> io::Result<bool> {
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            return Err(io::Error::other("activation listener stopped"));
        }
        Ok(self.pending.swap(false, Ordering::AcqRel))
    }
}

impl Drop for ActivationListener {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            if let Ok(Err(error)) = worker.join() {
                log::warn!("activation_listener_failed error={error}");
            }
        }
    }
}

fn listen(pipe: &OwnedHandle, pending: &AtomicBool, stopped: &AtomicBool) -> io::Result<()> {
    while !park_or_stop(stopped) {
        // SAFETY: With PIPE_NOWAIT, ConnectNamedPipe never blocks and accepts a client
        // that opened the first instance before the worker started.
        if unsafe { ConnectNamedPipe(pipe.as_raw_handle(), null_mut()) } != 0 {
            // In nonblocking mode, success immediately after disconnect means
            // the instance is available for a new client.
            continue;
        }
        let error = io::Error::last_os_error();
        if has_code(&error, ERROR_PIPE_LISTENING) {
            continue;
        }
        if disconnected(&error) || has_code(&error, ERROR_NO_DATA) {
            disconnect(pipe);
            continue;
        }
        if !has_code(&error, ERROR_PIPE_CONNECTED) {
            return Err(error);
        }

        let deadline = Instant::now() + CLIENT_TIMEOUT;
        let mut accepted = false;
        while Instant::now() < deadline {
            match read_byte(pipe) {
                Ok(Some(ACTIVATION)) if !accepted => {
                    pending.store(true, Ordering::Release);
                    if write_byte(pipe, ACCEPTED).is_err() {
                        break;
                    }
                    // Leave the connection open until the client reads the acknowledgement.
                    accepted = true;
                }
                Ok(None) => {}
                Ok(Some(_)) | Err(_) => break,
            }
            if park_or_stop(stopped) {
                return Ok(());
            }
        }
        disconnect(pipe);
    }
    Ok(())
}

fn park_or_stop(stopped: &AtomicBool) -> bool {
    thread::park_timeout(POLL);
    stopped.load(Ordering::Acquire)
}

fn disconnect(pipe: &OwnedHandle) {
    // SAFETY: The function tolerates an already disconnected peer. The server handle
    // remains open, preserving exclusive ownership of the pipe name.
    unsafe { DisconnectNamedPipe(pipe.as_raw_handle()) };
}

fn create_listener(name: &[u16], security: &PipeSecurity) -> io::Result<OwnedHandle> {
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: security.descriptor(),
        bInheritHandle: 0,
    };
    // SAFETY: Only the current logon SID can connect. The instance is local, exclusive
    // and retained until the activation worker exits.
    owned_handle(unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            256,
            256,
            0,
            &attributes,
        )
    })
}

fn connect(name: &[u16]) -> io::Result<OwnedHandle> {
    // SAFETY: The server can inspect the client identity under SQOS, but it cannot
    // impersonate the client to access its resources.
    let pipe = owned_handle(unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            null_mut(),
        )
    })?;
    // SAFETY: One byte in each direction and PIPE_NOWAIT bound all worker operations.
    if unsafe { SetNamedPipeHandleState(pipe.as_raw_handle(), &PIPE_NOWAIT, null(), null()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(pipe)
}

fn notify(pipe: &OwnedHandle, identity: &Identity, deadline: Instant) -> io::Result<()> {
    let server = identity.verified_server(pipe)?;
    // SAFETY: Foreground policy can reject the grant even for the verified process.
    // Always deliver the activation and let the window report any focus denial.
    unsafe { AllowSetForegroundWindow(server.pid()) };
    write_byte(pipe, ACTIVATION)?;
    while Instant::now() < deadline {
        match read_byte(pipe)? {
            Some(ACCEPTED) => return Ok(()),
            Some(_) => return Err(io::Error::from(io::ErrorKind::InvalidData)),
            None => thread::sleep(POLL),
        }
    }
    Err(io::Error::from(io::ErrorKind::TimedOut))
}

fn read_byte(pipe: &OwnedHandle) -> io::Result<Option<u8>> {
    let mut byte = 0;
    let mut read = 0;
    // SAFETY: The handle is nonblocking and the buffer can hold one byte.
    if unsafe { ReadFile(pipe.as_raw_handle(), &mut byte, 1, &mut read, null_mut()) } != 0 {
        return Ok((read == 1).then_some(byte));
    }
    let error = io::Error::last_os_error();
    if has_code(&error, ERROR_NO_DATA) {
        Ok(None)
    } else {
        Err(error)
    }
}

fn write_byte(pipe: &OwnedHandle, byte: u8) -> io::Result<()> {
    let mut written = 0;
    // SAFETY: The handle is nonblocking and the input points to one initialized byte.
    if unsafe { WriteFile(pipe.as_raw_handle(), &byte, 1, &mut written, null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if written != 1 {
        return Err(io::Error::from(io::ErrorKind::WriteZero));
    }
    Ok(())
}

fn has_code(error: &io::Error, code: u32) -> bool {
    error.raw_os_error() == Some(code as i32)
}

fn can_retry_launch(error: &io::Error) -> bool {
    disconnected(error)
        || error.kind() == io::ErrorKind::ConnectionAborted
        || has_code(error, ERROR_PIPE_BUSY)
        || has_code(error, ERROR_FILE_NOT_FOUND)
}

fn disconnected(error: &io::Error) -> bool {
    has_code(error, ERROR_BROKEN_PIPE) || has_code(error, ERROR_PIPE_NOT_CONNECTED)
}

fn owned_handle(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The creating API transferred one valid handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
#[path = "../../../tests/unit/platform/activation_windows.rs"]
mod tests;
