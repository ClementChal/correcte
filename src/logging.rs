#[cfg(test)]
#[path = "../tests/unit/logging.rs"]
mod tests;
use std::{
    error::Error,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::Path,
};

use flexi_logger::{
    Cleanup, Criterion, FileSpec, FlexiLoggerError, Logger, LoggerHandle, Naming,
    writers::FileLogWriter,
};

use crate::i18n::Localizer;

const ROTATION_BYTES: u64 = 1024 * 1024;

pub(crate) struct Logging {
    logger: LoggerHandle,
    _lock: DirectoryLock,
}

struct DirectoryLock(File);

impl Drop for DirectoryLock {
    fn drop(&mut self) {
        // A forked child can briefly retain the descriptor until exec.
        let _ = self.0.unlock();
    }
}

impl Drop for Logging {
    fn drop(&mut self) {
        self.logger.shutdown();
    }
}

pub(crate) fn init(
    directory: Option<&Path>,
    level: log::LevelFilter,
    localizer: &Localizer,
) -> Option<Logging> {
    let Some(directory) = directory else {
        eprintln!("{}", localizer.text("log-no-directory"));
        return None;
    };
    start_in(directory, level).unwrap_or_else(|error| {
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

fn claim_log_directory(directory: &Path) -> io::Result<Option<DirectoryLock>> {
    fs::create_dir_all(directory)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("correcte.lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(DirectoryLock(lock))),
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
