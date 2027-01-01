use super::*;
use std::{fs, time::Duration};

fn test_budget() -> CacheIoBudget<'static> {
    static CANCELLED: AtomicBool = AtomicBool::new(false);
    CacheIoBudget {
        deadline: Instant::now() + Duration::from_secs(5),
        cancelled: &CANCELLED,
    }
}

fn is_valid(cache: &PromptCache) -> bool {
    cache
        .check_inputs()
        .and_then(|()| cache.read_entry())
        .and_then(|(mut slot, size, expected)| {
            if slot.metadata()?.len() != size {
                return Ok(false);
            }
            digest_slot(&mut slot, size, &mut io::sink(), test_budget())
                .map(|actual| expected == actual)
        })
        .unwrap_or(false)
}

#[test]
fn cache_rejects_changed_or_partial_state() {
    let fixture = Fixture::new();
    let inputs = [
        InputIdentity::read(&fixture.model).unwrap(),
        InputIdentity::read(&fixture.engine).unwrap(),
    ];
    let key_a = cache_key(&inputs, "synthetic prompt A", EngineMode::Cpu);
    let key_b = cache_key(&inputs, "synthetic prompt B", EngineMode::Cpu);
    assert_ne!(key_a, key_b);

    let cache = fixture.open(EngineMode::Cpu).unwrap();
    let state = cache.staging_directory().join(SLOT_FILENAME);
    fs::write(&state, "synthetic slot").unwrap();
    cache
        .check_inputs()
        .expect("validate model and engine identity");
    private_cache_directory(cache.staging_directory()).expect("validate slot staging directory");
    open_cache_file(&state, false).expect("validate staged slot");
    cache
        .publish_entry(test_budget())
        .expect("publish valid slot");
    assert!(is_valid(&cache));

    let foreign_file = fixture.directory.path().join("foreign");
    fs::write(&foreign_file, "unrelated").unwrap();
    fs::write(cache.entry.join(SLOT_FILENAME), "partial").unwrap();
    assert!(!is_valid(&cache));
    assert!(foreign_file.exists());
}

struct Fixture {
    directory: tempfile::TempDir,
    model: PathBuf,
    engine: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let model = directory.path().join("model.gguf");
        let engine = directory.path().join("engine");
        fs::write(&model, "synthetic model").unwrap();
        fs::write(&engine, "synthetic engine").unwrap();
        wait_for_stable_timestamps();
        Self {
            directory,
            model,
            engine,
        }
    }

    fn root(&self) -> PathBuf {
        self.directory.path().join("cache")
    }

    fn open(&self, mode: EngineMode) -> Option<PromptCache> {
        PromptCache::in_directory(
            &self.root(),
            &self.model,
            &self.engine,
            "synthetic prompt",
            mode,
        )
    }
}

#[test]
fn rejects_stale_identities_and_separates_modes() {
    let fixture = Fixture::new();
    let cpu = fixture.open(EngineMode::Cpu).unwrap();
    let auto = fixture.open(EngineMode::Auto).unwrap();
    assert_ne!(cpu.entry, auto.entry);

    let replacement = fixture.directory.path().join("replacement.gguf");
    fs::copy(&fixture.model, &replacement).unwrap();
    fs::rename(replacement, &fixture.model).unwrap();
    assert!(cpu.check_inputs().is_err());
    wait_for_stable_timestamps();
    let current = fixture.open(EngineMode::Cpu).unwrap();
    assert_ne!(cpu.entry, current.entry);

    let original_time = fs::metadata(&fixture.engine).unwrap().modified().unwrap();
    wait_for_stable_timestamps();
    fs::write(&fixture.engine, "synthetic change").unwrap();
    File::options()
        .write(true)
        .open(&fixture.engine)
        .unwrap()
        .set_modified(original_time)
        .unwrap();
    assert!(current.check_inputs().is_err());
    wait_for_stable_timestamps();
    let amended = fixture.open(EngineMode::Cpu).unwrap();
    assert_ne!(current.entry, amended.entry);

    fs::write(&fixture.model, "").unwrap();
    assert!(fixture.open(EngineMode::Cpu).is_none());
    assert!(InputIdentity::read(Path::new("engine")).is_none());
}

#[test]
fn publishes_once_and_recovers_after_interrupted_staging() {
    let fixture = Fixture::new();
    let abandoned = fixture.open(EngineMode::Cpu).unwrap();
    let abandoned_directory = abandoned.staging_directory().to_path_buf();
    fs::write(abandoned_directory.join(SLOT_FILENAME), "partial").unwrap();
    drop(abandoned);
    assert!(!abandoned_directory.exists());

    let one = fixture.open(EngineMode::Cpu).unwrap();
    let two = fixture.open(EngineMode::Cpu).unwrap();
    assert!(!is_valid(&one));
    assert_ne!(one.staging_directory(), two.staging_directory());
    assert!(!one.prepare_restore(test_budget()));
    let first_slot = one.staging_directory().join(SLOT_FILENAME);
    fs::write(&first_slot, "").unwrap();
    assert!(!one.publish(test_budget()));
    assert!(!one.entry.exists());

    fs::write(&first_slot, "synthetic slot A").unwrap();
    fs::write(
        two.staging_directory().join(SLOT_FILENAME),
        "synthetic slot B",
    )
    .unwrap();
    let shared_entry = one.entry.clone();
    let barrier = std::sync::Barrier::new(2);
    let (a_published, b_published) = std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            barrier.wait();
            one.publish(test_budget())
        });
        barrier.wait();
        let second = two.publish(test_budget());
        (first.join().unwrap(), second)
    });
    assert_ne!(a_published, b_published);
    let winner = if a_published {
        "synthetic slot A"
    } else {
        "synthetic slot B"
    };

    let reader = fixture.open(EngineMode::Cpu).unwrap();
    let restored_file = reader.staging_directory().join(SLOT_FILENAME);
    assert!(reader.prepare_restore(test_budget()));
    assert_eq!(fs::read_to_string(restored_file).unwrap(), winner);

    let reader = fixture.open(EngineMode::Cpu).unwrap();
    fs::write(shared_entry.join(SLOT_FILENAME), "synthetic slot Z").unwrap();
    assert!(!reader.prepare_restore(test_budget()));
    assert!(!reader.staging_directory().join(SLOT_FILENAME).exists());
}

#[cfg(target_os = "linux")]
#[test]
fn rejects_public_permissions_and_cache_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let fixture = Fixture::new();
    let root = fixture.root();
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(fixture.open(EngineMode::Cpu).is_none());
    fs::remove_dir(&root).unwrap();

    let foreign = fixture.directory.path().join("foreign");
    fs::create_dir(&foreign).unwrap();
    fs::set_permissions(&foreign, fs::Permissions::from_mode(0o700)).unwrap();
    symlink(&foreign, &root).unwrap();
    assert!(fixture.open(EngineMode::Cpu).is_none());
    fs::remove_file(&root).unwrap();

    let writer = fixture.open(EngineMode::Cpu).unwrap();
    let foreign_file = foreign.join("foreign.bin");
    fs::write(&foreign_file, "synthetic slot").unwrap();
    let staged_slot = writer.staging_directory().join(SLOT_FILENAME);
    symlink(&foreign_file, &staged_slot).unwrap();
    assert!(!writer.publish(test_budget()));
    fs::remove_file(&staged_slot).unwrap();

    fs::copy(&foreign_file, staged_slot).unwrap();
    assert!(writer.publish(test_budget()));
    let published_slot = writer.entry.join(SLOT_FILENAME);
    fs::set_permissions(&published_slot, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(!is_valid(&writer));
    fs::remove_file(&published_slot).unwrap();

    symlink(&foreign_file, &published_slot).unwrap();
    assert!(!is_valid(&writer));
    assert!(!writer.prepare_restore(test_budget()));
    assert_eq!(fs::read_to_string(foreign_file).unwrap(), "synthetic slot");
}

fn wait_for_stable_timestamps() {
    std::thread::sleep(std::time::Duration::from_millis(125));
}

#[test]
fn ignores_orphaned_staging_and_keeps_foreign_entries() {
    let fixture = Fixture::new();
    let (orphan, _scratch) = {
        let interrupted = fixture.open(EngineMode::Cpu).unwrap();
        let orphan = interrupted.staging_directory().join(SLOT_FILENAME);
        fs::write(&orphan, "unfinished").unwrap();
        (orphan, interrupted.launch._scratch)
    };

    let writer = fixture.open(EngineMode::Cpu).unwrap();
    assert!(!writer.prepare_restore(test_budget()));
    fs::write(&writer.entry, "foreign entry").unwrap();
    fs::write(
        writer.staging_directory().join(SLOT_FILENAME),
        "synthetic slot",
    )
    .unwrap();
    assert!(!writer.publish(test_budget()));
    assert_eq!(fs::read_to_string(&writer.entry).unwrap(), "foreign entry");
    assert!(orphan.exists());
}

#[cfg(target_os = "windows")]
#[test]
fn rejects_windows_cache_directory_with_inherited_acl() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.root()).unwrap();
    assert!(fixture.open(EngineMode::Cpu).is_none());
}

#[test]
fn repairs_recognized_corruption_and_preserves_foreign_files() {
    let fixture = Fixture::new();
    let writer = fixture.open(EngineMode::Cpu).unwrap();
    let slot = writer.staging_directory().join(SLOT_FILENAME);
    fs::write(&slot, "synthetic slot").unwrap();
    assert!(writer.publish(test_budget()));

    let saved_slot = writer.entry.join(SLOT_FILENAME);
    fs::write(&saved_slot, "").unwrap();
    let other_file = writer.entry.join("foreign.bin");
    fs::write(&other_file, "foreign entry").unwrap();
    assert_eq!(
        writer.publish_entry(test_budget()).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(fs::read_to_string(&other_file).unwrap(), "foreign entry");

    fs::remove_file(other_file).unwrap();
    writer.publish_entry(test_budget()).unwrap();
    assert!(is_valid(&writer));
    assert_eq!(fs::read_to_string(saved_slot).unwrap(), "synthetic slot");

    let manifest = writer.entry.join(MANIFEST);
    fs::write(&manifest, "foreign manifest").unwrap();
    assert!(!writer.publish(test_budget()));
    assert_eq!(fs::read_to_string(manifest).unwrap(), "foreign manifest");
}

#[test]
fn rejects_changed_runtime_library_inventory() {
    let fixture = Fixture::new();
    let first = fixture.open(EngineMode::Auto).unwrap();
    let runtime_dir = fixture.directory.path().join("backends");
    fs::create_dir(&runtime_dir).unwrap();
    let backend = runtime_dir.join(if cfg!(target_os = "windows") {
        "ggml-vulkan.dll"
    } else {
        "libggml-vulkan.so"
    });
    fs::write(&backend, "synthetic backend").unwrap();
    assert!(first.check_inputs().is_err());
    wait_for_stable_timestamps();

    let with_library = fixture.open(EngineMode::Auto).unwrap();
    assert_ne!(first.entry, with_library.entry);
    fs::remove_file(&backend).unwrap();
    assert!(!with_library.prepare_restore(test_budget()));
    assert!(!with_library.publish(test_budget()));
}

#[cfg(target_os = "windows")]
#[test]
fn pins_windows_cache_ancestors_until_drop() {
    let fixture = Fixture::new();
    let parent = fixture.directory.path().join("app");
    let renamed_parent = fixture.directory.path().join("moved-app");
    let root = parent.join("cache");
    let cache = PromptCache::in_directory(
        &root,
        &fixture.model,
        &fixture.engine,
        "synthetic prompt",
        EngineMode::Cpu,
    )
    .unwrap();
    assert!(fs::rename(&parent, &renamed_parent).is_err());
    drop(cache);
    assert!(fs::rename(parent, renamed_parent).is_ok());
}

#[cfg(target_os = "linux")]
#[test]
fn rejects_transient_model_replacement_after_launch_snapshot() {
    let fixture = Fixture::new();
    let launched =
        PromptCacheLaunch::snapshot(&fixture.model, &fixture.engine, EngineMode::Cpu).unwrap();
    assert!(!fixture.root().exists());
    assert!(!launched.staging_directory().starts_with(fixture.root()));
    let original = fixture.directory.path().join("original.gguf");
    fs::rename(&fixture.model, &original).unwrap();
    fs::write(&fixture.model, "different synthetic model").unwrap();
    fs::rename(original, &fixture.model).unwrap();
    let cache = launched
        .open_in_directory(&fixture.root(), "synthetic prompt")
        .unwrap();
    assert!(cache.check_inputs().is_err());
}

#[test]
fn rejects_slot_length_mismatch_before_streaming() {
    let fixture = Fixture::new();
    let cache = fixture.open(EngineMode::Cpu).unwrap();
    fs::write(cache.staging_directory().join(SLOT_FILENAME), "slot").unwrap();
    assert!(cache.publish(test_budget()));
    File::options()
        .write(true)
        .open(cache.entry.join(SLOT_FILENAME))
        .unwrap()
        .set_len(16 * 1024)
        .unwrap();

    let staged_slot = cache.staging_directory().join(SLOT_FILENAME);
    let error = cache.restore(test_budget()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert_eq!(fs::read_to_string(staged_slot).unwrap(), "slot");
    assert!(cache.publish(test_budget()));
    assert!(is_valid(&cache));
}

#[test]
fn disables_persistence_for_split_models() {
    let fixture = Fixture::new();
    #[cfg(target_os = "linux")]
    let parent = {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        fixture
            .directory
            .path()
            .join(OsStr::from_bytes(b"models-\xff"))
    };
    #[cfg(target_os = "windows")]
    let parent = fixture.directory.path().join("models");
    fs::create_dir(&parent).unwrap();
    let model = parent.join("model-00001-of-00002.gguf");
    fs::write(&model, "synthetic shard").unwrap();
    let single = parent.join("model-00001.gguf");
    fs::write(&single, "synthetic model").unwrap();
    wait_for_stable_timestamps();

    assert!(PromptCacheLaunch::snapshot(&single, &fixture.engine, EngineMode::Cpu).is_some());
    assert!(PromptCacheLaunch::snapshot(&model, &fixture.engine, EngineMode::Cpu).is_none());
}

#[test]
fn rejects_oversized_manifest_before_restore_and_staged_slot_before_publication() {
    let fixture = Fixture::new();
    let cache = fixture.open(EngineMode::Cpu).unwrap();
    let staged = cache.staging_directory().join(SLOT_FILENAME);
    fs::write(&staged, "slot").unwrap();
    assert!(cache.publish(test_budget()));

    File::options()
        .write(true)
        .open(&staged)
        .unwrap()
        .set_len(MAX_SLOT_BYTES + 1)
        .unwrap();
    assert_eq!(
        cache.publish_entry(test_budget()).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );

    fs::write(
        cache.entry.join(MANIFEST),
        format!(
            "{FORMAT} {} {} {}",
            cache.key,
            MAX_SLOT_BYTES + 1,
            "0".repeat(64)
        ),
    )
    .unwrap();
    fs::remove_file(&staged).unwrap();
    assert!(!cache.prepare_restore(test_budget()));
    assert!(!staged.exists());
}

#[test]
fn cache_budget_stops_work_before_io_and_between_chunks() {
    struct CancelAfterWrite<'a>(&'a AtomicBool, usize);

    impl Write for CancelAfterWrite<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.store(true, Ordering::Relaxed);
            self.1 += bytes.len();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let fixture = Fixture::new();
    let cache = fixture.open(EngineMode::Cpu).unwrap();
    let path = cache.staging_directory().join(SLOT_FILENAME);
    let size = 128 * 1024;
    File::create(&path).unwrap().set_len(size).unwrap();
    assert!(cache.publish(test_budget()));

    let expired = CacheIoBudget {
        deadline: Instant::now(),
        ..test_budget()
    };
    assert_eq!(
        cache.restore(expired).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    assert_eq!(
        cache.publish_entry(expired).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    assert_eq!(
        cache
            .quarantine_corrupt_entry(&fixture.root(), expired)
            .unwrap_err()
            .kind(),
        io::ErrorKind::TimedOut
    );

    let cancelled = AtomicBool::new(false);
    let budget = CacheIoBudget {
        cancelled: &cancelled,
        ..test_budget()
    };
    let mut output = CancelAfterWrite(&cancelled, 0);
    let error = digest_slot(&mut File::open(path).unwrap(), size, &mut output, budget).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(output.1 > 0 && (output.1 as u64) < size);
    assert!(is_valid(&cache));
}
