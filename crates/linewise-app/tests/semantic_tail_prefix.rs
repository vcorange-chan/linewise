//! Explicit V2 adoption over saved raw; no model, media process or network.
use async_trait::async_trait;
use linewise_app::{
    contract::Event,
    preparation::{CoursePreparationSpec, PreparationTranslationRecipe},
    App, TranscriptBatchInput,
};
use linewise_core::{
    execution::Material,
    semantic_audio_identity::SemanticTailRecipe,
    text_batch::{BatchTextRecipe, TextBatchCapability},
    SplitFidelity, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
#[derive(Clone, Copy)]
enum Fault {
    Short,
    Missing,
    Gap,
    Binding,
    Full,
    ValidTail,
}
struct Text {
    fault: Fault,
    calls: AtomicUsize,
    raw: Mutex<Vec<(String, Vec<u8>)>>,
}
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        "tail-prefix-controlled-v2"
    }
    fn text_batch_capability(&self, _: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: true,
        })
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let index = self.calls.fetch_add(1, Ordering::AcqRel);
        let r: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(r["operation"], "process_referenced_text_batch_v1");
        let units = r["source_units"].as_array().unwrap();
        let fault = if index == 0 { self.fault } else { Fault::Full };
        let limit = if matches!(fault, Fault::Full) {
            units.len()
        } else {
            units
                .iter()
                .position(|u| u["text"].as_str().unwrap().starts_with("Unfinished"))
                .unwrap()
        };
        let mut start = 0;
        let mut sentences = vec![];
        for i in 0..limit {
            if units[i]["text"].as_str().unwrap().contains('.') || i + 1 == limit {
                let text = units[start..=i]
                    .iter()
                    .map(|u| u["text"].as_str().unwrap())
                    .collect::<String>();
                sentences.push(json!({"source_range":{"start":start,"end":i+1},"processed_text":text.trim(),"deleted_ranges":[],"translation":format!("译文{}",sentences.len())}));
                start = i + 1;
            }
        }
        if matches!(fault, Fault::Gap) {
            sentences[1]["source_range"]["start"] =
                json!(sentences[1]["source_range"]["start"].as_u64().unwrap() + 1);
        }
        let tail = if matches!(fault, Fault::Missing | Fault::Full) {
            Value::Null
        } else if matches!(fault, Fault::ValidTail) {
            json!({"start":limit,"end":units.len()})
        } else {
            json!({"start":limit,"end":units.len()-1})
        };
        let raw=serde_json::to_vec(&json!({"schema_version":1,"source_binding":if matches!(fault,Fault::Binding){json!("wrong-binding")}else{r["source_binding"].clone()},"sentences":sentences,"pending_tail":tail})).unwrap();
        self.raw.lock().unwrap().push((task.into(), raw.clone()));
        Ok(raw)
    }
}
fn prefix() -> Material {
    Material {
        material_id: "tail-prefix-course".into(),
        source_hash: "a".repeat(64),
        processing_fingerprint: "f".repeat(64),
        raw: Subtitle {
            lang: "en".into(),
            cues: vec![],
        },
        linear: Subtitle {
            lang: "en".into(),
            cues: vec![],
        },
        sentences: vec![],
    }
}
fn spec() -> CoursePreparationSpec {
    CoursePreparationSpec {
        target_language: "zh".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: None,
        text_batch_recipe: Some(BatchTextRecipe::ReferencedProcessedTextV6),
    }
}
fn cue(id: u64, start: u64, text: &str) -> SubtitleCue {
    let tokens = text.split_whitespace().collect::<Vec<_>>();
    SubtitleCue {
        id,
        start_ms: start,
        end_ms: start + 1000.max(tokens.len() as u64 * 250 + 100),
        text: text.into(),
        end_estimated: false,
        words: tokens
            .iter()
            .enumerate()
            .map(|(i, t)| WordSpan {
                text: (*t).into(),
                start_ms: start + i as u64 * 250,
                end_ms: start + i as u64 * 250 + 200,
                confidence: None,
            })
            .collect(),
    }
}
fn raw() -> Subtitle {
    Subtitle {
        lang: "en".into(),
        cues: vec![
            cue(0, 0, "First complete."),
            cue(1, 1100, "Second complete."),
            cue(2, 2200, "Unfinished tail words"),
        ],
    }
}
fn fixture(
    fault: Fault,
) -> (
    App,
    Arc<Text>,
    Arc<dyn linewise_core::ports::CheckpointRepo>,
) {
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let text = Arc::new(Text {
        fault,
        calls: AtomicUsize::new(0),
        raw: Mutex::default(),
    });
    (App::new(stores, text.clone()), text, journal)
}
async fn prepare(
    app: &mut App,
    prefix: &Material,
    raw: Subtitle,
    more: bool,
    recipe: Option<SemanticTailRecipe>,
) -> linewise_app::SemanticPrimaryTranscript {
    app.prepare_semantic_primary_with_tail_recipe(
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
        None,
        recipe,
    )
    .await
    .unwrap()
}
#[test]
fn v2_short_and_missing_tail_keep_prefix_mt_and_hold_complete_original_suffix() {
    futures::executor::block_on(async {
        for fault in [Fault::Short, Fault::Missing] {
            let (mut app, text, journal) = fixture(fault);
            let prefix = prefix();
            let original = raw();
            let primary = prepare(
                &mut app,
                &prefix,
                original.clone(),
                true,
                Some(SemanticTailRecipe::HoldUnclaimedSuffixV2),
            )
            .await;
            assert_eq!(primary.consumed_raw_cues(), 2);
            assert_eq!(primary.retained_raw().cues, original.cues[2..]);
            let first = app.finish_semantic_primary(&prefix, primary).await.unwrap();
            assert_eq!(first.next_material.sentences.len(), 2);
            assert!(first
                .candidate
                .analyses
                .iter()
                .all(|a| !a.translation.is_empty() && a.fallback_reason.is_none()));
            let primary = prepare(
                &mut app,
                &prefix,
                original,
                true,
                Some(SemanticTailRecipe::HoldUnclaimedSuffixV2),
            )
            .await;
            let replay = app.finish_semantic_primary(&prefix, primary).await.unwrap();
            assert_eq!(first.next_material, replay.next_material);
            assert_eq!(text.calls.load(Ordering::Acquire), 1);
            assert_eq!(
                app.events_since(0)
                    .iter()
                    .filter(|e| matches!(e.event, Event::TextTailDeferred { .. }))
                    .count(),
                1
            );
            for (task, bytes) in text.raw.lock().unwrap().iter() {
                assert_eq!(journal.raw_response(task).unwrap().as_ref(), Some(bytes));
            }
            let mut following = first.retained_raw.clone();
            following.cues.push(cue(3, 3300, "Then finished."));
            let primary = prepare(
                &mut app,
                &first.next_material,
                following.clone(),
                false,
                Some(SemanticTailRecipe::HoldUnclaimedSuffixV2),
            )
            .await;
            let next = app
                .finish_semantic_primary(&first.next_material, primary)
                .await
                .unwrap();
            let mut expected = raw().cues;
            expected.push(cue(3, 3300, "Then finished."));
            assert_eq!(
                next.next_material.raw.cues, expected,
                "no missing or duplicated original cues across holdback"
            );
            assert!(next.retained_raw.cues.is_empty());
            assert_eq!(text.calls.load(Ordering::Acquire), 2);
        }
    });
}
#[test]
fn v2_eof_adds_only_unclaimed_tail_as_original_coarse_without_new_request() {
    futures::executor::block_on(async {
        let (mut app, text, _) = fixture(Fault::Short);
        let p = prefix();
        let original = raw();
        let primary = prepare(
            &mut app,
            &p,
            original.clone(),
            false,
            Some(SemanticTailRecipe::HoldUnclaimedSuffixV2),
        )
        .await;
        assert_eq!(primary.consumed_raw_cues(), 3);
        assert!(primary.retained_raw().cues.is_empty());
        let result = app.finish_semantic_primary(&p, primary).await.unwrap();
        assert_eq!(result.next_material.raw, original);
        assert_eq!(result.next_material.sentences.len(), 3);
        for a in &result.candidate.analyses[..2] {
            assert!(!a.translation.is_empty());
            assert!(a.fallback_reason.is_none());
        }
        let tail = &result.candidate.analyses[2];
        assert!(tail.translation.is_empty());
        assert!(tail
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("末尾未确认范围"));
        assert_eq!(
            result.next_material.sentences[2].fidelity,
            SplitFidelity::Degraded
        );
        assert_eq!(text.calls.load(Ordering::Acquire), 1);
    });
}
#[test]
fn v2_shared_original_cue_holds_whole_cue_before_next_source_arrives() {
    futures::executor::block_on(async {
        let (mut app, text, _) = fixture(Fault::Short);
        let p = prefix();
        let original = Subtitle {
            lang: "en".into(),
            cues: vec![cue(0, 0, "First complete. Unfinished tail words")],
        };
        let first = prepare(
            &mut app,
            &p,
            original.clone(),
            true,
            Some(SemanticTailRecipe::HoldUnclaimedSuffixV2),
        )
        .await;
        assert_eq!(first.consumed_raw_cues(), 0);
        assert_eq!(first.retained_raw(), &original);
        let mut next = first.retained_raw().clone();
        next.cues.push(cue(1, 2100, "Then finished."));
        let second = prepare(
            &mut app,
            &p,
            next.clone(),
            false,
            Some(SemanticTailRecipe::HoldUnclaimedSuffixV2),
        )
        .await;
        assert_eq!(second.consumed_raw_cues(), 2);
        assert!(second.retained_raw().cues.is_empty());
        assert_eq!(text.calls.load(Ordering::Acquire), 2);
    });
}
#[test]
fn old_none_v1_and_invalid_internal_ownership_do_not_salvage() {
    futures::executor::block_on(async {
        for (fault, recipe) in [
            (Fault::Short, None),
            (Fault::Short, Some(SemanticTailRecipe::HoldLastGroupV1)),
            (Fault::Gap, Some(SemanticTailRecipe::HoldUnclaimedSuffixV2)),
            (
                Fault::Binding,
                Some(SemanticTailRecipe::HoldUnclaimedSuffixV2),
            ),
        ] {
            let (mut app, text, _) = fixture(fault);
            let p = prefix();
            let primary = prepare(&mut app, &p, raw(), false, recipe).await;
            let result = app.finish_semantic_primary(&p, primary).await.unwrap();
            assert_eq!(result.next_material.sentences.len(), 1);
            assert!(result.candidate.analyses[0].translation.is_empty());
            assert!(app
                .events_since(0)
                .iter()
                .all(|e| !matches!(e.event, Event::TextTailDeferred { .. })));
            assert_eq!(text.calls.load(Ordering::Acquire), 1);
        }
    });
}

#[test]
fn v2_whitespace_cue_ownership_keeps_151_sentences_and_only_holds_28_tail_words() {
    futures::executor::block_on(async {
        let (mut app, text, journal) = fixture(Fault::ValidTail);
        let p = prefix();
        let mut cues = (0..151)
            .map(|i| cue(i, i * 1100, &format!("Line{i:03} complete. ")))
            .collect::<Vec<_>>();
        cues.extend((0..28).map(|i| {
            cue(
                151 + i,
                (151 + i) * 1100,
                if i == 0 { "Unfinished " } else { "pending " },
            )
        }));
        let original = Subtitle {
            lang: "en".into(),
            cues,
        };
        let primary = prepare(
            &mut app,
            &p,
            original.clone(),
            true,
            Some(SemanticTailRecipe::HoldUnclaimedSuffixV2),
        )
        .await;
        assert_eq!(primary.consumed_raw_cues(), 151);
        assert_eq!(primary.retained_raw().cues, original.cues[151..]);
        let saved = text.raw.lock().unwrap().clone();
        let first = app.finish_semantic_primary(&p, primary).await.unwrap();
        assert_eq!(first.next_material.sentences.len(), 151);
        assert_eq!(first.next_material.raw.cues, original.cues[..151]);
        let replay_primary = prepare(
            &mut app,
            &p,
            original.clone(),
            true,
            Some(SemanticTailRecipe::HoldUnclaimedSuffixV2),
        )
        .await;
        let replay = app
            .finish_semantic_primary(&p, replay_primary)
            .await
            .unwrap();
        assert_eq!(first.next_material, replay.next_material);
        assert_eq!(text.calls.load(Ordering::Acquire), 1);
        assert_eq!(*text.raw.lock().unwrap(), saved);
        for (task, raw) in &saved {
            assert_eq!(journal.raw_response(task).unwrap().unwrap(), *raw);
        }
        let mut following = first.retained_raw.clone();
        following.cues.push(cue(179, 179 * 1100, "Then finished."));
        let primary = prepare(
            &mut app,
            &first.next_material,
            following,
            false,
            Some(SemanticTailRecipe::HoldUnclaimedSuffixV2),
        )
        .await;
        let next = app
            .finish_semantic_primary(&first.next_material, primary)
            .await
            .unwrap();
        let mut expected = original.cues;
        expected.push(cue(179, 179 * 1100, "Then finished."));
        assert_eq!(
            next.next_material.raw.cues, expected,
            "all original bytes including spacing remain once across both windows"
        );
        let words = |texts: Vec<&str>| {
            texts
                .into_iter()
                .flat_map(|s| s.split_whitespace().map(str::to_owned))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            words(
                next.next_material
                    .sentences
                    .iter()
                    .map(|s| s.raw_text.as_str())
                    .collect()
            ),
            words(expected.iter().map(|c| c.text.as_str()).collect())
        );
        assert!(next.retained_raw.cues.is_empty());
    });
}
