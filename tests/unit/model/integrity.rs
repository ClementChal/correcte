use super::*;
use std::io::Cursor;
use std::sync::atomic::Ordering;
const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

#[test]
fn rejects_corrupt_short_and_oversized_content() {
    for input in [b"xyz".as_slice(), b"ab", b"abcd"] {
        assert!(matches!(
            verify(Cursor::new(input), (3, ABC_SHA256), &AtomicBool::new(false)),
            Err(DownloadError::Integrity)
        ));
    }
}

#[test]
fn accepts_verified_content() {
    verify(
        Cursor::new(b"abc"),
        (3, ABC_SHA256),
        &AtomicBool::new(false),
    )
    .unwrap();
}

#[test]
fn cancellation_stops_verification_between_reads() {
    struct CancelOnRead<'a>(&'a AtomicBool);
    impl std::io::Read for CancelOnRead<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.store(true, Ordering::Relaxed);
            buf[0] = b'a';
            Ok(1)
        }
    }
    let cancelled = AtomicBool::new(false);
    assert!(matches!(
        verify(CancelOnRead(&cancelled), (3, ABC_SHA256), &cancelled),
        Err(DownloadError::Cancelled)
    ));
}

#[test]
fn verifies_content_across_multiple_read_blocks() {
    let input = vec![b'a'; 1_000_000];
    verify(
        Cursor::new(input),
        (
            1_000_000,
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
        ),
        &AtomicBool::new(false),
    )
    .unwrap();
}
