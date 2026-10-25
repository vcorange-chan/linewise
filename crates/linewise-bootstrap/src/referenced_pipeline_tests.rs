//! Existing queue + real SQLite, controlled text gates. No real ASR or API.
use super::*;
use async_trait::async_trait;
use futures::channel::oneshot;
use linewise_core::{
    course_batches::{
        BatchReviewMode, BatchReviewSpec, BatchReviewThinkingRecipe, CoursePreparationSpec,
        PreparationTranslationRecipe,
    },
    ports::StoreBundle,
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use std::io::{Seek, SeekFrom};
use std::sync::{atomic::AtomicUsize, mpsc, Mutex};
use std::time::{Duration, Instant};
struct Asr {
    cloud: bool,
    calls: AtomicUsize,
    pending_windows: usize,
}
#[async_trait]
impl RawProvider for Asr {
    fn identity(&self) -> &str {
        "referenced-controlled-asr"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let index = self.calls.fetch_add(1, Ordering::AcqRel);
        let segments = if !self.cloud {
            serde_json::json!([
            {"start":0,"end":1,"text":"First complete.","words":[]},
            {"start":599,"end":600,"text":"Tail clause","words":[]},
            {"start":600,"end":601,"text":"continues.","words":[]}])
        } else if index == 0 {
            serde_json::json!([{"start":0,"end":1,"text":"First complete.","words":[]}])
        } else if index == 1 {
            serde_json::json!([{"start":599,"end":600,"text":"Tail clause","words":[]}])
        } else if index == 2 {
            serde_json::json!([{"start":0,"end":1,"text":"continues.","words":[]}])
        } else {
            serde_json::json!([{"start":599,"end":600,"text":"Final complete.","words":[]}])
        };
        let segments = if self.pending_windows == 2 {
            serde_json::json!([
            {"start":0,"end":1,"text":"Unfinished beginning","words":[]},
            {"start":599,"end":600,"text":"Tail clause","words":[]},
            {"start":600,"end":601,"text":"continues.","words":[]}])
        } else if self.pending_windows == 3 {
            serde_json::json!([
            {"start":0,"end":1,"text":"Unfinished beginning","words":[]},
            {"start":599,"end":600,"text":"Tail clause","words":[]},
            {"start":600,"end":601,"text":"still unfinished","words":[]},
            {"start":1200,"end":1201,"text":"continues.","words":[]}])
        } else {
            segments
        };
        let cues = segments
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(id, segment)| {
                serde_json::json!({
            "id":id,"start_ms":segment["start"].as_u64().unwrap()*1000,
            "end_ms":segment["end"].as_u64().unwrap()*1000,"end_estimated":false,
            "text":segment["text"],"words":[]})
            })
            .collect::<Vec<_>>();
        Ok(serde_json::to_vec(&serde_json::json!({"lang":"en","cues":cues})).unwrap())
    }
}
struct Text {
    calls: AtomicUsize,
    reviews: AtomicUsize,
    release_review: Mutex<Option<oneshot::Sender<()>>>,
    await_review: Mutex<Option<oneshot::Receiver<()>>>,
    await_primary: Mutex<Option<oneshot::Receiver<()>>>,
    entered: mpsc::Sender<()>,
    review_failure: bool,
    pending_windows: usize,
}
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        "referenced-controlled-text"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    fn supports_source_text_batch(&self, _: bool) -> bool {
        true
    }
    fn text_batch_capability(
        &self,
        mt: bool,
    ) -> Option<linewise_core::text_batch::TextBatchCapability> {
        Some(linewise_core::text_batch::TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: mt,
        })
    }
    async fn send(&self, _: &str, raw: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let value: serde_json::Value = serde_json::from_slice(raw).unwrap();
        let operation = value["operation"].as_str().unwrap();
        let response = match operation {
            "process_referenced_text_batch_v1" => {
                let index = self.calls.fetch_add(1, Ordering::AcqRel);
                if index == 1 {
                    // Review 0 cannot complete before primary 1 has entered.
                    self.release_review
                        .lock()
                        .unwrap()
                        .take()
                        .unwrap()
                        .send(())
                        .unwrap();
                    self.entered.send(()).unwrap();
                    let wait = self.await_primary.lock().unwrap().take().unwrap();
                    wait.await.unwrap();
                }
                let units = value["source_units"].as_array().unwrap();
                let mut start = 0;
                let mut sentences = vec![];
                for (index, unit) in units.iter().enumerate() {
                    if unit["text"].as_str().unwrap().contains('.') {
                        let text: String = units[start..=index]
                            .iter()
                            .map(|u| u["text"].as_str().unwrap())
                            .collect();
                        sentences.push(serde_json::json!({"source_range":{"start":start,"end":index+1},
                            "processed_text":text.trim(),"deleted_ranges":[],"translation":format!("译文:{}",text.trim())}));
                        start = index + 1;
                    }
                }
                let pending = if start < units.len() {
                    Some(serde_json::json!({"start":start,"end":units.len()}))
                } else {
                    None
                };
                serde_json::json!({"schema_version":1,"source_binding":value["source_binding"],
                    "sentences":sentences,"pending_tail":pending})
            }
            "review_referenced_text_batch_v1" => {
                let index = self.reviews.fetch_add(1, Ordering::AcqRel);
                if index == 0 {
                    if self.pending_windows == 0 {
                        assert!(
                            value["source_units"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .all(|unit| !unit["text"].as_str().unwrap().contains("Tail")),
                            "review must own only frozen prefix"
                        );
                    }
                    let wait = self.await_review.lock().unwrap().take().unwrap();
                    wait.await.unwrap();
                }
                if self.review_failure {
                    return Err(ProviderError::RejectedPermanent {
                        code: 400,
                        detail: "controlled optional review failure".into(),
                    });
                }
                serde_json::json!({"schema_version":1,"source_binding":value["source_binding"],
                    "sentences":value["processor_plan"],"pending_tail":null})
            }
            operation => panic!("V6 cannot issue legacy operation {operation}"),
        };
        Ok(serde_json::to_vec(&response).unwrap())
    }
}
struct GateGuard {
    primary: Option<oneshot::Sender<()>>,
    text: Arc<Text>,
}
impl GateGuard {
    fn release(&mut self) {
        if let Some(gate) = self.text.release_review.lock().unwrap().take() {
            let _ = gate.send(());
        }
        if let Some(gate) = self.primary.take() {
            let _ = gate.send(());
        }
    }
}
impl Drop for GateGuard {
    fn drop(&mut self) {
        self.release();
    }
}
fn stores(s: &StoreBundle) -> StoreBundle {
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
fn fixture(cancel: bool, review_failure: bool, cloud: bool, pending_windows: usize) {
    let root =
        PathBuf::from("D:/Projects/Linewise-artifacts/validation/text-batch-handoff-20261026-01")
            .join(format!(
                "referenced-pipeline-{}-{}",
                std::process::id(),
                unique_stamp()
            ));
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("source.wav");
    let duration_ms = if cloud {
        2_400_000u64
    } else if pending_windows == 3 {
        1_800_000u64
    } else {
        1_200_000
    };
    let frames = 8000u32 * (duration_ms / 1000) as u32;
    let mut file = std::fs::File::create(&source).unwrap();
    file.write_all(b"RIFF").unwrap();
    file.write_all(&(36 + frames * 2).to_le_bytes()).unwrap();
    file.write_all(b"WAVEfmt ").unwrap();
    file.write_all(&16u32.to_le_bytes()).unwrap();
    file.write_all(&1u16.to_le_bytes()).unwrap();
    file.write_all(&1u16.to_le_bytes()).unwrap();
    file.write_all(&8000u32.to_le_bytes()).unwrap();
    file.write_all(&16000u32.to_le_bytes()).unwrap();
    file.write_all(&2u16.to_le_bytes()).unwrap();
    file.write_all(&16u16.to_le_bytes()).unwrap();
    file.write_all(b"data").unwrap();
    file.write_all(&(frames * 2).to_le_bytes()).unwrap();
    file.set_len(44 + u64::from(frames) * 2).unwrap();
    if cloud {
        // Distinct clips must have distinct PCM: canonical ASR replay correctly
        // aliases byte-identical silent clips even when their file paths differ.
        for index in 0..4u64 {
            file.seek(SeekFrom::Start(44 + index * 600 * 8000 * 2))
                .unwrap();
            file.write_all(&((index + 1) as i16).to_le_bytes()).unwrap();
        }
    }
    drop(file);
    let source_hash = file_sha256(&source, &ProcessControl::default()).unwrap();
    let db = linewise_storage::SqliteStores::open(root.join("state.sqlite")).unwrap();
    let (release_review, await_review) = oneshot::channel();
    let (release_primary, await_primary) = oneshot::channel();
    let (entered, entered_read) = mpsc::channel();
    let text = Arc::new(Text {
        calls: AtomicUsize::new(0),
        reviews: AtomicUsize::new(0),
        release_review: Mutex::new(Some(release_review)),
        await_review: Mutex::new(Some(await_review)),
        await_primary: Mutex::new(Some(await_primary)),
        entered,
        review_failure,
        pending_windows,
    });
    let mut gates = GateGuard {
        primary: Some(release_primary),
        text: text.clone(),
    };
    let mut app = App::new(stores(&db), text.clone());
    let key = "019a0000-0000-7000-8000-000000004606";
    let spec = CoursePreparationSpec {
        target_language: "zh".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        text_batch_recipe: Some(
            linewise_core::text_batch::BatchTextRecipe::ReferencedProcessedTextV6,
        ),
        batch_review: Some(BatchReviewSpec {
            mode: BatchReviewMode::Configured,
            thinking_recipe: Some(BatchReviewThinkingRecipe::EnabledV1),
        }),
    };
    let command = crate::processing_queue::ProcessingCommand::AudioPcm {
        request: crate::speech::AudioFileRequest {
            preparation: Some(spec),
            sentence_policy: None,
            idempotency_key: key.into(),
            pcm_path: source.clone(),
            language: "en".into(),
        },
        config: crate::speech::WhisperConfig {
            offline_alignment: None,
            runtime: None,
            executable: "".into(),
            ffmpeg: "".into(),
            ffprobe_path: None,
            model_dir: root.clone(),
            model: "unused".into(),
            job_root: root.join("jobs"),
        },
    };
    let mut payload = serde_json::json!({"version":1,"command":command,
        "recorded_text_batch_recipe":linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE,
        "semantic_tail_recipe":"hold_last_group_v1"});
    if cloud {
        payload["business_batch_window_recipe"] = serde_json::json!("twenty_minutes_v1");
        payload["source_text_budget_recipe"] = serde_json::json!("twenty_minute_joint_stream_v1");
    }
    let payload = serde_json::to_vec(&payload).unwrap();
    let worker = db
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "referenced-pipeline".into(),
        ))
        .unwrap();
    db.queue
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
    let job = db.queue.claim_next(&worker).unwrap().unwrap();
    let cancel_token = app.cancellation_token();
    let run_root = root.clone();
    let handle = std::thread::spawn(move || {
        let _progress = app.enter_processing_progress(&job).unwrap();
        app.enable_course_batch_stages(CourseBatchPolicy::TenMinuteOriginalV1)
            .unwrap();
        let request = ProcessAudioRequest {
            idempotency_key: key.into(),
            audio_path: source.to_str().unwrap().into(),
            source_hash,
            origin_hash: None,
            language: "en".into(),
            media_duration_ms: duration_ms,
        };
        let asr = Arc::new(Asr {
            cloud,
            calls: AtomicUsize::new(0),
            pending_windows,
        });
        if cloud {
            futures::executor::block_on(run(
                &mut app,
                request,
                asr,
                &job,
                CourseBatchPolicy::TenMinuteOriginalV1,
                &run_root.join("media"),
                &source,
                2,
                None,
            ))
        } else {
            futures::executor::block_on(run_recorded(
                &mut app,
                request,
                asr,
                &job,
                None,
                &run_root.join("media"),
                &source,
                2,
                None,
            ))
        }
    });
    let deadline = Instant::now() + Duration::from_secs(if cloud { 90 } else { 15 });
    let entered = loop {
        match entered_read.recv_timeout(Duration::from_millis(25)) {
            Ok(()) => break Ok(()),
            Err(error) if handle.is_finished() || Instant::now() >= deadline => break Err(error),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(error) => break Err(error),
        }
    };
    if let Err(error) = entered {
        gates.release();
        let until = Instant::now() + Duration::from_secs(5);
        while !handle.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(25));
        }
        if !handle.is_finished() { cancel_token.cancel(); }
        let result = handle.join().unwrap();
        panic!("primary 1 must start while review 0 is pending: {error:?}; {result:?}");
    }
    let deadline = Instant::now() + Duration::from_secs(if cloud { 90 } else { 15 });
    let first = loop {
        let courses = db.materials.list().unwrap();
        if let Some(course) = courses.first() {
            if let Some(material) = db.materials.get(&course.material_id).unwrap() {
                if !material.sentences.is_empty() || pending_windows > 0 {
                    break material;
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "prefix must publish while primary 1 remains held"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    if pending_windows == 0 {
        assert_eq!(
            first.raw.cues.len(),
            1,
            "pending original cue belongs to following primary"
        );
        assert_eq!(first.sentences[0].raw_text, "First complete.");
        let verification = db
            .queue
            .stage_progress(key)
            .unwrap()
            .into_iter()
            .find(|stage| stage.measurement.stage == CourseBatchStage::Verification)
            .unwrap();
        assert_eq!(
            verification.measurement.batch.unwrap().index,
            0,
            "next primary cannot steal review batch"
        );
    } else {
        assert!(
            first.raw.cues.is_empty(),
            "an all-window pending clause must retain every original cue"
        );
        assert!(
            App::new(stores(&db), text.clone())
                .library()
                .unwrap()
                .is_empty(),
            "no empty learning course may appear"
        );
        assert!(!db
            .queue
            .stage_progress(key)
            .unwrap()
            .iter()
            .any(|stage| stage.measurement.stage == CourseBatchStage::Publish
                && stage.measurement.completed > 0));
    }
    if cancel {
        cancel_token.cancel();
    }
    gates.primary.take().unwrap().send(()).unwrap();
    let result = handle.join().unwrap();
    let final_material = db.materials.get(&first.material_id).unwrap().unwrap();
    if cancel {
        assert!(matches!(result, Err(AppError::Cancelled)), "{result:?}");
        assert_eq!(first, final_material);
    } else {
        assert!(result.is_ok(), "{result:?}");
        if pending_windows == 0 {
            assert_eq!(final_material.raw.cues.len(), if cloud { 4 } else { 3 });
            assert_eq!(final_material.sentences.len(), if cloud { 3 } else { 2 });
            assert_eq!(
                final_material.sentences[1].raw_text,
                "Tail clause continues."
            );
            assert_eq!(text.calls.load(Ordering::Acquire), 2);
        } else {
            assert_eq!(
                final_material.raw.cues.len(),
                if pending_windows == 3 { 4 } else { 3 }
            );
            assert_eq!(final_material.sentences.len(), 1);
            assert_eq!(
                final_material.sentences[0].raw_text,
                if pending_windows == 3 {
                    "Unfinished beginning Tail clause still unfinished continues."
                } else {
                    "Unfinished beginning Tail clause continues."
                }
            );
            assert_eq!(text.calls.load(Ordering::Acquire), pending_windows);
        }
        for id in final_material.sentence_ids() {
            let analysis = db.materials.analysis(&id).unwrap().unwrap();
            assert!(!analysis.translation.is_empty());
            if review_failure {
                assert!(analysis.fallback_reason.unwrap().contains("批次核对未完成"));
            }
        }
    }
    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn referenced_review_and_publication_overlap_following_primary_with_frozen_tail() {
    fixture(false, false, false, 0)
}
#[test]
fn referenced_review_failure_uses_primary_without_blocking_next_batch() {
    fixture(false, true, false, 0)
}
#[test]
fn referenced_cancel_during_ahead_primary_preserves_only_ordered_prefix() {
    fixture(true, false, false, 0)
}

#[test]
fn referenced_cloud_review_overlaps_next_primary_with_ordered_publication() {
    fixture(false, false, true, 0)
}

#[test]
fn referenced_all_window_pending_retains_all_source_until_following_window() {
    fixture(false, false, false, 2)
}
#[test]
fn referenced_three_pending_windows_make_bounded_progress_and_preserve_coverage() {
    fixture(false, false, false, 3)
}
