//! Controlled delivery completion against the real owner/batch-fenced projection.
use super::*;
use async_trait::async_trait;
use linewise_core::{
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    text_stream::{TextStreamPhase, TextStreamSnapshot, TextStreamUpdate},
    SubtitleCue,
};
use linewise_providers::{
    transport::{ProviderExecutionContext, ProviderFailure, RawProvider},
    ProviderError,
};
use std::sync::{mpsc, Mutex};

struct GatedSpeech {
    entered: mpsc::Sender<()>,
    release: Mutex<Option<futures_channel::oneshot::Receiver<()>>>,
}
#[async_trait]
impl RawProvider for GatedSpeech {
    fn identity(&self) -> &str {
        "controlled-delivery-progress-v1"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        unreachable!("the transcriber must preserve its observation context")
    }
    async fn send_detailed_with_context(
        &self,
        _: &str,
        bytes: &[u8],
        context: ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderFailure> {
        if let Some(sink) = context.progress {
            sink.report_committed(MeasuredStageProgress {
                stage: CourseBatchStage::Upload,
                status: StageActivity::Completed,
                basis: ProgressBasis::ReceivedInput,
                unit: ProgressUnit::Bytes,
                completed: 100,
                total: Some(100),
                batch: None,
            });
        }
        self.entered.send(()).unwrap();
        let release = self.release.lock().unwrap().take().unwrap();
        release.await.unwrap();
        let request: LocalAsrRequest = serde_json::from_slice(bytes).unwrap();
        Ok(serde_json::to_vec(&Subtitle {
            lang: request.language,
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 1000,
                end_estimated: false,
                text: "One controlled original sentence.".into(),
                words: vec![],
            }],
        })
        .unwrap())
    }
}
fn stream(sequence: u64, phase: TextStreamPhase) -> TextStreamUpdate {
    TextStreamUpdate {
        snapshot: TextStreamSnapshot {
            call_id: "current-business-text".into(),
            sequence,
            started_at_ms: 100,
            model: "controlled-model".into(),
            stage: CourseBatchStage::Text,
            batch: Some(BatchPosition { index: 1, total: 3 }),
            phase,
            elapsed_ms: sequence * 10,
            received_bytes: sequence,
            received_sentences: 0,
            error: None,
        },
        raw: vec![sequence as u8],
        sentences: vec![],
    }
}
fn run_delivery(complete_delivery: bool) {
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    let queue = stores.queue.clone();
    let payload = br#"{"course_batch_policy":"ten_minute_original_v1"}"#.to_vec();
    let command = NewProcessingJob {
        request_id: "019a0000-0000-7000-8000-000000009975".into(),
        operation: ProcessingOperation::AudioPcm,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "controlled-services".into(),
        file_envelope: None,
        created_at_ms: 100,
    };
    queue.enqueue(&command, None).unwrap();
    let worker = queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "controlled-progress-worker".into(),
        ))
        .unwrap();
    let job = queue.claim_next(&worker).unwrap().unwrap();
    let (entered, receiving) = mpsc::channel();
    let (release, gate) = futures_channel::oneshot::channel();
    let provider = Arc::new(GatedSpeech {
        entered,
        release: Mutex::new(Some(gate)),
    });
    let app = crate::assemble(crate::WiringSpec {
        stores,
        provider: provider.clone(),
    });
    let _guard = app.enter_processing_progress(&job).unwrap();
    let progress = app.processing_progress_sink().unwrap();
    progress.report_committed(MeasuredStageProgress {
        stage: CourseBatchStage::Text,
        status: StageActivity::Running,
        basis: ProgressBasis::ReceivedInput,
        unit: ProgressUnit::Items,
        completed: 4,
        total: Some(6),
        batch: Some(BatchPosition { index: 1, total: 3 }),
    });
    let root = std::env::temp_dir().join(format!(
        "linewise-delivery-progress-{}-{}-{complete_delivery}",
        std::process::id(),
        unique_stamp()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let pcm = root.join("source.wav");
    let size = 128_000u32;
    let mut wav = std::fs::File::create(&pcm).unwrap();
    wav.write_all(b"RIFF").unwrap();
    wav.write_all(&(size + 36).to_le_bytes()).unwrap();
    wav.write_all(b"WAVEfmt ").unwrap();
    wav.write_all(&16u32.to_le_bytes()).unwrap();
    wav.write_all(&1u16.to_le_bytes()).unwrap();
    wav.write_all(&1u16.to_le_bytes()).unwrap();
    wav.write_all(&8000u32.to_le_bytes()).unwrap();
    wav.write_all(&16000u32.to_le_bytes()).unwrap();
    wav.write_all(&2u16.to_le_bytes()).unwrap();
    wav.write_all(&16u16.to_le_bytes()).unwrap();
    wav.write_all(b"data").unwrap();
    wav.write_all(&size.to_le_bytes()).unwrap();
    wav.set_len(u64::from(size) + 44).unwrap();
    wav.sync_all().unwrap();
    drop(wav);
    let pcm_hash = file_sha256(&pcm, &ProcessControl::default()).unwrap();
    let counters = Arc::new(Counters::default());
    counters.recognized.store(5000, Ordering::Release);
    counters.received.store(6, Ordering::Release);
    counters.text_done.store(4, Ordering::Release);
    let asr_progress = Arc::new(BatchSink {
        target: progress.clone(),
        counters: counters.clone(),
        start_ms: 5000,
        end_ms: 6000,
        source_ms: 8000,
        batch: BatchPosition { index: 5, total: 8 },
    });
    let pending = start(InputSpec {
        pcm,
        pcm_hash,
        folder: root.join("slices"),
        language: "en".into(),
        start_ms: 5000,
        end_ms: 6000,
        index: 5,
        count: 8,
        source_ms: 8000,
        transcriber: app.audio_batch_transcriber(provider, Some(asr_progress)),
        replay_only: false,
        complete_delivery,
        cancel: app.cancellation_token(),
        progress: Some(progress.clone()),
        counters: counters.clone(),
    })
    .unwrap();
    receiving
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    // Text is observed while the detached next-delivery ASR call is held.
    progress.report_text_stream(stream(1, TextStreamPhase::Waiting));
    release.send(()).unwrap();
    let recorded = futures::executor::block_on(pending.receive()).unwrap();
    assert_eq!(recorded.recorded.subtitle.cues.len(), 1);
    progress.report_text_stream(stream(2, TextStreamPhase::Thinking));
    let rows = queue.stage_progress(&command.request_id).unwrap();
    let text = rows
        .iter()
        .find(|v| v.measurement.stage == CourseBatchStage::Text)
        .unwrap();
    if complete_delivery {
        assert_eq!(
            text.measurement.batch,
            Some(BatchPosition { index: 1, total: 3 })
        );
        assert_eq!(
            (text.measurement.completed, text.measurement.total),
            (4, Some(6))
        );
        let thinking = text.text_stream.as_ref().unwrap();
        assert_eq!(thinking.sequence, 2);
        assert_eq!(thinking.phase, TextStreamPhase::Thinking);
        assert_eq!(thinking.batch, Some(BatchPosition { index: 1, total: 3 }));
        assert_eq!(progress.persistence_failure_count(), 0);
    } else {
        assert_eq!(
            text.measurement.batch,
            Some(BatchPosition { index: 5, total: 8 })
        );
        assert_eq!(
            (text.measurement.completed, text.measurement.total),
            (4, Some(7))
        );
    }
    for stage in [CourseBatchStage::Asr, CourseBatchStage::Upload] {
        let row = rows.iter().find(|v| v.measurement.stage == stage).unwrap();
        assert_eq!(
            (row.measurement.completed, row.measurement.total),
            (6000, Some(8000))
        );
        assert_eq!(
            row.measurement.batch,
            Some(BatchPosition { index: 5, total: 8 })
        );
    }
    assert_eq!(counters.received.load(Ordering::Acquire), 7);
    assert_eq!(
        queue.get(&command.request_id).unwrap().unwrap().revision,
        job.revision
    );
    std::fs::remove_dir_all(&root).unwrap();
}
#[test]
fn next_sealed_cloud_delivery_preserves_current_business_text_stream() {
    run_delivery(true);
}
#[test]
fn legacy_cloud_delivery_keeps_received_input_text_progress() {
    run_delivery(false);
}
