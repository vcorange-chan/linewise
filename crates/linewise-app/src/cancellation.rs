//! 独立读取端供FFI取消使用；不等待持有App的长处理锁。
use linewise_providers::{
    transport::{DispatchCapability, ProviderFailure, RawProvider},
    ProviderError,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
type CancellationProbe = Arc<dyn Fn() -> bool + Send + Sync>;
#[derive(Clone)]
struct ScopedProbe {
    generation: Arc<()>,
    callback: CancellationProbe,
}
#[derive(Clone, Default)]
pub struct CancellationToken {
    flag: Arc<AtomicBool>,
    probe: Arc<Mutex<Option<ScopedProbe>>>,
}
impl std::fmt::Debug for CancellationToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CancellationToken")
            .field("cancelled", &self.flag.load(Ordering::Acquire))
            .finish_non_exhaustive()
    }
}
/// Installing a newer scope replaces the previous probe; dropping an older
/// guard cannot remove it. The flag remains latched until an explicit reset.
pub struct CancellationProbeGuard {
    probe: Arc<Mutex<Option<ScopedProbe>>>,
    generation: Arc<()>,
}

struct CancellationGuardProvider {
    provider: Arc<dyn RawProvider>,
    token: CancellationToken,
    progress: Option<Arc<dyn linewise_core::course_batches::StageProgressSink>>,
}
/// Preserve provider identity, request/raw bytes and decoding. This last local
/// gate cannot withdraw a request whose underlying send has already started.
pub(crate) fn guard_provider(
    provider: Arc<dyn RawProvider>,
    token: CancellationToken,
) -> Arc<dyn RawProvider> {
    guard_provider_with_progress(provider, token, None)
}
pub(crate) fn guard_provider_with_progress(
    provider: Arc<dyn RawProvider>,
    token: CancellationToken,
    progress: Option<Arc<dyn linewise_core::course_batches::StageProgressSink>>,
) -> Arc<dyn RawProvider> {
    Arc::new(CancellationGuardProvider {
        provider,
        token,
        progress,
    })
}
#[async_trait::async_trait]
impl RawProvider for CancellationGuardProvider {
    fn recover_recorded_response(
        &self,
        request: &[u8],
        details: &linewise_core::processing_queue::ProviderFailureDetails,
    ) -> Result<Option<Vec<u8>>, String> {
        self.provider.recover_recorded_response(request, details)
    }
    fn supports_source_text_batch(&self, include_translation: bool) -> bool {
        self.provider
            .supports_source_text_batch(include_translation)
    }
    fn course_batch_policy(&self) -> Option<linewise_core::course_batches::CourseBatchPolicy> {
        self.provider.course_batch_policy()
    }
    fn text_batch_capability(
        &self,
        include_translation: bool,
    ) -> Option<linewise_core::text_batch::TextBatchCapability> {
        self.provider.text_batch_capability(include_translation)
    }
    fn cue_grouping_can_upgrade(&self) -> bool {
        self.provider.cue_grouping_can_upgrade()
    }
    fn cue_grouping_version(&self) -> u32 {
        self.provider.cue_grouping_version()
    }
    fn identity(&self) -> &str {
        self.provider.identity()
    }
    fn historical_response_versions(&self) -> Vec<Arc<dyn RawProvider>> {
        self.provider
            .historical_response_versions()
            .into_iter()
            .map(|provider| {
                guard_provider_with_progress(provider, self.token.clone(), self.progress.clone())
            })
            .collect()
    }
    fn capability(&self) -> DispatchCapability {
        self.provider.capability()
    }
    async fn send(&self, task_id: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        if self.token.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        self.provider
            .send_detailed_with_context(
                task_id,
                request,
                linewise_providers::transport::ProviderExecutionContext {
                    cancelled: self.token.shared_flag(),
                    progress: self.progress.clone(),
                },
            )
            .await
            .map_err(|failure| failure.error)
    }
    async fn send_detailed(
        &self,
        task_id: &str,
        request: &[u8],
    ) -> Result<Vec<u8>, ProviderFailure> {
        if self.token.is_cancelled() {
            return Err(ProviderError::Cancelled.into());
        }
        self.provider
            .send_detailed_with_context(
                task_id,
                request,
                linewise_providers::transport::ProviderExecutionContext {
                    cancelled: self.token.shared_flag(),
                    progress: self.progress.clone(),
                },
            )
            .await
    }
    async fn send_detailed_with_context(
        &self,
        task_id: &str,
        request: &[u8],
        mut context: linewise_providers::transport::ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderFailure> {
        if self.token.is_cancelled() || context.cancelled.load(Ordering::Acquire) {
            return Err(ProviderError::Cancelled.into());
        }
        // Registry and per-command guards may nest. Preserve the task's actual
        // transport signal and observation sink across every wrapper.
        if context.progress.is_none() {
            context.progress = self.progress.clone();
        }
        self.provider
            .send_detailed_with_context(task_id, request, context)
            .await
    }
    async fn preflight_fresh_local(&self, request: &[u8]) -> Result<(), ProviderError> {
        if self.token.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        self.provider.preflight_fresh_local(request).await
    }
    async fn send_fresh_local(
        &self,
        task_id: &str,
        request: &[u8],
        fresh: &linewise_core::asr_chunks::FreshLocalDispatchProof,
    ) -> Result<Vec<u8>, ProviderError> {
        if self.token.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        self.provider
            .send_fresh_local_with_context(
                task_id,
                request,
                fresh,
                linewise_providers::transport::ProviderExecutionContext {
                    cancelled: self.token.shared_flag(),
                    progress: self.progress.clone(),
                },
            )
            .await
    }
    async fn continue_local_chunks(
        &self,
        task_id: &str,
        request: &[u8],
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        if self.token.is_cancelled() {
            return Some(Err(ProviderError::Cancelled));
        }
        self.provider
            .continue_local_chunks_with_context(
                task_id,
                request,
                linewise_providers::transport::ProviderExecutionContext {
                    cancelled: self.token.shared_flag(),
                    progress: self.progress.clone(),
                },
            )
            .await
    }
    async fn send_fresh_local_with_context(
        &self,
        task: &str,
        request: &[u8],
        fresh: &linewise_core::asr_chunks::FreshLocalDispatchProof,
        mut context: linewise_providers::transport::ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderError> {
        if self.token.is_cancelled() || context.cancelled.load(Ordering::Acquire) {
            return Err(ProviderError::Cancelled);
        }
        if context.progress.is_none() {
            context.progress = self.progress.clone();
        }
        self.provider
            .send_fresh_local_with_context(task, request, fresh, context)
            .await
    }
    async fn continue_local_chunks_with_context(
        &self,
        task: &str,
        request: &[u8],
        mut context: linewise_providers::transport::ProviderExecutionContext,
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        if self.token.is_cancelled() || context.cancelled.load(Ordering::Acquire) {
            return Some(Err(ProviderError::Cancelled));
        }
        if context.progress.is_none() {
            context.progress = self.progress.clone();
        }
        self.provider
            .continue_local_chunks_with_context(task, request, context)
            .await
    }
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        self.provider.decode_response(raw)
    }
    fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        self.provider.decode_response_for(request, raw)
    }
    fn decode_response_for_recorded_duration(
        &self,
        request: &[u8],
        raw: &[u8],
        duration_ms: u64,
    ) -> Result<Vec<u8>, String> {
        self.provider
            .decode_response_for_recorded_duration(request, raw, duration_ms)
    }
}
impl std::fmt::Debug for CancellationProbeGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CancellationProbeGuard")
            .finish_non_exhaustive()
    }
}
impl Drop for CancellationProbeGuard {
    fn drop(&mut self) {
        let mut slot = self.probe.lock().unwrap_or_else(|e| e.into_inner());
        if slot
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(&p.generation, &self.generation))
        {
            *slot = None;
        }
    }
}
impl CancellationToken {
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
    }
    pub fn reset(&self) {
        self.flag.store(false, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        loop {
            if self.flag.load(Ordering::Acquire) {
                return true;
            }
            let current = match self.probe.lock() {
                Ok(slot) => slot.clone(),
                Err(_) => {
                    self.cancel();
                    return true;
                }
            };
            let Some(current) = current else {
                return self.flag.load(Ordering::Acquire);
            };
            // Never hold the scope mutex across a repository read or callback.
            // A dropped/replaced old callback is not allowed to cancel a new job.
            let cancelled = (current.callback)();
            let slot = match self.probe.lock() {
                Ok(slot) => slot,
                Err(_) => {
                    self.cancel();
                    return true;
                }
            };
            if slot
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(&p.generation, &current.generation))
            {
                if cancelled {
                    self.cancel();
                }
                return self.flag.load(Ordering::Acquire);
            }
            // Scope changed while probing: ignore its stale answer and inspect
            // the current scope. Arc identity cannot wrap or be reused while
            // either its guard or this in-flight read still holds a reference.
        }
    }
    /// The composition root supplies an exact request/generation check. Its
    /// repository errors must return true (fail closed); do not call this token
    /// recursively from the callback. No callback/credentials enter Debug.
    pub fn install_probe(&self, callback: CancellationProbe) -> CancellationProbeGuard {
        self.install(callback, false)
    }
    /// Atomically begin a claimed job. Legacy unscoped controls cannot slip
    /// between clearing the old flag and publishing the new task scope.
    pub fn reset_and_install_probe(&self, callback: CancellationProbe) -> CancellationProbeGuard {
        self.install(callback, true)
    }
    fn install(&self, callback: CancellationProbe, reset: bool) -> CancellationProbeGuard {
        let generation = Arc::new(());
        let mut slot = match self.probe.lock() {
            Ok(slot) => slot,
            Err(error) => {
                self.cancel();
                error.into_inner()
            }
        };
        if reset && !self.probe.is_poisoned() {
            self.flag.store(false, Ordering::Release);
        }
        *slot = Some(ScopedProbe {
            generation: generation.clone(),
            callback,
        });
        CancellationProbeGuard {
            probe: self.probe.clone(),
            generation,
        }
    }
    /// Legacy native/attachment controls may affect only an unclaimed scope.
    /// The same mutex linearizes this with reset_and_install_probe.
    pub fn cancel_unscoped(&self) -> bool {
        let Ok(slot) = self.probe.lock() else {
            return false;
        };
        if slot.is_some() {
            return false;
        }
        self.flag.store(true, Ordering::Release);
        true
    }
    pub fn reset_unscoped(&self) -> bool {
        let Ok(slot) = self.probe.lock() else {
            return false;
        };
        if slot.is_some() {
            return false;
        }
        self.flag.store(false, Ordering::Release);
        true
    }
    /// 仅组合根传入本地运行时；不序列化、不暴露给业务配置。
    pub fn shared_flag(&self) -> Arc<AtomicBool> {
        self.flag.clone()
    }
}
impl crate::App {
    pub fn cancellation_token(&self) -> CancellationToken {
        self.cancellation.clone()
    }
    pub fn check_cancelled(&self) -> Result<(), crate::AppError> {
        if self.cancellation.is_cancelled() {
            Err(crate::AppError::Cancelled)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    #[test]
    fn poisoned_probe_does_not_clear_cancellation_when_installing_a_new_scope() {
        let token = CancellationToken::default();
        let other = token.clone();
        assert!(std::thread::spawn(move || {
            let _guard = other.probe.lock().unwrap();
            panic!("injected probe owner failure");
        })
        .join()
        .is_err());
        let _scope = token.reset_and_install_probe(Arc::new(|| false));
        assert!(token.shared_flag().load(Ordering::Acquire));
    }
    struct Fixture {
        calls: AtomicUsize,
        token: CancellationToken,
    }
    #[async_trait::async_trait]
    impl RawProvider for Fixture {
        fn identity(&self) -> &str {
            "unchanged-provider-v1"
        }
        fn capability(&self) -> DispatchCapability {
            DispatchCapability::LocalReadOnly
        }
        async fn send(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
            assert_eq!(task, "task");
            assert_eq!(request, b"request");
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.token.cancel();
            Ok(b"raw-response".to_vec())
        }
        fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
            Ok([b"decoded:".as_slice(), raw].concat())
        }
        fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
            Ok([request, b":", raw].concat())
        }
    }
    #[test]
    fn provider_gate_checks_persistent_probe_at_send_without_changing_identity_or_decode() {
        let token = CancellationToken::default();
        let provider = Arc::new(Fixture {
            calls: AtomicUsize::new(0),
            token: token.clone(),
        });
        let guarded = guard_provider(provider.clone(), token.clone());
        let _scope = token.install_probe(Arc::new(|| true));
        assert!(matches!(
            futures::executor::block_on(guarded.send("task", b"request")),
            Err(ProviderError::Cancelled)
        ));
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
        assert_eq!(guarded.identity(), provider.identity());
        assert_eq!(guarded.capability(), DispatchCapability::LocalReadOnly);
        assert_eq!(guarded.decode_response(b"raw").unwrap(), b"decoded:raw");
        assert_eq!(
            guarded.decode_response_for(b"original", b"raw").unwrap(),
            b"original:raw"
        );
    }
    #[test]
    fn cancellation_during_send_does_not_discard_a_received_raw_response() {
        let token = CancellationToken::default();
        let provider = Arc::new(Fixture {
            calls: AtomicUsize::new(0),
            token: token.clone(),
        });
        let guarded = guard_provider(provider.clone(), token.clone());
        assert_eq!(
            futures::executor::block_on(guarded.send("task", b"request")).unwrap(),
            b"raw-response"
        );
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
        assert!(token.is_cancelled());
    }
    struct CooperativeFixture {
        expected: Arc<AtomicBool>,
    }
    #[async_trait::async_trait]
    impl RawProvider for CooperativeFixture {
        fn identity(&self) -> &str {
            "cooperative-fixture"
        }
        async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
            panic!("must use cooperative detailed dispatch")
        }
        async fn send_detailed_with_cancel(
            &self,
            _: &str,
            _: &[u8],
            cancelled: Arc<AtomicBool>,
        ) -> Result<Vec<u8>, ProviderFailure> {
            assert!(Arc::ptr_eq(&cancelled, &self.expected));
            cancelled.store(true, Ordering::Release);
            Ok(b"complete-raw".to_vec())
        }
    }
    #[test]
    fn guarded_send_forwards_the_actual_task_signal_and_keeps_completed_raw() {
        for detailed in [false, true] {
            let token = CancellationToken::default();
            let guarded = guard_provider(
                Arc::new(CooperativeFixture {
                    expected: token.shared_flag(),
                }),
                token.clone(),
            );
            let raw = futures::executor::block_on(async {
                if detailed {
                    guarded.send_detailed("t", b"r").await.unwrap()
                } else {
                    guarded.send("t", b"r").await.unwrap()
                }
            });
            assert_eq!(raw, b"complete-raw");
            assert!(token.is_cancelled());
        }
    }
}

#[cfg(test)]
mod context_regression {
    use super::*;
    use linewise_core::course_batches::*;
    use linewise_providers::transport::ProviderExecutionContext;
    use std::sync::atomic::AtomicUsize;
    struct Sink(AtomicUsize);
    impl StageProgressSink for Sink {
        fn report(&self, _: MeasuredStageProgress) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    struct Transport {
        signal: Arc<AtomicBool>,
    }
    #[async_trait::async_trait]
    impl RawProvider for Transport {
        fn identity(&self) -> &str {
            "nested-context-fixture"
        }
        async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
            panic!("task context must reach transport")
        }
        async fn send_detailed_with_context(
            &self,
            _: &str,
            _: &[u8],
            context: ProviderExecutionContext,
        ) -> Result<Vec<u8>, ProviderFailure> {
            assert!(Arc::ptr_eq(&context.cancelled, &self.signal));
            context
                .progress
                .expect("nested guard lost observation sink")
                .report(MeasuredStageProgress {
                    stage: CourseBatchStage::Upload,
                    status: StageActivity::Running,
                    basis: ProgressBasis::WholeSource,
                    unit: ProgressUnit::Bytes,
                    completed: 1,
                    total: Some(2),
                    batch: None,
                });
            Ok(b"saved-raw".to_vec())
        }
    }
    #[test]
    fn registry_and_command_guards_preserve_task_signal_and_progress() {
        let task = CancellationToken::default();
        let registry = CancellationToken::default();
        let sink = Arc::new(Sink(AtomicUsize::new(0)));
        let inner = guard_provider(
            Arc::new(Transport {
                signal: task.shared_flag(),
            }),
            registry,
        );
        let outer = guard_provider_with_progress(inner, task, Some(sink.clone()));
        assert_eq!(
            futures::executor::block_on(outer.send_detailed("task", b"request")).unwrap(),
            b"saved-raw"
        );
        assert_eq!(sink.0.load(Ordering::SeqCst), 1);
    }
    struct LocalTransport {
        signal: Arc<AtomicBool>,
        fresh: AtomicUsize,
        resumed: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl RawProvider for LocalTransport {
        fn identity(&self) -> &str {
            "local-context-test"
        }
        fn capability(&self) -> linewise_providers::transport::DispatchCapability {
            linewise_providers::transport::DispatchCapability::LocalReadOnly
        }
        async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
            panic!("must not whole-request resend")
        }
        async fn send_fresh_local_with_context(
            &self,
            task: &str,
            request: &[u8],
            proof: &linewise_core::asr_chunks::FreshLocalDispatchProof,
            context: ProviderExecutionContext,
        ) -> Result<Vec<u8>, ProviderError> {
            assert_eq!(proof.task_id(), task);
            assert!(std::str::from_utf8(request).unwrap().contains("actual.wav"));
            assert!(Arc::ptr_eq(&context.cancelled, &self.signal));
            context.progress.unwrap().report(MeasuredStageProgress {
                stage: CourseBatchStage::Asr,
                status: StageActivity::Running,
                basis: ProgressBasis::WholeSource,
                unit: ProgressUnit::AudioMs,
                completed: 30000,
                total: Some(65000),
                batch: None,
            });
            self.fresh.fetch_add(1, Ordering::SeqCst);
            Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            })
        }
        async fn continue_local_chunks_with_context(
            &self,
            _: &str,
            request: &[u8],
            context: ProviderExecutionContext,
        ) -> Option<Result<Vec<u8>, ProviderError>> {
            assert!(std::str::from_utf8(request).unwrap().contains("actual.wav"));
            assert!(Arc::ptr_eq(&context.cancelled, &self.signal));
            context.progress.unwrap().report(MeasuredStageProgress {
                stage: CourseBatchStage::Asr,
                status: StageActivity::Running,
                basis: ProgressBasis::WholeSource,
                unit: ProgressUnit::AudioMs,
                completed: 60000,
                total: Some(65000),
                batch: None,
            });
            self.resumed.fetch_add(1, Ordering::SeqCst);
            Some(Ok(b"{}".to_vec()))
        }
    }
    #[test]
    fn mapped_local_first_proof_and_saved_continuation_keep_task_progress_through_nested_guards() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let token = CancellationToken::default();
        let sink = Arc::new(Sink(AtomicUsize::new(0)));
        let transport = Arc::new(LocalTransport {
            signal: token.shared_flag(),
            fresh: AtomicUsize::new(0),
            resumed: AtomicUsize::new(0),
        });
        let inner = guard_provider(transport.clone(), CancellationToken::default());
        let provider = guard_provider_with_progress(inner, token, Some(sink.clone()));
        let request=serde_json::to_vec(&serde_json::json!({"operation":"transcribe_audio","audio_path":"actual.wav","source_hash":linewise_core::cachekey::content_hash(b"pcm"),"language":"en"})).unwrap();
        assert!(
            futures::executor::block_on(crate::local_provider::execute_local::<serde_json::Value>(
                &*stores.checkpoints,
                &*provider,
                &request
            ))
            .is_err()
        );
        let result = futures::executor::block_on(crate::local_provider::execute_local::<
            serde_json::Value,
        >(
            &*stores.checkpoints, &*provider, &request
        ))
        .unwrap();
        assert_eq!(result, serde_json::json!({}));
        assert_eq!(transport.fresh.load(Ordering::SeqCst), 1);
        assert_eq!(transport.resumed.load(Ordering::SeqCst), 1);
        assert_eq!(sink.0.load(Ordering::SeqCst), 2);
    }
}


#[cfg(test)]
mod recorded_silence_tests {
    use super::*;
    #[test]
    fn guarded_provider_keeps_the_recorded_response_recovery_capability() {
        use linewise_providers::{cloud_asr::{cloud_asr_provider,CloudAsrConfig,CloudAsrKind},config::MemorySecrets};
        let provider=cloud_asr_provider(CloudAsrConfig {provider:CloudAsrKind::DoubaoFileFlash,
            endpoint:"https://example.invalid/flash".into(),model:"bigmodel".into(),
            credential_ref:"absent".into(),timeout_ms:100},Arc::new(MemorySecrets::default())).unwrap();
        let guarded=guard_provider(provider,CancellationToken::default());
        let details=linewise_core::processing_queue::ProviderFailureDetails {
            http_status:Some(200),ws_message_type:None,vendor_code:Some("20000003".into()),
            message:"no valid speech".into(),request_id:Some("saved-id".into()),
        };
        let request=serde_json::to_vec(&serde_json::json!({"operation":"transcribe_audio",
            "audio_path":"absent.wav","source_hash":"a".repeat(64),"language":"en"})).unwrap();
        let raw=guarded.recover_recorded_response(&request,&details).unwrap().unwrap();
        let normalized=guarded.decode_response_for(&request,&raw).unwrap();
        let subtitle:linewise_core::Subtitle=serde_json::from_slice(&normalized).unwrap();
        assert!(subtitle.cues.is_empty());
    }
}
