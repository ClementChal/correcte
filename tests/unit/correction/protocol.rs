use super::{decode_correction, encode_correction};
use crate::correction::{CorrectionErrorCategory, prompt_for, transport::Response};
use crate::i18n::Language;

#[test]
fn separates_localized_prompt_and_multiline_user_text() {
    let text = "Elle a vus.\nÇa va ?";
    for language in [
        Language::English,
        Language::French,
        Language::Spanish,
        Language::German,
    ] {
        let prompt = prompt_for(language);
        let body: serde_json::Value =
            serde_json::from_str(&encode_correction(prompt, text)).unwrap();
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], prompt);
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][1]["content"], text);
        assert_eq!(body["stream"], false);
        assert_eq!(body["temperature"], 0);
    }
}

#[test]
fn complete_content_preserves_whitespace() {
    let result = decode_correction(Response {
        status: 200,
        body: br#"{"choices":[{"finish_reason":"stop","message":{"content":" First line\nSecond line\n"}}]}"#.to_vec(),
    });
    assert_eq!(result.unwrap(), " First line\nSecond line\n");
}

#[test]
fn rejects_http_errors_blank_content_invalid_json_and_incomplete_output() {
    use CorrectionErrorCategory as Category;

    for (status, body, expected) in [
        (401, "{}", Category::Http),
        (500, "{}", Category::Http),
        (200, "broken JSON", Category::InvalidResponse),
        (200, r#"{"choices":[]}"#, Category::InvalidResponse),
        (
            200,
            r#"{"choices":[{"finish_reason":"stop","message":{"content":"  \n"}}]}"#,
            Category::InvalidResponse,
        ),
        (
            200,
            r#"{"choices":[{"finish_reason":"length","message":{"content":"incomplete"}}]}"#,
            Category::IncompleteResponse,
        ),
    ] {
        let error = decode_correction(Response {
            status,
            body: body.as_bytes().to_vec(),
        })
        .unwrap_err();
        assert_eq!(error.category(), expected);
        assert!(error.can_reuse_server());
    }
}

#[test]
fn warmup_never_contains_editor_text() {
    let prompt = "Synthetic system prompt";
    let body: serde_json::Value = serde_json::from_str(&super::encode_warmup(prompt)).unwrap();
    let correction: serde_json::Value =
        serde_json::from_str(&encode_correction(prompt, "PRIVATE_TEST")).unwrap();
    assert_eq!(body["messages"][0], correction["messages"][0]);
    assert_eq!(body["messages"][1]["content"], ".");
    assert_eq!(body["max_tokens"], 1);
    assert!(!body.to_string().contains("PRIVATE_TEST"));
    assert_eq!(correction["messages"][1]["content"], "PRIVATE_TEST");
    assert!(correction.get("max_tokens").is_none());

    let truncated = Response {
        status: 200,
        body: br#"{"choices":[{"finish_reason":"length","message":{"content":"."}}]}"#.to_vec(),
    };
    assert!(decode_correction(truncated).is_err());
}

#[test]
fn warmup_accepts_only_valid_completed_or_length_limited_chat_responses() {
    use CorrectionErrorCategory as Category;

    for (status, body, expected) in [
        (
            200,
            r#"{"choices":[{"finish_reason":"length","message":{"role":"assistant","content":""}}]}"#,
            Ok(()),
        ),
        (
            200,
            r#"{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"."}}]}"#,
            Ok(()),
        ),
        (
            404,
            r#"{"choices":[{"finish_reason":"length","message":{"content":"."}}]}"#,
            Err(Category::Http),
        ),
        (200, "broken JSON", Err(Category::InvalidResponse)),
        (200, r#"{"choices":[]}"#, Err(Category::InvalidResponse)),
        (
            200,
            r#"{"choices":[{"finish_reason":"length","message":{}}]}"#,
            Err(Category::InvalidResponse),
        ),
        (
            200,
            r#"{"choices":[{"finish_reason":"tool_calls","message":{"content":"."}}]}"#,
            Err(Category::IncompleteResponse),
        ),
    ] {
        let response = Response {
            status,
            body: body.as_bytes().to_vec(),
        };
        assert_eq!(
            super::decode_warmup(response).map_err(|error| error.category()),
            expected
        );
    }
}

#[test]
fn slot_response_requires_success_right_slot_and_positive_action_count() {
    use super::{
        SlotAction::{Restore, Save},
        decode_slot,
    };
    use CorrectionErrorCategory as Category;

    for (action, status, body, expected) in [
        (
            Save,
            200,
            r#"{"id_slot":0,"filename":"slot.bin","n_saved":42,"n_written":1024,"timings":{"save_ms":1}}"#,
            Ok(42),
        ),
        (
            Restore,
            200,
            r#"{"id_slot":0,"filename":"slot.bin","n_restored":21,"n_read":512,"timings":{"restore_ms":1}}"#,
            Ok(21),
        ),
        (
            Save,
            404,
            r#"{"id_slot":0,"n_saved":42}"#,
            Err(Category::Http),
        ),
        (Restore, 200, "broken JSON", Err(Category::InvalidResponse)),
        (
            Save,
            200,
            r#"{"id_slot":0,"n_saved":0}"#,
            Err(Category::InvalidResponse),
        ),
        (
            Restore,
            200,
            r#"{"id_slot":1,"n_restored":21}"#,
            Err(Category::InvalidResponse),
        ),
        (
            Restore,
            200,
            r#"{"id_slot":0,"n_saved":42}"#,
            Err(Category::InvalidResponse),
        ),
        (
            Save,
            200,
            r#"{"id_slot":0,"n_saved":-1}"#,
            Err(Category::InvalidResponse),
        ),
    ] {
        let response = Response {
            status,
            body: body.as_bytes().to_vec(),
        };
        assert_eq!(
            decode_slot(response, action).map_err(|error| error.category()),
            expected
        );
    }
}
