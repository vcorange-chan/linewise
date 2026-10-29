//! Shared public queue: controlled file ASR, real SQLite, no model/API.
use super::*;
use linewise_core::{
    course_batches::{CoursePreparationSpec, PreparationTranslationRecipe},
    text_batch::{BatchTextRecipe, TextBatchCapability},
};
use serde_json::{json, Value};
struct ThirtySpeech {
    requests: Mutex<Vec<LocalAsrRequest>>,
    unknown_fourth: bool,
    cancel_fourth: bool,
    entered_fourth: Option<mpsc::Sender<()>>,
}
#[async_trait]
impl RawProvider for ThirtySpeech {
    fn identity(&self) -> &str {
        "thirty-safe-asr-fixture"
    }
    fn course_batch_policy(&self) -> Option<CourseBatchPolicy> {
        Some(CourseBatchPolicy::TenMinuteOriginalV1)
    }
    async fn send(&self, task: &str, b: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.send_detailed_with_context(
            task,
            b,
            ProviderExecutionContext {
                cancelled: Arc::new(AtomicBool::new(false)),
                progress: None,
            },
        )
        .await
        .map_err(|f| f.error)
    }
    async fn send_detailed_with_context(
        &self,
        task: &str,
        b: &[u8],
        context: ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderFailure> {
        let r: LocalAsrRequest = serde_json::from_slice(b).unwrap();
        let wav = wav::inspect(Path::new(&r.audio_path)).unwrap();
        assert!(wav.duration_ms() <= 600_000);
        assert!(std::fs::metadata(&r.audio_path).unwrap().len() < 25_000_000);
        let i = {
            let mut requests = self.requests.lock().unwrap();
            let i = requests.len();
            requests.push(r.clone());
            i
        };
        if i == 3 && self.unknown_fourth {
            return Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            }
            .into());
        }
        if i == 3 && self.cancel_fourth {
            if let Some(signal) = &self.entered_fourth {
                let _ = signal.send(());
            }
            while !context.cancelled.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            return Err(ProviderError::Cancelled.into());
        }
        let duration = wav.duration_ms();
        Ok(serde_json::to_vec(&Subtitle {
            lang: r.language,
            cues: vec![
                cue(0, 0, duration / 2, &format!("Opening segment {i}.")),
                cue(1, duration / 2, duration, &format!("Tail segment {i}.")),
            ],
        })
        .unwrap())
    }
}
struct ThirtyText {
    requests: Mutex<Vec<Value>>,
}
#[async_trait]
impl RawProvider for ThirtyText {
    fn identity(&self) -> &str {
        "thirty-joint-text-fixture"
    }
    fn supports_source_text_batch(&self, _: bool) -> bool {
        true
    }
    fn text_batch_capability(&self, _: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: true,
        })
    }
    async fn send(&self, _: &str, b: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let r: Value = serde_json::from_slice(b).unwrap();
        assert_eq!(r["operation"], "process_source_text_batch_v1");
        assert_eq!(r["window"]["budget_recipe"], "thirty_minute_joint_v1");
        let sentences = r["source_text"]
            .as_str()
            .unwrap()
            .split_inclusive('.')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| json!({"source_text":s,"edit_script":null,"translation":format!("MT {s}")}))
            .collect::<Vec<_>>();
        self.requests.lock().unwrap().push(r);
        Ok(serde_json::to_vec(&json!({"schema_version":1,"sentences":sentences})).unwrap())
    }
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        if self.0.starts_with(std::env::temp_dir())
            && self
                .0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("linewise-batch-")
        {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
fn large_audio(path: &Path) {
    use std::io::{Seek, SeekFrom, Write};
    let frames = 5_400_000u32 * 8;
    let size = frames * 2;
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(size + 36).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap();
    f.write_all(&1u16.to_le_bytes()).unwrap();
    f.write_all(&1u16.to_le_bytes()).unwrap();
    f.write_all(&8000u32.to_le_bytes()).unwrap();
    f.write_all(&16000u32.to_le_bytes()).unwrap();
    f.write_all(&2u16.to_le_bytes()).unwrap();
    f.write_all(&16u16.to_le_bytes()).unwrap();
    f.write_all(b"data").unwrap();
    f.write_all(&size.to_le_bytes()).unwrap();
    f.set_len(u64::from(size) + 44).unwrap();
    // A silent sparse file would make all ten-minute clip hashes identical.
    // Different controlled PCM must back different fake transcripts; production
    // content caching is correct to reuse truly identical audio.
    for i in 0..9u64 {
        f.seek(SeekFrom::Start(44 + i * 600_000 * 8 * 2)).unwrap();
        f.write_all(&((i + 1) as i16).to_le_bytes()).unwrap();
    }
    f.sync_all().unwrap();
}
fn setup(root: &Path, speech: Arc<ThirtySpeech>, text: Arc<ThirtyText>) -> App {
    let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), text.clone()).unwrap());
    app.replace_services(text, Some(speech));
    app
}
fn thirty_command(audio: &Path, n: u64) -> ProcessingCommand {
    let mut cmd = command(audio, n);
    if let ProcessingCommand::AudioPcm { request, .. } = &mut cmd {
        request.preparation = Some(CoursePreparationSpec {
            target_language: "zh".into(),
            translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
            batch_review: None,
            text_batch_recipe: Some(BatchTextRecipe::SemanticTextFirstV5),
        });
    }
    cmd
}
fn wait_thirty(
    handle: &ProcessingHandle,
    key: &str,
) -> linewise_core::processing_queue::ProcessingJob {
    let handle = handle.clone();
    let key = key.to_owned();
    let (send, recv) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(futures::executor::block_on(handle.wait(&key)));
    });
    recv.recv_timeout(Duration::from_secs(120))
        .unwrap()
        .unwrap()
}
fn published_thirty(handle: &ProcessingHandle, key: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(id) = handle.display(key).unwrap().material_id {
            return id;
        }
        assert!(
            Instant::now() < deadline,
            "controlled long-file publication timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn complete_source() -> String {
    (0..9)
        .flat_map(|i| {
            [
                format!("Opening segment {i}."),
                format!("Tail segment {i}."),
            ]
        })
        .collect::<Vec<_>>()
        .join(" ")
}
#[test]
fn ninety_minute_new_cloud_job_joins_nine_safe_inputs_into_three_same_course_publications() {
    let temp = Temp(root());
    let path = temp.0.join("source.wav");
    large_audio(&path);
    let asr = Arc::new(ThirtySpeech {
        requests: Mutex::new(vec![]),
        unknown_fourth: false,
        cancel_fourth: false,
        entered_fourth: None,
    });
    let text = Arc::new(ThirtyText {
        requests: Mutex::new(vec![]),
    });
    let mut runtime = ProcessingRuntime::start(
        setup(&temp.0, asr.clone(), text.clone()),
        "thirty-success".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let command = thirty_command(&path, 9901);
    let job = handle
        .enqueue(command.clone(), 100, &ProcessControl::default())
        .unwrap();
    let payload: Value = serde_json::from_slice(&job.command.payload).unwrap();
    assert_eq!(payload["business_batch_window_recipe"], "thirty_minutes_v1");
    assert_eq!(
        payload["source_text_budget_recipe"],
        "thirty_minute_joint_v1"
    );
    assert_eq!(
        wait_thirty(&handle, &job.command.request_id).state,
        TaskLifecycle::Completed
    );
    let id = published_thirty(&handle, &job.command.request_id);
    futures::executor::block_on(async {
        let app = handle.lock_app().await.unwrap();
        let material = app.material(&id).unwrap().unwrap();
        let cursor = app.course_batch_cursor(&id).unwrap().unwrap();
        assert_eq!((cursor.next_index, cursor.total_batches), (3, 3));
        assert_eq!(material.raw.cues.len(), 18);
        assert_eq!(
            material
                .raw
                .cues
                .iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            complete_source()
        );
        assert_eq!(material.sentences.len(), 18);
    });
    assert_eq!(asr.requests.lock().unwrap().len(), 9);
    let text_requests = text.requests.lock().unwrap();
    assert_eq!(text_requests.len(), 3);
    assert_eq!(
        text_requests
            .iter()
            .map(|r| r["window"]["source_complete"].as_bool().unwrap())
            .collect::<Vec<_>>(),
        vec![false, false, true]
    );
    drop(text_requests);
    runtime.shutdown().unwrap();
    let mut cold = ProcessingRuntime::start(
        setup(&temp.0, asr.clone(), text.clone()),
        "thirty-cold".into(),
    )
    .unwrap();
    let h = cold.handle();
    h.enqueue(command, 100, &ProcessControl::default()).unwrap();
    assert_eq!(
        wait_thirty(&h, &job.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(asr.requests.lock().unwrap().len(), 9);
    assert_eq!(text.requests.lock().unwrap().len(), 3);
    cold.shutdown().unwrap();
}
#[test]
fn thirty_minute_resume_replays_three_saved_inputs_and_never_resends_unknown_fourth() {
    let temp = Temp(root());
    let path = temp.0.join("source.wav");
    large_audio(&path);
    let asr = Arc::new(ThirtySpeech {
        requests: Mutex::new(vec![]),
        unknown_fourth: true,
        cancel_fourth: false,
        entered_fourth: None,
    });
    let text = Arc::new(ThirtyText {
        requests: Mutex::new(vec![]),
    });
    let mut runtime = ProcessingRuntime::start(
        setup(&temp.0, asr.clone(), text.clone()),
        "thirty-unknown".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let job = handle
        .enqueue(thirty_command(&path, 9902), 100, &ProcessControl::default())
        .unwrap();
    assert_eq!(
        wait_thirty(&handle, &job.command.request_id).state,
        TaskLifecycle::NeedsManual
    );
    let id = published_thirty(&handle, &job.command.request_id);
    runtime.shutdown().unwrap();
    let mut cold = ProcessingRuntime::start(
        setup(&temp.0, asr.clone(), text.clone()),
        "thirty-unknown-cold".into(),
    )
    .unwrap();
    let h = cold.handle();
    let old = h.get(&job.command.request_id).unwrap().unwrap();
    h.resume(&job.command.request_id, old.revision).unwrap();
    assert_eq!(
        wait_thirty(&h, &job.command.request_id).state,
        TaskLifecycle::NeedsManual
    );
    assert_eq!(asr.requests.lock().unwrap().len(), 4);
    assert_eq!(text.requests.lock().unwrap().len(), 1);
    futures::executor::block_on(async {
        let app = h.lock_app().await.unwrap();
        let material = app.material(&id).unwrap().unwrap();
        assert_eq!(material.raw.cues.len(), 5);
        assert_eq!(app.course_batch_cursor(&id).unwrap().unwrap().next_index, 1);
    });
    cold.shutdown().unwrap();
}
#[test]
fn thirty_minute_cancel_joins_active_subrequest_and_keeps_committed_prefix() {
    let temp = Temp(root());
    let path = temp.0.join("source.wav");
    large_audio(&path);
    let (entered_fourth, fourth_read) = mpsc::channel();
    let asr = Arc::new(ThirtySpeech {
        requests: Mutex::new(vec![]),
        unknown_fourth: false,
        cancel_fourth: true,
        entered_fourth: Some(entered_fourth),
    });
    let text = Arc::new(ThirtyText {
        requests: Mutex::new(vec![]),
    });
    let mut runtime = ProcessingRuntime::start(
        setup(&temp.0, asr.clone(), text.clone()),
        "thirty-cancel".into(),
    )
    .unwrap();
    let h = runtime.handle();
    let job = h
        .enqueue(thirty_command(&path, 9903), 100, &ProcessControl::default())
        .unwrap();
    let id = published_thirty(&h, &job.command.request_id);
    fourth_read.recv_timeout(Duration::from_secs(120)).unwrap();
    let active = h.get(&job.command.request_id).unwrap().unwrap();
    h.cancel(&job.command.request_id, active.revision).unwrap();
    assert_eq!(
        wait_thirty(&h, &job.command.request_id).state,
        TaskLifecycle::Cancelled
    );
    assert_eq!(asr.requests.lock().unwrap().len(), 4);
    assert_eq!(text.requests.lock().unwrap().len(), 1);
    futures::executor::block_on(async {
        let app = h.lock_app().await.unwrap();
        assert_eq!(app.material(&id).unwrap().unwrap().raw.cues.len(), 5);
    });
    runtime.shutdown().unwrap();
}

struct CurrentTwentyText {
    requests: Mutex<Vec<Value>>,
}
#[async_trait]
impl RawProvider for CurrentTwentyText {
    fn identity(&self) -> &str {
        "current-twenty-joint-text-fixture"
    }
    fn supports_source_text_batch(&self, _: bool) -> bool {
        true
    }
    fn text_batch_capability(&self, _: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: true,
        })
    }
    async fn send(&self, _: &str, b: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let r: Value = serde_json::from_slice(b).unwrap();
        assert_eq!(r["operation"], "process_source_text_batch_v1");
        assert_eq!(r["window"]["budget_recipe"], "twenty_minute_joint_stream_v1");
        let sentences = r["source_text"]
            .as_str()
            .unwrap()
            .split_inclusive('.')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| json!({"source_text":s,"edit_script":null,"translation":format!("MT {s}")}))
            .collect::<Vec<_>>();
        self.requests.lock().unwrap().push(r);
        Ok(serde_json::to_vec(&json!({"schema_version":1,"sentences":sentences})).unwrap())
    }
}

#[test]
fn current_twenty_minute_new_course_instance_publishes_replays_and_stays_separate() {
    let temp = Temp(root());
    let audio = temp.0.join("source.wav");
    large_audio(&audio);
    let asr = Arc::new(ThirtySpeech { requests: Mutex::new(vec![]), unknown_fourth: false, cancel_fourth: false, entered_fourth: None });
    let text = Arc::new(CurrentTwentyText { requests: Mutex::new(vec![]) });
    let mut app = assemble(defaults::sqlite(temp.0.join("state.sqlite"), text.clone()).unwrap());
    app.replace_services(text.clone(), Some(asr.clone()));
    let mut runtime = ProcessingRuntime::start(app, "current-course-instance".into()).unwrap();
    let handle = runtime.handle();
    let cmd = thirty_command(&audio, 19901);
    let first = handle.enqueue(cmd.clone(), 100, &ProcessControl::default()).unwrap();
    let payload: Value = serde_json::from_slice(&first.command.payload).unwrap();
    assert_eq!(payload["business_batch_window_recipe"], "twenty_minutes_v1");
    assert_eq!(payload["course_instance_recipe"], "request_scoped_v1");
    assert_eq!(wait_thirty(&handle, &first.command.request_id).state, TaskLifecycle::Completed);
    let first_id = published_thirty(&handle, &first.command.request_id);
    futures::executor::block_on(async {
        let app = handle.lock_app().await.unwrap();
        let cursor = app.course_batch_cursor(&first_id).unwrap().unwrap();
        assert_eq!((cursor.next_index, cursor.total_batches), (5, 5));
        assert_eq!(app.material(&first_id).unwrap().unwrap().raw.cues.len(), 18);
    });
    let calls = text.requests.lock().unwrap().len();
    handle.enqueue(cmd, 100, &ProcessControl::default()).unwrap();
    assert_eq!(wait_thirty(&handle, &first.command.request_id).state, TaskLifecycle::Completed);
    assert_eq!(text.requests.lock().unwrap().len(), calls);
    let second = handle.enqueue(thirty_command(&audio, 19902), 101, &ProcessControl::default()).unwrap();
    assert_eq!(wait_thirty(&handle, &second.command.request_id).state, TaskLifecycle::Completed);
    let second_id = published_thirty(&handle, &second.command.request_id);
    assert_ne!(first_id, second_id);
    assert_eq!(asr.requests.lock().unwrap().len(), 9);
    futures::executor::block_on(async {
        let app = handle.lock_app().await.unwrap();
        assert!(app.material(&first_id).unwrap().is_some());
        assert!(app.material(&second_id).unwrap().is_some());
    });
    runtime.shutdown().unwrap();
}
