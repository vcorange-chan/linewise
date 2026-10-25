//! Storage 边界③。按 Q4 先实现真实消费者所需方法，不预铺空实现。
use crate::execution::{Checkpoint, Material};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageError {
    Io(String),
    Corrupt(String),
    Conflict(String),
    Unsupported,
}
impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for StorageError {}

/// One explicit derived course. Source reports, drafts and previous courses
/// remain untouched; the receipt records the selected, possibly partial plan.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimingCoursePublicationReceipt {
    pub request: crate::sentence_timing_course::CreateSentenceTimingCourseRequest,
    pub plan: crate::sentence_timing_course::SentenceTimingCoursePlan,
    pub material_id: String,
}

pub struct TimingCoursePublicationMutation {
    pub request: crate::sentence_timing_course::CreateSentenceTimingCourseRequest,
    pub plan: crate::sentence_timing_course::SentenceTimingCoursePlan,
    pub expected_confirmations:
        Vec<crate::sentence_timing_confirmation::SentenceTimingConfirmation>,
    pub material: Material,
    pub analyses: Vec<crate::execution::SentenceAnalysis>,
    pub media: crate::execution::MediaAssets,
    pub result: Vec<u8>,
}

/// Finish the existing native text request, retaining full source and any
/// playable excerpt together. No manual confirmation grants are involved.
pub struct NativeSentenceCourseMutation {
    pub request_id: String,
    pub fingerprint: String,
    pub service_identity: String,
    pub reading: crate::execution::ReadingDraft,
    pub course: Option<Material>,
    pub analyses: Vec<crate::execution::SentenceAnalysis>,
    pub media: Option<crate::execution::MediaAssets>,
    pub provenance: Option<crate::execution::NativeSentenceCourseProvenance>,
    pub result: Vec<u8>,
}

/// CheckpointRepo 的派发子协议；save/响应存储必须原子且持久。
pub trait CheckpointRepo: Send + Sync {
    fn latest(&self, task_id: &str) -> Result<Option<Checkpoint>, StorageError>;
    fn save(&self, checkpoint: &Checkpoint) -> Result<(), StorageError>;
    /// 原始响应和 ResponsePersisted 必须同一事务提交，先于任何语义解析。
    fn save_response(&self, checkpoint: &Checkpoint, bytes: &[u8]) -> Result<(), StorageError>;
    fn raw_response(&self, task_id: &str) -> Result<Option<Vec<u8>>, StorageError>;
    fn trace(&self, task_id: &str) -> Result<Vec<Checkpoint>, StorageError>;
    /// 旧测试/外部包装可不支持；Unsupported 时执行器禁止凭空恢复重发。
    fn dispatch_audit(
        &self,
        _task_id: &str,
    ) -> Result<Vec<crate::dispatch_audit::DispatchAuditEntry>, StorageError> {
        Err(StorageError::Unsupported)
    }
    fn append_dispatch_audit(
        &self,
        _entry: &crate::dispatch_audit::DispatchAuditEntry,
    ) -> Result<(), StorageError> {
        Err(StorageError::Unsupported)
    }
}

pub struct SentencePlaybackBoundsMutation {
    pub request_id: String,
    pub fingerprint: String,
    pub material_id: String,
    pub expected_source_hash: String,
    pub expected_sentence: crate::Sentence,
    pub expected_choice: crate::execution::SentenceChoice,
    pub expected_media: crate::execution::MediaAssets,
    pub bounds: crate::sentence_playback_bounds::UserPlaybackBounds,
}
pub trait MaterialRepo: Send + Sync {
    fn commit_sentence_playback_bounds(
        &self,
        _mutation: &SentencePlaybackBoundsMutation,
    ) -> Result<Vec<u8>, StorageError> {
        Err(StorageError::Unsupported)
    }
    fn publish_prepared_course(
        &self,
        _mutation: &crate::execution::PreparedCourseMutation,
    ) -> Result<(), StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Publish translation/diagnostic changes only while the original producer
    /// still owns the exact prefix. Newer per-sentence user edits are skipped.
    fn publish_course_batch_analyses(
        &self,
        _mutation: &crate::course_batch_publication::CourseBatchAnalysisMutation,
    ) -> Result<crate::course_batch_publication::CourseBatchAnalysisOutcome, StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Append new sentence rows and a durable batch receipt in one transaction.
    /// This must never replace learned sentences or finish the parent job early.
    fn append_course_batch(
        &self,
        _mutation: &crate::course_batch_publication::CourseBatchAppendMutation,
    ) -> Result<crate::course_batch_publication::CourseBatchAppendOutcome, StorageError> {
        Err(StorageError::Unsupported)
    }
    fn course_batch_cursor(
        &self,
        _material_id: &str,
    ) -> Result<Option<crate::course_batch_publication::CourseBatchCursor>, StorageError> {
        Ok(None)
    }
    fn course_provenance(
        &self,
        _material_id: &str,
    ) -> Result<Option<crate::execution::NativeSentenceCourseProvenance>, StorageError> {
        Ok(None)
    }
    fn commit_native_sentence_course(
        &self,
        _mutation: &NativeSentenceCourseMutation,
    ) -> Result<Vec<u8>, StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Permanent deletion receipt is checked before touching today's course/files.
    fn course_removal(
        &self,
        _request: &crate::course_deletion::RemoveMyCourseRequest,
    ) -> Result<Option<crate::course_deletion::CourseRemovalOutcome>, StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Atomically remove this local course and its own learning data. File IO is
    /// deferred to the existing exact-file cleanup manifest, never a directory wipe.
    fn remove_my_course(
        &self,
        _mutation: &crate::course_deletion::CourseRemovalMutation,
    ) -> Result<crate::course_deletion::CourseRemovalOutcome, StorageError> {
        Err(StorageError::Unsupported)
    }
    fn display_name(&self, _id: &str) -> Result<Option<String>, StorageError> {
        Ok(None)
    }
    fn rename_course(&self, _id: &str, _display_name: &str) -> Result<String, StorageError> {
        Err(StorageError::Unsupported)
    }
    fn review_snapshot(
        &self,
        material_id: &str,
    ) -> Result<Option<crate::execution::MaterialReviewSnapshot>, StorageError>;
    fn commit_sentence_review(
        &self,
        mutation: &crate::execution::SentenceReviewMutation,
    ) -> Result<Vec<u8>, StorageError>;
    fn current_structure_revision(&self, material_id: &str) -> Result<String, StorageError> {
        Ok(material_id.to_owned())
    }
    /// UI drafts and the commit both use this same append/processing fence.
    fn assert_structure_editable(&self, _material_id: &str) -> Result<(), StorageError> {
        Ok(())
    }
    /// Preserve the source revision, publish its manual replacement and retain
    /// only unchanged learning baselines in one fenced transaction.
    fn commit_sentence_structure(
        &self,
        _mutation: &crate::execution::SentenceStructureMutation,
    ) -> Result<Vec<u8>, StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Append an explicit listening decision and its immutable command receipt
    /// atomically. It never changes the source course or strict word evidence.
    fn commit_sentence_timing_confirmation(
        &self,
        _mutation: &crate::sentence_timing_confirmation::TimingConfirmationMutation,
    ) -> Result<Vec<u8>, StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Full immutable history in commit order, including later rejections.
    fn sentence_timing_confirmations(
        &self,
        _source_request_id: &str,
    ) -> Result<Vec<crate::sentence_timing_confirmation::SentenceTimingConfirmation>, StorageError>
    {
        Err(StorageError::Unsupported)
    }
    /// Material, selected sentence rows, analysis, original audio reference and
    /// permanent command receipt must become visible together.
    fn commit_confirmed_timing_course(
        &self,
        _mutation: &TimingCoursePublicationMutation,
    ) -> Result<Vec<u8>, StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Read a permanent publication before touching present source files or
    /// current confirmations. Reusing its UUID for changed input is a conflict.
    fn get_confirmed_timing_course(
        &self,
        _request: &crate::sentence_timing_course::CreateSentenceTimingCourseRequest,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        Err(StorageError::Unsupported)
    }
    fn put_reading(&self, draft: &crate::execution::ReadingDraft) -> Result<String, StorageError>;
    fn get_reading(&self, id: &str)
        -> Result<Option<crate::execution::ReadingDraft>, StorageError>;
    fn list_reading(&self) -> Result<Vec<crate::execution::ReadingDraft>, StorageError>;
    fn sentence_choice(
        &self,
        id: &str,
    ) -> Result<Option<crate::execution::SentenceChoice>, StorageError>;
    fn save_sentence_choice(
        &self,
        choice: &crate::execution::SentenceChoice,
    ) -> Result<(), StorageError>;
    fn translation(
        &self,
        key: &crate::cache::TranslationCacheKey,
    ) -> Result<Option<String>, StorageError>;
    fn save_translation(
        &self,
        key: &crate::cache::TranslationCacheKey,
        text: &str,
    ) -> Result<String, StorageError>;
    fn media_assets(
        &self,
        material_id: &str,
    ) -> Result<Option<crate::execution::MediaAssets>, StorageError>;
    fn save_media_assets(&self, assets: &crate::execution::MediaAssets)
        -> Result<(), StorageError>;
    /// Publish an original-text/original-audio fallback as one durable change.
    /// A concurrent review/media change or learned scoring baseline must not
    /// be overwritten. Backends without this atomic capability stay strict.
    fn commit_original_media_fallback(
        &self,
        _expected: &crate::execution::MaterialReviewSnapshot,
        _expected_media: &crate::execution::MediaAssets,
        _analyses: &[crate::execution::SentenceAnalysis],
        _original_media: &crate::execution::MediaAssets,
    ) -> Result<(), StorageError> {
        Err(StorageError::Unsupported)
    }
    fn put(&self, material: &Material) -> Result<String, StorageError>;
    fn get(&self, id: &str) -> Result<Option<Material>, StorageError>;
    fn list(&self) -> Result<Vec<Material>, StorageError>;
    fn analysis(
        &self,
        sentence_id: &str,
    ) -> Result<Option<crate::execution::SentenceAnalysis>, StorageError>;
    fn save_analysis(
        &self,
        analysis: &crate::execution::SentenceAnalysis,
    ) -> Result<(), StorageError>;
}

/// 一个学习动作的原子提交：事件、结果、卡片与错词不可只写一半。
#[derive(Debug, Clone)]
pub struct LearningMutation {
    pub study: Option<crate::study::StudyAdmission>,
    pub event: crate::practice::PracticeEvent,
    pub result: Vec<u8>,
    pub expected_card: Option<crate::learning::SentenceCard>,
    pub next_card: Option<crate::learning::SentenceCard>,
    pub wrong_words: Vec<crate::learning::WrongWordRecord>,
}
pub trait LearningRepo: Send + Sync {
    fn daily_usage(&self, day_id: i64) -> Result<crate::study::DailyStudyUsage, StorageError>;
    fn card_owners(&self) -> Result<std::collections::BTreeMap<String, String>, StorageError>;
    fn bookmark(
        &self,
        material_id: &str,
    ) -> Result<Option<crate::playback::PlaybackBookmark>, StorageError>;
    fn save_bookmark(
        &self,
        request_id: &str,
        fingerprint: &str,
        bookmark: &crate::playback::PlaybackBookmark,
    ) -> Result<crate::playback::PlaybackBookmark, StorageError>;
    fn settings(&self) -> Result<crate::learning::LearningSettings, StorageError>;
    /// Preference and command response are committed atomically.
    fn save_settings(
        &self,
        request_id: &str,
        fingerprint: &str,
        settings: &crate::learning::LearningSettings,
    ) -> Result<crate::learning::LearningSettings, StorageError>;
    fn result(&self, event_id: &str, fingerprint: &str) -> Result<Option<Vec<u8>>, StorageError>;
    fn card(
        &self,
        sentence_id: &str,
    ) -> Result<Option<crate::learning::SentenceCard>, StorageError>;
    fn cards(&self) -> Result<Vec<crate::learning::SentenceCard>, StorageError>;
    fn wrong_words(
        &self,
        sentence_id: &str,
    ) -> Result<Vec<crate::learning::WrongWordRecord>, StorageError>;
    /// 卡片 CAS 防止并发动作覆盖；同事件重放返回既有结果。
    fn commit(
        &self,
        mutation: &LearningMutation,
        fingerprint: &str,
    ) -> Result<Vec<u8>, StorageError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdemBegin {
    Fresh,
    InProgress,
    Replayed(Vec<u8>),
}

/// UUID 防抖与 fingerprint 冲突检测，业务内容去重另由 MaterialRepo 承担。
pub trait IdempotencyStore: Send + Sync {
    /// Atomically bind a processing UUID to a non-secret service identity and
    /// the unchanged business fingerprint. An optional file envelope still
    /// requires its existing sealed-input proof; this cannot bypass that gate.
    fn begin_processing(
        &self,
        key: &str,
        fingerprint: &str,
        service_identity: &str,
        file_envelope: Option<&str>,
        now_ms: i64,
    ) -> Result<IdemBegin, StorageError>;
    fn begin_file_command(
        &self,
        key: &str,
        envelope_hash: &str,
        now_ms: i64,
    ) -> Result<crate::file_command::FileCommandReceipt, StorageError>;
    fn save_file_inputs(
        &self,
        key: &str,
        envelope_hash: &str,
        expected: Option<&crate::file_command::FileInputManifest>,
        next: &crate::file_command::FileInputManifest,
    ) -> Result<(), StorageError>;
    fn begin_file_business(
        &self,
        key: &str,
        envelope_hash: &str,
        fingerprint: &str,
        now_ms: i64,
    ) -> Result<IdemBegin, StorageError>;
    fn begin(&self, key: &str, fingerprint: &str, now_ms: i64) -> Result<IdemBegin, StorageError>;
    fn finish(&self, key: &str, fingerprint: &str, result: &[u8]) -> Result<(), StorageError>;
}

/// 首个实际消费的三端口；后续能力按 Q4 增添，不能以缺省假成功替代。
pub struct StoreBundle {
    pub checkpoints: std::sync::Arc<dyn CheckpointRepo>,
    pub materials: std::sync::Arc<dyn MaterialRepo>,
    pub idempotency: std::sync::Arc<dyn IdempotencyStore>,
    pub learning: std::sync::Arc<dyn LearningRepo>,
    pub queue: std::sync::Arc<dyn ProcessingQueueRepo>,
    pub native_stages: std::sync::Arc<dyn NativeStageRepo>,
    pub asr_chunks: std::sync::Arc<dyn AsrChunkRepo>,
}

/// Trusted local chunk coordinator only. These methods never authorize a whole
/// provider resend, infer exit or mutate the original sealed input manifest.
pub trait AsrChunkRepo: Send + Sync {
    fn begin_plan(
        &self,
        key: &crate::native_stage::NativeStageKey,
        plan: &crate::asr_chunks::AsrChunkPlan,
        fresh: &crate::asr_chunks::FreshLocalDispatchProof,
    ) -> Result<crate::asr_chunks::AsrChunkJournal, StorageError>;
    fn journal(
        &self,
        plan_id: &str,
    ) -> Result<Option<crate::asr_chunks::AsrChunkJournal>, StorageError>;
    fn journal_for_task(
        &self,
        parent_task_id: &str,
    ) -> Result<Option<crate::asr_chunks::AsrChunkJournal>, StorageError>;
    fn preserve_raw(
        &self,
        key: &crate::native_stage::NativeStageKey,
        plan_id: &str,
        expected_revision: u64,
        window: &crate::asr_chunks::AsrChunkWindow,
        raw: &[u8],
    ) -> Result<crate::asr_chunks::AsrChunkRawReceipt, StorageError>;
    /// Trusted adapter validated a complete immutable final with embedded
    /// original execution/plan/window/response digest (no missing metadata) from
    /// the exact old stopped execution. Keep its old provenance; current owner
    /// only authorizes preservation. A .part file or exit alone is insufficient.
    fn preserve_recovered_raw(
        &self,
        current_key: &crate::native_stage::NativeStageKey,
        source_key: &crate::native_stage::NativeStageKey,
        plan_id: &str,
        expected_revision: u64,
        window: &crate::asr_chunks::AsrChunkWindow,
        raw: &[u8],
    ) -> Result<crate::asr_chunks::AsrChunkRawReceipt, StorageError>;
    fn accept_chunk(
        &self,
        key: &crate::native_stage::NativeStageKey,
        expected_revision: u64,
        proof: &crate::asr_chunks::ValidatedChunkProof,
    ) -> Result<crate::asr_chunks::AsrChunkCursor, StorageError>;
    fn raw_chunk(
        &self,
        plan_id: &str,
        index: u64,
    ) -> Result<Option<(crate::asr_chunks::AsrChunkRawReceipt, Vec<u8>)>, StorageError>;
    fn finish_manifest(
        &self,
        key: &crate::native_stage::NativeStageKey,
        expected_revision: u64,
        proof: &crate::asr_chunks::CompleteChainProof,
    ) -> Result<crate::asr_chunks::AsrChunkManifest, StorageError>;
}

/// Trusted native adapter port. Never expose its mutation methods directly as
/// public JSON commands. File containment/format validation happens in the
/// adapter; raw transcription bytes and their SHA are committed here together.
/// A permit remains possibly executing until actual-exit or closed-dispatch-gate
/// reclaim proof arrives. Neither is accepted from public JSON.
pub trait NativeStageRepo: Send + Sync {
    /// Trusted file admission records the model digest/recipe without copying
    /// its weights. The envelope must already belong to this original UUID.
    fn bind_alignment_model(
        &self,
        _request_id: &str,
        _file_envelope: &str,
        _binding: &crate::native_stage::NativeAlignmentBinding,
    ) -> Result<crate::native_stage::NativeAlignmentBinding, StorageError> {
        Err(StorageError::Unsupported)
    }
    fn alignment_model(
        &self,
        _request_id: &str,
    ) -> Result<Option<crate::native_stage::NativeAlignmentBinding>, StorageError> {
        Err(StorageError::Unsupported)
    }
    /// An unavailable capability is a durable admission result, not a made-up
    /// file digest. The same UUID cannot silently switch to a different model.
    fn bind_alignment_unavailable(
        &self,
        _request_id: &str,
        _file_envelope: &str,
        _reason: &str,
    ) -> Result<(), StorageError> {
        Err(StorageError::Unsupported)
    }
    fn alignment_unavailable(&self, _request_id: &str) -> Result<Option<String>, StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Bind before load/infer. Running is allowed only for a trusted idle local
    /// runner handshake; storage cannot prove the platform has not inferred.
    fn bind_execution_process(
        &self,
        key: &crate::native_stage::NativeStageKey,
        expected_revision: u64,
        processes: &crate::native_stage::NativeExecutionProcesses,
    ) -> Result<crate::native_stage::NativeStageRecord, StorageError>;
    fn execution_process(
        &self,
        key: &crate::native_stage::NativeStageKey,
    ) -> Result<Option<crate::native_stage::NativeExecutionProcesses>, StorageError>;
    /// Only cross-old-owner settlement. The caller holds the DB-derived OS lock
    /// AND an independent trusted OS death proof; neither one substitutes for the other.
    fn reconcile_process_death(
        &self,
        old_key: &crate::native_stage::NativeStageKey,
        expected_revision: u64,
        current_worker: &crate::processing_queue::WorkerLease,
        proof: &crate::native_stage::NativeProcessDeathProof,
    ) -> Result<crate::native_stage::NativeStageRecord, StorageError>;
    #[allow(clippy::too_many_arguments)]
    fn permit(
        &self,
        worker: &crate::processing_queue::WorkerLease,
        request_id: &str,
        generation: u64,
        request: &crate::native_stage::NativeStageRequest,
        broker_session: &str,
        output_path: &str,
    ) -> Result<crate::native_stage::NativeStageRecord, StorageError>;
    fn get(
        &self,
        key: &crate::native_stage::NativeStageKey,
    ) -> Result<Option<crate::native_stage::NativeStageRecord>, StorageError>;
    fn list_for_job(
        &self,
        request_id: &str,
    ) -> Result<Vec<crate::native_stage::NativeStageRecord>, StorageError>;
    fn mark_running(
        &self,
        key: &crate::native_stage::NativeStageKey,
        expected_revision: u64,
    ) -> Result<crate::native_stage::NativeStageRecord, StorageError>;
    /// The driver MUST first durably cancel the processing queue job. This
    /// method only forwards that intent, never manufactures exit evidence.
    fn request_cancel(
        &self,
        key: &crate::native_stage::NativeStageKey,
        expected_revision: u64,
    ) -> Result<crate::native_stage::NativeStageRecord, StorageError>;
    fn persist_artifact(
        &self,
        key: &crate::native_stage::NativeStageKey,
        expected_revision: u64,
        artifact: &crate::native_stage::NativeStageArtifact,
        raw: Option<&[u8]>,
    ) -> Result<crate::native_stage::NativeStageRecord, StorageError>;
    /// Recover an immutable final published before its DB acknowledgment. The
    /// trusted driver must validate containment, atomic publication and format
    /// within the ORIGINAL attempt's reserved output; storage checks the exact
    /// stopped key, stop receipt, bound process domain and current executing
    /// queue owner. This only preserves artifact/raw under the OLD provenance,
    /// never adopts its execution, creates stop evidence or authorizes dispatch.
    /// Unsupported adapters must keep the published artifact unresolved.
    fn recover_stopped_artifact(
        &self,
        _old_key: &crate::native_stage::NativeStageKey,
        _expected_revision: u64,
        _current_worker: &crate::processing_queue::WorkerLease,
        _artifact: &crate::native_stage::NativeStageArtifact,
        _raw: Option<&[u8]>,
    ) -> Result<crate::native_stage::NativeStageRecord, StorageError> {
        Err(StorageError::Unsupported)
    }
    fn acknowledge_stop(
        &self,
        key: &crate::native_stage::NativeStageKey,
        expected_revision: u64,
        proof: &crate::native_stage::NativeStopProof,
    ) -> Result<crate::native_stage::NativeStageRecord, StorageError>;
    /// Only the exact Permitted revision with no raw/artifact/stop may be
    /// reclaimed. Cancellation may already be recorded without dispatching.
    /// Running/Interrupted/previously Stopped cannot be retrospectively adopted
    /// as never delivered. Read get() after a lost successful reclaim ACK.
    fn reclaim_unstarted(
        &self,
        key: &crate::native_stage::NativeStageKey,
        expected_revision: u64,
        proof: &crate::native_stage::NativePermitReclaimProof,
    ) -> Result<crate::native_stage::NativeStageRecord, StorageError>;
    /// Only marks old permits Interrupted after a new exclusive worker takes
    /// ownership. It does NOT certify native exit or permit another attempt.
    fn recover(
        &self,
        worker: &crate::processing_queue::WorkerLease,
    ) -> Result<Vec<crate::native_stage::NativeStageRecord>, StorageError>;
    fn raw(
        &self,
        key: &crate::native_stage::NativeStageKey,
    ) -> Result<Option<Vec<u8>>, StorageError>;
}

/// Durable user-command queue. OS worker exclusion belongs to bootstrap; no
/// method here grants authority to resend an existing provider task.
pub trait ProcessingQueueRepo: Send + Sync {
    /// Exact batch scope, committed before text IO; never derived from progress.
    fn bind_text_failure_batch(
        &self,
        _worker: &crate::processing_queue::WorkerLease,
        _request_id: &str,
        _generation: u64,
        _batch_index: u64,
    ) -> Result<(), StorageError> {
        Err(StorageError::Unsupported)
    }
    fn text_failure_batch(
        &self,
        _request_id: &str,
        _generation: u64,
    ) -> Result<Option<u64>, StorageError> {
        Ok(None)
    }
    /// Explicit control UUID receipt and queue resume commit atomically.
    fn resolve_text_failure(
        &self,
        _worker: &crate::processing_queue::WorkerLease,
        _request: &crate::text_failure_resolution::TextFailureResolutionRequest,
        _original_text_identity: &str,
        _current_text_identity: &str,
    ) -> Result<crate::text_failure_resolution::TextFailureResolution, StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Freeze the trusted text recipe in the new decision only. Replaying an
    /// existing control UUID always returns its original recipe unchanged.
    fn resolve_text_failure_with_cue_recipe(
        &self,
        worker: &crate::processing_queue::WorkerLease,
        request: &crate::text_failure_resolution::TextFailureResolutionRequest,
        original_text_identity: &str,
        current_text_identity: &str,
        _cue_grouping_version: u32,
    ) -> Result<crate::text_failure_resolution::TextFailureResolution, StorageError> {
        self.resolve_text_failure(
            worker,
            request,
            original_text_identity,
            current_text_identity,
        )
    }
    fn text_failure_resolutions(
        &self,
        _request_id: &str,
    ) -> Result<Vec<crate::text_failure_resolution::TextFailureResolutionRecord>, StorageError>
    {
        Ok(Vec::new())
    }
    fn enqueue_named(
        &self,
        job: &crate::processing_queue::NewProcessingJob,
        capacity: Option<u64>,
        display_name: Option<&str>,
        material_id: Option<&str>,
    ) -> Result<crate::processing_queue::ProcessingJob, StorageError> {
        if display_name.is_some() || material_id.is_some() {
            return Err(StorageError::Unsupported);
        }
        self.enqueue(job, capacity)
    }
    /// Default filenames are allocated uniquely by the storage admission transaction.
    /// Explicit custom labels continue through enqueue_named unchanged.
    fn enqueue_default_named(
        &self,
        _job: &crate::processing_queue::NewProcessingJob,
        _capacity: Option<u64>,
        _default_display_name: &str,
        _material_id: Option<&str>,
    ) -> Result<crate::processing_queue::ProcessingJob, StorageError> {
        Err(StorageError::Unsupported)
    }
    fn display(
        &self,
        key: &str,
    ) -> Result<Option<crate::processing_queue::JobDisplay>, StorageError> {
        Ok(self
            .get(key)?
            .map(|job| crate::processing_queue::JobDisplay {
                request_id: key.to_owned(),
                material_id: None,
                display_name: format!("课程{}", job.enqueue_seq),
                hidden: false,
            }))
    }
    fn rename(
        &self,
        _key: &str,
        _display_name: &str,
    ) -> Result<crate::processing_queue::JobDisplay, StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Minimal permanent UUID tombstone lookup, before accepting/copying inputs.
    fn is_deleted(&self, _key: &str) -> Result<bool, StorageError> {
        Ok(false)
    }
    /// Atomically delete a terminal queue record; courses/learning/shared cache
    /// remain separate. Files are cleaned only from the returned exact manifest.
    fn purge(
        &self,
        _key: &str,
        _expected_revision: u64,
    ) -> Result<crate::processing_queue::JobPurgePlan, StorageError> {
        Err(StorageError::Unsupported)
    }
    fn pending_purge_cleanup(
        &self,
    ) -> Result<Vec<crate::processing_queue::JobPurgePlan>, StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Acknowledge individually settled files, including permanently protected
    /// references. Deferred filesystem failures remain in the cleanup manifest.
    fn finish_purge_cleanup(
        &self,
        _key: &str,
        _settled_paths: &[String],
    ) -> Result<(), StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Current course and other-request references, not a stale deletion snapshot.
    fn cleanup_protected_paths(&self) -> Result<Vec<String>, StorageError> {
        Err(StorageError::Unsupported)
    }
    fn hide(&self, _key: &str, _expected_revision: u64) -> Result<(), StorageError> {
        Err(StorageError::Unsupported)
    }

    /// Database-derived identity; callers must not choose another lock path.
    /// The repository does not acquire this OS lock or grant retry authority.
    fn worker_lock_path(&self) -> Result<std::path::PathBuf, StorageError>;
    fn enqueue(
        &self,
        job: &crate::processing_queue::NewProcessingJob,
        capacity: Option<u64>,
    ) -> Result<crate::processing_queue::ProcessingJob, StorageError>;
    fn get(
        &self,
        key: &str,
    ) -> Result<Option<crate::processing_queue::ProcessingJob>, StorageError>;
    fn snapshot(&self) -> Result<crate::processing_queue::QueueSnapshot, StorageError>;
    /// Only the FIFO head may be scheduled; never load historical payloads.
    fn front(&self) -> Result<Option<crate::processing_queue::ProcessingJob>, StorageError>;
    /// Advisory current-course metadata; not permission to dispatch or a
    /// rewrite of the immutable business receipt. No unrelated jobs are read.
    fn completion_notice(
        &self,
        _key: &str,
    ) -> Result<Option<crate::processing_queue::CourseCompletionNotice>, StorageError> {
        Ok(None)
    }
    /// Optional non-business progress side channel. Implementations fence the
    /// exact owner/generation, and never change command identity or revision.
    fn record_stage_progress(
        &self,
        _worker: &crate::processing_queue::WorkerLease,
        _key: &str,
        _generation: u64,
        _measurement: &crate::course_batches::MeasuredStageProgress,
    ) -> Result<(), StorageError> {
        Err(StorageError::Unsupported)
    }
    /// Low-frequency durable milestone, always after the producing business
    /// transaction released its locks. Compatible adapters may delegate.
    fn record_committed_stage_progress(
        &self,
        worker: &crate::processing_queue::WorkerLease,
        key: &str,
        generation: u64,
        measurement: &crate::course_batches::MeasuredStageProgress,
    ) -> Result<(), StorageError> {
        self.record_stage_progress(worker, key, generation, measurement)
    }
    fn record_text_stream(
        &self,
        _worker: &crate::processing_queue::WorkerLease,
        _key: &str,
        _generation: u64,
        _update: &crate::text_stream::TextStreamUpdate,
    ) -> Result<(), StorageError> {
        Err(StorageError::Unsupported)
    }
    fn stage_progress(
        &self,
        _key: &str,
    ) -> Result<Vec<crate::course_batches::StageProgressView>, StorageError> {
        Ok(Vec::new())
    }
    fn overview(&self) -> Result<crate::processing_queue::QueueOverview, StorageError>;
    /// Small metadata only; does not load command or native raw BLOBs. These
    /// capabilities do not authorize a mutation without its revision/CAS check.
    fn actions(
        &self,
        key: &str,
    ) -> Result<Option<crate::processing_queue::ProcessingJobActions>, StorageError>;
    fn start_worker(
        &self,
        proof: &crate::processing_queue::ExclusiveWorkerProof,
    ) -> Result<crate::processing_queue::WorkerLease, StorageError>;
    fn recover(
        &self,
        worker: &crate::processing_queue::WorkerLease,
    ) -> Result<Vec<crate::processing_queue::ProcessingJob>, StorageError>;
    fn claim_next(
        &self,
        worker: &crate::processing_queue::WorkerLease,
    ) -> Result<Option<crate::processing_queue::ProcessingJob>, StorageError>;
    fn resume(
        &self,
        worker: &crate::processing_queue::WorkerLease,
        key: &str,
        expected_revision: u64,
    ) -> Result<crate::processing_queue::ProcessingJob, StorageError>;
    fn progress(
        &self,
        worker: &crate::processing_queue::WorkerLease,
        key: &str,
        generation: u64,
        expected_revision: u64,
        stage: crate::Stage,
    ) -> Result<crate::processing_queue::ProcessingJob, StorageError>;
    fn complete(
        &self,
        worker: &crate::processing_queue::WorkerLease,
        key: &str,
        generation: u64,
        expected_revision: u64,
        result: &[u8],
    ) -> Result<crate::processing_queue::ProcessingJob, StorageError>;
    fn fail(
        &self,
        worker: &crate::processing_queue::WorkerLease,
        key: &str,
        generation: u64,
        expected_revision: u64,
        failure: &crate::processing_queue::JobFailure,
    ) -> Result<crate::processing_queue::ProcessingJob, StorageError>;
    fn cancel(
        &self,
        key: &str,
        expected_revision: u64,
    ) -> Result<crate::processing_queue::ProcessingJob, StorageError>;
    fn settle_cancel(
        &self,
        worker: &crate::processing_queue::WorkerLease,
        key: &str,
        generation: u64,
        expected_revision: u64,
    ) -> Result<crate::processing_queue::ProcessingJob, StorageError>;
}
