use std::{io::Write, sync::atomic::AtomicBool};

use super::{DownloadError, publish_verified_model};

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
