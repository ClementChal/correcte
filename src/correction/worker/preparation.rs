use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    time::Instant,
};

use crate::correction::{CorrectionError, EngineMode, EngineTimeouts, llama_server::LlamaServer};

pub(super) fn use_cpu_after_failure(mode: &mut EngineMode, error: &CorrectionError) -> bool {
    // A disconnected socket can become observable before the engine's exit status.
    let should_use_cpu = match error {
        CorrectionError::ServerExited(_)
        | CorrectionError::StartupTimeout
        | CorrectionError::RequestTimeout
        | CorrectionError::EndpointUnavailable => true,
        CorrectionError::TransportIo(error) => matches!(
            error.kind(),
            io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::NotConnected
                | io::ErrorKind::UnexpectedEof
        ),
        _ => false,
    };
    if *mode == EngineMode::Auto && should_use_cpu {
        *mode = EngineMode::Cpu;
        log::warn!("engine_fallback mode=Cpu error={error}");
        true
    } else {
        false
    }
}

pub(super) fn prepare_engine<'a>(
    server: &'a mut Option<LlamaServer>,
    mode: &mut EngineMode,
    start: &mut impl FnMut(EngineMode, bool) -> Result<LlamaServer, CorrectionError>,
    timeouts: EngineTimeouts,
    prompt: &str,
    cancelled: &AtomicBool,
    reply: &mut Option<Sender<Result<(), CorrectionError>>>,
) -> Result<&'a mut LlamaServer, CorrectionError> {
    if cancelled.load(Ordering::Relaxed) {
        server.take();
        return Err(CorrectionError::Cancelled);
    }
    // Preserve a preloaded engine's exit before get_or_start_server discards it.
    if let Some(current) = server.as_mut() {
        match current.exit_status() {
            Ok(Some(status)) => {
                server.take();
                use_cpu_after_failure(mode, &CorrectionError::ServerExited(status));
            }
            Ok(None) => (),
            Err(error) => {
                server.take();
                return Err(error);
            }
        }
    }
    let mut persistence = true;
    loop {
        let started = Instant::now();
        let preparation_deadline = started + timeouts.startup + timeouts.request;
        let mut remaining_startup = timeouts.startup;
        let error = loop {
            let started = Instant::now();
            let deadline = (started + remaining_startup).min(preparation_deadline);
            let ready = prepare_server_until(
                server,
                &mut || start(*mode, persistence),
                deadline,
                cancelled,
            );
            remaining_startup = remaining_startup.saturating_sub(started.elapsed());
            let (error, cache_failed) = match ready {
                Ok(current) => {
                    if cancelled.load(Ordering::Relaxed) {
                        server.take();
                        return Err(CorrectionError::Cancelled);
                    }
                    if let Some(reply) = reply.take() {
                        let _ = reply.send(Ok(()));
                    }
                    let deadline = (Instant::now() + timeouts.request).min(preparation_deadline);
                    match current.prepare_prompt_cache(prompt, deadline, cancelled) {
                        Ok(()) if !cancelled.load(Ordering::Relaxed) => {
                            return Ok(server.as_mut().expect("ready server exists"));
                        }
                        Ok(()) => (CorrectionError::Cancelled, false),
                        Err(error) => (error, true),
                    }
                }
                Err(failure) => failure,
            };
            server.take();
            if cancelled.load(Ordering::Relaxed) || matches!(error, CorrectionError::Cancelled) {
                return Err(CorrectionError::Cancelled);
            }
            if cache_failed && persistence {
                log::warn!(
                    "prompt_cache_retry_without_persistence mode={mode:?} error={error} remaining_startup_ms={} remaining_preparation_ms={}",
                    remaining_startup.as_millis(),
                    preparation_deadline
                        .saturating_duration_since(Instant::now())
                        .as_millis()
                );
                persistence = false;
            } else {
                break error;
            }
        };
        // The CPU gets a fresh deadline even when automatic startup used its entire budget.
        if !use_cpu_after_failure(mode, &error) {
            return Err(error);
        }
    }
}

#[cfg(test)]
pub(in crate::correction) fn prepare_server<'a>(
    server: &'a mut Option<LlamaServer>,
    start: &mut impl FnMut() -> Result<LlamaServer, CorrectionError>,
    timeout: std::time::Duration,
    cancelled: &AtomicBool,
) -> Result<&'a mut LlamaServer, CorrectionError> {
    prepare_server_until(server, start, Instant::now() + timeout, cancelled)
        .map_err(|(error, _)| error)
}

fn prepare_server_until<'a>(
    server: &'a mut Option<LlamaServer>,
    start: &mut impl FnMut() -> Result<LlamaServer, CorrectionError>,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<&'a mut LlamaServer, (CorrectionError, bool)> {
    const MAX_ATTEMPTS: usize = 3;
    for attempt in 1..=MAX_ATTEMPTS {
        if cancelled.load(Ordering::Relaxed) {
            server.take();
            return Err((CorrectionError::Cancelled, false));
        }
        if Instant::now() >= deadline {
            server.take();
            return Err((CorrectionError::StartupTimeout, false));
        }
        let result = get_or_start_server(server, start).and_then(|current| {
            current.wait_until_ready(
                deadline.saturating_duration_since(Instant::now()),
                cancelled,
            )
        });
        match result {
            Ok(()) => return Ok(server.as_mut().expect("ready server exists")),
            Err(error) => {
                let cache_rejected = matches!(error, CorrectionError::ServerExited(_))
                    && !cancelled.load(Ordering::Relaxed)
                    && server
                        .as_mut()
                        .is_some_and(|current| current.rejected_cache_option(deadline));
                log::warn!("engine_preparation_failed error={error}");
                server.take();
                if !matches!(error, CorrectionError::EndpointInUse) || attempt == MAX_ATTEMPTS {
                    return Err((error, cache_rejected));
                }
            }
        }
    }
    unreachable!("preparation returns on the last attempt")
}

fn get_or_start_server<'a>(
    server: &'a mut Option<LlamaServer>,
    start: &mut impl FnMut() -> Result<LlamaServer, CorrectionError>,
) -> Result<&'a mut LlamaServer, CorrectionError> {
    if let Some(current) = server.as_mut()
        && current.exit_status()?.is_some()
    {
        server.take();
    }
    match server {
        Some(current) => Ok(current),
        None => Ok(server.insert(start()?)),
    }
}
