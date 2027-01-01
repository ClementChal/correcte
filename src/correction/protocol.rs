use serde::Deserialize;

use super::{CorrectionError, prompt_cache::SLOT_FILENAME, transport::Response};

pub(super) const CHAT_ENDPOINT: &str = "/v1/chat/completions";

pub(super) fn encode_correction(prompt: &str, text: &str) -> String {
    chat_body(prompt, text).to_string()
}

pub(super) fn encode_warmup(prompt: &str) -> String {
    let mut body = chat_body(prompt, ".");
    body["max_tokens"] = 1.into();
    body.to_string()
}

fn chat_body(prompt: &str, text: &str) -> serde_json::Value {
    serde_json::json!({
        "messages": [
            { "role": "system", "content": prompt },
            { "role": "user", "content": text }
        ],
        "stream": false,
        "temperature": 0
    })
}

pub(super) fn decode_correction(response: Response) -> Result<String, CorrectionError> {
    let choice = decode_chat_choice(response)?;
    if choice.finish_reason != "stop" {
        return Err(CorrectionError::IncompleteResponse);
    }
    if choice.message.content.trim().is_empty() {
        return Err(CorrectionError::InvalidResponse);
    }
    Ok(choice.message.content)
}

pub(super) fn decode_warmup(response: Response) -> Result<(), CorrectionError> {
    let choice = decode_chat_choice(response)?;
    match choice.finish_reason.as_str() {
        "stop" | "length" => Ok(()),
        _ => Err(CorrectionError::IncompleteResponse),
    }
}

fn decode_chat_choice(response: Response) -> Result<Choice, CorrectionError> {
    if !response.is_success() {
        return Err(CorrectionError::Http);
    }

    let response: ChatResponse =
        serde_json::from_slice(&response.body).map_err(|_| CorrectionError::InvalidResponse)?;
    response
        .choices
        .into_iter()
        .next()
        .ok_or(CorrectionError::InvalidResponse)
}

#[derive(Clone, Copy)]
pub(super) enum SlotAction {
    Save,
    Restore,
}

impl SlotAction {
    pub(super) fn endpoint(self) -> &'static str {
        match self {
            Self::Save => "/slots/0?action=save",
            Self::Restore => "/slots/0?action=restore",
        }
    }
}

pub(super) fn encode_slot() -> String {
    serde_json::json!({ "filename": SLOT_FILENAME }).to_string()
}

pub(super) fn decode_slot(response: Response, action: SlotAction) -> Result<u64, CorrectionError> {
    if !response.is_success() {
        return Err(CorrectionError::Http);
    }

    let response: SlotResponse =
        serde_json::from_slice(&response.body).map_err(|_| CorrectionError::InvalidResponse)?;
    let count = match action {
        SlotAction::Save => response.n_saved,
        SlotAction::Restore => response.n_restored,
    };
    count
        .filter(|&count| response.id_slot == 0 && count > 0)
        .ok_or(CorrectionError::InvalidResponse)
}

#[derive(Deserialize)]
struct SlotResponse {
    id_slot: u64,
    n_saved: Option<u64>,
    n_restored: Option<u64>,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    finish_reason: String,
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    content: String,
}

#[cfg(test)]
#[path = "../../tests/unit/correction/protocol.rs"]
mod tests;
