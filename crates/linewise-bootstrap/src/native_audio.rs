//! Shared source → native decode → checkpointed ASR → existing course pipeline.
//! Platform injection supplies synchronous IO, never task/cursor decisions.
use crate::{
    asr_chunk_stage::ChunkSessionIo,
    chunked_asr_provider::{ChunkProviderContext, ChunkedAsrProvider},
    native_stage::{NativeStageDriver, NativeStagePort},
    speech::AudioFileRequest,
};
use linewise_app::{contract::CommandResult, App};
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeProcessDeathProof, NativeStageKey,
        NativeStageOperation, NativeStageRequest,
    },
    processing_queue::ProcessingJob,
};
use linewise_media::{
    checksum::file_sha256, process::ProcessControl, speech::parse_whisper_response,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeAudioConfig {
    pub model_path: PathBuf,
    pub job_root: PathBuf,
}
pub trait NativeAudioPlatform: Send + Sync {
    fn decode_port(&self) -> Result<Arc<dyn NativeStagePort>, String>;
    fn chunk_io(&self) -> Result<Arc<dyn ChunkSessionIo>, String>;
    fn recipe_hash(&self) -> String;
    /// This platform executes JNI on the current process's synchronous stack.
    fn processes(&self) -> Result<NativeExecutionProcesses, String>;
    fn prove_old_exit(
        &self,
        key: &NativeStageKey,
        processes: &NativeExecutionProcesses,
    ) -> Option<NativeProcessDeathProof>;
}
fn file_ref(path: &Path, control: &ProcessControl) -> Result<NativeFileRef, String> {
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
    app.check_cancelled().map_err(|e| e.to_string())?;
    let mut accepted = crate::file_commands::accept(
        app,
        &request.idempotency_key,
        "process_native_audio_source",
        &request,
        &config,
        now,
    )?;
    // A completed command replays before requiring source, model or JNI.
    if let Some(result) = accepted.result.take() {
        return Ok(result);
    }
    let cancellation = app.cancellation_token();
    let control = ProcessControl::from_shared_cancel(cancellation.shared_flag());
    let source = accepted
        .capture("source", Some(&request.pcm_path), None, &control)?
        .ok_or("source input missing")?;
    let source = file_ref(&source, &control)?;
    let root = config.job_root.join("native");
    let processes = platform.processes()?;
    processes.validate().map_err(str::to_owned)?;
    let broker_session = format!(
        "native-audio-v1:{}",
        serde_json::to_string(&processes.coordinator)
            .map_err(|_| "native process identity invalid")?
    );
    let stages = app.native_stage_repo();
    let queue = app.processing_queue_repo();
    let decode = NativeStageRequest::new(
        content_hash(b"source-decode-v1"),
        NativeStageOperation::Decode {
            source: source.clone(),
        },
    )
    .map_err(str::to_owned)?;
    let driver = NativeStageDriver::new(
        stages.clone(),
        queue.clone(),
        platform.decode_port()?,
        &root,
        broker_session.clone(),
    )
    .map_err(|_| "native decoder unavailable")?;
    let decoded = driver
        .run_with_admission(job, decode, cancellation.clone(), |record| {
            stages
                .bind_execution_process(&record.key, record.revision, &processes)
                .map_err(|_| crate::native_stage::NativeDriverError::Storage)?;
            Ok(())
        })
        .map_err(|e| format!("native decode: {e:?}"))?;
    let pcm = decoded
        .record
        .artifact
        .ok_or("native decode did not produce complete PCM")?
        .file;
    app.check_cancelled().map_err(|e| e.to_string())?;
    let model = file_ref(&config.model_path, &control)?;
    let recipe = platform.recipe_hash();
    let identity = format!(
        "android-whisper-chunks-v1:{}",
        content_hash(
            &serde_json::to_vec(&(&config.model_path, &recipe))
                .map_err(|_| "invalid native speech identity")?
        )
    );
    let provider = Arc::new(ChunkedAsrProvider::new(
        Arc::new(NativeResponseDecoder { identity }),
        ChunkProviderContext {
            job: job.clone(),
            stages,
            chunks: app.asr_chunk_repo(),
            queue,
            io: platform.chunk_io()?,
            model,
            engine_recipe_hash: recipe,
            root,
            broker_session,
            cancellation,
        },
    ));
    let _binding = accepted.bind(app)?;
    crate::speech::process_audio_with_origin(
        app,
        AudioFileRequest {
            pcm_path: pcm.path.into(),
            ..request
        },
        provider,
        now,
        Some(source.sha256),
    )
    .await
}
