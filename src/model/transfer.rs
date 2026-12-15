use super::DownloadError;
use crate::platform::child_process::ManagedChild;
use std::process::Stdio;
use tempfile::NamedTempFile;

#[cfg(target_os = "linux")]
#[path = "transfer/linux.rs"]
mod native;
#[cfg(target_os = "windows")]
#[path = "transfer/windows.rs"]
mod native;

pub(super) fn start(
    temporary: &NamedTempFile,
    url: &str,
    max_bytes: u64,
) -> Result<ManagedChild, DownloadError> {
    let output = temporary
        .as_file()
        .try_clone()
        .map_err(|_| DownloadError::LocalFile)?;
    let mut command = native::command();
    command
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "15",
            "--speed-limit",
            "1024",
            "--speed-time",
            "30",
            "--max-filesize",
        ])
        .arg(max_bytes.to_string())
        .arg(url)
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(Stdio::null());
    ManagedChild::spawn(&mut command).map_err(|_| DownloadError::Transfer)
}
