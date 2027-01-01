use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::Instant,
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
    fn request(requests: &Sender<WorkerRequest>) -> Result<Self, PreparationError> {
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

#[derive(Default)]
struct WorkerState {
    cancelled: AtomicBool,
    pending_preparations: AtomicUsize,
}

pub(crate) struct CorrectionWorker {
    pub(crate) requests: Sender<WorkerRequest>,
    pub(crate) replies: Receiver<CorrectionReply>,
    state: Arc<WorkerState>,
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
        let state = Arc::new(WorkerState::default());
        let worker_state = Arc::clone(&state);
        let thread = thread::Builder::new().spawn(move || {
            run(
                mode,
                &mut |mode, persistence| {
                    LlamaServer::start_with_persistence(
                        &model_path,
                        &engine_program,
                        mode,
                        persistence,
                    )
                },
                engine_timeouts,
                prompt,
                &queued,
                &replies,
                &worker_state,
            );
        })?;
        Ok(Self {
            requests,
            replies: results,
            state,
            thread,
        })
    }

    pub(crate) fn is_preparing(&self) -> bool {
        self.state.pending_preparations.load(Ordering::Relaxed) != 0 && !self.thread.is_finished()
    }

    pub(crate) fn preload(&self) {
        self.state
            .pending_preparations
            .fetch_add(1, Ordering::Relaxed);
        if self.requests.send(WorkerRequest::Preload).is_err() {
            self.state
                .pending_preparations
                .fetch_sub(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn request_preparation(&self) -> Result<PreparationReply, PreparationError> {
        self.state
            .pending_preparations
            .fetch_add(1, Ordering::Relaxed);
        let reply = PreparationReply::request(&self.requests);
        if reply.is_err() {
            self.state
                .pending_preparations
                .fetch_sub(1, Ordering::Relaxed);
        }
        reply
    }

    pub(crate) fn shutdown(self) -> thread::Result<()> {
        self.state.cancelled.store(true, Ordering::Relaxed);
        let _ = self.requests.send(WorkerRequest::Shutdown);
        self.thread.join()
    }
}

fn run(
    mut mode: EngineMode,
    start: &mut impl FnMut(EngineMode, bool) -> Result<LlamaServer, CorrectionError>,
    engine_timeouts: EngineTimeouts,
    prompt: &str,
    requests: &Receiver<WorkerRequest>,
    replies: &Sender<CorrectionReply>,
    state: &WorkerState,
) {
    let cancelled = &state.cancelled;
    let mut server: Option<LlamaServer> = None;
    while let Ok(request) = requests.recv() {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let correction = match request {
            WorkerRequest::Preload | WorkerRequest::Prepare(_) => {
                let mut reply = match request {
                    WorkerRequest::Prepare(reply) => Some(reply),
                    _ => None,
                };
                let result = prepare_engine(
                    &mut server,
                    &mut mode,
                    start,
                    engine_timeouts,
                    prompt,
                    cancelled,
                    &mut reply,
                );
                state.pending_preparations.fetch_sub(1, Ordering::Relaxed);
                if let Err(error) = result {
                    if let Some(reply) = reply {
                        let _ = reply.send(Err(error));
                    } else {
                        log::warn!("engine_preload_failed error={error}");
                    }
                }
                continue;
            }
            WorkerRequest::Correct(correction) => correction,
            WorkerRequest::Shutdown => break,
        };
        let id = correction.id;
        let started_at = Instant::now();
        log::info!("correction_started request_id={id:?}");
        state.pending_preparations.fetch_add(1, Ordering::Relaxed);
        let prepared = prepare_engine(
            &mut server,
            &mut mode,
            start,
            engine_timeouts,
            prompt,
            cancelled,
            &mut None,
        );
        state.pending_preparations.fetch_sub(1, Ordering::Relaxed);
        let result = prepared.and_then(|current| {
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
                log::warn!("prompt_cache_retry_without_persistence error={error}");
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
pub(super) fn prepare_server<'a>(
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

#[cfg(test)]
#[path = "../../tests/unit/correction_worker.rs"]
mod tests;
