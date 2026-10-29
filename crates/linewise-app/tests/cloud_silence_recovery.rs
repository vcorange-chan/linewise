//! Replay an actual adapter's saved terminal headers; no audio, key or network.
use futures::executor::block_on;
use linewise_app::executor;
use linewise_core::{
    cachekey::content_hash,
    dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent},
    execution::Checkpoint,
    processing_queue::ProviderFailureDetails,
    DispatchStep, Subtitle,
};
use linewise_providers::{cloud_asr::{cloud_asr_provider, CloudAsrConfig, CloudAsrKind}, config::MemorySecrets};
use linewise_storage::SqliteStores;
use std::sync::Arc;

fn fixture(kind: CloudAsrKind, status: u16, code: &str, unknown: bool) -> bool {
    let stores = SqliteStores::memory().unwrap();
    let provider = cloud_asr_provider(CloudAsrConfig {
        provider: kind, endpoint: "https://example.invalid/flash".into(),
        model: match kind {CloudAsrKind::OpenAiWhisper=>"whisper-1",CloudAsrKind::ElevenLabs=>"scribe_v2",_=>"bigmodel"}.into(), credential_ref: "absent-do-not-resolve".into(), timeout_ms: 100,
    }, Arc::new(MemorySecrets::default())).unwrap();
    let request = serde_json::to_vec(&serde_json::json!({"operation":"transcribe_audio",
        "audio_path":"missing-do-not-open.wav","source_hash":"a".repeat(64),"language":"en"})).unwrap();
    for step in [DispatchStep::Dispatched, DispatchStep::Sent] {
        stores.checkpoints.save(&Checkpoint {task_id:"recorded-tail".into(),
            request_hash:content_hash(&request),step,response_hash:None}).unwrap();
    }
    for event in [DispatchAuditEvent::Intent, if unknown {DispatchAuditEvent::Ambiguous} else {
        DispatchAuditEvent::PermanentRejected {code:u32::from(status), details:Some(Box::new(ProviderFailureDetails {
            http_status:Some(status),ws_message_type:None,vendor_code:Some(code.into()),
            message:"[Normal silence audio] no valid speech in audio".into(),request_id:Some("recorded-logid".into()),
        }))}
    }] {
        stores.checkpoints.append_dispatch_audit(&DispatchAuditEntry {task_id:"recorded-tail".into(),
            request_hash:content_hash(&request),attempt:1,event}).unwrap();
    }
    let audit = stores.checkpoints.dispatch_audit("recorded-tail").unwrap();
    for _ in 0..2 {
        let result: Result<Subtitle,_> = block_on(executor::execute(&*stores.checkpoints,&*provider,"recorded-tail",&request));
        let eligible = kind==CloudAsrKind::DoubaoFileFlash && status==200 && code=="20000003" && !unknown;
        assert_eq!(result.is_ok(),eligible,"{result:?}");
        if let Ok(subtitle) = result {assert!(subtitle.cues.is_empty());assert_eq!(subtitle.lang,"en");}
        assert_eq!(stores.checkpoints.dispatch_audit("recorded-tail").unwrap(),audit,
            "keep old classification; never append a new Intent or rewrite old evidence");
    }
    if kind==CloudAsrKind::DoubaoFileFlash && status==200 && code=="20000003" && !unknown {
        let raw = stores.checkpoints.raw_response("recorded-tail").unwrap().unwrap();
        let receipt: serde_json::Value=serde_json::from_slice(&raw).unwrap();
        assert_eq!(receipt["vendor_code"],"20000003");
        assert!(receipt["body_base64"].is_null(),"historical response body was not saved");
        assert_eq!(stores.checkpoints.trace("recorded-tail").unwrap().len(),3);
    } else {
        assert!(stores.checkpoints.raw_response("recorded-tail").unwrap().is_none());
    }
    true
}

#[test]
fn recorded_doubao_silence_finishes_under_the_same_request_without_resend() {
    fixture(CloudAsrKind::DoubaoFileFlash,200,"20000003",false);
}

#[test]
fn recorded_silence_does_not_promote_unknown_auth_empty_file_or_other_vendors() {
    for (kind,status,code,unknown) in [
        (CloudAsrKind::DoubaoFileFlash,200,"20000003",true),
        (CloudAsrKind::DoubaoFileFlash,500,"20000003",false),
        (CloudAsrKind::DoubaoFileFlash,401,"20000003",false),
        (CloudAsrKind::DoubaoFileFlash,200,"45000002",false),
        (CloudAsrKind::ElevenLabs,200,"20000003",false),
        (CloudAsrKind::OpenAiWhisper,200,"20000003",false),
    ] {fixture(kind,status,code,unknown);}
}
