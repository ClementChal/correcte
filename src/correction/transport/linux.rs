use std::{
    fs::File,
    io::{self, Read, Seek, Write},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use nix::sys::memfd::{MFdFlags, memfd_create};
use serde::Deserialize;

use crate::platform::child_process::ManagedChild;

use super::{MAX_RESPONSE_BYTES, PROCESS_POLL_INTERVAL, Response};
use crate::correction::CorrectionError;

pub(in crate::correction) struct Connection {
    directory: tempfile::TempDir,
}

impl Connection {
    pub(in crate::correction) fn new() -> Result<Self, CorrectionError> {
        let directory = tempfile::tempdir_in("/tmp").map_err(CorrectionError::TransportIo)?;
        Ok(Self { directory })
    }

    pub(in crate::correction) fn configure(&mut self, command: &mut Command) {
        command
            .arg("--host")
            .arg(self.directory.path().join("llama.sock"));
    }

    pub(in crate::correction) fn has_port_conflict(
        &self,
        _pid: u32,
    ) -> Result<bool, CorrectionError> {
        Ok(false)
    }

    pub(in crate::correction) fn probe(
        &self,
        pid: u32,
        timeout: Duration,
        check: &mut impl FnMut() -> Result<(), CorrectionError>,
    ) -> Result<bool, CorrectionError> {
        let response = self.exchange(pid, "/health", timeout, None, check)?;
        Ok(response.is_success()
            && serde_json::from_slice::<Health>(&response.body)
                .is_ok_and(|health| health.status == "ok"))
    }

    pub(in crate::correction) fn exchange(
        &self,
        _pid: u32,
        endpoint: &str,
        timeout: Duration,
        body: Option<String>,
        check: &mut impl FnMut() -> Result<(), CorrectionError>,
    ) -> Result<Response, CorrectionError> {
        run_curl(
            &self.directory.path().join("llama.sock"),
            endpoint,
            timeout,
            body.as_deref(),
            check,
        )
    }
}

#[derive(Deserialize)]
struct Health {
    status: String,
}

fn run_curl(
    socket: &Path,
    endpoint: &str,
    timeout: Duration,
    body: Option<&str>,
    check: &mut impl FnMut() -> Result<(), CorrectionError>,
) -> Result<Response, CorrectionError> {
    const STATUS_BYTES: usize = 3;

    check()?;
    // Anonymous memory-backed files prevent pipe backpressure while polling curl for cancellation.
    let mut response = memory_file()?;
    let mut command = Command::new("curl");
    command
        .args(["--disable", "--silent", "--noproxy", "*", "--unix-socket"])
        .arg(socket)
        .arg("--max-time")
        .arg(timeout.as_secs_f64().max(0.001).to_string())
        .arg("--max-filesize")
        .arg(MAX_RESPONSE_BYTES.to_string())
        .args(["--write-out", "%{http_code}"])
        .arg(format!("http://localhost{endpoint}"))
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .stdout(response.try_clone().map_err(CorrectionError::TransportIo)?);

    if let Some(body) = body {
        let mut input = memory_file()?;
        input
            .write_all(body.as_bytes())
            .map_err(CorrectionError::TransportIo)?;
        input.rewind().map_err(CorrectionError::TransportIo)?;
        command
            .args([
                "--header",
                "Content-Type: application/json",
                "--data-binary",
                "@-",
            ])
            .stdin(input);
    }

    let mut child = ManagedChild::spawn(&mut command).map_err(CorrectionError::TransportIo)?;
    let status = loop {
        check()?;
        match child.try_wait().map_err(CorrectionError::TransportIo)? {
            Some(status) => break status,
            None => thread::sleep(PROCESS_POLL_INTERVAL),
        }
    };
    match status.code() {
        Some(0) => (),
        Some(7) => return Err(CorrectionError::EndpointUnavailable),
        Some(28) => return Err(CorrectionError::RequestTimeout),
        Some(63) => return Err(CorrectionError::InvalidResponse),
        code => {
            let kind = match code {
                Some(18 | 52) => io::ErrorKind::UnexpectedEof,
                Some(55 | 56) => io::ErrorKind::ConnectionReset,
                _ => io::ErrorKind::Other,
            };
            return Err(CorrectionError::TransportIo(io::Error::new(
                kind,
                status.to_string(),
            )));
        }
    }
    response.rewind().map_err(CorrectionError::TransportIo)?;
    let mut body = Vec::new();
    response
        .take((MAX_RESPONSE_BYTES + STATUS_BYTES + 1) as u64)
        .read_to_end(&mut body)
        .map_err(CorrectionError::TransportIo)?;
    let Some(status_index) = body.len().checked_sub(STATUS_BYTES) else {
        return Err(CorrectionError::InvalidResponse);
    };
    if status_index > MAX_RESPONSE_BYTES {
        return Err(CorrectionError::InvalidResponse);
    }
    let status = std::str::from_utf8(&body[status_index..])
        .ok()
        .and_then(|code| code.parse().ok())
        .ok_or(CorrectionError::InvalidResponse)?;
    body.truncate(status_index);
    Ok(Response { status, body })
}

fn memory_file() -> Result<File, CorrectionError> {
    memfd_create(c"correcte-http", MFdFlags::MFD_CLOEXEC)
        .map(File::from)
        .map_err(|error| CorrectionError::TransportIo(error.into()))
}

#[cfg(test)]
#[path = "../../../tests/unit/correction/transport/linux.rs"]
mod tests;
