use linewise_providers::config::{
    ChatProfile, ChatRequestOptions, DeepSeekThinking, Operation, OperationRoutes, ProviderConfig,
};
fn config() -> ProviderConfig {
    let profile = ChatProfile {
        id: "group".into(),
        endpoint: "https://service.invalid/chat".into(),
        model: "same-model".into(),
        credential_ref: "same-ref".into(),
        timeout_ms: 10000,
        request_options: None,
        max_concurrency: None,
    };
    let mut rewrite = profile.clone();
    rewrite.id = "rewrite".into();
    let mut translate = profile.clone();
    translate.id = "translate".into();
    ProviderConfig {
        profiles: vec![profile, rewrite, translate],
        routes: OperationRoutes {
            text_processing: None,
            group_fragments: Some("group".into()),
            rewrite_sentence: Some("rewrite".into()),
            verify_equivalence: None,
            translate: Some("translate".into()),
        },
    }
}
#[test]
fn joined_capability_requires_identical_actual_service_not_profile_id_or_supplier_name() {
    let original = config();
    assert!(original.validate().is_ok());
    assert!(original.can_process_transcript_batch(true));
    for changed_field in ["endpoint", "model", "credential", "options"] {
        let mut changed = original.clone();
        match changed_field {
            "endpoint" => changed.profiles[1].endpoint = "https://another.invalid/chat".into(),
            "model" => changed.profiles[1].model = "another-model".into(),
            "credential" => changed.profiles[1].credential_ref = "another-ref".into(),
            "options" => {
                changed.profiles[1].request_options = Some(ChatRequestOptions::Deepseek {
                    thinking: DeepSeekThinking::Disabled,
                })
            }
            _ => unreachable!(),
        }
        assert!(
            !changed.can_process_transcript_batch(false),
            "{changed_field}"
        );
        assert!(
            !changed.can_process_transcript_batch(true),
            "{changed_field}"
        );
    }
    let mut controls = original;
    controls.profiles[1].timeout_ms = 5000;
    controls.profiles[1].max_concurrency = Some(1);
    controls.profiles[2].max_concurrency = Some(4);
    assert!(controls.can_process_transcript_batch(true));
}
#[test]
fn source_only_joint_does_not_require_or_compare_an_unused_mt_route() {
    let mut config = config();
    config.profiles[2].model = "different-mt".into();
    assert!(config.can_process_transcript_batch(false));
    assert!(!config.can_process_transcript_batch(true));
    config.routes.translate = None;
    assert!(config.can_process_transcript_batch(false));
    assert!(!config.can_process_transcript_batch(true));
    config.routes.rewrite_sentence = None;
    assert!(!config.can_process_transcript_batch(false));
}
#[test]
fn explicit_batch_operations_reuse_existing_routes_and_old_serialized_configuration() {
    let config = config();
    for (wire, operation, id) in [
        (
            "process_transcript_batch_v1",
            Operation::ProcessTranscriptBatchV1,
            "group",
        ),
        ("rewrite_batch_v1", Operation::RewriteBatchV1, "rewrite"),
        (
            "translate_batch_v1",
            Operation::TranslateBatchV1,
            "translate",
        ),
    ] {
        assert_eq!(Operation::parse(wire).unwrap(), operation);
        assert_eq!(
            serde_json::to_string(&operation).unwrap(),
            format!("\"{wire}\"")
        );
        assert_eq!(config.profile(operation).unwrap().id, id);
    }
    let serialized = serde_json::to_string(&config).unwrap();
    assert!(!serialized.contains("batch"));
    assert_eq!(
        serde_json::to_string(&serde_json::from_str::<ProviderConfig>(&serialized).unwrap())
            .unwrap(),
        serialized
    );
}

#[test]
fn optional_canonical_route_preserves_old_bytes_and_rejects_two_primary_truths() {
    let old = r#"{"group_fragments":"group","rewrite_sentence":"rewrite","verify_equivalence":null,"translate":"translate"}"#;
    let routes: OperationRoutes = serde_json::from_str(old).unwrap();
    assert!(routes.text_processing.is_none());
    assert_eq!(serde_json::to_string(&routes).unwrap(), old);
    let mut config = config();
    config.routes.text_processing = Some("group".into());
    assert_eq!(
        config.validate().unwrap_err(),
        "settings.conflicting_text_processing_routes"
    );
    config.routes.group_fragments = None;
    config.routes.rewrite_sentence = None;
    config.routes.translate = None;
    assert!(config.validate().is_ok());
    let serialized = serde_json::to_string(&config).unwrap();
    assert!(serialized.contains("text_processing"));
    assert_eq!(
        serde_json::from_str::<ProviderConfig>(&serialized).unwrap(),
        config
    );
    config.routes.text_processing = Some("missing".into());
    assert_eq!(
        config.validate().unwrap_err(),
        "settings.missing_route_profile"
    );
}
#[test]
fn canonical_primary_covers_all_old_and_batch_operations_but_review_stays_independent() {
    let mut config = config();
    config.profiles[2].model = "review-model".into();
    config.routes = OperationRoutes {
        group_fragments: None,
        rewrite_sentence: None,
        translate: None,
        verify_equivalence: Some("translate".into()),
        text_processing: Some("group".into()),
    };
    assert!(config.validate().is_ok());
    for operation in [
        Operation::GroupFragments,
        Operation::RewriteSentence,
        Operation::Translate,
        Operation::ProcessTranscriptBatchV1,
        Operation::RewriteBatchV1,
        Operation::TranslateBatchV1,
    ] {
        assert_eq!(config.profile(operation).unwrap().id, "group");
    }
    for operation in [Operation::VerifyEquivalence, Operation::ReviewBatch] {
        assert_eq!(config.profile(operation).unwrap().id, "translate");
    }
    let cap = config.text_batch_capability(true).unwrap();
    assert!(cap.joint && cap.rewrite && cap.translate);
    let source_cap = config.text_batch_capability(false).unwrap();
    assert!(source_cap.joint && source_cap.rewrite && !source_cap.translate);
}
#[test]
fn unconfigured_and_legacy_adapters_default_to_no_implicit_batch_upgrade() {
    use linewise_providers::transport::{RawProvider, UnconfiguredProvider};
    assert_eq!(UnconfiguredProvider.text_batch_capability(false), None);
    assert_eq!(UnconfiguredProvider.text_batch_capability(true), None);
    assert_eq!(ProviderConfig::default().text_batch_capability(true), None);
}
