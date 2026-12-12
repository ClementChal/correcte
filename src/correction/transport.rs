use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub(super) use linux::Connection;
#[cfg(target_os = "windows")]
pub(super) use windows::Connection;

pub(super) const MAX_RESPONSE_BYTES: usize = 1_048_576;
pub(super) const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(20);

pub(super) struct Response {
    pub(super) status: u16,
    pub(super) body: Vec<u8>,
}

impl Response {
    pub(super) fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}
