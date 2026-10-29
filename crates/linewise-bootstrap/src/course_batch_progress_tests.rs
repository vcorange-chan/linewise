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

fn publication_fixture(nonempty: bool) -> (App, ProcessingJob, CourseBatchAppendMutation) {
    use linewise_core::{
        course_batch_publication::{CourseBatchPreparedMedia, CourseBatchRawEvidence},
        course_batches::{CoursePreparationSpec, PreparationTranslationRecipe},
        execution::{Checkpoint, SentenceAnalysis},
        text_batch::BatchTextRecipe,
        DispatchStep,
    };
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    let queue = stores.queue.clone();
    let payload = b"{}".to_vec();
    let command = NewProcessingJob {
        request_id: "019a0000-0000-7000-8000-000000009976".into(),
        operation: ProcessingOperation::AudioSource,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "receipt-progress-fixture".into(),
        file_envelope: None,
        created_at_ms: 1,
    };
    queue.enqueue(&command, None).unwrap();
    let worker = queue.start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
        "receipt-progress-worker".into(),
    )).unwrap();
    let job = queue.claim_next(&worker).unwrap().unwrap();
    let mut plan = CourseBatchPlan::new(content_hash(b"original-source"), command.service_identity, 1_200_000).unwrap();
    plan.preparation = Some(CoursePreparationSpec {
        target_language: String::new(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        text_batch_recipe: Some(BatchTextRecipe::EndpointProcessedTextV8),
        batch_review: None,
    });
    let raw = Subtitle { lang:"en".into(), cues: if nonempty { vec![SubtitleCue {
        id:0, start_ms:100, end_ms:900, end_estimated:false,
        text:"First original sentence.".into(), words:vec![],
    }] } else { vec![] } };
    let material = Material {
        material_id:plan.course_id().unwrap(), source_hash:plan.source_hash.clone(),
        processing_fingerprint:plan.id().unwrap(),
        sentences:if nonempty { linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap() } else { vec![] },
        raw:raw.clone(), linear:raw,
    };
    let analyses = material.sentence_ids().into_iter().map(|sentence_id| SentenceAnalysis {
        word_timing_policy:None, sentence_id, script:None, target_language:String::new(),
        translation:String::new(), translation_source_hash:None, fallback_reason:None,
    }).collect();
    let media = MediaAssets {
        acoustic_media_identity:None, acoustic_boundaries:None, source_media_path:None,
        material_id:material.material_id.clone(), raw_audio_path:"original.wav".into(),
        clean_audio_path:"original.wav".into(), rendered_sha256:content_hash(b"original-pcm"),
        contract:ProcessedAudioContract { source_pcm_samples:19_200_000, rendered_pcm_samples:19_200_000,
            sample_rate_hz:16_000, mute_spans:MuteSpans::default() },
    };
    let evidence = CourseBatchRawEvidence {
        task_id:"original-asr-evidence".into(), request_hash:content_hash(b"asr-request"), response_hash:content_hash(b"asr-response"),
    };
    for step in [DispatchStep::Dispatched, DispatchStep::Sent] {
        stores.checkpoints.save(&Checkpoint { task_id:evidence.task_id.clone(), request_hash:evidence.request_hash.clone(), step, response_hash:None }).unwrap();
    }
    stores.checkpoints.save_response(&Checkpoint {
        task_id:evidence.task_id.clone(), request_hash:evidence.request_hash.clone(),
        step:DispatchStep::ResponsePersisted, response_hash:Some(evidence.response_hash.clone()),
    }, b"asr-response").unwrap();
    let mutation = CourseBatchAppendMutation {
        parent_request_id:command.request_id, worker, generation:job.generation, plan,
        batch_index:0, expected_next_index:0, next_material:material, new_analyses:analyses,
        initial_media:Some(media.clone()), raw_evidence:vec![evidence], local_chunk_evidence:None,
        prepared_media:Some(CourseBatchPreparedMedia { expected_prefix:None, expected_media:media.clone(), next_media:media }),
    };
    (App::new(stores, Arc::new(linewise_providers::transport::UnconfiguredProvider)), job, mutation)
}

fn next_publication(app: &App, first: &CourseBatchAppendMutation, generation: u64) -> CourseBatchAppendMutation {
    let mut next = first.clone();
    next.generation = generation;
    next.batch_index = 1;
    next.expected_next_index = 1;
    next.initial_media = None;
    let mut suffix = first.next_material.clone();
    suffix.raw.cues[0].text = "Second original sentence.".into();
    suffix.raw.cues[0].start_ms = 600100;
    suffix.raw.cues[0].end_ms = 600900;
    suffix.linear = suffix.raw.clone();
    suffix.sentences = linewise_core::segment_cues(&suffix.raw.cues, &[vec![0]]).unwrap();
    next.next_material = linewise_core::text_batch::compose_prefix(first.next_material.clone(), suffix, false);
    next.new_analyses[0].sentence_id = next.next_material.sentence_ids()[1].clone();
    let prepared = next.prepared_media.as_mut().unwrap();
    prepared.expected_prefix = app.course_batch_snapshot(&next.next_material.material_id).unwrap();
    prepared.expected_media = app.media_assets(&next.next_material.material_id).unwrap().unwrap();
    prepared.next_media = prepared.expected_media.clone();
    next
}

fn assert_publication_count(app: &App, key: &str, expected: u64) {
    let progress = app.processing_queue_repo().stage_progress(key).unwrap();
    for stage in [CourseBatchStage::Publish, CourseBatchStage::Media] {
        let row = progress.iter().find(|p| p.measurement.stage == stage).unwrap();
        assert_eq!(row.measurement.completed, expected);
        assert_eq!(row.measurement.total, Some(2));
    }
}

#[test]
fn publication_receipt_restores_absolute_count_in_a_new_generation() {
    use linewise_core::processing_queue::{FailureKind, JobFailure};
    let (app, job, first) = publication_fixture(true);
    let guard = app.enter_processing_progress(&job).unwrap();
    publish_recorded_batch(&app, &first, &app.processing_progress_sink(), 1, 2).unwrap();
    assert_publication_count(&app, &first.parent_request_id, 1);
    drop(guard);
    let queue = app.processing_queue_repo();
    let failed = queue.fail(&first.worker, &first.parent_request_id, job.generation, job.revision,
        &JobFailure { kind:FailureKind::Manual, code:"fixture_pause".into(), task_id:None, details:None }).unwrap();
    let resumed = queue.resume(&first.worker, &first.parent_request_id, failed.revision).unwrap();
    assert_eq!(resumed.generation, 2);
    assert!(queue.stage_progress(&first.parent_request_id).unwrap().is_empty());
    let _guard = app.enter_processing_progress(&resumed).unwrap();
    let second = next_publication(&app, &first, resumed.generation);
    publish_recorded_batch(&app, &second, &app.processing_progress_sink(), 2, 2).unwrap();
    assert_publication_count(&app, &first.parent_request_id, 2);
    assert_eq!(app.course_batch_cursor(&first.next_material.material_id).unwrap().unwrap().next_index, 2);
}

#[test]
fn publication_receipt_replay_does_not_increment_the_progress_count() {
    let (app, job, first) = publication_fixture(true);
    let _guard = app.enter_processing_progress(&job).unwrap();
    let sink = app.processing_progress_sink();
    publish_recorded_batch(&app, &first, &sink, 1, 2).unwrap();
    publish_recorded_batch(&app, &first, &sink, 1, 2).unwrap();
    assert_publication_count(&app, &first.parent_request_id, 1);
    assert_eq!(app.course_batch_cursor(&first.next_material.material_id).unwrap().unwrap().next_index, 1);
}

#[test]
fn publication_held_only_window_does_not_report_a_learnable_publication() {
    let (app, job, held) = publication_fixture(false);
    let _guard = app.enter_processing_progress(&job).unwrap();
    publish_recorded_batch(&app, &held, &app.processing_progress_sink(), 0, 2).unwrap();
    let progress = app.processing_queue_repo().stage_progress(&held.parent_request_id).unwrap();
    assert!(!progress.iter().any(|p| matches!(p.measurement.stage, CourseBatchStage::Publish | CourseBatchStage::Media)));
    let cursor = app.course_batch_cursor(&held.next_material.material_id).unwrap().unwrap();
    assert_eq!((cursor.next_index,cursor.sentence_count), (1,0));
}

#[test]
fn failed_publication_reports_save_stage_without_replacing_completed_asr() {
    let (app, job, mut first) = publication_fixture(true);
    let _guard=app.enter_processing_progress(&job).unwrap();
    let sink=app.processing_progress_sink();
    report_committed(&sink,CourseBatchStage::Asr,StageActivity::Completed,1_200_000,1_200_000,ProgressBasis::WholeSource,ProgressUnit::AudioMs,1,2);
    first.next_material.sentences[0].end_ms=first.next_material.sentences[0].start_ms;
    assert!(publish_recorded_batch(&app,&first,&sink,1,2).is_err());
    let stages=app.processing_queue_repo().stage_progress(&first.parent_request_id).unwrap();
    assert!(stages.iter().any(|p|p.measurement.stage==CourseBatchStage::Publish && p.measurement.status==StageActivity::Failed));
    assert!(stages.iter().any(|p|p.measurement.stage==CourseBatchStage::Asr && p.measurement.status==StageActivity::Completed));
}
