use std::{
    fs,
    io::Write,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
};

use super::{DownloadError, DownloadStatus, finish_download, publish_verified_model};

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
fn a_full_transfer_remains_downloading_until_verification_starts() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("model.gguf");
    let transfer_release = directory.path().join("release-transfer");
    let temporary = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    let child = Command::new("sh")
        .args(["-c", "printf abc; for i in $(seq 1 100); do [ ! -e \"$1\" ] || exit 0; sleep 0.02; done; exit 42", "transfer"])
        .arg(&transfer_release)
        .stdout(temporary.as_file().try_clone().unwrap())
        .spawn()
        .unwrap();
    let cancelled = AtomicBool::new(false);
    let mut full_transfer_reported = false;
    let mut verification_started = false;
    finish_download(
        child,
        temporary,
        &destination,
        (
            3,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        &cancelled,
        |status| match status {
            DownloadStatus::Downloading(1.0) => {
                assert!(!verification_started);
                full_transfer_reported = true;
                fs::write(&transfer_release, []).unwrap();
            }
            DownloadStatus::Verifying => {
                assert!(full_transfer_reported);
                verification_started = true;
            }
            _ => {}
        },
    )
    .unwrap();
    assert!(full_transfer_reported && verification_started);
    assert_eq!(fs::read(destination).unwrap(), b"abc");
}

#[test]
fn a_successful_transfer_reports_verification_before_rejecting_an_undersized_model() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("model.gguf");
    let temporary = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    let child = Command::new("sh")
        .args(["-c", "printf ab"])
        .stdout(temporary.as_file().try_clone().unwrap())
        .spawn()
        .unwrap();
    let mut last_status = None;

    let result = finish_download(
        child,
        temporary,
        &destination,
        (3, "unused"),
        &AtomicBool::new(false),
        |status| last_status = Some(status),
    );

    assert!(matches!(result, Err(DownloadError::Integrity)));
    assert_eq!(last_status, Some(DownloadStatus::Verifying));
    assert!(!destination.exists());
}

#[test]
fn a_failed_transfer_does_not_publish_or_verify_a_model() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("model.gguf");
    let temporary = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    let child = Command::new("sh")
        .args(["-c", "printf ab; exit 56"])
        .stdout(temporary.as_file().try_clone().unwrap())
        .spawn()
        .unwrap();

    let result = finish_download(
        child,
        temporary,
        &destination,
        (3, "unused"),
        &AtomicBool::new(false),
        |status| assert_ne!(status, DownloadStatus::Verifying),
    );

    assert!(matches!(result, Err(DownloadError::Transfer)));
    assert!(fs::read_dir(directory.path()).unwrap().next().is_none());
}

#[test]
fn cancelling_a_transfer_reaps_the_process_and_discards_the_partial_model() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("model.gguf");
    let temporary = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    let child = Command::new("sleep")
        .arg("30")
        .stdout(temporary.as_file().try_clone().unwrap())
        .spawn()
        .unwrap();
    let process = std::path::PathBuf::from(format!("/proc/{}", child.id()));
    let cancelled = AtomicBool::new(false);

    let result = finish_download(
        child,
        temporary,
        &destination,
        (3, "unused"),
        &cancelled,
        |_| cancelled.store(true, Ordering::Relaxed),
    );

    assert!(matches!(result, Err(DownloadError::Cancelled)));
    assert!(!process.exists());
    assert!(fs::read_dir(directory.path()).unwrap().next().is_none());
}
