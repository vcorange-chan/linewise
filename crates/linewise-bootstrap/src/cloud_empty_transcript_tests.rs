//! Empty file deliveries advance the existing cloud cursor, never fake speech.
use super::*;
use async_trait::async_trait;
use linewise_core::{
    course_batches::{CoursePreparationSpec, PreparationTranslationRecipe},
    ports::StoreBundle,
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    text_batch::{BatchTextRecipe, TextBatchCapability},
};
use linewise_providers::{transport::RawProvider, ProviderError};
use std::{
    io::{Seek, SeekFrom},
    sync::{atomic::AtomicUsize, Mutex},
};

struct Speech {
    empty: Vec<bool>,
    calls: AtomicUsize,
    originals: Mutex<Vec<(String, Vec<u8>)>>,
}
#[async_trait]
impl RawProvider for Speech {
    fn identity(&self) -> &str {
        "empty-cloud-controlled-speech"
    }
    async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let index = self.calls.fetch_add(1, Ordering::AcqRel);
        let cues = if self.empty[index] {
            vec![]
        } else {
            vec![serde_json::json!({"id":0,"start_ms":0,"end_ms":1000,
                "text":format!("Original delivery {index}."),"end_estimated":false,"words":[]})]
        };
        let raw = serde_json::to_vec(&serde_json::json!({"lang":"en","cues":cues})).unwrap();
        self.originals
            .lock()
            .unwrap()
            .push((task.into(), raw.clone()));
        Ok(raw)
    }
}
struct Text(AtomicUsize);
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        "empty-cloud-controlled-text"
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
    async fn send(&self, _: &str, raw: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::AcqRel);
        let request: serde_json::Value = serde_json::from_slice(raw).unwrap();
        assert_eq!(request["operation"], "process_referenced_text_batch_v1");
        let units = request["source_units"].as_array().unwrap();
        assert!(
            !units.is_empty(),
            "empty business windows must not reach text services"
        );
        let text = units
            .iter()
            .map(|unit| unit["text"].as_str().unwrap())
            .collect::<String>();
        Ok(serde_json::to_vec(&serde_json::json!({"schema_version":1,
            "source_binding":request["source_binding"],"pending_tail":null,
            "sentences":[{"source_range":{"start":0,"end":units.len()},
                "processed_text":text.trim(),"deleted_ranges":[],"translation":"Controlled translation."}]})).unwrap())
    }
}
fn fixture(empty: Vec<bool>, text_calls: usize) {
    let root = std::env::temp_dir().join(format!(
        "linewise-empty-cloud-{}-{}-{}",
        std::process::id(),
        unique_stamp(),
        text_calls
    ));
    std::fs::create_dir_all(&root).unwrap();
    let pcm = root.join("source.wav");
    // Tiny controlled PCM with real long source coordinates; no model/API.
    let sample_rate = 8u32;
    let duration_ms = empty.len() as u64 * 600_000;
    let bytes = (duration_ms / 1000) as u32 * sample_rate * 2;
    let mut file = std::fs::File::create(&pcm).unwrap();
    file.write_all(b"RIFF").unwrap();
    file.write_all(&(bytes + 36).to_le_bytes()).unwrap();
    file.write_all(b"WAVEfmt ").unwrap();
    file.write_all(&16u32.to_le_bytes()).unwrap();
    file.write_all(&1u16.to_le_bytes()).unwrap();
    file.write_all(&1u16.to_le_bytes()).unwrap();
    file.write_all(&sample_rate.to_le_bytes()).unwrap();
    file.write_all(&(sample_rate * 2).to_le_bytes()).unwrap();
    file.write_all(&2u16.to_le_bytes()).unwrap();
    file.write_all(&16u16.to_le_bytes()).unwrap();
    file.write_all(b"data").unwrap();
    file.write_all(&bytes.to_le_bytes()).unwrap();
    file.set_len(u64::from(bytes) + 44).unwrap();
    for index in 0..empty.len() {
        file.seek(SeekFrom::Start(
            44 + index as u64 * 600 * u64::from(sample_rate) * 2,
        ))
        .unwrap();
        file.write_all(&((index + 1) as i16).to_le_bytes()).unwrap();
    }
    drop(file);
    let hash = file_sha256(&pcm, &ProcessControl::default()).unwrap();
    let db: StoreBundle = linewise_storage::SqliteStores::memory().unwrap();
    let queue = db.queue.clone();
    let materials = db.materials.clone();
    let journal = db.checkpoints.clone();
    let text = Arc::new(Text(AtomicUsize::new(0)));
    let speech = Arc::new(Speech {
        empty: empty.clone(),
        calls: AtomicUsize::new(0),
        originals: Mutex::default(),
    });
    let mut app = App::new(db, text.clone());
    let key = "019a0000-0000-7000-8000-000000009977";
    let command = crate::processing_queue::ProcessingCommand::AudioPcm {
        request: crate::speech::AudioFileRequest {
            preparation: Some(CoursePreparationSpec {
                target_language: "zh".into(),
                translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
                text_batch_recipe: Some(BatchTextRecipe::ReferencedProcessedTextV6),
                batch_review: None,
            }),
            sentence_policy: None,
            idempotency_key: key.into(),
            pcm_path: pcm.clone(),
            language: "en".into(),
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
    let payload = serde_json::to_vec(&serde_json::json!({"version":1,"command":command,
        "recorded_text_batch_recipe":linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE,
        "semantic_tail_recipe":"hold_last_group_v1", "business_batch_window_recipe":"twenty_minutes_v1",
        "source_text_budget_recipe":"twenty_minute_joint_stream_v1"})).unwrap();
    queue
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
    let worker = queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "empty-cloud-worker".into(),
        ))
        .unwrap();
    let job = queue.claim_next(&worker).unwrap().unwrap();
    let _guard = app.enter_processing_progress(&job).unwrap();
    app.enable_course_batch_stages(CourseBatchPolicy::TenMinuteOriginalV1)
        .unwrap();
    let request = ProcessAudioRequest {
        idempotency_key: key.into(),
        audio_path: pcm.to_string_lossy().into_owned(),
        source_hash: hash,
        origin_hash: None,
        language: "en".into(),
        media_duration_ms: duration_ms,
    };
    for _ in 0..2 {
        let result = futures::executor::block_on(run(
            &mut app,
            request.clone(),
            speech.clone(),
            &job,
            CourseBatchPolicy::TenMinuteOriginalV1,
            &root.join("media"),
            &pcm,
            2,
            None,
        ));
        if empty.iter().all(|value| *value) {
            assert!(result
                .err()
                .unwrap()
                .to_string()
                .contains("asr.no_transcript"));
        } else {
            assert!(result.is_ok(), "{result:?}");
        }
    }
    assert_eq!(
        speech.calls.load(Ordering::Acquire),
        empty.len(),
        "resume must replay all saved deliveries"
    );
    assert_eq!(text.0.load(Ordering::Acquire), text_calls);
    let saved = materials.list().unwrap();
    assert_eq!(saved.len(), 1);
    let material = &saved[0];
    let cursor = app
        .course_batch_cursor(&material.material_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        (cursor.next_index, cursor.total_batches),
        (empty.len() as u64 / 2, empty.len() as u64 / 2)
    );
    for (index, is_empty) in empty.iter().enumerate() {
        let expected = format!("Original delivery {index}.");
        assert_eq!(
            material.raw.cues.iter().any(|cue| cue.text == expected),
            !*is_empty
        );
    }
    for (task, raw) in speech.originals.lock().unwrap().iter() {
        assert_eq!(journal.raw_response(task).unwrap().as_ref(), Some(raw));
        assert_eq!(
            journal.latest(task).unwrap().unwrap().response_hash,
            Some(content_hash(raw))
        );
    }
    let progress = queue.stage_progress(key).unwrap();
    let asr = progress
        .iter()
        .find(|row| row.measurement.stage == CourseBatchStage::Asr)
        .unwrap();
    assert_eq!(
        (asr.measurement.completed, asr.measurement.total),
        (duration_ms, Some(duration_ms))
    );
    if empty.iter().any(|value| !*value) && empty[empty.len() - 2..].iter().all(|value| *value) {
        // EOF with no new tail closes the existing course at the durable
        // business position; it does not create more text or another lesson.
        assert!(
            progress
                .iter()
                .any(|row| row.measurement.stage == CourseBatchStage::Translation),
            "fixture must exercise a real observed enhancement stage before EOF"
        );
        for stage in [
            CourseBatchStage::Verification,
            CourseBatchStage::Alignment,
            CourseBatchStage::Acoustic,
            CourseBatchStage::Cleanup,
            CourseBatchStage::Translation,
        ] {
            if let Some(row) = progress.iter().find(|row| row.measurement.stage == stage) {
                assert_eq!(row.measurement.status, StageActivity::Skipped);
                assert_eq!(
                    row.measurement.batch.as_ref().unwrap().index,
                    cursor.total_batches - 1
                );
                assert_eq!(
                    (row.measurement.completed, row.measurement.total),
                    (0, Some(0))
                );
                assert!(row.percent.is_none());
                assert!(row.text_stream.is_none());
            }
        }
        for stage in [CourseBatchStage::Publish, CourseBatchStage::Media] {
            let row = progress
                .iter()
                .find(|row| row.measurement.stage == stage)
                .unwrap();
            assert_eq!(row.measurement.status, StageActivity::Completed);
            assert_eq!(
                (row.measurement.completed, row.measurement.total),
                (cursor.total_batches, Some(cursor.total_batches))
            );
        }
    }
    std::fs::remove_dir_all(&root).unwrap();
}
#[test]
fn first_empty_delivery_then_spoken_delivery_continues() {
    fixture(vec![true, false], 1);
}
#[test]
fn first_empty_business_window_then_spoken_window_continues() {
    fixture(vec![true, true, false, false], 1);
}
#[test]
fn middle_empty_business_window_short_circuits_prefetch_and_keeps_cursor() {
    fixture(vec![false, false, true, true, false, false], 2);
}
#[test]
fn all_empty_deliveries_finish_with_no_transcript_and_replay_without_dispatch() {
    fixture(vec![true, true], 0);
}
#[test]
fn empty_eof_business_window_finishes_existing_publication_and_media_progress() {
    fixture(vec![false, false, true, true], 1);
}

#[test]
fn final_empty_delivery_after_speech_closes_the_last_business_window() {
    fixture(vec![false, true], 1);
}
