//! Lazy Windows wiring: construction and saved-response decoding never probe.
#![cfg(all(windows, feature = "factory-media"))]
use crate::{
    asr_chunk_stage::ChunkManifestResponse,
    chunked_asr_provider::{
        decode_saved_manifest, ChunkProviderContext, ChunkedAsrProvider, ManifestDecodeContext,
    },
    speech::{whisper_provider_with_cancel, WhisperConfig, WhisperRuntime},
    windows_chunk_session::WindowsChunkSessionIo,
};
use async_trait::async_trait;
use linewise_app::{audio_import::LocalAsrRequest, cancellation::CancellationToken, App};
use linewise_core::{
    asr_chunks::FreshLocalDispatchProof,
    cachekey::content_hash,
    native_stage::NativeFileRef,
    ports::{AsrChunkRepo, NativeStageRepo, ProcessingQueueRepo},
    processing_queue::ProcessingJob,
};
use linewise_media::{
    checksum::file_sha256,
    process::{capture, ProcessControl},
    wav,
    whisper_session::{publish_new, WhisperChunkConfig},
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    NotSentCause, ProviderError,
};
use std::{
    os::windows::process::CommandExt,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

pub fn provider(
    app: &App,
    job: &ProcessingJob,
    config: &WhisperConfig,
) -> Result<Arc<dyn RawProvider>, String> {
    let cancellation = app.cancellation_token();
    let legacy = whisper_provider_with_cancel(config.clone(), cancellation.clone())?;
    Ok(Arc::new(LazyProvider {
        legacy,
        config: config.clone(),
        job: job.clone(),
        cancellation,
        stages: app.native_stage_repo(),
        chunks: app.asr_chunk_repo(),
        queue: app.processing_queue_repo(),
        ready: Mutex::new(None),
        replay_only: std::env::var_os("LINEWISE_ASR_REPLAY_ONLY").is_some_and(|v| v == "1"),
    }))
}
struct LazyProvider {
    legacy: Arc<dyn RawProvider>,
    config: WhisperConfig,
    job: ProcessingJob,
    cancellation: CancellationToken,
    stages: Arc<dyn NativeStageRepo>,
    chunks: Arc<dyn AsrChunkRepo>,
    queue: Arc<dyn ProcessingQueueRepo>,
    ready: Mutex<Option<Arc<ChunkedAsrProvider>>>,
    replay_only: bool,
}
fn invalid(detail: &'static str) -> ProviderError {
    ProviderError::NotSent {
        cause: NotSentCause::InvalidInput {
            detail: detail.into(),
        },
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CudaCapability {
    version: u32,
    backend: String,
    policy: String,
    available: bool,
    code: serde_json::Value,
}
fn verify_cuda_capability(raw: &[u8]) -> Result<(), ProviderError> {
    // The probe is a single bounded capability receipt, never model output.
    let malformed = || invalid("native.cuda_probe_response_invalid");
    let line = raw.strip_suffix(b"\n").ok_or_else(malformed)?;
    if line.contains(&b'\n') || line.contains(&b'\r') {
        return Err(malformed());
    }
    let reply: CudaCapability = serde_json::from_slice(line).map_err(|_| malformed())?;
    if reply.version != 1 || reply.backend != "cuda" || reply.policy != "cuda-required-v1" {
        return Err(invalid("native.cuda_worker_unsupported"));
    }
    if !reply.available {
        return Err(invalid("native.cuda_unavailable"));
    }
    if !reply.code.is_null() {
        return Err(invalid("native.cuda_probe_failed"));
    }
    Ok(())
}
fn probe_cuda_command(
    command: &mut Command,
    control: &ProcessControl,
) -> Result<(), ProviderError> {
    let mut bounded = control.clone();
    bounded.timeout = control.timeout.min(Duration::from_secs(15));
    // capture owns kill/wait and joins its bounded output reader before returning.
    let raw = capture(command.creation_flags(0x0800_0000), &bounded, 512).map_err(|error| {
        use linewise_media::MediaError;
        match error {
            MediaError::Cancelled => ProviderError::Cancelled,
            MediaError::Timeout => invalid("native.cuda_probe_timeout"),
            MediaError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => {
                invalid("native.cuda_worker_unavailable")
            }
            MediaError::Io(_) => invalid("native.cuda_probe_io_failed"),
            MediaError::RuntimeFailed(Some(2)) => invalid("native.cuda_worker_unsupported"),
            MediaError::RuntimeFailed(Some(3)) => invalid("native.cuda_unavailable"),
            MediaError::RuntimeFailed(_) => invalid("native.cuda_probe_failed"),
            MediaError::Invalid(_) | MediaError::Json(_) => {
                invalid("native.cuda_probe_response_invalid")
            }
        }
    })?;
    verify_cuda_capability(&raw)
}
fn require_cuda_worker(worker: &Path, control: &ProcessControl) -> Result<(), ProviderError> {
    probe_cuda_command(Command::new(worker).arg("--probe-gpu"), control)
}
fn require_cuda_runtime(runtime: Option<WhisperRuntime>) -> Result<(), ProviderError> {
    if !crate::speech::AudioTextPolicy::resolve(runtime).requires_local_asr() {
        return Err(invalid(
            "local offline ASR requires the CUDA runtime and a supported GPU; select the GPU offline engine or use a cloud service",
        ));
    }
    Ok(())
}
fn require_fresh_asr_allowed(replay_only: bool) -> Result<(), ProviderError> {
    if replay_only {
        return Err(invalid("native.asr_cache_miss_replay_only"));
    }
    Ok(())
}
fn ambiguous(task: &str) -> ProviderError {
    ProviderError::Ambiguous {
        task_ref: task.into(),
    }
}
fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|p| p.into_inner())
}
fn recipe_evidence(
    runtime: Option<WhisperRuntime>,
    recipe: &str,
    worker_hash: &str,
    model: &NativeFileRef,
) -> serde_json::Value {
    // The original offline selector keeps its exact existing receipt fields.
    let mut evidence = serde_json::json!({"format":"windows-asr-recipe-v2","engine_recipe_hash":recipe,
        "runtime":"whisper_cpp_cuda_offline_v1","worker_sha256":worker_hash,"model":model,"threads":1,
        "device":"cuda","backend_policy":"cuda-required-v1",
        "sentence_recipe":linewise_core::offline_sentences::ENGLISH_OFFLINE_SENTENCE_RECIPE});
    if runtime == Some(WhisperRuntime::WhisperCppCudaV1) {
        evidence["runtime"] = serde_json::json!("whisper_cpp_cuda_v1");
        evidence.as_object_mut().unwrap().remove("sentence_recipe");
    }
    evidence
}
impl LazyProvider {
    fn initialize(&self) -> Result<Arc<ChunkedAsrProvider>, ProviderError> {
        let mut ready = lock(&self.ready);
        if let Some(provider) = ready.as_ref() {
            return Ok(provider.clone());
        }
        if self.cancellation.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        // A developer's explicit replay-only run must never start a model,
        // probe the GPU, or resume an incomplete inference domain.
        require_fresh_asr_allowed(self.replay_only)?;
        require_cuda_runtime(self.config.runtime)?;
        let worker = self
            .config
            .executable
            .canonicalize()
            .map_err(|_| invalid("bundled native Whisper worker unavailable"))?;
        let model = self
            .config
            .model_dir
            .join(&self.config.model)
            .canonicalize()
            .map_err(|_| invalid("installed GGML Whisper model unavailable"))?;
        linewise_media::whisper_model::inspect_header(&model)
            .map_err(|_| invalid("invalid GGML Whisper model"))?;
        let control = ProcessControl::from_shared_cancel(self.cancellation.shared_flag());
        let model_ref = NativeFileRef {
            path: model
                .to_str()
                .ok_or_else(|| invalid("invalid model path"))?
                .into(),
            sha256: file_sha256(&model, &control).map_err(|_| {
                if self.cancellation.is_cancelled() {
                    ProviderError::Cancelled
                } else {
                    invalid("installed model cannot be hashed")
                }
            })?,
            byte_len: std::fs::metadata(&model)
                .map_err(|_| invalid("installed model unavailable"))?
                .len(),
        };
        let worker_hash = file_sha256(&worker, &control)
            .map_err(|_| invalid("native worker cannot be hashed"))?;
        // Reject an old CPU-only worker before any model session can start.
        require_cuda_worker(&worker, &control)?;
        let config = WhisperChunkConfig {
            worker_executable: worker.clone(),
            worker_sha256: worker_hash.clone(),
            model_path: model,
            threads: 1,
        };
        let io = Arc::new(WindowsChunkSessionIo::cuda_required(config));
        let recipe = io.recipe_hash();
        std::fs::create_dir_all(&self.config.job_root)
            .map_err(|_| invalid("local ASR directory unavailable"))?;
        let root = self
            .config
            .job_root
            .canonicalize()
            .map_err(|_| invalid("local ASR directory unavailable"))?;
        let evidence = serde_json::to_vec(&recipe_evidence(
            self.config.runtime,
            &recipe,
            &worker_hash,
            &model_ref,
        ))
        .map_err(|_| invalid("cannot encode ASR recipe"))?;
        let receipt = root.join(format!("recipe-{}.json", content_hash(&evidence)));
        if publish_new(&receipt, &evidence).is_err()
            && std::fs::read(&receipt).ok().as_deref() != Some(evidence.as_slice())
        {
            return Err(invalid("local ASR recipe cannot be preserved"));
        }
        let context = ChunkProviderContext {
            job: self.job.clone(),
            stages: self.stages.clone(),
            chunks: self.chunks.clone(),
            queue: self.queue.clone(),
            io,
            model: model_ref,
            engine_recipe_hash: recipe,
            root,
            broker_session: format!(
                "windows-whisper:{}",
                content_hash(
                    serde_json::to_string(&(
                        &self.job.command.request_id,
                        &self.job.worker,
                        self.job.generation
                    ))
                    .map_err(|_| invalid("invalid queue execution"))?
                    .as_bytes()
                )
            ),
            cancellation: self.cancellation.clone(),
        };
        let provider = Arc::new(ChunkedAsrProvider::new(self.legacy.clone(), context));
        *ready = Some(provider.clone());
        Ok(provider)
    }
    fn input(&self, request: &[u8]) -> Result<LocalAsrRequest, ProviderError> {
        let input: LocalAsrRequest =
            serde_json::from_slice(request).map_err(|_| invalid("invalid local ASR request"))?;
        if input.operation != "transcribe_audio" {
            return Err(invalid("unsupported local ASR operation"));
        }
        Ok(input)
    }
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
                // New outer work must select the same actual model/engine.
                // Hashing does not probe a GPU, initialize a model or dispatch.
                let control = ProcessControl::from_shared_cancel(self.cancellation.shared_flag());
                let model_path = self.config.model_dir.join(&self.config.model);
                let model_hash = file_sha256(&model_path, &control)
                    .map_err(|_| "ASR selected model unavailable")?;
                let worker_hash = file_sha256(&self.config.executable, &control)
                    .map_err(|_| "ASR selected worker unavailable")?;
                let io = WindowsChunkSessionIo::cuda_required(WhisperChunkConfig {
                    worker_executable: self.config.executable.clone(),
                    worker_sha256: worker_hash,
                    model_path,
                    threads: 1,
                });
                if plan.model_hash != model_hash || plan.engine_recipe_hash != io.recipe_hash() {
                    return Err("ASR complete cache model or engine changed".into());
                }
                Ok(())
            },
        )
    }
}
#[async_trait]
impl RawProvider for LazyProvider {
    fn identity(&self) -> &str {
        self.legacy.identity()
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn preflight_fresh_local(&self, request: &[u8]) -> Result<(), ProviderError> {
        let input = self.input(request)?;
        let path = Path::new(&input.audio_path);
        // Content identity is verified at the sealed input/shared execution
        // boundary. Environment preflight reads only headers, never all PCM.
        let info = wav::inspect(path).map_err(|_| invalid("source PCM unavailable"))?;
        if !(8_000..=384_000).contains(&info.sample_rate_hz)
            || info.frames == 0
            || info.frames > u64::from(info.sample_rate_hz) * 14_400
        {
            return Err(invalid("source PCM format or duration invalid"));
        }
        self.initialize()?;
        Ok(())
    }
    async fn send(&self, task: &str, _request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        Err(ambiguous(task))
    }
    async fn send_fresh_local(
        &self,
        task: &str,
        request: &[u8],
        proof: &linewise_core::asr_chunks::FreshLocalDispatchProof,
    ) -> Result<Vec<u8>, ProviderError> {
        self.send_fresh_local_with_context(
            task,
            request,
            proof,
            linewise_providers::transport::ProviderExecutionContext {
                cancelled: self.cancellation.shared_flag(),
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
                cancelled: self.cancellation.shared_flag(),
                progress: None,
            },
        )
        .await
    }
    async fn send_fresh_local_with_context(
        &self,
        task: &str,
        request: &[u8],
        proof: &FreshLocalDispatchProof,
        context: linewise_providers::transport::ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderError> {
        let provider = lock(&self.ready)
            .clone()
            .ok_or_else(|| invalid("local ASR preflight was not completed"))?;
        provider
            .send_fresh_local_with_context(task, request, proof, context)
            .await
    }
    async fn continue_local_chunks_with_context(
        &self,
        task: &str,
        request: &[u8],
        context: linewise_providers::transport::ProviderExecutionContext,
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        let saved = match self.chunks.journal_for_task(task) {
            Ok(None) => return None,
            Ok(Some(saved)) => saved,
            Err(_) => return Some(Err(ambiguous(task))),
        };
        if let Some(manifest) = saved.manifest {
            // A durable prefix does not prove that an old model domain stopped.
            // Recovery must reconcile its real process death before producing a
            // parent response; semantic decode itself remains read-only.
            if self
                .stages
                .list_for_job(&self.job.command.request_id)
                .map(|rows| {
                    rows.iter()
                        .any(|r| r.state != linewise_core::native_stage::NativeStageState::Stopped)
                })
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
        provider
            .continue_local_chunks_with_context(task, request, context)
            .await
    }
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        self.legacy.decode_response(raw)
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

#[cfg(test)]
mod cuda_runtime_tests {
    use super::*;

    #[test]
    fn replay_only_refuses_new_inference_without_inspecting_any_runtime() {
        assert!(matches!(
            require_fresh_asr_allowed(true),
            Err(ProviderError::NotSent { .. })
        ));
        assert!(require_fresh_asr_allowed(false).is_ok());
    }

    #[test]
    fn configured_text_receipt_keeps_cuda_backend_and_does_not_claim_local_sentence_policy() {
        let model = NativeFileRef {
            path: "models/small.bin".into(),
            sha256: content_hash(b"model"),
            byte_len: 5,
        };
        let old = recipe_evidence(
            Some(WhisperRuntime::WhisperCppCudaOfflineV1),
            "actual-cuda-backend-recipe",
            "worker-hash",
            &model,
        );
        let expected = serde_json::json!({
            "format":"windows-asr-recipe-v2",
            "engine_recipe_hash":"actual-cuda-backend-recipe",
            "runtime":"whisper_cpp_cuda_offline_v1",
            "worker_sha256":"worker-hash","model":model,"threads":1,
            "device":"cuda","backend_policy":"cuda-required-v1",
            "sentence_recipe":"english-offline-sentences-v1",
        });
        assert_eq!(
            serde_json::to_vec(&old).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
        let new = recipe_evidence(
            Some(WhisperRuntime::WhisperCppCudaV1),
            "actual-cuda-backend-recipe",
            "worker-hash",
            &model,
        );
        assert_eq!(new["engine_recipe_hash"], old["engine_recipe_hash"]);
        assert_eq!(new["device"], "cuda");
        assert_eq!(new["backend_policy"], "cuda-required-v1");
        assert_eq!(new["runtime"], "whisper_cpp_cuda_v1");
        assert!(new.get("sentence_recipe").is_none());
    }

    fn reason(error: ProviderError) -> String {
        match error {
            ProviderError::NotSent {
                cause: NotSentCause::InvalidInput { detail },
            } => detail,
            other => panic!("expected NotSent invalid input, got {other:?}"),
        }
    }

    #[test]
    fn cuda_runtime_capability_requires_explicit_gpu_and_policy() {
        let valid = br#"{"version":1,"backend":"cuda","policy":"cuda-required-v1","available":true,"code":null}"#;
        let raw = [valid.as_slice(), b"\n"].concat();
        assert!(verify_cuda_capability(&raw).is_ok());
        for changed in [
            Vec::new(),
            b"{}\n".to_vec(),
            valid.to_vec(),
            [raw.as_slice(), b"{}\n"].concat(),
            [valid.as_slice(), b"\r\n"].concat(),
        ] {
            assert_eq!(
                reason(verify_cuda_capability(&changed).unwrap_err()),
                "native.cuda_probe_response_invalid"
            );
        }
        let original: serde_json::Value = serde_json::from_slice(valid).unwrap();
        for (field, wrong, expected) in [
            (
                "version",
                serde_json::json!(2),
                "native.cuda_worker_unsupported",
            ),
            (
                "backend",
                serde_json::json!("cpu"),
                "native.cuda_worker_unsupported",
            ),
            (
                "policy",
                serde_json::json!("cpu-allowed"),
                "native.cuda_worker_unsupported",
            ),
            (
                "available",
                serde_json::json!(false),
                "native.cuda_unavailable",
            ),
            (
                "code",
                serde_json::json!("native.cuda_unavailable"),
                "native.cuda_probe_failed",
            ),
        ] {
            let mut value = original.clone();
            value[field] = wrong;
            let bytes = [serde_json::to_vec(&value).unwrap(), vec![b'\n']].concat();
            assert_eq!(
                reason(verify_cuda_capability(&bytes).unwrap_err()),
                expected
            );
        }
        let mut missing_code = original;
        missing_code.as_object_mut().unwrap().remove("code");
        let bytes = [serde_json::to_vec(&missing_code).unwrap(), vec![b'\n']].concat();
        assert_eq!(
            reason(verify_cuda_capability(&bytes).unwrap_err()),
            "native.cuda_probe_response_invalid"
        );
    }

    #[test]
    fn cuda_runtime_probe_respects_cancellation_and_missing_worker() {
        let control = ProcessControl::default();
        assert_eq!(
            reason(
                require_cuda_worker(Path::new("Z:/nonexistent-worker.exe"), &control).unwrap_err()
            ),
            "native.cuda_worker_unavailable"
        );
        control.cancel();
        assert!(matches!(
            require_cuda_worker(Path::new("Z:/nonexistent-worker.exe"), &control),
            Err(ProviderError::Cancelled)
        ));
    }

    #[test]
    #[ignore = "requires explicit LINEWISE_CUDA_PROBE_WORKER; GPU capability only, no model"]
    fn cuda_runtime_actual_worker_probe_without_loading_model() {
        let worker =
            std::env::var_os("LINEWISE_CUDA_PROBE_WORKER").expect("explicit CUDA worker required");
        require_cuda_worker(Path::new(&worker), &ProcessControl::default()).unwrap();
    }
    #[test]
    fn cuda_runtime_gate_rejects_legacy_fresh_execution() {
        for runtime in [None, Some(WhisperRuntime::WhisperCppV1)] {
            assert!(matches!(
                require_cuda_runtime(runtime),
                Err(ProviderError::NotSent { .. })
            ));
        }
        assert!(require_cuda_runtime(Some(WhisperRuntime::WhisperCppCudaOfflineV1)).is_ok());
        assert!(require_cuda_runtime(Some(WhisperRuntime::WhisperCppCudaV1)).is_ok());
    }
}
