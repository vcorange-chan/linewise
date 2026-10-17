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
    native_stage::{NativeFileRef, NativeStageOperation, NativeStageRequest},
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
/// Decode durable chunk evidence without touching the installed model or its
/// platform bridge. The immutable journal owns the original recipe identity.
pub(crate) fn decode_saved_manifest(
    chunks: &Arc<dyn AsrChunkRepo>,
    request_id: &str,
    request: &[u8],
    raw: &[u8],
) -> Result<Vec<u8>, String> {
    let response: ChunkManifestResponse =
        serde_json::from_slice(raw).map_err(|_| "invalid ASR manifest envelope")?;
    if response.format != ChunkManifestResponse::FORMAT {
        return Err("unknown ASR response format".into());
    }
    let input: LocalAsrRequest =
        serde_json::from_slice(request).map_err(|_| "invalid saved ASR request")?;
    let saved = chunks
        .journal(&response.manifest.plan_id)
        .map_err(|_| "ASR journal unavailable")?
        .ok_or("ASR journal missing")?;
    if input.operation != "transcribe_audio"
        || saved.plan.request_id != request_id
        || saved.plan.source_pcm_hash != input.source_hash
        || saved.plan.language != input.language
    {
        return Err("ASR manifest request changed".into());
    }
    let subtitle = ChunkCoordinator::new(chunks.clone())
        .decode_manifest(&response.manifest)
        .map_err(|_| "ASR manifest or raw chunks invalid")?;
    serde_json::to_vec(&subtitle).map_err(|_| "ASR subtitle encoding failed".into())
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
        request: &[u8],
        request_hash: &str,
    ) -> Result<AsrChunkPlan, ProviderError> {
        let input: LocalAsrRequest = serde_json::from_slice(request)
            .map_err(|_| Self::invalid("invalid local ASR request"))?;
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
            language: input.language,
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
        let plan = self.plan(task, request, request_hash)?;
        if saved.as_ref().is_some_and(|s| s.plan != plan) {
            return Err(Self::invalid("original ASR plan input or recipe changed"));
        }
        if fresh.is_none() && saved.is_none() {
            return Err(Self::ambiguous(task));
        }
        let input: LocalAsrRequest = serde_json::from_slice(request)
            .map_err(|_| Self::invalid("invalid local ASR request"))?;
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
        let port = Arc::new(ChunkStagePort::new(
            self.context.stages.clone(),
            self.context.chunks.clone(),
            self.context.queue.clone(),
            self.context.io.clone(),
            plan.id().map_err(|_| Self::invalid("invalid ASR plan"))?,
        ));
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
        fresh: &FreshLocalDispatchProof,
    ) -> Result<Vec<u8>, ProviderError> {
        self.run(task, request, Some(fresh))
    }
    async fn continue_local_chunks(
        &self,
        task: &str,
        request: &[u8],
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        match self.context.chunks.journal_for_task(task) {
            Ok(None) => None,
            Ok(Some(_)) => Some(self.run(task, request, None)),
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
        let response: ChunkManifestResponse =
            serde_json::from_slice(raw).map_err(|_| "invalid ASR manifest envelope")?;
        if response.format != ChunkManifestResponse::FORMAT {
            return Err("unknown ASR response format".into());
        }
        let input: LocalAsrRequest =
            serde_json::from_slice(request).map_err(|_| "invalid saved ASR request")?;
        let saved = self
            .context
            .chunks
            .journal(&response.manifest.plan_id)
            .map_err(|_| "ASR journal unavailable")?
            .ok_or("ASR journal missing")?;
        if input.operation != "transcribe_audio"
            || saved.plan.request_id != self.context.job.command.request_id
            || saved.plan.source_pcm_hash != input.source_hash
            || saved.plan.language != input.language
            || saved.plan.model_hash != self.context.model.sha256
            || saved.plan.engine_recipe_hash != self.context.engine_recipe_hash
        {
            return Err("ASR manifest request changed".into());
        }
        let subtitle = ChunkCoordinator::new(self.context.chunks.clone())
            .decode_manifest(&response.manifest)
            .map_err(|_| "ASR manifest or raw chunks invalid")?;
        serde_json::to_vec(&subtitle).map_err(|_| "ASR subtitle encoding failed".into())
    }
}
