//! Lazy Windows wiring: construction and saved-response decoding never probe.
#![cfg(all(windows, feature = "factory-media"))]
use crate::{
    asr_chunk_stage::ChunkManifestResponse,
    asr_chunks::ChunkCoordinator,
    chunked_asr_provider::{ChunkProviderContext, ChunkedAsrProvider},
    speech::{whisper_provider_with_cancel, WhisperConfig},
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
    process::ProcessControl,
    wav,
    whisper_session::{publish_new, WhisperChunkConfig, WhisperPythonPackages},
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    NotSentCause, ProviderError,
};
use linewise_windows_process::{OwnedJobChild, SpawnSpec};
use serde::Deserialize;
use std::{
    io::Read,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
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
fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|p| p.into_inner())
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
        let preflight_started = Instant::now();
        let cli = self
            .config
            .executable
            .canonicalize()
            .map_err(|_| invalid("configured Whisper CLI unavailable"))?;
        let directory = cli
            .parent()
            .ok_or_else(|| invalid("Whisper CLI directory unavailable"))?;
        let candidates = [
            directory.join("python.exe"),
            directory.parent().unwrap_or(directory).join("python.exe"),
        ];
        let python = candidates
            .into_iter()
            .find(|p| p.is_file())
            .ok_or_else(|| invalid("Python must be installed beside configured Whisper CLI"))?
            .canonicalize()
            .map_err(|_| invalid("configured Python unavailable"))?;
        let versions = probe_python(&python, &self.cancellation)?;
        let model = self
            .config
            .model_dir
            .join(format!("{}.pt", self.config.model))
            .canonicalize()
            .map_err(|_| invalid("installed local .pt model unavailable"))?;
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
        let config = WhisperChunkConfig {
            python_executable: python.clone(),
            model_path: model,
            threads: 1,
            packages: WhisperPythonPackages {
                whisper: versions.whisper.clone(),
                torch: versions.torch.clone(),
                numpy: versions.numpy.clone(),
            },
            python_version: versions.python_version.clone(),
            python_machine: versions.machine.clone(),
        };
        let io = Arc::new(WindowsChunkSessionIo::new(config));
        let recipe = io.recipe_hash();
        std::fs::create_dir_all(&self.config.job_root)
            .map_err(|_| invalid("local ASR directory unavailable"))?;
        let root = self
            .config
            .job_root
            .canonicalize()
            .map_err(|_| invalid("local ASR directory unavailable"))?;
        let evidence=serde_json::to_vec(&serde_json::json!({"format":"windows-asr-recipe-v1","engine_recipe_hash":recipe,
            "python_executable":python,"python_version":versions.python_version,"machine":versions.machine,
            "packages":{"whisper":versions.whisper,"torch":versions.torch,"numpy":versions.numpy},"model":model_ref,"threads":1,
            "preflight_elapsed_ms":preflight_started.elapsed().as_millis()}))
            .map_err(|_|invalid("cannot encode ASR recipe"))?;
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
        let response: ChunkManifestResponse =
            serde_json::from_slice(raw).map_err(|_| "invalid ASR manifest")?;
        if response.format != ChunkManifestResponse::FORMAT {
            return Err("unknown ASR response format".into());
        }
        let input = self
            .input(request)
            .map_err(|_| "invalid saved ASR request")?;
        let saved = self
            .chunks
            .journal(&response.manifest.plan_id)
            .map_err(|_| "ASR journal unavailable")?
            .ok_or("ASR journal missing")?;
        if saved.plan.request_id != self.job.command.request_id
            || saved.plan.source_pcm_hash != input.source_hash
            || saved.plan.language != input.language
        {
            return Err("ASR manifest request changed".into());
        }
        let subtitle = ChunkCoordinator::new(self.chunks.clone())
            .decode_manifest(&response.manifest)
            .map_err(|_| "ASR manifest or raw invalid")?;
        serde_json::to_vec(&subtitle).map_err(|_| "cannot encode ASR subtitle".into())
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
        proof: &FreshLocalDispatchProof,
    ) -> Result<Vec<u8>, ProviderError> {
        let provider = lock(&self.ready)
            .clone()
            .ok_or_else(|| invalid("local ASR preflight was not completed"))?;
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
        provider.continue_local_chunks(task, request).await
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PythonVersions {
    python_version: String,
    machine: String,
    whisper: String,
    torch: String,
    numpy: String,
}
fn probe_python(path: &Path, cancel: &CancellationToken) -> Result<PythonVersions, ProviderError> {
    const CODE:&str="import json,platform;from importlib.metadata import version;print(json.dumps(dict(python_version=platform.python_version(),machine=platform.machine(),whisper=version('openai-whisper'),torch=version('torch'),numpy=version('numpy'))))";
    let mut spec = SpawnSpec::new(path.into());
    spec.args(["-I", "-c", CODE]).single_process_job();
    let mut child = match OwnedJobChild::spawn_suspended_tracked(&spec) {
        Ok(child) => child,
        Err(failure) => {
            let (_, child) = failure.into_parts();
            if let Some(mut child) = child {
                drain(&mut child);
            }
            return Err(invalid("Python metadata probe could not start"));
        }
    };
    child.take_stdin();
    let output = match child.take_stdout() {
        Some(output) => output,
        None => {
            drain(&mut child);
            return Err(invalid("Python metadata pipe unavailable"));
        }
    };
    let reader = std::thread::Builder::new()
        .name("python-metadata".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            output.take(8193).read_to_end(&mut bytes).map(|_| bytes)
        });
    let reader = match reader {
        Ok(reader) => reader,
        Err(_) => {
            drain(&mut child);
            return Err(invalid("Python metadata reader unavailable"));
        }
    };
    let started = Instant::now();
    let resumed = child.resume().is_ok();
    let mut code = None;
    if resumed {
        loop {
            if cancel.is_cancelled() || started.elapsed() > Duration::from_secs(15) {
                break;
            }
            match child.try_wait() {
                Ok(Some(exit)) => {
                    code = Some(exit);
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
    }
    drain(&mut child);
    let bytes = reader
        .join()
        .ok()
        .and_then(Result::ok)
        .ok_or_else(|| invalid("Python metadata response unavailable"))?;
    if cancel.is_cancelled() {
        return Err(ProviderError::Cancelled);
    }
    if code != Some(0) || bytes.len() > 8192 {
        return Err(invalid("Python metadata probe failed"));
    }
    let result: PythonVersions =
        serde_json::from_slice(&bytes).map_err(|_| invalid("invalid Python metadata"))?;
    if [
        &result.python_version,
        &result.machine,
        &result.whisper,
        &result.torch,
        &result.numpy,
    ]
    .into_iter()
    .any(|s| s.is_empty() || s.len() > 128 || s.chars().any(char::is_control))
    {
        return Err(invalid("invalid Python package identity"));
    }
    Ok(result)
}
fn drain(child: &mut OwnedJobChild) {
    while child.terminate_and_wait().is_err() {
        std::thread::sleep(Duration::from_millis(20));
    }
}
