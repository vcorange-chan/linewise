//! Shared preparation scheduling tests; synthetic provider, private SQLite only.
use async_trait::async_trait;
use linewise_app::{preparation::PrepareCourseRequest, App};
use linewise_core::{
    cachekey::content_hash,
    course_batches::{CourseBatchStage, StageActivity},
    execution::Material,
    ports::{MaterialRepo, ProcessingQueueRepo},
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    Stage, Subtitle, SubtitleCue,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::{Arc, Mutex};
struct Interleaved {
    materials: Arc<dyn MaterialRepo>,
    queue: Arc<dyn ProcessingQueueRepo>,
    first_id: String,
    request_id: String,
    seen: Mutex<Vec<serde_json::Value>>,
    fail_first: bool,
}
#[async_trait]
impl RawProvider for Interleaved {
    fn identity(&self) -> &str {
        "prepare-interleave-test"
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let op = request["operation"].as_str().unwrap();
        if op == "rewrite_sentence"
            && request["sentence"]["raw_text"] == "Second complete sentence."
        {
            let first = self
                .materials
                .analysis(&self.first_id)
                .unwrap()
                .expect("first sentence must already be saved before cleaning second");
            assert_eq!(first.translation.is_empty(), self.fail_first);
            let rows = self.queue.stage_progress(&self.request_id).unwrap();
            let translation = rows
                .iter()
                .find(|r| r.measurement.stage == CourseBatchStage::Translation)
                .unwrap();
            assert_eq!(
                translation.measurement.completed,
                if self.fail_first { 0 } else { 1 }
            );
            assert_eq!(translation.measurement.total, Some(2));
        }
        self.seen.lock().unwrap().push(request.clone());
        match op {
   "rewrite_sentence"=>Ok(serde_json::to_vec(&serde_json::json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":request["sentence"]["raw_text"].as_str().unwrap().chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]})).unwrap()),
   "translate"=>{assert!(request.get("context").is_none());assert_eq!(request["normalize_algo_version"],1);if self.fail_first && request["text"]=="First complete sentence." {Err(ProviderError::Ambiguous{task_ref:task.into()})} else {Ok(serde_json::to_vec(&serde_json::json!({"translation":format!("Translated {}",request["text"].as_str().unwrap())})).unwrap())}},
   _=>panic!("unexpected operation {op}"),
  }
    }
}
fn fixture(
    fail_first: bool,
    prior_translate: bool,
) -> (
    App,
    Arc<Interleaved>,
    PrepareCourseRequest,
    linewise_app::processing_progress::ProcessingProgressGuard,
) {
    let stores = SqliteStores::memory().unwrap();
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![
            SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 1000,
                end_estimated: false,
                text: "First complete sentence.".into(),
                words: vec![],
            },
            SubtitleCue {
                id: 1,
                start_ms: 1000,
                end_ms: 2000,
                end_estimated: false,
                text: "Second complete sentence.".into(),
                words: vec![],
            },
        ],
    };
    let material = Material {
        material_id: "interleaved".into(),
        source_hash: "source".into(),
        processing_fingerprint: "recipe".into(),
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    };
    stores.materials.put(&material).unwrap();
    let request = PrepareCourseRequest {
        text_batch_recipe: None,
        batch_review: None,
        request_id: "019a0000-0000-7000-8000-000000009955".into(),
        material_id: material.material_id.clone(),
        target_language: "zh-CN".into(),
    };
    let payload = b"{}".to_vec();
    stores
        .queue
        .enqueue(
            &NewProcessingJob {
                request_id: request.request_id.clone(),
                operation: ProcessingOperation::Prepare,
                payload_hash: content_hash(&payload),
                payload,
                service_identity: "prepare-interleave-test".into(),
                file_envelope: None,
                created_at_ms: 100,
            },
            None,
        )
        .unwrap();
    let worker = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "prepare-worker".into(),
        ))
        .unwrap();
    let mut job = stores.queue.claim_next(&worker).unwrap().unwrap();
    if prior_translate {
        job = stores
            .queue
            .progress(
                &worker,
                &request.request_id,
                job.generation,
                job.revision,
                Stage::Translate,
            )
            .unwrap();
    }
    let provider = Arc::new(Interleaved {
        materials: stores.materials.clone(),
        queue: stores.queue.clone(),
        first_id: material.sentence_ids()[0].clone(),
        request_id: request.request_id.clone(),
        seen: Mutex::new(vec![]),
        fail_first,
    });
    let app = App::new(stores, provider.clone());
    let guard = app.enter_processing_progress(&job).unwrap();
    (app, provider, request, guard)
}
#[test]
fn each_sentence_is_translated_and_durable_before_next_cleanup_without_changing_wire_or_replay() {
    futures::executor::block_on(async {
        let (mut app, provider, request, _guard) = fixture(false, false);
        let course = app.prepare_course(request.clone(), 100).await.unwrap();
        assert_eq!(course.sentences.len(), 2);
        assert!(course.sentences.iter().all(|s| s.translation.is_some()));
        let seen = provider.seen.lock().unwrap().clone();
        assert_eq!(
            seen.iter()
                .map(|r| r["operation"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "rewrite_sentence",
                "translate",
                "rewrite_sentence",
                "translate"
            ]
        );
        let rows = provider.queue.stage_progress(&request.request_id).unwrap();
        for stage in [CourseBatchStage::Cleanup, CourseBatchStage::Translation] {
            let row = rows.iter().find(|r| r.measurement.stage == stage).unwrap();
            assert_eq!(row.measurement.completed, 2);
            assert_eq!(row.percent, Some(100));
            assert_eq!(row.measurement.status, StageActivity::Completed)
        }
        app.prepare_course(request, 101).await.unwrap();
        assert_eq!(provider.seen.lock().unwrap().len(), 4);
    });
}
#[test]
fn optional_translation_failure_keeps_sentence_and_progress_does_not_claim_all_translated() {
    futures::executor::block_on(async {
        let (mut app, provider, request, _guard) = fixture(true, false);
        let course = app.prepare_course(request.clone(), 100).await.unwrap();
        assert!(course.sentences[0].translation.is_none());
        assert!(course.sentences[0].fallback_reason.is_some());
        assert!(course.sentences[1].translation.is_some());
        let rows = provider.queue.stage_progress(&request.request_id).unwrap();
        let row = rows
            .iter()
            .find(|r| r.measurement.stage == CourseBatchStage::Translation)
            .unwrap();
        assert_eq!(row.measurement.completed, 1);
        assert_eq!(row.percent, Some(50));
        assert_eq!(row.measurement.status, StageActivity::Failed);
        assert_eq!(provider.seen.lock().unwrap().len(), 4);
    });
}
#[test]
fn restoring_translate_high_water_never_regresses_legacy_queue_stage_to_rewrite() {
    futures::executor::block_on(async {
        let (mut app, provider, request, _guard) = fixture(false, true);
        app.prepare_course(request.clone(), 100).await.unwrap();
        assert_eq!(
            provider
                .queue
                .get(&request.request_id)
                .unwrap()
                .unwrap()
                .stage,
            Some(Stage::Translate)
        );
        assert_eq!(provider.seen.lock().unwrap().len(), 4);
    });
}
#[test]
fn raw_batch_placeholder_is_not_mistaken_for_finished_cleanup_and_keeps_coarse_notice() {
    futures::executor::block_on(async {
        let (mut app, provider, request, _guard) = fixture(false, false);
        provider
            .materials
            .save_analysis(&linewise_core::execution::SentenceAnalysis {
                word_timing_policy: None,
                translation_source_hash: None,
                sentence_id: provider.first_id.clone(),
                script: None,
                target_language: String::new(),
                translation: String::new(),
                fallback_reason: Some("接缝粗块：保留完整原文原声".into()),
            })
            .unwrap();
        let course = app.prepare_course(request, 100).await.unwrap();
        assert!(course.sentences[0].translation.is_some());
        assert!(course.sentences[0]
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("接缝粗块"));
        assert_eq!(
            provider
                .seen
                .lock()
                .unwrap()
                .iter()
                .filter(|i| i["operation"] == "rewrite_sentence")
                .count(),
            2
        );
    });
}
#[test]
fn legacy_unknown_translation_is_not_upgraded_or_resent_under_a_new_recipe() {
    futures::executor::block_on(async {
        let (mut app, provider, request, _guard) = fixture(true, false);
        app.prepare_course(request.clone(), 100).await.unwrap();
        let count = provider.seen.lock().unwrap().len();
        assert!(app
            .prepare_course_with_recipe(
                request,
                Some(linewise_app::preparation::PreparationTranslationRecipe::NeighborContextV1),
                101
            )
            .await
            .is_err());
        let seen = provider.seen.lock().unwrap();
        assert_eq!(seen.len(), count);
        assert!(seen
            .iter()
            .all(|v| v.get("translation_recipe").is_none() && v.get("context").is_none()));
    });
}
