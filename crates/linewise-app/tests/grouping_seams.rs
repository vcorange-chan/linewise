//! Protocol fixtures exercise real App/executor/SQLite; no model-quality claim.
use async_trait::async_trait;
use linewise_app::{
    cancellation::CancellationToken, contract::ProcessSubtitleRequest,
    text_import::ProcessTextRequest, App, AppError,
};
use linewise_core::{execution::ReadingReason, SubtitleFormat};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy)]
enum Outcome {
    Keep,
    Merge,
    Insufficient,
    Unknown,
    ExtraField,
    Rejected,
    Cancelled,
}
struct Semantic {
    outcome: Outcome,
    requests: Mutex<Vec<(String, Value)>>,
    cancel_at_seam: Option<CancellationToken>,
    whole_text: bool,
}
impl Semantic {
    fn new(outcome: Outcome) -> Self {
        Self {
            outcome,
            requests: Mutex::default(),
            cancel_at_seam: None,
            whole_text: false,
        }
    }
    fn count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}
#[async_trait]
impl RawProvider for Semantic {
    fn identity(&self) -> &str {
        "seam-protocol-fixture-v1"
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        assert!(bytes.len() <= 32 * 1024);
        let input: Value = serde_json::from_slice(bytes).unwrap();
        self.requests
            .lock()
            .unwrap()
            .push((task.into(), input.clone()));
        if input["mode"] == "grouping_seam" {
            let left = input["left_sentences"].as_array().unwrap();
            let right = input["right_sentences"].as_array().unwrap();
            assert!((1..=2).contains(&left.len()) && (1..=2).contains(&right.len()));
            assert!(
                left.iter()
                    .chain(right)
                    .map(|s| s.as_str().unwrap().chars().count())
                    .sum::<usize>()
                    <= 4096
            );
            if let Some(cancel) = &self.cancel_at_seam {
                cancel.cancel();
            }
            return match self.outcome {
                Outcome::Unknown => Err(ProviderError::Ambiguous {
                    task_ref: task.into(),
                }),
                Outcome::ExtraField => Ok(br#"{"decision":"keep","text":"injected"}"#.to_vec()),
                Outcome::Rejected => Err(ProviderError::RejectedPermanent {
                    code: 400,
                    detail: "fixture seam rejected".into(),
                }),
                Outcome::Cancelled => Err(ProviderError::Cancelled),
                Outcome::Keep => Ok(br#"{"decision":"keep"}"#.to_vec()),
                Outcome::Merge => Ok(br#"{"decision":"merge"}"#.to_vec()),
                Outcome::Insufficient => Ok(br#"{"decision":"insufficient"}"#.to_vec()),
            };
        }
        if let Some(text) = input.get("text").and_then(Value::as_str) {
            let sentences = if self.whole_text {
                vec![text]
            } else {
                text.split_inclusive("\r\n\r\n").collect()
            };
            return Ok(serde_json::to_vec(&json!({"sentences":sentences})).unwrap());
        }
        let count = input["cues"].as_array().unwrap().len();
        let groups = (0..count)
            .step_by(2)
            .map(|i| (i..(i + 2).min(count)).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        Ok(serde_json::to_vec(&json!({"groups":groups})).unwrap())
    }
}
struct Unsupported;
#[async_trait]
impl RawProvider for Unsupported {
    fn identity(&self) -> &str {
        "seam-unsupported-alignment-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        Ok(br#"{"status":"unsupported","subtitle":null,"reason":"fixture"}"#.to_vec())
    }
}
fn subtitle() -> ProcessSubtitleRequest {
    let source = (0..130)
        .map(|i| {
            let start = i * 1000;
            let stamp = |ms: usize| {
                format!(
                    "{:02}:{:02}:{:02},{:03}",
                    ms / 3_600_000,
                    ms / 60_000 % 60,
                    ms / 1000 % 60,
                    ms % 1000
                )
            };
            format!(
                "{}\n{} --> {}\nword{i}.\n\n",
                i + 1,
                stamp(start),
                stamp(start + 900)
            )
        })
        .collect::<String>()
        .into_bytes();
    ProcessSubtitleRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000091".into(),
        source,
        format: SubtitleFormat::Srt,
        language: "en".into(),
        media_duration_ms: None,
    }
}
fn text_request(text: &str) -> ProcessTextRequest {
    ProcessTextRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000092".into(),
        source: text.as_bytes().to_vec(),
        language: "en".into(),
        audio_path: Some("fixture.wav".into()),
        audio_hash: Some("a".repeat(64)),
        audio_duration_ms: Some(120_000),
    }
}

#[test]
fn merging_only_original_seam_edges_preserves_every_cue_once_and_completed_uuid_replays() {
    futures::executor::block_on(async {
        for outcome in [Outcome::Keep, Outcome::Merge] {
            let semantic = Arc::new(Semantic::new(outcome));
            let mut app = App::new(SqliteStores::memory().unwrap(), semantic.clone());
            let request = subtitle();
            let result = app.process_subtitle(request.clone(), 100).await.unwrap();
            assert_eq!(semantic.count(), 5); // 3 base windows, 2 durable seams
            let material = app.material(&result.material_id).unwrap().unwrap();
            assert_eq!(material.raw.cues.len(), 130);
            assert_eq!(
                material
                    .sentences
                    .iter()
                    .flat_map(|s| s.first_cue_index..=s.last_cue_index)
                    .collect::<Vec<_>>(),
                (0..130).collect::<Vec<_>>()
            );
            assert_eq!(
                material.sentences.len(),
                if matches!(outcome, Outcome::Merge) {
                    63
                } else {
                    65
                }
            );
            if matches!(outcome, Outcome::Merge) {
                assert!(material
                    .sentences
                    .iter()
                    .any(|s| s.first_cue_index == 62 && s.last_cue_index == 65));
                assert!(material
                    .sentences
                    .iter()
                    .any(|s| s.first_cue_index == 126 && s.last_cue_index == 129));
            }
            assert_eq!(app.process_subtitle(request, 101).await.unwrap(), result);
            assert_eq!(semantic.count(), 5);
        }
    });
}

#[test]
fn uncertain_seams_save_only_local_coarse_blocks_without_guessing_or_redispatch() {
    futures::executor::block_on(async {
        for outcome in [
            Outcome::Unknown,
            Outcome::ExtraField,
            Outcome::Insufficient,
            Outcome::Rejected,
        ] {
            let stores = SqliteStores::memory().unwrap();
            let journal = stores.checkpoints.clone();
            let semantic = Arc::new(Semantic::new(outcome));
            let mut app = App::new(stores, semantic.clone());
            let result = app.process_subtitle(subtitle(), 100).await.unwrap();
            let material = app.material(&result.material_id).unwrap().unwrap();
            assert_eq!(material.sentences.len(), 63);
            assert_eq!(
                material
                    .sentences
                    .iter()
                    .flat_map(|s| s.first_cue_index..=s.last_cue_index)
                    .collect::<Vec<_>>(),
                (0..130).collect::<Vec<_>>()
            );
            let coarse = material
                .sentences
                .iter()
                .filter(|s| s.fidelity == linewise_core::SplitFidelity::Degraded)
                .collect::<Vec<_>>();
            assert_eq!(coarse.len(), 2);
            assert_eq!(
                (
                    coarse[0].first_cue_index,
                    coarse[0].last_cue_index,
                    coarse[0].start_ms,
                    coarse[0].end_ms
                ),
                (62, 65, 62_000, 65_900)
            );
            assert_eq!(
                (coarse[1].first_cue_index, coarse[1].last_cue_index),
                (126, 129)
            );
            assert!(coarse.iter().all(|s| s.words.is_empty()));
            let view = app.course(&result.material_id).unwrap();
            assert_eq!(
                view.sentences
                    .iter()
                    .filter(|s| s
                        .fallback_reason
                        .as_deref()
                        .is_some_and(|reason| reason.contains("粗块")))
                    .count(),
                2
            );
            assert_eq!(app.process_subtitle(subtitle(), 101).await.unwrap(), result);
            assert_eq!(semantic.count(), 5);
            let requests = semantic.requests.lock().unwrap();
            for index in [3, 4] {
                assert_eq!(requests[index].1["mode"], "grouping_seam");
                assert_eq!(
                    journal.raw_response(&requests[index].0).unwrap().is_some(),
                    !matches!(outcome, Outcome::Unknown | Outcome::Rejected)
                );
            }
        }
    });
}

#[test]
fn cancelling_on_a_seam_saves_raw_and_stops_the_next_then_explicit_resume_reuses_it() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let journal = stores.checkpoints.clone();
        let mut app = App::new(stores, Arc::new(Semantic::new(Outcome::Keep)));
        let cancel = app.cancellation_token();
        let semantic = Arc::new(Semantic {
            cancel_at_seam: Some(cancel.clone()),
            ..Semantic::new(Outcome::Merge)
        });
        app.replace_provider(semantic.clone());
        assert!(matches!(
            app.process_subtitle(subtitle(), 100).await,
            Err(AppError::Cancelled)
        ));
        assert_eq!(semantic.count(), 4);
        let task = semantic.requests.lock().unwrap()[3].0.clone();
        assert!(journal.raw_response(&task).unwrap().is_some());
        cancel.reset(); // explicit user resume, no automatic retry
                        // The next seam cancels again; its own raw response is also retained.
        assert!(matches!(
            app.process_subtitle(subtitle(), 101).await,
            Err(AppError::Cancelled)
        ));
        assert_eq!(semantic.count(), 5);
        cancel.reset();
        assert!(app.process_subtitle(subtitle(), 102).await.is_ok());
        assert_eq!(semantic.count(), 5);
    });
}

#[test]
fn text_seam_merges_are_exact_and_overbudget_complete_context_becomes_real_reading() {
    futures::executor::block_on(async {
        let text = "  Exact🙂 e\u{301}。\r\n\r\n".repeat(1000);
        for whole_text in [false, true] {
            let stores = SqliteStores::memory().unwrap();
            let materials = stores.materials.clone();
            let semantic = Arc::new(Semantic {
                whole_text,
                ..Semantic::new(Outcome::Merge)
            });
            let mut app = App::new(stores, semantic.clone());
            let result = app
                .process_text(text_request(&text), Some(Arc::new(Unsupported)), 100)
                .await
                .unwrap();
            let reading = materials.get_reading(&result.material_id).unwrap().unwrap();
            assert_eq!(reading.raw_text, text);
            assert_eq!(reading.sentences.concat(), text);
            assert_eq!(
                reading.reason,
                if whole_text {
                    ReadingReason::SegmentationFailed
                } else {
                    ReadingReason::AlignmentUnavailable
                }
            );
            let requests = semantic.requests.lock().unwrap();
            let seams = requests
                .iter()
                .filter(|(_, v)| v["mode"] == "grouping_seam")
                .count();
            if whole_text {
                assert_eq!(seams, 0);
            } else {
                assert!(seams > 1);
                assert_eq!(reading.sentences.len(), 1000 - seams);
            }
        }
    });
}

#[test]
fn context_budget_reduces_sentence_count_without_clipping_any_sentence() {
    futures::executor::block_on(async {
        let sentence = format!("{}\r\n\r\n", "原".repeat(1300));
        let text = sentence.repeat(8);
        let stores = SqliteStores::memory().unwrap();
        let semantic = Arc::new(Semantic::new(Outcome::Keep));
        let mut app = App::new(stores, semantic.clone());
        app.process_text(text_request(&text), Some(Arc::new(Unsupported)), 100)
            .await
            .unwrap();
        let requests = semantic.requests.lock().unwrap();
        let seams = requests
            .iter()
            .filter(|(_, v)| v["mode"] == "grouping_seam")
            .collect::<Vec<_>>();
        assert_eq!(seams.len(), 2);
        for (_, request) in seams {
            let left = request["left_sentences"].as_array().unwrap();
            let right = request["right_sentences"].as_array().unwrap();
            assert_eq!(left.len(), 1);
            assert_eq!(right.len(), 2);
            assert!(left
                .iter()
                .chain(right)
                .all(|s| s.as_str().unwrap() == sentence));
        }
    });
}

#[test]
fn overbudget_seam_keeps_reliable_original_ranges_as_one_explicit_coarse_block() {
    futures::executor::block_on(async {
        let semantic = Arc::new(Semantic::new(Outcome::Keep));
        let mut app = App::new(SqliteStores::memory().unwrap(), semantic.clone());
        let mut request = subtitle();
        let huge = "x".repeat(5000);
        request.source = format!("1\n00:00:00,000 --> 00:00:01,000\n{huge}\n\n2\n00:00:02,000 --> 00:00:03,000\n{huge}\n").into_bytes();
        let result = app.process_subtitle(request, 100).await.unwrap();
        let material = app.material(&result.material_id).unwrap().unwrap();
        assert_eq!(material.sentences.len(), 1);
        let coarse = &material.sentences[0];
        assert_eq!((coarse.start_ms, coarse.end_ms), (0, 3000));
        assert_eq!(coarse.raw_text, format!("{huge} {huge}"));
        assert_eq!(coarse.fidelity, linewise_core::SplitFidelity::Degraded);
        assert!(coarse.words.is_empty());
        assert_eq!(semantic.count(), 0);
    });
}

struct MustNotAlign;
#[async_trait]
impl RawProvider for MustNotAlign {
    fn identity(&self) -> &str {
        "must-not-align-uncertain-whole-sentences"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("unconfirmed sentence seams must retain a reading draft, not request fake whole-sentence alignment")
    }
}

#[test]
fn uncertain_text_seams_preserve_exact_window_results_as_a_labelled_reading_draft() {
    futures::executor::block_on(async {
        let text = "  Exact🙂 e\u{301}。\r\n\r\n".repeat(1000);
        for outcome in [Outcome::Unknown, Outcome::ExtraField, Outcome::Insufficient] {
            let stores = SqliteStores::memory().unwrap();
            let materials = stores.materials.clone();
            let semantic = Arc::new(Semantic::new(outcome));
            let mut app = App::new(stores, semantic.clone());
            let result = app
                .process_text(text_request(&text), Some(Arc::new(MustNotAlign)), 100)
                .await
                .unwrap();
            let reading = materials.get_reading(&result.material_id).unwrap().unwrap();
            assert_eq!(reading.raw_text, text);
            assert_eq!(reading.sentences.concat(), text);
            assert!(reading.sentences.len() > 1);
            assert_eq!(reading.reason, ReadingReason::SegmentationFailed);
            assert!(app.course(&result.material_id).unwrap().reading_only);
            let calls = semantic.count();
            assert_eq!(
                app.process_text(text_request(&text), Some(Arc::new(MustNotAlign)), 101)
                    .await
                    .unwrap(),
                result
            );
            assert_eq!(semantic.count(), calls);
        }
    });
}

#[test]
fn provider_cancelled_seam_still_cancels_instead_of_publishing_partial_success() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let materials = stores.materials.clone();
        let semantic = Arc::new(Semantic::new(Outcome::Cancelled));
        let mut app = App::new(stores, semantic.clone());
        assert!(matches!(
            app.process_subtitle(subtitle(), 100).await,
            Err(AppError::Provider(ProviderError::Cancelled))
        ));
        assert!(materials.list().unwrap().is_empty());
        assert_eq!(semantic.count(), 4);
    });
}

#[test]
fn terminal_seam_receipts_resume_as_coarse_evidence_without_a_second_dispatch() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let mut app = App::new(stores, Arc::new(Semantic::new(Outcome::Keep)));
        let cancel = app.cancellation_token();
        let semantic = Arc::new(Semantic {
            cancel_at_seam: Some(cancel.clone()),
            ..Semantic::new(Outcome::Rejected)
        });
        app.replace_provider(semantic.clone());
        assert!(matches!(
            app.process_subtitle(subtitle(), 100).await,
            Err(AppError::Cancelled)
        ));
        assert_eq!(semantic.count(), 4);
        cancel.reset();
        assert!(matches!(
            app.process_subtitle(subtitle(), 101).await,
            Err(AppError::Cancelled)
        ));
        assert_eq!(semantic.count(), 5);
        cancel.reset();
        let result = app.process_subtitle(subtitle(), 102).await.unwrap();
        assert_eq!(semantic.count(), 5);
        let material = app.material(&result.material_id).unwrap().unwrap();
        assert_eq!(
            material
                .sentences
                .iter()
                .filter(|s| s.fidelity == linewise_core::SplitFidelity::Degraded)
                .count(),
            2
        );
    });
}

#[test]
fn coarse_seam_markers_and_original_ranges_survive_sqlite_close_and_reopen() {
    futures::executor::block_on(async {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/grouping-seam-reopen")
            .join(format!(
                "{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("private.sqlite");
        let semantic = Arc::new(Semantic::new(Outcome::Unknown));
        let mut app = App::new(SqliteStores::open(&path).unwrap(), semantic.clone());
        let result = app.process_subtitle(subtitle(), 100).await.unwrap();
        let before = app.material(&result.material_id).unwrap().unwrap();
        drop(app);
        let mut reopened = App::new(SqliteStores::open(&path).unwrap(), semantic.clone());
        assert_eq!(
            reopened.material(&result.material_id).unwrap().unwrap(),
            before
        );
        assert_eq!(
            reopened.process_subtitle(subtitle(), 101).await.unwrap(),
            result
        );
        let view = reopened.course(&result.material_id).unwrap();
        assert_eq!(
            view.sentences
                .iter()
                .filter(|s| s
                    .fallback_reason
                    .as_deref()
                    .is_some_and(|reason| reason.contains("粗块")))
                .count(),
            2
        );
        assert_eq!(semantic.count(), 5);
        drop(reopened);
        std::fs::remove_dir_all(root).unwrap();
    });
}
