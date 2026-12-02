use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
};

use crate::{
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
    pub(crate) fn start(model_path: PathBuf) -> io::Result<(Self, Receiver<CorrectionReply>)> {
        let (requests, queued) = mpsc::channel();
        let (replies, results) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let thread = thread::Builder::new().spawn(move || {
            run(&model_path, &queued, &replies, &worker_cancelled);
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
                let _ = get_or_start_server(&mut server, model_path);
                continue;
            }
            WorkerRequest::Correct(correction) => correction,
            WorkerRequest::Shutdown => break,
        };
        let result = get_or_start_server(&mut server, model_path)
            .and_then(|server| server.correct(&correction.text, cancelled));
        if result
            .as_ref()
            .is_err_and(|error| !error.can_reuse_server())
        {
            server.take();
        }
        if replies.send((correction.id, result)).is_err() {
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
