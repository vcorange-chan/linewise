//! Real SQLite + controlled provider gates, never real API/model/GUI.
use super::*;
use async_trait::async_trait;
use futures_channel::oneshot;
use linewise_core::{
    course_batches::{CoursePreparationSpec, PreparationTranslationRecipe},
    ports::StoreBundle,
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    text_batch::{BatchTextRecipe, TextBatchCapability},
};
use linewise_providers::{
    transport::{ProviderExecutionContext, ProviderFailure, RawProvider},
    ProviderError,
};
use std::{
    io::{Seek, SeekFrom},
    sync::{
        atomic::{AtomicBool, AtomicUsize},
        mpsc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

struct Speech {
    calls: AtomicUsize,
    empty: Vec<bool>,
    unknown: bool,
    terminal_index: Option<(usize, bool)>,
    parse_failure_index: Option<usize>,
    block_index: Option<usize>,
    entered: mpsc::Sender<usize>,
    cancelled: mpsc::Sender<()>,
    exit_gate: Arc<(Mutex<bool>, Condvar)>,
    originals: Mutex<Vec<(String, Vec<u8>)>>,
}
#[async_trait]
impl RawProvider for Speech {
    fn identity(&self) -> &str {
        "independent-controlled-asr-v1"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        unreachable!()
    }
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        if let Some(index) = self.parse_failure_index {
            let value: serde_json::Value = serde_json::from_slice(raw).unwrap();
            if value["cues"][0]["text"] == format!("Original delivery {index}.") {
                return Err("asr.invalid_timing".into());
            }
        }
        Ok(raw.to_vec())
    }
    async fn send_detailed_with_context(
        &self,
        task: &str,
        _: &[u8],
        context: ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderFailure> {
        let index = self.calls.fetch_add(1, Ordering::AcqRel);
        self.entered.send(index).unwrap();
        if self.block_index == Some(index) {
            let timeout = Instant::now() + Duration::from_secs(10);
            while !context.cancelled.load(Ordering::Acquire) && Instant::now() < timeout {
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(
                context.cancelled.load(Ordering::Acquire),
                "owner must cancel the producer"
            );
            self.cancelled.send(()).unwrap();
            let (lock, signal) = &*self.exit_gate;
            let released = lock.lock().unwrap();
            let (released, _) = signal
                .wait_timeout_while(released, Duration::from_secs(10), |v| !*v)
                .unwrap();
            assert!(*released, "controlled real-exit gate not released");
            return Err(ProviderError::Cancelled.into());
        }
        if self.terminal_index == Some((index, true)) {
            return Err(ProviderError::Cancelled.into());
        }
        if self.unknown || self.terminal_index == Some((index, false)) {
            return Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            }
            .into());
        }
        let cues = if self.empty[index] {
            vec![]
        } else {
            vec![
                serde_json::json!({"id":0,"start_ms":0,"end_ms":1000,"text":format!("Original delivery {index}."),"words":[]}),
            ]
        };
        let raw = serde_json::to_vec(&serde_json::json!({"lang":"en","cues":cues})).unwrap();
        self.originals
            .lock()
            .unwrap()
            .push((task.into(), raw.clone()));
        Ok(raw)
    }
}
struct Text {
    calls: AtomicUsize,
    gate: Mutex<Option<oneshot::Receiver<()>>>,
    entered: mpsc::Sender<()>,
    fail: bool,
    panic: bool,
}
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        "independent-controlled-text-v1"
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
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        let gate = self.gate.lock().unwrap().take();
        if let Some(gate) = gate {
            self.entered.send(()).unwrap();
            let _ = gate.await;
        }
        assert!(!self.panic, "controlled consumer panic");
        if self.fail {
            return Err(ProviderError::Cancelled);
        }
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let units = input["source_units"].as_array().unwrap();
        assert!(
            !units.is_empty(),
            "empty business window must skip the model"
        );
        let text = units
            .iter()
            .map(|u| u["text"].as_str().unwrap())
            .collect::<String>();
        Ok(serde_json::to_vec(&serde_json::json!({"schema_version":1,"source_binding":input["source_binding"],
            "sentences":[{"source_range":{"start":0,"end":units.len()},"processed_text":text.trim(),"deleted_ranges":[],"translation":"Controlled translation."}],"pending_tail":null})).unwrap())
    }
}
struct Fixture {
    root: PathBuf,
    app: App,
    stores: StoreBundle,
    job: ProcessingJob,
    request: ProcessAudioRequest,
    speech: Arc<Speech>,
    text: Arc<Text>,
}
struct Gates {
    release_text: Option<oneshot::Sender<()>>,
    text_entered: mpsc::Receiver<()>,
    asr_entered: mpsc::Receiver<usize>,
    asr_cancelled: mpsc::Receiver<()>,
    exit_gate: Arc<(Mutex<bool>, Condvar)>,
    cancel: CancellationToken,
}
impl Gates {
    fn release_text(&mut self) {
        if let Some(send) = self.release_text.take() {
            let _ = send.send(());
        }
    }
    fn release_asr_exit(&self) {
        let (lock, signal) = &*self.exit_gate;
        *lock.lock().unwrap() = true;
        signal.notify_all();
    }
}
impl Drop for Gates {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.release_text();
        self.release_asr_exit();
    }
}
fn copy_stores(s: &StoreBundle) -> StoreBundle {
    StoreBundle {
        checkpoints: s.checkpoints.clone(),
        materials: s.materials.clone(),
        idempotency: s.idempotency.clone(),
        learning: s.learning.clone(),
        queue: s.queue.clone(),
        native_stages: s.native_stages.clone(),
        asr_chunks: s.asr_chunks.clone(),
    }
}
fn fixture(
    empty: Vec<bool>,
    block_index: Option<usize>,
    fail: bool,
    panic: bool,
    unknown: bool,
) -> (Fixture, Gates) {
    let root = PathBuf::from(
        "D:/Projects/Linewise-artifacts/validation/independent-asr-producer-20261026",
    )
    .join(format!("fixture-{}-{}", std::process::id(), unique_stamp()));
    std::fs::create_dir_all(&root).unwrap();
    let pcm = root.join("source.wav");
    let duration_ms = empty.len() as u64 * 600_000;
    let rate = 8u32;
    let bytes = (duration_ms / 1000) as u32 * rate * 2;
    let mut file = std::fs::File::create(&pcm).unwrap();
    file.write_all(b"RIFF").unwrap();
    file.write_all(&(bytes + 36).to_le_bytes()).unwrap();
    file.write_all(b"WAVEfmt ").unwrap();
    file.write_all(&16u32.to_le_bytes()).unwrap();
    file.write_all(&1u16.to_le_bytes()).unwrap();
    file.write_all(&1u16.to_le_bytes()).unwrap();
    file.write_all(&rate.to_le_bytes()).unwrap();
    file.write_all(&(rate * 2).to_le_bytes()).unwrap();
    file.write_all(&2u16.to_le_bytes()).unwrap();
    file.write_all(&16u16.to_le_bytes()).unwrap();
    file.write_all(b"data").unwrap();
    file.write_all(&bytes.to_le_bytes()).unwrap();
    file.set_len(u64::from(bytes) + 44).unwrap();
    for index in 0..empty.len() {
        file.seek(SeekFrom::Start(
            44 + index as u64 * 600 * u64::from(rate) * 2,
        ))
        .unwrap();
        file.write_all(&((index + 1) as i16).to_le_bytes()).unwrap();
    }
    drop(file);
    let hash = file_sha256(&pcm, &ProcessControl::default()).unwrap();
    let stores = linewise_storage::SqliteStores::open(root.join("state.sqlite")).unwrap();
    let (asr_send, asr_entered) = mpsc::channel();
    let (cancel_send, asr_cancelled) = mpsc::channel();
    let exit_gate = Arc::new((Mutex::new(false), Condvar::new()));
    let speech = Arc::new(Speech {
        calls: AtomicUsize::new(0),
        empty,
        unknown,
        terminal_index: None,
        parse_failure_index: None,
        block_index,
        entered: asr_send,
        cancelled: cancel_send,
        exit_gate: exit_gate.clone(),
        originals: Mutex::default(),
    });
    let (release_text, text_gate) = oneshot::channel();
    let (text_send, text_entered) = mpsc::channel();
    let text = Arc::new(Text {
        calls: AtomicUsize::new(0),
        gate: Mutex::new(Some(text_gate)),
        entered: text_send,
        fail,
        panic,
    });
    let app = App::new(copy_stores(&stores), text.clone());
    let key = "019a0000-0000-7000-8000-000000005512";
    let command = crate::processing_queue::ProcessingCommand::AudioPcm {
        request: crate::speech::AudioFileRequest {
            idempotency_key: key.into(),
            pcm_path: pcm.clone(),
            language: "en".into(),
            sentence_policy: None,
            preparation: Some(CoursePreparationSpec {
                target_language: "zh".into(),
                translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
                text_batch_recipe: Some(BatchTextRecipe::ReferencedProcessedTextV6),
                batch_review: None,
            }),
        },
        config: crate::speech::WhisperConfig {
            executable: "".into(),
            ffmpeg: "".into(),
            ffprobe_path: None,
            model_dir: root.clone(),
            model: "unused".into(),
            job_root: root.join("jobs"),
            runtime: None,
            offline_alignment: None,
        },
    };
    let payload=serde_json::to_vec(&serde_json::json!({"version":1,"command":command,
        "file_speech":{"kind":"cloud","identity":speech.identity()},"course_batch_policy":"ten_minute_original_v1",
        "cloud_asr_scheduling_recipe":"independent_sealed_deliveries_v1",
        "recorded_text_batch_recipe":linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE,
        "semantic_tail_recipe":"hold_last_group_v1","business_batch_window_recipe":"twenty_minutes_v1","source_text_budget_recipe":"twenty_minute_joint_stream_v1"})).unwrap();
    stores
        .queue
        .enqueue(
            &NewProcessingJob {
                request_id: key.into(),
                operation: ProcessingOperation::AudioPcm,
                payload_hash: content_hash(&payload),
                payload,
                service_identity: text.identity().into(),
                file_envelope: None,
                created_at_ms: 1,
            },
            None,
        )
        .unwrap();
    let worker = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "independent-test-worker".into(),
        ))
        .unwrap();
    let job = stores.queue.claim_next(&worker).unwrap().unwrap();
    let request = ProcessAudioRequest {
        idempotency_key: key.into(),
        audio_path: pcm.to_string_lossy().into_owned(),
        source_hash: hash,
        origin_hash: None,
        language: "en".into(),
        media_duration_ms: duration_ms,
    };
    let gates = Gates {
        release_text: Some(release_text),
        text_entered,
        asr_entered,
        asr_cancelled,
        exit_gate,
        cancel: app.cancellation_token(),
    };
    (
        Fixture {
            root,
            app,
            stores,
            job,
            request,
            speech,
            text,
        },
        gates,
    )
}
impl Fixture {
    fn run(&mut self) -> Result<CommandResult, AppError> {
        let _scope = self.app.enter_processing_progress(&self.job).unwrap();
        self.app
            .enable_course_batch_stages(CourseBatchPolicy::TenMinuteOriginalV1)
            .unwrap();
        futures::executor::block_on(run(
            &mut self.app,
            self.request.clone(),
            self.speech.clone(),
            &self.job,
            CourseBatchPolicy::TenMinuteOriginalV1,
            &self.root.join("media"),
            Path::new(&self.request.audio_path),
            2,
            None,
        ))
    }
    fn saved_raw_count(&self) -> usize {
        let connection = rusqlite::Connection::open(self.root.join("state.sqlite")).unwrap();
        connection
            .query_row("select count(*) from raw_responses", [], |row| row.get(0))
            .unwrap()
    }
}
#[test]
fn independent_asr_all_saved_and_100_percent_while_first_text_gate_is_closed() {
    let (mut f, mut gates) = fixture(vec![false; 6], None, false, false, false);
    let mut legacy = f.job.clone();
    let mut payload: serde_json::Value = serde_json::from_slice(&legacy.command.payload).unwrap();
    payload
        .as_object_mut()
        .unwrap()
        .remove("cloud_asr_scheduling_recipe");
    legacy.command.payload = serde_json::to_vec(&payload).unwrap();
    legacy.command.payload_hash = content_hash(&legacy.command.payload);
    assert_eq!(
        semantic_processing_identity(&legacy, legacy.command.service_identity.clone()).unwrap(),
        semantic_processing_identity(&f.job, f.job.command.service_identity.clone()).unwrap(),
        "scheduling must not change business/native scope identity"
    );
    let queue = f.stores.queue.clone();
    let job = f.job.clone();
    let speech = f.speech.clone();
    let root = f.root.clone();
    let worker = std::thread::spawn(move || {
        let result = f.run();
        (f, result)
    });
    gates
        .text_entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let connection = rusqlite::Connection::open(root.join("state.sqlite")).unwrap();
        let saved: usize = connection
            .query_row("select count(*) from raw_responses", [], |r| r.get(0))
            .unwrap();
        let stages = queue.stage_progress(&job.command.request_id).unwrap();
        if saved == 6
            && stages.iter().any(|r| {
                r.measurement.stage == CourseBatchStage::Asr
                    && r.measurement.status == StageActivity::Completed
            })
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "all ASR must finish without releasing text"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(speech.calls.load(Ordering::Acquire), 6);
    let asr = queue
        .stage_progress(&job.command.request_id)
        .unwrap()
        .into_iter()
        .find(|r| r.measurement.stage == CourseBatchStage::Asr)
        .unwrap();
    assert_eq!(
        (asr.measurement.completed, asr.measurement.total),
        (3_600_000, Some(3_600_000))
    );
    gates.release_text();
    let (f, result) = worker.join().unwrap();
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(
        f.speech.calls.load(Ordering::Acquire),
        6,
        "consumer is replay-only"
    );
    assert_eq!(
        f.saved_raw_count(),
        9,
        "six ASR + three joint text originals"
    );
    assert_eq!(f.text.calls.load(Ordering::Acquire), 3);
    let latest = f
        .stores
        .queue
        .stage_progress(&f.job.command.request_id)
        .unwrap();
    assert_eq!(
        latest
            .iter()
            .find(|r| r.measurement.stage == CourseBatchStage::Asr)
            .unwrap()
            .measurement
            .status,
        StageActivity::Completed
    );
}
fn exit_fixture(consumer_failure: bool, panic: bool) {
    let (mut f, mut gates) = fixture(vec![false; 6], Some(2), consumer_failure, panic, false);
    let queue = f.stores.queue.clone();
    let lease = f.job.worker.clone().unwrap();
    let mut next = f.job.command.clone();
    next.request_id = "019a0000-0000-7000-8000-000000005513".into();
    next.created_at_ms += 1;
    let mut payload: serde_json::Value = serde_json::from_slice(&next.payload).unwrap();
    payload["command"]["audio_pcm"]["request"]["idempotency_key"] =
        serde_json::json!(next.request_id);
    next.payload = serde_json::to_vec(&payload).unwrap();
    next.payload_hash = content_hash(&next.payload);
    queue.enqueue(&next, None).unwrap();
    let returned = Arc::new(AtomicBool::new(false));
    let returned2 = returned.clone();
    let worker = std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.run()));
        returned2.store(true, Ordering::Release);
        (f, result)
    });
    gates
        .text_entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    while gates
        .asr_entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        != 2
    {}
    if consumer_failure || panic {
        gates.release_text();
    } else {
        gates.cancel.cancel();
        gates.release_text();
    }
    gates
        .asr_cancelled
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert!(
        !returned.load(Ordering::Acquire),
        "owning run / next job must wait for real ASR exit"
    );
    assert!(
        queue.claim_next(&lease).unwrap().is_none(),
        "queued successor cannot claim while current producer has not exited"
    );
    gates.release_asr_exit();
    let (f, result) = worker.join().unwrap();
    if panic {
        assert!(result.is_err());
    } else {
        assert!(result.unwrap().is_err());
    }
    assert_eq!(
        f.speech.calls.load(Ordering::Acquire),
        3,
        "no later delivery after cancel/error"
    );
}
#[test]
fn independent_cancel_waits_for_both_lines_actual_exit() {
    exit_fixture(false, false);
}
#[test]
fn independent_consumer_failure_stops_and_awaits_producer() {
    exit_fixture(true, false);
}
#[test]
fn independent_consumer_panic_stops_and_awaits_producer() {
    exit_fixture(false, true);
}
#[test]
fn independent_empty_business_window_skips_text_and_resume_reuses_saved_originals() {
    let (mut f, mut gates) = fixture(vec![true, true, false, false], None, false, false, false);
    gates.release_text();
    {
        let result = f.run();
        assert!(result.is_ok(), "{result:?}");
    }
    {
        let result = f.run();
        assert!(result.is_ok(), "{result:?}");
    }
    assert_eq!(f.speech.calls.load(Ordering::Acquire), 4);
    assert_eq!(f.text.calls.load(Ordering::Acquire), 1);
    assert_eq!(f.saved_raw_count(), 5);
}
#[test]
fn independent_unknown_original_is_not_resent_on_resume() {
    let (mut f, mut gates) = fixture(vec![false; 4], None, false, false, true);
    gates.release_text();
    assert!(f.run().is_err());
    f.app.cancellation_token().reset();
    assert!(f.run().is_err());
    assert_eq!(f.speech.calls.load(Ordering::Acquire), 1);
    assert_eq!(f.text.calls.load(Ordering::Acquire), 0);
    assert_eq!(f.saved_raw_count(), 0);
}

#[test]
fn independent_producer_saved_originals_can_be_resumed_before_any_text_consumption() {
    let (mut f, mut gates) = fixture(vec![false; 4], None, false, false, false);
    let counters = Arc::new(Counters::default());
    let template = InputSpec {
        pcm: f.request.audio_path.clone().into(),
        pcm_hash: f.request.source_hash.clone(),
        folder: f
            .root
            .join("media/batch-inputs")
            .join(cloud_delivery_folder_id(&f.request.source_hash, f.speech.identity()).unwrap()),
        language: "en".into(),
        start_ms: 0,
        end_ms: 600_000,
        index: 0,
        count: 4,
        source_ms: 2_400_000,
        transcriber: f.app.audio_batch_transcriber(f.speech.clone(), None),
        replay_only: false,
        complete_delivery: true,
        cancel: f.app.cancellation_token(),
        progress: None,
        counters,
    };
    let schedule = CloudDeliverySchedule {
        source_ms: 2_400_000,
        business_ms: 1_200_000,
        delivery_ms: 600_000,
    };
    let producer = SealedInputProducer::start(template, schedule, 0).unwrap();
    futures::executor::block_on(producer.finish(false)).unwrap();
    assert_eq!(f.saved_raw_count(), 4);
    assert_eq!(f.text.calls.load(Ordering::Acquire), 0);
    gates.release_text();
    {
        let result = f.run();
        assert!(result.is_ok(), "{result:?}");
    }
    assert_eq!(
        f.speech.calls.load(Ordering::Acquire),
        4,
        "resume may only read complete saved ASR"
    );
    assert_eq!(f.text.calls.load(Ordering::Acquire), 2);
}
#[test]
fn independent_valid_high_rate_pcm_schedule_over_24_is_not_rejected() {
    let (f, _gates) = fixture(vec![false; 4], None, false, false, false);
    let plan =
        CourseBatchPlan::new("a".repeat(64), "high-rate-fixture".into(), 14_400_000).unwrap();
    let mut business = plan.clone();
    business.target_window_ms = 1_200_000;
    let delivery = cloud_delivery_plan(&business, "original-asr-identity".into(), true, 44_100 * 2);
    let schedule = CloudDeliverySchedule::new(&business, &delivery);
    assert!(schedule.count() > 24);
    assert_eq!(
        schedule.end_ms(schedule.count() - 1).unwrap(),
        plan.duration_ms
    );
    let cancel = CancellationToken::default();
    cancel.cancel();
    // Pure valid high-rate coordinates; pre-cancel proves startup accepts >24
    // without allocating a giant slot/spec vector or touching large PCM/model IO.
    let template = InputSpec {
        pcm: "unused-high-rate.wav".into(),
        pcm_hash: "b".repeat(64),
        folder: f.root.join("unused"),
        language: "en".into(),
        start_ms: 0,
        end_ms: schedule.end_ms(0).unwrap(),
        index: 0,
        count: schedule.count(),
        source_ms: plan.duration_ms,
        transcriber: f.app.audio_batch_transcriber(f.speech.clone(), None),
        replay_only: false,
        complete_delivery: true,
        cancel,
        progress: None,
        counters: Arc::new(Counters::default()),
    };
    let producer = SealedInputProducer::start(template, schedule, 0).unwrap();
    futures::executor::block_on(producer.finish(true)).unwrap();
    assert_eq!(f.speech.calls.load(Ordering::Acquire), 0);
}

fn assert_early_asr_terminal_observation(cancelled: bool, parse_failure: bool) {
    let (mut f, mut gates) = fixture(vec![false; 6], None, false, false, false);
    let speech = Arc::get_mut(&mut f.speech).unwrap();
    if parse_failure {
        speech.parse_failure_index = Some(2);
    } else {
        speech.terminal_index = Some((2, cancelled));
    }
    let queue = f.stores.queue.clone();
    let lease = f.job.worker.clone().unwrap();
    let job = f.job.clone();
    let speech = f.speech.clone();
    let text = f.text.clone();
    let root = f.root.clone();
    let mut next = f.job.command.clone();
    next.request_id = "019a0000-0000-7000-8000-000000005513".into();
    next.created_at_ms += 1;
    let mut payload: serde_json::Value = serde_json::from_slice(&next.payload).unwrap();
    payload["command"]["audio_pcm"]["request"]["idempotency_key"] =
        serde_json::json!(next.request_id);
    next.payload = serde_json::to_vec(&payload).unwrap();
    next.payload_hash = content_hash(&next.payload);
    queue.enqueue(&next, None).unwrap();
    let returned = Arc::new(AtomicBool::new(false));
    let returned2 = returned.clone();
    let worker = std::thread::spawn(move || {
        let result = f.run();
        returned2.store(true, Ordering::Release);
        (f, result)
    });
    gates
        .text_entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    let expected = if cancelled {
        StageActivity::Stopped
    } else {
        StageActivity::Failed
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let terminal = loop {
        if let Some(row) = queue
            .stage_progress(&job.command.request_id)
            .unwrap()
            .into_iter()
            .find(|row| {
                row.measurement.stage == CourseBatchStage::Asr && row.measurement.status == expected
            })
        {
            break row.measurement;
        }
        assert!(
            Instant::now() < deadline,
            "ASR terminal observation must persist while text gate stays closed"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(
        (terminal.completed, terminal.total),
        (1_200_000, Some(3_600_000))
    );
    assert_eq!(terminal.basis, ProgressBasis::WholeSource);
    assert_eq!(terminal.unit, ProgressUnit::AudioMs);
    assert_eq!(terminal.batch, Some(BatchPosition { index: 2, total: 6 }));
    assert_eq!(
        speech.calls.load(Ordering::Acquire),
        3,
        "no later ASR after error/unknown result"
    );
    assert_eq!(
        text.calls.load(Ordering::Acquire),
        1,
        "usable earlier text remains in flight"
    );
    assert!(
        !gates.cancel.is_cancelled(),
        "observing ASR failure must not cancel the text consumer"
    );
    assert!(
        !returned.load(Ordering::Acquire),
        "text owner must remain active until its gate returns"
    );
    assert!(
        queue.claim_next(&lease).unwrap().is_none(),
        "terminal ASR observation must not release the active job slot"
    );
    let connection = rusqlite::Connection::open(root.join("state.sqlite")).unwrap();
    let saved: usize = connection
        .query_row("select count(*) from raw_responses", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        saved,
        if parse_failure { 3 } else { 2 },
        "complete originals survive parsing failure; unknown/cancelled responses are absent"
    );
    drop(connection);
    gates.release_text();
    let (mut f, result) = worker.join().unwrap();
    assert!(result.is_err());
    assert_eq!(f.speech.calls.load(Ordering::Acquire), 3);
    if !cancelled {
        f.app.cancellation_token().reset();
        assert!(f.run().is_err());
        assert_eq!(
            f.speech.calls.load(Ordering::Acquire),
            3,
            "unknown or saved-invalid ASR must not resend on resume"
        );
    }
}
#[test]
fn independent_asr_failure_is_saved_before_waiting_text_returns() {
    assert_early_asr_terminal_observation(false, false);
}
#[test]
fn independent_asr_stopped_is_saved_before_waiting_text_returns() {
    assert_early_asr_terminal_observation(true, false);
}
#[test]
fn independent_asr_parse_failure_is_saved_before_waiting_text_returns() {
    assert_early_asr_terminal_observation(false, true);
}
