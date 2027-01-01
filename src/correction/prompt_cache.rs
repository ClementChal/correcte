mod identity;

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use sha2::{Digest, Sha256};
use tempfile::TempDir;

use crate::platform::paths::{
    CacheDirectoryGuard, create_private_cache_directory, open_cache_file, private_cache_directory,
    prompt_cache_directory, publish_cache_directory,
};

use super::llama_server::{ENGINE_CONTEXT_ARGS, EngineMode};

use self::identity::{InputIdentity, cache_key, is_split_model, runtime_libraries};

pub(super) const SLOT_FILENAME: &str = "slot.bin";
const MANIFEST: &str = "slot.sha256";
const FORMAT: &str = "correcte-slot-cache-v2";
const PUBLICATION_LOCK: &str = "publication.lock";
const MAX_SLOT_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) struct CacheIoBudget<'a> {
    pub(super) deadline: Instant,
    pub(super) cancelled: &'a AtomicBool,
}

impl CacheIoBudget<'_> {
    fn check(self) -> io::Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if Instant::now() >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(())
    }
}

pub(super) struct PromptCacheLaunch {
    inputs: Vec<InputIdentity>,
    engine: PathBuf,
    mode: EngineMode,
    staging: PathBuf,
    _staging_guard: CacheDirectoryGuard,
    _scratch: TempDir,
}

impl PromptCacheLaunch {
    pub(super) fn new(model: &Path, engine: &Path, mode: EngineMode) -> Option<Self> {
        #[cfg(target_os = "linux")]
        if ["LD_LIBRARY_PATH", "LD_PRELOAD", "LD_AUDIT"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
        {
            return None;
        }
        Self::snapshot(model, engine, mode)
    }

    pub(super) fn snapshot(model: &Path, engine: &Path, mode: EngineMode) -> Option<Self> {
        if is_split_model(model) {
            return None;
        }
        // Snapshot what the new process is about to load before its paths can change.
        let mut inputs = vec![InputIdentity::read(model)?, InputIdentity::read(engine)?];
        inputs.extend(
            runtime_libraries(engine)
                .ok()?
                .iter()
                .map(|path| InputIdentity::read(path))
                .collect::<Option<Vec<_>>>()?,
        );
        let scratch = tempfile::Builder::new()
            .prefix("correcte-slot-")
            .tempdir()
            .ok()?;
        let staging = scratch.path().join("slots");
        let staging_guard = create_private_cache_directory(&staging).ok()?;
        Some(Self {
            inputs,
            engine: engine.to_path_buf(),
            mode,
            staging,
            _staging_guard: staging_guard,
            _scratch: scratch,
        })
    }

    pub(super) fn staging_directory(&self) -> &Path {
        &self.staging
    }

    pub(super) fn open(self, prompt: &str) -> Option<PromptCache> {
        self.open_in_directory(&prompt_cache_directory()?, prompt)
    }

    pub(super) fn open_in_directory(self, root: &Path, prompt: &str) -> Option<PromptCache> {
        let key = cache_key(&self.inputs, prompt, self.mode);
        let directory_guard =
            log_cache_io("open_directory", || create_private_cache_directory(root)).ok()?;
        Some(PromptCache {
            entry: root.join(&key),
            launch: self,
            key,
            _directory_guard: directory_guard,
        })
    }
}

pub(super) struct PromptCache {
    entry: PathBuf,
    launch: PromptCacheLaunch,
    key: String,
    _directory_guard: CacheDirectoryGuard,
}

impl PromptCache {
    #[cfg(test)]
    fn in_directory(
        root: &Path,
        model: &Path,
        engine: &Path,
        prompt: &str,
        mode: EngineMode,
    ) -> Option<Self> {
        PromptCacheLaunch::snapshot(model, engine, mode)?.open_in_directory(root, prompt)
    }

    fn staging_directory(&self) -> &Path {
        self.launch.staging_directory()
    }

    pub(super) fn prepare_restore(&self, budget: CacheIoBudget<'_>) -> bool {
        log_cache_io("stage_restore", || self.restore(budget)).is_ok()
    }

    fn restore(&self, budget: CacheIoBudget<'_>) -> io::Result<()> {
        budget.check()?;
        self.check_inputs()?;
        let (mut slot, size, expected) = self.read_entry()?;
        if slot.metadata()?.len() != size {
            return Err(invalid_entry());
        }
        budget.check()?;
        let path = self.staging_directory().join(SLOT_FILENAME);
        let mut output = create_cache_file(&path)?;
        let result = digest_slot(&mut slot, size, &mut output, budget)
            .and_then(|actual| (expected == actual).then_some(()).ok_or_else(invalid_entry))
            .and_then(|()| self.check_inputs())
            .and_then(|()| budget.check());
        drop(output);
        if result.is_err() {
            let _ = fs::remove_file(path);
        }
        result
    }

    fn read_entry(&self) -> io::Result<(File, u64, String)> {
        private_cache_directory(&self.entry)?;
        let slot = open_cache_file(&self.entry.join(SLOT_FILENAME), true)?;
        let manifest = open_cache_file(&self.entry.join(MANIFEST), true).inspect_err(|error| {
            log::warn!(
                "prompt_cache_manifest_unavailable error_kind={:?}",
                error.kind()
            );
        })?;
        let mut expected = String::new();
        manifest.take(180).read_to_string(&mut expected)?;
        let expected = expected
            .strip_prefix(&format!("{FORMAT} {} ", self.key))
            .ok_or_else(invalid_entry)?;
        let (size, digest) = expected.split_once(' ').ok_or_else(invalid_entry)?;
        let size = size.parse::<u64>().map_err(|_| invalid_entry())?;
        check_slot_size(size)?;
        if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid_entry());
        }
        Ok((slot, size, expected.to_owned()))
    }

    pub(super) fn publish(&self, budget: CacheIoBudget<'_>) -> bool {
        log_cache_io("publish", || self.publish_entry(budget)).is_ok()
    }

    fn publish_entry(&self, budget: CacheIoBudget<'_>) -> io::Result<()> {
        budget.check()?;
        self.check_inputs()?;
        private_cache_directory(self.staging_directory())?;
        let mut slot = open_cache_file(&self.staging_directory().join(SLOT_FILENAME), false)?;
        let size = slot.metadata()?.len();
        check_slot_size(size)?;
        budget.check()?;
        let root = self.entry.parent().ok_or_else(invalid_entry)?;
        let publication = private_temp_directory(root, "publish-")?;
        let mut output = create_cache_file(&publication.path().join(SLOT_FILENAME))?;
        let digest = digest_slot(&mut slot, size, &mut output, budget)?;
        output.sync_all()?;
        budget.check()?;
        let mut manifest = create_cache_file(&publication.path().join(MANIFEST))?;
        write!(manifest, "{FORMAT} {} {digest}", self.key)?;
        manifest.sync_all()?;
        drop((output, manifest));
        budget.check()?;
        let lock_path = root.join(PUBLICATION_LOCK);
        let lock = match create_cache_file(&lock_path) {
            Ok(lock) => lock,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                open_cache_file(&lock_path, true)?
            }
            Err(error) => return Err(error),
        };
        lock.try_lock().map_err(io::Error::other)?;
        let result = (|| {
            self.check_inputs()?;
            let quarantine = self.quarantine_corrupt_entry(root, budget)?;
            budget.check()?;
            let result = publish_cache_directory(publication.path(), &self.entry);
            drop(quarantine);
            result
        })();
        // A fork can retain the open file description until exec.
        result.and(lock.unlock())
    }

    fn quarantine_corrupt_entry(
        &self,
        root: &Path,
        budget: CacheIoBudget<'_>,
    ) -> io::Result<Option<TempDir>> {
        budget.check()?;
        match fs::symlink_metadata(&self.entry) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
            Ok(_) => {}
        }
        let (mut slot, size, expected) = self.read_entry()?;
        for entry in fs::read_dir(&self.entry)? {
            let name = entry?.file_name();
            if name != SLOT_FILENAME && name != MANIFEST {
                return Err(invalid_entry());
            }
        }
        if slot.metadata()?.len() == size
            && digest_slot(&mut slot, size, &mut io::sink(), budget)? == expected
        {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        drop(slot);
        budget.check()?;
        let directory = private_temp_directory(root, "quarantine-")?;
        budget.check()?;
        publish_cache_directory(&self.entry, &directory.path().join("entry"))?;
        Ok(Some(directory))
    }

    pub(super) fn check_inputs(&self) -> io::Result<()> {
        if !self.launch.inputs.iter().all(InputIdentity::is_current)
            || runtime_libraries(&self.launch.engine)?
                .iter()
                .ne(self.launch.inputs[2..].iter().map(|input| &input.path))
        {
            return Err(invalid_entry());
        }
        Ok(())
    }
}

fn log_cache_io<T>(stage: &str, operation: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let started = Instant::now();
    log::info!("prompt_cache_io_started stage={stage}");
    let result = operation();
    let duration_ms = started.elapsed().as_millis();
    match &result {
        Ok(_) => log::info!(
            "prompt_cache_io_finished stage={stage} outcome=ok duration_ms={duration_ms}"
        ),
        Err(error) if stage == "stage_restore" && error.kind() == io::ErrorKind::NotFound => {
            log::info!(
                "prompt_cache_io_finished stage={stage} outcome=miss duration_ms={duration_ms}"
            );
        }
        Err(error) => log::warn!(
            "prompt_cache_io_finished stage={stage} outcome=failed error_kind={:?} duration_ms={duration_ms}",
            error.kind()
        ),
    }
    result
}

fn private_temp_directory(root: &Path, prefix: &str) -> io::Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let directory = builder.prefix(prefix).tempdir_in(root)?;
    private_cache_directory(directory.path())?;
    Ok(directory)
}

fn create_cache_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.write(true).create_new(true).open(path)
}

fn digest_slot(
    slot: &mut File,
    size: u64,
    output: &mut impl Write,
    budget: CacheIoBudget<'_>,
) -> io::Result<String> {
    let mut digest = Sha256::new();
    let mut reader = BufReader::new(slot.take(size));
    let mut copied = 0;
    loop {
        budget.check()?;
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        budget.check()?;
        output.write_all(bytes)?;
        digest.update(bytes);
        let count = bytes.len();
        reader.consume(count);
        copied += count as u64;
    }
    if copied != size || slot.metadata()?.len() != size {
        return Err(invalid_entry());
    }
    Ok(format!("{size} {:x}", digest.finalize()))
}

fn check_slot_size(size: u64) -> io::Result<()> {
    (1..=MAX_SLOT_BYTES)
        .contains(&size)
        .then_some(())
        .ok_or_else(invalid_entry)
}

fn invalid_entry() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

#[cfg(test)]
#[path = "../../tests/unit/correction/prompt_cache.rs"]
mod tests;
