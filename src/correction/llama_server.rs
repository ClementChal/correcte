mod cache;

use std::{
    path::Path,
    process::{Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Receiver,
    },
    thread,
    time::{Duration, Instant},
};

use crate::platform::child_process::ManagedChild;

use super::{
    CorrectionError,
    prompt_cache::PromptCacheLaunch,
    protocol::{CHAT_ENDPOINT, decode_correction, encode_correction},
    transport::{Connection, Response},
};

use self::cache::capture_launch_diagnostic;

pub(super) struct LlamaServer {
    child: ManagedChild,
    connection: Connection,
    launch_diagnostic: Option<LaunchDiagnostic>,
    pub(super) prompt_cache_launch: Option<PromptCacheLaunch>,
    #[cfg(test)]
    pub(super) resolve_cache_root: Option<Box<dyn FnOnce() -> std::path::PathBuf + Send>>,
}

struct LaunchDiagnostic {
    rejected: Receiver<bool>,
    _startup: Arc<()>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum EngineMode {
    #[default]
    Auto,
    Cpu,
}

pub(super) const ENGINE_CONTEXT_ARGS: &[&str] = &[
    "--ctx-size",
    "4096",
    "--parallel",
    "1",
    "--no-context-shift",
];

pub(crate) fn valid_model_path(path: &Path) -> bool {
    path.is_absolute() && path.is_file()
}

impl LlamaServer {
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn start(
        model_path: &Path,
        engine_program: &Path,
        mode: EngineMode,
    ) -> Result<Self, CorrectionError> {
        Self::start_with_persistence(model_path, engine_program, mode, true)
    }

    pub(super) fn start_with_persistence(
        model_path: &Path,
        engine_program: &Path,
        mode: EngineMode,
        persistence: bool,
    ) -> Result<Self, CorrectionError> {
        if !valid_model_path(model_path) {
            return Err(CorrectionError::InvalidModelPath);
        }
        let prompt_cache_launch = persistence
            .then(|| PromptCacheLaunch::new(model_path, engine_program, mode))
            .flatten();
        let mut connection = Connection::new()?;
        let mut command = engine_command(
            model_path,
            engine_program,
            mode,
            prompt_cache_launch
                .as_ref()
                .map(PromptCacheLaunch::staging_directory),
        );
        connection.configure(&mut command);
        let server = Self::spawn_with_cache(&mut command, connection, prompt_cache_launch)?;
        let cache_enabled = server.prompt_cache_launch.is_some();
        log::info!("engine_mode_requested mode={mode:?} cache_enabled={cache_enabled}");
        Ok(server)
    }

    #[cfg(test)]
    pub(super) fn spawn(
        command: &mut Command,
        connection: Connection,
    ) -> Result<Self, CorrectionError> {
        Self::spawn_with_cache(command, connection, None)
    }

    pub(super) fn spawn_with_cache(
        command: &mut Command,
        connection: Connection,
        prompt_cache_launch: Option<PromptCacheLaunch>,
    ) -> Result<Self, CorrectionError> {
        let launch_diagnostic = prompt_cache_launch
            .as_ref()
            .and_then(|_| capture_launch_diagnostic(command).ok());
        let child = ManagedChild::spawn(command).map_err(CorrectionError::StartServer)?;
        // Release the parent's writer so the reader sees EOF when the child exits.
        command.stderr(Stdio::null());

        log::info!("engine_started");
        Ok(Self {
            child,
            connection,
            launch_diagnostic,
            prompt_cache_launch,
            #[cfg(test)]
            resolve_cache_root: None,
        })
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
        let deadline = Instant::now() + timeout;
        let pid = self.child.id();
        let mut check = || check_running(&mut self.child, cancelled);
        let result = wait_until_ready(deadline, |timeout| {
            self.connection.probe(pid, timeout, &mut check)
        });
        // A child can exit between releasing the port reservation and attempting to bind.
        if matches!(result, Err(CorrectionError::ServerExited(_)))
            && self.connection.has_port_conflict(pid)?
        {
            return Err(CorrectionError::EndpointInUse);
        }
        result?;
        self.launch_diagnostic.take();
        log::info!("engine_ready");
        Ok(())
    }

    pub(super) fn correct(
        &mut self,
        prompt: &str,
        text: &str,
        timeout: Duration,
        cancelled: &AtomicBool,
    ) -> Result<String, CorrectionError> {
        self.prompt_cache_launch.take();
        decode_correction(self.post(
            CHAT_ENDPOINT,
            encode_correction(prompt, text),
            timeout,
            cancelled,
        )?)
    }

    pub(super) fn post(
        &mut self,
        endpoint: &str,
        body: String,
        timeout: Duration,
        cancelled: &AtomicBool,
    ) -> Result<Response, CorrectionError> {
        self.connection
            .exchange(self.child.id(), endpoint, timeout, Some(body), &mut || {
                check_running(&mut self.child, cancelled)
            })
    }
}

fn engine_command(
    model_path: &Path,
    engine_program: &Path,
    mode: EngineMode,
    slot_directory: Option<&Path>,
) -> Command {
    let mut command = Command::new(engine_program);
    command.env_remove("GGML_BACKEND_PATH");
    if let Some(directory) = engine_program.parent().filter(|path| path.is_absolute()) {
        // Vulkan stays outside ggml's automatic search path so CPU never initializes its driver.
        command.current_dir(directory);
        let backend = directory
            .join("backends")
            .join(if cfg!(target_os = "windows") {
                "ggml-vulkan.dll"
            } else {
                "libggml-vulkan.so"
            });
        if mode == EngineMode::Auto && backend.is_file() {
            command.env("GGML_BACKEND_PATH", backend);
        }
    }
    // The configured GGUF and explicit flags define this private instance.
    for (name, _) in std::env::vars_os() {
        if name
            .as_encoded_bytes()
            .get(..10)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"LLAMA_ARG_"))
        {
            command.env_remove(name);
        }
    }
    command
        .env_remove("LLAMA_API_KEY")
        .arg("--model")
        .arg(model_path)
        .arg("--offline")
        .args(ENGINE_CONTEXT_ARGS)
        .arg("--no-webui")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(directory) = slot_directory {
        command.arg("--slot-save-path").arg(directory);
    }
    match mode {
        EngineMode::Auto => command.args([
            "--n-gpu-layers",
            "auto",
            "--fit",
            "on",
            "--split-mode",
            "none",
        ]),
        EngineMode::Cpu => command.args(["--device", "none", "--n-gpu-layers", "0"]),
    };
    command
}

fn wait_until_ready(
    deadline: Instant,
    mut probe: impl FnMut(Duration) -> Result<bool, CorrectionError>,
) -> Result<(), CorrectionError> {
    const READY_POLL_INTERVAL: Duration = Duration::from_millis(100);
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        match probe(remaining.min(Duration::from_secs(1))) {
            Ok(true) => return Ok(()),
            Ok(false)
            | Err(CorrectionError::EndpointUnavailable | CorrectionError::RequestTimeout) => (),
            Err(error) => return Err(error),
        }
        thread::sleep(
            deadline
                .saturating_duration_since(Instant::now())
                .min(READY_POLL_INTERVAL),
        );
    }
    Err(CorrectionError::StartupTimeout)
}

fn check_running(child: &mut ManagedChild, cancelled: &AtomicBool) -> Result<(), CorrectionError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(CorrectionError::Cancelled);
    }
    match child.try_wait().map_err(CorrectionError::MonitorServer)? {
        Some(status) => Err(CorrectionError::ServerExited(status)),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/correction/llama_server.rs"]
mod tests;
