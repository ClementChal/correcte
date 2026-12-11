#[cfg(test)]
#[path = "../tests/unit/logging.rs"]
mod tests;
use std::{
    env,
    error::Error,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
};

use flexi_logger::{
    Cleanup, Criterion, FileSpec, FlexiLoggerError, Logger, LoggerHandle, Naming,
    writers::FileLogWriter,
};

use crate::i18n::Localizer;

const ROTATION_BYTES: u64 = 1024 * 1024;

pub(crate) struct Logging {
    logger: LoggerHandle,
    _lock: File,
}

impl Drop for Logging {
    fn drop(&mut self) {
        self.logger.shutdown();
    }
}

pub(crate) fn init(level: log::LevelFilter, localizer: &Localizer) -> Option<Logging> {
    let Some(directory) = log_directory() else {
        eprintln!("{}", localizer.text("log-no-directory"));
        return None;
    };
    start_in(&directory, level).unwrap_or_else(|error| {
        eprintln!("{}", localizer.with_arg("log-unavailable", "detail", error));
        None
    })
}

fn start_in(directory: &Path, level: log::LevelFilter) -> Result<Option<Logging>, Box<dyn Error>> {
    let Some(lock) = claim_log_directory(directory)? else {
        return Ok(None);
    };
    let logger = Logger::try_with_str(format!("off,correcte={level}"))?
        .log_to_writer(Box::new(file_writer(directory)?))
        .start()?;
    Ok(Some(Logging {
        logger,
        _lock: lock,
    }))
}

fn log_directory() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    let directory = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".local/state")))?
        .join("correcte/logs");

    #[cfg(target_os = "macos")]
    let directory = env::home_dir()?.join("Library/Logs/Correcte");

    #[cfg(target_os = "windows")]
    let directory = PathBuf::from(env::var_os("LOCALAPPDATA")?).join("Correcte/logs");

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    return None;

    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    directory.is_absolute().then_some(directory)
}

fn claim_log_directory(directory: &Path) -> io::Result<Option<File>> {
    fs::create_dir_all(directory)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("correcte.lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn file_writer(directory: &Path) -> Result<FileLogWriter, FlexiLoggerError> {
    FileLogWriter::builder(
        FileSpec::default()
            .directory(directory)
            .basename("correcte"),
    )
    .append()
    .rotate(
        Criterion::Size(ROTATION_BYTES),
        Naming::Numbers,
        Cleanup::KeepLogFiles(1),
    )
    .cleanup_in_background_thread(false)
    .try_build()
}
