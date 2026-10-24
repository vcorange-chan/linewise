//! Controlled App/provider tests only; these do not run a GPU, model or HTTP.
use async_trait::async_trait;
use linewise_app::{
    audio_import::{
        configured_text_audio_processing_identity, LocalAsrRequest, ProcessAudioRequest,
    },
    contract::Event,
    preparation::PrepareCourseRequest,
    App, AppError,
};
use linewise_core::{cachekey::content_hash, Subtitle, SubtitleCue};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    NotSentCause, ProviderError,
};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

struct Text {
    id: &'static str,
    operations: Mutex<Vec<String>>,
}
impl Text {
    fn new(id: &'static str) -> Arc<Self> {
        Arc::new(Self {
            id,
            operations: Mutex::new(Vec::new()),
        })
    }
}
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        self.id
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let operation = input["operation"].as_str().unwrap();
        self.operations.lock().unwrap().push(operation.into());
        match operation {
            "group_fragments" => Ok(br#"{"groups":[[0]]}"#.to_vec()),
            "translate" => {
                Ok(serde_json::to_vec(&serde_json::json!({"translation":"你好。"})).unwrap())
            }
            "rewrite_sentence" => Err(ProviderError::NotSent {
                cause: NotSentCause::InvalidInput {
                    detail: "operation is not configured".into(),
                },
            }),
            other => panic!("unexpected text/provider operation: {other}"),
        }
    }
}
struct Asr {
    local: bool,
    calls: AtomicUsize,
    task: Mutex<String>,
    request: Mutex<Vec<u8>>,
    wire: Vec<u8>,
}
impl Asr {
    fn new(local: bool) -> Arc<Self> {
        Arc::new(Self {
            local,
            calls: AtomicUsize::new(0),
            task: Mutex::new(String::new()),
            request: Mutex::new(Vec::new()),
            wire: serde_json::to_vec(&Subtitle {
                lang: "en".into(),
                cues: vec![SubtitleCue {
                    id: 0,
                    start_ms: 0,
                    end_ms: 1000,
                    end_estimated: false,
                    text: "Hello.".into(),
                    words: vec![],
                }],
            })
            .unwrap(),
        })
    }
}
#[async_trait]
impl RawProvider for Asr {
    fn identity(&self) -> &str {
        "controlled-local-cuda-v1"
    }
    fn capability(&self) -> DispatchCapability {
        if self.local {
            DispatchCapability::LocalReadOnly
        } else {
            DispatchCapability::External
        }
    }
    async fn send(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.task.lock().unwrap() = task.into();
        *self.request.lock().unwrap() = request.to_vec();
        Ok(self.wire.clone())
    }
}
fn request() -> ProcessAudioRequest {
    ProcessAudioRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000064".into(),
        audio_path: "private-controlled.wav".into(),
        source_hash: content_hash(b"controlled-audio"),
        origin_hash: None,
        language: "en".into(),
        media_duration_ms: 1000,
    }
}

#[test]
fn legacy_audio_fingerprint_stays_byte_compatible() {
    let text = Text::new("configured-text-a");
    let asr = Asr::new(true);
    let mut app = App::new(SqliteStores::memory().unwrap(), text);
    let input = request();
    let result = futures::executor::block_on(app.process_audio(input.clone(), asr, 100)).unwrap();
    let golden = format!(
        r#"{{"processing_version":1,"source_hash":"{}","language":"en","duration_ms":1000,"asr_identity":"controlled-local-cuda-v1"}}"#,
        input.source_hash,
    );
    assert_eq!(
        app.material(&result.material_id)
            .unwrap()
            .unwrap()
            .processing_fingerprint,
        content_hash(golden.as_bytes())
    );
}

#[test]
fn configured_media_failure_reopens_from_raw_and_excludes_current_cloud_asr_identity() {
    let root = std::env::temp_dir().join(format!(
        "linewise-configured-audio-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("state.sqlite");
    let text = Text::new("configured-text-a");
    let cloud = Text::new("selected-cloud-asr-must-not-run");
    let asr = Asr::new(true);
    let stores = SqliteStores::open(&path).unwrap();
    let journal = stores.checkpoints.clone();
    let mut app = App::new(stores, text.clone());
    app.replace_services(text.clone(), Some(cloud.clone()));
    let error = futures::executor::block_on(
        app.process_audio_with_configured_text_services_and_completion(
            request(),
            asr.clone(),
            100,
            |app, result| {
                assert_eq!(
                    app.material(&result.material_id)?.unwrap().raw.cues[0].text,
                    "Hello."
                );
                Err(AppError::Invalid("controlled media tail failed".into()))
            },
        ),
    )
    .unwrap_err();
    assert!(error.to_string().contains("controlled media tail failed"));
    assert_eq!(
        journal
            .raw_response(&asr.task.lock().unwrap())
            .unwrap()
            .unwrap(),
        asr.wire
    );
    assert!(!app
        .events_since(0)
        .iter()
        .any(|event| matches!(event.event, Event::MaterialReady { .. })));
    let original_request = asr.request.lock().unwrap().clone();
    assert_eq!(
        original_request,
        serde_json::to_vec(&LocalAsrRequest {
            operation: "transcribe_audio".into(),
            audio_path: request().audio_path,
            source_hash: request().source_hash,
            language: "en".into(),
        })
        .unwrap()
    );
    drop(journal);
    drop(app);

    let stores = SqliteStores::open(&path).unwrap();
    let mut app = App::new(stores, text.clone());
    let changed_text = Text::new("configured-text-b");
    app.replace_services(changed_text.clone(), Some(cloud.clone()));
    assert!(
        futures::executor::block_on(app.process_audio_with_configured_text_services(
            request(),
            asr.clone(),
            101,
        ))
        .is_err()
    );
    assert!(changed_text.operations.lock().unwrap().is_empty());
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);

    let changed_cloud = Text::new("different-current-cloud-asr");
    app.replace_services(text.clone(), Some(changed_cloud.clone()));
    let repaired = AtomicUsize::new(0);
    let result = futures::executor::block_on(
        app.process_audio_with_configured_text_services_and_completion(
            request(),
            asr.clone(),
            102,
            |_, _| {
                repaired.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        ),
    )
    .unwrap();
    assert_eq!(result.sentence_count, 1);
    assert_eq!(repaired.load(Ordering::SeqCst), 1);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        text.operations.lock().unwrap().as_slice(),
        ["group_fragments"]
    );
    assert!(cloud.operations.lock().unwrap().is_empty());
    assert!(changed_cloud.operations.lock().unwrap().is_empty());
    assert_eq!(asr.request.lock().unwrap().as_slice(), original_request);
    assert_ne!(
        configured_text_audio_processing_identity(asr.identity(), text.identity()),
        configured_text_audio_processing_identity(asr.identity(), changed_text.identity())
    );
    futures::executor::block_on(
        app.process_audio_with_configured_text_services_and_completion(
            request(),
            asr,
            103,
            |_, _| panic!("finished receipt must not rerun the media tail"),
        ),
    )
    .unwrap();
    assert_eq!(repaired.load(Ordering::SeqCst), 1);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn one_text_model_can_group_and_translate_with_unconfigured_cleanup_preserving_original() {
    let text = Text::new("one-local-text-model");
    let asr = Asr::new(true);
    let mut app = App::new(SqliteStores::memory().unwrap(), text.clone());
    let result = futures::executor::block_on(app.process_audio_with_configured_text_services(
        request(),
        asr.clone(),
        100,
    ))
    .unwrap();
    let course = futures::executor::block_on(app.prepare_course(
        PrepareCourseRequest {
            text_batch_recipe: None,
            request_id: "019a0000-0000-7000-8000-000000000065".into(),
            material_id: result.material_id,
            target_language: "zh".into(),
            batch_review: None,
        },
        101,
    ))
    .unwrap();
    assert_eq!(course.sentences[0].raw_text, "Hello.");
    assert_eq!(course.sentences[0].clean_text, "Hello.");
    assert_eq!(course.sentences[0].translation.as_deref(), Some("你好。"));
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        text.operations.lock().unwrap().as_slice(),
        ["group_fragments", "rewrite_sentence", "translate"]
    );
}

#[test]
fn configured_local_entry_rejects_external_asr_without_dispatch() {
    let text = Text::new("configured-text");
    let asr = Asr::new(false);
    let mut app = App::new(SqliteStores::memory().unwrap(), text.clone());
    let error = futures::executor::block_on(app.process_audio_with_configured_text_services(
        request(),
        asr.clone(),
        100,
    ))
    .unwrap_err();
    assert!(error.to_string().contains("trusted local ASR"));
    assert_eq!(asr.calls.load(Ordering::SeqCst), 0);
    assert!(text.operations.lock().unwrap().is_empty());
}

#[derive(Clone, Copy)]
enum GroupFault {
    Unknown,
    InvalidCoverage,
    InvalidJson,
}
struct FailingGrouping {
    fault: GroupFault,
    calls: AtomicUsize,
    cancel_after_send: Mutex<Option<linewise_app::cancellation::CancellationToken>>,
}
impl FailingGrouping {
    fn new(fault: GroupFault) -> Arc<Self> {
        Arc::new(Self {
            fault,
            calls: AtomicUsize::new(0),
            cancel_after_send: Mutex::new(None),
        })
    }
}
#[async_trait]
impl RawProvider for FailingGrouping {
    fn identity(&self) -> &str {
        "configured-text-failure-v1"
    }
    async fn send(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let input: serde_json::Value = serde_json::from_slice(request).unwrap();
        assert!(matches!(
            input["operation"].as_str(),
            Some("group_fragments" | "rewrite_sentence" | "translate")
        ));
        if let Some(cancel) = self.cancel_after_send.lock().unwrap().as_ref() {
            cancel.cancel();
        }
        match self.fault {
            GroupFault::Unknown => Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            }),
            GroupFault::InvalidCoverage => Ok(br#"{"groups":[[0]]}"#.to_vec()),
            GroupFault::InvalidJson => Ok(b"not-json".to_vec()),
        }
    }
}
fn multi_cue_asr() -> Arc<Asr> {
    Arc::new(Asr {
        local: true,
        calls: AtomicUsize::new(0),
        task: Mutex::default(),
        request: Mutex::default(),
        wire: serde_json::to_vec(&Subtitle {
            lang: "en".into(),
            cues: vec![
                SubtitleCue {
                    id: 0,
                    start_ms: 0,
                    end_ms: 700,
                    end_estimated: false,
                    text: "Hello there. Another idea.".into(),
                    words: vec![],
                },
                SubtitleCue {
                    id: 1,
                    start_ms: 700,
                    end_ms: 1000,
                    end_estimated: false,
                    text: "Unfinished tail".into(),
                    words: vec![],
                },
            ],
        })
        .unwrap(),
    })
}
fn assert_retained(app: &App, id: &str, asr: &Asr) {
    let material = app.material(id).unwrap().unwrap();
    let original: Subtitle = serde_json::from_slice(&asr.wire).unwrap();
    assert_eq!(material.raw, original);
    let joined = linewise_core::segment_cues(&original.cues, &[vec![0, 1]]).unwrap();
    assert_eq!(
        material
            .sentences
            .iter()
            .map(|s| s.raw_text.as_str())
            .collect::<String>(),
        joined[0].raw_text
    );
    assert_eq!(material.sentences.first().unwrap().start_ms, 0);
    assert_eq!(material.sentences.last().unwrap().end_ms, 1000);
    assert!(material
        .sentences
        .iter()
        .all(|s| s.fidelity == linewise_core::SplitFidelity::Degraded && s.words.is_empty()));
    let course = app.course(id).unwrap();
    assert!(course.sentences.iter().all(|s| s
        .fallback_reason
        .as_deref()
        .is_some_and(|r| r.contains("语义划句未完成") && r.contains("原文原声"))));
}
#[test]
fn configured_failure_waits_for_decision_then_confirmed_original_reuses_saved_asr() {
    let text = FailingGrouping::new(GroupFault::Unknown);
    let asr = multi_cue_asr();
    let mut app = App::new(SqliteStores::memory().unwrap(), text.clone());
    assert!(
        futures::executor::block_on(app.process_audio_with_configured_text_services(
            request(),
            asr.clone(),
            100
        ))
        .is_err()
    );
    assert!(
        app.material(&request().source_hash).unwrap().is_none(),
        "ordinary failures must wait for user decision"
    );
    let result = futures::executor::block_on(app.process_audio_with_confirmed_original_grouping(
        request(),
        asr.clone(),
        101,
        |_, _| Ok(()),
    ))
    .unwrap();
    assert_retained(&app, &result.material_id, &asr);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 1);
    let replay = futures::executor::block_on(app.process_audio_with_configured_text_services(
        request(),
        asr.clone(),
        102,
    ))
    .unwrap();
    assert_eq!(result, replay);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 1);
}
#[test]
fn invalid_semantic_response_waits_for_decision_and_explicit_helper_keeps_all_cues() {
    for fault in [GroupFault::InvalidJson, GroupFault::InvalidCoverage] {
        let text = FailingGrouping::new(fault);
        let asr = multi_cue_asr();
        let mut app = App::new(SqliteStores::memory().unwrap(), text.clone());
        assert!(matches!(
            futures::executor::block_on(app.process_audio_with_configured_text_services(
                request(),
                asr.clone(),
                100
            )),
            Err(AppError::TextStageFailure { .. })
        ));
        assert!(app.material(&request().source_hash).unwrap().is_none());
        let result =
            futures::executor::block_on(app.process_audio_with_confirmed_original_grouping(
                request(),
                asr.clone(),
                101,
                |_, _| Ok(()),
            ))
            .unwrap();
        assert_retained(&app, &result.material_id, &asr);
        assert_eq!(text.calls.load(Ordering::SeqCst), 1);
    }
}
#[test]
fn confirmed_original_helper_recovers_after_cold_reopen_without_asr_or_unknown_resend() {
    let root = std::env::temp_dir().join(format!(
        "linewise-group-recovery-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("state.sqlite");
    let text = FailingGrouping::new(GroupFault::Unknown);
    let asr = multi_cue_asr();
    let mut app = App::new(SqliteStores::open(&path).unwrap(), text.clone());
    assert!(
        futures::executor::block_on(app.process_audio_with_configured_text_services(
            request(),
            asr.clone(),
            100
        ))
        .is_err()
    );
    assert!(app.material(&request().source_hash).unwrap().is_none());
    drop(app);
    let stores = SqliteStores::open(&path).unwrap();
    let journal = stores.checkpoints.clone();
    let before = rusqlite::Connection::open(&path).unwrap();
    let count_before: i64 = before
        .query_row("SELECT count(*) FROM dispatch_attempt_audit", [], |row| {
            row.get(0)
        })
        .unwrap();
    let mut app = App::new(stores, text.clone());
    // This direct helper call models a composition root whose durable decision
    // was already accepted; it does not test the pending UI/queue protocol.
    let result = futures::executor::block_on(app.process_audio_with_confirmed_original_grouping(
        request(),
        asr.clone(),
        101,
        |_, _| Ok(()),
    ))
    .unwrap();
    assert_retained(&app, &result.material_id, &asr);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        journal
            .raw_response(&asr.task.lock().unwrap())
            .unwrap()
            .unwrap(),
        asr.wire
    );
    let count_after: i64 = before
        .query_row("SELECT count(*) FROM dispatch_attempt_audit", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(
        count_before, count_after,
        "confirmed original recovery must not append a new dispatch attempt"
    );
    drop(before);
    drop(journal);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn optional_preparation_unknown_keeps_the_explicitly_preserved_original_course() {
    let text = FailingGrouping::new(GroupFault::Unknown);
    let asr = multi_cue_asr();
    let mut app = App::new(SqliteStores::memory().unwrap(), text.clone());
    assert!(
        futures::executor::block_on(app.process_audio_with_configured_text_services(
            request(),
            asr.clone(),
            100
        ))
        .is_err()
    );
    let result = futures::executor::block_on(app.process_audio_with_confirmed_original_grouping(
        request(),
        asr.clone(),
        101,
        |_, _| Ok(()),
    ))
    .unwrap();
    let _ = futures::executor::block_on(app.prepare_course(
        PrepareCourseRequest {
            text_batch_recipe: None,
            request_id: "019a0000-0000-7000-8000-000000000066".into(),
            material_id: result.material_id.clone(),
            target_language: "zh".into(),
            batch_review: None,
        },
        102,
    ));
    assert_eq!(
        app.material(&result.material_id).unwrap().unwrap().raw,
        serde_json::from_slice::<Subtitle>(&asr.wire).unwrap()
    );
    assert!(app
        .course(&result.material_id)
        .unwrap()
        .sentences
        .iter()
        .all(|s| s.raw_text == s.clean_text));
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
}
#[test]
fn cancelled_confirmed_recovery_never_publishes_a_successful_course() {
    let text = FailingGrouping::new(GroupFault::Unknown);
    let asr = multi_cue_asr();
    let mut app = App::new(SqliteStores::memory().unwrap(), text.clone());
    assert!(
        futures::executor::block_on(app.process_audio_with_configured_text_services(
            request(),
            asr.clone(),
            100
        ))
        .is_err()
    );
    app.cancellation_token().cancel();
    assert!(matches!(
        futures::executor::block_on(app.process_audio_with_confirmed_original_grouping(
            request(),
            asr.clone(),
            101,
            |_, _| Ok(())
        )),
        Err(AppError::Cancelled)
    ));
    assert!(app.material(&request().source_hash).unwrap().is_none());
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 1);
}
#[test]
fn invalid_asr_timeline_remains_required_failure_instead_of_grouping_fallback() {
    let text = FailingGrouping::new(GroupFault::Unknown);
    let asr = multi_cue_asr();
    let mut input = request();
    input.media_duration_ms = 900;
    let mut app = App::new(SqliteStores::memory().unwrap(), text.clone());
    assert!(matches!(
        futures::executor::block_on(app.process_audio_with_configured_text_services(
            input.clone(),
            asr,
            100
        )),
        Err(AppError::Invalid(_))
    ));
    assert!(app.material(&input.source_hash).unwrap().is_none());
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
}
