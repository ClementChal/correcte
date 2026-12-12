use std::{
    fs::File,
    io::{self, ErrorKind, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use nix::sys::memfd::{MFdFlags, memfd_create};
use serde::Deserialize;

use super::EngineTimeouts;

const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(20);

pub(super) struct LlamaServer {
    child: Child,
    socket_directory: tempfile::TempDir,
}

pub(crate) fn valid_model_path(path: &Path) -> bool {
    path.is_absolute() && path.is_file()
}

impl LlamaServer {
    pub(super) fn start(model_path: &Path) -> Result<Self, CorrectionError> {
        if !valid_model_path(model_path) {
            return Err(CorrectionError::InvalidModelPath);
        }

        let socket_directory =
            tempfile::tempdir_in("/tmp").map_err(CorrectionError::SocketDirectory)?;
        let packaged_program = option_env!("CORRECTE_PACKAGED_LLAMA_SERVER");
        let mut command = Command::new(packaged_program.unwrap_or("llama-server"));
        if let Some(directory) = packaged_program.and_then(|path| Path::new(path).parent()) {
            // ggml also searches the working directory for CPU backend libraries.
            command
                .current_dir(directory)
                .env_remove("GGML_BACKEND_PATH");
        }
        // The configured GGUF and explicit flags define this private instance.
        for (name, _) in std::env::vars_os() {
            if name.as_encoded_bytes().starts_with(b"LLAMA_ARG_") {
                command.env_remove(name);
            }
        }
        let child = command
            .env_remove("LLAMA_API_KEY")
            .arg("--model")
            .arg(model_path)
            .arg("--host")
            .arg(socket_directory.path().join("llama.sock"))
            .args([
                "--offline",
                "--n-gpu-layers",
                "0",
                "--ctx-size",
                "4096",
                "--parallel",
                "1",
                "--no-context-shift",
                "--no-webui",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(CorrectionError::StartServer)?;

        log::info!("engine_started");
        Ok(Self {
            child,
            socket_directory,
        })
    }

    fn socket(&self) -> PathBuf {
        self.socket_directory.path().join("llama.sock")
    }

    pub(super) fn exit_status(&mut self) -> Result<Option<ExitStatus>, CorrectionError> {
        self.child
            .try_wait()
            .map_err(CorrectionError::MonitorServer)
    }

    pub(super) fn wait_until_ready(
        &mut self,
        timeout: Duration,
        cancelled: &AtomicBool,
    ) -> Result<(), CorrectionError> {
        wait_until_ready(&self.socket(), timeout, &mut || {
            self.check_running(cancelled)
        })?;
        log::info!("engine_ready");
        Ok(())
    }

    pub(super) fn correct(
        &mut self,
        prompt: &str,
        text: &str,
        timeouts: EngineTimeouts,
        cancelled: &AtomicBool,
    ) -> Result<String, CorrectionError> {
        self.wait_until_ready(timeouts.startup, cancelled)?;
        request_correction(&self.socket(), prompt, text, timeouts.request, &mut || {
            self.check_running(cancelled)
        })
    }

    fn check_running(&mut self, cancelled: &AtomicBool) -> Result<(), CorrectionError> {
        if cancelled.load(Ordering::Relaxed) {
            return Err(CorrectionError::Cancelled);
        }
        match self.exit_status()? {
            Some(status) => Err(CorrectionError::ServerExited(status)),
            None => Ok(()),
        }
    }
}

impl Drop for LlamaServer {
    fn drop(&mut self) {
        // The correction worker owns the server, so reaping never blocks the event loop.
        if let Err(error) = stop_child(&mut self.child) {
            log::warn!("engine_stop_failed error={:?}", error.kind());
        }
    }
}

fn stop_child(child: &mut Child) -> io::Result<()> {
    if child.try_wait()?.is_none() {
        child.kill()?;
    }
    child.wait()?;
    Ok(())
}

#[derive(Debug)]
pub(crate) enum CorrectionError {
    InvalidModelPath,
    SocketDirectory(io::Error),
    StartServer(io::Error),
    MonitorServer(io::Error),
    ServerExited(ExitStatus),
    Cancelled,
    WorkerStopped,
    MissingCurl,
    CurlIo(io::Error),
    StartupTimeout,
    RequestTimeout,
    Http,
    InvalidResponse,
    IncompleteResponse,
    CurlExited(ExitStatus),
}

impl CorrectionError {
    pub(crate) fn category(&self) -> &'static str {
        match self {
            Self::InvalidModelPath => "invalid_model_path",
            Self::SocketDirectory(_) => "socket_directory",
            Self::StartServer(error) if error.kind() == ErrorKind::NotFound => "server_not_found",
            Self::StartServer(_) => "server_start",
            Self::MonitorServer(_) => "server_monitor",
            Self::ServerExited(_) => "server_exited",
            Self::Cancelled => "cancelled",
            Self::WorkerStopped => "worker_stopped",
            Self::MissingCurl => "curl_not_found",
            Self::CurlIo(_) => "curl_io",
            Self::StartupTimeout => "startup_timeout",
            Self::RequestTimeout => "request_timeout",
            Self::Http => "http",
            Self::InvalidResponse => "invalid_response",
            Self::IncompleteResponse => "incomplete_response",
            Self::CurlExited(_) => "curl_exited",
        }
    }

    pub(super) fn can_reuse_server(&self) -> bool {
        matches!(
            self,
            Self::Http | Self::InvalidResponse | Self::IncompleteResponse
        )
    }
}

fn wait_until_ready(
    socket: &Path,
    timeout: Duration,
    check: &mut impl FnMut() -> Result<(), CorrectionError>,
) -> Result<(), CorrectionError> {
    let deadline = Instant::now() + timeout;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        let (status, body) = run_curl(
            socket,
            "/health",
            remaining.min(Duration::from_secs(1)),
            None,
            check,
        )?;
        match status.code() {
            Some(0)
                if serde_json::from_slice::<Health>(&body)
                    .is_ok_and(|health| health.status == "ok") =>
            {
                return Ok(());
            }
            Some(0 | 7 | 22 | 28) => (),
            _ => return Err(CorrectionError::CurlExited(status)),
        }
        thread::sleep(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(100)),
        );
    }
    Err(CorrectionError::StartupTimeout)
}

fn request_correction(
    socket: &Path,
    prompt: &str,
    text: &str,
    timeout: Duration,
    check: &mut impl FnMut() -> Result<(), CorrectionError>,
) -> Result<String, CorrectionError> {
    let body = serde_json::json!({
        "messages": [
            { "role": "system", "content": prompt },
            { "role": "user", "content": text }
        ],
        "stream": false,
        "temperature": 0
    });
    let (status, response) = run_curl(
        socket,
        "/v1/chat/completions",
        timeout,
        Some(&body.to_string()),
        check,
    )?;
    match status.code() {
        Some(0) => {}
        Some(22) => return Err(CorrectionError::Http),
        Some(28) => return Err(CorrectionError::RequestTimeout),
        _ => return Err(CorrectionError::CurlExited(status)),
    }

    let response: ChatResponse =
        serde_json::from_slice(&response).map_err(|_| CorrectionError::InvalidResponse)?;
    let choice = response
        .choices
        .into_iter()
        .next()
        .ok_or(CorrectionError::InvalidResponse)?;
    if choice.finish_reason != "stop" {
        return Err(CorrectionError::IncompleteResponse);
    }
    if choice.message.content.trim().is_empty() {
        return Err(CorrectionError::InvalidResponse);
    }
    Ok(choice.message.content)
}

fn run_curl(
    socket: &Path,
    endpoint: &str,
    timeout: Duration,
    body: Option<&str>,
    check: &mut impl FnMut() -> Result<(), CorrectionError>,
) -> Result<(ExitStatus, Vec<u8>), CorrectionError> {
    const MAX_RESPONSE_BYTES: u64 = 1_048_576;
    check()?;
    // Anonymous memory-backed files prevent pipe backpressure while polling curl for cancellation.
    let mut response = memory_file()?;
    let mut command = Command::new("curl");
    command
        .args([
            "--disable",
            "--silent",
            "--fail",
            "--noproxy",
            "*",
            "--unix-socket",
        ])
        .arg(socket)
        .arg("--max-time")
        .arg(timeout.as_secs_f64().max(0.001).to_string())
        .arg("--max-filesize")
        .arg(MAX_RESPONSE_BYTES.to_string())
        .arg(format!("http://localhost{endpoint}"))
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .stdout(response.try_clone().map_err(CorrectionError::CurlIo)?);

    if let Some(body) = body {
        let mut input = memory_file()?;
        input
            .write_all(body.as_bytes())
            .map_err(CorrectionError::CurlIo)?;
        input.rewind().map_err(CorrectionError::CurlIo)?;
        command
            .args([
                "--header",
                "Content-Type: application/json",
                "--data-binary",
                "@-",
            ])
            .stdin(input);
    }

    let mut child = command.spawn().map_err(curl_error)?;
    let status = loop {
        match check().and_then(|()| child.try_wait().map_err(CorrectionError::CurlIo)) {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(PROCESS_POLL_INTERVAL),
            Err(error) => {
                if let Err(cause) = stop_child(&mut child) {
                    log::warn!("curl_stop_failed error={:?}", cause.kind());
                }
                return Err(error);
            }
        }
    };
    response.rewind().map_err(CorrectionError::CurlIo)?;
    let mut bytes = Vec::new();
    response
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(CorrectionError::CurlIo)?;
    if bytes.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(CorrectionError::InvalidResponse);
    }
    Ok((status, bytes))
}

fn memory_file() -> Result<File, CorrectionError> {
    memfd_create(c"correcte-http", MFdFlags::MFD_CLOEXEC)
        .map(File::from)
        .map_err(|error| CorrectionError::CurlIo(error.into()))
}

fn curl_error(error: io::Error) -> CorrectionError {
    match error.kind() {
        ErrorKind::NotFound => CorrectionError::MissingCurl,
        _ => CorrectionError::CurlIo(error),
    }
}

#[derive(Deserialize)]
struct Health {
    status: String,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    finish_reason: String,
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    content: String,
}

#[cfg(test)]
#[path = "../../tests/unit/llama_server.rs"]
mod tests;
