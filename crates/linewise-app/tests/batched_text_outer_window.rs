//! Controlled semantic plans only: no models, media IO or supplier requests.
use async_trait::async_trait;
use linewise_app::{App, AppError, TranscriptBatchInput};
use linewise_core::{
    course_batches::{CoursePreparationSpec, PreparationTranslationRecipe},
    execution::Material,
    text_batch::{BatchTextRecipe, TextBatchCapability},
    SplitFidelity, Subtitle, SubtitleCue,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
struct Text {
    plans: Mutex<VecDeque<Vec<String>>>,
    requests: Mutex<Vec<Value>>,
}
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        "outer-semantic-window-fixture"
    }
    fn text_batch_capability(&self, mt: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: mt,
        })
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(request["operation"], "process_source_text_batch_v1");
        assert!(request.get("cues").is_none());
        let plan = self
            .plans
            .lock()
            .unwrap()
            .pop_front()
            .expect("no unplanned text request");
        assert_eq!(
            request["source_text"],
            plan.join(" "),
            "complete original source stays ordered"
        );
        self.requests.lock().unwrap().push(request);
        Ok(serde_json::to_vec(&json!({"schema_version":1,"sentences":plan.into_iter().map(|text|json!({"source_text":text,"edit_script":null,"translation":format!("MT {text}")})).collect::<Vec<_>>()})).unwrap())
    }
}
fn fixture(plans: Vec<Vec<&str>>) -> (App, Arc<Text>) {
    let text = Arc::new(Text {
        plans: Mutex::new(
            plans
                .into_iter()
                .map(|p| p.into_iter().map(str::to_owned).collect())
                .collect(),
        ),
        requests: Mutex::new(vec![]),
    });
    (
        App::new(
            linewise_storage::SqliteStores::memory().unwrap(),
            text.clone(),
        ),
        text,
    )
}
fn prefix() -> Material {
    Material {
        material_id: "outer-window-course".into(),
        source_hash: "a".repeat(64),
        processing_fingerprint: "b".repeat(64),
        raw: subtitle(vec![]),
        linear: subtitle(vec![]),
        sentences: vec![],
    }
}
fn subtitle(cues: Vec<SubtitleCue>) -> Subtitle {
    Subtitle {
        lang: "en".into(),
        cues,
    }
}
fn cues(texts: &[&str]) -> Vec<SubtitleCue> {
    texts
        .iter()
        .enumerate()
        .map(|(i, text)| SubtitleCue {
            id: i as u64,
            start_ms: i as u64 * 1000,
            end_ms: (i + 1) as u64 * 1000,
            end_estimated: false,
            text: (*text).into(),
            words: vec![],
        })
        .collect()
}
fn spec() -> CoursePreparationSpec {
    CoursePreparationSpec {
        target_language: "zh".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: None,
        text_batch_recipe: Some(BatchTextRecipe::SemanticTextFirstV5),
    }
}
async fn build(
    app: &mut App,
    prefix: &Material,
    raw: Subtitle,
    more: bool,
) -> Result<linewise_app::PreparedTranscriptBatch, AppError> {
    app.prepare_transcript_window(
        TranscriptBatchInput {
            prefix,
            raw,
            degraded_ranges: vec![],
            spec: &spec(),
            sentence_policy: None,
            coarse_tail: false,
        },
        more,
        None,
    )
    .await
}
#[test]
fn punctuated_batch_tail_is_held_then_joined_with_next_source_and_eof_flushes_all() {
    futures::executor::block_on(async {
        let original = cues(&[
            "A complete opening.",
            "We can begin the explanation.",
            "of the engine.",
            "A closing thought.",
        ]);
        let (mut app, text) = fixture(vec![
            vec!["A complete opening.", "We can begin the explanation."],
            vec![
                "We can begin the explanation. of the engine.",
                "A closing thought.",
            ],
        ]);
        let first = build(&mut app, &prefix(), subtitle(original[..2].to_vec()), true)
            .await
            .unwrap();
        assert_eq!(first.consumed_raw_cues, 1);
        assert_eq!(first.retained_raw.cues[0].text, original[1].text);
        assert_eq!(first.next_material.sentences.len(), 1);
        let old_id = first.next_material.sentence_ids()[0].clone();
        let mut pending = first.retained_raw.clone();
        pending.cues.extend_from_slice(&original[2..]);
        let final_batch = build(&mut app, &first.next_material, pending, false)
            .await
            .unwrap();
        assert_eq!(final_batch.consumed_raw_cues, 3);
        assert!(final_batch.retained_raw.cues.is_empty());
        assert_eq!(final_batch.next_material.raw.cues, original);
        assert_eq!(final_batch.next_material.sentence_ids()[0], old_id);
        assert_eq!(final_batch.next_material.sentences.len(), 3);
        assert_eq!(
            final_batch.next_material.sentences[1].raw_text,
            "We can begin the explanation. of the engine."
        );
        let requests = text.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0]["window"]["source_complete"], false);
        assert_eq!(requests[1]["window"]["source_complete"], true);
    });
}
#[test]
fn shared_cue_groups_are_retained_together_without_republishing_previous_prefix() {
    futures::executor::block_on(async {
        let original = cues(&["Opening.", "First shared. Second shared.", "Closing."]);
        let (mut app, _) = fixture(vec![
            vec!["Opening.", "First shared.", "Second shared."],
            vec!["First shared.", "Second shared.", "Closing."],
        ]);
        let first = build(&mut app, &prefix(), subtitle(original[..2].to_vec()), true)
            .await
            .unwrap();
        assert_eq!(first.consumed_raw_cues, 1);
        assert_eq!(first.retained_raw.cues.len(), 1);
        assert_eq!(
            first.retained_raw.cues[0].text,
            "First shared. Second shared."
        );
        let old = first.next_material.clone();
        let mut pending = first.retained_raw;
        pending.cues.push(original[2].clone());
        let next = build(&mut app, &old, pending, false).await.unwrap();
        assert_eq!(next.next_material.raw.cues, original);
        assert_eq!(next.next_material.sentences[0], old.sentences[0]);
        assert!(next.retained_raw.cues.is_empty());
        assert_eq!(next.next_material.sentences.len(), 3);
        assert_eq!(
            next.next_material.sentences[1].fidelity,
            SplitFidelity::Degraded
        );
        assert_eq!(
            next.next_material.sentences[1].raw_text,
            "First shared. Second shared."
        );
    });
}
#[test]
fn zero_prefix_releases_one_marked_original_block_without_empty_publication_or_fake_timing() {
    futures::executor::block_on(async {
        let original = cues(&["First shared. Second shared."]);
        let (mut app, text) = fixture(vec![vec!["First shared.", "Second shared."]]);
        let result = build(&mut app, &prefix(), subtitle(original.clone()), true)
            .await
            .unwrap();
        assert_eq!(result.consumed_raw_cues, 1);
        assert!(result.retained_raw.cues.is_empty());
        assert_eq!(result.next_material.raw.cues, original);
        assert_eq!(result.next_material.sentences.len(), 1);
        assert_eq!(
            result.next_material.sentences[0].fidelity,
            SplitFidelity::Degraded
        );
        assert!(result.next_material.sentences[0].words.is_empty());
        assert!(result.candidate.analyses[0]
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("暂无可发布"));
        assert_eq!(
            text.requests.lock().unwrap()[0]["window"]["source_complete"],
            false
        );
    });
}
#[test]
fn cancelled_following_window_does_not_advance_tail_or_replace_the_prepared_prefix() {
    futures::executor::block_on(async {
        let original = cues(&["Opening.", "Unfinished sentence.", "continued here."]);
        let (mut app, text) = fixture(vec![
            vec!["Opening.", "Unfinished sentence."],
            vec!["Unfinished sentence. continued here."],
        ]);
        let first = build(&mut app, &prefix(), subtitle(original[..2].to_vec()), true)
            .await
            .unwrap();
        let before = first.next_material.clone();
        let mut pending = first.retained_raw.clone();
        pending.cues.push(original[2].clone());
        app.cancellation_token().cancel();
        assert!(matches!(
            build(&mut app, &before, pending.clone(), false).await,
            Err(AppError::Cancelled)
        ));
        assert_eq!(text.requests.lock().unwrap().len(), 1);
        assert_eq!(before.raw.cues.len(), 1);
        // A fresh execution scope, not reactivation of a cancelled queue parent.
        app.cancellation_token().reset();
        let next = build(&mut app, &before, pending, false).await.unwrap();
        assert_eq!(next.next_material.raw.cues, original);
        assert_eq!(next.next_material.sentences[0], before.sentences[0]);
        assert!(next.retained_raw.cues.is_empty());
    });
}

#[test]
fn historical_whole_batch_entry_retains_its_original_v5_request_and_consumes_all() {
    futures::executor::block_on(async {
        let original = cues(&["Opening.", "A complete ending."]);
        let (mut app, text) = fixture(vec![vec!["Opening.", "A complete ending."]]);
        let result = app
            .prepare_transcript_batch_with_alignment(
                TranscriptBatchInput {
                    prefix: &prefix(),
                    raw: subtitle(original.clone()),
                    degraded_ranges: vec![],
                    spec: &spec(),
                    sentence_policy: None,
                    coarse_tail: false,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(result.consumed_raw_cues, 2);
        assert!(result.retained_raw.cues.is_empty());
        assert_eq!(result.next_material.raw.cues, original);
        assert_eq!(
            text.requests.lock().unwrap()[0]["window"]["source_complete"],
            true
        );
    });
}
