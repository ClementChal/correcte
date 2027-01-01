use std::{
    fs, io,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::platform::paths::prompt_cache_file_identity;

use super::{ENGINE_CONTEXT_ARGS, EngineMode, FORMAT, invalid_entry};

pub(super) struct InputIdentity {
    pub(super) path: PathBuf,
    stamp: Vec<u8>,
}

impl InputIdentity {
    pub(super) fn read(path: &Path) -> Option<Self> {
        if !path.is_absolute() {
            return None;
        }
        let stamp = prompt_cache_file_identity(path)?;
        Some(Self {
            path: path.into(),
            stamp,
        })
    }

    pub(super) fn is_current(&self) -> bool {
        prompt_cache_file_identity(&self.path).is_some_and(|stamp| stamp == self.stamp)
    }
}

pub(super) fn is_split_model(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|name| name.as_encoded_bytes()) else {
        return false;
    };
    let suffix = &name[name.len().saturating_sub(20)..];
    suffix.len() == 20
        && suffix[0] == b'-'
        && suffix[1..6].iter().all(u8::is_ascii_digit)
        && &suffix[6..10] == b"-of-"
        && suffix[10..15].iter().all(u8::is_ascii_digit)
        && suffix[15..].eq_ignore_ascii_case(b".gguf")
}

pub(super) fn runtime_libraries(engine: &Path) -> io::Result<Vec<PathBuf>> {
    let directory = engine.parent().ok_or_else(invalid_entry)?;
    let mut libraries = Vec::new();
    for dir in [directory.to_path_buf(), directory.join("backends")] {
        let entries = match fs::read_dir(&dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound && dir != directory => continue,
            result => result?,
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.as_encoded_bytes();
            #[cfg(target_os = "linux")]
            let library = [b"libllama".as_slice(), b"libggml", b"libmtmd"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
                && name.windows(3).any(|segment| segment == b".so");
            #[cfg(target_os = "windows")]
            let library = name
                .get(name.len().saturating_sub(4)..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b".dll"));
            if library {
                libraries.push(entry.path());
            }
        }
    }
    libraries.sort_unstable();
    Ok(libraries)
}

pub(super) fn cache_key(inputs: &[InputIdentity], prompt: &str, mode: EngineMode) -> String {
    let mut digest = Sha256::new();
    let mut field = |bytes: &[u8]| {
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    };
    field(FORMAT.as_bytes());
    field(prompt.as_bytes());
    for input in inputs {
        field(input.path.as_os_str().as_encoded_bytes());
        field(&input.stamp);
    }
    field(b"gguf-chat-template; /v1/chat/completions; system, user; default KV types");
    field(match mode {
        EngineMode::Auto => b"auto",
        EngineMode::Cpu => b"cpu",
    });
    for arg in ENGINE_CONTEXT_ARGS {
        field(arg.as_bytes());
    }
    format!("{:x}", digest.finalize())
}
