use std::fs;

use flexi_logger::{DeferredNow, writers::LogWriter};
use log::{Level, Record};

use super::{ROTATION_BYTES, claim_log_directory, file_writer};

#[test]
fn rotation_keeps_the_current_log_and_one_archive() {
    let directory = tempfile::tempdir().expect("temporary log directory");
    let writer = file_writer(directory.path()).expect("log writer");
    let message = "x".repeat(1024);
    for sequence in 0..3300 {
        writer
            .write(
                &mut DeferredNow::new(),
                &Record::builder()
                    .level(Level::Info)
                    .args(format_args!("record={sequence} {message}"))
                    .build(),
            )
            .expect("write test event");
    }
    writer.flush().expect("flush test events");

    let files: Vec<_> = fs::read_dir(directory.path())
        .expect("read log directory")
        .map(|entry| entry.expect("log file").path())
        .collect();
    assert_eq!(files.len(), 2);
    assert!(
        files.iter().all(|path| {
            fs::metadata(path).expect("log metadata").len() <= ROTATION_BYTES + 2048
        })
    );
    let contents: String = files
        .iter()
        .map(|path| fs::read_to_string(path).expect("read test log"))
        .collect();
    assert!(contents.contains("record=3299 "));
    assert!(!contents.contains("record=0 "));
}

#[test]
fn a_second_instance_cannot_claim_the_same_log_directory() {
    let directory = tempfile::tempdir().expect("temporary log directory");
    let lock = claim_log_directory(directory.path())
        .expect("open lock file")
        .expect("claim log directory");
    assert!(
        claim_log_directory(directory.path())
            .expect("open lock file")
            .is_none()
    );
    drop(lock);
    assert!(
        claim_log_directory(directory.path())
            .expect("open lock file")
            .is_some()
    );
}

#[test]
#[cfg(unix)]
fn dropping_the_directory_lock_releases_it_while_a_duplicate_is_open() {
    let directory = tempfile::tempdir().expect("temporary log directory");
    let lock = claim_log_directory(directory.path())
        .expect("open lock file")
        .expect("claim log directory");
    let duplicate = lock.0.try_clone().expect("duplicate lock file descriptor");
    drop(lock);
    assert!(
        claim_log_directory(directory.path())
            .expect("open lock file")
            .is_some()
    );
    drop(duplicate);
}

#[test]
fn a_log_directory_that_is_a_file_returns_an_error() {
    let file = tempfile::NamedTempFile::new().expect("temporary file");
    assert!(claim_log_directory(file.path()).is_err());
    assert!(file_writer(file.path()).is_err());
}
