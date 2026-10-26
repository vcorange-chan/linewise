//! Versioned batch processing over existing raw journals, not another queue.
use crate::{
    App, AppError, AudioBatchWindowIssue,
    preparation::{CoursePreparationSpec, PreparedCourseCandidate, validate_cleanup_script},
};
use linewise_core::{
    EditScript, Sentence, Subtitle,
    cachekey::content_hash,
    course_batches::{
        CourseBatchStage, MeasuredStageProgress, ProgressBasis, ProgressUnit, StageActivity,
    },
    execution::{Material, MaterialReviewSnapshot, SentenceAnalysis, SentenceChoice},
    offline_sentences::SentenceUnitPolicy,
    text_batch::*,
};
use serde::Serialize;
use std::ops::Range;
#[path = "text_batch_semantic.rs"]
mod semantic;
#[path = "text_batch_windows.rs"]
mod windows;
pub use semantic::{SemanticAudioAlignment, SemanticPrimaryTranscript};
pub struct TranscriptBatchInput<'a> {
    pub prefix: &'a Material,
    pub raw: Subtitle,
    pub degraded_ranges: Vec<Range<u64>>,
    pub spec: &'a CoursePreparationSpec,
    pub sentence_policy: Option<SentenceUnitPolicy>,
    pub coarse_tail: bool,
}
pub struct PreparedTranscriptBatch {
    pub candidate: PreparedCourseCandidate,
    pub next_material: Material,
    pub window_issues: Vec<AudioBatchWindowIssue>,
    /// Original input cues actually adopted into this append, never model groups.
    pub consumed_raw_cues: usize,
    /// Complete uncommitted original cues for the following source window.
    pub retained_raw: Subtitle,
}
struct Proposal {
    word_timing_policy: Option<linewise_core::mute::WordTimingPolicy>,
    sentence: Sentence,
    script: Option<EditScript>,
    translation: Option<String>,
    failure: Option<String>,
    auxiliary_issue: AuxiliaryIssue,
}
#[derive(Default, Clone)]
struct AuxiliaryIssue {
    edit_error: Option<String>,
    translation_error: Option<String>,
}
struct JointResponse {
    response: TranscriptBatchResponse,
    auxiliary_issues: Vec<AuxiliaryIssue>,
}
struct Grouped {
    grouping: crate::grouping::CueGrouping,
    proposals: Vec<Proposal>,
}
#[derive(Default)]
struct FinalTextMetadata {
    origins: Vec<Vec<FinalTextOrigin>>,
    source_spans: Vec<Range<usize>>,
    retained: Vec<BoundTranslation>,
}
struct BoundTranslation {
    source_span: Range<usize>,
    origin_members: Vec<FinalTextOrigin>,
    text_hash: String,
    translation: String,
}
#[derive(Serialize)]
struct FinalTranslationContext {
    texts: Vec<String>,
    origins: Vec<Vec<FinalTextOrigin>>,
    source_spans: Vec<Range<usize>>,
    registry: String,
}
impl FinalTranslationContext {
    fn origin(&self, index: usize) -> FinalTextOrigin {
        if self.origins[index].contains(&FinalTextOrigin::Review) {
            FinalTextOrigin::Review
        } else {
            FinalTextOrigin::Primary
        }
    }
}
struct PreparedSourceMaterial {
    material: Material,
    proposals: Vec<Proposal>,
    original_groups: Vec<Sentence>,
    window_issues: Vec<AudioBatchWindowIssue>,
    notices: Vec<Option<String>>,
    final_text: Option<FinalTextMetadata>,
}
struct PurposeState<'a> {
    rewrite: &'a mut [bool],
    translate: &'a mut [bool],
    clean_ok: &'a mut [bool],
    report_cleanup: bool,
}
fn value(input: impl Serialize) -> Result<serde_json::Value, AppError> {
    serde_json::to_value(input)
        .map_err(|_| AppError::Invalid("batch text request serialization failed".into()))
}
fn referenced_recipe(recipe: Option<BatchTextRecipe>) -> bool {
    matches!(
        recipe,
        Some(BatchTextRecipe::ReferencedProcessedTextV6 | BatchTextRecipe::EndpointProcessedTextV7 | BatchTextRecipe::EndpointProcessedTextV8)
    )
}
fn bounded(input: &serde_json::Value) -> bool {
    serde_json::to_vec(input).is_ok_and(|bytes| bytes.len() <= MAX_INPUT_BYTES)
}
fn notice(analysis: &mut SentenceAnalysis, detail: &str) {
    let mut lines = analysis
        .fallback_reason
        .take()
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if !lines.iter().any(|line| line == detail) {
        lines.push(detail.into());
    }
    analysis.fallback_reason = (!lines.is_empty()).then(|| lines.join("\n"));
}
fn selected(sentence: &Sentence, analysis: &SentenceAnalysis, choice: &SentenceChoice) -> String {
    crate::review::selected_text(&sentence.raw_text, analysis.script.as_ref(), choice)
}
fn report(app: &App, stage: CourseBatchStage, status: StageActivity, completed: u64, total: u64) {
    if let Some(sink) = app.processing_progress_sink() {
        sink.report(MeasuredStageProgress {
            stage,
            status,
            basis: ProgressBasis::ReceivedInput,
            unit: ProgressUnit::Items,
            completed,
            total: Some(total),
            batch: None,
        });
    }
}
fn context(texts: &[String], start: usize, end: usize) -> (Vec<String>, Vec<String>) {
    // Keep whole source units; context budgets never split a learning sentence.
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut size = 0;
    for text in texts[..start].iter().rev().take(2) {
        let n = text.chars().count();
        if size + n > MAX_CONTEXT_CHARACTERS {
            break;
        }
        size += n;
        before.push(text.clone());
    }
    before.reverse();
    for text in texts[end..].iter().take(2) {
        let n = text.chars().count();
        if size + n > MAX_CONTEXT_CHARACTERS {
            break;
        }
        size += n;
        after.push(text.clone());
    }
    (before, after)
}
fn window(parent: &str, start: usize, end: usize) -> TextBatchWindow {
    TextBatchWindow {
        parent_request_hash: parent.into(),
        start,
        end,
        pending_tail_count: 0,
        source_complete: true,
    }
}
fn optional(error: AppError) -> Result<String, AppError> {
    if crate::preparation::optional_cleanup_failure(&error, false).is_none() {
        return Err(error);
    }
    Ok(crate::preparation::optional_failure_detail(&error))
}
fn baseline(expected: &MaterialReviewSnapshot) -> Result<Vec<SentenceAnalysis>, AppError> {
    let ids = expected.material.sentence_ids();
    if expected.analyses.len() != ids.len()
        || expected.choices.len() != ids.len()
        || expected
            .choices
            .iter()
            .zip(&ids)
            .any(|(c, id)| &c.sentence_id != id)
        || expected
            .analyses
            .iter()
            .zip(&ids)
            .any(|(a, id)| a.as_ref().is_some_and(|a| &a.sentence_id != id))
    {
        return Err(AppError::Invalid(
            "batch text snapshot identity changed".into(),
        ));
    }
    Ok(ids
        .into_iter()
        .zip(&expected.analyses)
        .map(|(id, old)| {
            old.clone().unwrap_or(SentenceAnalysis {
                word_timing_policy: None,
                sentence_id: id,
                script: None,
                target_language: String::new(),
                translation: String::new(),
                translation_source_hash: None,
                fallback_reason: None,
            })
        })
        .collect())
}
fn require_recipe(spec: &CoursePreparationSpec) -> Result<(), AppError> {
    spec.validate().map_err(|e| AppError::Invalid(e.into()))?;
    if spec.text_batch_recipe.is_none() {
        return Err(AppError::Invalid(
            "explicit batch text recipe required".into(),
        ));
    }
    Ok(())
}
fn apply_joint(
    language: &str,
    sentence: &Sentence,
    base: &SentenceAnalysis,
    choice: &SentenceChoice,
    script: Option<EditScript>,
    translation: Option<String>,
    target: &str,
) -> Result<SentenceAnalysis, String> {
    apply_joint_with_translation_limit(
        language,
        sentence,
        base,
        choice,
        script,
        translation,
        target,
        MAX_RESPONSE_BYTES,
    )
}
#[allow(clippy::too_many_arguments)]
fn apply_joint_with_translation_limit(
    language: &str,
    sentence: &Sentence,
    base: &SentenceAnalysis,
    choice: &SentenceChoice,
    script: Option<EditScript>,
    translation: Option<String>,
    target: &str,
    max_translation_bytes: usize,
) -> Result<SentenceAnalysis, String> {
    apply_joint_with_validator(
        language,
        sentence,
        base,
        choice,
        script,
        translation,
        target,
        max_translation_bytes,
        validate_cleanup_script,
    )
}

/// V6 owns its permissions; historical recipes keep their existing rule lock.
fn validate_referenced_cleanup(
    language: &str,
    sentence: &Sentence,
    script: &EditScript,
) -> Result<(), String> {
    linewise_core::validate::validate_edit_script(&sentence.raw_text, script)
        .map_err(|_| "编辑格式未通过，已保留原句".to_owned())?;
    linewise_core::processed_text_batch::validate_referenced_cleanup_script(
        language,
        &sentence.raw_text,
        script,
    )?;
    if script
        .ops
        .iter()
        .any(|op| op.op == linewise_core::EditOpKind::Delete)
    {
        let plan = linewise_core::mute::plan_mute(sentence, script, 50)
            .map_err(|_| "声音范围无法确认，已保留原句与原声".to_owned())?;
        if !plan.degraded_ops.is_empty() || plan.mute_spans.spans.is_empty() {
            return Err("声音范围无法确认，已保留原句与原声".into());
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn apply_referenced_joint_with_translation_limit(
    language: &str,
    sentence: &Sentence,
    base: &SentenceAnalysis,
    choice: &SentenceChoice,
    script: Option<EditScript>,
    translation: Option<String>,
    target: &str,
    max_translation_bytes: usize,
) -> Result<SentenceAnalysis, String> {
    apply_joint_with_validator(
        language,
        sentence,
        base,
        choice,
        script,
        translation,
        target,
        max_translation_bytes,
        |language, sentence, script| {
            if let Some(policy) = &base.word_timing_policy {
                linewise_core::validate::validate_edit_script(&sentence.raw_text, script)
                    .map_err(|_| "编辑格式未通过，已保留原句".to_owned())?;
                linewise_core::processed_text_batch::validate_referenced_cleanup_script(
                    language,
                    &sentence.raw_text,
                    script,
                )?;
                // V2 text permissions stay unchanged. Missing audio is recorded
                // per operation; it does not veto other grounded deletions/MT.
                linewise_core::mute::plan_mute_with_policy(sentence, script, 50, Some(policy))?;
                Ok(())
            } else {
                validate_referenced_cleanup(language, sentence, script)
            }
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_joint_with_validator(
    language: &str,
    sentence: &Sentence,
    base: &SentenceAnalysis,
    choice: &SentenceChoice,
    script: Option<EditScript>,
    translation: Option<String>,
    target: &str,
    max_translation_bytes: usize,
    validate_script: impl Fn(&str, &Sentence, &EditScript) -> Result<(), String>,
) -> Result<SentenceAnalysis, String> {
    if choice.restored || choice.adopted_ungrounded {
        return Err("批文本候选不能覆盖用户已确认版本".into());
    }
    let mut next = base.clone();
    if let Some(script) = &script {
        validate_script(language, sentence, script)?;
    }
    // Primary batch scripts are relative to the supplied RAW body: null means
    // keep that raw body, not retain a different previous clean version.
    next.script = script;
    let text = selected(sentence, &next, choice);
    let old = selected(sentence, base, choice);
    if text != old && !base.translation.is_empty() && translation.is_none() {
        return Err("批清洗改动正文但未提供对应版本译文，保留此前版本".into());
    }
    if let Some(translation) = translation {
        if target.is_empty() {
            return Err("未选择译文语言，不能采用批文本新增译文".into());
        }
        if translation.trim().is_empty() || translation.len() > max_translation_bytes {
            return Err("批译文为空或超出响应预算".into());
        }
        next.translation = translation;
        next.target_language = target.into();
        next.translation_source_hash = Some(content_hash(text.as_bytes()));
        let lines = next
            .fallback_reason
            .take()
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.starts_with("本句翻译未完成："))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        next.fallback_reason = (!lines.is_empty()).then(|| lines.join("\n"));
    } else if next.translation_source_hash.as_deref()
        != Some(content_hash(text.as_bytes()).as_str())
    {
        next.translation.clear();
        next.translation_source_hash = None;
    }
    Ok(next)
}
fn original_analyses(
    expected: &MaterialReviewSnapshot,
    analyses: &[SentenceAnalysis],
) -> Vec<SentenceAnalysis> {
    expected
        .material
        .sentences
        .iter()
        .zip(analyses)
        .zip(&expected.choices)
        .map(|((sentence, analysis), choice)| {
            if choice.restored || choice.adopted_ungrounded {
                return analysis.clone();
            }
            let mut raw = analysis.clone();
            raw.script = None;
            if raw.translation_source_hash.as_deref()
                != Some(content_hash(sentence.raw_text.as_bytes()).as_str())
            {
                raw.translation.clear();
                raw.translation_source_hash = None;
            }
            raw
        })
        .collect()
}
impl App {
    async fn recorded_joint_response(
        &self,
        request: serde_json::Value,
        spec: &CoursePreparationSpec,
        source: &[linewise_core::SubtitleCue],
        fixed: bool,
    ) -> Result<JointResponse, AppError> {
        if !matches!(
            spec.text_batch_recipe,
            Some(BatchTextRecipe::CueGroupsAndTextV3 | BatchTextRecipe::CueGroupsAndTextV4)
        ) {
            let response: TranscriptBatchResponse = self.recorded(request).await?;
            return Ok(JointResponse {
                auxiliary_issues: (0..response.groups.len())
                    .map(|_| AuxiliaryIssue::default())
                    .collect(),
                response,
            });
        }
        let response: TranscriptBatchResponseV3 = self.recorded(request).await?;
        validate_grouped_response_v3(source, &response).map_err(|reason| {
            AppError::ResponseFormat(format!("batch grouping coverage: {reason}"))
        })?;
        if fixed
            && (response.groups.len() != source.len()
                || response
                    .groups
                    .iter()
                    .enumerate()
                    .any(|(index, group)| group.cue_indices != vec![index]))
        {
            return Err(AppError::ResponseFormat(
                "batch fixed sentence ownership changed".into(),
            ));
        }
        let mut groups = Vec::with_capacity(response.groups.len());
        let mut auxiliary_issues = Vec::with_capacity(response.groups.len());
        for group in response.groups {
            let decoded = group.decode_auxiliary();
            auxiliary_issues.push(AuxiliaryIssue {
                edit_error: decoded.edit_error,
                translation_error: decoded.translation_error,
            });
            groups.push(ProcessedCueGroup {
                cue_indices: group.cue_indices,
                script: decoded.script,
                translation: decoded.translation,
            });
        }
        Ok(JointResponse {
            response: TranscriptBatchResponse {
                schema_version: response.schema_version,
                groups,
            },
            auxiliary_issues,
        })
    }
    pub async fn prepare_transcript_batch(
        &mut self,
        input: TranscriptBatchInput<'_>,
    ) -> Result<PreparedTranscriptBatch, AppError> {
        if referenced_recipe(input.spec.text_batch_recipe) {
            let prefix = input.prefix;
            let primary = self
                .prepare_semantic_primary(input, false, None, None)
                .await?;
            return self.finish_semantic_primary(prefix, primary).await;
        }
        if input.spec.text_batch_recipe == Some(BatchTextRecipe::SemanticTextFirstV5) {
            return self
                .prepare_semantic_transcript(input, None, None, None)
                .await;
        }
        require_recipe(input.spec)?;
        self.check_cancelled()?;
        let cap = self
            .text_batch_capability(!input.spec.target_language.is_empty())
            .ok_or_else(|| AppError::Invalid("batch text provider is not configured".into()))?;
        let mut raw = input.raw;
        for (index, cue) in raw.cues.iter_mut().enumerate() {
            cue.id = index as u64;
        }
        let mut derived = raw.clone();
        for cue in &mut derived.cues {
            if input
                .degraded_ranges
                .iter()
                .any(|r| cue.start_ms < r.end && r.start < cue.end_ms)
            {
                cue.words.clear();
            }
        }
        let linear = linewise_core::linearize(&derived)
            .map_err(|_| AppError::Invalid("batch text source timeline invalid".into()))?;
        let semantic_v2 = matches!(
            input.spec.text_batch_recipe,
            Some(
                BatchTextRecipe::CueGroupsAndTextV2
                    | BatchTextRecipe::CueGroupsAndTextV3
                    | BatchTextRecipe::CueGroupsAndTextV4
            )
        );
        let (linear, coarse_atoms) = if semantic_v2 && linear.lang.split('-').next() == Some("en") {
            crate::offline_audio::english_semantic_atoms(&linear)?
        } else {
            (linear, Vec::new())
        };
        if linear.cues.is_empty() {
            return Err(AppError::Invalid("batch text source is empty".into()));
        }
        let grouped = if cap.joint {
            self.joint_cue_groups(&linear, input.prefix, input.spec)
                .await?
        } else {
            let events = self.event_log();
            let grouping = crate::grouping::group_cues(
                self.stores.checkpoints.as_ref(),
                self.provider.as_ref(),
                &linear,
                &self.cancellation_token(),
                |percent| {
                    events.emit(crate::contract::Event::TaskStageChanged {
                        stage: linewise_core::Stage::Segment,
                        percent,
                    })
                },
            )
            .await?;
            Grouped {
                grouping,
                proposals: vec![],
            }
        };
        let original_groups = linewise_core::segment_cues(&linear.cues, &grouped.grouping.groups)
            .map_err(|e| AppError::Invalid(e.to_string()))?;
        let window_issues = grouped.grouping.window_issues.clone();
        let built = if semantic_v2 {
            // V2 input units have already been cut only at evidenced source
            // boundaries. The model's semantic group is final: ASR punctuation
            // inside it must not mechanically turn it back into subtitle rows.
            let degraded_sentences = grouped
                .grouping
                .groups
                .iter()
                .enumerate()
                .filter_map(|(index, group)| {
                    let (&first, &last) = group.first().zip(group.last())?;
                    (group.iter().any(|i| coarse_atoms.contains(i))
                        || grouped
                            .grouping
                            .uncertain_boundaries
                            .iter()
                            .any(|&cut| first < cut && cut <= last)
                        || grouped
                            .grouping
                            .coarse_ranges
                            .iter()
                            .any(|range| first < range.end && range.start <= last))
                    .then_some(index)
                })
                .collect();
            let material = self.build_grouping_with_quality(
                &input.prefix.material_id,
                &input.prefix.processing_fingerprint,
                raw,
                linear,
                grouped.grouping,
                crate::offline_audio::SentenceStoragePolicy::PreserveGroupedSentencesV1 {
                    report_segment: true,
                    degraded_sentences,
                    degraded_ranges: input.degraded_ranges,
                },
            )?;
            crate::BuiltAudioBatchMaterial {
                material,
                window_issues: window_issues.clone(),
            }
        } else {
            self.build_audio_grouped_material(
                &input.prefix.material_id,
                &input.prefix.processing_fingerprint,
                (raw, linear),
                grouped.grouping,
                input.degraded_ranges,
                input.sentence_policy,
            )?
        };
        self.finish_transcript_source(
            input.prefix,
            input.spec,
            input.coarse_tail,
            cap,
            PreparedSourceMaterial {
                material: built.material,
                proposals: grouped.proposals,
                original_groups,
                window_issues,
                notices: vec![],
                final_text: None,
            },
            MAX_RESPONSE_BYTES,
        )
        .await
    }
    async fn finish_transcript_source(
        &mut self,
        prefix: &Material,
        spec: &CoursePreparationSpec,
        coarse_tail: bool,
        cap: TextBatchCapability,
        source: PreparedSourceMaterial,
        max_translation_bytes: usize,
    ) -> Result<PreparedTranscriptBatch, AppError> {
        let PreparedSourceMaterial {
            material,
            proposals,
            original_groups,
            window_issues,
            notices,
            final_text,
        } = source;
        let old_count = prefix.sentences.len();
        let consumed_raw_cues = material.raw.cues.len();
        let retained_raw = Subtitle {
            lang: material.raw.lang.clone(),
            cues: vec![],
        };
        let next_material = compose_prefix(prefix.clone(), material, coarse_tail);
        let mut suffix = next_material.clone();
        suffix.sentences = suffix.sentences.split_off(old_count);
        let ids = suffix.sentence_ids();
        let rows = ids
            .iter()
            .zip(&suffix.sentences)
            .map(|(id, sentence)| {
                let mut a = SentenceAnalysis {
                    word_timing_policy: None,
                    sentence_id: id.clone(),
                    script: None,
                    target_language: spec.target_language.clone(),
                    translation: String::new(),
                    translation_source_hash: None,
                    fallback_reason: None,
                };
                if sentence.fidelity == linewise_core::SplitFidelity::Degraded {
                    notice(
                        &mut a,
                        "完整原文与粗句范围保留；内部词时间或完整句界待核对，未按长度强拆。",
                    );
                }
                a
            })
            .collect::<Vec<_>>();
        let expected = MaterialReviewSnapshot {
            choices: ids
                .into_iter()
                .map(|sentence_id| SentenceChoice {
                    sentence_id,
                    ..Default::default()
                })
                .collect(),
            analyses: rows.iter().cloned().map(Some).collect(),
            material: suffix,
        };
        let mut work = rows;
        let mut rewrite = vec![false; work.len()];
        let mut translate = vec![false; work.len()];
        let mut clean_ok = vec![false; work.len()];
        for (index, sentence) in expected.material.sentences.iter().enumerate() {
            if let Some(Some(reason)) = notices.get(index) {
                notice(&mut work[index], reason);
            }
            let failed = window_issues
                .iter()
                .find(|w| sentence.start_ms < w.end_ms && w.start_ms < sentence.end_ms);
            if let Some(issue) = failed {
                notice(&mut work[index], &issue.review_notice());
                continue;
            }
            if !cap.joint {
                rewrite[index] = cap.rewrite;
                translate[index] = !spec.target_language.is_empty();
                continue;
            }
            let found = proposals
                .iter()
                .filter(|p| {
                    p.sentence.raw_text == sentence.raw_text
                        && p.sentence.start_ms == sentence.start_ms
                        && p.sentence.end_ms == sentence.end_ms
                })
                .collect::<Vec<_>>();
            if let [proposal] = found.as_slice() {
                if let Some(reason) = &proposal.failure {
                    notice(&mut work[index], reason);
                    continue;
                }
                if let Some(reason) = &proposal.auxiliary_issue.edit_error {
                    notice(
                        &mut work[index],
                        &format!("本句联合清洗候选未采用：{reason}；保留原文，关联译文未采用"),
                    );
                    translate[index] = !spec.target_language.is_empty();
                    continue;
                }
                if let Some(reason) = &proposal.auxiliary_issue.translation_error {
                    notice(&mut work[index], &format!("本句联合译文未采用：{reason}"));
                }
                let adopt = if referenced_recipe(spec.text_batch_recipe) {
                    apply_referenced_joint_with_translation_limit
                } else {
                    apply_joint_with_translation_limit
                };
                let mut bound_base = work[index].clone();
                bound_base.word_timing_policy = proposal.word_timing_policy.clone();
                match adopt(
                    &expected.material.raw.lang,
                    sentence,
                    &bound_base,
                    &expected.choices[index],
                    proposal.script.clone(),
                    proposal.translation.clone(),
                    &spec.target_language,
                    max_translation_bytes,
                ) {
                    Ok(next) => {
                        work[index] = next;
                        clean_ok[index] = true;
                        translate[index] =
                            !spec.target_language.is_empty() && work[index].translation.is_empty();
                    }
                    Err(reason) => {
                        notice(
                            &mut work[index],
                            &format!("本句联合清洗与关联译文未采用：{reason}"),
                        );
                        translate[index] = !spec.target_language.is_empty();
                    }
                }
            } else {
                // One valid model group may contain several complete sentences.
                // Existing local rules own the final cuts; do not split a model
                // translation or edit script heuristically between those cuts.
                let known = original_groups
                    .iter()
                    .any(|g| g.start_ms <= sentence.start_ms && sentence.end_ms <= g.end_ms);
                if known {
                    rewrite[index] = cap.rewrite;
                    translate[index] = !spec.target_language.is_empty();
                    // Successful sentence-preserving processing is not a fault.
                }
            }
        }
        if referenced_recipe(spec.text_batch_recipe) {
            // The V6 primary/review response already owns the joint result.
            // Optional misses stay local instead of generating another series
            // of cleanup/translation requests after a completed batch.
            rewrite.fill(false);
            translate.fill(false);
            if !spec.target_language.is_empty() {
                for analysis in &mut work {
                    if analysis.translation.is_empty() {
                        notice(
                            analysis,
                            "本句翻译未完成：联合处理未提供当前正文对应译文；原文课程可继续使用，未自动另行请求",
                        );
                    }
                }
            }
        }
        self.complete_purpose_batches(
            &expected,
            &mut work,
            PurposeState {
                rewrite: &mut rewrite,
                translate: &mut translate,
                clean_ok: &mut clean_ok,
                report_cleanup: true,
            },
            spec,
            cap,
            None,
        )
        .await?;
        let candidate = self.finish_batch_candidate(expected, work, spec).await?;
        let candidate = if referenced_recipe(spec.text_batch_recipe)
            && spec.translation_recipe
                == crate::preparation::PreparationTranslationRecipe::FinalTextBoundedV1
        {
            self.complete_final_text_translations(candidate, final_text.unwrap_or_default(), spec)
                .await?
        } else {
            candidate
        };
        Ok(PreparedTranscriptBatch {
            candidate,
            next_material,
            window_issues,
            consumed_raw_cues,
            retained_raw,
        })
    }
    pub async fn prepare_existing_text_batch(
        &mut self,
        expected: MaterialReviewSnapshot,
        spec: &CoursePreparationSpec,
    ) -> Result<PreparedCourseCandidate, AppError> {
        require_recipe(spec)?;
        if spec.text_batch_recipe == Some(BatchTextRecipe::SemanticTextFirstV5) {
            return Err(AppError::Invalid("V5 text-first segmentation requires a new transcript; existing course preparation preserves frozen sentences".into()));
        }
        if referenced_recipe(spec.text_batch_recipe) {
            return Err(AppError::Invalid("V6 referenced segmentation requires a new transcript; existing course preparation preserves frozen sentences".into()));
        }
        self.check_cancelled()?;
        let cap = self
            .text_batch_capability(!spec.target_language.is_empty())
            .ok_or_else(|| AppError::Invalid("batch text provider is not configured".into()))?;
        let mut work = baseline(&expected)?;
        let mut clean_ok = expected
            .choices
            .iter()
            .map(|c| c.restored || c.adopted_ungrounded)
            .collect::<Vec<_>>();
        let active = expected
            .choices
            .iter()
            .map(|c| !c.restored && !c.adopted_ungrounded)
            .collect::<Vec<_>>();
        let mut rewrite = active
            .iter()
            .map(|a| *a && cap.rewrite && !cap.joint)
            .collect::<Vec<_>>();
        let mut translate = active
            .iter()
            .map(|a| *a && !spec.target_language.is_empty() && !cap.joint)
            .collect::<Vec<_>>();
        if cap.joint {
            self.joint_existing(
                &expected,
                &mut work,
                &active,
                PurposeState {
                    rewrite: &mut rewrite,
                    translate: &mut translate,
                    clean_ok: &mut clean_ok,
                    report_cleanup: true,
                },
                spec,
            )
            .await?;
        }
        self.complete_purpose_batches(
            &expected,
            &mut work,
            PurposeState {
                rewrite: &mut rewrite,
                translate: &mut translate,
                clean_ok: &mut clean_ok,
                report_cleanup: true,
            },
            spec,
            cap,
            None,
        )
        .await?;
        self.finish_batch_candidate(expected, work, spec).await
    }
    /// New batch recipes keep media-fallback translation bounded as well.
    /// The selected fallback body is authoritative; never retag a clean MT as raw.
    pub async fn prepare_batch_candidate_media_fallback(
        &self,
        candidate: &PreparedCourseCandidate,
        basis: crate::preparation::PreparedFallbackBasis,
        target_language: &str,
        reason: &str,
    ) -> Result<PreparedCourseCandidate, AppError> {
        self.prepare_batch_candidate_media_fallback_with_recipe(
            candidate,
            basis,
            target_language,
            reason,
            BatchTextRecipe::CueGroupsAndTextV1,
        )
        .await
    }
    pub async fn prepare_batch_candidate_media_fallback_with_recipe(
        &self,
        candidate: &PreparedCourseCandidate,
        basis: crate::preparation::PreparedFallbackBasis,
        target_language: &str,
        reason: &str,
        recipe: BatchTextRecipe,
    ) -> Result<PreparedCourseCandidate, AppError> {
        self.check_cancelled()?;
        let fallback = match basis {
            crate::preparation::PreparedFallbackBasis::Original => {
                candidate.original_fallback(reason)?
            }
            crate::preparation::PreparedFallbackBasis::PublishedSnapshot => {
                candidate.snapshot_fallback(reason)?
            }
        };
        if target_language.is_empty() {
            return Ok(fallback);
        }
        let expected = &fallback.expected;
        let texts = fallback
            .course
            .sentences
            .iter()
            .map(|s| s.clean_text.clone())
            .collect::<Vec<_>>();
        let mut work = fallback.analyses.clone();
        let mut translate = vec![false; work.len()];
        for (i, analysis) in work.iter_mut().enumerate() {
            let hash = content_hash(texts[i].as_bytes());
            if analysis.translation_source_hash.as_deref() != Some(hash.as_str()) {
                analysis.translation.clear();
                analysis.translation_source_hash = None;
            }
            let draft = &candidate.analyses[i];
            if draft.target_language == target_language
                && !draft.translation.is_empty()
                && draft.translation_source_hash.as_deref() == Some(hash.as_str())
            {
                analysis.translation = draft.translation.clone();
                analysis.target_language = target_language.into();
                analysis.translation_source_hash = Some(hash);
                continue;
            }
            if analysis.target_language == target_language && !analysis.translation.is_empty() {
                continue;
            }
            let before = i.checked_sub(1).map_or("", |j| texts[j].as_str());
            let after = texts.get(i + 1).map_or("", String::as_str);
            let key = self.batch_translation_cache_key(
                &expected.material.raw.lang,
                target_language,
                &texts[i],
                before,
                after,
            )?;
            if let Some(cached) = self.stores.materials.translation(&key)? {
                analysis.translation = cached;
                analysis.target_language = target_language.into();
                analysis.translation_source_hash = Some(hash);
            } else {
                translate[i] = true;
            }
        }
        let spec = CoursePreparationSpec {
            target_language: target_language.into(),
            translation_recipe: crate::preparation::PreparationTranslationRecipe::NeighborContextV1,
            batch_review: None,
            text_batch_recipe: Some(recipe),
        };
        let cap = self
            .text_batch_capability(true)
            .unwrap_or(TextBatchCapability {
                joint: false,
                rewrite: false,
                translate: false,
            });
        self.complete_purpose_batches(
            expected,
            &mut work,
            PurposeState {
                rewrite: &mut vec![false; translate.len()],
                clean_ok: &mut vec![false; translate.len()],
                translate: &mut translate,
                report_cleanup: false,
            },
            &spec,
            cap,
            None,
        )
        .await?;
        self.check_cancelled()?;
        fallback.with_reviewed_analyses(work)
    }
    async fn complete_final_text_translations(
        &self,
        candidate: PreparedCourseCandidate,
        metadata: FinalTextMetadata,
        spec: &CoursePreparationSpec,
    ) -> Result<PreparedCourseCandidate, AppError> {
        if spec.target_language.is_empty() {
            return Ok(candidate);
        }
        // Validate the already-established candidate before considering optional MT.
        let baseline = PreparedCourseCandidate::from_batch_analyses(
            candidate.expected.clone(),
            candidate.analyses.clone(),
            candidate.analyses.clone(),
        )?;
        if baseline
            .course
            .sentences
            .iter()
            .map(|s| &s.clean_text)
            .ne(candidate.course.sentences.iter().map(|s| &s.clean_text))
            || baseline.mute_spans != candidate.mute_spans
        {
            return Err(AppError::Invalid(
                "final translation base candidate identity differs".into(),
            ));
        }
        let context = FinalTranslationContext {
            texts: candidate
                .course
                .sentences
                .iter()
                .map(|s| s.clean_text.clone())
                .collect(),
            origins: metadata.origins,
            source_spans: metadata.source_spans,
            registry: self.source_provider.identity().to_owned(),
        };
        if context.origins.len() != candidate.analyses.len()
            || context.source_spans.len() != candidate.analyses.len()
            || context.texts.len() != candidate.analyses.len()
            || context
                .origins
                .iter()
                .any(|m| m.is_empty() || m.windows(2).any(|p| p[0] >= p[1]))
            || context
                .source_spans
                .iter()
                .any(|span| span.start >= span.end)
            || context
                .source_spans
                .windows(2)
                .any(|p| p[0].end > p[1].start)
        {
            return Self::reject_final_translation(
                candidate,
                spec,
                "最终稿补译来源或范围未通过，本次补译未采用；保留已有正文与声音",
            );
        }
        let mut work = candidate.analyses.clone();
        let mut translate = vec![false; work.len()];
        for (i, analysis) in work.iter_mut().enumerate() {
            let hash = content_hash(context.texts[i].as_bytes());
            if analysis.target_language == spec.target_language
                && !analysis.translation.trim().is_empty()
                && analysis.translation_source_hash.as_deref() == Some(hash.as_str())
            {
                windows::clear_mt_notice(analysis);
                continue;
            }
            windows::clear_mt_notice(analysis);
            analysis.translation.clear();
            analysis.translation_source_hash = None;
            analysis.target_language = spec.target_language.clone();
            if let Some(saved) = metadata.retained.iter().find(|mt| {
                mt.text_hash == hash
                    && mt.source_span == context.source_spans[i]
                    && mt.origin_members == context.origins[i]
                    && !mt.translation.trim().is_empty()
            }) {
                analysis.translation = saved.translation.clone();
                analysis.translation_source_hash = Some(hash);
                windows::clear_mt_notice(analysis);
            } else {
                translate[i] = true;
            }
        }
        // Deterministic windows come from this immutable candidate, never a
        // live cache subset that could bypass a prior Unknown request.
        self.complete_purpose_batches(
            &candidate.expected,
            &mut work,
            PurposeState {
                rewrite: &mut vec![false; translate.len()],
                clean_ok: &mut vec![false; translate.len()],
                translate: &mut translate,
                report_cleanup: false,
            },
            spec,
            TextBatchCapability {
                joint: false,
                rewrite: false,
                translate: true,
            },
            Some(&context),
        )
        .await?;
        Self::adopt_final_translation_repair(candidate, work, spec)
    }
    fn reject_final_translation(
        candidate: PreparedCourseCandidate,
        spec: &CoursePreparationSpec,
        reason: &str,
    ) -> Result<PreparedCourseCandidate, AppError> {
        let mut analyses = candidate.analyses.clone();
        for (body, analysis) in candidate.course.sentences.iter().zip(&mut analyses) {
            if analysis.target_language != spec.target_language
                || analysis.translation.trim().is_empty()
                || analysis.translation_source_hash.as_deref()
                    != Some(content_hash(body.clean_text.as_bytes()).as_str())
            {
                notice(analysis, &format!("本句翻译未完成：{reason}"));
            }
        }
        // This adds diagnostics only; basic snapshot/identity failures stay strict.
        candidate.with_reviewed_analyses(analyses)
    }
    fn adopt_final_translation_repair(
        candidate: PreparedCourseCandidate,
        work: Vec<SentenceAnalysis>,
        spec: &CoursePreparationSpec,
    ) -> Result<PreparedCourseCandidate, AppError> {
        if work.len() != candidate.analyses.len()
            || work.iter().zip(&candidate.analyses).any(|(next, prior)| {
                next.sentence_id != prior.sentence_id || next.script != prior.script
            })
        {
            return Self::reject_final_translation(
                candidate,
                spec,
                "补译结果改变了正文或声音范围，本次补译未采用；保留已有正文与声音",
            );
        }
        let repaired = match candidate.with_reviewed_analyses(work) {
            Ok(repaired) => repaired,
            Err(AppError::Invalid(_) | AppError::ResponseFormat(_)) => {
                return Self::reject_final_translation(
                    candidate,
                    spec,
                    "补译结果未通过原候选边界，本次补译未采用；保留已有正文与声音",
                );
            }
            Err(error) => return Err(error),
        };
        if repaired
            .course
            .sentences
            .iter()
            .map(|s| &s.clean_text)
            .ne(candidate.course.sentences.iter().map(|s| &s.clean_text))
            || repaired.mute_spans != candidate.mute_spans
        {
            return Self::reject_final_translation(
                candidate,
                spec,
                "补译结果改变了正文或声音范围，本次补译未采用；保留已有正文与声音",
            );
        }
        Ok(repaired)
    }
    fn save_final_batch_translation(
        &self,
        expected: &MaterialReviewSnapshot,
        work: &mut [SentenceAnalysis],
        index: usize,
        target: &str,
        context: &FinalTranslationContext,
        translation: &str,
    ) -> Result<(), AppError> {
        let text = &context.texts[index];
        let mut key = self.batch_translation_cache_key(
            &expected.material.raw.lang,
            target,
            text,
            index
                .checked_sub(1)
                .map_or("", |i| context.texts[i].as_str()),
            context.texts.get(index + 1).map_or("", String::as_str),
        )?;
        key.context = Some(format!(
            "final-text-bounded-v1:{}:{}",
            content_hash(
                &serde_json::to_vec(&(
                    &context.registry,
                    &context.origins[index],
                    &context.source_spans[index],
                    &expected.material.source_hash,
                    &expected.material.processing_fingerprint
                ))
                .map_err(|e| AppError::Invalid(e.to_string()))?
            ),
            key.context.unwrap_or_default()
        ));
        work[index].translation = self.stores.materials.save_translation(&key, translation)?;
        work[index].target_language = target.into();
        work[index].translation_source_hash = Some(content_hash(text.as_bytes()));
        Ok(())
    }
    async fn finish_batch_candidate(
        &self,
        expected: MaterialReviewSnapshot,
        analyses: Vec<SentenceAnalysis>,
        spec: &CoursePreparationSpec,
    ) -> Result<PreparedCourseCandidate, AppError> {
        self.check_cancelled()?;
        let original = original_analyses(&expected, &analyses);
        let candidate = PreparedCourseCandidate::from_batch_analyses(expected, analyses, original)?;
        if let Some(review) = &spec.batch_review {
            crate::batch_review::review(self, candidate, review, &spec.target_language).await
        } else {
            Ok(candidate)
        }
    }
    async fn save_batch_translation(
        &self,
        expected: &MaterialReviewSnapshot,
        work: &mut [SentenceAnalysis],
        index: usize,
        target: &str,
        text: &str,
        translation: &str,
    ) -> Result<(), AppError> {
        let before = if index == 0 {
            String::new()
        } else {
            selected(
                &expected.material.sentences[index - 1],
                &work[index - 1],
                &expected.choices[index - 1],
            )
        };
        let after = if index + 1 == work.len() {
            String::new()
        } else {
            selected(
                &expected.material.sentences[index + 1],
                &work[index + 1],
                &expected.choices[index + 1],
            )
        };
        let key = self.batch_translation_cache_key(
            &expected.material.raw.lang,
            target,
            text,
            &before,
            &after,
        )?;
        let saved = self.stores.materials.save_translation(&key, translation)?;
        work[index].translation = saved;
        work[index].target_language = target.into();
        work[index].translation_source_hash = Some(content_hash(text.as_bytes()));
        Ok(())
    }
}

#[cfg(test)]
mod referenced_adoption_tests {
    use super::*;
    use linewise_core::{EditOp, EditOpKind, Reason, Span, SplitFidelity, WordSpan};

    fn sentence(raw: &str) -> Sentence {
        Sentence {
            id: 0,
            first_cue_index: 0,
            last_cue_index: 0,
            start_ms: 0,
            end_ms: 2500,
            raw_text: raw.into(),
            words: raw
                .split_whitespace()
                .enumerate()
                .map(|(i, word)| WordSpan {
                    text: word.into(),
                    start_ms: 100 + i as u64 * 450,
                    end_ms: 400 + i as u64 * 450,
                    confidence: None,
                })
                .collect(),
            fidelity: SplitFidelity::Evidenced,
        }
    }
    fn base() -> SentenceAnalysis {
        SentenceAnalysis {
            word_timing_policy: None,
            sentence_id: "sentence".into(),
            script: None,
            target_language: String::new(),
            translation: String::new(),
            translation_source_hash: None,
            fallback_reason: None,
        }
    }
    fn format_script(raw: &str, processed: &str) -> EditScript {
        EditScript {
            schema_version: 2,
            ops: vec![EditOp {
                op: EditOpKind::Substitute,
                src_span: Span {
                    start: 0,
                    end: raw.chars().count() as u32,
                },
                new_text: Some(processed.into()),
                ts: None,
                grounded: None,
                reason: Some(Reason::AsrError),
            }],
        }
    }
    fn delete_filler(raw: &str) -> EditScript {
        EditScript {
            schema_version: 2,
            ops: vec![
                EditOp {
                    op: EditOpKind::Delete,
                    src_span: Span { start: 0, end: 3 },
                    new_text: None,
                    ts: None,
                    grounded: None,
                    reason: Some(Reason::Filler),
                },
                EditOp {
                    op: EditOpKind::Keep,
                    src_span: Span {
                        start: 3,
                        end: raw.chars().count() as u32,
                    },
                    new_text: None,
                    ts: None,
                    grounded: None,
                    reason: None,
                },
            ],
        }
    }
    #[test]
    fn referenced_punctuation_keeps_translation_bound_to_processed_text() {
        let s = sentence("Hello world.");
        let script = format_script(&s.raw_text, "Hello world!");
        let next = apply_referenced_joint_with_translation_limit(
            "en",
            &s,
            &base(),
            &SentenceChoice::default(),
            Some(script.clone()),
            Some("你好，世界！".into()),
            "zh",
            1024,
        )
        .unwrap();
        assert_eq!(
            selected(&s, &next, &SentenceChoice::default()),
            "Hello world!"
        );
        assert_eq!(
            next.translation_source_hash.as_deref(),
            Some(content_hash(b"Hello world!").as_str())
        );
        assert!(apply_joint(
            "en",
            &s,
            &base(),
            &SentenceChoice::default(),
            Some(script),
            Some("你好".into()),
            "zh"
        )
        .is_err());
    }
    #[test]
    fn referenced_candidate_cannot_substitute_new_facts() {
        let s = sentence("Hello world.");
        assert!(
            validate_referenced_cleanup("en", &s, &format_script(&s.raw_text, "Hello moon!"))
                .is_err()
        );
    }
    #[test]
    fn referenced_short_filler_does_not_inherit_twenty_percent_gate() {
        let s = sentence("um hello");
        let script = delete_filler(&s.raw_text);
        assert!(validate_cleanup_script("en", &s, &script).is_err());
        assert!(validate_referenced_cleanup("en", &s, &script).is_ok());
    }
    #[test]
    fn referenced_delete_without_sound_evidence_keeps_original_and_translation_unadopted() {
        let mut s = sentence("um hello");
        s.words.clear();
        assert!(apply_referenced_joint_with_translation_limit(
            "en",
            &s,
            &base(),
            &SentenceChoice::default(),
            Some(delete_filler(&s.raw_text)),
            Some("你好".into()),
            "zh",
            1024
        )
        .is_err());
    }
}
#[cfg(test)]
#[path = "final_translation_tests.rs"]
mod final_translation_tests;
