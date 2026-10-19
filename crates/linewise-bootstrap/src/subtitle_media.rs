//! Timed subtitles and a selected media file are one durable queue command.
//! Reuses subtitle processing, owned-file capture, native decode and the normal
//! media completion tail; no ASR, model loading or second queue is introduced.
use crate::{native_audio::NativeAudioPlatform, speech::SourceDecodeConfig};
use linewise_app::{
    contract::{CommandResult, ProcessSubtitleRequest},
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash,
    processing_queue::{ProcessingJob, ProcessingOperation},
    SubtitleFormat,
};
use linewise_media::{process::ProcessControl, wav};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubtitleMediaConfig {
    pub source_path: PathBuf,
    pub job_root: PathBuf,
    pub decode: Option<SourceDecodeConfig>,
}

pub(crate) async fn import(
    app: &mut App,
    mut request: ProcessSubtitleRequest,
    config: SubtitleMediaConfig,
    job: &ProcessingJob,
    platform: Option<Arc<dyn NativeAudioPlatform>>,
    native: bool,
    now: i64,
) -> Result<CommandResult, AppError> {
    if request.format == SubtitleFormat::Txt
        || config.source_path.as_os_str().is_empty()
        || config.job_root.as_os_str().is_empty()
        || native && config.decode.is_some()
    {
        return Err(AppError::Invalid(
            "invalid timed subtitle media configuration".into(),
        ));
    }
    app.check_cancelled()?;
    let mut accepted = crate::file_commands::accept(
        app,
        &request.idempotency_key,
        (
            ProcessingOperation::Subtitle,
            if native {
                "process_native_subtitle_media"
            } else {
                "process_subtitle_media"
            },
        ),
        &request,
        &config,
        now,
    )
    .map_err(AppError::Invalid)?;
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    let source = accepted
        .capture("source", Some(&config.source_path), None, &control)
        .map_err(AppError::Invalid)?
        .ok_or_else(|| AppError::Invalid("subtitle media source missing".into()))?;
    let pcm = if wav::inspect(&source).is_ok() {
        source.clone()
    } else if native {
        let platform =
            platform.ok_or_else(|| AppError::Invalid("native decoder unavailable".into()))?;
        decode_native(app, job, &source, &config.job_root, platform)?
    } else {
        let decode = config
            .decode
            .as_ref()
            .ok_or_else(|| AppError::Invalid("media decoder is not configured".into()))?;
        crate::speech::prepare_source(&source, decode, &control)
            .map_err(AppError::Invalid)?
            .path
    };
    if request.format == SubtitleFormat::Lrc && request.media_duration_ms.is_none() {
        request.media_duration_ms = Some(
            wav::inspect(&pcm)
                .map_err(|_| AppError::Invalid("decoded subtitle media is not PCM16".into()))?
                .duration_ms(),
        );
    }
    let root = accepted.media_root();
    let _binding = accepted.bind(app).map_err(AppError::Invalid)?;
    app.process_subtitle_with_completion(request, now, |app, result| {
        crate::media::complete_audio_media(app, result, &pcm, &source, &root)
    })
    .await
}

fn decode_native(
    app: &App,
    job: &ProcessingJob,
    source: &std::path::Path,
    root: &std::path::Path,
    platform: Arc<dyn NativeAudioPlatform>,
) -> Result<PathBuf, AppError> {
    use crate::native_stage::{NativeDriverError, NativeStageDriver};
    use linewise_core::native_stage::{NativeStageOperation, NativeStageRequest};
    let cancellation = app.cancellation_token();
    let control = ProcessControl::from_shared_cancel(cancellation.shared_flag());
    let source = crate::native_audio::file_ref(source, &control).map_err(AppError::Invalid)?;
    let request = NativeStageRequest::new(
        content_hash(b"subtitle-media-source-decode-v1"),
        NativeStageOperation::Decode { source },
    )
    .map_err(|e| AppError::Invalid(e.into()))?;
    let broker = format!(
        "native-subtitle-media-v1:{}",
        content_hash(
            &serde_json::to_vec(&(&job.command.request_id, &job.worker, job.generation))
                .map_err(|_| AppError::Invalid("invalid native media identity".into()))?
        )
    );
    let stages = app.native_stage_repo();
    let driver = NativeStageDriver::new(
        stages.clone(),
        app.processing_queue_repo(),
        crate::native_audio::deferred_stage_port(platform.clone()),
        &root.join("native"),
        broker,
    )
    .map_err(|_| AppError::Invalid("native media decoder unavailable".into()))?;
    let result = driver
        .run_with_admission(job, request, cancellation, |record| {
            let processes = platform
                .processes()
                .map_err(|_| NativeDriverError::InvalidRequest)?;
            processes
                .validate()
                .map_err(|_| NativeDriverError::InvalidRequest)?;
            stages
                .bind_execution_process(&record.key, record.revision, &processes)
                .map_err(|_| NativeDriverError::Storage)?;
            Ok(())
        })
        .map_err(|_| AppError::Invalid("native subtitle media decode failed".into()))?;
    result
        .record
        .artifact
        .map(|artifact| PathBuf::from(artifact.file.path))
        .ok_or_else(|| AppError::Invalid("native subtitle media PCM missing".into()))
}

#[cfg(all(test, feature = "factory-sqlite"))]
mod tests {
    use super::*;
    use crate::{
        assemble, defaults,
        processing_queue::{ProcessingCommand, ProcessingWorker, QueueIngress},
    };
    use async_trait::async_trait;
    use linewise_core::TaskLifecycle;
    use linewise_providers::{transport::RawProvider, ProviderError};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Groups(AtomicUsize);
    #[async_trait]
    impl RawProvider for Groups {
        fn identity(&self) -> &str {
            "subtitle-media-test-groups-v1"
        }
        async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(br#"{"groups":[[0]]}"#.to_vec())
        }
    }
    fn setup(
        native: bool,
    ) -> (
        PathBuf,
        App,
        Arc<Groups>,
        ProcessSubtitleRequest,
        SubtitleMediaConfig,
        ProcessingCommand,
    ) {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "omp-subtitle-media-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir(&root).unwrap();
        let provider = Arc::new(Groups(AtomicUsize::new(0)));
        let app = assemble(defaults::sqlite(root.join("state.sqlite"), provider.clone()).unwrap());
        let path = root.join("original.wav");
        // Include the 22.05 kHz format of the real fifth listening sample in
        // the native-command PCM fast path; it must not need ASR or a decoder.
        let sample_rate = if native { 22_050_u32 } else { 16_000_u32 };
        let data_size = sample_rate * 2;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&(data_size + 36).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&data_size.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_size.to_le_bytes());
        for _ in 0..sample_rate {
            bytes.extend_from_slice(&1200_i16.to_le_bytes());
        }
        std::fs::write(&path, bytes).unwrap();
        let request = ProcessSubtitleRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000001419".into(),
            source: b"1\n00:00:00,000 --> 00:00:01,000\nHello world.\n".to_vec(),
            format: SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: Some(1000),
        };
        let config = SubtitleMediaConfig {
            source_path: path,
            job_root: root.join("decode"),
            decode: None,
        };
        let command = if native {
            ProcessingCommand::NativeSubtitleMedia {
                request: request.clone(),
                config: config.clone(),
            }
        } else {
            ProcessingCommand::SubtitleMedia {
                request: request.clone(),
                config: config.clone(),
            }
        };
        (root, app, provider, request, config, command)
    }

    #[test]
    fn timed_subtitles_and_media_finish_together_and_replay_without_original_source() {
        for native in [false, true] {
            let (root, mut app, provider, request, config, command) = setup(native);
            let ingress = QueueIngress::from_app(&app);
            let admitted = ingress
                .enqueue(command.clone(), 100, &ProcessControl::default())
                .unwrap();
            assert_eq!(admitted.command.requires_native_runtime(), native);
            std::fs::remove_file(&config.source_path).unwrap();
            let mut worker = ProcessingWorker::open(&ingress, format!("test-{native}")).unwrap();
            let result = worker.run_next(&mut app).unwrap().unwrap();
            assert_eq!(
                result.state,
                TaskLifecycle::Completed,
                "{:?}",
                result.failure
            );
            let receipt: CommandResult =
                serde_json::from_slice(result.result.as_ref().unwrap()).unwrap();
            let media = app.media_assets(&receipt.material_id).unwrap().unwrap();
            assert_eq!(
                wav::inspect(std::path::Path::new(&media.raw_audio_path))
                    .unwrap()
                    .frames,
                if native { 22050 } else { 16000 }
            );
            assert_eq!(provider.0.load(Ordering::SeqCst), 1);
            drop(worker);
            drop(app);
            let reopened =
                assemble(defaults::sqlite(root.join("state.sqlite"), provider.clone()).unwrap());
            let ingress = QueueIngress::from_app(&reopened);
            let replay = ingress
                .enqueue(command, 200, &ProcessControl::default())
                .unwrap();
            assert_eq!(replay.result, result.result);
            assert_eq!(provider.0.load(Ordering::SeqCst), 1);
            assert!(reopened
                .media_assets(&receipt.material_id)
                .unwrap()
                .is_some());
            assert_eq!(request.idempotency_key, replay.command.request_id);
        }
    }

    #[test]
    fn media_failure_keeps_subtitle_evidence_and_resume_only_repairs_local_tail() {
        let (root, mut app, provider, request, config, command) = setup(false);
        let ingress = QueueIngress::from_app(&app);
        ingress
            .enqueue(command, 100, &ProcessControl::default())
            .unwrap();
        let accepted = crate::file_commands::accept(
            &app,
            &request.idempotency_key,
            (ProcessingOperation::Subtitle, "process_subtitle_media"),
            &request,
            &config,
            100,
        )
        .unwrap();
        let obstruction = accepted.media_root();
        std::fs::write(&obstruction, b"controlled-not-a-directory").unwrap();
        let mut worker = ProcessingWorker::open(&ingress, "media-tail-test".into()).unwrap();
        let failed = worker.run_next(&mut app).unwrap().unwrap();
        assert_eq!(failed.state, TaskLifecycle::NeedsManual);
        assert!(failed.result.is_none());
        assert_eq!(provider.0.load(Ordering::SeqCst), 1);
        // A second media failure must not publish the earlier subtitle-only
        // result as the paired command's durable completion receipt.
        let failed_again = worker
            .resume(&mut app, &request.idempotency_key, failed.revision)
            .unwrap();
        assert_eq!(failed_again.state, TaskLifecycle::NeedsManual);
        assert!(failed_again.result.is_none());
        let receipt: Option<Vec<u8>> = rusqlite::Connection::open(root.join("state.sqlite"))
            .unwrap()
            .query_row(
                "SELECT result FROM processing_commands WHERE request_id=?1",
                [&request.idempotency_key],
                |row| row.get(0),
            )
            .unwrap();
        assert!(receipt.is_none(), "media is still missing; no completion yet");
        std::fs::remove_file(&obstruction).unwrap();
        std::fs::remove_file(&config.source_path).unwrap();
        let done = worker
            .resume(&mut app, &request.idempotency_key, failed_again.revision)
            .unwrap();
        assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
        let receipt: CommandResult = serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
        assert!(app.media_assets(&receipt.material_id).unwrap().is_some());
        assert_eq!(provider.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn lrc_tail_uses_decoded_media_duration_without_guessing() {
        let (_, mut app, _, mut request, config, _) = setup(false);
        request.format = SubtitleFormat::Lrc;
        request.media_duration_ms = None;
        request.source = b"[00:00.00]Hello world.\n".to_vec();
        let ingress = QueueIngress::from_app(&app);
        ingress
            .enqueue(
                ProcessingCommand::SubtitleMedia { request, config },
                100,
                &ProcessControl::default(),
            )
            .unwrap();
        let mut worker = ProcessingWorker::open(&ingress, "lrc-media-duration".into()).unwrap();
        let done = worker.run_next(&mut app).unwrap().unwrap();
        assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
        let receipt: CommandResult = serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
        let material = app.material(&receipt.material_id).unwrap().unwrap();
        assert_eq!(material.sentences.last().unwrap().end_ms, 1000);
        assert!(app.media_assets(&receipt.material_id).unwrap().is_some());
    }
}
