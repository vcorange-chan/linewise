//! Real SQLite upgrade/replay boundaries. Provider effects are controlled,
//! not an external-service or language-model quality acceptance test.
use async_trait::async_trait;
use linewise_app::{contract::ProcessSubtitleRequest, App, AppError};
use linewise_core::{
    cachekey::content_hash,
    dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent},
    execution::Checkpoint,
    ports::{IdemBegin, StoreBundle},
    DispatchStep, SubtitleCue, SubtitleFormat,
};
use linewise_providers::{transport::RawProvider, NotSentCause, ProviderError};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Provider {
    calls: Mutex<Vec<(String, Vec<u8>)>>,
    fail_first: bool,
}
#[async_trait]
impl RawProvider for Provider {
    fn identity(&self) -> &str {
        "vtt-upgrade-fixture-v1"
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let mut calls = self.calls.lock().unwrap();
        calls.push((task.into(), bytes.to_vec()));
        if self.fail_first && calls.len() == 1 {
            return Err(ProviderError::NotSent {
                cause: NotSentCause::TransportBeforeSend {
                    detail: "fixture before-send failure".into(),
                },
            });
        }
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
struct DifferentService(Arc<Provider>);
#[async_trait]
impl RawProvider for DifferentService {
    fn identity(&self) -> &str {
        "different-service"
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.send(task, bytes).await
    }
}
fn database() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/vtt-upgrade-tests");
    std::fs::create_dir_all(&root).unwrap();
    root.join(format!(
        "{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn request() -> ProcessSubtitleRequest {
    ProcessSubtitleRequest {
        idempotency_key: "019a0000-0000-7000-8000-00000000c911".into(),
        source: b"WEBVTT\n\ncue-one\n00:00:01.000 --> 00:00:02.000\n<v Lecturer>hello\n".to_vec(),
        format: SubtitleFormat::Vtt,
        language: "en".into(),
        media_duration_ms: None,
    }
}
fn fingerprint(request: &ProcessSubtitleRequest, version: u32) -> String {
    #[derive(Serialize)]
    struct ProcessingInput<'a> {
        processing_version: u32,
        request: &'a ProcessSubtitleRequest,
    }
    let mut input = request.clone();
    input.idempotency_key.clear();
    content_hash(
        &serde_json::to_vec(&ProcessingInput {
            processing_version: version,
            request: &input,
        })
        .unwrap(),
    )
}
fn old_request(request: &ProcessSubtitleRequest, provider: &Provider) -> (String, Vec<u8>) {
    #[derive(Serialize)]
    struct LegacyRequest<'a> {
        operation: &'static str,
        processing_version: u32,
        language: &'a str,
        cues: Vec<SubtitleCue>,
    }
    let source = std::str::from_utf8(&request.source).unwrap();
    let cues = linewise_core::parse::parse_vtt_legacy_v1(source);
    assert_eq!(cues[0].text, "<v Lecturer>hello");
    let bytes = serde_json::to_vec(&LegacyRequest {
        operation: "group_fragments",
        processing_version: 1,
        language: &request.language,
        cues,
    })
    .unwrap();
    let task = content_hash(format!("{}:{}", provider.identity(), content_hash(&bytes)).as_bytes());
    (task, bytes)
}
fn stage_v1(
    stores: &StoreBundle,
    input: &ProcessSubtitleRequest,
    provider: &Provider,
    raw: bool,
) -> (String, Vec<u8>) {
    assert_eq!(
        stores
            .idempotency
            .begin_processing(
                &input.idempotency_key,
                &fingerprint(input, 1),
                provider.identity(),
                None,
                1
            )
            .unwrap(),
        IdemBegin::Fresh
    );
    let (task, bytes) = old_request(input, provider);
    let mut cp = Checkpoint {
        task_id: task.clone(),
        request_hash: content_hash(&bytes),
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    stores.checkpoints.save(&cp).unwrap();
    cp.step = DispatchStep::Sent;
    stores.checkpoints.save(&cp).unwrap();
    stores
        .checkpoints
        .append_dispatch_audit(&DispatchAuditEntry {
            task_id: task.clone(),
            request_hash: cp.request_hash.clone(),
            attempt: 1,
            event: DispatchAuditEvent::Intent,
        })
        .unwrap();
    if raw {
        let response = br#"{"groups":[[0]]}"#;
        cp.step = DispatchStep::ResponsePersisted;
        cp.response_hash = Some(content_hash(response));
        stores.checkpoints.save_response(&cp, response).unwrap();
        stores
            .checkpoints
            .append_dispatch_audit(&DispatchAuditEntry {
                task_id: task.clone(),
                request_hash: cp.request_hash.clone(),
                attempt: 1,
                event: DispatchAuditEvent::ResponsePersisted {
                    response_hash: content_hash(response),
                },
            })
            .unwrap();
    }
    (task, bytes)
}

#[test]
fn old_v1_sent_without_raw_keeps_original_ambiguous_task_and_never_dispatches_clean_replacement() {
    let path = database();
    let input = request();
    let provider = Arc::new(Provider::default());
    let stores = linewise_storage::SqliteStores::open(&path).unwrap();
    let (task, _) = stage_v1(&stores, &input, &provider, false);
    let mut app = App::new(
        linewise_storage::SqliteStores::open(&path).unwrap(),
        provider.clone(),
    );
    let error = futures::executor::block_on(app.process_subtitle(input.clone(), 2)).unwrap_err();
    assert!(
        matches!(error,AppError::Ambiguous(ref old) if old==&task),
        "{error:?}"
    );
    assert!(provider.calls.lock().unwrap().is_empty());
    assert_eq!(
        stores.checkpoints.latest(&task).unwrap().unwrap().step,
        DispatchStep::Sent
    );
    assert_eq!(stores.checkpoints.dispatch_audit(&task).unwrap().len(), 1);
    let sql = rusqlite::Connection::open(path).unwrap();
    assert_eq!(
        sql.query_row("SELECT COUNT(*) FROM task_dispatch", [], |r| r
            .get::<_, u64>(0))
            .unwrap(),
        1
    );
    let mut changed = input;
    changed.source.push(b'\n');
    assert!(futures::executor::block_on(app.process_subtitle(changed, 3)).is_err());
    assert!(provider.calls.lock().unwrap().is_empty());
}

#[test]
fn old_v1_saved_raw_replays_under_original_task_and_keeps_original_content() {
    let path = database();
    let input = request();
    let provider = Arc::new(Provider::default());
    let stores = linewise_storage::SqliteStores::open(&path).unwrap();
    let (task, _) = stage_v1(&stores, &input, &provider, true);
    let mut app = App::new(
        linewise_storage::SqliteStores::open(&path).unwrap(),
        provider.clone(),
    );
    let result = futures::executor::block_on(app.process_subtitle(input.clone(), 2)).unwrap();
    assert!(provider.calls.lock().unwrap().is_empty());
    let material = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(material.raw.cues[0].text, "<v Lecturer>hello");
    assert_eq!(material.processing_fingerprint, fingerprint(&input, 1));
    assert_eq!(
        stores.checkpoints.latest(&task).unwrap().unwrap().step,
        DispatchStep::ResponsePersisted
    );
    assert_eq!(stores.checkpoints.dispatch_audit(&task).unwrap().len(), 2);
    let sql = rusqlite::Connection::open(path).unwrap();
    assert_eq!(
        sql.query_row("SELECT COUNT(*) FROM task_dispatch", [], |r| r
            .get::<_, u64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn fresh_v2_retry_keeps_clean_payload_and_original_task_instead_of_falling_back_to_v1() {
    let path = database();
    let input = request();
    let provider = Arc::new(Provider {
        fail_first: true,
        ..Default::default()
    });
    let mut app = App::new(
        linewise_storage::SqliteStores::open(&path).unwrap(),
        provider.clone(),
    );
    assert!(futures::executor::block_on(app.process_subtitle(input.clone(), 1)).is_err());
    drop(app);
    let mut reopened = App::new(
        linewise_storage::SqliteStores::open(&path).unwrap(),
        provider.clone(),
    );
    let result = futures::executor::block_on(reopened.process_subtitle(input.clone(), 2)).unwrap();
    let calls = provider.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0], calls[1]);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&calls[0].1).unwrap()["cues"][0]["text"],
        "hello"
    );
    assert_ne!(calls[0].0, old_request(&input, &provider).0);
    let material = reopened.material(&result.material_id).unwrap().unwrap();
    assert_eq!(material.raw.cues[0].text, "hello");
    assert_eq!(material.processing_fingerprint, fingerprint(&input, 2));
}

#[test]
fn completed_v1_uuid_replays_original_result_and_changed_input_or_service_stays_conflicting() {
    let path = database();
    let input = request();
    let provider = Arc::new(Provider::default());
    let stores = linewise_storage::SqliteStores::open(&path).unwrap();
    stage_v1(&stores, &input, &provider, true);
    let mut app = App::new(
        linewise_storage::SqliteStores::open(&path).unwrap(),
        provider.clone(),
    );
    let original = futures::executor::block_on(app.process_subtitle(input.clone(), 2)).unwrap();
    drop(app);
    let mut reopened = App::new(
        linewise_storage::SqliteStores::open(&path).unwrap(),
        provider.clone(),
    );
    let replay =
        futures::executor::block_on(reopened.process_subtitle(input.clone(), 200_000_000)).unwrap();
    assert_eq!(replay, original);
    let mut changed = input.clone();
    changed.source.extend_from_slice(b"\nchanged bytes");
    assert!(futures::executor::block_on(reopened.process_subtitle(changed, 200_000_001)).is_err());
    let wrong_context = stores.idempotency.begin_processing(
        &input.idempotency_key,
        &fingerprint(&input, 1),
        "different-service",
        None,
        200_000_002,
    );
    assert!(wrong_context.is_err());
    let mut changed_service = App::new(
        linewise_storage::SqliteStores::open(&path).unwrap(),
        Arc::new(DifferentService(provider.clone())),
    );
    assert!(
        futures::executor::block_on(changed_service.process_subtitle(input, 200_000_003)).is_err()
    );
    assert!(provider.calls.lock().unwrap().is_empty());
}
