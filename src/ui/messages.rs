use std::io::ErrorKind;

use crate::{i18n::Localizer, llama_server::CorrectionError, model_download::DownloadError};

pub(super) fn download_error(error: DownloadError, localizer: &Localizer) -> String {
    localizer.text(match error {
        DownloadError::Cancelled => "download-cancelled",
        DownloadError::Transfer => "download-transfer-failed",
        DownloadError::Integrity => "download-invalid-model",
        DownloadError::LocalFile => "download-save-failed",
        DownloadError::WorkerStopped => "download-worker-stopped",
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
