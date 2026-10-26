//! Source-mapped word evidence for cleanup targets. A partial list has explicit
//! text coordinates; it is never passed off as complete word-level alignment.
use super::*;
use std::collections::BTreeSet;

fn install_anchors(plan: &source::SourceTextPlan, rows: &mut [Row], search: &BoundarySearch) {
    let anchors = search.word_anchors();
    for row in rows {
        // Keep the exact complete ASR list when it was already available.
        if row.word_sources.is_none() && !row.words.is_empty() {
            let cue = SubtitleCue {
                id: 0,
                start_ms: row.start.unwrap_or(0),
                end_ms: row.end.unwrap_or(u64::MAX),
                end_estimated: false,
                text: row.span.source_text.clone(),
                words: row.words.clone(),
            };
            if let Some(words) = crate::offline_audio::word_ranges(&cue) {
                row.word_sources = Some(words.into_iter().map(|(span, _)| span).collect());
                continue;
            }
        }
        let mut words = Vec::new();
        let mut spans: Vec<Range<usize>> = Vec::new();
        for (span, word) in &anchors {
            if span.start < row.span.canonical_span.start
                || span.end > row.span.canonical_span.end
                || row.start.is_some_and(|start| word.start_ms < start)
                || row.end.is_some_and(|end| word.end_ms > end)
            {
                continue;
            }
            let local = span.start - row.span.canonical_span.start
                ..span.end - row.span.canonical_span.start;
            if spans.last().is_some_and(|last| last.end > local.start)
                || words
                    .last()
                    .is_some_and(|last: &linewise_core::WordSpan| last.end_ms > word.start_ms)
            {
                continue;
            }
            let mut word = word.clone();
            word.text = plan.source_text[span.clone()].to_owned();
            spans.push(local);
            words.push(word);
        }
        row.words = words;
        row.word_sources = Some(spans);
    }
}

fn has_missing_target(row: &Row) -> bool {
    row.script.as_ref().is_some_and(|script| {
        script
            .ops
            .iter()
            .any(|op| op.op == linewise_core::EditOpKind::Delete)
            && bind_text_edits(row, script.clone()).is_err()
    })
}

fn deletion_ranges(row: &Row) -> Vec<Range<usize>> {
    let Some(script) = &row.script else {
        return vec![];
    };
    let points = row
        .span
        .source_text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(row.span.source_text.len()))
        .collect::<Vec<_>>();
    script
        .ops
        .iter()
        .filter(|op| op.op == linewise_core::EditOpKind::Delete)
        .filter_map(|op| {
            let start = *points.get(op.src_span.start as usize)?;
            let end = *points.get(op.src_span.end as usize)?;
            (start < end).then_some(start..end)
        })
        .collect()
}

fn target_neighborhood(
    plan: &source::SourceTextPlan,
    raw: &Subtitle,
    rows: &[Row],
    row: usize,
    target: Range<usize>,
    alignment: &SemanticAudioAlignment,
) -> Result<Option<BoundaryNeighborhood>, AppError> {
    let offset = rows[row].span.canonical_span.start;
    let raw_range = plan
        .raw_span_for(offset + target.start..offset + target.end)
        .map_err(AppError::Invalid)?;
    let cues = raw_cues(plan, &raw_range)
        .ok_or_else(|| AppError::Invalid("cleanup target source membership missing".into()))?;
    neighborhood_for_cues(plan, raw, rows, cues.start, cues.end - 1, alignment)
}

fn note(row: &mut Row, reason: &str) {
    let message = format!("清洗目标声音定位未完成，保留原声；{reason}");
    if row
        .review_notice
        .as_ref()
        .is_some_and(|old| old.contains(&message))
    {
        return;
    }
    row.review_notice = Some(
        row.review_notice
            .take()
            .map_or_else(|| message.clone(), |old| format!("{old}\n{message}")),
    );
}

/// V2 binds every operation independently. Text permissions were checked
/// before this step; an unavailable clock does not revoke validated text/MT.
pub(super) fn bind_final_text_edits(
    row: &mut Row,
    script: EditScript,
) -> Result<EditScript, String> {
    if row.word_sources.is_none() {
        return bind_text_edits(row, script);
    }
    if script
        .ops
        .iter()
        .any(|op| op.ts.is_some() || op.grounded.is_some())
    {
        return Err("文字候选不能自行声明声学证据".into());
    }
    let mut bound = script.clone();
    for (index, op) in script.ops.iter().enumerate() {
        if op.op != linewise_core::EditOpKind::Delete {
            continue;
        }
        let single = EditScript {
            ops: vec![op.clone()],
            schema_version: script.schema_version,
        };
        match bind_text_edits(row, single) {
            Ok(single) => bound.ops[index] = single.ops.into_iter().next().expect("one operation"),
            Err(reason) => {
                // Keep both acoustic fields unknown, rather than asserting
                // false or manufacturing a zero-width word position.
                note(
                    row,
                    &format!(
                        "第{}处（字符{}..{}）；{reason}",
                        index + 1,
                        op.src_span.start,
                        op.src_span.end
                    ),
                );
            }
        }
    }
    Ok(bound)
}

impl App {
    pub(super) async fn align_missing_cleanup_words(
        &self,
        plan: &source::SourceTextPlan,
        raw: &Subtitle,
        rows: &mut [Row],
        alignment: &SemanticAudioAlignment,
    ) -> Result<(), AppError> {
        let mut search = BoundarySearch::new_partial(plan, raw);
        install_anchors(plan, rows, &search);
        let mut visited = BTreeSet::new();
        let mut progress = None;
        for row_index in 0..rows.len() {
            if !has_missing_target(&rows[row_index]) {
                continue;
            }
            for target in deletion_ranges(&rows[row_index]) {
                if !has_missing_target(&rows[row_index]) {
                    break;
                }
                let Some(neighborhood) =
                    target_neighborhood(plan, raw, rows, row_index, target, alignment)?
                else {
                    note(
                        &mut rows[row_index],
                        "原件范围超过本地对齐窗口，未猜测词时间",
                    );
                    continue;
                };
                let scope = neighborhood.scope;
                if !visited.insert((
                    scope.source_start,
                    scope.source_end,
                    scope.start_frame,
                    scope.end_frame,
                )) {
                    continue;
                }
                let sentences = neighborhood
                    .fragments
                    .iter()
                    .map(|fragment| fragment.text.clone())
                    .collect::<Vec<_>>();
                let request = LocalAlignmentRequest {
                    operation: "align_semantic_window_v5".into(),
                    audio_path: alignment.audio_path.clone(),
                    source_hash: alignment.audio_hash.clone(),
                    language: raw.lang.clone(),
                    sentences: sentences.clone(),
                    semantic_window: Some(scope.clone()),
                };
                let bytes = serde_json::to_vec(&request)
                    .map_err(|error| AppError::Invalid(error.to_string()))?;
                self.check_cancelled()?;
                let provider = crate::cancellation::guard_provider(
                    alignment.provider.clone(),
                    self.cancellation_token(),
                );
                let progress = progress.get_or_insert_with(|| {
                    AudioStageProgress::start(self, CourseBatchStage::Alignment)
                });
                let response = crate::local_provider::execute_local::<
                    SemanticAlignmentWindowResponse,
                >(&*self.stores.checkpoints, &*provider, &bytes)
                .await;
                self.check_cancelled()?;
                let response = match response {
                    Ok(response) => response,
                    Err(error) => {
                        let reason = optional_local_audio_failure(error)?;
                        note(&mut rows[row_index], &reason);
                        progress.failed = true;
                        continue;
                    }
                };
                if response.semantic_window != scope
                    || response.sentences != sentences
                    || response.pcm_sha256 != alignment.audio_hash
                    || response.source_offset_ms
                        != frame_ms(scope.start_frame, scope.sample_rate_hz)
                    || response.duration_ms
                        != frame_ms(scope.end_frame - scope.start_frame, scope.sample_rate_hz)
                {
                    return Err(AppError::Invalid(
                        "cleanup word alignment response identity changed".into(),
                    ));
                }
                if response.status != TextAlignmentStatus::Aligned {
                    note(
                        &mut rows[row_index],
                        response.reason.as_deref().unwrap_or("局部CTC未取得词位置"),
                    );
                    progress.failed = true;
                    continue;
                }
                if let Err(reason) = search.absorb(plan, &neighborhood.fragments, &response) {
                    note(&mut rows[row_index], &reason);
                    progress.failed = true;
                    continue;
                }
                // These measured words can fill several cleanup targets in this
                // window. Do not issue a second request for the same PCM/text.
                install_anchors(plan, rows, &search);
                progress.completed += 1;
                if has_missing_target(&rows[row_index]) {
                    note(
                        &mut rows[row_index],
                        "目标词仍缺少足够证据，不借用邻词的时间",
                    );
                }
            }
        }
        if let Some(progress) = progress {
            progress.finish();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_import::SemanticAlignmentWord;
    use linewise_core::{EditOp, EditOpKind, Reason, Span, WordSpan};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Measured {
        calls: AtomicUsize,
        fail: bool,
        wrong_identity: bool,
    }
    #[async_trait::async_trait]
    impl RawProvider for Measured {
        fn identity(&self) -> &str {
            "cleanup-words-fixture-v1"
        }
        fn capability(&self) -> linewise_providers::transport::DispatchCapability {
            linewise_providers::transport::DispatchCapability::LocalReadOnly
        }
        async fn send(
            &self,
            _: &str,
            bytes: &[u8],
        ) -> Result<Vec<u8>, linewise_providers::ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let request: LocalAlignmentRequest = serde_json::from_slice(bytes).unwrap();
            let scope = request.semantic_window.unwrap();
            let words = ["Um", "hello", "world"]
                .into_iter()
                .enumerate()
                .map(|(index, original)| SemanticAlignmentWord {
                    word_index: index,
                    sentence_index: 0,
                    original: original.into(),
                    start_ms: 100 + index as u64 * 200,
                    end_ms: 250 + index as u64 * 200,
                    confidence: 0.9,
                })
                .collect::<Vec<_>>();
            let plan = linewise_core::sentence_boundary_v2::SentenceBoundaryPlanV2 {
                recipe: linewise_core::sentence_boundary_v2::SENTENCE_BOUNDARY_RECIPE_V2.into(),
                policy: Default::default(),
                source_sentence_count: 1,
                word_count: words.len(),
                units: vec![],
            };
            Ok(serde_json::to_vec(&SemanticAlignmentWindowResponse {
                status: if self.fail {
                    TextAlignmentStatus::Failed
                } else {
                    TextAlignmentStatus::Aligned
                },
                reason: self.fail.then(|| "ctc_path_unavailable".into()),
                duration_ms: frame_ms(scope.end_frame - scope.start_frame, scope.sample_rate_hz),
                source_offset_ms: frame_ms(scope.start_frame, scope.sample_rate_hz),
                semantic_window: scope,
                sentences: request.sentences,
                pcm_sha256: if self.wrong_identity {
                    "c".repeat(64)
                } else {
                    request.source_hash
                },
                window_pcm_sha256: Some("b".repeat(64)),
                report_sha256: Some("d".repeat(64)),
                words: if self.fail { vec![] } else { words },
                plan: (!self.fail).then_some(plan),
            })
            .unwrap())
        }
    }
    fn script(start: u32, end: u32) -> EditScript {
        EditScript {
            schema_version: 2,
            ops: vec![EditOp {
                op: EditOpKind::Delete,
                src_span: Span { start, end },
                new_text: None,
                ts: None,
                grounded: None,
                reason: Some(Reason::Filler),
            }],
        }
    }
    fn fixture() -> (source::SourceTextPlan, Subtitle, Vec<Row>) {
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 1000,
                end_estimated: false,
                text: "Um hello world.".into(),
                words: vec![],
            }],
        };
        let plan = source::SourceTextPlan::from_fragments(&[raw.cues[0].text.clone()]);
        let mut row = source_row(&plan, 0..plan.source_text.len(), 0, None).unwrap();
        row.script = Some(script(0, 2));
        row.translation = Some("你好，世界。".into());
        project_row(&plan, &raw, &mut row).unwrap();
        (plan, raw, vec![row])
    }
    fn alignment(provider: Arc<Measured>) -> SemanticAudioAlignment {
        SemanticAudioAlignment { provider, acoustic_refinement: false,
            audio_path: "sealed.wav".into(), audio_hash: "a".repeat(64),
            sample_rate_hz: 16000, source_frames: 16000,
            fallback_recipe: Some(linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsAndWordTargetsV2),
        }
    }
    #[test]
    fn known_sentence_edges_still_align_missing_cleanup_word_and_replay_original() {
        futures::executor::block_on(async {
            let provider = Arc::new(Measured {
                calls: AtomicUsize::new(0),
                fail: false,
                wrong_identity: false,
            });
            let app = App::new(
                linewise_storage::SqliteStores::memory().unwrap(),
                provider.clone(),
            );
            let (plan, raw, mut rows) = fixture();
            let mut configuration = alignment(provider.clone());
            configuration.fallback_recipe = Some(linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1);
            app.align_semantic_rows(&plan, &raw, &mut rows, &configuration, 0)
                .await
                .unwrap();
            assert_eq!(
                provider.calls.load(Ordering::SeqCst),
                0,
                "accepted V1 is not upgraded"
            );
            configuration.fallback_recipe = alignment(provider.clone()).fallback_recipe;
            app.align_semantic_rows(&plan, &raw, &mut rows, &configuration, 0)
                .await
                .unwrap();
            assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
            assert_eq!((rows[0].start, rows[0].end), (Some(0), Some(1000)));
            let bound = bind_text_edits(&rows[0], rows[0].script.clone().unwrap()).unwrap();
            assert_eq!(
                bound.ops[0].ts.unwrap(),
                linewise_core::WordSpanRange {
                    from_word: 0,
                    to_word: 1
                }
            );
            assert_eq!(
                (rows[0].words[0].start_ms, rows[0].words[0].end_ms),
                (100, 250)
            );
            assert_eq!(rows[0].translation.as_deref(), Some("你好，世界。"));
            let (_, _, mut replay) = fixture();
            app.align_semantic_rows(&plan, &raw, &mut replay, &configuration, 0)
                .await
                .unwrap();
            assert_eq!(
                provider.calls.load(Ordering::SeqCst),
                1,
                "saved local original must be reused"
            );
        });
    }
    #[test]
    fn another_cue_without_words_does_not_withdraw_a_mapped_cleanup_anchor() {
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![
                SubtitleCue {
                    id: 0,
                    start_ms: 0,
                    end_ms: 300,
                    end_estimated: false,
                    text: "Um ".into(),
                    words: vec![WordSpan {
                        start_ms: 50,
                        end_ms: 200,
                        text: "Um".into(),
                        confidence: None,
                    }],
                },
                SubtitleCue {
                    id: 1,
                    start_ms: 300,
                    end_ms: 1000,
                    end_estimated: false,
                    text: "hello world.".into(),
                    words: vec![],
                },
            ],
        };
        let plan = source::SourceTextPlan::from_fragments(
            &raw.cues
                .iter()
                .map(|cue| cue.text.clone())
                .collect::<Vec<_>>(),
        );
        let mut row = source_row(&plan, 0..plan.source_text.len(), 0, None).unwrap();
        row.script = Some(script(0, 2));
        project_row(&plan, &raw, &mut row).unwrap();
        assert!(
            row.words.is_empty(),
            "legacy complete projection is unchanged"
        );
        install_anchors(
            &plan,
            std::slice::from_mut(&mut row),
            &BoundarySearch::new(&plan, &raw),
        );
        assert_eq!(row.word_sources, Some(std::iter::once(0..2).collect()));
        assert!(bind_text_edits(&row, row.script.clone().unwrap()).is_ok());
        row.script = Some(script(0, 8));
        assert!(
            bind_text_edits(&row, row.script.clone().unwrap()).is_err(),
            "missing hello cannot borrow the Um anchor"
        );
    }
    #[test]
    fn local_word_failure_is_optional_but_changed_pcm_identity_is_not() {
        futures::executor::block_on(async {
            for wrong_identity in [false, true] {
                let provider = Arc::new(Measured {
                    calls: AtomicUsize::new(0),
                    fail: !wrong_identity,
                    wrong_identity,
                });
                let app = App::new(
                    linewise_storage::SqliteStores::memory().unwrap(),
                    provider.clone(),
                );
                let (plan, raw, mut rows) = fixture();
                let result = app
                    .align_semantic_rows(&plan, &raw, &mut rows, &alignment(provider), 0)
                    .await;
                if wrong_identity {
                    assert!(matches!(result, Err(AppError::Invalid(_))));
                } else {
                    result.unwrap();
                    assert!(
                        rows[0]
                            .review_notice
                            .as_ref()
                            .unwrap()
                            .contains("ctc_path_unavailable")
                    );
                    assert_eq!((rows[0].start, rows[0].end), (Some(0), Some(1000)));
                    assert_eq!(rows[0].span.source_text, "Um hello world.");
                    assert_eq!(rows[0].translation.as_deref(), Some("你好，世界。"));
                    assert!(rows[0].words.is_empty());
                }
            }
        });
    }

    #[test]
    fn one_missing_delete_preserves_other_mute_text_translation_and_reopened_plan() {
        futures::executor::block_on(async {
            let provider = Arc::new(Measured {
                calls: AtomicUsize::new(0),
                fail: true,
                wrong_identity: false,
            });
            let mut app = App::new(
                linewise_storage::SqliteStores::memory().unwrap(),
                provider.clone(),
            );
            let raw = Subtitle {
                lang: "en".into(),
                cues: vec![SubtitleCue {
                    id: 0,
                    start_ms: 0,
                    end_ms: 2000,
                    end_estimated: false,
                    text: "Um hello uh world.".into(),
                    words: vec![],
                }],
            };
            let plan = source::SourceTextPlan::from_fragments(&[raw.cues[0].text.clone()]);
            let mut row = source_row(&plan, 0..plan.source_text.len(), 0, None).unwrap();
            project_row(&plan, &raw, &mut row).unwrap();
            row.words = vec![WordSpan {
                text: "Um".into(),
                start_ms: 100,
                end_ms: 400,
                confidence: None,
            }];
            row.word_sources = Some(std::iter::once(0..2).collect());
            let mut edited = EditScript {
                schema_version: 2,
                ops: vec![
                    script(0, 2).ops.remove(0),
                    EditOp {
                        op: EditOpKind::Keep,
                        src_span: Span { start: 2, end: 9 },
                        new_text: None,
                        ts: None,
                        grounded: None,
                        reason: None,
                    },
                    script(9, 11).ops.remove(0),
                    EditOp {
                        op: EditOpKind::Keep,
                        src_span: Span { start: 11, end: 18 },
                        new_text: None,
                        ts: None,
                        grounded: None,
                        reason: None,
                    },
                ],
            };
            edited = bind_final_text_edits(&mut row, edited).unwrap();
            assert_eq!(edited.ops[0].grounded, Some(true));
            assert_eq!(edited.ops[2].grounded, None);
            assert_eq!(edited.ops[2].ts, None);
            row.script = Some(edited);
            row.translation = Some("你好，世界。".into());
            let prefix = Material {
                material_id: "word-cleanup-partial".into(),
                source_hash: "a".repeat(64),
                processing_fingerprint: "b".repeat(64),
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
            let material = materialize(&prefix, &raw, &plan, vec![row], vec![]).unwrap();
            let spec = CoursePreparationSpec {
                target_language: "zh".into(),
                translation_recipe:
                    linewise_core::course_batches::PreparationTranslationRecipe::NeighborContextV1,
                batch_review: None,
                text_batch_recipe: Some(BatchTextRecipe::ReferencedProcessedTextV6),
            };
            let result = app
                .finish_transcript_source(
                    &prefix,
                    &spec,
                    false,
                    TextBatchCapability {
                        joint: true,
                        rewrite: true,
                        translate: true,
                    },
                    material,
                    MAX_RESPONSE_BYTES,
                )
                .await
                .unwrap();
            let analysis = &result.candidate.analyses[0];
            assert!(
                analysis.script.is_some(),
                "a missing clock does not revoke validated text"
            );
            assert_eq!(analysis.translation, "你好，世界。");
            assert_eq!(
                analysis.translation_source_hash,
                Some(content_hash(" hello  world.".as_bytes()))
            );
            assert!(analysis.fallback_reason.as_ref().unwrap().contains("第3处"));
            assert_eq!(result.candidate.mute_spans.spans.len(), 1);
            assert_eq!(result.candidate.mute_spans.spans[0].start_ms, 150);
            assert_eq!(
                provider.calls.load(Ordering::SeqCst),
                0,
                "no extra text request is needed"
            );
            let id = app.stores.materials.put(&result.next_material).unwrap();
            for analysis in &result.candidate.analyses {
                app.stores.materials.save_analysis(analysis).unwrap();
            }
            assert_eq!(
                app.audio_plan(&id).unwrap(),
                result.candidate.mute_spans,
                "reopened playback/media uses the same persisted explicit policy"
            );
        });
    }

    #[test]
    fn partial_asr_candidates_in_one_cue_keep_unique_targets_without_extra_ctc() {
        futures::executor::block_on(async {
            let provider = Arc::new(Measured {
                calls: AtomicUsize::new(0),
                fail: true,
                wrong_identity: false,
            });
            let app = App::new(
                linewise_storage::SqliteStores::memory().unwrap(),
                provider.clone(),
            );
            let (plan, mut raw, mut rows) = fixture();
            raw.cues[0].words = vec![
                WordSpan {
                    text: "Um".into(),
                    start_ms: 100,
                    end_ms: 250,
                    confidence: None,
                },
                WordSpan {
                    text: "world".into(),
                    start_ms: 600,
                    end_ms: 800,
                    confidence: None,
                },
            ];
            project_row(&plan, &raw, &mut rows[0]).unwrap();
            assert!(rows[0].words.is_empty());
            app.align_semantic_rows(&plan, &raw, &mut rows, &alignment(provider.clone()), 0)
                .await
                .unwrap();
            assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
            assert_eq!(rows[0].word_sources, Some(vec![0..2, 9..14]));
            assert!(bind_text_edits(&rows[0], rows[0].script.clone().unwrap()).is_ok());
        });
    }

    #[test]
    fn local_target_word_times_map_back_to_the_original_course_offset() {
        futures::executor::block_on(async {
            let provider = Arc::new(Measured {
                calls: AtomicUsize::new(0),
                fail: false,
                wrong_identity: false,
            });
            let app = App::new(
                linewise_storage::SqliteStores::memory().unwrap(),
                provider.clone(),
            );
            let (plan, mut raw, mut rows) = fixture();
            raw.cues[0].start_ms = 5000;
            raw.cues[0].end_ms = 6000;
            project_row(&plan, &raw, &mut rows[0]).unwrap();
            let mut configuration = alignment(provider.clone());
            configuration.source_frames = 96000;
            app.align_semantic_rows(&plan, &raw, &mut rows, &configuration, 0)
                .await
                .unwrap();
            assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
            assert_eq!(
                (rows[0].words[0].start_ms, rows[0].words[0].end_ms),
                (5100, 5250)
            );
            assert_eq!((rows[0].start, rows[0].end), (Some(5000), Some(6000)));
        });
    }
}
