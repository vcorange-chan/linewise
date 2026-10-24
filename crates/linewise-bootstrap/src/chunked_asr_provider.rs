//! Trusted local-only provider: first-dispatch authority admits one immutable
//! plan; an existing plan continues without replaying the whole model request.
use crate::{
    asr_chunk_stage::{ChunkManifestResponse, ChunkSessionIo, ChunkStagePort},
    asr_chunks::ChunkCoordinator,
    native_stage::{NativeDriverError, NativeStageDriver},
};
use async_trait::async_trait;
use linewise_app::{audio_import::LocalAsrRequest, cancellation::CancellationToken};
use linewise_core::{
    asr_chunks::{AsrChunkPlan, AsrContextPolicy, FreshLocalDispatchProof},
    cachekey::content_hash,
    native_stage::{NativeFileRef, NativeStageOperation, NativeStageRequest, NativeStageState},
    ports::{AsrChunkRepo, NativeStageRepo, ProcessingQueueRepo},
    processing_queue::ProcessingJob,
};
use linewise_media::{checksum::file_sha256, process::ProcessControl, wav};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    NotSentCause, ProviderError,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Selected by the shared queue worker, never supplied by public JSON. The job
/// is the actual active/restoring claim, not a replacement request UUID.
#[derive(Clone)]
pub struct ChunkProviderContext {
    pub job: ProcessingJob,
    pub stages: Arc<dyn NativeStageRepo>,
    pub chunks: Arc<dyn AsrChunkRepo>,
    pub queue: Arc<dyn ProcessingQueueRepo>,
    pub io: Arc<dyn ChunkSessionIo>,
    pub model: NativeFileRef,
    pub engine_recipe_hash: String,
    pub root: PathBuf,
    pub broker_session: String,
    pub cancellation: CancellationToken,
}
pub struct ChunkedAsrProvider {
    legacy: Arc<dyn RawProvider>,
    context: ChunkProviderContext,
}
/// The native journal retains its original request/execution owner. A complete
/// result can be reused by another outer command only through the same logical
/// ASR identity; an incomplete plan is never transferred to another job.
pub(crate) struct ManifestDecodeContext<'a> {
    pub chunks: &'a Arc<dyn AsrChunkRepo>,
    pub stages: &'a Arc<dyn NativeStageRepo>,
    pub current_request_id: &'a str,
    pub provider_identity: &'a str,
}
pub(crate) fn decode_saved_manifest(
    context: ManifestDecodeContext<'_>,
    request: &[u8],
    raw: &[u8],
    verify_runtime: impl FnOnce(&AsrChunkPlan, bool) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    let response: ChunkManifestResponse =
        serde_json::from_slice(raw).map_err(|_| "invalid ASR manifest envelope")?;
    if response.format != ChunkManifestResponse::FORMAT {
        return Err("unknown ASR response format".into());
    }
    let input: LocalAsrRequest =
        serde_json::from_slice(request).map_err(|_| "invalid saved ASR request")?;
    let saved = context
        .chunks
        .journal(&response.manifest.plan_id)
        .map_err(|_| "ASR journal unavailable")?
        .ok_or("ASR journal missing")?;
    if input.operation != "transcribe_audio"
        || saved.plan.source_pcm_hash != input.source_hash
        || saved.plan.language != input.language
        || saved.manifest.as_ref() != Some(&response.manifest)
    {
        return Err("ASR manifest request or completion changed".into());
    }
    let foreign = saved.plan.request_id != context.current_request_id;
    if foreign {
        let identities =
            linewise_app::local_request_identity_candidates(context.provider_identity, request)
                .map_err(|_| "invalid logical ASR request")?;
        if !identities.iter().any(|(task, hash)| {
            task == &saved.plan.parent_task_id && hash == &saved.plan.parent_request_hash
        }) {
            return Err("ASR manifest logical task changed".into());
        }
    }
    verify_runtime(&saved.plan, foreign)?;
    if foreign {
        let original_stages = context
            .stages
            .list_for_job(&saved.plan.request_id)
            .map_err(|_| "ASR original execution unavailable")?;
        if original_stages.is_empty()
            || original_stages
                .iter()
                .any(|s| s.state != NativeStageState::Stopped || s.stop.is_none())
        {
            return Err("ASR original execution exit remains unproven".into());
        }
        for index in 0..response.manifest.chunk_count {
            let (receipt, _) = context
                .chunks
                .raw_chunk(&response.manifest.plan_id, index)
                .map_err(|_| "ASR original raw unavailable")?
                .ok_or("ASR original raw missing")?;
            let original = original_stages
                .iter()
                .find(|s| s.key == receipt.execution)
                .ok_or("ASR original receipt execution missing")?;
            if original
                .stop
                .as_ref()
                .is_none_or(|stop| stop.key != original.key)
                || context
                    .stages
                    .execution_process(&original.key)
                    .map_err(|_| "ASR original process binding unavailable")?
                    .is_none()
                || !matches!(&original.request.operation, NativeStageOperation::Transcribe {pcm,model,language}
                    if pcm.sha256 == saved.plan.source_pcm_hash && model.sha256 == saved.plan.model_hash && language == &saved.plan.language)
            {
                return Err("ASR original execution differs from complete plan".into());
            }
        }
    }
    ChunkCoordinator::new(context.chunks.clone())
        .decode_manifest_json(&response.manifest)
        .map_err(|_| "ASR manifest or raw chunks invalid".into())
}

impl ChunkedAsrProvider {
    /// Zero IO. Keep the original provider identity and legacy response decoder
    /// so saved whole-task requests remain reachable under their old task IDs.
    pub fn new(legacy: Arc<dyn RawProvider>, context: ChunkProviderContext) -> Self {
        Self { legacy, context }
    }
    fn invalid(detail: &'static str) -> ProviderError {
        ProviderError::NotSent {
            cause: NotSentCause::InvalidInput {
                detail: detail.into(),
            },
        }
    }
    fn ambiguous(task: &str) -> ProviderError {
        ProviderError::Ambiguous {
            task_ref: task.into(),
        }
    }
    fn plan(
        &self,
        task: &str,
        input: &LocalAsrRequest,
        request_hash: &str,
    ) -> Result<AsrChunkPlan, ProviderError> {
        if input.operation != "transcribe_audio" {
            return Err(Self::invalid("unsupported local ASR operation"));
        }
        let control = ProcessControl::from_shared_cancel(self.context.cancellation.shared_flag());
        if control.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        let pcm = Path::new(&input.audio_path);
        let info = wav::inspect(pcm).map_err(|_| Self::invalid("source PCM unavailable"))?;
        let hash = file_sha256(pcm, &control)
            .map_err(|_| Self::invalid("source PCM cannot be verified"))?;
        if hash != input.source_hash {
            return Err(Self::invalid("source PCM changed"));
        }
        let model = &self.context.model;
        if !model.validate()
            || std::fs::metadata(&model.path).ok().map(|m| m.len()) != Some(model.byte_len)
            || file_sha256(Path::new(&model.path), &control)
                .ok()
                .as_deref()
                != Some(&model.sha256)
        {
            return Err(Self::invalid("local model changed or unavailable"));
        }
        let plan = AsrChunkPlan {
            version: 1,
            request_id: self.context.job.command.request_id.clone(),
            parent_task_id: task.into(),
            parent_request_hash: request_hash.into(),
            source_pcm_hash: hash,
            model_hash: model.sha256.clone(),
            engine_recipe_hash: self.context.engine_recipe_hash.clone(),
            language: input.language.clone(),
            sample_rate: info.sample_rate_hz,
            channels: info.channels,
            total_frames: info.frames,
            chunk_frames: u64::from(info.sample_rate_hz) * 30,
            context_policy: AsrContextPolicy::Independent,
        };
        plan.validate()
            .map_err(|_| Self::invalid("invalid local ASR chunk plan"))?;
        Ok(plan)
    }
    fn run(
        &self,
        task: &str,
        request: &[u8],
        fresh: Option<&FreshLocalDispatchProof>,
        progress: Option<Arc<dyn linewise_core::course_batches::StageProgressSink>>,
    ) -> Result<Vec<u8>, ProviderError> {
        let saved = self
            .context
            .chunks
            .journal_for_task(task)
            .map_err(|_| Self::ambiguous(task))?;
        let request_hash = match fresh {
            Some(proof) if proof.task_id() == task => proof.request_hash(),
            Some(_) => return Err(Self::invalid("local dispatch proof differs")),
            None => saved
                .as_ref()
                .map(|s| s.plan.parent_request_hash.as_str())
                .ok_or_else(|| Self::ambiguous(task))?,
        };
        let input: LocalAsrRequest = serde_json::from_slice(request)
            .map_err(|_| Self::invalid("invalid local ASR request"))?;
        let plan = self.plan(task, &input, request_hash)?;
        if saved.as_ref().is_some_and(|s| s.plan != plan) {
            return Err(Self::invalid("original ASR plan input or recipe changed"));
        }
        if fresh.is_none() && saved.is_none() {
            return Err(Self::ambiguous(task));
        }
        let path = Path::new(&input.audio_path)
            .canonicalize()
            .map_err(|_| Self::invalid("source PCM unavailable"))?;
        let pcm = NativeFileRef {
            path: path
                .to_str()
                .ok_or_else(|| Self::invalid("invalid PCM path"))?
                .into(),
            byte_len: std::fs::metadata(&path)
                .map_err(|_| Self::invalid("source PCM unavailable"))?
                .len(),
            sha256: plan.source_pcm_hash.clone(),
        };
        let native = NativeStageRequest::new(
            content_hash(format!("asr-chunks-v1:{task}").as_bytes()),
            NativeStageOperation::Transcribe {
                pcm,
                model: self.context.model.clone(),
                language: plan.language.clone(),
            },
        )
        .map_err(|_| Self::invalid("invalid local ASR stage"))?;
        let port = Arc::new(
            ChunkStagePort::new(
                self.context.stages.clone(),
                self.context.chunks.clone(),
                self.context.queue.clone(),
                self.context.io.clone(),
                plan.id().map_err(|_| Self::invalid("invalid ASR plan"))?,
            )
            .with_progress(progress),
        );
        let driver = NativeStageDriver::new(
            self.context.stages.clone(),
            self.context.queue.clone(),
            port,
            &self.context.root,
            self.context.broker_session.clone(),
        )
        .map_err(|_| Self::invalid("local ASR stage unavailable"))?;
        let result = driver
            .run_with_admission(
                &self.context.job,
                native,
                self.context.cancellation.clone(),
                |record| {
                    if let Some(fresh) = fresh {
                        self.context
                            .chunks
                            .begin_plan(&record.key, &plan, fresh)
                            .map_err(|_| NativeDriverError::Storage)?;
                    } else if self
                        .context
                        .chunks
                        .journal_for_task(task)
                        .map_err(|_| NativeDriverError::Storage)?
                        .as_ref()
                        .is_none_or(|s| s.plan != plan)
                    {
                        return Err(NativeDriverError::InvalidRequest);
                    }
                    Ok(())
                },
            )
            .map_err(|error| match error {
                NativeDriverError::Cancelled => ProviderError::Cancelled,
                _ => Self::ambiguous(task),
            })?;
        if let Some(raw) = result.raw {
            return Ok(raw);
        }
        if self.context.cancellation.is_cancelled() {
            Err(ProviderError::Cancelled)
        } else {
            Err(Self::ambiguous(task))
        }
    }
}
#[async_trait]
impl RawProvider for ChunkedAsrProvider {
    fn identity(&self) -> &str {
        self.legacy.identity()
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        // An existing plan cannot fall through to legacy whole-task inference,
        // including a later retry audit that is not a first-dispatch proof.
        if self
            .context
            .chunks
            .journal_for_task(task)
            .map_err(|_| Self::ambiguous(task))?
            .is_some()
        {
            return Err(Self::ambiguous(task));
        }
        self.legacy.send(task, request).await
    }
    async fn send_fresh_local(
        &self,
        task: &str,
        request: &[u8],
        fresh: &linewise_core::asr_chunks::FreshLocalDispatchProof,
    ) -> Result<Vec<u8>, ProviderError> {
        self.send_fresh_local_with_context(
            task,
            request,
            fresh,
            linewise_providers::transport::ProviderExecutionContext {
                cancelled: self.context.cancellation.shared_flag(),
                progress: None,
            },
        )
        .await
    }
    async fn continue_local_chunks(
        &self,
        task: &str,
        request: &[u8],
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        self.continue_local_chunks_with_context(
            task,
            request,
            linewise_providers::transport::ProviderExecutionContext {
                cancelled: self.context.cancellation.shared_flag(),
                progress: None,
            },
        )
        .await
    }
    async fn send_fresh_local_with_context(
        &self,
        task: &str,
        request: &[u8],
        fresh: &FreshLocalDispatchProof,
        context: linewise_providers::transport::ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderError> {
        if context.cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err(ProviderError::Cancelled);
        }
        self.run(task, request, Some(fresh), context.progress)
    }
    async fn continue_local_chunks_with_context(
        &self,
        task: &str,
        request: &[u8],
        context: linewise_providers::transport::ProviderExecutionContext,
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        if context.cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Some(Err(ProviderError::Cancelled));
        }
        match self.context.chunks.journal_for_task(task) {
            Ok(None) => None,
            Ok(Some(saved)) if saved.manifest.is_some() => {
                let raw = match ChunkManifestResponse::encode(saved.manifest.unwrap()) {
                    Ok(raw) => raw,
                    Err(_) => return Some(Err(Self::ambiguous(task))),
                };
                Some(
                    self.decode_response_for(request, &raw)
                        .map(|_| raw)
                        .map_err(|_| Self::ambiguous(task)),
                )
            }
            Ok(Some(saved)) if saved.plan.request_id != self.context.job.command.request_id => {
                Some(Err(Self::invalid(
                    "ASR partial plan belongs to another job",
                )))
            }
            Ok(Some(_)) => Some(self.run(task, request, None, context.progress)),
            Err(_) => Some(Err(Self::ambiguous(task))),
        }
    }
    fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        // A format marker is authoritative even when invalid: never reinterpret
        // a malformed new envelope through the permissive old decoder.
        let value: serde_json::Value =
            serde_json::from_slice(raw).map_err(|_| "invalid ASR response")?;
        if value.get("format").is_none() {
            return self.legacy.decode_response_for(request, raw);
        }
        decode_saved_manifest(
            ManifestDecodeContext {
                chunks: &self.context.chunks,
                stages: &self.context.stages,
                current_request_id: &self.context.job.command.request_id,
                provider_identity: self.legacy.identity(),
            },
            request,
            raw,
            |plan, _| {
                if plan.model_hash != self.context.model.sha256
                    || plan.engine_recipe_hash != self.context.engine_recipe_hash
                {
                    return Err("ASR manifest runtime changed".into());
                }
                Ok(())
            },
        )
    }
}
