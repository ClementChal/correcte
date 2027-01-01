mod error;
mod llama_server;
mod prompt_cache;
mod protocol;
mod transport;
mod worker;

use std::time::Duration;

use crate::i18n::Language;

pub(crate) use error::{CorrectionError, CorrectionErrorCategory};
pub(crate) use llama_server::{EngineMode, valid_model_path};
pub(crate) use worker::{CorrectionWorker, PreparationError, PreparationReply, WorkerRequest};

#[derive(Clone, Copy)]
pub(crate) struct EngineTimeouts {
    pub(crate) startup: Duration,
    pub(crate) request: Duration,
}

impl Default for EngineTimeouts {
    fn default() -> Self {
        Self {
            startup: Duration::from_secs(15),
            request: Duration::from_secs(120),
        }
    }
}

pub(crate) fn prompt_for(language: Language) -> &'static str {
    match language {
        Language::English => include_str!("prompts/strict.en.md"),
        Language::French => include_str!("prompts/strict.fr.md"),
        Language::Spanish => include_str!("prompts/strict.es.md"),
        Language::German => include_str!("prompts/strict.de.md"),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/correction/cache_bench.rs"]
mod cache_bench;
