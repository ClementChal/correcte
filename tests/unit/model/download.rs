use super::{DownloadError, DownloadStatus, finish_download, publish_verified_model};
use crate::platform::child_process::ManagedChild;
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
const EXPECTED: (u64, &str) = (
    3,
    "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
);

// A child test executable supplies portable process fixtures without a shell.
#[test]
fn transfer_fixture() {
    let Some(action) = std::env::var_os("CORRECTE_DOWNLOAD_FIXTURE") else {
        return;
    };
    let path = std::env::var_os("CORRECTE_DOWNLOAD_OUTPUT").unwrap();
    let action = action.to_str().unwrap();
    fs::write(
        &path,
        if action == "short" {
            b"ab".as_slice()
        } else {
            b"abc"
        },
    )
    .unwrap();
    if action == "wait" {
        let release = std::env::var_os("CORRECTE_DOWNLOAD_RELEASE").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !std::path::Path::new(&release).exists() {
            if Instant::now() >= deadline {
                std::process::exit(42);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    std::process::exit(if action == "fail" { 56 } else { 0 });
}

fn fixture(
    action: &str,
    temporary: &tempfile::NamedTempFile,
    release: &std::path::Path,
) -> ManagedChild {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "model::download::tests::transfer_fixture",
            "--nocapture",
        ])
        .env("CORRECTE_DOWNLOAD_FIXTURE", action)
        .env("CORRECTE_DOWNLOAD_OUTPUT", temporary.path())
        .env("CORRECTE_DOWNLOAD_RELEASE", release)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    ManagedChild::spawn(&mut command).unwrap()
}

#[test]
fn publishes_only_a_model_with_the_expected_size_and_checksum() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("model.gguf");
    let expected = (
        3,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    );
    let cancelled = AtomicBool::new(false);

    let mut partial = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    partial.write_all(b"ab").unwrap();
    assert!(matches!(
        publish_verified_model(partial, &destination, expected, &cancelled),
        Err(DownloadError::Integrity)
    ));
    assert!(!destination.exists());

    let mut corrupt = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    corrupt.write_all(b"xyz").unwrap();
    assert!(matches!(
        publish_verified_model(corrupt, &destination, expected, &cancelled),
        Err(DownloadError::Integrity)
    ));
    assert!(!destination.exists());

    let mut verified = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    verified.write_all(b"abc").unwrap();
    publish_verified_model(verified, &destination, expected, &cancelled).unwrap();
    assert_eq!(std::fs::read(destination).unwrap(), b"abc");
}

#[test]
fn full_transfer_remains_downloading_until_process_finishes() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("model.gguf");
    let release = directory.path().join("release");
    let temporary = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    let child = fixture("wait", &temporary, &release);
    let mut full = false;
    let mut verifying = false;
    finish_download(
        child,
        temporary,
        &destination,
        EXPECTED,
        &AtomicBool::new(false),
        |status| match status {
            DownloadStatus::Downloading(1.0) => {
                assert!(!verifying);
                full = true;
                fs::write(&release, []).unwrap();
            }
            DownloadStatus::Verifying => {
                assert!(full);
                verifying = true;
            }
            _ => {}
        },
    )
    .unwrap();
    assert!(full && verifying);
    assert_eq!(fs::read(destination).unwrap(), b"abc");
}

#[test]
fn failed_transfer_does_not_verify_or_publish() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("model.gguf");
    let temporary = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    let child = fixture("fail", &temporary, &directory.path().join("release"));
    assert!(matches!(
        finish_download(
            child,
            temporary,
            &destination,
            EXPECTED,
            &AtomicBool::new(false),
            |status| assert_ne!(status, DownloadStatus::Verifying)
        ),
        Err(DownloadError::Transfer)
    ));
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn verifies_successful_transfer_before_rejecting_short_content() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("model.gguf");
    let temporary = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    let child = fixture("short", &temporary, &directory.path().join("release"));
    let mut last = None;
    assert!(matches!(
        finish_download(
            child,
            temporary,
            &destination,
            EXPECTED,
            &AtomicBool::new(false),
            |s| last = Some(s)
        ),
        Err(DownloadError::Integrity)
    ));
    assert_eq!(last, Some(DownloadStatus::Verifying));
    assert!(!destination.exists());
}

#[test]
fn cancellation_removes_partial_model_and_preserves_existing_destination() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("model.gguf");
    fs::write(&destination, b"existing").unwrap();
    let temporary = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    let child = fixture("wait", &temporary, &directory.path().join("release"));
    let cancelled = AtomicBool::new(false);
    assert!(matches!(
        finish_download(child, temporary, &destination, EXPECTED, &cancelled, |_| {
            cancelled.store(true, Ordering::Relaxed)
        }),
        Err(DownloadError::Cancelled)
    ));
    assert_eq!(fs::read(destination).unwrap(), b"existing");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
}
