#![cfg(feature = "http")]
use linewise_providers::{
    config::{MemorySecrets, ProviderConfig},
    http::{decode_chat_response, HttpRegistry},
    transport::RawProvider,
};
use serde_json::json;
use std::sync::Arc;
const OPS: [&str; 4] = [
    "process_transcript_batch_v1",
    "rewrite_batch_v1",
    "translate_batch_v1",
    "review_batch",
];
fn provider() -> HttpRegistry {
    HttpRegistry::new(
        ProviderConfig::default(),
        Arc::new(MemorySecrets::default()),
    )
    .unwrap()
}
fn request(operation: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"operation":operation,"recipe":"cue_groups_and_text_v1","schema_version":1,"review_recipe":"batch_review_v1","thinking_recipe":"enabled_v1"})).unwrap()
}
fn raw(content: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"choices":[{"finish_reason":"stop","message":{"content":content}}]}))
        .unwrap()
}
#[test]
fn direct_json_and_single_lf_crlf_frames_preserve_inner_bytes_and_original_envelope() {
    let provider = provider();
    let inner = " \n{ \"schema_version\" : 1, \"corrections\" : [] } \n";
    for operation in OPS {
        let bytes = raw(inner);
        assert_eq!(
            provider
                .decode_response_for(&request(operation), &bytes)
                .unwrap(),
            inner.as_bytes()
        );
        for framed in [
            format!("```json\n{inner}\n```"),
            format!(" \r\n```json\r\n{inner}\r\n```\r\n\t"),
        ] {
            let bytes = raw(&framed);
            let original = bytes.clone();
            assert_eq!(decode_chat_response(&bytes).unwrap(), framed.as_bytes());
            assert_eq!(provider.decode_response(&bytes).unwrap(), framed.as_bytes());
            assert_eq!(
                provider
                    .decode_response_for(&request(operation), &bytes)
                    .unwrap(),
                inner.as_bytes()
            );
            assert_eq!(bytes, original);
        }
    }
}
#[test]
fn bad_frames_multiple_frames_trailing_prose_and_invalid_inner_json_are_rejected() {
    let provider = provider();
    let invalid = [
        "```json\n{}",
        "```\n{}\n```",
        "```js\n{}\n```",
        "```JSON\n{}\n```",
        "```json {} ```",
        "```json\n{}\n````",
        "````json\n{}\n```",
        "```json\n{}\n ```",
        "```json\n{}\n```\n```json\n{}\n```",
        "```json\n{}\n``` trailing",
        "```json\n{}\n```\nExplanation",
        "Explanation\n```json\n{}\n```",
        "```json\n{schema_version:1}\n```",
        "```json\n{\"schema_version\":1\n```",
        "```json\n{} {}\n```",
        "```json\n \n```",
        "not JSON",
    ];
    for operation in OPS {
        for content in invalid {
            let bytes = raw(content);
            assert!(
                provider
                    .decode_response_for(&request(operation), &bytes)
                    .is_err(),
                "{operation}: {content:?}"
            );
            assert_eq!(decode_chat_response(&bytes).unwrap(), content.as_bytes());
        }
    }
}
#[test]
fn legacy_operations_still_return_exact_fenced_or_invalid_content() {
    let provider = provider();
    for operation in [
        "group_fragments",
        "rewrite_sentence",
        "verify_equivalence",
        "translate",
        "unknown",
    ] {
        for content in ["```json\n{}\n```", "not JSON"] {
            assert_eq!(
                provider
                    .decode_response_for(&request(operation), &raw(content))
                    .unwrap(),
                content.as_bytes()
            );
        }
    }
}
#[test]
fn quoted_backticks_are_data_and_dto_validation_still_rejects_unknown_fields() {
    let provider = provider();
    let inner = r#"{"schema_version":1,"items":[{"index":0,"translation":"quoted ```json and ``` are data"}]}"#;
    let bytes = raw(&format!("```json\n{inner}\n```"));
    let decoded = provider
        .decode_response_for(&request("translate_batch_v1"), &bytes)
        .unwrap();
    assert_eq!(decoded, inner.as_bytes());
    assert!(
        serde_json::from_slice::<linewise_core::text_batch::TranslateBatchResponse>(&decoded)
            .is_ok()
    );
    let unchanged = r#"{ "unexpected": true, "schema_version": 1, "groups": [] }"#;
    let decoded = provider
        .decode_response_for(
            &request("process_transcript_batch_v1"),
            &raw(&format!("```json\n{unchanged}\n```")),
        )
        .unwrap();
    assert_eq!(decoded, unchanged.as_bytes());
    assert!(
        serde_json::from_slice::<linewise_core::text_batch::TranscriptBatchResponse>(&decoded)
            .is_err()
    );
}
#[test]
fn new_batch_content_budget_still_applies_before_unwrapping() {
    let provider = provider();
    let inner = format!(
        "\"{}\"",
        "x".repeat(linewise_core::text_batch::MAX_RESPONSE_BYTES)
    );
    let bytes = raw(&format!("```json\n{inner}\n```"));
    assert!(provider
        .decode_response_for(&request("process_transcript_batch_v1"), &bytes)
        .unwrap_err()
        .contains("bounded protocol"));
}
