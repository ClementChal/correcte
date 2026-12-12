use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::session::{Correction, RequestId};

use super::{
    EngineTimeouts,
    llama_server::{CorrectionError, LlamaServer},
};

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
        engine_timeouts: EngineTimeouts,
        prompt: &'static str,
    ) -> io::Result<Self> {
        let (requests, queued) = mpsc::channel();
        let (replies, results) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let thread = thread::Builder::new().spawn(move || {
            run(
                &model_path,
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
    model_path: &Path,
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
                if let Err(error) = get_or_start_server(&mut server, model_path) {
                    log::warn!("engine_preload_failed error={}", error.category());
                }
                continue;
            }
            WorkerRequest::Prepare(reply) => {
                let result =
                    prepare_server(&mut server, model_path, engine_timeouts.startup, cancelled);
                let _ = reply.send(result);
                continue;
            }
            WorkerRequest::Correct(correction) => correction,
            WorkerRequest::Shutdown => break,
        };
        let id = correction.id;
        let started_at = Instant::now();
        log::info!("correction_started request_id={id:?}");
        let result = get_or_start_server(&mut server, model_path).and_then(|server| {
            server.correct(prompt, &correction.text, engine_timeouts, cancelled)
        });
        let duration_ms = started_at.elapsed().as_millis();
        match &result {
            Ok(_) => log::info!("correction_completed request_id={id:?} duration_ms={duration_ms}"),
            Err(CorrectionError::Cancelled) => {
                log::info!("correction_cancelled request_id={id:?} duration_ms={duration_ms}");
            }
            Err(error) => log::warn!(
                "correction_failed request_id={id:?} duration_ms={duration_ms} error={}",
                error.category()
            ),
        }
        if result
            .as_ref()
            .is_err_and(|error| !error.can_reuse_server())
        {
            server.take();
        }
        if replies.send((id, result)).is_err() {
            break;
        }
    }
}

pub(super) fn prepare_server(
    server: &mut Option<LlamaServer>,
    model_path: &Path,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<(), CorrectionError> {
    let result = get_or_start_server(server, model_path)
        .and_then(|current| current.wait_until_ready(timeout, cancelled));
    if let Err(error) = &result {
        log::warn!("engine_preparation_failed error={}", error.category());
        server.take();
    }
    result
}

fn get_or_start_server<'a>(
    server: &'a mut Option<LlamaServer>,
    model_path: &Path,
) -> Result<&'a mut LlamaServer, CorrectionError> {
    if let Some(current) = server.as_mut()
        && current.exit_status()?.is_some()
    {
        server.take();
    }
    match server {
        Some(current) => Ok(current),
        None => Ok(server.insert(LlamaServer::start(model_path)?)),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/correction_worker.rs"]
mod tests;
