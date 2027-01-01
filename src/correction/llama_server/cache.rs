use std::{
    io::{self, Read},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::correction::{
    CorrectionError,
    prompt_cache::CacheIoBudget,
    protocol::{CHAT_ENDPOINT, SlotAction, decode_slot, decode_warmup, encode_slot, encode_warmup},
};

use super::{LaunchDiagnostic, LlamaServer, check_running};

impl LlamaServer {
    pub(in crate::correction) fn rejected_cache_option(&mut self, deadline: Instant) -> bool {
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

    pub(in crate::correction) fn prepare_prompt_cache(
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
            log::info!("prompt_cache_skipped reason=directory_unavailable");
            return Ok(());
        };
        if let Err(error) = cache.check_inputs() {
            log::warn!(
                "prompt_cache_skipped reason=input_identity error_kind={:?}",
                error.kind()
            );
            return Ok(());
        }
        let budget = CacheIoBudget {
            deadline,
            cancelled,
        };
        let staged_slot = cache.prepare_restore(budget);
        let remaining = cache_time_remaining(deadline, cancelled)?;
        if remaining.is_zero() {
            return Ok(());
        }
        if staged_slot {
            return self.restore_slot(remaining, budget);
        }
        if let Err(error) =
            log_cache_request("warmup", || self.warmup(prompt, remaining, cancelled))
        {
            return self.keep_healthy_engine(error, deadline, cancelled);
        }
        let remaining = cache_time_remaining(deadline, cancelled)?;
        if remaining.is_zero() {
            return Ok(());
        }
        if let Err(error) = log_cache_request("save_slot", || {
            self.exchange_slot(SlotAction::Save, remaining, cancelled)
        }) {
            return self.keep_healthy_engine(error, deadline, cancelled);
        }
        if !cache_time_remaining(deadline, cancelled)?.is_zero() && !cache.publish(budget) {
            cache_time_remaining(deadline, cancelled)?;
        }
        Ok(())
    }

    fn restore_slot(
        &mut self,
        timeout: Duration,
        budget: CacheIoBudget<'_>,
    ) -> Result<(), CorrectionError> {
        let action = SlotAction::Restore;
        let mut unsupported = false;
        let restored = log_cache_request("restore", || {
            let response =
                self.post(action.endpoint(), encode_slot(), timeout, budget.cancelled)?;
            unsupported = matches!(response.status, 404 | 501);
            decode_slot(response, action)
        });
        if unsupported {
            return self.keep_healthy_engine(
                CorrectionError::Http,
                budget.deadline,
                budget.cancelled,
            );
        }
        // A restore can fail after modifying the slot.
        restored.map(|_| ())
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

    pub(in crate::correction) fn exchange_slot(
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
}

fn log_cache_request<T>(
    stage: &str,
    operation: impl FnOnce() -> Result<T, CorrectionError>,
) -> Result<T, CorrectionError> {
    let started = Instant::now();
    log::info!("prompt_cache_request_started stage={stage}");
    let result = operation();
    let duration_ms = started.elapsed().as_millis();
    match &result {
        Ok(_) => log::info!(
            "prompt_cache_request_finished stage={stage} outcome=ok duration_ms={duration_ms}"
        ),
        Err(error) => log::warn!(
            "prompt_cache_request_finished stage={stage} outcome=failed error={error} duration_ms={duration_ms}"
        ),
    }
    result
}

pub(super) fn capture_launch_diagnostic(command: &mut Command) -> io::Result<LaunchDiagnostic> {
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
