use super::{
    catalog::{MODEL_BYTES, MODEL_SHA256, MODEL_URL},
    integrity, transfer,
};
use crate::platform::child_process::ManagedChild;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::ExitStatus,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tempfile::NamedTempFile;
const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(100);

pub(crate) struct ModelDownload {
    status: Arc<Mutex<DownloadStatus>>,
    cancelled: Arc<AtomicBool>,
    thread: JoinHandle<Result<PathBuf, DownloadError>>,
}

impl ModelDownload {
    pub(crate) fn start(destination: PathBuf) -> Result<Self, DownloadError> {
        let status = Arc::new(Mutex::new(DownloadStatus::Preparing));
        let cancelled = Arc::new(AtomicBool::new(false));
        let thread = thread::Builder::new()
            .spawn({
                let status = Arc::clone(&status);
                let cancelled = Arc::clone(&cancelled);
                move || {
                    download_model(&destination, &cancelled, |update| {
                        *status.lock().unwrap() = update;
                    })?;
                    Ok(destination)
                }
            })
            .map_err(DownloadError::WorkerStart)?;
        Ok(Self {
            status,
            cancelled,
            thread,
        })
    }

    pub(crate) fn status(&self) -> DownloadStatus {
        *self.status.lock().unwrap()
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    pub(crate) fn finish(self) -> Result<PathBuf, DownloadError> {
        self.thread
            .join()
            .map_err(|_| DownloadError::WorkerStopped)?
    }

    pub(crate) fn cancel(self) {
        self.cancelled.store(true, Ordering::Relaxed);
        let _ = self.finish();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DownloadStatus {
    Preparing,
    Downloading(f32),
    Verifying,
}

#[derive(Debug)]
pub(crate) enum DownloadError {
    Cancelled,
    Transfer,
    Integrity,
    LocalFile,
    WorkerStart(io::Error),
    WorkerStopped,
}

impl DownloadError {
    pub(crate) fn category(&self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::Transfer => "transfer",
            Self::Integrity => "integrity",
            Self::LocalFile => "local_file",
            Self::WorkerStart(_) => "worker_start",
            Self::WorkerStopped => "worker_stopped",
        }
    }
}

fn download_model(
    destination: &Path,
    cancelled: &AtomicBool,
    report_status: impl FnMut(DownloadStatus),
) -> Result<(), DownloadError> {
    let directory = destination.parent().ok_or(DownloadError::LocalFile)?;
    fs::create_dir_all(directory).map_err(|_| DownloadError::LocalFile)?;
    let temporary = NamedTempFile::new_in(directory).map_err(|_| DownloadError::LocalFile)?;
    let curl = transfer::start(&temporary, MODEL_URL, MODEL_BYTES)?;

    finish_download(
        curl,
        temporary,
        destination,
        (MODEL_BYTES, MODEL_SHA256),
        cancelled,
        report_status,
    )
}

fn finish_download(
    mut transfer: ManagedChild,
    temporary: NamedTempFile,
    destination: &Path,
    expected: (u64, &str),
    cancelled: &AtomicBool,
    mut report_status: impl FnMut(DownloadStatus),
) -> Result<(), DownloadError> {
    report_status(DownloadStatus::Downloading(0.0));
    let status = wait_for_child(&mut transfer, cancelled, || {
        if let Ok(metadata) = temporary.as_file().metadata() {
            let progress = metadata.len().min(expected.0) as f32 / expected.0 as f32;
            report_status(DownloadStatus::Downloading(progress));
        }
    })?;
    if !status.success() {
        return Err(match status.code() {
            Some(23) => DownloadError::LocalFile,
            Some(63) => DownloadError::Integrity,
            _ => DownloadError::Transfer,
        });
    }
    report_status(DownloadStatus::Verifying);
    publish_verified_model(temporary, destination, expected, cancelled)
}

fn publish_verified_model(
    temporary: NamedTempFile,
    destination: &Path,
    (expected_bytes, expected_sha256): (u64, &str),
    cancelled: &AtomicBool,
) -> Result<(), DownloadError> {
    let file = temporary.reopen().map_err(|_| DownloadError::LocalFile)?;
    integrity::verify(file, (expected_bytes, expected_sha256), cancelled)?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|_| DownloadError::LocalFile)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }
    temporary
        .persist(destination)
        .map_err(|_| DownloadError::LocalFile)?;
    Ok(())
}

fn wait_for_child(
    child: &mut ManagedChild,
    cancelled: &AtomicBool,
    mut update_progress: impl FnMut(),
) -> Result<ExitStatus, DownloadError> {
    let error = loop {
        if cancelled.load(Ordering::Relaxed) {
            break DownloadError::Cancelled;
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => update_progress(),
            Err(_) => break DownloadError::LocalFile,
        }
        thread::sleep(PROCESS_POLL_INTERVAL);
    };
    let _ = child.terminate_and_wait();
    Err(error)
}

#[cfg(test)]
#[path = "../../tests/unit/model/download.rs"]
mod tests;
