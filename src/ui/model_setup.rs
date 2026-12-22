use std::{mem, path::PathBuf};

use crate::{
    correction::{CorrectionWorker, EngineMode, EngineTimeouts, PreparationReply},
    i18n::Localizer,
    model::{DownloadError, DownloadStatus, ModelDownload},
};

use super::{error_messages, stop_correction_worker, view::ModelView};

pub(super) struct ModelSetup {
    destination: PathBuf,
    engine_program: PathBuf,
    mode: EngineMode,
    phase: Option<Phase>,
}

enum Phase {
    Waiting,
    Download {
        task: ModelDownload,
        status: DownloadStatus,
    },
    Engine {
        worker: CorrectionWorker,
        reply: PreparationReply,
    },
    DownloadFailed,
    EngineFailed(Option<CorrectionWorker>),
}

impl ModelSetup {
    pub(super) fn new(destination: PathBuf, engine_program: PathBuf, mode: EngineMode) -> Self {
        Self {
            destination,
            engine_program,
            mode,
            phase: Some(Phase::Waiting),
        }
    }

    pub(super) fn start_attempt(
        &mut self,
        view: &mut ModelView,
        timeouts: EngineTimeouts,
        prompt: &'static str,
        localizer: &Localizer,
    ) {
        self.phase = Some(match self.phase.take() {
            Some(Phase::Waiting | Phase::DownloadFailed) => {
                set_stage(view, "model-download-preparing", false, localizer);
                match ModelDownload::start(self.destination.clone()) {
                    Ok(task) => {
                        log::info!("model_download_started");
                        Phase::Download {
                            task,
                            status: DownloadStatus::Preparing,
                        }
                    }
                    Err(error) => download_failed(view, error, localizer),
                }
            }
            Some(Phase::EngineFailed(Some(worker))) => {
                Self::prepare_engine(view, worker, localizer)
            }
            Some(Phase::EngineFailed(None)) => Self::start_engine(
                view,
                self.destination.clone(),
                self.engine_program.clone(),
                self.mode,
                timeouts,
                prompt,
                localizer,
            ),
            phase => {
                self.phase = phase;
                return;
            }
        });
    }

    pub(super) fn poll(
        &mut self,
        view: &mut ModelView,
        timeouts: EngineTimeouts,
        prompt: &'static str,
        localizer: &Localizer,
    ) -> Option<CorrectionWorker> {
        self.phase = Some(match self.phase.take()? {
            Phase::Download { task, status } if !task.is_finished() => {
                let current = task.status();
                if mem::discriminant(&status) != mem::discriminant(&current) {
                    match current {
                        DownloadStatus::Preparing => (),
                        DownloadStatus::Downloading(_) => {
                            set_stage(view, "model-downloading", true, localizer);
                        }
                        DownloadStatus::Verifying => {
                            set_stage(view, "model-verifying", true, localizer);
                            view.progress = Some(1.0);
                        }
                    }
                }
                if let DownloadStatus::Downloading(progress) = current {
                    view.progress = Some(progress);
                }
                Phase::Download {
                    task,
                    status: current,
                }
            }
            Phase::Download { task, .. } => match task.finish() {
                Ok(path) => {
                    log::info!("model_download_completed");
                    Self::start_engine(
                        view,
                        path,
                        self.engine_program.clone(),
                        self.mode,
                        timeouts,
                        prompt,
                        localizer,
                    )
                }
                Err(error) => download_failed(view, error, localizer),
            },
            Phase::Engine { worker, reply } => match reply.poll() {
                None => Phase::Engine { worker, reply },
                Some(Ok(())) => return Some(worker),
                Some(Err(error)) => engine_failed(
                    view,
                    error_messages::preparation_error(error, localizer),
                    Some(worker),
                ),
            },
            phase => phase,
        });
        None
    }

    fn start_engine(
        view: &mut ModelView,
        path: PathBuf,
        engine_program: PathBuf,
        mode: EngineMode,
        timeouts: EngineTimeouts,
        prompt: &'static str,
        localizer: &Localizer,
    ) -> Phase {
        let worker = match CorrectionWorker::start(path, engine_program, timeouts, prompt, mode) {
            Ok(worker) => worker,
            Err(error) => {
                return engine_failed(
                    view,
                    error_messages::worker_start_error(&error, localizer),
                    None,
                );
            }
        };
        Self::prepare_engine(view, worker, localizer)
    }

    fn prepare_engine(
        view: &mut ModelView,
        worker: CorrectionWorker,
        localizer: &Localizer,
    ) -> Phase {
        set_stage(view, "model-engine-starting", false, localizer);
        match PreparationReply::request(&worker.requests) {
            Ok(reply) => Phase::Engine { worker, reply },
            Err(error) => {
                stop_correction_worker(worker);
                engine_failed(
                    view,
                    error_messages::preparation_error(error, localizer),
                    None,
                )
            }
        }
    }

    pub(super) fn shutdown(self) {
        match self.phase {
            Some(Phase::Download { task, .. }) => task.cancel(),
            Some(Phase::Engine { worker, .. } | Phase::EngineFailed(Some(worker))) => {
                stop_correction_worker(worker)
            }
            _ => (),
        }
    }
}

fn set_stage(view: &mut ModelView, message: &str, show_progress: bool, localizer: &Localizer) {
    view.error = false;
    view.progress = show_progress.then_some(view.progress.unwrap_or_default());
    view.status = localizer.text(message);
}

fn download_failed(view: &mut ModelView, error: DownloadError, localizer: &Localizer) -> Phase {
    show_failure(view, error_messages::download_error(error, localizer));
    Phase::DownloadFailed
}

fn engine_failed(view: &mut ModelView, error: String, worker: Option<CorrectionWorker>) -> Phase {
    show_failure(view, error);
    Phase::EngineFailed(worker)
}

fn show_failure(view: &mut ModelView, error: String) {
    view.progress = None;
    view.error = true;
    view.status = error;
}
