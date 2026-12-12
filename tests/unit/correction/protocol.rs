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
