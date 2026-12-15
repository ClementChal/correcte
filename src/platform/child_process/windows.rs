use std::{
    io,
    mem::size_of,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command, ExitStatus},
    ptr::null,
    sync::Mutex,
};

use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject,
        },
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, GetCurrentProcess, GetProcessIdOfThread,
            OpenThread, ResumeThread, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
        },
    },
};

static EDITOR_JOB: Mutex<Option<OwnedHandle>> = Mutex::new(None);

pub(crate) struct ManagedChild {
    child: Child,
    job: Option<OwnedHandle>,
}

impl ManagedChild {
    pub(crate) fn spawn(command: &mut Command) -> io::Result<Self> {
        ensure_editor_job()?;
        let job = create_job()?;
        let mut child = command
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()?;
        // SAFETY: Rust's Child owns the process handle. The primary thread cannot run
        // before assignment, so the engine cannot create an unmanaged descendant.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            let error = io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        let managed = Self {
            child,
            job: Some(job),
        };
        resume_primary_thread(managed.id())?;
        Ok(managed)
    }

    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    pub(crate) fn id(&self) -> u32 {
        self.child.id()
    }

    pub(crate) fn terminate_and_wait(&mut self) -> io::Result<()> {
        if let Some(job) = self.job.take() {
            // SAFETY: Terminate the whole job. If it fails, closing the sole handle still
            // triggers the kernel's kill-on-close policy.
            unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
            drop(job);
        }
        self.child.wait().map(|_| ())
    }
}

impl Drop for ManagedChild {
    fn drop(&mut self) {
        if let Err(error) = self.terminate_and_wait() {
            log::warn!("child_stop_failed error={:?}", error.kind());
        }
    }
}

fn owned_handle(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The creating API transferred one valid handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn ensure_editor_job() -> io::Result<()> {
    let mut slot = EDITOR_JOB
        .lock()
        .map_err(|_| io::Error::other("editor job mutex poisoned"))?;
    if slot.is_some() {
        return Ok(());
    }

    let job = create_job()?;
    // SAFETY: The job handle is live and GetCurrentProcess returns a borrowed
    // pseudo-handle. The static slot retains the sole noninheritable handle
    // for the process lifetime, so the kernel cleans up inherited children
    // even if the editor exits before assigning their individual jobs.
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), GetCurrentProcess()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    *slot = Some(job);
    Ok(())
}

fn create_job() -> io::Result<OwnedHandle> {
    // SAFETY: Default security and no name produce a private, noninheritable job handle.
    let job = owned_handle(unsafe { CreateJobObjectW(null(), null()) })?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: The information class, buffer type and size match.
    let success = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if success == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

fn resume_primary_thread(pid: u32) -> io::Result<()> {
    // SAFETY: The suspended process has not executed user code, and its process handle
    // remains open throughout this lookup.
    let snapshot = owned_handle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    // SAFETY: Each enumeration call writes only within THREADENTRY32.
    let mut found = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
    while found != 0 {
        if entry.th32OwnerProcessID == pid {
            let thread = owned_handle(unsafe {
                OpenThread(
                    THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
                    0,
                    entry.th32ThreadID,
                )
            })?;
            // SAFETY: Check the live owner before resuming the thread ID from the snapshot.
            if unsafe { GetProcessIdOfThread(thread.as_raw_handle()) } != pid {
                return Err(io::Error::other("suspended thread owner changed"));
            }
            if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                return Err(io::Error::last_os_error());
            }
            return Ok(());
        }
        found = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "suspended process thread missing",
        ));
    }
    Err(error)
}

#[cfg(test)]
#[path = "../../../tests/unit/platform/child_process_windows.rs"]
mod tests;
