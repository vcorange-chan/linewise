//! Controlled local provider responses exercise actual shared material/media IO.
//! No Python, CTC weights, decoder process, network or model is started here.
use super::*;
use crate::{
    assemble, defaults,
    processing_queue::{ProcessingCommand, ProcessingWorker, QueueIngress},
};
use linewise_app::text_import::TextAlignmentResponse;
use linewise_core::{
    processing_queue::{FailureKind, JobFailure},
    TaskLifecycle,
};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Segments(Arc<AtomicUsize>);
#[async_trait]
impl RawProvider for Segments {
    fn identity(&self) -> &str {
        "declared-text-media-segmentation-v1"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(br#"{"sentences":["Hello world."]}"#.to_vec())
    }
}
struct Alignment(Arc<AtomicUsize>);
#[async_trait]
impl RawProvider for Alignment {
    fn identity(&self) -> &str {
        "declared-text-media-word-evidence-v1"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::to_vec(&TextAlignmentResponse {
            acoustic_boundaries: None,
            status: linewise_app::text_import::TextAlignmentStatus::Aligned,
            subtitle: Some(linewise_core::Subtitle {
                lang: "en".into(),
                cues: vec![linewise_core::SubtitleCue {
                    id: 0,
                    start_ms: 0,
                    end_ms: 1000,
                    end_estimated: false,
                    text: "Hello world.".into(),
                    words: vec![
                        linewise_core::WordSpan {
                            start_ms: 0,
                            end_ms: 500,
                            text: "Hello".into(),
                            confidence: Some(1.0),
                        },
                        linewise_core::WordSpan {
                            start_ms: 500,
                            end_ms: 1000,
                            text: "world.".into(),
                            confidence: Some(1.0),
                        },
                    ],
                }],
            }),
            reason: None,
        })
        .unwrap())
    }
}

fn folder() -> PathBuf {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "linewise-text-media-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQUENCE.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}
fn wave(path: &std::path::Path) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36_u32 + 32000).to_le_bytes());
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
    std::fs::write(path, bytes).unwrap();
}
fn setup(root: &std::path::Path, suffix: &str) -> (TextFileRequest, CtcAlignmentConfig) {
    let text = root.join("original.txt");
    let audio = root.join("original.wav");
    std::fs::write(&text, b"Hello world.").unwrap();
    wave(&audio);
    // These identity-only files satisfy admission. The private factory below
    // supplies declared word evidence; these files are never executed/loaded.
    let python = root.join("identity-only.python");
    let model = root.join("identity-only.ctc");
    std::fs::write(&python, b"not executable").unwrap();
    std::fs::write(&model, b"not model weights").unwrap();
    let jobs = root.join("alignment");
    std::fs::create_dir(&jobs).unwrap();
    (
        TextFileRequest {
            idempotency_key: format!("019a0000-0000-7000-8000-{suffix}"),
            source_path: text,
            language: "en".into(),
            audio_path: Some(audio),
        },
        CtcAlignmentConfig {
            python_executable: python,
            model_path: model,
            job_root: jobs,
            decode: None,
        },
    )
}
fn raw_rows(db: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let db = rusqlite::Connection::open(db).unwrap();
    let mut query = db
        .prepare("SELECT hash,bytes FROM raw_responses ORDER BY hash")
        .unwrap();
    let rows = query
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    rows
}
fn no_completion(db: &std::path::Path, id: &str) {
    let db = rusqlite::Connection::open(db).unwrap();
    for (table, column) in [
        ("idempotency_keys", "key"),
        ("file_commands", "request_id"),
        ("processing_commands", "request_id"),
    ] {
        let count: i64 = db
            .query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE {column}=?1 AND result IS NULL"),
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "{table} must not claim Completed before media");
    }
}

#[test]
fn aligned_media_failure_resumes_same_uuid_from_sealed_inputs_without_second_model_send() {
    let root = folder();
    let db = root.join("state.sqlite");
    let segments = Arc::new(AtomicUsize::new(0));
    let alignments = Arc::new(AtomicUsize::new(0));
    let semantic: Arc<dyn RawProvider> = Arc::new(Segments(segments.clone()));
    let mut app = assemble(defaults::sqlite(&db, semantic.clone()).unwrap());
    let (request, config) = setup(&root, "000000000921");
    let ingress = QueueIngress::from_app(&app);
    ingress
        .enqueue(
            ProcessingCommand::TextFile {
                request: request.clone(),
                config: Some(config.clone()),
            },
            100,
            &ProcessControl::default(),
        )
        .unwrap();
    let worker = ProcessingWorker::open(&ingress, "text-media-first".into()).unwrap();
    let repo = app.processing_queue_repo();
    let job = repo.claim_next(&worker.lease()).unwrap().unwrap();
    // Deterministic local attachment failure after raw/material succeeded.
    std::fs::write(config.job_root.join("media"), b"blocks directory creation").unwrap();
    let provider: Arc<dyn RawProvider> = Arc::new(Alignment(alignments.clone()));
    assert!(futures::executor::block_on(import_text_with_factory(
        &mut app,
        request.clone(),
        Some(config.clone()),
        101,
        |_, _, _| Some(provider)
    ))
    .is_err());
    let material = linewise_core::cachekey::content_hash(b"Hello world.");
    assert!(app.material(&material).unwrap().is_some());
    assert!(app.media_assets(&material).unwrap().is_none());
    no_completion(&db, &request.idempotency_key);
    let raw = raw_rows(&db);
    assert_eq!(raw.len(), 2);
    let failed = repo
        .fail(
            &worker.lease(),
            &request.idempotency_key,
            job.generation,
            job.revision,
            &JobFailure {
                kind: FailureKind::Manual,
                code: "fixture_local_media_failed".into(),
                task_id: None,
                details: None,
            },
        )
        .unwrap();
    assert_eq!(failed.state, TaskLifecycle::NeedsManual);
    drop(worker);
    drop(app);
    std::fs::remove_file(config.job_root.join("media")).unwrap();
    std::fs::remove_file(&request.source_path).unwrap();
    std::fs::remove_file(request.audio_path.as_ref().unwrap()).unwrap();
    let mut app = assemble(defaults::sqlite(&db, semantic).unwrap());
    let ingress = QueueIngress::from_app(&app);
    let worker = ProcessingWorker::open(&ingress, "text-media-second".into()).unwrap();
    let repo = app.processing_queue_repo();
    let resumed = repo
        .resume(&worker.lease(), &request.idempotency_key, failed.revision)
        .unwrap();
    let provider: Arc<dyn RawProvider> = Arc::new(Alignment(alignments.clone()));
    let result = futures::executor::block_on(import_text_with_factory(
        &mut app,
        request.clone(),
        Some(config.clone()),
        102,
        |_, _, _| Some(provider),
    ))
    .unwrap();
    let assets = app.media_assets(&result.material_id).unwrap().unwrap();
    assert!(std::path::Path::new(&assets.raw_audio_path).is_file());
    assert!(std::path::Path::new(&assets.clean_audio_path).is_file());
    assert_eq!(
        wav::inspect(std::path::Path::new(&assets.raw_audio_path))
            .unwrap()
            .frames,
        16000
    );
    assert_eq!(
        assets.contract.source_pcm_samples,
        assets.contract.rendered_pcm_samples
    );
    let done = repo
        .complete(
            &worker.lease(),
            &request.idempotency_key,
            resumed.generation,
            resumed.revision,
            &serde_json::to_vec(&result).unwrap(),
        )
        .unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed);
    assert_eq!(segments.load(Ordering::SeqCst), 1);
    assert_eq!(alignments.load(Ordering::SeqCst), 1);
    assert_eq!(raw_rows(&db), raw);
    let first_assets = assets;
    // Fully completed direct replay does not even construct a CTC provider.
    let replay = futures::executor::block_on(import_text_with_factory(
        &mut app,
        request,
        Some(config),
        103,
        |_, _, _| panic!("completed replay must not construct alignment provider"),
    ))
    .unwrap();
    assert_eq!(replay, result);
    assert_eq!(app.media_assets(&material).unwrap().unwrap(), first_assets);
    assert_eq!(raw_rows(&db), raw);

    // The new assets feed the same course/clock projection used by every UI.
    // This checks declared word evidence, not physical output timing.
    use linewise_app::playback::PlaybackIntent;
    use linewise_core::playback::{AudioTrack, PlaybackMode};
    let reader = app.playback_reader();
    for (mode, track, audio) in [
        (
            PlaybackMode::Continuous,
            AudioTrack::Clean,
            &first_assets.clean_audio_path,
        ),
        (
            PlaybackMode::Intensive,
            AudioTrack::Clean,
            &first_assets.clean_audio_path,
        ),
    ] {
        app.playback(&material, PlaybackIntent::Pause {}).unwrap();
        let selected = app
            .playback(&material, PlaybackIntent::Mode { mode })
            .unwrap();
        assert_eq!(selected.audio_track, track);
        assert_eq!(selected.audio_path.as_deref(), Some(audio.as_str()));
        let playing = app.playback(&material, PlaybackIntent::Play {}).unwrap();
        assert!(playing.playing);
        for (position_ms, expected) in [(100, "Hello"), (600, "world")] {
            let intent = PlaybackIntent::Clock {
                generation: playing.generation,
                position_ms,
            };
            let direct = app.playback(&material, intent.clone()).unwrap();
            let cached = reader
                .command_if_cached(&material, intent)
                .unwrap()
                .unwrap();
            assert_eq!(direct.text_spans, cached.text_spans);
            assert_eq!(direct.position_ms, position_ms);
            assert_eq!(
                direct
                    .text_spans
                    .iter()
                    .map(|s| s.text.as_str())
                    .collect::<String>(),
                direct.text
            );
            assert_eq!(
                direct
                    .text_spans
                    .iter()
                    .filter(|s| s.active)
                    .map(|s| s.text.as_str())
                    .collect::<Vec<_>>(),
                vec![expected]
            );
        }
        let paused = app.playback(&material, PlaybackIntent::Pause {}).unwrap();
        let new_play = app.playback(&material, PlaybackIntent::Play {}).unwrap();
        assert_ne!(new_play.generation, playing.generation);
        let stale = reader
            .command_if_cached(
                &material,
                PlaybackIntent::Clock {
                    generation: playing.generation,
                    position_ms: 100,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(stale.position_ms, paused.position_ms);
        assert_eq!(stale.text_spans, paused.text_spans);
    }
}

#[test]
fn explicit_cancel_after_saved_alignment_and_failed_media_is_cancelled_not_completed() {
    let root = folder();
    let db = root.join("state.sqlite");
    let mut app =
        assemble(defaults::sqlite(&db, Arc::new(Segments(Arc::new(AtomicUsize::new(0))))).unwrap());
    let (request, config) = setup(&root, "000000000922");
    let ingress = QueueIngress::from_app(&app);
    ingress
        .enqueue(
            ProcessingCommand::TextFile {
                request: request.clone(),
                config: Some(config.clone()),
            },
            100,
            &ProcessControl::default(),
        )
        .unwrap();
    let worker = ProcessingWorker::open(&ingress, "text-media-cancel".into()).unwrap();
    let repo = app.processing_queue_repo();
    let job = repo.claim_next(&worker.lease()).unwrap().unwrap();
    std::fs::write(config.job_root.join("media"), b"blocks attachment").unwrap();
    assert!(futures::executor::block_on(import_text_with_factory(
        &mut app,
        request.clone(),
        Some(config),
        101,
        |_, _, _| Some(Arc::new(Alignment(Arc::new(AtomicUsize::new(0)))))
    ))
    .is_err());
    no_completion(&db, &request.idempotency_key);
    let raw = raw_rows(&db);
    let cancelling = ingress
        .cancel(&request.idempotency_key, job.revision)
        .unwrap();
    assert_eq!(cancelling.state, TaskLifecycle::Cancelling);
    let cancelled = repo
        .settle_cancel(
            &worker.lease(),
            &request.idempotency_key,
            cancelling.generation,
            cancelling.revision,
        )
        .unwrap();
    assert_eq!(cancelled.state, TaskLifecycle::Cancelled);
    assert_eq!(raw_rows(&db), raw);
    assert!(repo
        .resume(
            &worker.lease(),
            &request.idempotency_key,
            cancelled.revision
        )
        .is_err());
}

#[test]
fn unavailable_alignment_reading_draft_has_no_media_or_fabricated_timeline() {
    let root = folder();
    let db = root.join("state.sqlite");
    let sends = Arc::new(AtomicUsize::new(0));
    let mut app = assemble(defaults::sqlite(&db, Arc::new(Segments(sends.clone()))).unwrap());
    let (request, _) = setup(&root, "000000000923");
    let result = futures::executor::block_on(import_text_with_factory(
        &mut app,
        request,
        None,
        100,
        |_, _, _| panic!("reading draft must not create alignment provider"),
    ))
    .unwrap();
    assert!(app.course(&result.material_id).unwrap().reading_only);
    assert!(app.media_assets(&result.material_id).unwrap().is_none());
    assert_eq!(sends.load(Ordering::SeqCst), 0);
}

#[test]
fn unsupported_language_does_not_attach_audio_or_start_the_english_runtime() {
    let root = folder();
    let db = root.join("state.sqlite");
    let sends = Arc::new(AtomicUsize::new(0));
    let mut app = assemble(defaults::sqlite(&db, Arc::new(Segments(sends.clone()))).unwrap());
    let (mut request, config) = setup(&root, "000000000924");
    request.language = "zh".into();
    let result = futures::executor::block_on(import_text_with_factory(
        &mut app,
        request,
        Some(config),
        100,
        |_, _, _| panic!("unsupported language must not start the installed English CTC runtime"),
    ))
    .unwrap();
    assert!(app.course(&result.material_id).unwrap().reading_only);
    assert!(app.media_assets(&result.material_id).unwrap().is_none());
    assert_eq!(sends.load(Ordering::SeqCst), 0);
}
