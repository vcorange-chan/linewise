use async_trait::async_trait;
use linewise_app::{
    audio_import::ProcessAudioRequest,
    contract::{Event, ProcessSubtitleRequest},
    executor, App, AppError,
};
use linewise_core::{
    cachekey::content_hash, dispatch_audit::DispatchAuditEvent, Stage, Subtitle, SubtitleCue,
    SubtitleFormat,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc, Arc, Mutex,
};
struct Gate {
    calls: AtomicUsize,
    started: mpsc::Sender<()>,
    task: Mutex<String>,
    reply: Mutex<Option<futures::channel::oneshot::Receiver<Vec<u8>>>>,
}
#[async_trait]
impl RawProvider for Gate {
    fn identity(&self) -> &str {
        "gated-external"
    }
    async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        *self.task.lock().unwrap() = task.into();
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.started.send(()).unwrap();
        let receiver = self.reply.lock().unwrap().take().unwrap();
        Ok(receiver.await.unwrap())
    }
}
fn gate() -> (
    Arc<Gate>,
    mpsc::Receiver<()>,
    futures::channel::oneshot::Sender<Vec<u8>>,
) {
    let (started, rx) = mpsc::channel();
    let (tx, reply) = futures::channel::oneshot::channel();
    (
        Arc::new(Gate {
            calls: AtomicUsize::new(0),
            started,
            task: Mutex::new(String::new()),
            reply: Mutex::new(Some(reply)),
        }),
        rx,
        tx,
    )
}
fn subtitle() -> ProcessSubtitleRequest {
    ProcessSubtitleRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000061".into(),
        source: b"1\n00:00:00,000 --> 00:00:01,000\nHello".to_vec(),
        format: SubtitleFormat::Srt,
        language: "en".into(),
        media_duration_ms: None,
    }
}
#[test]
fn cancel_during_call_does_not_need_app_lock_and_raw_response_is_saved_before_stopping() {
    let stores = SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let (provider, started, reply) = gate();
    let mut app = App::new(stores, provider.clone());
    let cancel = app.cancellation_token();
    let events = app.event_log();
    let input = subtitle();
    let source_hash = content_hash(&input.source);
    let worker = std::thread::spawn(move || {
        let result = futures::executor::block_on(app.process_subtitle(input, 100));
        (app, result)
    });
    started
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    cancel.cancel();
    assert!(cancel.is_cancelled());
    let raw = br#"{"groups":[[0]]}"#.to_vec();
    reply.send(raw.clone()).unwrap();
    let (mut app, result) = worker.join().unwrap();
    assert!(matches!(result, Err(AppError::Cancelled)));
    assert!(app.material(&source_hash).unwrap().is_none());
    let connection_events = events.since(0);
    assert!(!connection_events.iter().any(|e| matches!(
        e.event,
        Event::TaskStageChanged {
            stage: Stage::Resegment,
            ..
        }
    )));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    // 查询真实SQLite响应；只有调用过一次，取消没有丢掉已收到原件。
    let task = provider.task.lock().unwrap().clone();
    assert_eq!(journal.raw_response(&task).unwrap(), Some(raw));
    assert!(matches!(
        futures::executor::block_on(app.process_subtitle(subtitle(), 101)),
        Err(AppError::Cancelled)
    ));
    assert!(app.cancellation_token().reset_unscoped());
    let result = futures::executor::block_on(app.process_subtitle(subtitle(), 102)).unwrap();
    assert_eq!(result.material_id, source_hash);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}
struct Immediate(AtomicUsize);
#[async_trait]
impl RawProvider for Immediate {
    fn identity(&self) -> &str {
        "immediate"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
#[test]
fn cancelled_asr_keeps_raw_without_starting_grouping_and_explicit_retry_uses_it() {
    let stores = SqliteStores::memory().unwrap();
    let (provider, started, reply) = gate();
    let grouping = Arc::new(Immediate(AtomicUsize::new(0)));
    let mut app = App::new(stores, grouping.clone());
    let cancel = app.cancellation_token();
    let input = ProcessAudioRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000062".into(),
        audio_path: "private.wav".into(),
        source_hash: content_hash(b"audio"),
        origin_hash: None,
        language: "en".into(),
        media_duration_ms: 1000,
    };
    let retry = input.clone();
    let asr = provider.clone();
    let worker = std::thread::spawn(move || {
        let result = futures::executor::block_on(app.process_audio(input, asr, 100));
        (app, result)
    });
    started
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    cancel.cancel();
    reply
        .send(
            serde_json::to_vec(&Subtitle {
                lang: "en".into(),
                cues: vec![SubtitleCue {
                    id: 0,
                    start_ms: 0,
                    end_ms: 1000,
                    end_estimated: false,
                    text: "Hello".into(),
                    words: vec![],
                }],
            })
            .unwrap(),
        )
        .unwrap();
    let (mut app, result) = worker.join().unwrap();
    assert!(matches!(result, Err(AppError::Cancelled)));
    assert_eq!(grouping.0.load(Ordering::SeqCst), 0);
    assert!(app.cancellation_token().reset_unscoped());
    assert!(futures::executor::block_on(app.process_audio(retry, provider.clone(), 101)).is_ok());
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(grouping.0.load(Ordering::SeqCst), 1);
}
struct CancelOnce {
    calls: AtomicUsize,
    local: bool,
}
#[async_trait]
impl RawProvider for CancelOnce {
    fn identity(&self) -> &str {
        "cancel-once"
    }
    fn capability(&self) -> DispatchCapability {
        if self.local {
            DispatchCapability::LocalReadOnly
        } else {
            DispatchCapability::External
        }
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            Err(ProviderError::Cancelled)
        } else {
            Ok(b"{}".to_vec())
        }
    }
}
#[test]
fn only_trusted_local_cancellation_allows_a_new_explicit_attempt() {
    for local in [false, true] {
        let stores = SqliteStores::memory().unwrap();
        let provider = CancelOnce {
            calls: AtomicUsize::new(0),
            local,
        };
        let first: Result<serde_json::Value, _> = futures::executor::block_on(executor::execute(
            &*stores.checkpoints,
            &provider,
            "cancelled-task",
            b"same-request",
        ));
        assert!(first.is_err());
        assert_eq!(
            stores
                .checkpoints
                .dispatch_audit("cancelled-task")
                .unwrap()
                .last()
                .unwrap()
                .event,
            if local {
                DispatchAuditEvent::LocalCancelled
            } else {
                DispatchAuditEvent::Cancelled
            }
        );
        let second: Result<serde_json::Value, _> = futures::executor::block_on(executor::execute(
            &*stores.checkpoints,
            &provider,
            "cancelled-task",
            b"same-request",
        ));
        assert_eq!(second.is_ok(), local);
        assert_eq!(
            provider.calls.load(Ordering::SeqCst),
            if local { 2 } else { 1 }
        );
    }
}
