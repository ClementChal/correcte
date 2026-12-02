use std::{
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;

const SYSTEM_PROMPT: &str = include_str!("prompts/strict.fr.md");
const STARTUP_TIMEOUT: Duration = Duration::from_secs(45);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

pub(crate) struct LlamaServer {
    child: Child,
    socket_directory: tempfile::TempDir,
}

impl LlamaServer {
    pub(crate) fn start(model_path: &Path) -> Result<Self, CorrectionError> {
        if !model_path.is_absolute() || !model_path.is_file() {
            return Err(CorrectionError::InvalidModelPath);
        }

        let socket_directory = tempfile::tempdir_in("/tmp").map_err(|_| CorrectionError::Server)?;
        let mut command = Command::new("llama-server");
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
            .map_err(|error| match error.kind() {
                ErrorKind::NotFound => CorrectionError::MissingServer,
                _ => CorrectionError::Server,
            })?;

        Ok(Self {
            child,
            socket_directory,
        })
    }

    pub(crate) fn socket(&self) -> PathBuf {
        self.socket_directory.path().join("llama.sock")
    }

    pub(crate) fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for LlamaServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CorrectionError {
    InvalidModelPath,
    MissingServer,
    Server,
    MissingCurl,
    StartupTimeout,
    RequestTimeout,
    Http,
    InvalidResponse,
    IncompleteResponse,
    Transport,
}

pub(crate) fn correct(socket: &Path, text: &str) -> Result<String, CorrectionError> {
    wait_until_ready(socket, STARTUP_TIMEOUT)?;
    request_correction(socket, text, REQUEST_TIMEOUT)
}

fn wait_until_ready(socket: &Path, timeout: Duration) -> Result<(), CorrectionError> {
    let deadline = Instant::now() + timeout;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if !socket.parent().is_some_and(Path::is_dir) {
            return Err(CorrectionError::Server);
        }
        let response = run_curl(
            socket,
            "/health",
            remaining.min(Duration::from_secs(1)),
            None,
        )?;
        if response.status.success()
            && serde_json::from_slice::<Health>(&response.stdout)
                .is_ok_and(|health| health.status == "ok")
        {
            return Ok(());
        }
        thread::sleep(remaining.min(Duration::from_millis(100)));
    }
    Err(CorrectionError::StartupTimeout)
}

fn request_correction(
    socket: &Path,
    text: &str,
    timeout: Duration,
) -> Result<String, CorrectionError> {
    let body = serde_json::json!({
        "messages": [
            { "role": "system", "content": SYSTEM_PROMPT },
            { "role": "user", "content": text }
        ],
        "stream": false,
        "temperature": 0
    });
    let response = run_curl(
        socket,
        "/v1/chat/completions",
        timeout,
        Some(&body.to_string()),
    )?;
    match response.status.code() {
        Some(0) => {}
        Some(22) => return Err(CorrectionError::Http),
        Some(28) => return Err(CorrectionError::RequestTimeout),
        _ => return Err(CorrectionError::Transport),
    }

    let response: ChatResponse =
        serde_json::from_slice(&response.stdout).map_err(|_| CorrectionError::InvalidResponse)?;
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
) -> Result<Output, CorrectionError> {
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
        .args(["--max-filesize", "1048576"])
        .arg(format!("http://localhost{endpoint}"))
        .stderr(Stdio::null())
        .stdout(Stdio::piped());

    if let Some(body) = body {
        command
            .args([
                "--header",
                "Content-Type: application/json",
                "--data-binary",
                "@-",
            ])
            .stdin(Stdio::piped());
        let mut child = command.spawn().map_err(curl_error)?;
        // curl reads the complete stdin before making the request. The text stays out of argv.
        let write_result = child
            .stdin
            .take()
            .ok_or(CorrectionError::Transport)
            .and_then(|mut stdin| stdin.write_all(body.as_bytes()).map_err(curl_error));
        let output = child.wait_with_output().map_err(curl_error)?;
        write_result?;
        Ok(output)
    } else {
        command.output().map_err(curl_error)
    }
}

fn curl_error(error: io::Error) -> CorrectionError {
    match error.kind() {
        ErrorKind::NotFound => CorrectionError::MissingCurl,
        _ => CorrectionError::Transport,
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
#[path = "../tests/unit/llama_server.rs"]
mod tests;
