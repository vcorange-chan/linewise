use async_trait::async_trait;
use linewise_app::{
    cancellation::CancellationToken, contract::ProcessSubtitleRequest, App, AppError,
};
use linewise_core::{
    cachekey::content_hash,
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    SubtitleFormat,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Barrier,
};

struct NeverSend(AtomicUsize);
#[async_trait]
impl RawProvider for NeverSend {
    fn identity(&self) -> &str {
        "probe-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
#[test]
fn durable_cancel_before_any_watcher_schedule_prevents_business_send() {
    let stores = SqliteStores::memory().unwrap();
    let queue = stores.queue.clone();
    let provider = Arc::new(NeverSend(AtomicUsize::new(0)));
    let mut app = App::new(stores, provider.clone());
    let key = "019a0000-0000-7000-8000-000000000921";
    let payload = b"{}".to_vec();
    queue
        .enqueue(
            &NewProcessingJob {
                request_id: key.into(),
                operation: ProcessingOperation::Subtitle,
                payload_hash: content_hash(&payload),
                payload,
                service_identity: "probe-fixture".into(),
                file_envelope: None,
                created_at_ms: 100,
            },
            None,
        )
        .unwrap();
    // This test isolates the App cancellation gate, not the bootstrap OS lock.
    let worker = queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "fixture".into(),
        ))
        .unwrap();
    let active = queue.claim_next(&worker).unwrap().unwrap();
    queue.cancel(key, active.revision).unwrap();
    let token = app.cancellation_token();
    token.reset();
    assert!(!token.shared_flag().load(Ordering::Acquire));
    let _scope = token.install_probe(Arc::new(move || {
        queue
            .get(key)
            .map(|job| job.is_none_or(|j| j.generation != active.generation || j.cancel_requested))
            .unwrap_or(true)
    }));
    let result = futures::executor::block_on(app.process_subtitle(
        ProcessSubtitleRequest {
            idempotency_key: key.into(),
            source: b"1\n00:00:00,000 --> 00:00:01,000\nNever dispatch.\n".to_vec(),
            format: SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: None,
        },
        100,
    ));
    assert!(matches!(result, Err(AppError::Cancelled)));
    assert_eq!(provider.0.load(Ordering::SeqCst), 0);
    assert!(token.shared_flag().load(Ordering::Acquire));
}

#[test]
fn dropping_an_old_guard_cannot_remove_a_new_job_probe() {
    let token = CancellationToken::default();
    let old = token.install_probe(Arc::new(|| true));
    let cancelled = Arc::new(AtomicBool::new(false));
    let source = cancelled.clone();
    let current = token.install_probe(Arc::new(move || source.load(Ordering::Acquire)));
    drop(old);
    assert!(!token.clone().is_cancelled());
    cancelled.store(true, Ordering::Release);
    assert!(token.is_cancelled());
    drop(current);
    token.reset();
    assert!(!token.is_cancelled());
}

#[test]
fn in_flight_old_probe_cannot_latch_cancellation_into_a_new_scope() {
    let token = CancellationToken::default();
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let a = entered.clone();
    let b = release.clone();
    let old = token.install_probe(Arc::new(move || {
        a.wait();
        b.wait();
        true
    }));
    let clone = token.clone();
    let reading = std::thread::spawn(move || clone.is_cancelled());
    entered.wait();
    let _current = token.install_probe(Arc::new(|| false));
    drop(old);
    token.reset();
    release.wait();
    assert!(!reading.join().unwrap());
    assert!(!token.shared_flag().load(Ordering::Acquire));
    assert!(!token.is_cancelled());
}

#[test]
fn explicit_fail_closed_probe_latches_for_runtime_and_debug_is_redacted() {
    let token = CancellationToken::default();
    let secret = "fixture-secret-not-to-log".to_owned();
    let scope = token.install_probe(Arc::new(move || {
        let _keep_secret = &secret;
        true
    }));
    assert!(!format!("{token:?} {scope:?}").contains("fixture-secret"));
    assert!(token.is_cancelled());
    assert!(token.shared_flag().load(Ordering::Acquire));
    drop(scope);
    assert!(token.is_cancelled());
    token.reset();
    assert!(!token.is_cancelled());
}

#[test]
fn unscoped_cancel_before_claim_is_cleared_but_late_controls_cannot_touch_new_job() {
    let token = CancellationToken::default();
    assert!(token.cancel_unscoped());
    assert!(token.is_cancelled());
    let scope = token.reset_and_install_probe(Arc::new(|| false));
    assert!(!token.is_cancelled());
    assert!(!token.cancel_unscoped());
    assert!(!token.is_cancelled());
    token.cancel();
    assert!(!token.reset_unscoped());
    assert!(token.is_cancelled());
    drop(scope);
    assert!(token.reset_unscoped());
    assert!(!token.is_cancelled());
}

#[test]
fn late_legacy_controls_are_serialized_after_new_scope_publication() {
    let token = CancellationToken::default();
    let ready = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let old = token.clone();
    let a = ready.clone();
    let b = release.clone();
    let legacy = std::thread::spawn(move || {
        a.wait();
        b.wait();
        (old.cancel_unscoped(), old.reset_unscoped())
    });
    ready.wait();
    let _scope = token.reset_and_install_probe(Arc::new(|| false));
    release.wait();
    assert_eq!(legacy.join().unwrap(), (false, false));
    assert!(!token.is_cancelled());
}

#[test]
fn stop_signal_before_atomic_scope_reset_still_prevents_any_send() {
    let stores = SqliteStores::memory().unwrap();
    let provider = Arc::new(NeverSend(AtomicUsize::new(0)));
    let mut app = App::new(stores, provider.clone());
    let token = app.cancellation_token();
    let stopping = Arc::new(AtomicBool::new(true));
    token.cancel();
    let signal = stopping.clone();
    let _scope = token.reset_and_install_probe(Arc::new(move || signal.load(Ordering::Acquire)));
    let result = futures::executor::block_on(app.process_subtitle(
        ProcessSubtitleRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000922".into(),
            source: b"1\n00:00:00,000 --> 00:00:01,000\nNo send after stop.\n".to_vec(),
            format: SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: None,
        },
        100,
    ));
    assert!(matches!(result, Err(AppError::Cancelled)));
    assert_eq!(provider.0.load(Ordering::SeqCst), 0);
}
