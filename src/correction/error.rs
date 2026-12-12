use std::{fmt, io, process::ExitStatus};

#[derive(Debug)]
pub(crate) enum CorrectionError {
    InvalidModelPath,
    StartServer(io::Error),
    MonitorServer(io::Error),
    ServerExited(ExitStatus),
    Cancelled,
    WorkerStopped,
    TransportIo(io::Error),
    EndpointUnavailable,
    EndpointInUse,
    StartupTimeout,
    RequestTimeout,
    Http,
    InvalidResponse,
    IncompleteResponse,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CorrectionErrorCategory {
    InvalidModelPath,
    EngineMissing,
    EngineStart,
    EngineMonitor,
    EngineExited,
    Communication,
    Cancelled,
    WorkerStopped,
    StartupTimeout,
    RequestTimeout,
    Http,
    InvalidResponse,
    IncompleteResponse,
}

impl CorrectionError {
    pub(crate) fn category(&self) -> CorrectionErrorCategory {
        use CorrectionErrorCategory as Category;

        match self {
            Self::InvalidModelPath => Category::InvalidModelPath,
            Self::StartServer(error) if error.kind() == io::ErrorKind::NotFound => {
                Category::EngineMissing
            }
            Self::StartServer(_) => Category::EngineStart,
            Self::MonitorServer(_) => Category::EngineMonitor,
            Self::ServerExited(_) => Category::EngineExited,
            Self::Cancelled => Category::Cancelled,
            Self::WorkerStopped => Category::WorkerStopped,
            Self::StartupTimeout => Category::StartupTimeout,
            Self::RequestTimeout => Category::RequestTimeout,
            Self::Http => Category::Http,
            Self::InvalidResponse => Category::InvalidResponse,
            Self::IncompleteResponse => Category::IncompleteResponse,
            _ => Category::Communication,
        }
    }

    pub(super) fn can_reuse_server(&self) -> bool {
        matches!(
            self,
            Self::Http | Self::InvalidResponse | Self::IncompleteResponse
        )
    }
}

impl fmt::Display for CorrectionErrorCategory {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::InvalidModelPath => "invalid_model_path",
            Self::EngineMissing => "server_not_found",
            Self::EngineStart => "server_start",
            Self::EngineMonitor => "server_monitor",
            Self::EngineExited => "server_exited",
            Self::Communication => "communication",
            Self::Cancelled => "cancelled",
            Self::WorkerStopped => "worker_stopped",
            Self::StartupTimeout => "startup_timeout",
            Self::RequestTimeout => "request_timeout",
            Self::Http => "http",
            Self::InvalidResponse => "invalid_response",
            Self::IncompleteResponse => "incomplete_response",
        })
    }
}

impl fmt::Display for CorrectionError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Only native error kinds/status codes and category names are emitted in logs.
        write!(out, "{}", self.category())?;
        match self {
            Self::StartServer(cause) | Self::MonitorServer(cause) | Self::TransportIo(cause) => {
                write!(out, " kind={:?}", cause.kind())
            }
            Self::ServerExited(status) => write!(out, " status={status}"),
            _ => Ok(()),
        }
    }
}

impl std::error::Error for CorrectionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::StartServer(cause) | Self::MonitorServer(cause) | Self::TransportIo(cause) => {
                Some(cause)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/correction/error.rs"]
mod tests;
