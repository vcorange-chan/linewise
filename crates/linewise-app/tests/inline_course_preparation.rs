//! Inline preparation on a private course fixture; no native audio/model/API.
use async_trait::async_trait;
use linewise_app::{
    preparation::{CoursePreparationSpec, PreparationTranslationRecipe},
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash,
    course_batch_publication::{
        CourseBatchAnalysisMutation, CourseBatchAppendMutation, CourseBatchRawEvidence,
    },
    course_batches::CourseBatchPlan,
    execution::{Checkpoint, Material, MediaAssets, SentenceAnalysis},
    mute::{MuteSpans, ProcessedAudioContract},
    ports::CheckpointRepo,
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    DispatchStep, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
type LiveObserver = Arc<dyn Fn() + Send + Sync>;
struct Provider {
    calls: Mutex<Vec<serde_json::Value>>,
    fail_clean_translation: bool,
    observer: Mutex<Option<LiveObserver>>,
}
#[async_trait]
impl RawProvider for Provider {
    fn identity(&self) -> &str {
        "inline-preparation-test"
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        self.calls.lock().unwrap().push(input.clone());
        let observer = self.observer.lock().unwrap().clone();
        if let Some(observer) = observer {
            observer();
        }
        let value = match input["operation"].as_str().unwrap() {
            "rewrite_sentence" => {
                let text = input["sentence"]["raw_text"].as_str().unwrap();
                let start = if text.starts_with("um ") { 3 } else { 0 };
                let mut ops = vec![];
                if start > 0 {
                    ops.push(serde_json::json!({"op":"delete","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":"filler"}))
                }
                ops.push(serde_json::json!({"op":"keep","src_span":{"start":start,"end":text.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}));
                serde_json::json!({"schema_version":2,"ops":ops})
            }
            "verify_equivalence" => serde_json::json!({"verdict":"pass"}),
            "translate" => {
                if self.fail_clean_translation && input["text"] == "beta classroom words audible." {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    });
                }
                serde_json::json!({"translation":format!("译文:{}:{}",input["text"].as_str().unwrap(),input["context"]["after"].as_str().unwrap_or_default())})
            }
            _ => panic!("unexpected operation"),
        };
        Ok(serde_json::to_vec(&value).unwrap())
    }
}
struct Fixture {
    app: App,
    provider: Arc<Provider>,
    mutation: CourseBatchAppendMutation,
    journal: Arc<dyn CheckpointRepo>,
    idempotency: Arc<dyn linewise_core::ports::IdempotencyStore>,
    materials: Arc<dyn linewise_core::ports::MaterialRepo>,
    queue: Arc<dyn linewise_core::ports::ProcessingQueueRepo>,
}
fn material(plan: &CourseBatchPlan, count: usize) -> Material {
    let texts = [
        "Alpha complete sentence.",
        "um beta classroom words audible.",
        "Gamma completes the original lecture.",
    ];
    let raw = Subtitle {
        lang: "en".into(),
        cues: texts
            .iter()
            .take(count)
            .enumerate()
            .map(|(i, text)| SubtitleCue {
                id: i as u64,
                start_ms: i as u64 * 2000,
                end_ms: i as u64 * 2000 + 1900,
                end_estimated: false,
                text: (*text).into(),
                words: text
                    .split_whitespace()
                    .enumerate()
                    .map(|(j, w)| WordSpan {
                        text: w.into(),
                        start_ms: i as u64 * 2000 + 50 + j as u64 * 300,
                        end_ms: i as u64 * 2000 + 350 + j as u64 * 300,
                        confidence: None,
                    })
                    .collect(),
            })
            .collect(),
    };
    Material {
        material_id: plan.course_id().unwrap(),
        source_hash: plan.source_hash.clone(),
        processing_fingerprint: plan.id().unwrap(),
        sentences: linewise_core::segment_cues(
            &raw.cues,
            &(0..count).map(|i| vec![i]).collect::<Vec<_>>(),
        )
        .unwrap(),
        raw: raw.clone(),
        linear: raw,
    }
}
fn placeholders(m: &Material, start: usize) -> Vec<SentenceAnalysis> {
    m.sentence_ids()
        .into_iter()
        .skip(start)
        .map(|id| SentenceAnalysis {
            word_timing_policy: None,
            sentence_id: id,
            translation_source_hash: None,
            script: None,
            target_language: String::new(),
            translation: String::new(),
            fallback_reason: Some("批次原文粗范围提示".into()),
        })
        .collect()
}
fn fixture(fail_clean_translation: bool) -> Fixture {
    let stores = SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let idempotency = stores.idempotency.clone();
    let materials = stores.materials.clone();
    let queue = stores.queue.clone();
    let provider = Arc::new(Provider {
        calls: Mutex::new(vec![]),
        fail_clean_translation,
        observer: Mutex::new(None),
    });
    let spec = CoursePreparationSpec {
        text_batch_recipe: None,
        target_language: "zh-CN".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: None,
    };
    let mut plan =
        CourseBatchPlan::new(content_hash(b"original"), provider.identity().into(), 12000).unwrap();
    plan.target_window_ms = 4000;
    plan.preparation = Some(spec);
    let payload = b"{}".to_vec();
    let request_id = "019a0000-0000-7000-8000-000000009991".to_owned();
    stores
        .queue
        .enqueue(
            &NewProcessingJob {
                request_id: request_id.clone(),
                operation: ProcessingOperation::AudioSource,
                payload_hash: content_hash(&payload),
                payload,
                service_identity: provider.identity().into(),
                file_envelope: None,
                created_at_ms: 100,
            },
            None,
        )
        .unwrap();
    let worker = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "inline-owner".into(),
        ))
        .unwrap();
    let job = stores.queue.claim_next(&worker).unwrap().unwrap();
    let evidence = CourseBatchRawEvidence {
        task_id: "asr-original".into(),
        request_hash: content_hash(b"asr-request"),
        response_hash: content_hash(b"asr-wire"),
    };
    for step in [DispatchStep::Dispatched, DispatchStep::Sent] {
        journal
            .save(&Checkpoint {
                task_id: evidence.task_id.clone(),
                request_hash: evidence.request_hash.clone(),
                step,
                response_hash: None,
            })
            .unwrap()
    }
    journal
        .save_response(
            &Checkpoint {
                task_id: evidence.task_id.clone(),
                request_hash: evidence.request_hash.clone(),
                step: DispatchStep::ResponsePersisted,
                response_hash: Some(evidence.response_hash.clone()),
            },
            b"asr-wire",
        )
        .unwrap();
    let material = material(&plan, 2);
    let media = MediaAssets {
        acoustic_media_identity: None,
        acoustic_boundaries: None,
        source_media_path: None,
        material_id: material.material_id.clone(),
        raw_audio_path: "original.wav".into(),
        clean_audio_path: "original.wav".into(),
        rendered_sha256: content_hash(b"pcm"),
        contract: ProcessedAudioContract {
            source_pcm_samples: 192000,
            rendered_pcm_samples: 192000,
            sample_rate_hz: 16000,
            mute_spans: MuteSpans::default(),
        },
    };
    let mutation = CourseBatchAppendMutation {
        parent_request_id: request_id,
        worker,
        generation: job.generation,
        plan,
        batch_index: 0,
        expected_next_index: 0,
        new_analyses: placeholders(&material, 0),
        next_material: material,
        initial_media: Some(media),
        raw_evidence: vec![evidence],
        local_chunk_evidence: None,
        prepared_media: None,
    };
    let app = App::new(stores, provider.clone());
    app.append_course_batch(&mutation).unwrap();
    Fixture {
        app,
        provider,
        mutation,
        journal,
        idempotency,
        materials,
        queue,
    }
}
fn prefix(f: &Fixture) -> Result<linewise_app::preparation::PrefixPreparationSummary, AppError> {
    let snapshot = &f.mutation.next_material;
    let spec = f.mutation.plan.preparation.as_ref().unwrap();
    let hash = content_hash(&serde_json::to_vec(snapshot).unwrap());
    futures::executor::block_on(f.app.prepare_course_batch_prefix(snapshot, spec, |update| {
        let id = update.next.sentence_id.clone();
        let result = f
            .app
            .publish_course_batch_analyses(&CourseBatchAnalysisMutation {
                parent_request_id: f.mutation.parent_request_id.clone(),
                worker: f.mutation.worker.clone(),
                generation: f.mutation.generation,
                material_id: snapshot.material_id.clone(),
                expected_prefix_hash: hash.clone(),
                updates: vec![update],
            })?;
        Ok(result.updated_sentence_ids.contains(&id))
    }))
}
#[test]
fn prefix_publishes_original_translations_and_records_cleanup_without_changing_playback_or_media() {
    let f = fixture(false);
    let id = &f.mutation.next_material.material_id;
    let playing = f
        .app
        .playback(id, linewise_app::playback::PlaybackIntent::Play {})
        .unwrap();
    let before = f
        .app
        .playback(
            id,
            linewise_app::playback::PlaybackIntent::Clock {
                generation: playing.generation,
                position_ms: 500,
            },
        )
        .unwrap();
    let summary = prefix(&f).unwrap();
    assert_eq!(summary.published_sentence_ids.len(), 2);
    assert!(summary.conflicted_sentence_ids.is_empty());
    let course = f.app.course(id).unwrap();
    assert_eq!(
        course.sentences[1].clean_text,
        "um beta classroom words audible."
    );
    assert!(course.sentences[1].translation.is_some());
    assert!(course.sentences[1]
        .fallback_reason
        .as_deref()
        .unwrap()
        .contains("清洗候选已保存"));
    let after = f
        .app
        .playback(id, linewise_app::playback::PlaybackIntent::Snapshot {})
        .unwrap();
    assert_eq!(after.generation, before.generation);
    assert_eq!(after.position_ms, 500);
    assert!(after.playing);
    assert_eq!(after.audio_path, before.audio_path);
    let calls = f.provider.calls.lock().unwrap();
    assert!(calls.iter().any(|c| c["operation"] == "verify_equivalence"));
    assert_eq!(
        calls
            .iter()
            .filter(|c| c["operation"] == "translate")
            .count(),
        2
    );
    drop(calls);
    let count = f.provider.calls.lock().unwrap().len();
    prefix(&f).unwrap();
    assert_eq!(f.provider.calls.lock().unwrap().len(), count);
    assert!(f.journal.latest("asr-original").unwrap().is_some());
}
#[test]
fn growing_prefix_only_adds_new_translation_and_changed_boundary_context() {
    let mut f = fixture(false);
    prefix(&f).unwrap();
    let before = f.provider.calls.lock().unwrap().len();
    let mut next = f.mutation.clone();
    next.batch_index = 1;
    next.expected_next_index = 1;
    next.initial_media = None;
    next.next_material = material(&next.plan, 3);
    next.new_analyses = placeholders(&next.next_material, 2);
    f.app.append_course_batch(&next).unwrap();
    f.mutation = next;
    prefix(&f).unwrap();
    let calls = f.provider.calls.lock().unwrap();
    let added = &calls[before..];
    assert_eq!(
        added
            .iter()
            .filter(|c| c["operation"] == "rewrite_sentence")
            .count(),
        1
    );
    assert_eq!(
        added
            .iter()
            .filter(|c| c["operation"] == "translate")
            .count(),
        2
    );
    assert!(!added
        .iter()
        .any(|c| c["operation"] == "translate" && c["text"] == "Alpha complete sentence."));
}
#[test]
fn rejected_analysis_cas_is_reported_without_blocking_other_sentences() {
    let f = fixture(false);
    let snapshot = &f.mutation.next_material;
    let spec = f.mutation.plan.preparation.as_ref().unwrap();
    let accepted = AtomicUsize::new(0);
    let summary =
        futures::executor::block_on(f.app.prepare_course_batch_prefix(snapshot, spec, |_| {
            Ok(accepted.fetch_add(1, Ordering::SeqCst) > 0)
        }))
        .unwrap();
    assert_eq!(summary.conflicted_sentence_ids.len(), 1);
    assert_eq!(summary.published_sentence_ids.len(), 1);
}
struct PrefixOverlap {
    inner: Arc<Provider>,
    started: std::sync::atomic::AtomicBool,
    release: Mutex<Option<futures::channel::oneshot::Sender<()>>>,
    wait: Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
}
#[async_trait]
impl RawProvider for PrefixOverlap {
    fn identity(&self) -> &str {
        self.inner.identity()
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        if input["operation"] == "translate" && input["text"] == "Alpha complete sentence." {
            self.started.store(true, Ordering::SeqCst);
            let receiver = self.wait.lock().unwrap().take().unwrap();
            receiver.await.unwrap();
        }
        if input["operation"] == "rewrite_sentence"
            && input["sentence"]["raw_text"] == "um beta classroom words audible."
        {
            assert!(
                self.started.load(Ordering::SeqCst),
                "next cleanup must start while first translation is pending"
            );
            if let Some(release) = self.release.lock().unwrap().take() {
                let _ = release.send(());
            }
        }
        self.inner.send(task, bytes).await
    }
}
#[test]
fn prefix_reuses_common_bounded_overlap_instead_of_waiting_for_each_translation() {
    let mut f = fixture(false);
    let (send, receive) = futures::channel::oneshot::channel();
    let overlapping = Arc::new(PrefixOverlap {
        inner: f.provider.clone(),
        started: std::sync::atomic::AtomicBool::new(false),
        release: Mutex::new(Some(send)),
        wait: Mutex::new(Some(receive)),
    });
    f.app.replace_provider(overlapping.clone());
    let (done, result) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        done.send(prefix(&f)).unwrap();
    });
    let received = result.recv_timeout(std::time::Duration::from_secs(5));
    if received.is_err() {
        if let Some(release) = overlapping.release.lock().unwrap().take() {
            let _ = release.send(());
        }
        let _ = result.recv_timeout(std::time::Duration::from_secs(2));
    }
    worker.join().unwrap();
    let summary = received
        .expect("prefix should overlap translation and cleanup")
        .unwrap();
    assert_eq!(summary.published_sentence_ids.len(), 2);
    assert!(overlapping.started.load(Ordering::SeqCst));
}
#[test]
fn candidate_reuses_recorded_cleanup_without_creating_an_outer_receipt_or_changing_media() {
    let mut f = fixture(false);
    prefix(&f).unwrap();
    let before = f
        .provider
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|v| v["operation"] == "rewrite_sentence")
        .count();
    let id = f.mutation.next_material.material_id.clone();
    let spec = f.mutation.plan.preparation.clone().unwrap();
    let media = f.materials.media_assets(&id).unwrap();
    let result = futures::executor::block_on(f.app.prepare_course_candidate(&id, &spec)).unwrap();
    assert_eq!(
        result.course.sentences[1].clean_text,
        "beta classroom words audible."
    );
    assert!(!result.mute_spans.spans.is_empty());
    assert_eq!(f.materials.media_assets(&id).unwrap(), media);
    assert_eq!(
        f.app.course(&id).unwrap().sentences[1].clean_text,
        "um beta classroom words audible."
    );
    assert_eq!(
        f.provider
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["operation"] == "rewrite_sentence")
            .count(),
        before
    );
    assert_eq!(
        f.idempotency
            .begin_processing(
                &f.mutation.parent_request_id,
                "outer-receipt-probe",
                f.provider.identity(),
                None,
                100
            )
            .unwrap(),
        linewise_core::ports::IdemBegin::Fresh
    );
}
#[test]
fn candidate_clean_translation_failure_preserves_original_text_and_initial_translation() {
    let mut f = fixture(true);
    prefix(&f).unwrap();
    let id = f.mutation.next_material.material_id.clone();
    let spec = f.mutation.plan.preparation.clone().unwrap();
    let initial = f.app.course(&id).unwrap().sentences[1].translation.clone();
    let result = futures::executor::block_on(f.app.prepare_course_candidate(&id, &spec)).unwrap();
    assert_eq!(
        result.course.sentences[1].clean_text,
        "um beta classroom words audible."
    );
    assert!(result.mute_spans.spans.is_empty());
    assert_eq!(result.course.sentences[1].translation, initial);
    assert!(result.course.sentences[1]
        .fallback_reason
        .as_deref()
        .unwrap()
        .contains("已保留原文原声与初译"));
    assert_eq!(f.app.course(&id).unwrap().sentences[1].translation, initial);
}
#[test]
fn candidate_generation_keeps_live_course_media_and_playback_unchanged_even_during_provider_calls()
{
    let mut f = fixture(false);
    prefix(&f).unwrap();
    let id = f.mutation.next_material.material_id.clone();
    let spec = f.mutation.plan.preparation.clone().unwrap();
    let playing = f
        .app
        .playback(&id, linewise_app::playback::PlaybackIntent::Play {})
        .unwrap();
    let before = f
        .app
        .playback(
            &id,
            linewise_app::playback::PlaybackIntent::Clock {
                generation: playing.generation,
                position_ms: 500,
            },
        )
        .unwrap();
    let expected = f.materials.review_snapshot(&id).unwrap().unwrap();
    let media = f.materials.media_assets(&id).unwrap();
    let reader = f.app.playback_reader();
    let materials = f.materials.clone();
    let observed_id = id.clone();
    let observed_expected = expected.clone();
    let observed_media = media.clone();
    let generation = before.generation;
    *f.provider.observer.lock().unwrap() = Some(Arc::new(move || {
        assert_eq!(
            materials.review_snapshot(&observed_id).unwrap(),
            Some(observed_expected.clone())
        );
        assert_eq!(
            materials.media_assets(&observed_id).unwrap(),
            observed_media
        );
        let view = reader
            .command_if_cached(
                &observed_id,
                linewise_app::playback::PlaybackIntent::Snapshot {},
            )
            .unwrap()
            .unwrap();
        assert_eq!(view.generation, generation);
        assert_eq!(view.position_ms, 500);
        assert!(view.playing);
    }));
    let candidate =
        futures::executor::block_on(f.app.prepare_course_candidate(&id, &spec)).unwrap();
    assert_eq!(candidate.expected, expected);
    assert_eq!(
        candidate.course.sentences[1].clean_text,
        "beta classroom words audible."
    );
    assert!(!candidate.mute_spans.spans.is_empty());
    assert!(candidate.course.sentences[1]
        .fallback_reason
        .as_deref()
        .unwrap()
        .contains("粗范围"));
    assert!(!candidate.course.sentences[1]
        .fallback_reason
        .as_deref()
        .unwrap()
        .contains("清洗候选已保存"));
    assert_eq!(f.materials.review_snapshot(&id).unwrap(), Some(expected));
    assert_eq!(f.materials.media_assets(&id).unwrap(), media);
    let count = f.provider.calls.lock().unwrap().len();
    let again = futures::executor::block_on(f.app.prepare_course_candidate(&id, &spec)).unwrap();
    assert_eq!(again.analyses, candidate.analyses);
    assert_eq!(f.provider.calls.lock().unwrap().len(), count);
}
#[test]
fn original_candidate_fallback_uses_same_baseline_and_existing_original_translations() {
    let mut f = fixture(false);
    prefix(&f).unwrap();
    let id = f.mutation.next_material.material_id.clone();
    let spec = f.mutation.plan.preparation.clone().unwrap();
    let live = f.app.course(&id).unwrap();
    let candidate =
        futures::executor::block_on(f.app.prepare_course_candidate(&id, &spec)).unwrap();
    let count = f.provider.calls.lock().unwrap().len();
    let fallback = candidate
        .original_fallback("处理音轨失败：保留原版")
        .unwrap();
    assert_eq!(fallback.expected, candidate.expected);
    assert!(fallback.mute_spans.spans.is_empty());
    assert_eq!(
        fallback.course.sentences[1].clean_text,
        "um beta classroom words audible."
    );
    assert_eq!(
        fallback.course.sentences[1].translation,
        live.sentences[1].translation
    );
    assert!(fallback.analyses[1]
        .fallback_reason
        .as_deref()
        .unwrap()
        .contains("粗范围"));
    assert!(fallback.analyses[1]
        .fallback_reason
        .as_deref()
        .unwrap()
        .contains("处理音轨失败"));
    assert_eq!(f.provider.calls.lock().unwrap().len(), count);
}
#[test]
fn unknown_candidate_translation_keeps_initial_version_without_live_writes_or_resend() {
    let mut f = fixture(true);
    prefix(&f).unwrap();
    let id = f.mutation.next_material.material_id.clone();
    let spec = f.mutation.plan.preparation.clone().unwrap();
    let live = f.materials.review_snapshot(&id).unwrap().unwrap();
    let candidate =
        futures::executor::block_on(f.app.prepare_course_candidate(&id, &spec)).unwrap();
    assert_eq!(
        candidate.course.sentences[1].clean_text,
        "um beta classroom words audible."
    );
    assert_eq!(
        candidate.analyses[1].translation,
        live.analyses[1].as_ref().unwrap().translation
    );
    assert!(candidate.analyses[1]
        .fallback_reason
        .as_deref()
        .unwrap()
        .contains("已保留原文原声与初译"));
    assert_eq!(f.materials.review_snapshot(&id).unwrap(), Some(live));
    let count = f.provider.calls.lock().unwrap().len();
    futures::executor::block_on(f.app.prepare_course_candidate(&id, &spec)).unwrap();
    assert_eq!(f.provider.calls.lock().unwrap().len(), count);
}
#[test]
fn candidate_uses_frozen_choices_and_does_not_overwrite_a_concurrent_user_change() {
    let mut f = fixture(false);
    prefix(&f).unwrap();
    let id = f.mutation.next_material.material_id.clone();
    let spec = f.mutation.plan.preparation.clone().unwrap();
    let sentence_id = f.mutation.next_material.sentence_ids()[1].clone();
    let materials = f.materials.clone();
    let changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mark = changed.clone();
    let edited_id = sentence_id.clone();
    *f.provider.observer.lock().unwrap() = Some(Arc::new(move || {
        if !mark.swap(true, Ordering::SeqCst) {
            materials
                .save_sentence_choice(&linewise_core::execution::SentenceChoice {
                    playback_bounds: None,
                    sentence_id: edited_id.clone(),
                    restored: true,
                    adopted_ungrounded: false,
                })
                .unwrap();
        }
    }));
    let candidate =
        futures::executor::block_on(f.app.prepare_course_candidate(&id, &spec)).unwrap();
    assert!(changed.load(Ordering::SeqCst));
    assert!(!candidate.expected.choices[1].restored);
    assert!(
        f.materials
            .sentence_choice(&sentence_id)
            .unwrap()
            .unwrap()
            .restored
    );
    assert_eq!(
        candidate.course.sentences[1].clean_text,
        "beta classroom words audible."
    );
    assert_eq!(
        f.app.course(&id).unwrap().sentences[1].clean_text,
        "um beta classroom words audible."
    );
    assert_ne!(
        f.materials.review_snapshot(&id).unwrap(),
        Some(candidate.expected)
    );
}
#[test]
fn cancellation_after_candidate_wire_response_keeps_raw_and_live_baseline() {
    let mut f = fixture(false);
    prefix(&f).unwrap();
    let id = f.mutation.next_material.material_id.clone();
    let spec = f.mutation.plan.preparation.clone().unwrap();
    let before = f.materials.review_snapshot(&id).unwrap();
    let token = f.app.cancellation_token();
    *f.provider.observer.lock().unwrap() = Some(Arc::new(move || token.cancel()));
    assert!(matches!(
        futures::executor::block_on(f.app.prepare_course_candidate(&id, &spec)),
        Err(AppError::Cancelled)
    ));
    assert_eq!(f.materials.review_snapshot(&id).unwrap(), before);
    let input = f.provider.calls.lock().unwrap().last().unwrap().clone();
    let bytes = serde_json::to_vec(&input).unwrap();
    let task =
        content_hash(format!("{}:{}", f.provider.identity(), content_hash(&bytes)).as_bytes());
    assert!(f.journal.raw_response(&task).unwrap().is_some());
}
#[test]
fn original_fallback_keeps_a_user_choice_already_present_in_the_cas_baseline() {
    let mut f = fixture(false);
    prefix(&f).unwrap();
    let id = f.mutation.next_material.material_id.clone();
    let spec = f.mutation.plan.preparation.clone().unwrap();
    let sentence_id = f.mutation.next_material.sentence_ids()[1].clone();
    f.materials
        .save_sentence_choice(&linewise_core::execution::SentenceChoice {
            playback_bounds: None,
            sentence_id,
            restored: true,
            adopted_ungrounded: false,
        })
        .unwrap();
    let expected = f.materials.review_snapshot(&id).unwrap().unwrap();
    let candidate =
        futures::executor::block_on(f.app.prepare_course_candidate(&id, &spec)).unwrap();
    let fallback = candidate.original_fallback("音轨不可用，保留原版").unwrap();
    assert_eq!(fallback.expected, expected);
    assert!(fallback.course.sentences[1].restored);
    assert_eq!(
        fallback.course.sentences[1].clean_text,
        "um beta classroom words audible."
    );
    assert!(fallback.mute_spans.spans.is_empty());
    assert_eq!(f.materials.review_snapshot(&id).unwrap(), Some(expected));
}

#[test]
fn completed_received_prefix_stays_completed_when_a_later_batch_requires_review() {
    use linewise_core::{
        course_batches::{CourseBatchStage, StageActivity},
        processing_queue::{FailureKind, JobFailure},
    };
    let f = fixture(false);
    let job = f.queue.get(&f.mutation.parent_request_id).unwrap().unwrap();
    let _guard = f.app.enter_processing_progress(&job).unwrap();
    let summary = prefix(&f).unwrap();
    assert!(summary.conflicted_sentence_ids.is_empty());
    assert!(summary.pending_translation_sentence_ids.is_empty());
    for stage in [CourseBatchStage::Cleanup, CourseBatchStage::Translation] {
        let row = f
            .queue
            .stage_progress(&job.command.request_id)
            .unwrap()
            .into_iter()
            .find(|p| p.measurement.stage == stage)
            .unwrap();
        assert_eq!(row.measurement.status, StageActivity::Completed);
        assert_eq!(row.measurement.completed, 2);
        assert_eq!(row.measurement.total, Some(2));
    }
    // A later batch fails after the first received prefix actually committed.
    let current = f.queue.get(&job.command.request_id).unwrap().unwrap();
    f.queue
        .fail(
            &f.mutation.worker,
            &job.command.request_id,
            current.generation,
            current.revision,
            &JobFailure {
                kind: FailureKind::Manual,
                code: "semantic_grouping.v2.semantic_invalid_response".into(),
                task_id: Some("next-batch-response".into()),
                details: None,
            },
        )
        .unwrap();
    let rows = f.queue.stage_progress(&job.command.request_id).unwrap();
    for stage in [CourseBatchStage::Cleanup, CourseBatchStage::Translation] {
        let row = rows.iter().find(|p| p.measurement.stage == stage).unwrap();
        assert_eq!(row.measurement.status, StageActivity::Completed);
    }
    assert!(f
        .app
        .course(&f.mutation.next_material.material_id)
        .unwrap()
        .sentences
        .iter()
        .all(|s| s.translation.is_some()));
}
struct MissingPrefixTranslation(Arc<Provider>);
#[async_trait]
impl RawProvider for MissingPrefixTranslation {
    fn identity(&self) -> &str {
        self.0.identity()
    }
    async fn send(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(request).unwrap();
        if input["operation"] == "translate" && input["text"] == "Alpha complete sentence." {
            return Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            });
        }
        self.0.send(task, request).await
    }
}
#[test]
fn failed_translation_or_analysis_conflict_never_reports_prefix_translation_complete() {
    use linewise_core::course_batches::{CourseBatchStage, StageActivity};
    for conflict in [false, true] {
        let mut f = fixture(false);
        if !conflict {
            f.app
                .replace_provider(Arc::new(MissingPrefixTranslation(f.provider.clone())));
        }
        let job = f.queue.get(&f.mutation.parent_request_id).unwrap().unwrap();
        let _guard = f.app.enter_processing_progress(&job).unwrap();
        if conflict {
            // Model work returns, but neither analysis is allowed to overwrite
            // the concurrent user version. Counts cannot establish success.
            let summary = futures::executor::block_on(f.app.prepare_course_batch_prefix(
                &f.mutation.next_material,
                f.mutation.plan.preparation.as_ref().unwrap(),
                |_| Ok(false),
            ))
            .unwrap();
            assert_eq!(summary.conflicted_sentence_ids.len(), 2);
        } else {
            assert_eq!(
                prefix(&f).unwrap().pending_translation_sentence_ids.len(),
                1
            );
        }
        let rows = f.queue.stage_progress(&job.command.request_id).unwrap();
        let translation = rows
            .iter()
            .find(|p| p.measurement.stage == CourseBatchStage::Translation)
            .unwrap();
        assert_eq!(translation.measurement.status, StageActivity::Failed);
        if conflict {
            assert_eq!(
                rows.iter()
                    .find(|p| p.measurement.stage == CourseBatchStage::Cleanup)
                    .unwrap()
                    .measurement
                    .status,
                StageActivity::Failed
            );
        }
        assert!(f
            .queue
            .get(&job.command.request_id)
            .unwrap()
            .unwrap()
            .result
            .is_none());
    }
}
