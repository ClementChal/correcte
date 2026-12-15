use serde::Deserialize;

use super::{CorrectionError, transport::Response};

pub(super) const CHAT_ENDPOINT: &str = "/v1/chat/completions";

pub(super) fn encode_correction(prompt: &str, text: &str) -> String {
    serde_json::json!({
        "messages": [
            { "role": "system", "content": prompt },
            { "role": "user", "content": text }
        ],
        "stream": false,
        "temperature": 0
    })
    .to_string()
}

pub(super) fn decode_correction(response: Response) -> Result<String, CorrectionError> {
    if !response.is_success() {
        return Err(CorrectionError::Http);
    }

    let response: ChatResponse =
        serde_json::from_slice(&response.body).map_err(|_| CorrectionError::InvalidResponse)?;
    let choice = response
        .choices
        .into_iter()
        .next()
        .ok_or(CorrectionError::InvalidResponse)?;
    if choice.finish_reason != "stop" {
        return Err(CorrectionError::IncompleteResponse);
    }
    if choice.message.content.trim().is_empty() {
        return Err(CorrectionError::InvalidResponse);
    }
    Ok(choice.message.content)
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
