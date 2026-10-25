//! One explicitly authorized text attempt over the existing immutable ledger.
use crate::{App, AppError};
use async_trait::async_trait;
use linewise_core::{
    cachekey::content_hash,
    dispatch_audit::DispatchAuditEntry,
    execution::Checkpoint,
    ports::{CheckpointRepo, StorageError, StoreBundle},
    text_failure_resolution::{TextFailureAction, TextFailureResolutionRecord},
};
use linewise_providers::{
    transport::{ProviderExecutionContext, ProviderFailure, RawProvider},
    ProviderError,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone)]
struct TaskScope {
    aliases: BTreeMap<String, String>,
    excluded: BTreeSet<String>,
    namespace: Option<String>,
    actual: Arc<std::sync::Mutex<BTreeSet<String>>>,
}
impl TaskScope {
    fn task(&self, key: &str) -> String {
        if self.excluded.contains(key)
            || self.aliases.values().any(|v| v == key)
            || self
                .actual
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(key)
        {
            return key.into();
        }
        if let Some(value) = self.aliases.get(key) {
            return value.clone();
        }
        match &self.namespace {
            Some(scope) => {
                let task =
                    content_hash(format!("recorded-text-attempt-v1:{scope}:{key}").as_bytes());
                let task = self.aliases.get(&task).cloned().unwrap_or(task);
                self.actual
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(task.clone());
                task
            }
            None => key.into(),
        }
    }
}
struct ScopedJournal {
    inner: Arc<dyn CheckpointRepo>,
    scope: TaskScope,
}
impl CheckpointRepo for ScopedJournal {
    fn latest(&self, key: &str) -> Result<Option<Checkpoint>, StorageError> {
        self.inner.latest(&self.scope.task(key))
    }
    fn save(&self, cp: &Checkpoint) -> Result<(), StorageError> {
        let mut cp = cp.clone();
        cp.task_id = self.scope.task(&cp.task_id);
        self.inner.save(&cp)
    }
    fn save_response(&self, cp: &Checkpoint, bytes: &[u8]) -> Result<(), StorageError> {
        let mut cp = cp.clone();
        cp.task_id = self.scope.task(&cp.task_id);
        self.inner.save_response(&cp, bytes)
    }
    fn raw_response(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.inner.raw_response(&self.scope.task(key))
    }
    fn trace(&self, key: &str) -> Result<Vec<Checkpoint>, StorageError> {
        self.inner.trace(&self.scope.task(key))
    }
    fn dispatch_audit(&self, key: &str) -> Result<Vec<DispatchAuditEntry>, StorageError> {
        self.inner.dispatch_audit(&self.scope.task(key))
    }
    fn append_dispatch_audit(&self, entry: &DispatchAuditEntry) -> Result<(), StorageError> {
        let mut entry = entry.clone();
        entry.task_id = self.scope.task(&entry.task_id);
        self.inner.append_dispatch_audit(&entry)
    }
}
struct ScopedText {
    cue_version: u32,
    allow_upgrade: bool,
    original_identity: String,
    inner: Arc<dyn RawProvider>,
    scope: TaskScope,
}
#[async_trait]
impl RawProvider for ScopedText {
    fn supports_source_text_batch(&self, include_translation: bool) -> bool {
        self.inner.supports_source_text_batch(include_translation)
    }
    fn text_batch_capability(
        &self,
        include_translation: bool,
    ) -> Option<linewise_core::text_batch::TextBatchCapability> {
        self.inner.text_batch_capability(include_translation)
    }
    fn cue_grouping_can_upgrade(&self) -> bool {
        self.allow_upgrade
    }
    fn cue_grouping_version(&self) -> u32 {
        self.cue_version
    }
    fn identity(&self) -> &str {
        &self.original_identity
    }
    async fn send(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.inner.send(&self.scope.task(task), request).await
    }
    async fn send_detailed(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderFailure> {
        self.inner
            .send_detailed(&self.scope.task(task), request)
            .await
    }
    async fn send_detailed_with_context(
        &self,
        task: &str,
        request: &[u8],
        context: ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderFailure> {
        self.inner
            .send_detailed_with_context(&self.scope.task(task), request, context)
            .await
    }
    fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        self.inner.decode_response_for(request, raw)
    }
}
impl App {
    /// Identity-only context is used before the worker checks the frozen parent.
    /// The actual recorded-ASR path adds its exact ASR exclusions before IO.
    pub fn text_failure_identity_context(
        &self,
        history: &[TextFailureResolutionRecord],
    ) -> Result<Self, AppError> {
        self.text_failure_context(history, vec![], false)
    }
    pub fn text_failure_execution_context(
        &self,
        history: &[TextFailureResolutionRecord],
        saved_asr_tasks: Vec<String>,
    ) -> Result<Self, AppError> {
        self.text_failure_context(history, saved_asr_tasks, true)
    }
    fn text_failure_context(
        &self,
        history: &[TextFailureResolutionRecord],
        excluded: Vec<String>,
        mapping: bool,
    ) -> Result<Self, AppError> {
        let first = history
            .first()
            .ok_or_else(|| AppError::Invalid("text_failure.missing_decision".into()))?;
        let last = history.last().unwrap();
        if !matches!(last.request.action, TextFailureAction::KeepOriginal {})
            && self.source_provider.identity() != last.selected_text_identity
        {
            return Err(AppError::Invalid(
                "text_failure.selected_service_unavailable".into(),
            ));
        }
        let mut aliases = BTreeMap::new();
        if mapping {
            for record in history {
                if let Some(attempt) = &record.attempt_task_id {
                    for value in aliases.values_mut() {
                        if *value == record.request.failed_task_id {
                            *value = attempt.clone();
                        }
                    }
                    aliases.insert(record.request.failed_task_id.clone(), attempt.clone());
                }
            }
        }
        let scope = TaskScope {
            aliases,
            excluded: excluded.into_iter().collect(),
            namespace: (mapping && last.selected_text_identity != first.original_text_identity)
                .then(|| last.selected_text_identity.clone()),
            actual: Arc::default(),
        };
        let provider: Arc<dyn RawProvider> = Arc::new(ScopedText {
            cue_version: last.cue_grouping_version.unwrap_or(1),
            allow_upgrade: mapping && last.cue_grouping_version == Some(2),
            original_identity: first.original_text_identity.clone(),
            inner: self.source_provider.clone(),
            scope: scope.clone(),
        });
        let checkpoints = if mapping {
            Arc::new(ScopedJournal {
                inner: self.stores.checkpoints.clone(),
                scope,
            }) as Arc<dyn CheckpointRepo>
        } else {
            self.stores.checkpoints.clone()
        };
        Ok(Self {
            stores: StoreBundle {
                checkpoints,
                materials: self.stores.materials.clone(),
                idempotency: self.stores.idempotency.clone(),
                learning: self.stores.learning.clone(),
                queue: self.stores.queue.clone(),
                native_stages: self.stores.native_stages.clone(),
                asr_chunks: self.stores.asr_chunks.clone(),
            },
            processing_progress: self.processing_progress.clone(),
            file_context: self.file_context.clone(),
            provider: crate::cancellation::guard_provider(provider, self.cancellation.clone()),
            source_provider: self.source_provider.clone(),
            source_file_speech: self.source_file_speech.clone(),
            file_speech: self.file_speech.clone(),
            file_speech_versions: self.file_speech_versions.clone(),
            service_identity: first.parent_service_identity.clone(),
            events: self.events.clone(),
            cancellation: self.cancellation.clone(),
            playback: self.playback.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Reply {
        fail: bool,
        calls: AtomicUsize,
    }
    #[async_trait]
    impl RawProvider for Reply {
        fn cue_grouping_version(&self) -> u32 {
            2
        }
        fn identity(&self) -> &str {
            "text-scope-fixture"
        }
        async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fail {
                Err(ProviderError::Ambiguous {
                    task_ref: task.into(),
                })
            } else {
                Ok(br#"{"ok":true}"#.to_vec())
            }
        }
    }
    fn task_scope(namespace: Option<String>) -> TaskScope {
        TaskScope {
            aliases: [("old".into(), "explicit-attempt".into())]
                .into_iter()
                .collect(),
            excluded: ["asr".into()].into_iter().collect(),
            namespace,
            actual: Arc::default(),
        }
    }
    #[test]
    fn explicit_alias_is_applied_before_lookup_without_rewriting_unknown_original() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let old = Reply {
            fail: true,
            calls: AtomicUsize::new(0),
        };
        let request = br#"{"operation":"group_fragments"}"#;
        assert!(
            futures::executor::block_on(crate::executor::execute::<serde_json::Value>(
                &*stores.checkpoints,
                &old,
                "old",
                request
            ))
            .is_err()
        );
        let original = stores.checkpoints.dispatch_audit("old").unwrap();
        let scope = task_scope(None);
        let reply = Arc::new(Reply {
            fail: false,
            calls: AtomicUsize::new(0),
        });
        let journal = ScopedJournal {
            inner: stores.checkpoints.clone(),
            scope: scope.clone(),
        };
        let provider = ScopedText {
            cue_version: 1,
            allow_upgrade: false,
            original_identity: old.identity().into(),
            inner: reply.clone(),
            scope,
        };
        let result = futures::executor::block_on(crate::executor::execute::<serde_json::Value>(
            &journal, &provider, "old", request,
        ))
        .unwrap();
        assert_eq!(result["ok"], true);
        assert_eq!(stores.checkpoints.dispatch_audit("old").unwrap(), original);
        assert!(stores.checkpoints.raw_response("old").unwrap().is_none());
        assert_eq!(
            stores
                .checkpoints
                .raw_response("explicit-attempt")
                .unwrap()
                .unwrap(),
            br#"{"ok":true}"#
        );
        let cold_scope = task_scope(None);
        let journal = ScopedJournal {
            inner: stores.checkpoints.clone(),
            scope: cold_scope.clone(),
        };
        let provider = ScopedText {
            cue_version: 1,
            allow_upgrade: false,
            original_identity: old.identity().into(),
            inner: reply.clone(),
            scope: cold_scope,
        };
        futures::executor::block_on(crate::executor::execute::<serde_json::Value>(
            &journal, &provider, "old", request,
        ))
        .unwrap();
        assert_eq!(reply.calls.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn bounded_text_namespace_is_stable_and_does_not_rekey_saved_asr() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let scope = task_scope(Some("explicit-control".into()));
        let task = scope.task("new-short-window");
        assert_eq!(scope.task(&task), task);
        assert_eq!(scope.task("asr"), "asr");
        let reply = Arc::new(Reply {
            fail: false,
            calls: AtomicUsize::new(0),
        });
        let journal = ScopedJournal {
            inner: stores.checkpoints.clone(),
            scope: scope.clone(),
        };
        let provider = ScopedText {
            cue_version: 1,
            allow_upgrade: false,
            original_identity: "text-scope-fixture".into(),
            inner: reply.clone(),
            scope,
        };
        futures::executor::block_on(crate::executor::execute::<serde_json::Value>(
            &journal,
            &provider,
            "new-short-window",
            b"{}",
        ))
        .unwrap();
        futures::executor::block_on(crate::executor::execute::<serde_json::Value>(
            &journal,
            &provider,
            "new-short-window",
            b"{}",
        ))
        .unwrap();
        assert_eq!(reply.calls.load(Ordering::SeqCst), 1);
        assert!(stores.checkpoints.latest(&task).unwrap().is_some());
        assert!(stores
            .checkpoints
            .latest("new-short-window")
            .unwrap()
            .is_none());
    }
    #[test]
    fn recovery_uses_frozen_recipe_not_a_new_live_adapter_capability() {
        use linewise_core::{text_failure_resolution::*, Stage};
        let provider = Arc::new(Reply {
            fail: false,
            calls: AtomicUsize::new(0),
        });
        let app = App::new(linewise_storage::SqliteStores::memory().unwrap(), provider);
        let record = |version| TextFailureResolutionRecord {
            schema_version: 1,
            request: TextFailureResolutionRequest {
                control_request_id: "019a0000-0000-7000-8000-000000000201".into(),
                request_id: "019a0000-0000-7000-8000-000000000202".into(),
                expected_revision: 1,
                failed_task_id: "old".into(),
                action: TextFailureAction::RetryOnce {},
                now_ms: 1,
            },
            ordinal: 0,
            stage: Stage::Segment,
            batch_index: None,
            failure_chain_task_id: "old".into(),
            parent_payload_hash: "a".repeat(64),
            parent_service_identity: "text-scope-fixture".into(),
            original_speech_identity: None,
            original_text_identity: "text-scope-fixture".into(),
            selected_text_identity: "text-scope-fixture".into(),
            failed_request_hash: "b".repeat(64),
            attempt_task_id: Some("attempt".into()),
            retry_used: true,
            text_batch_recipe: TEXT_FAILURE_RECIPE.into(),
            cue_grouping_version: version,
        };
        let old = app
            .text_failure_execution_context(&[record(None)], vec![])
            .unwrap();
        assert_eq!(old.cue_grouping_version(), 1);
        assert!(!old.provider.cue_grouping_can_upgrade());
        let new = app
            .text_failure_execution_context(&[record(Some(2))], vec![])
            .unwrap();
        assert_eq!(new.cue_grouping_version(), 2);
        assert!(new.provider.cue_grouping_can_upgrade());
    }
}
