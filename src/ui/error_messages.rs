use std::io;

use crate::{
    correction::{CorrectionError, CorrectionErrorCategory, PreparationError},
    i18n::Localizer,
    model::DownloadError,
};

pub(super) fn download_error(error: DownloadError, localizer: &Localizer) -> String {
    log::warn!("model_download_failed error={}", error.category());
    localizer.text(match error {
        DownloadError::Cancelled => "download-cancelled",
        DownloadError::Transfer => "download-transfer-failed",
        DownloadError::Integrity => "download-invalid-model",
        DownloadError::LocalFile => "download-save-failed",
        DownloadError::WorkerStart(error) => {
            log::warn!("model_download_worker_start_failed kind={:?}", error.kind());
            "model-download-start-failed"
        }
        DownloadError::WorkerStopped => "download-worker-stopped",
    })
}

pub(super) fn worker_start_error(error: &io::Error, localizer: &Localizer) -> String {
    log::error!("correction_worker_start_failed error={:?}", error.kind());
    localizer.with_arg("correction-worker-start-failed", "detail", error)
}

pub(super) fn preparation_error(error: PreparationError, localizer: &Localizer) -> String {
    localizer.text(match error {
        PreparationError::RequestRejected => {
            log::warn!("engine_preparation_failed error=request_rejected");
            "model-preparation-request-rejected"
        }
        PreparationError::WorkerStopped => {
            log::warn!("engine_preparation_failed error=worker_stopped");
            "model-preparation-worker-stopped"
        }
        PreparationError::Engine(error) => return correction_error(&error, localizer),
    })
}

pub(super) fn correction_error(error: &CorrectionError, localizer: &Localizer) -> String {
    use CorrectionErrorCategory::*;
    let key = match error.category() {
        InvalidModelPath => "correction-invalid-model-path",
        EngineMissing => "correction-engine-missing",
        EngineStart => "correction-engine-start-failed",
        EngineMonitor => "correction-engine-monitor-failed",
        EngineExited => "correction-engine-exited",
        Communication => "correction-communication-failed",
        StartupTimeout => "correction-startup-timeout",
        RequestTimeout => "correction-request-timeout",
        Http => "correction-http-error",
        InvalidResponse => "correction-invalid-response",
        IncompleteResponse => "correction-incomplete-response",
        WorkerStopped => "correction-worker-stopped",
        Cancelled => "correction-cancelled",
    };
    localizer.with_arg(key, "detail", error)
}
