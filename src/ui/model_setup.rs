use std::{mem, path::PathBuf};

use crate::{
    correction::{CorrectionWorker, EngineMode, EngineTimeouts, PreparationReply},
    i18n::Localizer,
    model::{DownloadError, DownloadStatus, ModelDownload},
};

use super::{Editor, error_messages, stop_correction_worker};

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
    pub(super) fn new(
        editor: &Editor,
        destination: PathBuf,
        engine_program: PathBuf,
        mode: EngineMode,
        localizer: &Localizer,
    ) -> Self {
        editor.set_model_setup_required(true);
        editor.set_model_status(localizer.text("model-setup-waiting").into());
        Self {
            destination,
            engine_program,
            mode,
            phase: Some(Phase::Waiting),
        }
    }

    pub(super) fn start_attempt(
        &mut self,
        editor: &Editor,
        timeouts: EngineTimeouts,
        prompt: &'static str,
        localizer: &Localizer,
    ) {
        self.phase = Some(match self.phase.take() {
            Some(Phase::Waiting | Phase::DownloadFailed) => {
                editor.set_download_progress(0.0);
                set_stage(editor, "model-download-preparing", false, localizer);
                match ModelDownload::start(self.destination.clone()) {
                    Ok(task) => {
                        log::info!("model_download_started");
                        Phase::Download {
                            task,
                            status: DownloadStatus::Preparing,
                        }
                    }
                    Err(error) => download_failed(editor, error, localizer),
                }
            }
            Some(Phase::EngineFailed(Some(worker))) => {
                Self::prepare_engine(editor, worker, localizer)
            }
            Some(Phase::EngineFailed(None)) => Self::start_engine(
                editor,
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
        editor: &Editor,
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
                            set_stage(editor, "model-downloading", true, localizer);
                        }
                        DownloadStatus::Verifying => {
                            set_stage(editor, "model-verifying", true, localizer);
                            editor.set_download_progress(1.0);
                        }
                    }
                }
                if let DownloadStatus::Downloading(progress) = current {
                    editor.set_download_progress(progress);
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
                        editor,
                        path,
                        self.engine_program.clone(),
                        self.mode,
                        timeouts,
                        prompt,
                        localizer,
                    )
                }
                Err(error) => download_failed(editor, error, localizer),
            },
            Phase::Engine { worker, reply } => match reply.poll() {
                None => Phase::Engine { worker, reply },
                Some(Ok(())) => return Some(worker),
                Some(Err(error)) => engine_failed(
                    editor,
                    error_messages::preparation_error(error, localizer),
                    Some(worker),
                ),
            },
            phase => phase,
        });
        None
    }

    fn start_engine(
        editor: &Editor,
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
                    editor,
                    error_messages::worker_start_error(&error, localizer),
                    None,
                );
            }
        };
        Self::prepare_engine(editor, worker, localizer)
    }

    fn prepare_engine(editor: &Editor, worker: CorrectionWorker, localizer: &Localizer) -> Phase {
        set_stage(editor, "model-engine-starting", false, localizer);
        match PreparationReply::request(&worker.requests) {
            Ok(reply) => Phase::Engine { worker, reply },
            Err(error) => {
                stop_correction_worker(worker);
                engine_failed(
                    editor,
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

fn set_stage(editor: &Editor, message: &str, show_progress: bool, localizer: &Localizer) {
    editor.set_model_setup_error(false);
    editor.set_show_model_progress(show_progress);
    editor.set_model_status(localizer.text(message).into());
    editor.invoke_focus_setup();
}

fn download_failed(editor: &Editor, error: DownloadError, localizer: &Localizer) -> Phase {
    show_failure(editor, error_messages::download_error(error, localizer));
    Phase::DownloadFailed
}

fn engine_failed(editor: &Editor, error: String, worker: Option<CorrectionWorker>) -> Phase {
    show_failure(editor, error);
    Phase::EngineFailed(worker)
}

fn show_failure(editor: &Editor, error: String) {
    editor.set_show_model_progress(false);
    editor.set_model_setup_error(true);
    editor.set_model_status(error.into());
    editor.invoke_focus_setup();
}
