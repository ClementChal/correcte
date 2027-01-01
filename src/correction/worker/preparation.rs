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

pub(super) struct EngineOptions {
    pub(super) mode: EngineMode,
    pub(super) persistence: bool,
}

pub(super) fn prepare_engine<'a>(
    server: &'a mut Option<LlamaServer>,
    options: &mut EngineOptions,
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
                use_cpu_after_failure(&mut options.mode, &CorrectionError::ServerExited(status));
            }
            Ok(None) => (),
            Err(error) => {
                server.take();
                return Err(error);
            }
        }
    }
    loop {
        let ready = prepare_server_until(
            server,
            &mut || start(options.mode, options.persistence),
            Instant::now() + timeouts.startup,
            cancelled,
        );
        let (error, cache_failed) = match ready {
            Ok(current) => {
                if cancelled.load(Ordering::Relaxed) {
                    server.take();
                    return Err(CorrectionError::Cancelled);
                }
                if let Some(reply) = reply.take() {
                    let _ = reply.send(Ok(()));
                }
                match current.prepare_prompt_cache(
                    prompt,
                    Instant::now() + timeouts.request,
                    cancelled,
                ) {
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
        if cache_failed && options.persistence {
            log::warn!(
                "prompt_cache_retry_without_persistence mode={:?} error={error} startup_budget_ms={}",
                options.mode,
                timeouts.startup.as_millis()
            );
            options.persistence = false;
        } else if !use_cpu_after_failure(&mut options.mode, &error) {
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
                // A closed engine cannot tell us whether the cache flag caused its exit.
                let cache_enabled_exit = matches!(error, CorrectionError::ServerExited(_))
                    && server
                        .as_ref()
                        .is_some_and(|current| current.prompt_cache_launch.is_some());
                log::warn!("engine_preparation_failed error={error}");
                server.take();
                if !matches!(error, CorrectionError::EndpointInUse) || attempt == MAX_ATTEMPTS {
                    return Err((error, cache_enabled_exit));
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
