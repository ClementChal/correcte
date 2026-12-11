use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use tempfile::NamedTempFile;

const MODEL_FILENAME: &str = "qwen2.5-3b-instruct-q4_k_m.gguf";
const MODEL_URL: &str = concat!(
    "https://huggingface.co/Qwen/Qwen2.5-3B-Instruct-GGUF/resolve/",
    "cc1e68eea5f05f88f41a6de1fc73110178f23715/qwen2.5-3b-instruct-q4_k_m.gguf"
);
const MODEL_BYTES: u64 = 2_104_932_768;
const MODEL_SHA256: &str = "626b4a6678b86442240e33df819e00132d3ba7dddfe1cdc4fbb18e0a9615c62d";
const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(100);

pub(crate) fn default_model_path(data_home: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let directory = data_home
        .filter(|path| path.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| {
            home.filter(|path| path.is_absolute())
                .map(|path| path.join(".local/share"))
        })?;
    Some(
        directory
            .join("correcte")
            .join("models")
            .join(MODEL_FILENAME),
    )
}

pub(crate) fn downloaded_model_exists(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() == MODEL_BYTES)
}

pub(crate) struct ModelDownload {
    bytes_written: Arc<AtomicU64>,
    cancelled: Arc<AtomicBool>,
    thread: JoinHandle<Result<PathBuf, DownloadError>>,
}

impl ModelDownload {
    pub(crate) fn start(destination: PathBuf) -> io::Result<Self> {
        let bytes_written = Arc::new(AtomicU64::new(0));
        let cancelled = Arc::new(AtomicBool::new(false));
        let thread = thread::Builder::new().spawn({
            let bytes_written = Arc::clone(&bytes_written);
            let cancelled = Arc::clone(&cancelled);
            move || {
                download_model(&destination, &bytes_written, &cancelled)?;
                Ok(destination)
            }
        })?;
        Ok(Self {
            bytes_written,
            cancelled,
            thread,
        })
    }

    pub(crate) fn progress(&self) -> f32 {
        self.bytes_written.load(Ordering::Relaxed) as f32 / MODEL_BYTES as f32
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    pub(crate) fn finish(self) -> Result<PathBuf, DownloadError> {
        self.thread
            .join()
            .map_err(|_| DownloadError::WorkerStopped)?
    }

    pub(crate) fn cancel(self) {
        self.cancelled.store(true, Ordering::Relaxed);
        let _ = self.finish();
    }
}

#[derive(Debug)]
pub(crate) enum DownloadError {
    Cancelled,
    Transfer,
    Integrity,
    LocalFile,
    WorkerStopped,
}

impl DownloadError {
    pub(crate) fn category(&self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::Transfer => "transfer",
            Self::Integrity => "integrity",
            Self::LocalFile => "local_file",
            Self::WorkerStopped => "worker_stopped",
        }
    }

    pub(crate) fn message(&self) -> &'static str {
        match self {
            Self::Cancelled => "Téléchargement annulé.",
            Self::Transfer => "Téléchargement impossible. Vérifie la connexion et réessaie.",
            Self::Integrity => "Le modèle téléchargé est incomplet ou corrompu. Réessaie.",
            Self::LocalFile => {
                "Impossible d’enregistrer le modèle. Vérifie l’espace disque et réessaie."
            }
            Self::WorkerStopped => "Le téléchargement s’est arrêté. Réessaie.",
        }
    }
}

fn download_model(
    destination: &Path,
    bytes_written: &AtomicU64,
    cancelled: &AtomicBool,
) -> Result<(), DownloadError> {
    let directory = destination.parent().ok_or(DownloadError::LocalFile)?;
    fs::create_dir_all(directory).map_err(|_| DownloadError::LocalFile)?;
    let temporary = NamedTempFile::new_in(directory).map_err(|_| DownloadError::LocalFile)?;
    let output = temporary
        .as_file()
        .try_clone()
        .map_err(|_| DownloadError::LocalFile)?;
    let mut curl = Command::new("curl")
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "15",
            "--speed-limit",
            "1024",
            "--speed-time",
            "30",
            "--max-filesize",
        ])
        .arg(MODEL_BYTES.to_string())
        .arg(MODEL_URL)
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| DownloadError::Transfer)?;

    let status = wait_for_child(&mut curl, cancelled, || {
        if let Ok(metadata) = temporary.as_file().metadata() {
            bytes_written.store(metadata.len().min(MODEL_BYTES), Ordering::Relaxed);
        }
    })?;
    if !status.success() {
        return Err(match status.code() {
            Some(23) => DownloadError::LocalFile,
            Some(63) => DownloadError::Integrity,
            _ => DownloadError::Transfer,
        });
    }
    bytes_written.store(MODEL_BYTES, Ordering::Relaxed);
    publish_verified_model(
        temporary,
        destination,
        (MODEL_BYTES, MODEL_SHA256),
        cancelled,
    )
}

fn publish_verified_model(
    temporary: NamedTempFile,
    destination: &Path,
    (expected_bytes, expected_sha256): (u64, &str),
    cancelled: &AtomicBool,
) -> Result<(), DownloadError> {
    let file = temporary.reopen().map_err(|_| DownloadError::LocalFile)?;
    let metadata = file.metadata().map_err(|_| DownloadError::LocalFile)?;
    if metadata.len() != expected_bytes {
        return Err(DownloadError::Integrity);
    }

    let mut checksum = Command::new("sha256sum")
        .stdin(file)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| DownloadError::LocalFile)?;
    if !wait_for_child(&mut checksum, cancelled, || {})?.success() {
        return Err(DownloadError::LocalFile);
    }
    let output = checksum
        .wait_with_output()
        .map_err(|_| DownloadError::LocalFile)?;
    if String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        != Some(expected_sha256)
    {
        return Err(DownloadError::Integrity);
    }
    temporary
        .as_file()
        .sync_all()
        .map_err(|_| DownloadError::LocalFile)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }
    temporary
        .persist(destination)
        .map_err(|_| DownloadError::LocalFile)?;
    Ok(())
}

fn wait_for_child(
    child: &mut Child,
    cancelled: &AtomicBool,
    mut update_progress: impl FnMut(),
) -> Result<ExitStatus, DownloadError> {
    let error = loop {
        if cancelled.load(Ordering::Relaxed) {
            break DownloadError::Cancelled;
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => update_progress(),
            Err(_) => break DownloadError::LocalFile,
        }
        thread::sleep(PROCESS_POLL_INTERVAL);
    };
    let _ = child.kill();
    let _ = child.wait();
    Err(error)
}

#[cfg(test)]
#[path = "../tests/unit/model_download.rs"]
mod tests;
