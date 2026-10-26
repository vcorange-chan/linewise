//! Controlled native session + real SQLite. No model/API/device claim.
use super::*;
use crate::{
    asr_chunk_stage::{ChunkSessionError, ChunkSessionIo},
    chunked_asr_provider::{ChunkProviderContext, ChunkedAsrProvider},
};
use async_trait::async_trait;
use linewise_core::{
    asr_chunks::{AsrChunkPlan, AsrChunkWindow},
    cachekey::content_hash,
    course_batches::{CoursePreparationSpec, PreparationTranslationRecipe},
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeProcessPlatform, NativeStageKey,
        NativeStageRecord, NativeStopProof, ProcessIncarnation,
    },
    ports::StoreBundle,
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use std::{
    io::Write,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
struct Legacy;
#[async_trait]
impl RawProvider for Legacy {
    fn identity(&self) -> &str {
        "native-stream-test"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("must use existing fresh-local/continuation authority")
    }
}
struct Text {
    translations: AtomicUsize,
    degrade: bool,
    review_failure: Option<bool>,
    reviews: AtomicUsize,
    batching: bool,
    semantic_tail: bool,
    business_thirty: bool,
}
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        "native-stream-text"
    }
    fn supports_source_text_batch(&self, _: bool) -> bool {
        self.semantic_tail
    }
    fn cue_grouping_version(&self) -> u32 {
        if self.degrade {
            2
        } else {
            1
        }
    }
    fn text_batch_capability(
        &self,
        mt: bool,
    ) -> Option<linewise_core::text_batch::TextBatchCapability> {
        self.batching
            .then_some(linewise_core::text_batch::TextBatchCapability {
                joint: true,
                rewrite: true,
                translate: mt,
            })
    }
    async fn send(&self, _: &str, b: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let v: serde_json::Value = serde_json::from_slice(b).unwrap();
        let operation = v["operation"].as_str().unwrap();
        assert!(
            !self.batching
                || !matches!(
                    operation,
                    "group_fragments" | "rewrite_sentence" | "translate" | "verify_equivalence"
                ),
            "joint native path must not call legacy per-item operation {operation}"
        );
        let reply = match operation {
            "process_source_text_batch_v1" if self.semantic_tail => {
                if self.business_thirty {
                    assert_eq!(v["window"]["budget_recipe"], "thirty_minute_joint_v1");
                }
                let source = v["source_text"].as_str().unwrap();
                let parts = source
                    .split_inclusive('.')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                self.translations.fetch_add(parts.len(), Ordering::AcqRel);
                serde_json::json!({"schema_version":1,"sentences":parts.into_iter().map(|text|serde_json::json!({"source_text":text,"edit_script":null,"translation":format!("原文译文:{text}")})).collect::<Vec<_>>()})
            }
            "process_transcript_batch_v1" => {
                let cues = v["cues"].as_array().unwrap();
                let indices = if cues
                    .first()
                    .is_some_and(|c| c["text"] == "Unfinished clause")
                {
                    vec![(0..cues.len()).collect::<Vec<_>>()]
                } else {
                    (0..cues.len()).map(|i| vec![i]).collect::<Vec<_>>()
                };
                self.translations.fetch_add(indices.len(), Ordering::AcqRel);
                let groups=indices.into_iter().map(|indices| {
                    let text=indices.iter().map(|&i|cues[i]["text"].as_str().unwrap()).collect::<Vec<_>>().join(" ");
                    serde_json::json!({"cue_indices":indices,"script":{"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":text.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]},"translation":format!("联合译文:{text}")})
                }).collect::<Vec<_>>();
                serde_json::json!({"schema_version":1,"groups":groups})
            }
            "group_fragments" => {
                let cues = v["cues"].as_array().unwrap();
                let groups = if self.degrade {
                    vec![vec![0usize]]
                } else if cues
                    .first()
                    .is_some_and(|c| c["text"] == "Unfinished clause")
                {
                    vec![(0..cues.len()).collect::<Vec<_>>()]
                } else {
                    (0..cues.len()).map(|i| vec![i]).collect()
                };
                serde_json::json!({"groups":groups})
            }
            "rewrite_sentence" => {
                let n = v["sentence"]["raw_text"].as_str().unwrap().chars().count();
                serde_json::json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":n},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
            }
            "translate" => {
                self.translations.fetch_add(1, Ordering::AcqRel);
                serde_json::json!({"translation":format!("译文:{}",v["text"].as_str().unwrap())})
            }
            "review_batch" => {
                self.reviews.fetch_add(1, Ordering::AcqRel);
                if self.review_failure == Some(true) {
                    return Err(ProviderError::RejectedPermanent {
                        code: 400,
                        detail: "synthetic optional review failure".into(),
                    });
                }
                serde_json::json!({"schema_version":1,"corrections":[]})
            }
            op => panic!("unexpected {op}"),
        };
        Ok(serde_json::to_vec(&reply).unwrap())
    }
}
struct Session {
    active: Mutex<Option<(NativeStageRecord, AsrChunkPlan)>>,
    calls: Mutex<Vec<u64>>,
    loads: AtomicUsize,
    exits: AtomicUsize,
    cancelled: AtomicBool,
    entered: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
    gate: AtomicBool,
    gate_index: u64,
}
fn publish(path: &Path, raw: &[u8]) {
    let mut f = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .unwrap();
    f.write_all(raw).unwrap();
    f.sync_all().unwrap();
}
impl ChunkSessionIo for Session {
    fn prepare(
        &self,
        r: &NativeStageRecord,
        p: &AsrChunkPlan,
        _: u64,
    ) -> Result<NativeExecutionProcesses, ChunkSessionError> {
        *self.active.lock().unwrap() = Some((r.clone(), p.clone()));
        self.cancelled.store(false, Ordering::Release);
        let c = ProcessIncarnation {
            platform: NativeProcessPlatform::Windows,
            boot_identity: "controlled".into(),
            pid: 71,
            start_token: "controlled-start".into(),
        };
        Ok(NativeExecutionProcesses {
            coordinator: c.clone(),
            runner: ProcessIncarnation { pid: 72, ..c },
        })
    }
    fn load(&self, _: &NativeStageKey) -> Result<(), ChunkSessionError> {
        self.loads.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
    fn next(
        &self,
        _: &NativeStageKey,
        w: &AsrChunkWindow,
        path: &Path,
    ) -> Result<(), ChunkSessionError> {
        self.calls.lock().unwrap().push(w.index);
        if w.index == self.gate_index && self.gate.swap(false, Ordering::AcqRel) {
            self.entered.send(()).unwrap();
            loop {
                if self.cancelled.load(Ordering::Acquire) {
                    return Err(ChunkSessionError::Cancelled);
                }
                match self
                    .release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_millis(10))
                {
                    Ok(()) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => return Err(ChunkSessionError::Cancelled),
                }
            }
        }
        let (r, p) = self.active.lock().unwrap().clone().unwrap();
        let text = if w.index + 1 == self.gate_index {
            "Unfinished clause".into()
        } else if w.index == self.gate_index {
            "that ends now.".into()
        } else {
            format!("Complete sentence {}.", w.index)
        };
        let response = serde_json::json!({"language":"en","segments":[{"start":0,"end":0.5,"text":text,"words":[]}]});
        let hash = content_hash(&serde_json::to_vec(&response).unwrap());
        let raw=serde_json::to_vec(&serde_json::json!({"version":2,"plan_id":p.id().unwrap(),"execution":r.key,"window":w,"complete":true,"response_sha256":hash,"response":response})).unwrap();
        publish(path, &raw);
        Ok(())
    }
    fn publish_manifest(&self, r: &NativeStageRecord, b: &[u8]) -> Result<(), ChunkSessionError> {
        publish(Path::new(&r.output_path), b);
        Ok(())
    }
    fn request_cancel(&self, _: &NativeStageKey) {
        self.cancelled.store(true, Ordering::Release)
    }
    fn close(&self, k: &NativeStageKey) -> Option<NativeStopProof> {
        self.exits.fetch_add(1, Ordering::AcqRel);
        Some(NativeStopProof::after_actual_exit(k.clone()))
    }
    fn wait_for_exit(&self, k: &NativeStageKey) -> NativeStopProof {
        NativeStopProof::after_actual_exit(k.clone())
    }
    fn release(&self, _: &NativeStageKey) {}
}
fn clone_stores(s: &StoreBundle) -> StoreBundle {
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
struct Root(PathBuf);
impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn fixture(
    cancel: bool,
    resume: bool,
    degrade: bool,
    review_failure: Option<bool>,
    batching: bool,
) {
    fixture_with_semantic_tail(cancel, resume, degrade, review_failure, batching, false)
}
fn fixture_with_semantic_tail(
    cancel: bool,
    resume: bool,
    degrade: bool,
    review_failure: Option<bool>,
    batching: bool,
    semantic_tail: bool,
) {
    fixture_with_window(
        cancel,
        resume,
        degrade,
        review_failure,
        batching,
        semantic_tail,
        false,
    )
}
#[allow(clippy::too_many_arguments)]
fn fixture_with_window(
    cancel: bool,
    resume: bool,
    degrade: bool,
    review_failure: Option<bool>,
    batching: bool,
    semantic_tail: bool,
    business_thirty: bool,
) {
    let held_chunk = if business_thirty { 60u64 } else { 20u64 };
    let duration_ms = (held_chunk + 1) * 30_000;
    let business_ms = held_chunk * 30_000;
    let mut root = Root(std::env::temp_dir().join(format!(
            "linewise-local-stream-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
    std::fs::create_dir_all(&root.0).unwrap();
    root.0 = root.0.canonicalize().unwrap();
    let path = root.0.join("source.wav");
    let frames = 8000u32 * (duration_ms / 1000) as u32;
    let mut f = std::fs::File::create(&path).unwrap();
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36 + frames * 2).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap();
    f.write_all(&1u16.to_le_bytes()).unwrap();
    f.write_all(&1u16.to_le_bytes()).unwrap();
    f.write_all(&8000u32.to_le_bytes()).unwrap();
    f.write_all(&16000u32.to_le_bytes()).unwrap();
    f.write_all(&2u16.to_le_bytes()).unwrap();
    f.write_all(&16u16.to_le_bytes()).unwrap();
    f.write_all(b"data").unwrap();
    f.write_all(&(frames * 2).to_le_bytes()).unwrap();
    f.set_len(44 + u64::from(frames) * 2).unwrap();
    drop(f);
    let source_hash = file_sha256(&path, &ProcessControl::default()).unwrap();
    let model = root.0.join("model.bin");
    std::fs::write(&model, b"controlled-model").unwrap();
    let stores = linewise_storage::SqliteStores::open(root.0.join("state.sqlite")).unwrap();
    let text = Arc::new(Text {
        translations: AtomicUsize::new(0),
        degrade,
        review_failure,
        reviews: AtomicUsize::new(0),
        batching,
        semantic_tail,
        business_thirty,
    });
    let mut app = App::new(clone_stores(&stores), text.clone());
    let key = "019a0000-0000-7000-8000-000000007821";
    let prep = CoursePreparationSpec {
        text_batch_recipe: if semantic_tail {
            Some(linewise_core::text_batch::BatchTextRecipe::SemanticTextFirstV5)
        } else {
            batching.then_some(linewise_core::text_batch::BatchTextRecipe::CueGroupsAndTextV1)
        },
        batch_review: review_failure.map(|_| linewise_core::course_batches::BatchReviewSpec {
            mode: linewise_core::course_batches::BatchReviewMode::Configured,
            thinking_recipe: Some(
                linewise_core::course_batches::BatchReviewThinkingRecipe::EnabledV1,
            ),
        }),
        target_language: "zh".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
    };
    let command = crate::processing_queue::ProcessingCommand::AudioPcm {
        request: crate::speech::AudioFileRequest {
            sentence_policy: review_failure
                .map(|_| linewise_core::offline_sentences::SentenceUnitPolicy::SentenceFirstV1),
            idempotency_key: key.into(),
            pcm_path: path.clone(),
            language: "en".into(),
            preparation: Some(prep.clone()),
        },
        config: crate::speech::WhisperConfig {
            executable: "controlled".into(),
            ffmpeg: "controlled".into(),
            ffprobe_path: None,
            model_dir: root.0.clone(),
            model: "model.bin".into(),
            job_root: root.0.join("speech"),
            runtime: Some(crate::speech::WhisperRuntime::WhisperCppCudaV1),
            offline_alignment: None,
        },
    };
    let mut payload = serde_json::json!({"version":1,"command":command,"recorded_text_batch_recipe":linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE});
    if semantic_tail {
        payload["semantic_tail_recipe"] = serde_json::json!("hold_last_group_v1");
    }
    if business_thirty {
        payload["business_batch_window_recipe"] = serde_json::json!("thirty_minutes_v1");
        payload["source_text_budget_recipe"] = serde_json::json!("thirty_minute_joint_v1");
    }
    let payload = serde_json::to_vec(&payload).unwrap();
    let worker = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "local-stream-fixture".into(),
        ))
        .unwrap();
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
    let job = stores.queue.claim_next(&worker).unwrap().unwrap();
    let (entered, entered_read) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let io = Arc::new(Session {
        active: Mutex::new(None),
        calls: Mutex::new(vec![]),
        loads: AtomicUsize::new(0),
        exits: AtomicUsize::new(0),
        cancelled: AtomicBool::new(false),
        entered,
        release: Mutex::new(wait),
        gate: AtomicBool::new(true),
        gate_index: held_chunk,
    });
    let provider = Arc::new(ChunkedAsrProvider::new(
        Arc::new(Legacy),
        ChunkProviderContext {
            job: job.clone(),
            stages: stores.native_stages.clone(),
            chunks: stores.asr_chunks.clone(),
            queue: stores.queue.clone(),
            io: io.clone(),
            model: NativeFileRef {
                path: model.to_str().unwrap().into(),
                sha256: content_hash(b"controlled-model"),
                byte_len: 16,
            },
            engine_recipe_hash: content_hash(b"controlled-native-no-context"),
            root: root.0.join("native"),
            broker_session: "controlled-stream".into(),
            cancellation: app.cancellation_token(),
        },
    ));
    let cancellation = app.cancellation_token();
    let request = ProcessAudioRequest {
        idempotency_key: key.into(),
        audio_path: path.to_str().unwrap().into(),
        source_hash: source_hash.clone(),
        origin_hash: None,
        language: "en".into(),
        media_duration_ms: duration_ms,
    };
    let mut plan = CourseBatchPlan::new(
        source_hash,
        super::super::semantic_processing_identity(
            &job,
            format!(
                "{}:{}",
                linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE,
                text.identity()
            ),
        )
        .unwrap(),
        duration_ms,
    )
    .unwrap();
    if business_thirty {
        plan.target_window_ms = business_ms;
    }
    plan.preparation = Some(prep);
    plan.sentence_policy = review_failure
        .map(|_| linewise_core::offline_sentences::SentenceUnitPolicy::SentenceFirstV1);
    let id = plan.course_id().unwrap();
    let media_root = root.0.join("media");
    let run = std::thread::spawn(move || {
        let _progress = app.enter_processing_progress(&job).unwrap();
        app.enable_course_batch_stages(CourseBatchPolicy::TenMinuteOriginalV1)
            .unwrap();
        let result = futures::executor::block_on(super::super::run_live_recorded(
            &mut app,
            request,
            provider,
            &job,
            None,
            &media_root,
            &path,
            2,
            None,
        ));
        (result, app, job)
    });
    if let Err(error) = entered_read.recv_timeout(Duration::from_secs(15)) {
        if !run.is_finished() {
            cancellation.cancel();
        }
        let (result, _, _) = run.join().unwrap();
        panic!(
            "native fixture did not reach held chunk: {error:?}, result={result:?}, calls={:?}",
            io.calls.lock().unwrap()
        );
    }
    let until = Instant::now() + Duration::from_secs(15);
    let first = loop {
        if let Some(m) = stores.materials.get(&id).unwrap() {
            if !m.sentences.is_empty()
                && m.sentence_ids().iter().all(|id| {
                    stores
                        .materials
                        .analysis(id)
                        .unwrap()
                        .is_some_and(|a| !a.translation.is_empty())
                })
            {
                break m;
            }
        }
        assert!(
            Instant::now() < until,
            "first course must publish while the next native checkpoint is held"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        first.raw.cues.len(),
        held_chunk as usize - 1,
        "unfinished boundary chunk belongs to the following batch"
    );
    assert_eq!(io.loads.load(Ordering::Acquire), 1);
    if degrade {
        assert!(first.sentences.iter().all(|s| s.words.is_empty()));
        for id in first.sentence_ids() {
            let analysis = stores.materials.analysis(&id).unwrap().unwrap();
            let reason = analysis.fallback_reason.unwrap();
            assert!(reason.contains("语义划句窗口"), "{reason}");
            assert!(reason.contains("证据任务"), "{reason}");
            assert!(
                !analysis.translation.is_empty(),
                "coarse fallback cannot block translation"
            );
        }
    }
    // Material publication and progress observations are separate durable
    // writes. Wait for both while the next native chunk is still held; reading
    // the material alone must not race the subsequent progress commit.
    let measured = loop {
        let measured = stores.queue.stage_progress(key).unwrap();
        let text_committed = measured.iter().any(|p| {
            p.measurement.stage == CourseBatchStage::Text
                && p.measurement.completed == first.raw.cues.len() as u64
        });
        let publication_committed = measured.iter().any(|p| {
            p.measurement.stage == CourseBatchStage::Publish && p.measurement.completed == 1
        });
        if text_committed && publication_committed {
            break measured;
        }
        assert!(
            Instant::now() < until,
            "published prefix progress must commit before the held native chunk is released"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let text_progress = measured
        .iter()
        .find(|p| p.measurement.stage == CourseBatchStage::Text)
        .unwrap();
    let published = measured
        .iter()
        .find(|p| p.measurement.stage == CourseBatchStage::Publish)
        .unwrap();
    assert_eq!(published.measurement.completed, 1);
    assert_eq!(
        text_progress.measurement.completed,
        first.raw.cues.len() as u64,
        "published prefix and committed text count must agree"
    );
    let asr = measured
        .into_iter()
        .find(|p| p.measurement.stage == CourseBatchStage::Asr)
        .unwrap();
    assert_eq!(
        asr.measurement.completed, business_ms,
        "accepted-cursor milestone must survive contention before prefix becomes visible"
    );
    assert_eq!(asr.measurement.status, StageActivity::Running);
    // The low-frequency accepted-cursor milestone is durable; exact raw/cursor
    // evidence independently proves the same twenty completed chunks.
    let logical = LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: root.0.join("source.wav").to_str().unwrap().into(),
        source_hash: plan.source_hash.clone(),
        language: "en".into(),
    };
    let bytes = serde_json::to_vec(&logical).unwrap();
    let accepted = linewise_app::local_request_identity_candidates("native-stream-test", &bytes)
        .unwrap()
        .into_iter()
        .find_map(|(task, _)| stores.asr_chunks.journal_for_task(&task).unwrap())
        .unwrap();
    assert_eq!(accepted.cursor.next_index, held_chunk);
    assert_eq!(accepted.plan.chunk_frames, 8000 * 30);
    assert_eq!(accepted.cursor.next_frame, 8000 * business_ms / 1000);
    assert!(accepted.manifest.is_none());
    if cancel {
        cancellation.cancel()
    } else {
        release.send(()).unwrap()
    }
    let (result, old_app, old_job) = run.join().unwrap();
    assert_eq!(
        io.exits.load(Ordering::Acquire),
        1,
        "real close completed before consumer returned"
    );
    let final_material = stores.materials.get(&id).unwrap().unwrap();
    if cancel {
        assert!(matches!(result, Err(AppError::Cancelled)), "{result:?}");
        assert_eq!(
            final_material, first,
            "cancelled producer cannot publish its held final chunk"
        );
        if resume {
            use linewise_core::processing_queue::{FailureKind, JobFailure};
            let current = stores.queue.get(key).unwrap().unwrap();
            let failed = stores
                .queue
                .fail(
                    &worker,
                    key,
                    current.generation,
                    current.revision,
                    &JobFailure {
                        kind: FailureKind::Manual,
                        code: "controlled_native_interruption".into(),
                        task_id: None,
                        details: None,
                    },
                )
                .unwrap();
            let job = stores.queue.resume(&worker, key, failed.revision).unwrap();
            assert!(job.generation > old_job.generation);
            let mut app = old_app.processing_execution_context();
            let provider = Arc::new(ChunkedAsrProvider::new(
                Arc::new(Legacy),
                ChunkProviderContext {
                    job: job.clone(),
                    stages: stores.native_stages.clone(),
                    chunks: stores.asr_chunks.clone(),
                    queue: stores.queue.clone(),
                    io: io.clone(),
                    model: NativeFileRef {
                        path: root.0.join("model.bin").to_str().unwrap().into(),
                        sha256: content_hash(b"controlled-model"),
                        byte_len: 16,
                    },
                    engine_recipe_hash: content_hash(b"controlled-native-no-context"),
                    root: root.0.join("native"),
                    broker_session: "controlled-stream".into(),
                    cancellation: app.cancellation_token(),
                },
            ));
            let request = ProcessAudioRequest {
                idempotency_key: key.into(),
                audio_path: root.0.join("source.wav").to_str().unwrap().into(),
                source_hash: plan.source_hash.clone(),
                origin_hash: None,
                language: "en".into(),
                media_duration_ms: duration_ms,
            };
            let _progress = app.enter_processing_progress(&job).unwrap();
            app.enable_course_batch_stages(CourseBatchPolicy::TenMinuteOriginalV1)
                .unwrap();
            let resumed = futures::executor::block_on(super::super::run_live_recorded(
                &mut app,
                request,
                provider,
                &job,
                None,
                &root.0.join("media"),
                &root.0.join("source.wav"),
                3,
                None,
            ))
            .unwrap();
            assert_eq!(resumed.material_id, id);
            let after = stores.materials.get(&id).unwrap().unwrap();
            assert_eq!(&after.sentences[..first.sentences.len()], &first.sentences);
            assert_eq!(after.raw.cues.len(), held_chunk as usize + 1);
            let calls = io.calls.lock().unwrap();
            for accepted in 0..held_chunk {
                assert_eq!(
                    calls.iter().filter(|&&i| i == accepted).count(),
                    1,
                    "accepted chunk cannot be inferred again"
                );
            }
            assert_eq!(
                calls.iter().filter(|&&i| i == held_chunk).count(),
                2,
                "only interrupted unaccepted chunk resumes"
            );
            assert_eq!(io.exits.load(Ordering::Acquire), 2);
        }
    } else {
        let result = result.unwrap();
        assert_eq!(result.material_id, id);
        assert_eq!(final_material.raw.cues.len(), held_chunk as usize + 1);
        assert!(final_material
            .raw
            .cues
            .iter()
            .any(|c| c.text == "Unfinished clause"));
        assert!(final_material
            .raw
            .cues
            .iter()
            .any(|c| c.text == "that ends now."));
        assert_eq!(
            &final_material.sentences[..first.sentences.len()],
            &first.sentences
        );
        assert_eq!(
            *io.calls.lock().unwrap(),
            (0..=held_chunk).collect::<Vec<_>>()
        );
        if !degrade {
            let app = old_app.processing_execution_context();
            let mut foreign_job = old_job;
            let new_parent = "019a0000-0000-7000-8000-000000007822";
            foreign_job.command.request_id = new_parent.into();
            let provider = Arc::new(ChunkedAsrProvider::new(
                Arc::new(Legacy),
                ChunkProviderContext {
                    job: foreign_job,
                    stages: stores.native_stages.clone(),
                    chunks: stores.asr_chunks.clone(),
                    queue: stores.queue.clone(),
                    io: io.clone(),
                    model: NativeFileRef {
                        path: root.0.join("model.bin").to_str().unwrap().into(),
                        sha256: content_hash(b"controlled-model"),
                        byte_len: 16,
                    },
                    engine_recipe_hash: content_hash(b"controlled-native-no-context"),
                    root: root.0.join("native"),
                    broker_session: "controlled-stream".into(),
                    cancellation: app.cancellation_token(),
                },
            ));
            let mut cached =
                RecordedSource::start(&app, provider, logical, duration_ms, new_parent).unwrap();
            futures::executor::block_on(cached.ensure(business_ms, false)).unwrap();
            assert!(
                cached.local_chunk_evidence.is_none(),
                "foreign original cannot be relabelled as new partial evidence"
            );
            assert_eq!(
                cached.evidence.len(),
                1,
                "verified whole response stays reusable"
            );
            assert_eq!(cached.subtitle.cues.len(), held_chunk as usize + 1);
            assert_eq!(
                io.loads.load(Ordering::Acquire),
                1,
                "foreign complete cache opens no new model session"
            );
        }
    }
}
#[test]
fn native_prefix_is_learnable_and_translated_before_model_finishes() {
    fixture(false, false, false, None, false)
}
#[test]
fn cancelling_native_producer_keeps_prefix_and_waits_actual_exit() {
    fixture(true, false, false, None, false)
}

#[test]
fn native_resume_reuses_accepted_chunks_and_preserves_published_course_prefix() {
    fixture(true, true, false, None, false)
}

#[test]
fn native_window_failure_publishes_original_with_atomic_per_sentence_diagnostics() {
    fixture(false, false, true, None, false)
}

#[test]
fn reviewed_native_prefix_is_published_while_next_native_chunk_is_held() {
    fixture(false, false, false, Some(false), false);
}
#[test]
fn failed_review_keeps_native_processor_translation_and_producer_continues() {
    fixture(false, false, false, Some(true), false);
}
#[test]
fn reviewed_native_cancel_still_waits_real_exit_and_keeps_published_prefix() {
    fixture(true, false, false, Some(false), false);
}

#[test]
fn joint_primary_native_batches_publish_before_model_exit_without_individual_text_operations() {
    fixture(false, false, false, Some(false), true);
}
#[test]
fn joint_primary_native_cancel_keeps_prefix_and_joins_real_producer_exit() {
    fixture(true, false, false, Some(false), true);
}

#[test]
fn semantic_tail_native_stream_preserves_unfinished_source_until_eof_without_reinferring_chunks() {
    fixture_with_semantic_tail(false, false, false, None, true, true);
}
#[test]
fn semantic_tail_native_interruption_restores_actual_published_prefix_and_accepted_chunk_cursor() {
    fixture_with_semantic_tail(true, true, false, None, true, true);
}

#[test]
fn thirty_minute_native_stream_publishes_before_sixty_first_thirty_second_chunk_finishes() {
    fixture_with_window(false, false, false, None, true, true, true);
}
