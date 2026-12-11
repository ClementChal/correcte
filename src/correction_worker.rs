use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::Instant,
};

use crate::{
    config::EngineTimeouts,
    llama_server::{CorrectionError, LlamaServer},
    session::{Correction, RequestId},
};

pub(crate) type CorrectionReply = (RequestId, Result<String, CorrectionError>);

pub(crate) enum WorkerRequest {
    Preload,
    Correct(Correction),
    Shutdown,
}

pub(crate) struct CorrectionWorker {
    pub(crate) requests: Sender<WorkerRequest>,
    cancelled: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl CorrectionWorker {
    pub(crate) fn start(
        model_path: PathBuf,
        engine_timeouts: EngineTimeouts,
        prompt: &'static str,
    ) -> io::Result<(Self, Receiver<CorrectionReply>)> {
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
        Ok((
            Self {
                requests,
                cancelled,
                thread,
            },
            results,
        ))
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
