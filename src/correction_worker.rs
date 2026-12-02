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

pub(crate) struct CorrectionWorker {
    pub(crate) requests: Sender<Option<Correction>>,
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
        let _ = self.requests.send(None);
        self.thread.join()
    }
}

fn run(
    model_path: &Path,
    requests: &Receiver<Option<Correction>>,
    replies: &Sender<CorrectionReply>,
    cancelled: &AtomicBool,
) {
    let mut server: Option<LlamaServer> = None;
    while let Ok(Some(correction)) = requests.recv() {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let result = correct(&mut server, model_path, &correction.text, cancelled);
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

fn correct(
    server: &mut Option<LlamaServer>,
    model_path: &Path,
    text: &str,
    cancelled: &AtomicBool,
) -> Result<String, CorrectionError> {
    if let Some(server) = server
        && server.exit_status()?.is_none()
    {
        return server.correct(text, cancelled);
    }
    server
        .insert(LlamaServer::start(model_path)?)
        .correct(text, cancelled)
}
