use std::{
    io::{self, Read},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};

use crate::platform::child_process::ManagedChild;

use super::{
    CorrectionError,
    prompt_cache::{CacheIoBudget, PromptCacheLaunch},
    protocol::{
        CHAT_ENDPOINT, SlotAction, decode_correction, decode_slot, decode_warmup,
        encode_correction, encode_slot, encode_warmup,
    },
    transport::{Connection, Response},
};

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
        log::info!("engine_mode_requested mode={mode:?}");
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

    pub(super) fn rejected_cache_option(&mut self, deadline: Instant) -> bool {
        self.launch_diagnostic.take().is_some_and(|diagnostic| {
            diagnostic
                .rejected
                .recv_timeout(
                    deadline
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(100)),
                )
                .unwrap_or(false)
        })
    }

    pub(super) fn prepare_prompt_cache(
        &mut self,
        prompt: &str,
        deadline: Instant,
        cancelled: &AtomicBool,
    ) -> Result<(), CorrectionError> {
        // Taking the cache seals the only save opportunity for this instance.
        let Some(launch) = self.prompt_cache_launch.take() else {
            return Ok(());
        };
        if cache_time_remaining(deadline, cancelled)?.is_zero() {
            return Ok(());
        }
        #[cfg(not(test))]
        let cache = launch.open(prompt);
        #[cfg(test)]
        let cache = match self.resolve_cache_root.take() {
            Some(resolve) => launch.open_in_directory(&resolve(), prompt),
            None => launch.open(prompt),
        };
        if cache_time_remaining(deadline, cancelled)?.is_zero() {
            return Ok(());
        }
        let Some(cache) = cache else {
            return Ok(());
        };
        if cache.check_inputs().is_err() {
            return Ok(());
        }
        let budget = CacheIoBudget {
            deadline,
            cancelled,
        };
        let restore = cache.prepare_restore(budget);
        let remaining = cache_time_remaining(deadline, cancelled)?;
        if remaining.is_zero() {
            return Ok(());
        }
        if restore {
            let action = SlotAction::Restore;
            let response = self.post(action.endpoint(), encode_slot(), remaining, cancelled)?;
            if matches!(response.status, 404 | 501) {
                return self.keep_healthy_engine(CorrectionError::Http, deadline, cancelled);
            }
            // A restore can fail after modifying the slot.
            decode_slot(response, action)?;
            return Ok(());
        }
        if let Err(error) = self.warmup(prompt, remaining, cancelled) {
            return self.keep_healthy_engine(error, deadline, cancelled);
        }
        let remaining = cache_time_remaining(deadline, cancelled)?;
        if remaining.is_zero() {
            return Ok(());
        }
        if let Err(error) = self.exchange_slot(SlotAction::Save, remaining, cancelled) {
            return self.keep_healthy_engine(error, deadline, cancelled);
        }
        if !cache_time_remaining(deadline, cancelled)?.is_zero() && !cache.publish(budget) {
            cache_time_remaining(deadline, cancelled)?;
            log::warn!("prompt_cache_publication_failed");
        }
        Ok(())
    }

    fn keep_healthy_engine(
        &mut self,
        error: CorrectionError,
        deadline: Instant,
        cancelled: &AtomicBool,
    ) -> Result<(), CorrectionError> {
        let remaining = cache_time_remaining(deadline, cancelled)?;
        if error.can_reuse_server() && !remaining.is_zero() {
            let pid = self.child.id();
            if self
                .connection
                .probe(pid, remaining.min(Duration::from_secs(1)), &mut || {
                    check_running(&mut self.child, cancelled)
                })?
            {
                log::warn!("prompt_cache_preparation_failed error={error}");
                return Ok(());
            }
        }
        Err(error)
    }

    fn warmup(
        &mut self,
        prompt: &str,
        timeout: Duration,
        cancelled: &AtomicBool,
    ) -> Result<(), CorrectionError> {
        decode_warmup(self.post(CHAT_ENDPOINT, encode_warmup(prompt), timeout, cancelled)?)
    }

    pub(super) fn exchange_slot(
        &mut self,
        action: SlotAction,
        timeout: Duration,
        cancelled: &AtomicBool,
    ) -> Result<u64, CorrectionError> {
        decode_slot(
            self.post(action.endpoint(), encode_slot(), timeout, cancelled)?,
            action,
        )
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

fn capture_launch_diagnostic(command: &mut Command) -> io::Result<LaunchDiagnostic> {
    const DIAGNOSTIC_LIMIT: usize = 8192;
    let (mut reader, writer) = io::pipe()?;
    let (send, rejected) = mpsc::channel();
    let startup = Arc::new(());
    let capture = Arc::downgrade(&startup);
    thread::Builder::new().spawn(move || {
        // Read a bounded prefix during startup. Drain the pipe for the remaining lifetime.
        let mut prefix = Vec::new();
        let mut buffer = [0; 1024];
        while capture.strong_count() > 0 && prefix.len() < DIAGNOSTIC_LIMIT {
            let Ok(length) = reader.read(&mut buffer) else {
                break;
            };
            if length == 0 || capture.strong_count() == 0 {
                break;
            }
            prefix.extend_from_slice(&buffer[..length.min(DIAGNOSTIC_LIMIT - prefix.len())]);
        }
        let option_rejected = [
            b"error: invalid argument: --slot-save-path".as_slice(),
            b"error while handling argument \"--slot-save-path\"",
        ]
        .iter()
        .any(|needle| prefix.windows(needle.len()).any(|part| part == *needle));
        drop(prefix);
        let _ = send.send(option_rejected);
        let _ = io::copy(&mut reader, &mut io::sink());
    })?;
    command.stderr(writer);
    Ok(LaunchDiagnostic {
        rejected,
        _startup: startup,
    })
}

fn cache_time_remaining(
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<Duration, CorrectionError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(CorrectionError::Cancelled);
    }
    Ok(deadline.saturating_duration_since(Instant::now()))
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
