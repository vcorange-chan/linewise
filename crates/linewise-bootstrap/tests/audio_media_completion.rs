#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! Real SQLite and WAV IO, with declared provider bytes; no model or network.
use async_trait::async_trait;
use linewise_bootstrap::{
    assemble, defaults,
    processing_queue::{ProcessingCommand, ProcessingWorker, QueueIngress},
    speech::{AudioFileRequest, WhisperConfig},
};
use linewise_core::{cachekey::content_hash, file_command::FileInputManifest, TaskLifecycle};
use linewise_media::{checksum::file_sha256, process::ProcessControl, wav};
use linewise_providers::{transport::RawProvider, ProviderError};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

struct Responses {
    speech: bool,
    calls: AtomicUsize,
}
#[async_trait]
impl RawProvider for Responses {
    fn identity(&self) -> &str {
        if self.speech {
            "declared-media-speech-v1"
        } else {
            "declared-media-text-v1"
        }
    }
    async fn send(&self, _: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.speech {
            return Ok(br#"{"lang":"en","cues":[{"id":0,"start_ms":0,"end_ms":1000,"text":"Um we can hear this.","words":[{"text":"Um","start_ms":100,"end_ms":400,"confidence":null},{"text":"we","start_ms":450,"end_ms":550,"confidence":null},{"text":"can","start_ms":600,"end_ms":700,"confidence":null},{"text":"hear","start_ms":750,"end_ms":850,"confidence":null},{"text":"this.","start_ms":900,"end_ms":990,"confidence":null}]}]}"#.to_vec());
        }
        let request: serde_json::Value = serde_json::from_slice(request).unwrap();
        Ok(match request["operation"].as_str().unwrap() {
            "group_fragments" => br#"{"groups":[[0]]}"#.to_vec(),
            "rewrite_sentence" => br#"{"schema_version":2,"ops":[{"op":"delete","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":"filler"},{"op":"keep","src_span":{"start":3,"end":20},"new_text":null,"ts":null,"grounded":null,"reason":null}]}"#.to_vec(),
            "verify_equivalence" => br#"{"verdict":"pass"}"#.to_vec(),
            "translate" => br#"{"translation":"Hello translation."}"#.to_vec(),
            other => panic!("unexpected declared request {other}"),
        })
    }
}
struct Files(PathBuf);
impl Files {
    fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "audio-media-tail-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn wave(&self) -> PathBuf {
        let path = self.0.join("original.wav");
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&32036_u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&16000_u32.to_le_bytes());
        bytes.extend_from_slice(&32000_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&32000_u32.to_le_bytes());
        for _ in 0..16000 {
            bytes.extend_from_slice(&1200_i16.to_le_bytes());
        }
        std::fs::write(&path, bytes).unwrap();
        path
    }
    fn db(&self) -> PathBuf {
        self.0.join("state.sqlite")
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn providers() -> (Arc<Responses>, Arc<Responses>) {
    (
        Arc::new(Responses {
            speech: false,
            calls: AtomicUsize::new(0),
        }),
        Arc::new(Responses {
            speech: true,
            calls: AtomicUsize::new(0),
        }),
    )
}
fn open(
    files: &Files,
    text: &Arc<Responses>,
    speech: &Arc<Responses>,
) -> (linewise_app::App, QueueIngress, ProcessingWorker) {
    let mut app = assemble(defaults::sqlite(files.db(), text.clone()).unwrap());
    app.replace_services(text.clone(), Some(speech.clone()));
    let ingress = QueueIngress::from_app(&app);
    let worker = ProcessingWorker::open(&ingress, "declared-audio-media-worker".into()).unwrap();
    (app, ingress, worker)
}
fn audio(files: &Files, pcm: PathBuf, id: &str) -> ProcessingCommand {
    ProcessingCommand::AudioSource {
        request: AudioFileRequest {
            sentence_policy: None,
            preparation: None,
            idempotency_key: id.into(),
            pcm_path: pcm,
            language: "en".into(),
        },
        config: WhisperConfig {
            offline_alignment: None,
            runtime: None,
            executable: "".into(),
            ffmpeg: "".into(),
            ffprobe_path: None,
            model_dir: "".into(),
            model: "".into(),
            job_root: files.0.join("jobs"),
        },
    }
}
fn enqueue(ingress: &QueueIngress, command: ProcessingCommand) {
    ingress
        .enqueue(command, 100, &ProcessControl::default())
        .unwrap();
}
fn raw_rows(db: &Path) -> Vec<(String, Vec<u8>)> {
    let db = rusqlite::Connection::open(db).unwrap();
    let mut stmt = db
        .prepare("SELECT hash,bytes FROM raw_responses ORDER BY task_id")
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    rows
}
fn assert_unfinished(db: &Path, id: &str) {
    let db = rusqlite::Connection::open(db).unwrap();
    for (table, column) in [
        ("processing_commands", "request_id"),
        ("idempotency_keys", "key"),
    ] {
        let count: i64 = db
            .query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE {column}=?1 AND result IS NULL"),
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "{table} cannot publish success before media");
    }
}
fn result_id(job: &linewise_core::processing_queue::ProcessingJob) -> String {
    serde_json::from_slice::<serde_json::Value>(job.result.as_ref().unwrap()).unwrap()
        ["material_id"]
        .as_str()
        .unwrap()
        .into()
}

#[test]
fn import_media_failure_cold_resume_only_completes_local_tail() {
    let files = Files::new();
    let pcm = files.wave();
    let (text, speech) = providers();
    let (mut app, ingress, mut worker) = open(&files, &text, &speech);
    let id = "019a0000-0000-7000-8000-000000000961";
    enqueue(&ingress, audio(&files, pcm.clone(), id));
    let manifest: Vec<u8> = rusqlite::Connection::open(files.db())
        .unwrap()
        .query_row(
            "SELECT manifest FROM file_commands WHERE request_id=?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    let manifest: FileInputManifest = serde_json::from_slice(&manifest).unwrap();
    let owned = PathBuf::from(&manifest.inputs["source"].as_ref().unwrap().path);
    let blocked = owned.parent().unwrap().join("media");
    std::fs::write(&blocked, b"blocks local media directory").unwrap();
    let failed = worker.run_next(&mut app).unwrap().unwrap();
    assert_eq!(failed.state, TaskLifecycle::NeedsManual);
    assert_eq!(
        failed.failure.as_ref().unwrap().code,
        "media.preparation_failed"
    );
    assert_unfinished(&files.db(), id);
    let material = content_hash(&std::fs::read(&pcm).unwrap());
    assert!(app.material(&material).unwrap().is_some());
    assert!(app.media_assets(&material).unwrap().is_none());
    let before = raw_rows(&files.db());
    assert_eq!(before.len(), 2);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 1);
    drop(worker);
    drop(ingress);
    drop(app);
    std::fs::remove_file(&blocked).unwrap();
    std::fs::remove_file(pcm).unwrap();
    let (mut app, ingress, mut worker) = open(&files, &text, &speech);
    let current = app.processing_queue_repo().get(id).unwrap().unwrap();
    let done = worker.resume(&mut app, id, current.revision).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    let assets = app.media_assets(&material).unwrap().unwrap();
    assert_eq!(assets.contract.source_pcm_samples, 16000);
    assert_eq!(assets.contract.rendered_pcm_samples, 16000);
    assert!(app
        .playback(&material, linewise_app::playback::PlaybackIntent::Play {})
        .is_ok());
    assert_eq!(raw_rows(&files.db()), before);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 1);
    drop(worker);
    drop(ingress);
    drop(app);
}

#[test]
fn prepare_media_failure_preserves_text_then_cold_resume_rebuilds_clean_from_raw() {
    let files = Files::new();
    let pcm = files.wave();
    let (text, speech) = providers();
    let (mut app, ingress, mut worker) = open(&files, &text, &speech);
    enqueue(
        &ingress,
        audio(&files, pcm.clone(), "019a0000-0000-7000-8000-000000000962"),
    );
    let imported = worker.run_next(&mut app).unwrap().unwrap();
    assert_eq!(
        imported.state,
        TaskLifecycle::Completed,
        "{:?}",
        imported.failure
    );
    let material = result_id(&imported);
    let original = app.media_assets(&material).unwrap().unwrap();
    assert!(original.contract.mute_spans.spans.is_empty());
    let raw = PathBuf::from(&original.raw_audio_path);
    let original_bytes = std::fs::read(&raw).unwrap();
    std::fs::write(&raw, b"invalid retained WAV for controlled media failure").unwrap();
    let id = "019a0000-0000-7000-8000-000000000963";
    enqueue(
        &ingress,
        ProcessingCommand::Prepare {
            translation_recipe: None,
            request: linewise_app::preparation::PrepareCourseRequest {
                text_batch_recipe: None,
                batch_review: None,
                request_id: id.into(),
                material_id: material.clone(),
                target_language: "zh".into(),
            },
        },
    );
    let failed = worker.run_next(&mut app).unwrap().unwrap();
    assert_eq!(failed.state, TaskLifecycle::NeedsManual);
    assert_eq!(
        failed.failure.as_ref().unwrap().code,
        "media.preparation_failed"
    );
    assert_unfinished(&files.db(), id);
    assert_eq!(
        app.course(&material).unwrap().sentences[0]
            .translation
            .as_deref(),
        Some("Hello translation.")
    );
    let before = raw_rows(&files.db());
    let text_calls = text.calls.load(Ordering::SeqCst);
    assert_eq!(text_calls, 4); // group + rewrite + independent verify + translate
    drop(worker);
    drop(ingress);
    drop(app);
    std::fs::write(&raw, &original_bytes).unwrap();
    std::fs::remove_file(pcm).unwrap();
    let (mut app, ingress, mut worker) = open(&files, &text, &speech);
    let current = app.processing_queue_repo().get(id).unwrap().unwrap();
    let done = worker.resume(&mut app, id, current.revision).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    let assets = app.media_assets(&material).unwrap().unwrap();
    assert!(!assets.contract.mute_spans.spans.is_empty());
    assert_eq!(
        std::fs::read(&assets.raw_audio_path).unwrap(),
        original_bytes
    );
    assert_ne!(assets.rendered_sha256, original.rendered_sha256);
    wav::verify_rendered(
        Path::new(&assets.clean_audio_path),
        &assets.contract,
        &ProcessControl::default(),
    )
    .unwrap();
    assert_eq!(
        file_sha256(
            Path::new(&assets.raw_audio_path),
            &ProcessControl::default()
        )
        .unwrap(),
        content_hash(&original_bytes)
    );
    assert_eq!(raw_rows(&files.db()), before);
    assert_eq!(text.calls.load(Ordering::SeqCst), text_calls);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 1);
    drop(worker);
    drop(ingress);
    drop(app);
}

#[test]
fn subtitle_only_prepare_does_not_manufacture_media_and_play_is_specific() {
    let files = Files::new();
    let (text, speech) = providers();
    let (mut app, ingress, mut worker) = open(&files, &text, &speech);
    enqueue(
        &ingress,
        ProcessingCommand::Subtitle {
            request: linewise_app::contract::ProcessSubtitleRequest {
                idempotency_key: "019a0000-0000-7000-8000-000000000964".into(),
                source: b"1\n00:00:00,000 --> 00:00:01,000\nUm we can hear this.\n".to_vec(),
                format: linewise_core::SubtitleFormat::Srt,
                language: "en".into(),
                media_duration_ms: None,
            },
        },
    );
    let imported = worker.run_next(&mut app).unwrap().unwrap();
    let material = result_id(&imported);
    enqueue(
        &ingress,
        ProcessingCommand::Prepare {
            translation_recipe: None,
            request: linewise_app::preparation::PrepareCourseRequest {
                text_batch_recipe: None,
                batch_review: None,
                request_id: "019a0000-0000-7000-8000-000000000965".into(),
                material_id: material.clone(),
                target_language: "zh".into(),
            },
        },
    );
    let done = worker.run_next(&mut app).unwrap().unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    assert!(app.media_assets(&material).unwrap().is_none());
    assert!(
        matches!(app.playback(&material,linewise_app::playback::PlaybackIntent::Play {}),Err(linewise_app::AppError::Invalid(code)) if code=="media.not_prepared")
    );
    assert_eq!(speech.calls.load(Ordering::SeqCst), 0);
    drop(worker);
    drop(ingress);
    drop(app);
}

#[test]
fn optional_audio_preparation_finishes_text_translation_and_media_in_one_parent() {
    use linewise_core::course_batches::{CoursePreparationSpec, PreparationTranslationRecipe};
    let files = Files::new();
    let pcm = files.wave();
    let original_bytes = std::fs::read(&pcm).unwrap();
    let (text, speech) = providers();
    let (mut app, ingress, mut worker) = open(&files, &text, &speech);
    let id = "019a0000-0000-7000-8000-000000008401";
    let mut command = audio(&files, pcm.clone(), id);
    if let ProcessingCommand::AudioSource { request, .. } = &mut command {
        request.preparation = Some(CoursePreparationSpec {
            text_batch_recipe: None,
            batch_review: None,
            target_language: "zh".into(),
            translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        });
    }
    enqueue(&ingress, command.clone());
    let done = worker.run_next(&mut app).unwrap().unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    let material = result_id(&done);
    let course = app.course(&material).unwrap();
    assert_eq!(course.sentences.len(), 1);
    assert_eq!(course.sentences[0].raw_text, "Um we can hear this.");
    assert_eq!(course.sentences[0].clean_text, "we can hear this.");
    assert_eq!(
        course.sentences[0].translation.as_deref(),
        Some("Hello translation.")
    );
    let assets = app.media_assets(&material).unwrap().unwrap();
    assert_ne!(assets.raw_audio_path, assets.clean_audio_path);
    assert!(!assets.contract.mute_spans.spans.is_empty());
    wav::verify_rendered(
        Path::new(&assets.clean_audio_path),
        &assets.contract,
        &ProcessControl::default(),
    )
    .unwrap();
    assert_eq!(
        file_sha256(
            Path::new(&assets.raw_audio_path),
            &ProcessControl::default()
        )
        .unwrap(),
        content_hash(&original_bytes)
    );
    assert_eq!(speech.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        text.calls.load(Ordering::SeqCst),
        4,
        "group/cleanup/independent check/translation share one parent"
    );
    let before = raw_rows(&files.db());
    drop(worker);
    drop(ingress);
    drop(app);
    std::fs::remove_file(pcm).unwrap();
    let (mut app, ingress, mut worker) = open(&files, &text, &speech);
    let replay = ingress
        .enqueue(command, 200, &ProcessControl::default())
        .unwrap();
    assert_eq!(replay.state, TaskLifecycle::Completed);
    assert!(worker.run_next(&mut app).unwrap().is_none());
    assert_eq!(raw_rows(&files.db()), before);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 4);
    assert_eq!(
        serde_json::to_value(app.course(&material).unwrap()).unwrap(),
        serde_json::to_value(course).unwrap()
    );
}

struct WaitingText {
    inner: Arc<Responses>,
    entered: std::sync::mpsc::Sender<()>,
    release: std::sync::Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
}
#[async_trait]
impl RawProvider for WaitingText {
    fn identity(&self) -> &str {
        self.inner.identity()
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        if input["operation"] == "rewrite_sentence" {
            let gate = self.release.lock().unwrap().take();
            if let Some(gate) = gate {
                self.entered.send(()).unwrap();
                let _ = gate.await;
            }
        }
        self.inner.send(task, bytes).await
    }
}
#[test]
fn background_preparation_replaces_text_audio_together_without_losing_live_playback() {
    use linewise_app::playback::PlaybackIntent;
    use linewise_bootstrap::processing_runtime::ProcessingRuntime;
    use linewise_core::course_batches::{CoursePreparationSpec, PreparationTranslationRecipe};
    let files = Files::new();
    let pcm = files.wave();
    let material = content_hash(&std::fs::read(&pcm).unwrap());
    let (base_text, speech) = providers();
    let (entered, read) = std::sync::mpsc::channel();
    let (release, gate) = futures::channel::oneshot::channel();
    let text = Arc::new(WaitingText {
        inner: base_text.clone(),
        entered,
        release: std::sync::Mutex::new(Some(gate)),
    });
    let mut app = assemble(defaults::sqlite(files.db(), text.clone()).unwrap());
    app.replace_services(text, Some(speech.clone()));
    let mut runtime = ProcessingRuntime::start(app, "background-prepared-media".into()).unwrap();
    let handle = runtime.handle();
    let id = "019a0000-0000-7000-8000-000000008402";
    let mut command = audio(&files, pcm, id);
    if let ProcessingCommand::AudioSource { request, .. } = &mut command {
        request.preparation = Some(CoursePreparationSpec {
            text_batch_recipe: None,
            batch_review: None,
            target_language: "zh".into(),
            translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        });
    }
    handle
        .enqueue(command, 100, &ProcessControl::default())
        .unwrap();
    read.recv_timeout(std::time::Duration::from_secs(15))
        .unwrap();
    let original = futures::executor::block_on(async {
        let app = handle.lock_app().await.unwrap();
        let course = app.course(&material).unwrap();
        assert_eq!(course.sentences[0].clean_text, "Um we can hear this.");
        let media = app.media_assets(&material).unwrap().unwrap();
        assert!(media.contract.mute_spans.spans.is_empty());
        app.playback(&material, PlaybackIntent::Seek { position_ms: 750 })
            .unwrap();
        app.playback(&material, PlaybackIntent::Play {}).unwrap()
    });
    release.send(()).unwrap();
    let done = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    futures::executor::block_on(async {
        let app = handle.lock_app().await.unwrap();
        let course = app.course(&material).unwrap();
        let media = app.media_assets(&material).unwrap().unwrap();
        assert_eq!(course.sentences[0].clean_text, "we can hear this.");
        assert!(!media.contract.mute_spans.spans.is_empty());
        assert_ne!(
            original.audio_path.as_deref(),
            Some(media.clean_audio_path.as_str())
        );
        let old = app
            .playback(
                &material,
                PlaybackIntent::Clock {
                    generation: original.generation,
                    position_ms: 0,
                },
            )
            .unwrap();
        assert_eq!(old.position_ms, 750);
        assert_eq!(
            old.seek_ms, None,
            "an obsolete observation must not consume the media seek"
        );
        let current = app
            .playback(&material, PlaybackIntent::Snapshot {})
            .unwrap();
        assert_eq!(current.position_ms, 750);
        assert_eq!(current.sentence_id, original.sentence_id);
        assert_eq!(current.playing, original.playing);
        assert_eq!(current.mode, original.mode);
        assert_eq!(current.rate, original.rate);
        assert_ne!(current.generation, original.generation);
        assert_eq!(current.seek_ms, Some(750));
        assert_eq!(
            current.audio_path.as_deref(),
            Some(media.clean_audio_path.as_str())
        );
        let second = app
            .playback(&material, PlaybackIntent::Snapshot {})
            .unwrap();
        assert_eq!(second.seek_ms, None);
        assert_eq!(second.position_ms, 750);
        assert!(second.playing);
    });
    assert_eq!(speech.calls.load(Ordering::SeqCst), 1);
    assert_eq!(base_text.calls.load(Ordering::SeqCst), 4);
    runtime.shutdown().unwrap();
}
