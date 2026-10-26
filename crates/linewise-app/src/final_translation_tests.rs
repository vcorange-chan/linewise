//! Same final text, immutable SQLite raw journal and explicit source roles.
use super::*;
use async_trait::async_trait;
use linewise_core::{SplitFidelity, SubtitleCue};
use linewise_providers::{transport::RawProvider, ProviderError};
use std::sync::{Arc, Mutex};
struct Reply {
    mode: u8,
    requests: Mutex<Vec<serde_json::Value>>,
}
#[async_trait]
impl RawProvider for Reply {
    fn identity(&self) -> &str {
        "final-translation-registry-fixture"
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let r: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(r["operation"], "translate_batch_v1");
        self.requests.lock().unwrap().push(r.clone());
        if self.mode == 1 {
            return Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            });
        }
        if self.mode == 2 {
            return Err(ProviderError::RateLimited {
                retry_after: Some(60_000),
            });
        }
        let mut items=r["items"].as_array().unwrap().iter().enumerate().map(|(index,item)|
    serde_json::json!({"index":index,"translation":format!("MT:{}",item["text"].as_str().unwrap())})).collect::<Vec<_>>();
        if self.mode == 5 {
            for (i, item) in items.iter_mut().enumerate() {
                item["translation"] = format!("MT:slot-{i}").into();
            }
        }
        if self.mode == 3 {
            items.truncate(1);
        }
        if self.mode == 4 {
            items.push(items[0].clone());
        }
        Ok(serde_json::to_vec(&serde_json::json!({"schema_version":1,"items":items})).unwrap())
    }
}
fn candidate(count: usize) -> PreparedCourseCandidate {
    let sentences = (0..count)
        .map(|i| Sentence {
            id: i as u64,
            first_cue_index: i as u32,
            last_cue_index: i as u32,
            start_ms: i as u64 * 1000,
            end_ms: (i + 1) as u64 * 1000,
            raw_text: format!("Final body {i}."),
            words: vec![],
            fidelity: SplitFidelity::Degraded,
        })
        .collect::<Vec<_>>();
    let raw = Subtitle {
        lang: "en".into(),
        cues: sentences
            .iter()
            .map(|s| SubtitleCue {
                id: s.id,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
                text: s.raw_text.clone(),
                end_estimated: false,
                words: vec![],
            })
            .collect(),
    };
    let material = Material {
        material_id: "final-course".into(),
        source_hash: content_hash(b"source"),
        processing_fingerprint: content_hash(b"plan"),
        raw: raw.clone(),
        linear: raw,
        sentences,
    };
    let ids = material.sentence_ids();
    let work = ids
        .iter()
        .map(|id| SentenceAnalysis {
            word_timing_policy: None,
            sentence_id: id.clone(),
            script: None,
            target_language: "zh".into(),
            translation: String::new(),
            translation_source_hash: None,
            fallback_reason: None,
        })
        .collect::<Vec<_>>();
    let expected = MaterialReviewSnapshot {
        material,
        analyses: work.iter().cloned().map(Some).collect(),
        choices: ids
            .into_iter()
            .map(|id| SentenceChoice {
                sentence_id: id,
                ..Default::default()
            })
            .collect(),
    };
    PreparedCourseCandidate::from_batch_analyses(expected, work.clone(), work).unwrap()
}
fn spec() -> CoursePreparationSpec {
    CoursePreparationSpec {
        target_language: "zh".into(),
        translation_recipe: crate::preparation::PreparationTranslationRecipe::FinalTextBoundedV1,
        batch_review: None,
        text_batch_recipe: Some(BatchTextRecipe::ReferencedProcessedTextV6),
    }
}
fn app(
    mode: u8,
) -> (
    App,
    Arc<Reply>,
    Arc<dyn linewise_core::ports::CheckpointRepo>,
) {
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let reply = Arc::new(Reply {
        mode,
        requests: Mutex::default(),
    });
    (App::new(stores, reply.clone()), reply, journal)
}
#[test]
fn exact_matching_mt_is_not_sent_and_missing_items_are_bounded_by_origin() {
    let (app, reply, _) = app(0);
    let mut draft = candidate(4);
    draft.analyses[0].translation = "Already correct.".into();
    draft.analyses[0].translation_source_hash = Some(content_hash(
        draft.course.sentences[0].clean_text.as_bytes(),
    ));
    let metadata = FinalTextMetadata {
        source_spans: vec![0..13, 100..113, 200..213, 300..313],
        origins: vec![
            vec![FinalTextOrigin::Primary],
            vec![FinalTextOrigin::Primary],
            vec![FinalTextOrigin::Primary],
            vec![FinalTextOrigin::Primary, FinalTextOrigin::Review],
        ],
        retained: vec![],
    };
    let ready = futures::executor::block_on(app.complete_final_text_translations(
        draft.clone(),
        metadata,
        &spec(),
    ))
    .unwrap();
    let requests = reply.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["items"].as_array().unwrap().len(), 2);
    assert_eq!(requests[0]["completion"]["origin"], "primary");
    assert_eq!(requests[1]["completion"]["origin"], "review");
    assert_eq!(
        requests[1]["completion"]["origin_members"],
        serde_json::json!([["primary", "review"]])
    );
    assert_eq!(ready.analyses[0].translation, "Already correct.");
    for (before, after) in draft.course.sentences.iter().zip(&ready.course.sentences) {
        assert_eq!(before.clean_text, after.clean_text);
    }
    for (body, analysis) in ready.course.sentences.iter().zip(&ready.analyses) {
        assert!(!analysis.translation.is_empty());
        assert_eq!(
            analysis.translation_source_hash,
            Some(content_hash(body.clean_text.as_bytes()))
        );
    }
    assert_eq!(draft.mute_spans, ready.mute_spans);
}
#[test]
fn withdrawn_same_hash_translation_is_retained_but_wrong_version_is_not_retagged() {
    let (app, reply, _) = app(0);
    let draft = candidate(2);
    let retained = vec![
        BoundTranslation {
            source_span: 0..13,
            origin_members: vec![FinalTextOrigin::Review],
            text_hash: content_hash(draft.course.sentences[0].clean_text.as_bytes()),
            translation: "Kept review MT.".into(),
        },
        BoundTranslation {
            source_span: 100..113,
            origin_members: vec![FinalTextOrigin::Review],
            text_hash: content_hash(b"Rejected changed body."),
            translation: "Wrong version.".into(),
        },
    ];
    let ready = futures::executor::block_on(app.complete_final_text_translations(
        draft,
        FinalTextMetadata {
            source_spans: vec![0..13, 100..113],
            origins: vec![vec![FinalTextOrigin::Review]; 2],
            retained,
        },
        &spec(),
    ))
    .unwrap();
    assert_eq!(ready.analyses[0].translation, "Kept review MT.");
    let requests = reply.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["items"].as_array().unwrap().len(), 1);
    assert_ne!(ready.analyses[1].translation, "Wrong version.");
}
#[test]
fn saved_response_replays_and_unknown_never_creates_another_dispatch() {
    for mode in [0, 1, 2, 3, 4] {
        let (app, reply, journal) = app(mode);
        let draft = candidate(2);
        for _ in 0..2 {
            let ready = futures::executor::block_on(app.complete_final_text_translations(
                draft.clone(),
                FinalTextMetadata {
                    source_spans: vec![0..13, 100..113],
                    origins: vec![vec![FinalTextOrigin::Review]; 2],
                    retained: vec![],
                },
                &spec(),
            ))
            .unwrap();
            assert_eq!(
                ready.course.sentences[0].clean_text,
                draft.course.sentences[0].clean_text
            );
            if mode == 1 || mode == 2 || mode == 4 {
                assert!(ready
                    .analyses
                    .iter()
                    .all(|a| a.translation.is_empty() && a.fallback_reason.is_some()));
            }
            if mode == 3 {
                assert!(!ready.analyses[0].translation.is_empty());
                assert!(ready.analyses[1].translation.is_empty());
            }
        }
        let requests = reply.requests.lock().unwrap();
        assert_eq!(requests.len(), 1, "no per-sentence calls or silent retry");
        assert_eq!(requests[0]["completion"]["origin"], "review");
        let bytes = serde_json::to_vec(&requests[0]).unwrap();
        let task =
            content_hash(format!("{}:{}", reply.identity(), content_hash(&bytes)).as_bytes());
        let cp = journal.latest(&task).unwrap().unwrap();
        if mode == 1 || mode == 2 {
            assert!(journal.raw_response(&task).unwrap().is_none());
        } else {
            assert!(cp.response_hash.is_some());
        }
    }
}
struct V6Reply {
    review: u8,
    seen: Mutex<Vec<serde_json::Value>>,
}
#[async_trait]
impl RawProvider for V6Reply {
    fn identity(&self) -> &str {
        "v6-final-source-fixture"
    }
    fn supports_source_text_batch(&self, _: bool) -> bool {
        true
    }
    fn text_batch_capability(&self, _: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: true,
        })
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let r: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push(r.clone());
        let response = match r["operation"].as_str().unwrap() {
            "process_referenced_text_batch_v1" => {
                let units = r["source_units"].as_array().unwrap();
                let mut start = 0;
                let mut sentences = vec![];
                for (i, unit) in units.iter().enumerate() {
                    if unit["text"].as_str().unwrap().contains('.') {
                        let text = units[start..=i]
                            .iter()
                            .map(|u| u["text"].as_str().unwrap())
                            .collect::<String>();
                        sentences.push(serde_json::json!({"source_range":{"start":start,"end":i+1},"processed_text":text.trim(),"deleted_ranges":[],"translation":null}));
                        start = i + 1;
                    }
                }
                assert_eq!(start, units.len());
                serde_json::json!({"schema_version":1,"source_binding":r["source_binding"],"sentences":sentences,"pending_tail":null})
            }
            "review_referenced_text_batch_v1" => {
                if self.review == 2 {
                    return Err(ProviderError::RejectedPermanent {
                        code: 402,
                        detail: "controlled optional review rejection".into(),
                    });
                }
                serde_json::json!({"schema_version":1,"source_binding":r["source_binding"],"sentences":r["processor_plan"],"pending_tail":null})
            }
            "translate_batch_v1" => {
                serde_json::json!({"schema_version":1,"items":r["items"].as_array().unwrap().iter().enumerate().map(|(i,item)|serde_json::json!({"index":i,"translation":format!("Final MT:{}",item["text"].as_str().unwrap())})).collect::<Vec<_>>()})
            }
            op => panic!("unexpected body-editing operation: {op}"),
        };
        Ok(serde_json::to_vec(&response).unwrap())
    }
}
#[test]
fn public_v6_coarse_body_completes_only_for_new_recipe_and_uses_actual_plan_origin() {
    for (review, enabled) in [(0, false), (0, true), (1, true), (2, true)] {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let provider = Arc::new(V6Reply {
            review,
            seen: Mutex::default(),
        });
        let mut app = App::new(stores, provider.clone());
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 2000,
                end_estimated: false,
                text: "First clause. Second clause.".into(),
                words: vec![],
            }],
        };
        let prefix = Material {
            material_id: "public-final-course".into(),
            source_hash: content_hash(b"public source"),
            processing_fingerprint: content_hash(b"public plan"),
            raw: Subtitle {
                lang: "en".into(),
                cues: vec![],
            },
            linear: Subtitle {
                lang: "en".into(),
                cues: vec![],
            },
            sentences: vec![],
        };
        let mut options = spec();
        if !enabled {
            options.translation_recipe =
                crate::preparation::PreparationTranslationRecipe::NeighborContextV1;
        }
        if review > 0 {
            options.batch_review = Some(linewise_core::course_batches::BatchReviewSpec {
                mode: linewise_core::course_batches::BatchReviewMode::Configured,
                thinking_recipe: Some(
                    linewise_core::course_batches::BatchReviewThinkingRecipe::EnabledV1,
                ),
            });
        }
        for _ in 0..2 {
            let ready = futures::executor::block_on(app.prepare_transcript_batch_with_alignment(
                TranscriptBatchInput {
                    prefix: &prefix,
                    raw: raw.clone(),
                    degraded_ranges: vec![],
                    spec: &options,
                    sentence_policy: None,
                    coarse_tail: false,
                },
                None,
            ))
            .unwrap();
            assert_eq!(
                ready.candidate.course.sentences.len(),
                1,
                "missing internal timing must retain the coarse final body"
            );
            assert_eq!(
                ready.candidate.course.sentences[0].clean_text,
                "First clause. Second clause."
            );
            assert_eq!(!ready.candidate.analyses[0].translation.is_empty(), enabled);
            if enabled {
                assert_eq!(
                    ready.candidate.analyses[0].translation_source_hash,
                    Some(content_hash(b"First clause. Second clause."))
                );
            }
        }
        let seen = provider.seen.lock().unwrap();
        assert_eq!(
            seen.iter()
                .filter(|r| r["operation"] == "process_referenced_text_batch_v1")
                .count(),
            1
        );
        let mt = seen
            .iter()
            .filter(|r| r["operation"] == "translate_batch_v1")
            .collect::<Vec<_>>();
        assert_eq!(mt.len(), usize::from(enabled));
        if enabled {
            assert_eq!(
                mt[0]["completion"]["origin"],
                if review == 1 { "review" } else { "primary" }
            );
        }
    }
}

fn repeated_candidate() -> PreparedCourseCandidate {
    repeated_candidate_count(2)
}
fn repeated_candidate_count(count: usize) -> PreparedCourseCandidate {
    let draft = candidate(count);
    let mut expected = draft.expected.clone();
    let text = expected.material.sentences[0].raw_text.clone();
    for i in 1..count {
        expected.material.sentences[i].raw_text = text.clone();
        expected.material.raw.cues[i].text = text.clone();
        expected.material.linear.cues[i].text = text.clone();
    }
    PreparedCourseCandidate::from_batch_analyses(expected, draft.analyses.clone(), draft.analyses)
        .unwrap()
}
#[test]
fn repeated_text_at_another_source_position_does_not_borrow_its_translation() {
    let (app, reply, _) = app(0);
    let draft = repeated_candidate();
    let hash = content_hash(draft.course.sentences[0].clean_text.as_bytes());
    let ready = futures::executor::block_on(app.complete_final_text_translations(
        draft,
        FinalTextMetadata {
            origins: vec![vec![FinalTextOrigin::Review]; 2],
            source_spans: vec![0..13, 100..113],
            retained: vec![BoundTranslation {
                source_span: 0..13,
                origin_members: vec![FinalTextOrigin::Review],
                text_hash: hash,
                translation: "Context of the first occurrence.".into(),
            }],
        },
        &spec(),
    ))
    .unwrap();
    assert_eq!(
        ready.analyses[0].translation,
        "Context of the first occurrence."
    );
    assert_ne!(ready.analyses[1].translation, ready.analyses[0].translation);
    let requests = reply.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["window"]["start"], 1);
}
#[test]
fn repeated_text_cannot_reuse_a_translation_from_a_different_origin_even_at_same_range() {
    let (app, reply, _) = app(0);
    let draft = repeated_candidate();
    let hash = content_hash(draft.course.sentences[0].clean_text.as_bytes());
    let ready = futures::executor::block_on(app.complete_final_text_translations(
        draft,
        FinalTextMetadata {
            origins: vec![
                vec![FinalTextOrigin::Primary],
                vec![FinalTextOrigin::Review],
            ],
            source_spans: vec![0..13, 100..113],
            retained: vec![
                BoundTranslation {
                    source_span: 0..13,
                    origin_members: vec![FinalTextOrigin::Primary],
                    text_hash: hash.clone(),
                    translation: "Primary first occurrence.".into(),
                },
                BoundTranslation {
                    source_span: 100..113,
                    origin_members: vec![FinalTextOrigin::Primary],
                    text_hash: hash,
                    translation: "Wrong origin at second occurrence.".into(),
                },
            ],
        },
        &spec(),
    ))
    .unwrap();
    assert_eq!(ready.analyses[0].translation, "Primary first occurrence.");
    assert_ne!(
        ready.analyses[1].translation,
        "Wrong origin at second occurrence."
    );
    let requests = reply.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["completion"]["origin"], "review");
    assert_eq!(requests[0]["window"]["start"], 1);
}
#[test]
fn optional_metadata_and_bad_repair_keep_the_established_candidate() {
    let (app, reply, _) = app(0);
    let draft = candidate(2);
    for metadata in [
        FinalTextMetadata::default(),
        FinalTextMetadata {
            origins: vec![vec![FinalTextOrigin::Primary]; 2],
            source_spans: vec![100..113, 0..13],
            retained: vec![],
        },
    ] {
        let ready = futures::executor::block_on(app.complete_final_text_translations(
            draft.clone(),
            metadata,
            &spec(),
        ))
        .unwrap();
        assert_eq!(
            ready.course.sentences[0].clean_text,
            draft.course.sentences[0].clean_text
        );
        assert_eq!(ready.mute_spans, draft.mute_spans);
        assert!(ready.analyses.iter().all(|a| a
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("本句翻译未完成")));
    }
    let rejected = App::adopt_final_translation_repair(draft.clone(), vec![], &spec()).unwrap();
    assert_eq!(
        rejected.course.sentences.len(),
        draft.course.sentences.len()
    );
    assert!(rejected.analyses[0]
        .fallback_reason
        .as_deref()
        .unwrap()
        .contains("本次补译未采用"));
    let mut selected = candidate(1);
    selected.expected.choices[0].adopted_ungrounded = true;
    let mut work = selected.analyses.clone();
    work[0].script=Some(serde_json::from_value(serde_json::json!({"schema_version":2,"ops":[{"op":"substitute","src_span":{"start":0,"end":13},"new_text":"Other selected body.","ts":null,"grounded":false,"reason":"asr_error"}]})).unwrap());
    let guarded = App::adopt_final_translation_repair(selected.clone(), work, &spec()).unwrap();
    assert_eq!(
        guarded.course.sentences[0].clean_text,
        selected.course.sentences[0].clean_text
    );
    assert_eq!(guarded.mute_spans, selected.mute_spans);
    assert!(guarded.analyses[0]
        .fallback_reason
        .as_deref()
        .unwrap()
        .contains("本次补译未采用"));
    assert!(reply.requests.lock().unwrap().is_empty());
}
struct BrokenJournal(bool);
impl linewise_core::ports::CheckpointRepo for BrokenJournal {
    fn latest(
        &self,
        task: &str,
    ) -> Result<Option<linewise_core::execution::Checkpoint>, linewise_core::ports::StorageError>
    {
        if self.0 {
            return Err(linewise_core::ports::StorageError::Corrupt(
                "controlled raw/journal corruption".into(),
            ));
        }
        Ok(Some(linewise_core::execution::Checkpoint {
            task_id: task.into(),
            request_hash: content_hash(b"different request"),
            step: linewise_core::DispatchStep::Sent,
            response_hash: None,
        }))
    }
    fn save(
        &self,
        _: &linewise_core::execution::Checkpoint,
    ) -> Result<(), linewise_core::ports::StorageError> {
        unreachable!()
    }
    fn save_response(
        &self,
        _: &linewise_core::execution::Checkpoint,
        _: &[u8],
    ) -> Result<(), linewise_core::ports::StorageError> {
        unreachable!()
    }
    fn raw_response(&self, _: &str) -> Result<Option<Vec<u8>>, linewise_core::ports::StorageError> {
        unreachable!()
    }
    fn trace(
        &self,
        _: &str,
    ) -> Result<Vec<linewise_core::execution::Checkpoint>, linewise_core::ports::StorageError> {
        unreachable!()
    }
}
#[test]
fn real_journal_corruption_and_request_identity_mismatch_remain_strict() {
    let (app, reply, _) = app(0);
    let mut broken = candidate(1);
    broken.analyses[0].sentence_id = "different-original-sentence".into();
    let error = futures::executor::block_on(app.complete_final_text_translations(
        broken,
        FinalTextMetadata::default(),
        &spec(),
    ))
    .err()
    .unwrap();
    assert!(matches!(error, AppError::Invalid(_)));
    assert!(reply.requests.lock().unwrap().is_empty());
    for corrupt in [false, true] {
        let mut stores = linewise_storage::SqliteStores::memory().unwrap();
        stores.checkpoints = Arc::new(BrokenJournal(corrupt));
        let reply = Arc::new(Reply {
            mode: 0,
            requests: Mutex::default(),
        });
        let app = App::new(stores, reply.clone());
        let error = futures::executor::block_on(app.complete_final_text_translations(
            candidate(1),
            FinalTextMetadata {
                origins: vec![vec![FinalTextOrigin::Primary]],
                source_spans: std::iter::once(0..13).collect(),
                retained: vec![],
            },
            &spec(),
        ))
        .err()
        .unwrap();
        if corrupt {
            assert!(matches!(
                error,
                AppError::Storage(linewise_core::ports::StorageError::Corrupt(_))
            ));
        } else {
            assert!(matches!(error, AppError::Invalid(_)));
        }
        assert!(reply.requests.lock().unwrap().is_empty());
    }
}
#[test]
fn same_neighbor_texts_cannot_make_saved_cache_replace_another_source_positions_mt() {
    let (app, reply, _) = app(5);
    let ready = futures::executor::block_on(app.complete_final_text_translations(
        repeated_candidate_count(4),
        FinalTextMetadata {
            origins: vec![vec![FinalTextOrigin::Review]; 4],
            source_spans: vec![0..13, 100..113, 200..213, 300..313],
            retained: vec![],
        },
        &spec(),
    ))
    .unwrap();
    assert_eq!(reply.requests.lock().unwrap().len(), 1);
    assert_eq!(ready.analyses[1].translation, "MT:slot-1");
    assert_eq!(ready.analyses[2].translation, "MT:slot-2");
}
