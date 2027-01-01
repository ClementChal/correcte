mod preparation;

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

#[cfg(test)]
pub(super) use self::preparation::prepare_server;
use self::preparation::{prepare_engine, use_cpu_after_failure};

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

#[cfg(test)]
#[path = "../../tests/unit/correction_worker.rs"]
mod tests;
