//! Real ASR cue shape; synthetic text provider. No API, model or alignment.
use async_trait::async_trait;
use linewise_app::{
    preparation::{CoursePreparationSpec, PreparationTranslationRecipe},
    App, TranscriptBatchInput,
};
use linewise_core::{
    execution::Material,
    offline_sentences::SentenceUnitPolicy,
    text_batch::{BatchTextRecipe, TextBatchCapability},
    SplitFidelity, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
struct Model {
    seen: Mutex<Vec<(String, Value)>>,
    unknown: bool,
    groups: Option<Vec<Vec<usize>>>,
}
#[async_trait]
impl RawProvider for Model {
    fn identity(&self) -> &str {
        "sentence-v2-source-evidence-fixture"
    }
    fn text_batch_capability(&self, mt: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: mt,
        })
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let v: Value = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push((task.into(), v.clone()));
        if self.unknown {
            return Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            });
        }
        if v["operation"] == "translate_batch_v1" {
            return Ok(serde_json::to_vec(&json!({"schema_version":1,"items":v["items"].as_array().unwrap().iter().map(|i|json!({"index":i["index"],"translation":"保留正文的批译文"})).collect::<Vec<_>>()})).unwrap());
        }
        if v["operation"] == "rewrite_batch_v1" {
            return Ok(serde_json::to_vec(&json!({"schema_version":1,"items":v["items"].as_array().unwrap().iter().map(|i|json!({"index":i["index"],"script":null})).collect::<Vec<_>>()})).unwrap());
        }
        assert_eq!(v["operation"], "process_transcript_batch_v1");
        let n = v["cues"].as_array().unwrap().len();
        let groups: Vec<Vec<usize>> = if let Some(groups) = &self.groups {
            groups.clone()
        } else if n == 8 {
            assert!(matches!(
                v["recipe"].as_str(),
                Some("cue_groups_and_text_v2" | "cue_groups_and_text_v4")
            ));
            assert_eq!(v["cues"][3]["text"], " as well.");
            assert!(v["cues"][4]["text"]
                .as_str()
                .unwrap()
                .starts_with(" Lastly,"));
            vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]
        } else if n == 7 {
            vec![vec![0, 1, 2], vec![3], vec![4], vec![5], vec![6]]
        } else {
            (0..n).map(|i| vec![i]).collect()
        };
        Ok(serde_json::to_vec(&json!({"schema_version":1,"groups":groups.into_iter().map(|cue_indices|json!({"cue_indices":cue_indices,"script":null,"translation":null})).collect::<Vec<_>>()})).unwrap())
    }
}
fn word(text: &str, start: u64, end: u64) -> WordSpan {
    WordSpan {
        text: text.into(),
        start_ms: start,
        end_ms: end,
        confidence: None,
    }
}
fn cue(id: u64, text: &str, start: u64, end: u64, words: Vec<WordSpan>) -> SubtitleCue {
    SubtitleCue {
        id,
        text: text.into(),
        start_ms: start,
        end_ms: end,
        words,
        end_estimated: false,
    }
}
fn actual_shape() -> Subtitle {
    let words = vec![
        word(" as", 60000, 60220),
        word(" well.", 60220, 60560),
        word(" Lastly,", 61030, 61260),
        word(" we'll", 61260, 61420),
        word(" talk", 61420, 61550),
        word(" about", 61550, 61760),
        word(" a", 61760, 61920),
        word(" few", 61920, 62070),
        word(" neat", 62070, 62270),
        word(" features", 62270, 62700),
        word(" of", 62700, 62860),
        word(" Astro", 62860, 63200),
        word(" along", 63200, 63440),
        word(" the", 63440, 63540),
        word(" way,", 63540, 63810),
        word(" like", 63810, 64000),
        word(" View", 64000, 64280),
        word(" Transitions,", 64280, 64960),
    ];
    Subtitle{lang:"en".into(),cues:vec![
 cue(13," We'll also talk about the server side capabilities of Astro going from a statically generated site",49880,54880,vec![]),
 cue(14," to a server side rendered site and show you how you can add server endpoints to your Astro",54880,59440,vec![]),
 cue(15," application.",59440,60000,vec![]),
 cue(16," as well. Lastly, we'll talk about a few neat features of Astro along the way, like View Transitions,",60000,64960,words),
 cue(17," which allows you to add beautiful transitions between your pages and your Astro application with",64960,69920,vec![]),
 cue(18," just one line of code. Now, if you enjoy what we cover in this Crash Course and you want to learn",69920,74640,vec![]),
 cue(19," more, you can check out my full course at astrocourse.dev to learn all the ins and outs of Astro3.0.",74640,82240,vec![])]}
}
fn prefix() -> Material {
    Material {
        material_id: "semantic-v2-course".into(),
        source_hash: "source".into(),
        processing_fingerprint: "frozen-v2-fixture".into(),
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
fn spec(recipe: BatchTextRecipe) -> CoursePreparationSpec {
    CoursePreparationSpec {
        target_language: String::new(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: None,
        text_batch_recipe: Some(recipe),
    }
}
fn app(unknown: bool) -> (App, Arc<Model>) {
    let m = Arc::new(Model {
        seen: Mutex::new(vec![]),
        unknown,
        groups: None,
    });
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    let a = App::new(stores, m.clone());
    (a, m)
}
async fn build(
    a: &mut App,
    raw: Subtitle,
    recipe: BatchTextRecipe,
) -> linewise_app::PreparedTranscriptBatch {
    a.prepare_transcript_batch(TranscriptBatchInput {
        prefix: &prefix(),
        raw,
        degraded_ranges: vec![],
        spec: &spec(recipe),
        sentence_policy: Some(SentenceUnitPolicy::SentenceFirstV1),
        coarse_tail: false,
    })
    .await
    .unwrap()
}
#[test]
fn v2_actual_raw_cues_join_continuations_and_keep_unsupported_cut_in_one_coarse_unit() {
    futures::executor::block_on(async {
        let (mut a, m) = app(false);
        let raw = actual_shape();
        let before = serde_json::to_value(&raw).unwrap();
        let result = build(&mut a, raw.clone(), BatchTextRecipe::CueGroupsAndTextV2).await;
        let material = result.next_material;
        assert_eq!(material.sentences.len(), 2);
        assert!(material.sentences[0]
            .raw_text
            .ends_with("application. as well."));
        assert_eq!(
            (material.sentences[0].start_ms, material.sentences[0].end_ms),
            (49880, 60560)
        );
        assert!(material.sentences[1].raw_text.starts_with(" Lastly,"));
        assert!(material.sentences[1].raw_text.contains("code. Now,"));
        assert_eq!(
            (material.sentences[1].start_ms, material.sentences[1].end_ms),
            (61030, 82240)
        );
        assert_eq!(material.sentences[1].fidelity, SplitFidelity::Degraded);
        assert!(material.sentences[1].words.is_empty());
        assert_eq!(material.linear.cues.len(), 8);
        assert!(material.linear.cues[6].words.is_empty());
        let normalized = |text: String| text.split_whitespace().collect::<String>();
        assert_eq!(
            normalized(raw.cues.iter().map(|c| c.text.as_str()).collect()),
            normalized(
                material
                    .sentences
                    .iter()
                    .map(|s| s.raw_text.as_str())
                    .collect()
            )
        );
        assert_eq!(
            material
                .raw
                .cues
                .iter()
                .map(|c| c.text.as_str())
                .collect::<String>(),
            raw.cues.iter().map(|c| c.text.as_str()).collect::<String>()
        );
        assert_eq!(material.raw.cues[3].words, raw.cues[3].words);
        assert_eq!(serde_json::to_value(raw).unwrap(), before);
        assert_eq!(m.seen.lock().unwrap().len(), 1);
    });
}
#[test]
fn v1_success_and_unknown_replay_keep_old_identity_and_do_not_silently_upgrade() {
    futures::executor::block_on(async {
        for unknown in [false, true] {
            let (mut a, m) = app(unknown);
            let first = build(&mut a, actual_shape(), BatchTextRecipe::CueGroupsAndTextV1).await;
            let calls = m.seen.lock().unwrap().len();
            let replay = build(&mut a, actual_shape(), BatchTextRecipe::CueGroupsAndTextV1).await;
            assert_eq!(first.next_material, replay.next_material);
            assert_eq!(m.seen.lock().unwrap().len(), calls);
            assert!(m
                .seen
                .lock()
                .unwrap()
                .iter()
                .all(|(_, v)| v["recipe"] == "cue_groups_and_text_v1"));
            if !unknown {
                assert!(first
                    .next_material
                    .sentences
                    .iter()
                    .any(|s| s.raw_text.trim() == "as well."));
            }
        }
    });
}
#[test]
fn v2_two_complete_sentences_split_only_at_original_word_cut_and_long_sentence_stays_whole() {
    futures::executor::block_on(async {
        let (mut a, _) = app(false);
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![cue(
                0,
                "First sentence. Next sentence.",
                0,
                4000,
                vec![
                    word("First", 0, 600),
                    word("sentence.", 600, 1500),
                    word("Next", 2000, 2600),
                    word("sentence.", 2600, 4000),
                ],
            )],
        };
        let r = build(&mut a, raw, BatchTextRecipe::CueGroupsAndTextV2).await;
        assert_eq!(r.next_material.sentences.len(), 2);
        assert_eq!(
            (
                r.next_material.sentences[0].end_ms,
                r.next_material.sentences[1].start_ms
            ),
            (1500, 2000)
        );
        let long = format!(
            "We retain {} without a length limit.",
            "the whole spoken thought ".repeat(15)
        );
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![cue(0, &long, 0, 60000, vec![])],
        };
        let r = build(&mut a, raw, BatchTextRecipe::CueGroupsAndTextV2).await;
        assert_eq!(r.next_material.sentences.len(), 1);
        assert_eq!(r.next_material.sentences[0].raw_text, long);
    });
}

#[test]
fn media_fallback_batch_translation_uses_the_actual_frozen_v2_recipe() {
    futures::executor::block_on(async {
        let (mut a, m) = app(false);
        let result = build(&mut a, actual_shape(), BatchTextRecipe::CueGroupsAndTextV2).await;
        let fallback = a
            .prepare_batch_candidate_media_fallback_with_recipe(
                &result.candidate,
                linewise_app::preparation::PreparedFallbackBasis::Original,
                "zh",
                "synthetic render fallback",
                BatchTextRecipe::CueGroupsAndTextV2,
            )
            .await
            .unwrap();
        assert!(fallback
            .analyses
            .iter()
            .all(|a| a.translation == "保留正文的批译文"));
        let calls = m.seen.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].1["operation"], "translate_batch_v1");
        assert_eq!(calls[1].1["recipe"], "cue_groups_and_text_v2");
        assert_eq!(calls[1].1["items"].as_array().unwrap().len(), 2);
    });
}

#[test]
fn v2_model_join_crosses_thirty_second_edge_without_truncation_or_duplicate_word_loss() {
    futures::executor::block_on(async {
        let m = Arc::new(Model {
            seen: Mutex::new(vec![]),
            unknown: false,
            groups: Some(vec![vec![0, 1]]),
        });
        let mut a = App::new(linewise_storage::SqliteStores::memory().unwrap(), m);
        let first = "We will start a new project.";
        let words = first
            .split_whitespace()
            .enumerate()
            .map(|(i, text)| word(text, 87000 + i as u64 * 500, 87500 + i as u64 * 500))
            .collect();
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![
                cue(0, first, 87000, 90000, words),
                cue(
                    1,
                    " project with two connected pages and finish the example.",
                    90000,
                    96000,
                    vec![],
                ),
            ],
        };
        let result = build(&mut a, raw.clone(), BatchTextRecipe::CueGroupsAndTextV2).await;
        let sentences = &result.next_material.sentences;
        assert_eq!(
            sentences.len(),
            1,
            "chunk-edge punctuation is not a semantic hard boundary"
        );
        assert_eq!((sentences[0].start_ms, sentences[0].end_ms), (87000, 96000));
        assert_eq!(
            sentences[0].raw_text.matches("project").count(),
            2,
            "ASR repeated boundary words are original evidence, not silently deleted"
        );
        assert_eq!(result.next_material.raw, raw);
    });
}

/// Development-only capture of the actual production request constructor.
/// Private input/output are explicit environment paths, never part of a package.
#[test]
#[ignore = "requires explicit LINEWISE_V2_RAW_SUBTITLE and LINEWISE_V2_REQUEST_OUT; no HTTP"]
fn export_first_production_v2_request_without_network() {
    use std::io::Write;
    struct Capture {
        path: std::path::PathBuf,
        cancel: Mutex<Option<linewise_app::cancellation::CancellationToken>>,
    }
    #[async_trait]
    impl RawProvider for Capture {
        fn identity(&self) -> &str {
            "development-only-v2-first-request-capture"
        }
        fn text_batch_capability(&self, mt: bool) -> Option<TextBatchCapability> {
            Some(TextBatchCapability {
                joint: true,
                rewrite: true,
                translate: mt,
            })
        }
        async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&self.path)
                .unwrap();
            file.write_all(bytes).unwrap();
            file.sync_all().unwrap();
            self.cancel.lock().unwrap().as_ref().unwrap().cancel();
            Err(ProviderError::Cancelled)
        }
    }
    let input =
        std::env::var_os("LINEWISE_V2_RAW_SUBTITLE").expect("explicit private Subtitle JSON input");
    let output =
        std::env::var_os("LINEWISE_V2_REQUEST_OUT").expect("explicit new private request output");
    let raw: Subtitle = serde_json::from_slice(&std::fs::read(input).unwrap()).unwrap();
    let capture = Arc::new(Capture {
        path: output.into(),
        cancel: Mutex::new(None),
    });
    let mut a = App::new(
        linewise_storage::SqliteStores::memory().unwrap(),
        capture.clone(),
    );
    *capture.cancel.lock().unwrap() = Some(a.cancellation_token());
    let recipe = match std::env::var("LINEWISE_TEXT_BATCH_RECIPE").as_deref() {
        Ok("cue_groups_and_text_v4") => BatchTextRecipe::CueGroupsAndTextV4,
        Ok("cue_groups_and_text_v3") => BatchTextRecipe::CueGroupsAndTextV3,
        Ok("cue_groups_and_text_v2") | Err(_) => BatchTextRecipe::CueGroupsAndTextV2,
        Ok(other) => panic!("unsupported explicit export recipe: {other}"),
    };
    let mut selection = spec(recipe);
    selection.target_language = std::env::var("LINEWISE_V2_TARGET").unwrap_or_else(|_| "zh".into());
    let result = futures::executor::block_on(a.prepare_transcript_batch(TranscriptBatchInput {
        prefix: &prefix(),
        raw,
        degraded_ranges: vec![],
        spec: &selection,
        sentence_policy: Some(SentenceUnitPolicy::SentenceFirstV1),
        coarse_tail: false,
    }));
    assert!(
        matches!(result, Err(linewise_app::AppError::Cancelled)),
        "capture stops before any result adoption"
    );
}

#[test]
fn v4_keeps_semantic_groups_over_asr_punctuation_with_original_word_evidence() {
    futures::executor::block_on(async {
        let (mut app, model) = app(false);
        let raw = actual_shape();
        let built = build(&mut app, raw.clone(), BatchTextRecipe::CueGroupsAndTextV4).await;
        let mut expected_raw = raw;
        for (index, cue) in expected_raw.cues.iter_mut().enumerate() {
            cue.id = index as u64;
        }
        assert_eq!(built.next_material.raw, expected_raw);
        assert_eq!(built.next_material.sentences.len(), 2);
        assert_eq!(
            (
                built.next_material.sentences[0].start_ms,
                built.next_material.sentences[0].end_ms
            ),
            (49880, 60560)
        );
        assert!(built.next_material.sentences[0]
            .raw_text
            .ends_with("application. as well."));
        assert!(built.next_material.sentences[1]
            .raw_text
            .contains("code. Now,"));
        assert_eq!(built.next_material.sentences[1].end_ms, 82240);
        let sent = model.seen.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1["recipe"], "cue_groups_and_text_v4");
    });
}
