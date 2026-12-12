use std::io::{self, ErrorKind};

use crate::{
    correction::{CorrectionError, PreparationError},
    i18n::Localizer,
    model_download::DownloadError,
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
    localizer.text(match error {
        CorrectionError::InvalidModelPath => "correction-invalid-model-path",
        CorrectionError::SocketDirectory(error) => {
            return localizer.with_arg("correction-socket-directory-failed", "detail", error);
        }
        CorrectionError::StartServer(error) if error.kind() == ErrorKind::NotFound => {
            "correction-engine-missing"
        }
        CorrectionError::StartServer(error) => {
            return localizer.with_arg("correction-engine-start-failed", "detail", error);
        }
        CorrectionError::MonitorServer(error) => {
            return localizer.with_arg("correction-engine-monitor-failed", "detail", error);
        }
        CorrectionError::ServerExited(status) => {
            return localizer.with_arg("correction-engine-exited", "detail", status);
        }
        CorrectionError::MissingCurl => "correction-curl-missing",
        CorrectionError::CurlIo(error) => {
            return localizer.with_arg("correction-io-failed", "detail", error);
        }
        CorrectionError::StartupTimeout => "correction-startup-timeout",
        CorrectionError::RequestTimeout => "correction-request-timeout",
        CorrectionError::Http => "correction-http-error",
        CorrectionError::InvalidResponse => "correction-invalid-response",
        CorrectionError::IncompleteResponse => "correction-incomplete-response",
        CorrectionError::CurlExited(status) => {
            return localizer.with_arg("correction-communication-failed", "detail", status);
        }
        CorrectionError::WorkerStopped => "correction-worker-stopped",
        CorrectionError::Cancelled => "correction-cancelled",
    })
}
