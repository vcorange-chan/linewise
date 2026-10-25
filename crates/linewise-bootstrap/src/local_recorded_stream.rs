//! One native producer and a coalesced wake signal. All transcript truth stays
//! in the accepted chunk journal; notifications never carry or authorize work.
use super::*;
use crate::asr_chunks::AcceptedChunkReader;
use futures::StreamExt;
use linewise_core::{
    course_batch_publication::{CourseBatchLocalChunkEvidence, CourseBatchRawEvidence},
    ports::AsrChunkRepo,
};
use linewise_providers::transport::RawProvider;
use std::sync::Mutex;

struct WakeSink {
    target: Option<Arc<dyn StageProgressSink>>,
    wake: Mutex<futures_channel::mpsc::Sender<()>>,
}
impl WakeSink {
    fn notify(&self) {
        let _ = self
            .wake
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .try_send(());
    }
}
impl StageProgressSink for WakeSink {
    fn current_batch(&self, stage: CourseBatchStage) -> Option<linewise_core::course_batches::BatchPosition> {
        self.target.as_ref().and_then(|s|s.current_batch(stage))
    }
    fn report_text_stream(&self, update: linewise_core::text_stream::TextStreamUpdate) {
        if let Some(target) = &self.target { target.report_text_stream(update); }
    }

    fn persistence_failure_count(&self) -> u64 {
        self.target
            .as_ref()
            .map_or(0, |sink| sink.persistence_failure_count())
    }
    fn report(&self, m: MeasuredStageProgress) {
        let notify = m.stage == CourseBatchStage::Asr;
        if let Some(target) = &self.target {
            target.report(m);
        }
        if notify {
            self.notify();
        }
    }
    fn report_committed(&self, m: MeasuredStageProgress) {
        let notify = m.stage == CourseBatchStage::Asr;
        if let Some(target) = &self.target {
            target.report_committed(m);
        }
        if notify {
            self.notify();
        }
    }
}

struct Producer {
    chunks: Arc<dyn AsrChunkRepo>,
    parent_request_id: String,
    duration_ms: u64,
    progress: Option<Arc<dyn StageProgressSink>>,
    tasks: Vec<(String, String)>,
    reader: Option<AcceptedChunkReader>,
    wake: futures_channel::mpsc::Receiver<()>,
    result: Option<futures_channel::oneshot::Receiver<Result<RecordedAudioBatch, AppError>>>,
    thread: Option<JoinHandle<()>>,
    cancel: CancellationToken,
    finished: bool,
    failure: Option<AppError>,
    final_recorded: Option<RecordedAudioBatch>,
}
impl Drop for Producer {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.cancel.cancel();
            let _ = thread.join();
        }
    }
}
impl Producer {
    fn observe_exit(&mut self) -> Result<(), AppError> {
        let Some(receiver) = &mut self.result else {
            return Ok(());
        };
        let result = receiver
            .try_recv()
            .map_err(|_| AppError::Invalid("native ASR producer lost its result".into()))?;
        if let Some(result) = result {
            self.result = None;
            if self
                .thread
                .take()
                .is_some_and(|thread| thread.join().is_err())
            {
                return Err(AppError::Invalid(
                    "native ASR producer exited unexpectedly".into(),
                ));
            }
            match result {
                Ok(recorded) => {
                    self.final_recorded = Some(recorded);
                    if !self.cancel.is_cancelled() {
                        report_complete_asr(&self.progress, self.duration_ms);
                    }
                }
                Err(error) => self.failure = Some(error),
            };
            self.finished = true;
        }
        Ok(())
    }
}
pub(super) struct RecordedSource {
    pub subtitle: Subtitle,
    pub degraded_ranges: Vec<std::ops::Range<u64>>,
    pub evidence: Vec<CourseBatchRawEvidence>,
    pub local_chunk_evidence: Option<CourseBatchLocalChunkEvidence>,
    producer: Option<Producer>,
    ready_end_ms: u64,
    verified_final: bool,
}
fn chunk_error(error: crate::asr_chunks::ChunkError) -> AppError {
    match error {
        crate::asr_chunks::ChunkError::Storage(error) => AppError::Storage(error),
        crate::asr_chunks::ChunkError::Invalid(reason) => AppError::Invalid(reason.into()),
    }
}
impl RecordedSource {
    pub fn complete(recorded: RecordedAudioBatch) -> Self {
        Self {
            subtitle: recorded.subtitle,
            degraded_ranges: recorded.degraded_ranges,
            evidence: vec![recorded.evidence],
            local_chunk_evidence: None,
            producer: None,
            ready_end_ms: u64::MAX,
            verified_final: true,
        }
    }
    pub fn start(
        app: &App,
        asr: Arc<dyn RawProvider>,
        request: LocalAsrRequest,
        duration_ms: u64,
        parent_request_id: &str,
    ) -> Result<Self, AppError> {
        let bytes = serde_json::to_vec(&request).map_err(|e| AppError::Invalid(e.to_string()))?;
        let tasks = linewise_app::local_request_identity_candidates(asr.identity(), &bytes)?;
        let (wake, receiver) = futures_channel::mpsc::channel(1);
        let sink = Arc::new(WakeSink {
            target: app.processing_progress_sink(),
            wake: Mutex::new(wake),
        });
        let transcriber = app.audio_batch_transcriber(asr, Some(sink.clone()));
        let cancel = app.cancellation_token();
        let (send, result) = futures_channel::oneshot::channel();
        let language = request.language.clone();
        let thread = std::thread::Builder::new()
            .name("linewise-native-course-producer".into())
            .spawn(move || {
                let result =
                    futures::executor::block_on(transcriber.transcribe(request, duration_ms));
                let _ = send.send(result);
                sink.notify();
            })
            .map_err(|_| AppError::Invalid("cannot start native ASR producer".into()))?;
        Ok(Self {
            subtitle: Subtitle {
                lang: language,
                cues: Vec::new(),
            },
            degraded_ranges: Vec::new(),
            evidence: Vec::new(),
            local_chunk_evidence: None,
            ready_end_ms: 0,
            verified_final: false,
            producer: Some(Producer {
                chunks: app.accepted_asr_chunks(),
                parent_request_id: parent_request_id.into(),
                duration_ms,
                progress: app.processing_progress_sink(),
                tasks,
                reader: None,
                wake: receiver,
                result: Some(result),
                thread: Some(thread),
                cancel,
                finished: false,
                failure: None,
                final_recorded: None,
            }),
        })
    }
    pub fn is_live(&self) -> bool {
        self.producer.is_some()
    }
    pub async fn ensure(&mut self, end_ms: u64, last: bool) -> Result<(), AppError> {
        if end_ms <= self.ready_end_ms && (!last || self.verified_final) {
            return Ok(());
        }
        let Some(producer) = &mut self.producer else {
            return Ok(());
        };
        loop {
            producer.observe_exit()?;
            if producer.cancel.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            if producer.reader.is_none() {
                for (task, hash) in &producer.tasks {
                    if let Some(reader) =
                        AcceptedChunkReader::for_task(producer.chunks.clone(), task)
                            .map_err(chunk_error)?
                    {
                        // A complete cache owned by an older import is decoded
                        // through its existing stopped-execution checks. It is
                        // never re-labelled as this new parent's partial work.
                        if reader.plan().request_id != producer.parent_request_id {
                            continue;
                        }
                        if reader.plan().parent_request_hash != *hash {
                            return Err(AppError::Invalid(
                                "native ASR parent request changed".into(),
                            ));
                        }
                        producer.reader = Some(reader);
                        break;
                    }
                }
            }
            if let Some(reader) = &mut producer.reader {
                let plan = reader.plan();
                let wanted_frame = if last {
                    plan.total_frames
                } else {
                    (u128::from(end_ms) * u128::from(plan.sample_rate) / 1000)
                        .min(u128::from(plan.total_frames)) as u64
                };
                let wanted = wanted_frame.div_ceil(plan.chunk_frames).min(
                    plan.chunk_count()
                        .map_err(|e| AppError::Invalid(e.into()))?,
                );
                if reader.accepted_count().map_err(chunk_error)? >= wanted
                    && (!last || (producer.finished && producer.failure.is_none()))
                {
                    let next = reader.read_until(wanted).map_err(chunk_error)?;
                    self.subtitle.cues.extend(next.subtitle.cues);
                    self.degraded_ranges.extend(next.degraded_ranges);
                    self.local_chunk_evidence = Some(next.evidence);
                    self.ready_end_ms = end_ms;
                    if last {
                        let final_recorded = producer.final_recorded.take().ok_or_else(|| {
                            AppError::Invalid("native ASR final response missing".into())
                        })?;
                        if final_recorded.subtitle != self.subtitle {
                            return Err(AppError::Invalid(
                                "native ASR streamed prefix differs from final response".into(),
                            ));
                        }
                        self.verified_final = true;
                        // Whole response exists now, but earlier batches retain
                        // their exact accepted-prefix evidence and fingerprints.
                    }
                    return Ok(());
                }
            } else if producer.finished {
                // Controlled/legacy complete providers can still use the same
                // consumer; no partial work is claimed without a chunk journal.
                if let Some(error) = producer.failure.take() {
                    return Err(error);
                }
                let recorded = producer
                    .final_recorded
                    .take()
                    .ok_or_else(|| AppError::Invalid("native ASR evidence missing".into()))?;
                self.subtitle = recorded.subtitle;
                self.degraded_ranges = recorded.degraded_ranges;
                self.evidence = vec![recorded.evidence];
                self.ready_end_ms = u64::MAX;
                self.verified_final = true;
                return Ok(());
            }
            if producer.finished {
                return Err(producer.failure.take().unwrap_or_else(|| {
                    AppError::Invalid("native ASR accepted prefix incomplete".into())
                }));
            }
            producer.wake.next().await.ok_or_else(|| {
                AppError::Invalid("native ASR producer notification closed".into())
            })?;
        }
    }
}

#[cfg(all(test, feature = "factory-sqlite"))]
#[path = "local_recorded_stream_tests.rs"]
mod tests;

#[cfg(test)]
mod committed_progress_tests {
    use super::*;
    use futures::FutureExt;
    struct Target {
        normal: AtomicU64,
        committed: AtomicU64,
    }
    impl StageProgressSink for Target {
        fn report(&self, _: MeasuredStageProgress) {
            self.normal.fetch_add(1, Ordering::AcqRel);
        }
        fn report_committed(&self, _: MeasuredStageProgress) {
            self.committed.fetch_add(1, Ordering::AcqRel);
        }
    }
    #[test]
    fn native_wake_wrapper_preserves_committed_semantics_and_notification() {
        let target = Arc::new(Target {
            normal: AtomicU64::new(0),
            committed: AtomicU64::new(0),
        });
        let (send, mut recv) = futures_channel::mpsc::channel(1);
        let sink = WakeSink {
            target: Some(target.clone()),
            wake: Mutex::new(send),
        };
        sink.report_committed(MeasuredStageProgress {
            stage: CourseBatchStage::Asr,
            status: StageActivity::Running,
            basis: ProgressBasis::WholeSource,
            unit: ProgressUnit::AudioMs,
            completed: 30000,
            total: Some(630000),
            batch: None,
        });
        assert_eq!(target.normal.load(Ordering::Acquire), 0);
        assert_eq!(target.committed.load(Ordering::Acquire), 1);
        assert_eq!(recv.next().now_or_never(), Some(Some(())));
    }
}
