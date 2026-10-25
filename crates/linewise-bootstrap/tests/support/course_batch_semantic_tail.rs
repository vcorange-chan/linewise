//! Public queue coverage for semantic holdback; all ASR/text ports controlled.
use super::*;
use linewise_core::{
    course_batches::{CoursePreparationSpec, PreparationTranslationRecipe},
    text_batch::{BatchTextRecipe, TextBatchCapability},
};
use serde_json::{json, Value};
struct TailText {
    requests: Mutex<Vec<Value>>,
}
#[async_trait]
impl RawProvider for TailText {
    fn identity(&self) -> &str {
        "semantic-tail-queue-text"
    }
    fn supports_source_text_batch(&self, _: bool) -> bool {
        true
    }
    fn text_batch_capability(&self, mt: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: mt,
        })
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(request["operation"], "process_source_text_batch_v1");
        let source = request["source_text"].as_str().unwrap();
        let sentences = match source {
            "First complete sentence. Second complete sentence." => {
                vec!["First complete sentence.", "Second complete sentence."]
            }
            "Second complete sentence. Unfinished thought completed." => {
                vec!["Second complete sentence.", "Unfinished thought completed."]
            }
            "First complete sentence. Second complete sentence. Unfinished thought." => vec![
                "First complete sentence.",
                "Second complete sentence.",
                "Unfinished thought.",
            ],
            "Unfinished thought. continued to completion." => {
                vec!["Unfinished thought. continued to completion."]
            }
            other => panic!("unexpected semantic source fixture: {other}"),
        };
        self.requests.lock().unwrap().push(request);
        Ok(serde_json::to_vec(&json!({"schema_version":1,"sentences":sentences.into_iter().map(|text|json!({"source_text":text,"edit_script":null,"translation":format!("MT {text}")})).collect::<Vec<_>>()})).unwrap())
    }
}
fn tail_command(audio: &Path, n: u64) -> ProcessingCommand {
    let mut original = command(audio, n);
    if let ProcessingCommand::AudioPcm { request, .. } = &mut original {
        request.preparation = Some(CoursePreparationSpec {
            target_language: "zh".into(),
            translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
            batch_review: None,
            text_batch_recipe: Some(BatchTextRecipe::SemanticTextFirstV5),
        });
    }
    original
}
fn tail_app(root: &Path, text: Arc<TailText>, asr: Arc<dyn RawProvider>) -> App {
    let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), text.clone()).unwrap());
    app.replace_services(text, Some(asr));
    app
}
// These pre-existing regressions represent already-admitted ten-minute V5
// requests. New defaults must not silently change what they exercise. Seed a
// private pre-worker receipt with the two historically absent fields omitted.
fn seed_legacy_tail(
    root: &Path,
    text: Arc<TailText>,
    asr: Arc<dyn RawProvider>,
    command: ProcessingCommand,
) {
    let app = tail_app(root, text, asr);
    let job = QueueIngress::from_app(&app)
        .enqueue(command, 100, &ProcessControl::default())
        .unwrap();
    drop(app);
    let original = String::from_utf8(job.command.payload.clone()).unwrap();
    let bytes = original
        .replace(
            ",\"business_batch_window_recipe\":\"thirty_minutes_v1\"",
            "",
        )
        .replace(
            ",\"source_text_budget_recipe\":\"thirty_minute_joint_v1\"",
            "",
        )
        .into_bytes();
    let payload: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(payload.get("business_batch_window_recipe").is_none());
    assert!(payload.get("source_text_budget_recipe").is_none());
    let mut accepted = job.command;
    accepted.payload_hash = linewise_core::cachekey::content_hash(&bytes);
    accepted.payload = bytes;
    let db = rusqlite::Connection::open(root.join("state.sqlite")).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE processing_jobs SET command=?1 WHERE request_id=?2 AND state='queued'",
            rusqlite::params![serde_json::to_vec(&accepted).unwrap(), accepted.request_id]
        )
        .unwrap(),
        1
    );
}
#[test]
fn cloud_tail_retention_preserves_asr_clip_cursor_and_counts_each_received_cue_once() {
    let root = root();
    let audio = root.join("source.wav");
    write_audio(&audio);
    let (signal, read) = mpsc::channel();
    let (release, gate) = futures::channel::oneshot::channel();
    let asr = speech(Some(signal), Some(gate), false);
    let text = Arc::new(TailText {
        requests: Mutex::new(vec![]),
    });
    seed_legacy_tail(&root, text.clone(), asr.clone(), tail_command(&audio, 8901));
    let mut runtime = ProcessingRuntime::start(
        tail_app(&root, text.clone(), asr.clone()),
        "tail-cloud".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let original = tail_command(&audio, 8901);
    let job = handle
        .enqueue(original.clone(), 100, &ProcessControl::default())
        .unwrap();
    read.recv_timeout(Duration::from_secs(15)).unwrap();
    let id = published(&handle, &job.command.request_id);
    let first = futures::executor::block_on(async {
        handle
            .lock_app()
            .await
            .unwrap()
            .material(&id)
            .unwrap()
            .unwrap()
    });
    assert_eq!(first.raw.cues.len(), 1);
    assert_eq!(first.sentences.len(), 1);
    let progress = handle.stage_progress(&job.command.request_id).unwrap();
    let row = progress
        .iter()
        .find(|r| r.measurement.stage == linewise_core::course_batches::CourseBatchStage::Text)
        .unwrap();
    assert_eq!(
        (row.measurement.completed, row.measurement.total),
        (1, Some(2))
    );
    release.send(()).unwrap();
    let done = wait(&handle, &job.command.request_id);
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    let final_course = futures::executor::block_on(async {
        handle
            .lock_app()
            .await
            .unwrap()
            .material(&id)
            .unwrap()
            .unwrap()
    });
    assert_eq!(final_course.raw.cues.len(), 3);
    assert_eq!(final_course.sentences.len(), 3);
    assert_eq!(final_course.sentences[0], first.sentences[0]);
    let progress = handle.stage_progress(&job.command.request_id).unwrap();
    let row = progress
        .iter()
        .find(|r| r.measurement.stage == linewise_core::course_batches::CourseBatchStage::Text)
        .unwrap();
    assert_eq!(
        (row.measurement.completed, row.measurement.total),
        (3, Some(3)),
        "retained cue is not counted twice"
    );
    assert_eq!(
        asr.calls.load(Ordering::SeqCst),
        2,
        "semantic publication end must not reschedule ASR clips"
    );
    assert_eq!(text.requests.lock().unwrap().len(), 2);
    runtime.shutdown().unwrap();
    let mut cold = ProcessingRuntime::start(
        tail_app(&root, text.clone(), asr.clone()),
        "tail-cloud-cold".into(),
    )
    .unwrap();
    assert_eq!(
        cold.handle()
            .enqueue(original, 101, &ProcessControl::default())
            .unwrap()
            .state,
        TaskLifecycle::Completed
    );
    assert_eq!(asr.calls.load(Ordering::SeqCst), 2);
    assert_eq!(text.requests.lock().unwrap().len(), 2);
    cold.shutdown().unwrap();
}
#[test]
fn cloud_resume_recovers_unpublished_tail_from_originals_without_resending_unknown_asr() {
    let root = root();
    let audio = root.join("source.wav");
    write_audio(&audio);
    let asr = speech(None, None, true);
    let text = Arc::new(TailText {
        requests: Mutex::new(vec![]),
    });
    seed_legacy_tail(&root, text.clone(), asr.clone(), tail_command(&audio, 8902));
    let mut runtime = ProcessingRuntime::start(
        tail_app(&root, text.clone(), asr.clone()),
        "tail-unknown".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let job = handle
        .enqueue(tail_command(&audio, 8902), 100, &ProcessControl::default())
        .unwrap();
    let paused = wait(&handle, &job.command.request_id);
    assert_eq!(paused.state, TaskLifecycle::NeedsManual);
    let id = published(&handle, &job.command.request_id);
    runtime.shutdown().unwrap();
    let mut cold = ProcessingRuntime::start(
        tail_app(&root, text.clone(), asr.clone()),
        "tail-unknown-cold".into(),
    )
    .unwrap();
    let handle = cold.handle();
    let paused = handle.get(&job.command.request_id).unwrap().unwrap();
    handle
        .resume(&job.command.request_id, paused.revision)
        .unwrap();
    let again = wait(&handle, &job.command.request_id);
    assert_eq!(again.state, TaskLifecycle::NeedsManual);
    assert_eq!(
        asr.calls.load(Ordering::SeqCst),
        2,
        "saved first clip must replay; unknown second clip cannot be resent"
    );
    assert_eq!(
        text.requests.lock().unwrap().len(),
        1,
        "no fabricated next text input"
    );
    let retained = futures::executor::block_on(async {
        handle
            .lock_app()
            .await
            .unwrap()
            .material(&id)
            .unwrap()
            .unwrap()
    });
    assert_eq!(retained.raw.cues.len(), 1);
    assert_eq!(retained.sentences.len(), 1);
    cold.shutdown().unwrap();
}
#[test]
fn cloud_cancel_joins_prefetch_without_publishing_the_uncommitted_tail() {
    let root = root();
    let audio = root.join("source.wav");
    write_audio(&audio);
    let (signal, read) = mpsc::channel();
    let (_release, gate) = futures::channel::oneshot::channel();
    let asr = speech(Some(signal), Some(gate), false);
    let text = Arc::new(TailText {
        requests: Mutex::new(vec![]),
    });
    seed_legacy_tail(&root, text.clone(), asr.clone(), tail_command(&audio, 8903));
    let mut runtime = ProcessingRuntime::start(
        tail_app(&root, text.clone(), asr.clone()),
        "tail-cancel".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let job = handle
        .enqueue(tail_command(&audio, 8903), 100, &ProcessControl::default())
        .unwrap();
    read.recv_timeout(Duration::from_secs(15)).unwrap();
    let id = published(&handle, &job.command.request_id);
    let active = handle.get(&job.command.request_id).unwrap().unwrap();
    handle
        .cancel(&job.command.request_id, active.revision)
        .unwrap();
    assert_eq!(
        wait(&handle, &job.command.request_id).state,
        TaskLifecycle::Cancelled
    );
    let retained = futures::executor::block_on(async {
        handle
            .lock_app()
            .await
            .unwrap()
            .material(&id)
            .unwrap()
            .unwrap()
    });
    assert_eq!(retained.raw.cues.len(), 1);
    assert_eq!(text.requests.lock().unwrap().len(), 1);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 2);
    runtime.shutdown().unwrap();
}
struct WholeSpeech(AtomicUsize);
#[async_trait]
impl RawProvider for WholeSpeech {
    fn identity(&self) -> &str {
        "whole-asr-semantic-tail"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let _: LocalAsrRequest = serde_json::from_slice(bytes).unwrap();
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::to_vec(&Subtitle {
            lang: "en".into(),
            cues: vec![
                cue(0, 0, 1000, "First complete sentence."),
                cue(1, 590000, 591000, "Second complete sentence."),
                cue(2, 599000, 600000, "Unfinished thought."),
                cue(3, 600000, 601000, "continued to completion."),
            ],
        })
        .unwrap())
    }
}
#[test]
fn whole_recorded_asr_uses_actual_semantic_prefix_and_flushes_tail_at_eof() {
    let root = root();
    let audio = root.join("source.wav");
    write_audio(&audio);
    let asr = Arc::new(WholeSpeech(AtomicUsize::new(0)));
    let text = Arc::new(TailText {
        requests: Mutex::new(vec![]),
    });
    seed_legacy_tail(&root, text.clone(), asr.clone(), tail_command(&audio, 8904));
    let mut runtime = ProcessingRuntime::start(
        tail_app(&root, text.clone(), asr.clone()),
        "whole-tail".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let original = tail_command(&audio, 8904);
    let job = handle
        .enqueue(original.clone(), 100, &ProcessControl::default())
        .unwrap();
    let done = wait(&handle, &job.command.request_id);
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    let result: linewise_app::contract::CommandResult =
        serde_json::from_slice(&done.result.unwrap()).unwrap();
    let id = result.material_id;
    let material = futures::executor::block_on(async {
        handle
            .lock_app()
            .await
            .unwrap()
            .material(&id)
            .unwrap()
            .unwrap()
    });
    assert_eq!(material.raw.cues.len(), 4);
    assert_eq!(material.sentences.len(), 3);
    assert_eq!(
        material.sentences[2].raw_text,
        "Unfinished thought. continued to completion."
    );
    let requests = text.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["window"]["source_complete"], false);
    assert_eq!(requests[1]["window"]["source_complete"], true);
    drop(requests);
    assert_eq!(asr.0.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();
    let mut cold = ProcessingRuntime::start(
        tail_app(&root, text.clone(), asr.clone()),
        "whole-tail-cold".into(),
    )
    .unwrap();
    assert_eq!(
        cold.handle()
            .enqueue(original, 101, &ProcessControl::default())
            .unwrap()
            .state,
        TaskLifecycle::Completed
    );
    assert_eq!(asr.0.load(Ordering::SeqCst), 1);
    assert_eq!(text.requests.lock().unwrap().len(), 2);
    cold.shutdown().unwrap();
}
