use super::*;
use linewise_core::{
    cachekey::content_hash,
    native_stage::{NativeStageOperation, NativeStageRequest, NativeStageState},
    processing_queue::WorkerLease,
};
use serde_json::{json, Value};

fn permit() -> NativeStageRecord {
    let reference = |path: &str| NativeFileRef {
        path: path.into(),
        sha256: content_hash(b"fixture"),
        byte_len: 7,
    };
    let request = NativeStageRequest::new(
        content_hash(b"stage"),
        NativeStageOperation::Transcribe {
            pcm: reference("owned/pcm.wav"),
            model: reference("models/local.bin"),
            language: "en".into(),
        },
    )
    .unwrap();
    NativeStageRecord {
        key: NativeStageKey {
            request_id: "019a0000-0000-7000-8000-000000009991".into(),
            worker: WorkerLease {
                owner_id: "fixture-owner".into(),
                term: 1,
            },
            generation: 2,
            stage_id: request.stage_id.clone(),
            attempt: 3,
            request_hash: request.request_hash.clone(),
            broker_session: "fixture-session".into(),
        },
        request,
        output_path: "owned/完整 👩‍💻 e\u{301}/response.json".into(),
        state: NativeStageState::Running,
        revision: 1,
        cancel_requested: false,
        artifact: None,
        stop: None,
    }
}
fn reply(permit: &NativeStageRecord) -> Value {
    json!({"key":permit.key,"status":"exited","outcome":"artifact","artifact":{
        "path":permit.output_path,"sha256":content_hash(b"raw"),"byte_len":3},"code":"artifact_persisted"})
}
fn decode(permit: &NativeStageRecord, value: Value) -> NativeCall {
    call_from_transport(permit, Ok(value.to_string()))
}
fn assert_unknown(call: NativeCall) {
    assert!(call.exit.is_none());
    assert!(call.artifact.is_none());
    assert_eq!(call.outcome, NativeOutcome::Failed);
}

#[test]
fn matching_known_exit_preserves_unicode_descriptor_without_reading_or_parsing_raw() {
    let permit = permit();
    let call = decode(&permit, reply(&permit));
    assert_eq!(call.exit.unwrap().key(), &permit.key);
    assert_eq!(call.outcome, NativeOutcome::Artifact);
    assert_eq!(call.artifact.unwrap().file.path, permit.output_path);
}
#[test]
fn unknown_cleanup_can_preserve_artifact_but_never_supplies_exit() {
    let permit = permit();
    let mut value = reply(&permit);
    value["status"] = "unknown".into();
    value["code"] = "cleanup_unconfirmed".into();
    let call = decode(&permit, value);
    assert!(call.exit.is_none());
    assert!(call.artifact.is_some());
    assert_eq!(call.outcome, NativeOutcome::Artifact);
}
#[test]
fn cancellation_and_failed_artifact_receipts_are_distinct_from_cancel_notification() {
    let permit = permit();
    for code in ["cancelled_before_start", "cancelled_after_exit"] {
        let value = json!({"key":permit.key,"status":"exited","outcome":"cancelled","artifact":null,"code":code});
        let call = decode(&permit, value);
        assert_eq!(call.outcome, NativeOutcome::Cancelled);
        assert!(call.exit.is_some());
        assert!(call.artifact.is_none());
    }
    for code in ["raw_size_exceeded", "artifact_publication_failed"] {
        let mut value = reply(&permit);
        value["outcome"] = "failed".into();
        value["code"] = code.into();
        let call = decode(&permit, value);
        assert_eq!(call.outcome, NativeOutcome::Failed);
        assert!(call.artifact.is_some());
        assert!(call.exit.is_some());
    }
}
#[test]
fn key_owner_term_generation_attempt_hash_and_session_must_all_match() {
    let permit = permit();
    for field in ["request_id", "stage_id", "request_hash", "broker_session"] {
        let mut value = reply(&permit);
        value["key"][field] = "different".into();
        assert_unknown(decode(&permit, value));
    }
    for field in ["generation", "attempt"] {
        let mut value = reply(&permit);
        value["key"][field] = 999.into();
        assert_unknown(decode(&permit, value));
    }
    for (field, value) in [("owner_id", json!("other")), ("term", json!(999))] {
        let mut response = reply(&permit);
        response["key"]["worker"][field] = value;
        assert_unknown(decode(&permit, response));
    }
}
#[test]
fn unknown_fields_missing_tags_invalid_codes_and_wrong_types_cannot_mint_proof() {
    let permit = permit();
    for field in ["key", "status", "outcome", "artifact", "code"] {
        let mut value = reply(&permit);
        value.as_object_mut().unwrap().remove(field);
        // artifact must also be an explicit field, not an implicit missing None.
        assert_unknown(decode(&permit, value));
    }
    for field in ["stopped", "exited", "raw", "extra"] {
        let mut value = reply(&permit);
        value[field] = true.into();
        assert_unknown(decode(&permit, value));
    }
    for (field, value) in [
        ("status", json!(true)),
        ("status", json!("stopped")),
        ("outcome", json!("success")),
        ("code", json!("exception body / secret")),
        ("code", json!("future_code")),
        ("artifact", json!([])),
    ] {
        let mut response = reply(&permit);
        response[field] = value;
        assert_unknown(decode(&permit, response));
    }
    for nested in ["key", "artifact"] {
        let mut value = reply(&permit);
        value[nested]["stopped"] = true.into();
        assert_unknown(decode(&permit, value));
    }
    let mut cancelled = json!({"key":permit.key,"status":"exited","outcome":"cancelled","artifact":null,"code":"cancelled_after_exit"});
    cancelled.as_object_mut().unwrap().remove("artifact");
    assert_unknown(decode(&permit, cancelled));
}
#[test]
fn malformed_artifacts_and_cleanup_contradictions_remain_unknown() {
    let permit = permit();
    for (field, value) in [
        ("path", json!("other/output")),
        ("sha256", json!("bad")),
        ("byte_len", json!(0)),
        ("byte_len", json!(-1)),
    ] {
        let mut response = reply(&permit);
        response["artifact"][field] = value;
        assert_unknown(decode(&permit, response));
    }
    for (field, value) in [
        ("code", json!("cleanup_unconfirmed")),
        ("artifact", Value::Null),
        ("outcome", json!("cancelled")),
        ("status", json!("unknown")),
    ] {
        let mut response = reply(&permit);
        response[field] = value;
        assert_unknown(decode(&permit, response));
    }
}
#[test]
fn duplicate_fields_and_json_trailing_data_are_rejected_before_value_overwrite() {
    let permit = permit();
    let original = reply(&permit).to_string();
    for extra in [
        "\"status\":\"exited\"",
        "\"code\":\"artifact_persisted\"",
        "\"outcome\":\"artifact\"",
        &format!("\"key\":{}", serde_json::to_string(&permit.key).unwrap()),
        "\"artifact\":null",
    ] {
        let duplicate = format!("{{{extra},{}", &original[1..]);
        assert_unknown(call_from_transport(&permit, Ok(duplicate)));
    }
    for (field, repeated) in [
        ("\"term\":1", "\"term\":1,\"term\":1"),
        ("\"attempt\":3", "\"attempt\":3,\"attempt\":3"),
        ("\"byte_len\":3", "\"byte_len\":3,\"byte_len\":3"),
    ] {
        assert!(original.contains(field));
        assert_unknown(call_from_transport(
            &permit,
            Ok(original.replace(field, repeated)),
        ));
    }
    assert_unknown(call_from_transport(&permit, Ok(format!("{original}{{}}"))));
    assert_unknown(call_from_transport(&permit, Ok("{invalid".into())));
    let mut oversized = reply(&permit);
    oversized["code"] = "a".repeat(MAX_RECEIPT_BYTES).into();
    assert_unknown(decode(&permit, oversized));
}
#[test]
fn every_transport_error_is_unknown_not_a_native_exit() {
    let permit = permit();
    for error in [
        JvmTransportError::Unavailable,
        JvmTransportError::JavaException,
        JvmTransportError::InvalidRequest,
        JvmTransportError::InvalidReturn,
    ] {
        assert_unknown(call_from_transport(&permit, Err(error)));
    }
}
