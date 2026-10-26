//! Shared source → native decode → checkpointed ASR → existing course pipeline.
//! Platform injection supplies synchronous IO, never task/cursor decisions.
use crate::{
    asr_chunk_stage::{ChunkManifestResponse, ChunkSessionIo},
    chunked_asr_provider::{
        decode_saved_manifest, ChunkProviderContext, ChunkedAsrProvider, ManifestDecodeContext,
    },
    native_stage::{NativeCall, NativeOutcome, NativeStageDriver, NativeStagePort},
    speech::AudioFileRequest,
};
use linewise_app::{
    audio_import::LocalAsrRequest, cancellation::CancellationToken, contract::CommandResult, App,
    AppError,
};
use linewise_core::{
    asr_chunks::FreshLocalDispatchProof,
    cachekey::content_hash,
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeProcessDeathProof, NativeStageKey,
        NativeStageOperation, NativeStageRecord, NativeStageRequest, NativeStageState,
        NativeStopProof,
    },
    ports::{AsrChunkRepo, NativeStageRepo, ProcessingQueueRepo},
    processing_queue::ProcessingJob,
};
use linewise_media::{
    checksum::file_sha256, process::ProcessControl, speech::parse_whisper_response,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    NotSentCause, ProviderError,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeAudioConfig {
    pub model_path: PathBuf,
    pub job_root: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline_alignment: Option<crate::native_alignment::NativeCtcConfig>,
}
impl NativeAudioConfig {
    /// CTC selection belongs to course processing, never the ASR cache key.
    pub(crate) fn asr_admission_identity(&self) -> Result<String, String> {
        #[derive(Serialize)]
        struct OriginalConfig<'a> {
            model_path: &'a Path,
            job_root: &'a Path,
        }
        let bytes = serde_json::to_vec(&OriginalConfig {
            model_path: &self.model_path,
            job_root: &self.job_root,
        })
        .map_err(|_| "invalid native speech configuration")?;
        Ok(format!("local-native-whisper-v1:{}", content_hash(&bytes)))
    }
}
pub trait NativeAudioPlatform: Send + Sync {
    /// Release only the matching finished job's idle alignment model resources.
    /// In-flight work and cancellation watchers must have returned first.
    fn release_alignment_models(&self, _job: &ProcessingJob) {}
    /// Complete CTC evidence is an explicit native capability, never a global switch.
    fn supports_alignment_evaluation(&self) -> bool {
        false
    }
    fn supports_alignment_evaluation_policy(
        &self,
        evaluation: linewise_core::native_stage::NativeAlignmentEvaluation,
    ) -> bool {
        matches!(
            evaluation,
            linewise_core::native_stage::NativeAlignmentEvaluation::CompleteWordsV1
        ) && self.supports_alignment_evaluation()
    }
    fn supports_acoustic_boundaries(&self) -> bool {
        false
    }
    /// The Windows CTC host reuses the owned FFmpeg decoder. Android keeps its
    /// existing native Decode stage, including when emulated by host controls.
    fn uses_host_source_decoder(&self) -> bool {
        false
    }
    fn decode_port(&self) -> Result<Arc<dyn NativeStagePort>, String>;
    fn chunk_io(&self) -> Result<Arc<dyn ChunkSessionIo>, String>;
    fn recipe_hash(&self) -> String;
    /// Static ONNX/CTC/resampler recipe; never model loading or JVM access.
    fn alignment_recipe_hash(&self) -> Result<String, String> {
        Err("native alignment is unavailable".into())
    }
    fn alignment_recipe_hash_for(
        &self,
        evaluation: Option<linewise_core::native_stage::NativeAlignmentEvaluation>,
    ) -> Result<String, String> {
        match evaluation {
            Some(
                linewise_core::native_stage::NativeAlignmentEvaluation::SentenceBoundariesV2 {
                    ..
                },
            ) => Err("native sentence boundaries v2 is unavailable".into()),
            _ => self.alignment_recipe_hash(),
        }
    }
    /// This platform executes JNI on the current process's synchronous stack.
    fn processes(&self) -> Result<NativeExecutionProcesses, String>;
    fn prove_old_exit(
        &self,
        key: &NativeStageKey,
        processes: &NativeExecutionProcesses,
    ) -> Option<NativeProcessDeathProof>;
}
/// Declared before the cancellation watcher, so unwind joins that watcher
/// before dropping this scope. Model release never supplies a native exit proof.
pub(crate) struct NativeModelJobScope {
    platform: Option<Arc<dyn NativeAudioPlatform>>,
    job: ProcessingJob,
}
impl NativeModelJobScope {
    pub(crate) fn new(platform: Option<Arc<dyn NativeAudioPlatform>>, job: &ProcessingJob) -> Self {
        Self {
            platform,
            job: job.clone(),
        }
    }
}
impl Drop for NativeModelJobScope {
    fn drop(&mut self) {
        if let Some(platform) = &self.platform {
            platform.release_alignment_models(&self.job);
        }
    }
}

pub(crate) fn file_ref(path: &Path, control: &ProcessControl) -> Result<NativeFileRef, String> {
    let path = path
        .canonicalize()
        .map_err(|_| "native input unavailable")?;
    Ok(NativeFileRef {
        path: path.to_str().ok_or("invalid native input path")?.into(),
        sha256: file_sha256(&path, control).map_err(|_| "native input hash unavailable")?,
        byte_len: std::fs::metadata(path)
            .map_err(|_| "native input unavailable")?
            .len(),
    })
}
struct NativeResponseDecoder {
    identity: String,
}
fn invalid(detail: impl Into<String>) -> ProviderError {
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
fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|p| p.into_inner())
}

/// A saved decode artifact is useful even before JVM registration. Resolve the
/// real IO only at actual execution, retaining pre-execution cancellation.
#[derive(Default)]
struct DecodeState {
    io: Option<Arc<dyn NativeStagePort>>,
    cancelled: Vec<NativeStageKey>,
}
pub(crate) fn deferred_stage_port(
    platform: Arc<dyn NativeAudioPlatform>,
) -> Arc<dyn NativeStagePort> {
    Arc::new(DeferredDecode {
        platform,
        state: Mutex::new(DecodeState::default()),
    })
}
struct DeferredDecode {
    platform: Arc<dyn NativeAudioPlatform>,
    state: Mutex<DecodeState>,
}
impl NativeStagePort for DeferredDecode {
    fn execute(&self, record: &NativeStageRecord) -> NativeCall {
        let mut state = lock(&self.state);
        if state.io.is_none() {
            match self.platform.decode_port() {
                Ok(io) => state.io = Some(io),
                Err(_) => {
                    // No platform execute was entered, hence no native resource
                    // exists for this key. This says nothing about older keys.
                    return NativeCall {
                        artifact: None,
                        outcome: NativeOutcome::Failed,
                        exit: Some(NativeStopProof::after_actual_exit(record.key.clone())),
                    };
                }
            }
        }
        let io = state.io.as_ref().unwrap().clone();
        if state.cancelled.contains(&record.key) {
            io.request_cancel(&record.key);
        }
        drop(state);
        io.execute(record)
    }
    fn request_cancel(&self, key: &NativeStageKey) {
        let mut state = lock(&self.state);
        if !state.cancelled.contains(key) {
            state.cancelled.push(key.clone());
        }
        let io = state.io.clone();
        drop(state);
        if let Some(io) = io {
            io.request_cancel(key);
        }
    }
    fn wait_for_exit(&self, key: &NativeStageKey) -> NativeStopProof {
        let io = lock(&self.state).io.clone();
        if let Some(io) = io {
            return io.wait_for_exit(key);
        }
        // Only execute's explicit no-resource branch can prove that case.
        loop {
            std::thread::park();
        }
    }
    fn release(&self, key: &NativeStageKey) {
        let mut state = lock(&self.state);
        state.cancelled.retain(|k| k != key);
        let io = state.io.clone();
        drop(state);
        if let Some(io) = io {
            io.release(key);
        }
    }
}

/// Model/JVM access belongs to a fresh dispatch or an incomplete chunk plan,
/// never to decoding a response already stored by the shared executor.
struct LazyNativeAsr {
    legacy: Arc<dyn RawProvider>,
    job: ProcessingJob,
    config: NativeAudioConfig,
    platform: Arc<dyn NativeAudioPlatform>,
    recipe: String,
    stages: Arc<dyn NativeStageRepo>,
    chunks: Arc<dyn AsrChunkRepo>,
    queue: Arc<dyn ProcessingQueueRepo>,
    cancellation: CancellationToken,
    broker_session: String,
    ready: Mutex<Option<Arc<ChunkedAsrProvider>>>,
}
impl LazyNativeAsr {
    fn decode_manifest(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        decode_saved_manifest(
            ManifestDecodeContext {
                chunks: &self.chunks,
                stages: &self.stages,
                current_request_id: &self.job.command.request_id,
                provider_identity: self.legacy.identity(),
            },
            request,
            raw,
            |plan, foreign| {
                if !foreign {
                    return Ok(());
                }
                let control = ProcessControl::from_shared_cancel(self.cancellation.shared_flag());
                let model = file_ref(&self.config.model_path, &control)?;
                if plan.model_hash != model.sha256 || plan.engine_recipe_hash != self.recipe {
                    return Err("ASR complete cache model or engine changed".into());
                }
                Ok(())
            },
        )
    }
    fn initialize(&self) -> Result<Arc<ChunkedAsrProvider>, ProviderError> {
        let mut ready = lock(&self.ready);
        if let Some(provider) = ready.as_ref() {
            return Ok(provider.clone());
        }
        if self.cancellation.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        let control = ProcessControl::from_shared_cancel(self.cancellation.shared_flag());
        let model = file_ref(&self.config.model_path, &control).map_err(invalid)?;
        let provider = Arc::new(ChunkedAsrProvider::new(
            self.legacy.clone(),
            ChunkProviderContext {
                job: self.job.clone(),
                stages: self.stages.clone(),
                chunks: self.chunks.clone(),
                queue: self.queue.clone(),
                io: self.platform.chunk_io().map_err(invalid)?,
                model,
                engine_recipe_hash: self.recipe.clone(),
                root: self.config.job_root.join("native"),
                broker_session: self.broker_session.clone(),
                cancellation: self.cancellation.clone(),
            },
        ));
        *ready = Some(provider.clone());
        Ok(provider)
    }
}
#[async_trait::async_trait]
impl RawProvider for LazyNativeAsr {
    fn identity(&self) -> &str {
        self.legacy.identity()
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn preflight_fresh_local(&self, request: &[u8]) -> Result<(), ProviderError> {
        let input: LocalAsrRequest =
            serde_json::from_slice(request).map_err(|_| invalid("invalid ASR input"))?;
        if input.operation != "transcribe_audio" {
            return Err(invalid("invalid ASR operation"));
        }
        linewise_media::wav::inspect(Path::new(&input.audio_path))
            .map_err(|_| invalid("source PCM unavailable"))?;
        self.initialize()?;
        Ok(())
    }
    async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        Err(ambiguous(task))
    }
    async fn send_fresh_local(
        &self,
        task: &str,
        request: &[u8],
        proof: &FreshLocalDispatchProof,
    ) -> Result<Vec<u8>, ProviderError> {
        let provider = lock(&self.ready)
            .clone()
            .ok_or_else(|| invalid("native ASR preflight missing"))?;
        provider.send_fresh_local(task, request, proof).await
    }
    async fn continue_local_chunks(
        &self,
        task: &str,
        request: &[u8],
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        let saved = match self.chunks.journal_for_task(task) {
            Ok(None) => return None,
            Ok(Some(saved)) => saved,
            Err(_) => return Some(Err(ambiguous(task))),
        };
        if let Some(manifest) = saved.manifest {
            // A complete journal is not exit evidence. Cold-start recovery must
            // first reconcile every old execution domain under the worker lock.
            if self
                .stages
                .list_for_job(&self.job.command.request_id)
                .map(|rows| rows.iter().any(|r| r.state != NativeStageState::Stopped))
                .unwrap_or(true)
            {
                return Some(Err(ambiguous(task)));
            }
            let raw = match ChunkManifestResponse::encode(manifest) {
                Ok(raw) => raw,
                Err(_) => return Some(Err(ambiguous(task))),
            };
            return Some(
                self.decode_manifest(request, &raw)
                    .map(|_| raw)
                    .map_err(|_| ambiguous(task)),
            );
        }
        let provider = match self.initialize() {
            Ok(provider) => provider,
            Err(error) => return Some(Err(error)),
        };
        provider.continue_local_chunks(task, request).await
    }
    fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        let value: serde_json::Value =
            serde_json::from_slice(raw).map_err(|_| "invalid ASR response")?;
        if value.get("format").is_some() {
            self.decode_manifest(request, raw)
        } else {
            self.legacy.decode_response_for(request, raw)
        }
    }
}
#[async_trait::async_trait]
impl RawProvider for NativeResponseDecoder {
    fn identity(&self) -> &str {
        &self.identity
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        // A native chunk task must enter through first-dispatch/continuation;
        // there is no whole-inference fallback for a historical Sent task.
        Err(ProviderError::Ambiguous {
            task_ref: task.into(),
        })
    }
    fn decode_response_for(&self, _: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        serde_json::to_vec(
            &parse_whisper_response(raw).map_err(|_| "invalid native speech response")?,
        )
        .map_err(|_| "native transcript encoding failed".into())
    }
}
pub async fn process_source(
    app: &mut App,
    request: AudioFileRequest,
    config: NativeAudioConfig,
    job: &ProcessingJob,
    platform: Arc<dyn NativeAudioPlatform>,
    now: i64,
) -> Result<CommandResult, String> {
    process_source_typed(app, request, config, job, platform, now)
        .await
        .map_err(|e| e.to_string())
}
pub async fn process_source_typed(
    app: &mut App,
    request: AudioFileRequest,
    config: NativeAudioConfig,
    job: &ProcessingJob,
    platform: Arc<dyn NativeAudioPlatform>,
    now: i64,
) -> Result<CommandResult, AppError> {
    process_source_with_provider_typed(app, request, config, job, platform, None, now).await
}
pub(crate) async fn process_source_with_provider_typed(
    app: &mut App,
    request: AudioFileRequest,
    config: NativeAudioConfig,
    job: &ProcessingJob,
    platform: Arc<dyn NativeAudioPlatform>,
    cloud: Option<Arc<dyn RawProvider>>,
    now: i64,
) -> Result<CommandResult, AppError> {
    app.check_cancelled()?;
    let mut accepted = crate::file_commands::accept(
        app,
        &request.idempotency_key,
        (
            linewise_core::processing_queue::ProcessingOperation::AudioSource,
            "process_native_audio_source",
        ),
        &request,
        &config,
        now,
    )
    .map_err(AppError::Invalid)?;
    // A completed command replays before requiring source, model or JNI.
    if let Some(result) = accepted.result.take() {
        return Ok(result);
    }
    let cancellation = app.cancellation_token();
    let control = ProcessControl::from_shared_cancel(cancellation.shared_flag());
    let source = accepted
        .capture("source", Some(&request.pcm_path), None, &control)
        .map_err(AppError::Invalid)?
        .ok_or_else(|| AppError::Invalid("source input missing".into()))?;
    let source = file_ref(&source, &control).map_err(AppError::Invalid)?;
    let root = config.job_root.join("native");
    let broker_session = format!(
        "native-audio-v1:{}",
        content_hash(
            serde_json::to_string(&(&job.command.request_id, &job.worker, job.generation))
                .map_err(|_| AppError::Invalid("native process identity invalid".into()))?
                .as_bytes()
        )
    );
    let stages = app.native_stage_repo();
    let queue = app.processing_queue_repo();
    let decode = NativeStageRequest::new(
        content_hash(b"source-decode-v1"),
        NativeStageOperation::Decode {
            source: source.clone(),
        },
    )
    .map_err(|e| AppError::Invalid(e.into()))?;
    let driver = NativeStageDriver::new(
        stages.clone(),
        queue.clone(),
        Arc::new(DeferredDecode {
            platform: platform.clone(),
            state: Mutex::new(DecodeState::default()),
        }),
        &root,
        broker_session.clone(),
    )
    .map_err(|_| AppError::Invalid("native decoder unavailable".into()))?;
    let decoded = driver
        .run_with_admission(job, decode, cancellation.clone(), |record| {
            let processes = platform
                .processes()
                .map_err(|_| crate::native_stage::NativeDriverError::InvalidRequest)?;
            processes
                .validate()
                .map_err(|_| crate::native_stage::NativeDriverError::InvalidRequest)?;
            stages
                .bind_execution_process(&record.key, record.revision, &processes)
                .map_err(|_| crate::native_stage::NativeDriverError::Storage)?;
            Ok(())
        })
        .map_err(|e| AppError::Invalid(format!("native decode: {e:?}")))?;
    let pcm = decoded
        .record
        .artifact
        .ok_or_else(|| AppError::Invalid("native decode did not produce complete PCM".into()))?
        .file;
    app.check_cancelled()?;
    let media_root = accepted.media_root();
    let source_media = std::path::PathBuf::from(&source.path);
    let semantic_alignment = crate::processing_queue::native_semantic_alignment_config_for_job(job)
        .map_err(AppError::Invalid)?
        .map(|config| {
            crate::native_alignment::semantic_provider(app, job, &config, Some(platform.clone()))
        })
        .transpose()
        .map_err(AppError::Invalid)?;
    let provider: Arc<dyn RawProvider> = if let Some(cloud) = cloud {
        // Cloud speech uses the same system-decoded PCM and durable file
        // envelope, without opening a local model or starting a chunk runtime.
        cloud
    } else {
        let recipe = platform.recipe_hash();
        let identity = format!(
            "android-whisper-chunks-v1:{}",
            content_hash(
                &serde_json::to_vec(&(&config.model_path, &recipe))
                    .map_err(|_| AppError::Invalid("invalid native speech identity".into()))?
            )
        );
        Arc::new(LazyNativeAsr {
            legacy: Arc::new(NativeResponseDecoder { identity }),
            job: job.clone(),
            config,
            platform,
            recipe,
            stages,
            chunks: app.asr_chunk_repo(),
            queue,
            cancellation,
            broker_session,
            ready: Mutex::new(None),
        })
    };
    let _binding = accepted.bind(app).map_err(AppError::Invalid)?;
    if let Some(alignment) = semantic_alignment {
        return crate::native_semantic_audio::complete(
            app,
            request,
            pcm,
            provider,
            job,
            source.sha256,
            media_root,
            source_media,
            now,
            alignment,
        )
        .await;
    }
    crate::speech::process_audio_with_origin_typed(
        app,
        AudioFileRequest {
            pcm_path: pcm.path.into(),
            ..request
        },
        provider,
        now,
        Some(source.sha256),
        media_root,
        source_media,
    )
    .await
}

#[cfg(test)]
mod model_job_scope_tests {
    use super::*;
    use std::sync::Mutex;
    struct Platform(Arc<Mutex<Vec<&'static str>>>);
    impl NativeAudioPlatform for Platform {
        fn release_alignment_models(&self, _job: &ProcessingJob) {
            self.0.lock().unwrap().push("models_released");
        }
        fn decode_port(&self) -> Result<Arc<dyn NativeStagePort>, String> {
            Err("unused".into())
        }
        fn chunk_io(&self) -> Result<Arc<dyn ChunkSessionIo>, String> {
            Err("unused".into())
        }
        fn recipe_hash(&self) -> String {
            "unused".into()
        }
        fn processes(&self) -> Result<NativeExecutionProcesses, String> {
            Err("unused".into())
        }
        fn prove_old_exit(
            &self,
            _: &NativeStageKey,
            _: &NativeExecutionProcesses,
        ) -> Option<NativeProcessDeathProof> {
            None
        }
    }
    fn job() -> ProcessingJob {
        serde_json::from_value(serde_json::json!({
            "command":{"request_id":"019a0000-0000-7000-8000-000000001841",
                "operation":"prepare","payload":[123,125],"payload_hash":content_hash(b"{}"),
                "service_identity":"test","file_envelope":null,"created_at_ms":0},
            "enqueue_seq":1,"state":"active","stage":null,"revision":1,"generation":1,
            "worker":{"owner_id":"test","term":1},"cancel_requested":false,
            "result":null,"failure":null
        }))
        .unwrap()
    }
    struct Watcher(Arc<Mutex<Vec<&'static str>>>);
    impl Drop for Watcher {
        fn drop(&mut self) {
            self.0.lock().unwrap().push("watcher_exited");
        }
    }
    #[test]
    fn normal_error_and_unwind_release_models_after_the_later_watcher() {
        for mode in 0..3 {
            let events = Arc::new(Mutex::new(Vec::new()));
            let platform: Arc<dyn NativeAudioPlatform> = Arc::new(Platform(events.clone()));
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let models = NativeModelJobScope::new(Some(platform), &job());
                let watcher = Watcher(events.clone());
                if mode == 2 {
                    panic!("controlled command unwind");
                }
                let command_result: Result<(), &str> = if mode == 0 {
                    Ok(())
                } else {
                    Err("controlled command error")
                };
                drop(watcher);
                drop(models);
                command_result
            }));
            assert_eq!(
                *events.lock().unwrap(),
                ["watcher_exited", "models_released"]
            );
            match mode {
                0 => assert_eq!(result.unwrap(), Ok(())),
                1 => assert_eq!(result.unwrap(), Err("controlled command error")),
                _ => assert!(result.is_err()),
            }
        }
        // Platforms without native alignment retain the default no-op behavior.
        drop(NativeModelJobScope::new(None, &job()));
    }
}
