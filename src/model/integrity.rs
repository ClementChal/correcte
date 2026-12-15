use super::DownloadError;
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) fn verify(
    mut reader: impl Read,
    (expected_bytes, expected_sha256): (u64, &str),
    cancelled: &AtomicBool,
) -> Result<(), DownloadError> {
    let mut digest = Sha256::new();
    let mut buffer = [0; 65536];
    let mut bytes = 0u64;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let count = reader
            .read(&mut buffer)
            .map_err(|_| DownloadError::LocalFile)?;
        if count == 0 {
            break;
        }
        bytes += count as u64;
        if bytes > expected_bytes {
            return Err(DownloadError::Integrity);
        }
        digest.update(&buffer[..count]);
    }
    if bytes != expected_bytes || format!("{:x}", digest.finalize()) != expected_sha256 {
        return Err(DownloadError::Integrity);
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/model/integrity.rs"]
mod tests;
