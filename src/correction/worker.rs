use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::session::{Correction, RequestId};

use super::{CorrectionError, EngineMode, EngineTimeouts, llama_server::LlamaServer};

pub(crate) type CorrectionReply = (RequestId, Result<String, CorrectionError>);

pub(crate) enum WorkerRequest {
    Preload,
    Prepare(Sender<Result<(), CorrectionError>>),
    Correct(Correction),
    Shutdown,
}

#[derive(Debug)]
pub(crate) enum PreparationError {
    RequestRejected,
    WorkerStopped,
    Engine(CorrectionError),
}

pub(crate) struct PreparationReply(Receiver<Result<(), CorrectionError>>);

impl PreparationReply {
    pub(crate) fn request(requests: &Sender<WorkerRequest>) -> Result<Self, PreparationError> {
        let (reply, result) = mpsc::channel();
        requests
            .send(WorkerRequest::Prepare(reply))
            .map_err(|_| PreparationError::RequestRejected)?;
        Ok(Self(result))
    }

    pub(crate) fn poll(&self) -> Option<Result<(), PreparationError>> {
        match self.0.try_recv() {
            Ok(result) => Some(result.map_err(PreparationError::Engine)),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(PreparationError::WorkerStopped)),
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}

pub(crate) struct CorrectionWorker {
    pub(crate) requests: Sender<WorkerRequest>,
    pub(crate) replies: Receiver<CorrectionReply>,
    cancelled: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl CorrectionWorker {
    pub(crate) fn start(
        model_path: PathBuf,
        engine_program: PathBuf,
        engine_timeouts: EngineTimeouts,
        prompt: &'static str,
        mode: EngineMode,
    ) -> io::Result<Self> {
        let (requests, queued) = mpsc::channel();
        let (replies, results) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let thread = thread::Builder::new().spawn(move || {
            run(
                mode,
                &mut |mode| LlamaServer::start(&model_path, &engine_program, mode),
                engine_timeouts,
                prompt,
                &queued,
                &replies,
                &worker_cancelled,
            );
        })?;
        Ok(Self {
            requests,
            replies: results,
            cancelled,
            thread,
        })
    }

    pub(crate) fn shutdown(self) -> thread::Result<()> {
        self.cancelled.store(true, Ordering::Relaxed);
        let _ = self.requests.send(WorkerRequest::Shutdown);
        self.thread.join()
    }
}

fn run(
    mut mode: EngineMode,
    start: &mut impl FnMut(EngineMode) -> Result<LlamaServer, CorrectionError>,
    engine_timeouts: EngineTimeouts,
    prompt: &str,
    requests: &Receiver<WorkerRequest>,
    replies: &Sender<CorrectionReply>,
    cancelled: &AtomicBool,
) {
    let mut server: Option<LlamaServer> = None;
    while let Ok(request) = requests.recv() {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let correction = match request {
            WorkerRequest::Preload => {
                if let Err(error) = get_or_start_server(&mut server, &mut || start(mode)) {
                    log::warn!("engine_preload_failed error={error}");
                }
                continue;
            }
            WorkerRequest::Prepare(reply) => {
                let result = prepare_engine(
                    &mut server,
                    &mut mode,
                    start,
                    engine_timeouts.startup,
                    cancelled,
                );
                let _ = reply.send(result.map(|_| ()));
                continue;
            }
            WorkerRequest::Correct(correction) => correction,
            WorkerRequest::Shutdown => break,
        };
        let id = correction.id;
        let started_at = Instant::now();
        log::info!("correction_started request_id={id:?}");
        let result = prepare_engine(
            &mut server,
            &mut mode,
            start,
            engine_timeouts.startup,
            cancelled,
        )
        .and_then(|current| {
            current.correct(prompt, &correction.text, engine_timeouts.request, cancelled)
        });
        let duration_ms = started_at.elapsed().as_millis();
        match &result {
            Ok(_) => log::info!("correction_completed request_id={id:?} duration_ms={duration_ms}"),
            Err(CorrectionError::Cancelled) => {
                log::info!("correction_cancelled request_id={id:?} duration_ms={duration_ms}");
            }
            Err(error) => log::warn!(
                "correction_failed request_id={id:?} duration_ms={duration_ms} error={error}"
            ),
        }
        if let Err(error) = &result
            && !error.can_reuse_server()
        {
            if let Some(current) = server.as_mut()
                && let Ok(Some(status)) = current.exit_status()
            {
                use_cpu_after_failure(&mut mode, &CorrectionError::ServerExited(status));
            }
            server.take();
            use_cpu_after_failure(&mut mode, error);
        }
        if replies.send((id, result)).is_err() {
            break;
        }
    }
}

fn use_cpu_after_failure(mode: &mut EngineMode, error: &CorrectionError) -> bool {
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

fn prepare_engine<'a>(
    server: &'a mut Option<LlamaServer>,
    mode: &mut EngineMode,
    start: &mut impl FnMut(EngineMode) -> Result<LlamaServer, CorrectionError>,
    timeout: Duration,
    cancelled: &AtomicBool,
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
    let result = prepare_server(server, &mut || start(*mode), timeout, cancelled).map(|_| ());
    if let Err(error) = &result
        && !cancelled.load(Ordering::Relaxed)
        && use_cpu_after_failure(mode, error)
    {
        // The CPU gets a fresh deadline even when automatic startup used its entire budget.
        return prepare_server(server, &mut || start(*mode), timeout, cancelled);
    }
    result?;
    Ok(server.as_mut().expect("ready server exists"))
}

pub(super) fn prepare_server<'a>(
    server: &'a mut Option<LlamaServer>,
    start: &mut impl FnMut() -> Result<LlamaServer, CorrectionError>,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<&'a mut LlamaServer, CorrectionError> {
    const MAX_ATTEMPTS: usize = 3;
    let deadline = Instant::now() + timeout;
    for attempt in 1..=MAX_ATTEMPTS {
        if cancelled.load(Ordering::Relaxed) {
            server.take();
            return Err(CorrectionError::Cancelled);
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
                log::warn!("engine_preparation_failed error={error}");
                server.take();
                if !matches!(error, CorrectionError::EndpointInUse) || attempt == MAX_ATTEMPTS {
                    return Err(error);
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

#[cfg(test)]
#[path = "../../tests/unit/correction_worker.rs"]
mod tests;
