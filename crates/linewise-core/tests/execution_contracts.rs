use linewise_core::{
    cachekey::content_hash,
    execution::{valid_request_id, Checkpoint},
    DispatchStep,
};
use serde_json::json;

#[test]
fn checkpoint_contract_is_strict_and_uses_actual_byte_fingerprints() {
    let cp = Checkpoint {
        task_id: "t".into(),
        request_hash: content_hash(b"request"),
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    let value = serde_json::to_value(&cp).unwrap();
    assert_eq!(
        value,
        json!({"task_id":"t", "request_hash":content_hash(b"request"),"step":"dispatched","response_hash":null})
    );
    assert_eq!(
        serde_json::from_value::<Checkpoint>(value.clone()).unwrap(),
        cp
    );
    let mut extra = value.clone();
    extra["receipt"] = json!("unexpected");
    assert!(serde_json::from_value::<Checkpoint>(extra).is_err());
    for field in ["task_id", "request_hash", "step"] {
        let mut missing = value.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<Checkpoint>(missing).is_err());
    }
    let mut wrong_step = value;
    wrong_step["step"] = json!("pretend_saved");
    assert!(serde_json::from_value::<Checkpoint>(wrong_step).is_err());
    assert_eq!(
        content_hash(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_ne!(content_hash(b"a "), content_hash(b"a"));
}

#[test]
fn request_key_cannot_be_a_hash_draft_or_wrong_uuid_version() {
    assert!(valid_request_id("019a0000-0000-7000-8000-000000000001"));
    for id in [
        "draft_1",
        &"a".repeat(64),
        "019a0000-0000-4000-8000-000000000001",
        "019a0000-0000-7000-0000-000000000001",
    ] {
        assert!(!valid_request_id(id));
    }
}
