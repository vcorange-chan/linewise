#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! Public queued Prepare(Some) adoption; synthetic services and private SQLite.
use async_trait::async_trait;
use linewise_app::{
    preparation::{
        BatchReviewMode, BatchReviewSpec, BatchReviewThinkingRecipe, PrepareCourseRequest,
    },
    App,
};
use linewise_bootstrap::{
    assemble, defaults, media, processing_queue::ProcessingCommand,
    processing_runtime::ProcessingRuntime,
};
use linewise_core::{
    cachekey::content_hash, execution::Material, Subtitle, SubtitleCue, TaskLifecycle, WordSpan,
};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
struct Service {
    fail_review: bool,
    calls: Mutex<Vec<String>>,
}
#[async_trait]
impl RawProvider for Service {
    fn identity(&self) -> &str {
        "explicit-review-adoption-fixture"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: Value = serde_json::from_slice(bytes).unwrap();
        let op = input["operation"].as_str().unwrap();
        self.calls.lock().unwrap().push(op.into());
        let value = match op {
            "rewrite_sentence" => {
                json!({"schema_version":2,"ops":[{"op":"delete","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":"filler"},{"op":"keep","src_span":{"start":3,"end":input["sentence"]["raw_text"].as_str().unwrap().chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
            }
            "translate" => json!({"translation":"处理者译文"}),
            "review_batch" if self.fail_review => {
                return Err(ProviderError::RejectedPermanent {
                    code: 400,
                    detail: "synthetic optional review failure".into(),
                })
            }
            "review_batch" => {
                json!({"schema_version":1,"corrections":[{"sentence_id":input["items"][0]["sentence_id"],"translation":"核对者译文"}]})
            }
            other => panic!("unexpected operation {other}"),
        };
        Ok(serde_json::to_vec(&value).unwrap())
    }
}
fn fixture(audio: bool, fail_review: bool) -> (App, Arc<Service>, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "review-prepare-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let provider = Arc::new(Service {
        fail_review,
        calls: Mutex::new(vec![]),
    });
    let ports = defaults::sqlite(root.join("app.sqlite"), provider.clone()).unwrap();
    let app = assemble(ports);
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 0,
            start_ms: 100,
            end_ms: 1900,
            end_estimated: false,
            text: "um we can go home now".into(),
            words: "um we can go home now"
                .split_whitespace()
                .enumerate()
                .map(|(i, text)| WordSpan {
                    text: text.into(),
                    start_ms: 100 + i as u64 * 300,
                    end_ms: 300 + i as u64 * 300,
                    confidence: None,
                })
                .collect(),
        }],
    };
    let material = Material {
        material_id: "explicit-course".into(),
        source_hash: content_hash(b"fixture"),
        processing_fingerprint: "fixture".into(),
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    };
    // The public storage port persists input; the production queue owns publication.
    let stores = linewise_storage::SqliteStores::open(root.join("app.sqlite")).unwrap();
    stores.materials.put(&material).unwrap();
    if audio {
        let pcm = root.join("source.wav");
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&64036_u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&16000_u32.to_le_bytes());
        bytes.extend_from_slice(&32000_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&64000_u32.to_le_bytes());
        for _ in 0..32000 {
            bytes.extend_from_slice(&1200_i16.to_le_bytes());
        }
        std::fs::write(&pcm, bytes).unwrap();
        media::attach_pcm(
            &app,
            &material.material_id,
            &pcm,
            &root.join("media"),
            &ProcessControl::default(),
        )
        .unwrap();
    }
    (app, provider, root)
}
fn run(audio: bool, mode: BatchReviewMode, target: &str, fail_review: bool) {
    let (app, provider, root) = fixture(audio, fail_review);
    let before_media = app.media_assets("explicit-course").unwrap();
    let mut runtime = ProcessingRuntime::start(app, "explicit-review-fixture".into()).unwrap();
    let handle = runtime.handle();
    let command = ProcessingCommand::Prepare {
        translation_recipe: None,
        request: PrepareCourseRequest {
            request_id: "019a0000-0000-7000-8000-000000009712".into(),
            material_id: "explicit-course".into(),
            target_language: target.into(),
            batch_review: Some(BatchReviewSpec {
                mode,
                thinking_recipe: (mode == BatchReviewMode::Configured)
                    .then_some(BatchReviewThinkingRecipe::EnabledV1),
            }),
        },
    };
    handle
        .enqueue(command.clone(), 100, &ProcessControl::default())
        .unwrap();
    let job = futures::executor::block_on(handle.wait(command.request_id())).unwrap();
    assert_eq!(job.state, TaskLifecycle::Completed, "{:?}", job.failure);
    let course: Value = serde_json::from_slice(job.result.as_ref().unwrap()).unwrap();
    assert_eq!(
        course["sentences"][0]["clean_text"], "we can go home now",
        "{course:#}"
    );
    if target.is_empty() {
        assert!(course["sentences"][0]["translation"].is_null());
    } else {
        assert_eq!(
            course["sentences"][0]["translation"],
            if mode == BatchReviewMode::Configured && !fail_review {
                "核对者译文"
            } else {
                "处理者译文"
            }
        );
    }
    if fail_review {
        assert!(course["sentences"][0]["fallback_reason"]
            .as_str()
            .unwrap()
            .contains("批次核对未完成"));
    }
    let count = provider.calls.lock().unwrap().len();
    assert_eq!(
        provider
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|op| op.as_str() == "review_batch")
            .count(),
        usize::from(mode == BatchReviewMode::Configured)
    );
    if target.is_empty() {
        assert!(!provider
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|op| op == "translate"));
    }
    assert!(!provider
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|op| op == "verify_equivalence"));
    handle
        .enqueue(command.clone(), 101, &ProcessControl::default())
        .unwrap();
    assert_eq!(provider.calls.lock().unwrap().len(), count);
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
    let app = assemble(defaults::sqlite(root.join("app.sqlite"), provider.clone()).unwrap());
    let media = app.media_assets("explicit-course").unwrap();
    if audio {
        let media = media.unwrap();
        let before = before_media.unwrap();
        assert_eq!(media.raw_audio_path, before.raw_audio_path);
        assert_ne!(media.clean_audio_path, media.raw_audio_path);
        assert!(!media.contract.mute_spans.spans.is_empty());
        linewise_media::wav::verify_rendered(
            std::path::Path::new(&media.clean_audio_path),
            &media.contract,
            &ProcessControl::default(),
        )
        .unwrap();
    } else {
        assert!(media.is_none());
    }
    assert_eq!(
        serde_json::to_value(app.course("explicit-course").unwrap()).unwrap(),
        course
    );
    let mut reopened = ProcessingRuntime::start(app, "explicit-review-reopened".into()).unwrap();
    let handle = reopened.handle();
    let replay = handle
        .enqueue(command, 200, &ProcessControl::default())
        .unwrap();
    assert_eq!(replay.state, TaskLifecycle::Completed);
    assert_eq!(provider.calls.lock().unwrap().len(), count);
    reopened.shutdown().unwrap();
}
#[test]
fn explicit_reviewed_text_only_publishes_and_cold_replays_without_fake_media() {
    run(false, BatchReviewMode::Configured, "zh", false);
}
#[test]
fn explicit_review_failure_publishes_main_draft_with_matching_rendered_audio() {
    run(true, BatchReviewMode::Configured, "zh", true);
}
#[test]
fn explicit_source_only_disabled_keeps_no_translation_or_reviewer_calls() {
    run(false, BatchReviewMode::Disabled, "", false);
}
