//! 受限重写 → 规则锁 → 独立语义核对 → 翻译。每个外部响应先录制再解释。
use crate::{contract::Event, App, AppError};
use linewise_core::{
    cachekey::content_hash,
    course_batches::{
        CourseBatchStage, MeasuredStageProgress, ProgressBasis, ProgressUnit, StageActivity,
        StageProgressSink,
    },
    edit_script::EditScript,
    execution::{valid_request_id, SentenceAnalysis},
    guard::{apply_edit_script, enforce_rule_lock, EquivalenceVerdict, NoProperNouns},
    ports::IdemBegin,
    Stage,
};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareCourseRequest {
    pub request_id: String,
    pub material_id: String,
    pub target_language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_review: Option<BatchReviewSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_batch_recipe: Option<linewise_core::text_batch::BatchTextRecipe>,
}
use linewise_core::course_batch_publication::CourseBatchAnalysisUpdate;
pub use linewise_core::course_batches::{
    BatchReviewMode, BatchReviewSpec, BatchReviewThinkingRecipe, CoursePreparationSpec,
    PreparationTranslationRecipe,
};
#[derive(Debug, Clone, Default)]
pub struct PrefixPreparationSummary {
    pub published_sentence_ids: Vec<String>,
    pub conflicted_sentence_ids: Vec<String>,
    pub pending_translation_sentence_ids: Vec<String>,
}
struct PreparationTarget {
    material_id: String,
    target_language: String,
    individual_verification: bool,
}
#[derive(Debug, Clone, Serialize)]
struct TranslationContext {
    version: u32,
    before: String,
    after: String,
}
fn bounded_context(value: &str, before: bool) -> String {
    const LIMIT: usize = 800;
    if before {
        value
            .chars()
            .rev()
            .take(LIMIT)
            .collect::<String>()
            .chars()
            .rev()
            .collect()
    } else {
        value.chars().take(LIMIT).collect()
    }
}
fn context_from_texts(texts: &[String], index: usize) -> TranslationContext {
    TranslationContext {
        version: 1,
        before: index
            .checked_sub(1)
            .and_then(|i| texts.get(i))
            .map(|s| bounded_context(s, true))
            .unwrap_or_default(),
        after: texts
            .get(index + 1)
            .map(|s| bounded_context(s, false))
            .unwrap_or_default(),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Translation {
    translation: String,
}

#[derive(Clone, Default)]
struct PreparationAnalysisScope {
    candidate: Option<std::sync::Arc<std::sync::Mutex<CandidateAnalysisState>>>,
}
struct CandidateAnalysisState {
    expected: linewise_core::execution::MaterialReviewSnapshot,
    analyses: std::collections::BTreeMap<String, SentenceAnalysis>,
    choices: std::collections::BTreeMap<String, linewise_core::execution::SentenceChoice>,
    positions: std::collections::BTreeMap<String, usize>,
}
impl PreparationAnalysisScope {
    fn candidate(expected: linewise_core::execution::MaterialReviewSnapshot) -> Self {
        let analyses = expected
            .analyses
            .iter()
            .flatten()
            .map(|a| (a.sentence_id.clone(), a.clone()))
            .collect();
        Self {
            candidate: Some(std::sync::Arc::new(std::sync::Mutex::new(
                CandidateAnalysisState {
                    choices: expected
                        .choices
                        .iter()
                        .map(|c| (c.sentence_id.clone(), c.clone()))
                        .collect(),
                    positions: expected
                        .material
                        .sentence_ids()
                        .into_iter()
                        .enumerate()
                        .map(|(i, id)| (id, i))
                        .collect(),
                    expected,
                    analyses,
                },
            ))),
        }
    }
    fn snapshot(&self) -> Result<linewise_core::execution::MaterialReviewSnapshot, AppError> {
        let state = self
            .candidate
            .as_ref()
            .ok_or_else(|| AppError::Invalid("candidate scope missing".into()))?
            .lock()
            .map_err(|_| AppError::Invalid("candidate analysis unavailable".into()))?;
        let mut snapshot = state.expected.clone();
        snapshot.analyses = snapshot
            .material
            .sentence_ids()
            .iter()
            .map(|id| state.analyses.get(id).cloned())
            .collect();
        Ok(snapshot)
    }
    fn analysis(&self, app: &App, id: &str) -> Result<Option<SentenceAnalysis>, AppError> {
        if let Some(state) = &self.candidate {
            return Ok(state
                .lock()
                .map_err(|_| AppError::Invalid("candidate analysis unavailable".into()))?
                .analyses
                .get(id)
                .cloned());
        }
        Ok(app.stores.materials.analysis(id)?)
    }
    fn save(&self, app: &App, analysis: &SentenceAnalysis) -> Result<(), AppError> {
        if let Some(state) = &self.candidate {
            let mut state = state
                .lock()
                .map_err(|_| AppError::Invalid("candidate analysis unavailable".into()))?;
            let mut analysis = analysis.clone();
            if let Some(index) = state.positions.get(&analysis.sentence_id) {
                let raw = &state.expected.material.sentences[*index].raw_text;
                let restored = state
                    .choices
                    .get(&analysis.sentence_id)
                    .is_some_and(|c| c.restored);
                if !restored
                    && analysis
                        .script
                        .as_ref()
                        .is_some_and(|s| apply_edit_script(raw, s) != *raw)
                {
                    analysis.fallback_reason = analysis.fallback_reason.and_then(|reason| {
                        let lines = reason
                            .lines()
                            .filter(|line| *line != "清洗候选已保存：处理音轨就绪前保留原文原声")
                            .collect::<Vec<_>>()
                            .join("\n");
                        (!lines.is_empty()).then_some(lines)
                    });
                }
            }
            state
                .analyses
                .insert(analysis.sentence_id.clone(), analysis);
            return Ok(());
        }
        Ok(app.stores.materials.save_analysis(analysis)?)
    }
    fn choice(
        &self,
        app: &App,
        id: &str,
    ) -> Result<linewise_core::execution::SentenceChoice, AppError> {
        if let Some(state) = &self.candidate {
            return state
                .lock()
                .map_err(|_| AppError::Invalid("candidate analysis unavailable".into()))?
                .choices
                .get(id)
                .cloned()
                .ok_or_else(|| AppError::Invalid("candidate sentence choice missing".into()));
        }
        app.sentence_choice(id)
    }
    fn material(
        &self,
        app: &App,
        id: &str,
    ) -> Result<Option<linewise_core::execution::Material>, AppError> {
        if self.candidate.is_some() {
            return Ok(Some(self.snapshot()?.material));
        }
        app.material(id)
    }
    fn course(&self, app: &App, id: &str) -> Result<crate::workspace::CourseView, AppError> {
        if self.candidate.is_some() {
            return app.named_course(crate::workspace::course_from_snapshot(&self.snapshot()?)?);
        }
        app.course(id)
    }
}
#[derive(Debug, Clone)]
pub struct PreparedCourseCandidate {
    pub expected: linewise_core::execution::MaterialReviewSnapshot,
    pub analyses: Vec<SentenceAnalysis>,
    pub course: crate::workspace::CourseView,
    pub mute_spans: linewise_core::mute::MuteSpans,
    original_analyses: Vec<SentenceAnalysis>,
}
#[derive(Clone, Copy)]
pub enum PreparedFallbackBasis {
    Original,
    PublishedSnapshot,
}
pub type CandidateCompletion<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<Output = Result<crate::workspace::CourseView, AppError>>
            + Send
            + 'a,
    >,
>;
fn candidate_mute_plan(
    snapshot: &linewise_core::execution::MaterialReviewSnapshot,
) -> Result<linewise_core::mute::MuteSpans, AppError> {
    let mut spans = vec![];
    for ((sentence, analysis), choice) in snapshot
        .material
        .sentences
        .iter()
        .zip(&snapshot.analyses)
        .zip(&snapshot.choices)
    {
        if choice.restored {
            continue;
        }
        if let Some(analysis) = analysis {
            let Some(script) = &analysis.script else { continue; };
            spans.extend(
                linewise_core::mute::plan_mute_with_policy(sentence, script, 50, analysis.word_timing_policy.as_ref())
                    .map_err(AppError::Invalid)?
                    .mute_spans
                    .spans,
            );
        }
    }
    spans.sort_by_key(|s| s.start_ms);
    if spans.windows(2).any(|w| w[0].end_ms > w[1].start_ms) {
        return Err(AppError::Invalid("overlapping mute evidence".into()));
    }
    Ok(linewise_core::mute::MuteSpans { spans })
}
impl PreparedCourseCandidate {
    /// Trusted batch orchestration uses the same selected-text/mute projection
    /// as the historical single-sentence preparation, without publishing first.
    pub(crate) fn from_batch_analyses(
        expected: linewise_core::execution::MaterialReviewSnapshot,
        analyses: Vec<SentenceAnalysis>,
        original_analyses: Vec<SentenceAnalysis>,
    ) -> Result<Self, AppError> {
        let ids = expected.material.sentence_ids();
        if expected.analyses.len() != ids.len()
            || expected.choices.len() != ids.len()
            || analyses.len() != ids.len()
            || original_analyses.len() != ids.len()
            || expected.analyses.iter().zip(&ids).any(|(a,id)|a.as_ref().is_some_and(|a|&a.sentence_id!=id))
            || expected
                .choices
                .iter()
                .zip(&ids)
                .any(|(a, id)| &a.sentence_id != id)
            || analyses
                .iter()
                .zip(&ids)
                .any(|(a, id)| &a.sentence_id != id)
            || original_analyses
                .iter()
                .zip(&ids)
                .any(|(a, id)| &a.sentence_id != id)
        {
            return Err(AppError::Invalid(
                "batch candidate snapshot identity changed".into(),
            ));
        }
        let mut snapshot = expected.clone();
        snapshot.analyses = analyses.iter().cloned().map(Some).collect();
        let course = crate::workspace::course_from_snapshot(&snapshot)?;
        let mute_spans = candidate_mute_plan(&snapshot)?;
        Ok(Self {
            expected,
            analyses,
            course,
            mute_spans,
            original_analyses,
        })
    }
    pub(crate) fn snapshot_fallback(&self, reason: &str) -> Result<Self, AppError> {
        let ids = self.expected.material.sentence_ids();
        let analyses = self
            .expected
            .analyses
            .iter()
            .enumerate()
            .map(|(index, analysis)| {
                let mut analysis = analysis.clone().unwrap_or_else(|| SentenceAnalysis {
                    word_timing_policy: None,
                    sentence_id: ids[index].clone(),
                    script: None,
                    target_language: String::new(),
                    translation: String::new(),
                    translation_source_hash: None,
                    fallback_reason: None,
                });
                let old = analysis.fallback_reason.take().unwrap_or_default();
                analysis.fallback_reason = Some(if old.is_empty() {
                    reason.into()
                } else {
                    format!("{old}\n{reason}")
                });
                analysis
            })
            .collect();
        self.with_reviewed_analyses(analyses)
    }
    pub fn published_snapshot_candidate(&self) -> Result<Self, AppError> {
        self.snapshot_fallback("保留已发布正文与声音版本")
    }
    pub(crate) fn with_reviewed_analyses(
        &self,
        analyses: Vec<SentenceAnalysis>,
    ) -> Result<Self, AppError> {
        let mut snapshot = self.expected.clone();
        snapshot.analyses = analyses.iter().cloned().map(Some).collect();
        let mut course = crate::workspace::course_from_snapshot(&snapshot)?;
        course.display_name = self.course.display_name.clone();
        course.source_coverage = self.course.source_coverage.clone();
        course.reading_notice = self.course.reading_notice.clone();
        let mut original_analyses = self.original_analyses.clone();
        for ((sentence, analysis), original) in snapshot
            .material
            .sentences
            .iter()
            .zip(&analyses)
            .zip(&mut original_analyses)
        {
            if let Some(reason) = &analysis.fallback_reason {
                let mut lines = original
                    .fallback_reason
                    .as_deref()
                    .unwrap_or_default()
                    .lines()
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                for line in reason.lines() {
                    if !line.is_empty() && !lines.iter().any(|old| old == line) {
                        lines.push(line.into());
                    }
                }
                original.fallback_reason = (!lines.is_empty()).then(|| lines.join("\n"));
            }
            if analysis.translation_source_hash.as_deref()
                == Some(content_hash(sentence.raw_text.as_bytes()).as_str())
                && !analysis.translation.is_empty()
            {
                original.translation = analysis.translation.clone();
                original.translation_source_hash = analysis.translation_source_hash.clone();
            }
        }
        Ok(Self {
            expected: self.expected.clone(),
            analyses,
            course,
            mute_spans: candidate_mute_plan(&snapshot)?,
            original_analyses,
        })
    }
    /// Same immutable baseline; publishing this still requires the original CAS.
    pub fn original_fallback(&self, reason: &str) -> Result<Self, AppError> {
        let mut snapshot = self.expected.clone();
        snapshot.analyses = self
            .original_analyses
            .iter()
            .cloned()
            .map(|mut a| {
                let old = a.fallback_reason.take().unwrap_or_default();
                a.fallback_reason = Some(if old.is_empty() {
                    reason.into()
                } else {
                    format!("{old}\n{reason}")
                });
                Some(a)
            })
            .collect();
        let mut course = crate::workspace::course_from_snapshot(&snapshot)?;
        course.display_name = self.course.display_name.clone();
        course.source_coverage = self.course.source_coverage.clone();
        course.reading_notice = self.course.reading_notice.clone();
        Ok(Self {
            expected: self.expected.clone(),
            analyses: snapshot.analyses.iter().flatten().cloned().collect(),
            mute_spans: candidate_mute_plan(&snapshot)?,
            course,
            original_analyses: self.original_analyses.clone(),
        })
    }
}
type CleanupCandidate = (Option<EditScript>, Option<String>);
type PrefetchedCleanup = Option<(usize, Result<CleanupCandidate, AppError>)>;
#[derive(Clone)]
struct PreparationProgress {
    sink: Option<std::sync::Arc<dyn StageProgressSink>>,
    total: u64,
    individual_verification: bool,
    translate_enabled: bool,
    cleanup: u64,
    translated: u64,
    verification_total: u64,
    verified: u64,
    verification_failed: bool,
    translation_failed: bool,
    context_failed: std::collections::BTreeSet<String>,
}
impl PreparationProgress {
    fn report(&self, stage: CourseBatchStage, status: StageActivity, completed: u64, total: u64) {
        if let Some(sink) = &self.sink {
            sink.report(MeasuredStageProgress {
                stage,
                status,
                basis: ProgressBasis::ReceivedInput,
                unit: ProgressUnit::Items,
                completed,
                total: Some(total),
                batch: None,
            })
        }
    }
    fn cleanup(&self, status: StageActivity) {
        self.report(CourseBatchStage::Cleanup, status, self.cleanup, self.total)
    }
    fn translation(&self, status: StageActivity) {
        self.report(
            CourseBatchStage::Translation,
            status,
            self.translated,
            if self.translate_enabled {
                self.total
            } else {
                0
            },
        )
    }
    fn verification(&self, status: StageActivity) {
        if !self.individual_verification && self.verification_total == 0 {
            return;
        }
        self.report(
            CourseBatchStage::Verification,
            status,
            self.verified,
            self.verification_total,
        )
    }
}
// Publish structural decoder diagnostics and the adapter's already-redacted
// error projection. Raw model prose/decoder values stay in recorded evidence.
pub(crate) fn optional_failure_detail(error: &AppError) -> String {
    use linewise_providers::{NotSentCause, ProviderError};
    let provider = match error {
        AppError::ResponseFormat(message) => {
            for prefix in [
                "response schema: ",
                "response envelope: response envelope JSON: ",
            ] {
                if let Some(value) = message.strip_prefix(prefix) {
                    let parts = value.split_whitespace().collect::<Vec<_>>();
                    if parts.len() == 3
                        && matches!(
                            parts[0],
                            "category=Syntax" | "category=Data" | "category=Eof" | "category=Io"
                        )
                        && parts[1]
                            .strip_prefix("line=")
                            .is_some_and(|n| n.parse::<usize>().is_ok())
                        && parts[2]
                            .strip_prefix("column=")
                            .is_some_and(|n| n.parse::<usize>().is_ok())
                    {
                        return message.clone();
                    }
                }
            }
            return "response_format：响应格式或字段校验失败；原始响应已保存".into();
        }
        AppError::Ambiguous(_) => return "result_unknown：请求结果未知，原任务凭据已保留".into(),
        AppError::Provider(error) => error,
        AppError::ProviderDetailed(failure) => {
            let base = optional_failure_detail(&AppError::Provider(failure.error.clone()));
            let Some(details) = &failure.details else {
                return base;
            };
            let bounded = |value: &str| {
                value
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(1024)
                    .collect::<String>()
            };
            let mut fields = vec![base];
            if let Some(status) = details.http_status {
                fields.push(format!("HTTP {status}"));
            }
            if let Some(code) = &details.vendor_code {
                fields.push(format!("服务码 {}", bounded(code)));
            }
            if let Some(id) = &details.request_id {
                fields.push(format!("请求编号 {}", bounded(id)));
            }
            if !details.message.is_empty() {
                fields.push(bounded(&details.message));
            }
            return fields.join("；");
        }
        _ => return String::new(),
    };
    match provider {
        ProviderError::RejectedPermanent { code, .. } => {
            format!("provider_rejected：服务明确拒绝，状态码 {code}")
        }
        ProviderError::RateLimited { retry_after } => {
            format!("rate_limited：服务限流，retry_after_ms={retry_after:?}")
        }
        ProviderError::Unavailable { .. } => "provider_unavailable：服务暂不可用".into(),
        ProviderError::Ambiguous { .. } => "result_unknown：请求结果未知，原任务凭据已保留".into(),
        ProviderError::NotSent { cause } => match cause {
            NotSentCause::InvalidInput { .. } => {
                "not_sent.invalid_input：服务输入不适用，请求未发送".into()
            }
            NotSentCause::UnsupportedLanguage { .. } => {
                "not_sent.unsupported_language：服务不支持此语言，请求未发送".into()
            }
            NotSentCause::TransportBeforeSend { .. } => {
                "not_sent.transport：连接未建立，请求未发送".into()
            }
        },
        ProviderError::Cancelled => "cancelled".into(),
    }
}
/// Dispatch-independent adoption checks reused by single and batched replies.
/// A failed item keeps the original; this never repairs malformed operations.
pub(crate) fn validate_cleanup_script(
    language: &str,
    sentence: &linewise_core::Sentence,
    script: &EditScript,
) -> Result<(), String> {
    if let Err(errors) = linewise_core::validate::validate_edit_script(&sentence.raw_text, script) {
        let details = errors
            .iter()
            .take(4)
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("；");
        return Err(format!("编辑格式未通过，已保留原句；{details}"));
    }
    if enforce_rule_lock(&sentence.raw_text, script, &NoProperNouns).is_err() {
        return Err("修改超出允许范围，已保留原句".into());
    }
    linewise_core::basic_cleanup::check_candidate(language, sentence, script).map_err(str::to_owned)
}
pub(crate) fn optional_cleanup_failure(error: &AppError, verification: bool) -> Option<String> {
    let base = match error {
        AppError::Provider(linewise_providers::ProviderError::Cancelled) => return None,
        AppError::ProviderDetailed(failure)
            if failure.error == linewise_providers::ProviderError::Cancelled =>
        {
            return None
        }
        AppError::ResponseFormat(_) => {
            if verification {
                "核对结果格式未通过，已保留原句"
            } else {
                "编辑响应格式未通过，已保留原句"
            }
        }
        AppError::Provider(_) | AppError::ProviderDetailed(_) | AppError::Ambiguous(_) => {
            if verification {
                "本次修改未完成独立核对，已保留原句；未自动重发请求"
            } else {
                "本次可选清洗未完成，已保留原句；未自动重发请求"
            }
        }
        // Cancellation, damaged raw evidence, identity and storage stay strict.
        _ => return None,
    };
    Some(format!("{base}；{}", optional_failure_detail(error)))
}
fn optional_translation_failure(error: &AppError) -> Option<String> {
    match error {
        AppError::Provider(linewise_providers::ProviderError::Cancelled) => None,
        AppError::ProviderDetailed(failure)
            if failure.error == linewise_providers::ProviderError::Cancelled =>
        {
            None
        }
        AppError::ResponseFormat(_)
        | AppError::Provider(_)
        | AppError::ProviderDetailed(_)
        | AppError::Ambiguous(_) => Some(format!(
            "本句翻译未完成：已保留原文原声；未自动重发请求；{}",
            optional_failure_detail(error)
        )),
        _ => None,
    }
}

fn cleanup_fallback_only(reason: Option<String>) -> Option<String> {
    let reason = reason?;
    let retained = reason
        .lines()
        .filter(|line| {
            !line.starts_with("本句翻译未完成：") && !line.starts_with("译文上下文复核未完成：")
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!retained.is_empty()).then_some(retained)
}
fn prepare_fingerprint(
    request: &PrepareCourseRequest,
    recipe: Option<PreparationTranslationRecipe>,
    provider: &str,
) -> String {
    let mut input = serde_json::json!({"operation":"prepare_course","material_id":request.material_id,"target_language":request.target_language,"provider":provider,"version":1});
    if let Some(recipe) = recipe {
        input["version"] = serde_json::json!(2);
        input["translation_recipe"] = serde_json::json!(recipe);
    }
    if let Some(review) = &request.batch_review {
        input["version"] = serde_json::json!(3);
        input["batch_review"] = serde_json::json!(review);
    }
    if let Some(batch) = request.text_batch_recipe {
        input["version"] = serde_json::json!(4);
        input["text_batch_recipe"] = serde_json::json!(batch);
    }
    content_hash(input.to_string().as_bytes())
}
impl App {
    /// Recover only the selected fallback text's translation after optional
    /// media manufacturing failed. Never re-run cleanup/review or retag a
    /// translation from another text version as if it matched this baseline.
    pub async fn prepare_candidate_media_fallback(
        &self,
        candidate: &PreparedCourseCandidate,
        basis: PreparedFallbackBasis,
        target_language: &str,
        reason: &str,
    ) -> Result<PreparedCourseCandidate, AppError> {
        self.check_cancelled()?;
        let fallback = match basis {
            PreparedFallbackBasis::Original => candidate.original_fallback(reason)?,
            PreparedFallbackBasis::PublishedSnapshot => candidate.snapshot_fallback(reason)?,
        };
        let texts = fallback
            .course
            .sentences
            .iter()
            .map(|s| s.clean_text.clone())
            .collect::<Vec<_>>();
        let mut analyses = fallback.analyses.clone();
        for (index, analysis) in analyses.iter_mut().enumerate() {
            self.check_cancelled()?;
            let text = &texts[index];
            let hash = content_hash(text.as_bytes());
            if analysis.translation_source_hash.as_deref() != Some(hash.as_str()) {
                analysis.translation.clear();
                analysis.translation_source_hash = None;
            }
            if target_language.is_empty() {
                continue;
            }
            let draft = &candidate.analyses[index];
            if draft.target_language == target_language
                && !draft.translation.is_empty()
                && draft.translation_source_hash.as_deref() == Some(hash.as_str())
            {
                analysis.translation = draft.translation.clone();
                analysis.translation_source_hash = Some(hash);
                analysis.target_language = target_language.into();
                continue;
            }
            if analysis.target_language == target_language && !analysis.translation.is_empty() {
                continue;
            }
            let context = context_from_texts(&texts, index);
            let key = self.preparation_translation_key(
                &fallback.expected.material.raw.lang,
                target_language,
                text,
                Some(&context),
            )?;
            let translated = match self.stores.materials.translation(&key)? {
                Some(value) => Ok(value),
                None => {
                    self.preparation_translate(
                        &fallback.expected.material.raw.lang,
                        target_language,
                        text,
                        Some(&context),
                    )
                    .await
                }
            };
            self.check_cancelled()?;
            match translated {
                Ok(value) if !value.trim().is_empty() && value.len() <= 64 * 1024 => {
                    analysis.translation = self.stores.materials.save_translation(&key, &value)?;
                    analysis.translation_source_hash = Some(hash);
                    analysis.target_language = target_language.into();
                    analysis.fallback_reason =
                        cleanup_fallback_only(analysis.fallback_reason.take());
                }
                result => {
                    let detail = match result {
                        Err(error) => optional_translation_failure(&error).ok_or(error)?,
                        Ok(_) => "原版补译为空或超过大小上限".into(),
                    };
                    let notice = format!(
                        "本句译文未匹配当前保留版本：候选译文与原件/cache仍保留可复查；{detail}"
                    );
                    let old = analysis.fallback_reason.take().unwrap_or_default();
                    analysis.fallback_reason = Some(if old.is_empty() {
                        notice
                    } else {
                        format!("{old}\n{notice}")
                    });
                    if analysis.translation.is_empty() {
                        analysis.target_language = target_language.into();
                    }
                }
            }
        }
        self.check_cancelled()?;
        fallback.with_reviewed_analyses(analyses)
    }
    /// The platform has verified this retained original PCM. Reverting text
    /// and selecting that PCM must commit together, never sentence by sentence.
    pub fn retain_original_prepared_media(
        &self,
        expected_media: &linewise_core::execution::MediaAssets,
        original_media: &linewise_core::execution::MediaAssets,
    ) -> Result<(), AppError> {
        self.check_cancelled()?;
        let snapshot = self
            .stores
            .materials
            .review_snapshot(&original_media.material_id)?
            .ok_or_else(|| AppError::Invalid("course not found".into()))?;
        let mut analyses = Vec::with_capacity(snapshot.analyses.len());
        for (sentence, existing) in snapshot.material.sentences.iter().zip(&snapshot.analyses) {
            let mut analysis = existing
                .clone()
                .ok_or_else(|| AppError::Invalid("prepared sentence analysis missing".into()))?;
            analysis.script = None;
            let mut reasons = analysis.fallback_reason.take().unwrap_or_default();
            if !analysis.translation.is_empty()
                && analysis.translation_source_hash.as_deref()
                    != Some(content_hash(sentence.raw_text.as_bytes()).as_str())
            {
                analysis.translation.clear();
                analysis.translation_source_hash = None;
                if !reasons.is_empty() {
                    reasons.push('\n');
                }
                reasons
                    .push_str("本句翻译未完成：处理音轨回退后译文与原文版本不符，未采用修改版译文");
            }
            const REASON: &str = "处理音轨未完成：已保留原文原声，可继续学习";
            if !reasons.lines().any(|line| line == REASON) {
                if !reasons.is_empty() {
                    reasons.push('\n');
                }
                reasons.push_str(REASON);
            }
            analysis.fallback_reason = Some(reasons);
            analyses.push(analysis);
        }
        self.check_cancelled()?;
        self.stores.materials.commit_original_media_fallback(
            &snapshot,
            expected_media,
            &analyses,
            original_media,
        )?;
        self.invalidate_playback(&original_media.material_id)
    }
    /// Preparation consumes the text registry only. Changing a file-ASR route
    /// must not change its admission or completed-business service identity.
    pub fn prepare_provider_identity(&self) -> &str {
        self.processing_identity_for(linewise_core::processing_queue::ProcessingOperation::Prepare)
    }
    pub(crate) async fn recorded<T: serde::de::DeserializeOwned>(
        &self,
        request: serde_json::Value,
    ) -> Result<T, AppError> {
        self.check_cancelled()?;
        let bytes = serde_json::to_vec(&request).map_err(|e| AppError::Invalid(e.to_string()))?;
        let task = content_hash(
            format!("{}:{}", self.provider.identity(), content_hash(&bytes)).as_bytes(),
        );
        // The App's registry guard predates a claimed job. Bind observations
        // now, without changing provider identity, request bytes or replay rules.
        let observed = crate::cancellation::guard_provider_with_progress(
            self.provider.clone(), self.cancellation.clone(), self.processing_progress_sink(),
        );
        let result = crate::executor::execute(
            self.stores.checkpoints.as_ref(),
            observed.as_ref(),
            &task,
            &bytes,
        )
        .await;
        self.check_cancelled()?;
        // Old code-only rejection receipts project as Invalid. Recognize only
        // an exact persisted request+terminal audit; never soften bad identity,
        // damaged raw, cancellation or storage errors, and never send again.
        if matches!(&result, Err(AppError::Invalid(_))) {
            let journal = self.stores.checkpoints.as_ref();
            if let Some(checkpoint) = journal.latest(&task)? {
                if checkpoint.step == linewise_core::DispatchStep::Sent
                    && checkpoint.request_hash == content_hash(&bytes)
                {
                    let audit = match journal.dispatch_audit(&task) {
                        Ok(audit) => audit,
                        Err(linewise_core::ports::StorageError::Unsupported) => vec![],
                        Err(error) => return Err(error.into()),
                    };
                    if let Some(entry) = audit.last() {
                        if let linewise_core::dispatch_audit::DispatchAuditEvent::PermanentRejected { code, .. } = entry.event {
                            if entry.task_id == task && entry.request_hash == checkpoint.request_hash {
                                return Err(AppError::Provider(linewise_providers::ProviderError::RejectedPermanent {
                                    code, detail: "recorded permanent rejection".into(),
                                }));
                            }
                        }
                    }
                }
            }
        }
        result
    }
    async fn cleanup_candidate(
        &self,
        language: &str,
        sentence: &linewise_core::Sentence,
        progress: &mut PreparationProgress,
    ) -> Result<(Option<EditScript>, Option<String>), AppError> {
        let reject = |reason: &str| Ok((None, Some(reason.to_owned())));
        // Keep the original request bytes, task identity and saved-raw replay.
        // Only adoption of a new suggestion becomes narrower; no extra retry.
        let script: EditScript = match self
            .recorded(serde_json::json!({
                "operation":"rewrite_sentence", "language":language, "sentence":sentence
            }))
            .await
        {
            Ok(script) => script,
            Err(error) => {
                self.check_cancelled()?;
                return match optional_cleanup_failure(&error, false) {
                    Some(reason) => reject(&reason),
                    None => Err(error),
                };
            }
        };
        if let Err(reason) = validate_cleanup_script(language, sentence, &script) {
            return reject(&reason);
        }
        let edited = apply_edit_script(&sentence.raw_text, &script);
        if edited == sentence.raw_text || !progress.individual_verification {
            return Ok((Some(script), None));
        }
        progress.verification_total += 1;
        progress.verification(StageActivity::WaitingForProvider);
        let verdict_result: Result<EquivalenceVerdict, AppError> = self
            .recorded(serde_json::json!({
                "operation":"verify_equivalence", "language":language,
                "original":sentence.raw_text, "edited":edited
            }))
            .await;
        progress.verified += 1;
        progress.verification_failed |= !matches!(&verdict_result, Ok(EquivalenceVerdict::Pass));
        progress.verification(StageActivity::Running);
        let verdict = match verdict_result {
            Ok(verdict) => verdict,
            Err(error) => {
                self.check_cancelled()?;
                return match optional_cleanup_failure(&error, true) {
                    Some(reason) => reject(&reason),
                    None => Err(error),
                };
            }
        };
        match verdict {
            EquivalenceVerdict::Pass => Ok((Some(script), None)),
            EquivalenceVerdict::Mismatch { .. } => reject("语义核对未通过，已保留原句"),
        }
    }
    fn preparation_text(
        &self,
        material: &linewise_core::execution::Material,
        course: &crate::workspace::CourseView,
        index: usize,
        scope: &PreparationAnalysisScope,
    ) -> Result<String, AppError> {
        let sentence = &material.sentences[index];
        let id = &course.sentences[index].sentence_id;
        let analysis = scope.analysis(self, id)?;
        let choice = scope.choice(self, id)?;
        Ok(crate::review::selected_text(
            &sentence.raw_text,
            analysis.as_ref().and_then(|a| a.script.as_ref()),
            &choice,
        ))
    }
    fn preparation_context(
        &self,
        material: &linewise_core::execution::Material,
        course: &crate::workspace::CourseView,
        index: usize,
        scope: &PreparationAnalysisScope,
    ) -> Result<TranslationContext, AppError> {
        Ok(TranslationContext {
            version: 1,
            before: if index > 0 {
                bounded_context(
                    &self.preparation_text(material, course, index - 1, scope)?,
                    true,
                )
            } else {
                String::new()
            },
            after: if index + 1 < material.sentences.len() {
                bounded_context(
                    &self.preparation_text(material, course, index + 1, scope)?,
                    false,
                )
            } else {
                String::new()
            },
        })
    }
    fn preparation_translation_key(
        &self,
        source: &str,
        target: &str,
        text: &str,
        context: Option<&TranslationContext>,
    ) -> Result<linewise_core::cache::TranslationCacheKey, AppError> {
        let context = match context {
            None => "local-private".into(),
            Some(context) => format!(
                "local-private:neighbor-context-v1:{}",
                content_hash(
                    &serde_json::to_vec(&(self.provider.identity(), context))
                        .map_err(|e| AppError::Invalid(e.to_string()))?
                )
            ),
        };
        Ok(linewise_core::cache::TranslationCacheKey {
            normalize_algo_version: linewise_core::cachekey::NORMALIZE_ALGO_VERSION,
            src_lang: source.into(),
            tgt_lang: target.into(),
            sentence_hash: linewise_core::cachekey::sentence_hash(text),
            context: Some(context),
        })
    }
    pub(crate) fn batch_translation_cache_key(
        &self,
        source: &str,
        target: &str,
        text: &str,
        before: &str,
        after: &str,
    ) -> Result<linewise_core::cache::TranslationCacheKey, AppError> {
        self.preparation_translation_key(
            source,
            target,
            text,
            Some(&TranslationContext {
                version: 1,
                before: bounded_context(before, true),
                after: bounded_context(after, false),
            }),
        )
    }
    async fn preparation_translate(
        &self,
        source: &str,
        target: &str,
        text: &str,
        context: Option<&TranslationContext>,
    ) -> Result<String, AppError> {
        if source == target {
            return Ok(text.into());
        }
        let mut input = serde_json::json!({"operation":"translate","src_lang":source,"tgt_lang":target,"text":text,"normalize_algo_version":1});
        if let Some(context) = context {
            input["translation_recipe"] =
                serde_json::json!(PreparationTranslationRecipe::NeighborContextV1);
            input["context"] =
                serde_json::to_value(context).map_err(|e| AppError::Invalid(e.to_string()))?;
        }
        self.recorded::<Translation>(input)
            .await
            .map(|r| r.translation)
    }
    async fn preparation_translate_with_cleanup(
        &self,
        source: &str,
        target: &str,
        text: &str,
        context: Option<&TranslationContext>,
        lookahead: Option<(usize, &linewise_core::Sentence)>,
        progress: &mut PreparationProgress,
    ) -> (Result<String, AppError>, PrefetchedCleanup) {
        let Some((index, sentence)) = lookahead else {
            return (
                self.preparation_translate(source, target, text, context)
                    .await,
                None,
            );
        };
        let mut next_progress = progress.clone();
        next_progress.cleanup(StageActivity::WaitingForProvider);
        let translation = self.preparation_translate(source, target, text, context);
        let cleanup = async {
            let result = self
                .cleanup_candidate(source, sentence, &mut next_progress)
                .await;
            if result.is_ok() {
                next_progress.cleanup += 1;
                next_progress.cleanup(StageActivity::Running);
            }
            result
        };
        let (translation, cleanup) = futures::join!(translation, cleanup);
        progress.cleanup = next_progress.cleanup;
        progress.verification_total = next_progress.verification_total;
        progress.verified = next_progress.verified;
        progress.verification_failed |= next_progress.verification_failed;
        (translation, Some((index, cleanup)))
    }
    async fn revise_translation_context(
        &self,
        material: &linewise_core::execution::Material,
        course: &crate::workspace::CourseView,
        target: &str,
        progress: &mut PreparationProgress,
        scope: &PreparationAnalysisScope,
    ) -> Result<(), AppError> {
        let mut texts = Vec::with_capacity(material.sentences.len());
        for (index, sentence) in material.sentences.iter().enumerate() {
            let id = &course.sentences[index].sentence_id;
            let analysis = scope.analysis(self, id)?;
            let choice = scope.choice(self, id)?;
            texts.push(crate::review::selected_text(
                &sentence.raw_text,
                analysis.as_ref().and_then(|a| a.script.as_ref()),
                &choice,
            ));
        }
        for (index, view) in course.sentences.iter().enumerate() {
            self.check_cancelled()?;
            if progress.context_failed.contains(&view.sentence_id) {
                continue;
            }
            let Some(mut analysis) = scope.analysis(self, &view.sentence_id)? else {
                continue;
            };
            if analysis.target_language != target
                || analysis.translation.trim().is_empty()
                || analysis.translation_source_hash.as_deref()
                    != Some(content_hash(texts[index].as_bytes()).as_str())
            {
                continue;
            }
            let context = context_from_texts(&texts, index);
            let key = self.preparation_translation_key(
                &material.raw.lang,
                target,
                &texts[index],
                Some(&context),
            )?;
            if let Some(cached) = self.stores.materials.translation(&key)? {
                if analysis.translation != cached {
                    analysis.translation = cached;
                    analysis.fallback_reason = cleanup_fallback_only(analysis.fallback_reason);
                    scope.save(self, &analysis)?;
                }
                continue;
            }
            // Only a neighboring selected-text change reaches this branch.
            // Identical source+context shares the same recorded task on resume.
            progress.verification_total += 1;
            progress.verification(StageActivity::WaitingForProvider);
            let result = self
                .preparation_translate(&material.raw.lang, target, &texts[index], Some(&context))
                .await;
            self.check_cancelled()?;
            progress.verified += 1;
            let mut failure_detail = None;
            let translated = match result {
                Ok(value) if !value.trim().is_empty() && value.len() <= 64 * 1024 => Some(value),
                Ok(_) => None,
                Err(error) => {
                    failure_detail = optional_translation_failure(&error);
                    if failure_detail.is_none() {
                        return Err(error);
                    }
                    None
                }
            };
            match translated {
                Some(value) => {
                    analysis.translation = self.stores.materials.save_translation(&key, &value)?;
                    analysis.fallback_reason = cleanup_fallback_only(analysis.fallback_reason);
                }
                None => {
                    progress.verification_failed = true;
                    let prior = cleanup_fallback_only(analysis.fallback_reason).unwrap_or_default();
                    let notice = format!(
                        "译文上下文复核未完成：已保留初译，未自动重发请求；{}",
                        failure_detail.unwrap_or_else(|| "译文为空或超过大小上限".into())
                    );
                    analysis.fallback_reason = Some(if prior.is_empty() {
                        notice
                    } else {
                        format!("{prior}\n{notice}")
                    });
                }
            }
            scope.save(self, &analysis)?;
            progress.verification(StageActivity::Running);
        }
        Ok(())
    }
    /// Prepare a frozen published prefix inside its existing audio parent job.
    /// Suggestions are journaled, but original text/audio stay authoritative.
    /// The caller publishes one analysis through its parent/lease/prefix CAS.
    pub async fn prepare_course_batch_prefix<F>(
        &self,
        snapshot: &linewise_core::execution::Material,
        spec: &CoursePreparationSpec,
        mut publish: F,
    ) -> Result<PrefixPreparationSummary, AppError>
    where
        F: FnMut(CourseBatchAnalysisUpdate) -> Result<bool, AppError>,
    {
        spec.validate().map_err(|e| AppError::Invalid(e.into()))?;
        if spec.batch_review.is_some() || spec.text_batch_recipe.is_some() {
            return Err(AppError::Invalid(
                "batch review requires unpublished candidate publication".into(),
            ));
        }
        self.check_cancelled()?;
        let ids = snapshot.sentence_ids();
        let texts = snapshot
            .sentences
            .iter()
            .map(|s| s.raw_text.clone())
            .collect::<Vec<_>>();
        let mut summary = PrefixPreparationSummary::default();
        let mut progress = PreparationProgress {
            sink: self.processing_progress_sink(),
            total: ids.len() as u64,
            individual_verification: spec.batch_review.is_none(),
            translate_enabled: !spec.target_language.is_empty(),
            cleanup: 0,
            translated: 0,
            verification_total: 0,
            verified: 0,
            verification_failed: false,
            translation_failed: false,
            context_failed: Default::default(),
        };
        progress.cleanup(StageActivity::Running);
        progress.translation(StageActivity::Waiting);
        let mut prefetched_cleanup: PrefetchedCleanup = None;
        for (index, sentence) in snapshot.sentences.iter().enumerate() {
            self.check_cancelled()?;
            let prepared_candidate = match prefetched_cleanup.take() {
                Some((i, result)) if i == index => Some(result?),
                Some(_) => return Err(AppError::Invalid("prefetched prefix index changed".into())),
                None => None,
            };
            let cleanup_already_counted = prepared_candidate.is_some();
            let id = &ids[index];
            let Some(expected) = self.stores.materials.analysis(id)? else {
                summary.conflicted_sentence_ids.push(id.clone());
                continue;
            };
            let choice = self.sentence_choice(id)?;
            if expected.script.is_some() || choice.restored || choice.adopted_ungrounded {
                summary.conflicted_sentence_ids.push(id.clone());
                continue;
            }
            let context = context_from_texts(&texts, index);
            let key = self.preparation_translation_key(
                &snapshot.raw.lang,
                &spec.target_language,
                &sentence.raw_text,
                Some(&context),
            )?;
            let source_hash = content_hash(sentence.raw_text.as_bytes());
            let cached = self.stores.materials.translation(&key)?;
            if expected.target_language == spec.target_language
                && expected.translation_source_hash.as_deref() == Some(source_hash.as_str())
                && !expected.translation.trim().is_empty()
                && cached.as_deref() == Some(expected.translation.as_str())
            {
                if !cleanup_already_counted {
                    progress.cleanup += 1;
                }
                progress.translated += 1;
                progress.cleanup(StageActivity::Running);
                progress.translation(StageActivity::Running);
                continue;
            }
            progress.cleanup(StageActivity::WaitingForProvider);
            let (candidate, cleanup_reason) = match prepared_candidate {
                Some(candidate) => candidate,
                None => {
                    self.cleanup_candidate(&snapshot.raw.lang, sentence, &mut progress)
                        .await?
                }
            };

            let pending_reason = candidate
                .as_ref()
                .filter(|s| apply_edit_script(&sentence.raw_text, s) != sentence.raw_text)
                .map(|_| "清洗候选已保存：处理音轨就绪前保留原文原声".to_owned());
            if !cleanup_already_counted {
                progress.cleanup += 1;
            }
            progress.cleanup(StageActivity::Running);
            let translation = if let Some(cached) = cached {
                Ok(cached)
            } else {
                progress.translation(StageActivity::WaitingForProvider);
                let next = index + 1;
                let lookahead = if let Some(next_sentence) = snapshot.sentences.get(next) {
                    let next_analysis = self.stores.materials.analysis(&ids[next])?;
                    let next_choice = self.sentence_choice(&ids[next])?;
                    (next_analysis
                        .is_some_and(|a| a.target_language.is_empty() && a.script.is_none())
                        && !next_choice.restored
                        && !next_choice.adopted_ungrounded)
                        .then_some((next, next_sentence))
                } else {
                    None
                };
                let (translation, cleanup) = self
                    .preparation_translate_with_cleanup(
                        &snapshot.raw.lang,
                        &spec.target_language,
                        &sentence.raw_text,
                        Some(&context),
                        lookahead,
                        &mut progress,
                    )
                    .await;
                prefetched_cleanup = cleanup;
                translation
            };
            let mut next = expected.clone();
            next.target_language = spec.target_language.clone();
            let mut reasons = vec![
                cleanup_fallback_only(next.fallback_reason.take()),
                cleanup_reason,
                pending_reason,
            ];
            match translation {
                Ok(value) if !value.trim().is_empty() && value.len() <= 64 * 1024 => {
                    next.translation = self.stores.materials.save_translation(&key, &value)?;
                    next.translation_source_hash = Some(source_hash.clone());
                }
                result => {
                    self.check_cancelled()?;
                    let detail = match &result {
                        Err(error) => match optional_translation_failure(error) {
                            Some(reason) => reason,
                            None => return Err(result.expect_err("checked error")),
                        },
                        Ok(_) => "本句翻译未完成：译文为空或超过大小上限".into(),
                    };
                    let retained = expected.target_language == spec.target_language
                        && expected.translation_source_hash.as_deref()
                            == Some(source_hash.as_str())
                        && !expected.translation.trim().is_empty();
                    if retained {
                        reasons.push(Some(format!(
                            "译文上下文复核未完成：已保留初译，未自动重发请求；{detail}"
                        )));
                    } else {
                        next.translation.clear();
                        next.translation_source_hash = None;
                        reasons.push(Some(detail));
                        summary.pending_translation_sentence_ids.push(id.clone());
                        progress.translation_failed = true;
                    }
                }
            }
            let mut lines = Vec::<String>::new();
            for reason in reasons.into_iter().flatten() {
                for line in reason.lines() {
                    if !line.is_empty() && !lines.iter().any(|old| old == line) {
                        lines.push(line.into());
                    }
                }
            }
            next.fallback_reason = (!lines.is_empty()).then(|| lines.join("\n"));
            let translated = !next.translation.is_empty();
            self.check_cancelled()?;
            if publish(CourseBatchAnalysisUpdate { expected, next })? {
                summary.published_sentence_ids.push(id.clone());
                if translated {
                    progress.translated += 1;
                }
            } else {
                summary.conflicted_sentence_ids.push(id.clone());
            }
            progress.translation(StageActivity::Running);
        }
        // All joined provider work has returned and each selected analysis has
        // either committed or explicitly conflicted. This settles only the
        // received-input prefix, not source EOF or processed-media adoption.
        self.check_cancelled()?;
        let published = summary.conflicted_sentence_ids.is_empty();
        progress.cleanup(if published && progress.cleanup == progress.total {
            StageActivity::Completed
        } else {
            StageActivity::Failed
        });
        progress.translation(
            if published
                && !progress.translation_failed
                && summary.pending_translation_sentence_ids.is_empty()
                && progress.translated == progress.total
            {
                StageActivity::Completed
            } else {
                StageActivity::Failed
            },
        );
        Ok(summary)
    }
    /// Build analyses and matching mute evidence without adopting any of them.
    /// The original review snapshot is the CAS baseline for later media publish.
    pub async fn prepare_course_candidate(
        &mut self,
        material_id: &str,
        spec: &CoursePreparationSpec,
    ) -> Result<PreparedCourseCandidate, AppError> {
        spec.validate().map_err(|e| AppError::Invalid(e.into()))?;
        self.check_cancelled()?;
        let expected = self
            .stores
            .materials
            .review_snapshot(material_id)?
            .ok_or_else(|| AppError::Invalid("course not found".into()))?;
        self.prepare_unpublished_batch(expected, spec).await
    }
    /// Shared draft kernel for an already-recorded but not-yet-published batch.
    /// No outer command UUID, live analysis write, media switch or seek occurs.
    pub async fn prepare_unpublished_batch(
        &mut self,
        expected: linewise_core::execution::MaterialReviewSnapshot,
        spec: &CoursePreparationSpec,
    ) -> Result<PreparedCourseCandidate, AppError> {
        spec.validate().map_err(|e| AppError::Invalid(e.into()))?;
        if spec.text_batch_recipe.is_some() {
            return self.prepare_existing_text_batch(expected, spec).await;
        }
        self.check_cancelled()?;
        let material_id = expected.material.material_id.clone();
        let ids = expected.material.sentence_ids();
        if expected.analyses.len() != ids.len()
            || expected.choices.len() != ids.len()
            || expected
                .choices
                .iter()
                .zip(&ids)
                .any(|(choice, id)| &choice.sentence_id != id)
            || expected
                .analyses
                .iter()
                .zip(&ids)
                .any(|(analysis, id)| analysis.as_ref().is_some_and(|a| &a.sentence_id != id))
        {
            return Err(AppError::Invalid(
                "unpublished batch snapshot identity changed".into(),
            ));
        }
        let scope = PreparationAnalysisScope::candidate(expected.clone());
        let course = self
            .prepare_course_material_inner(
                PreparationTarget {
                    material_id,
                    target_language: spec.target_language.clone(),
                    individual_verification: spec.batch_review.is_none(),
                },
                Some(spec.translation_recipe),
                scope.clone(),
                |_, _| Ok(()),
            )
            .await?;
        self.check_cancelled()?;
        let snapshot = scope.snapshot()?;
        let analyses = snapshot
            .analyses
            .iter()
            .cloned()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| AppError::Invalid("prepared candidate analysis missing".into()))?;
        let texts = expected
            .material
            .sentences
            .iter()
            .map(|s| s.raw_text.clone())
            .collect::<Vec<_>>();
        let original_ids = expected.material.sentence_ids();
        let mut original_analyses = Vec::with_capacity(analyses.len());
        for (index, sentence) in expected.material.sentences.iter().enumerate() {
            if expected.choices[index].restored || expected.choices[index].adopted_ungrounded {
                if let Some(existing) = &expected.analyses[index] {
                    original_analyses.push(existing.clone());
                    continue;
                }
            }
            let id = original_ids[index].clone();
            let hash = content_hash(sentence.raw_text.as_bytes());
            let context = context_from_texts(&texts, index);
            let key = self.preparation_translation_key(
                &expected.material.raw.lang,
                &spec.target_language,
                &sentence.raw_text,
                Some(&context),
            )?;
            let mut translation = self.stores.materials.translation(&key)?;
            if translation.is_none() {
                translation = expected.analyses[index]
                    .as_ref()
                    .filter(|a| {
                        a.target_language == spec.target_language
                            && a.translation_source_hash.as_deref() == Some(hash.as_str())
                            && !a.translation.is_empty()
                    })
                    .map(|a| a.translation.clone());
            }
            if expected.material.raw.lang == spec.target_language && translation.is_none() {
                translation = Some(sentence.raw_text.clone());
            }
            let mut reason = expected.analyses[index]
                .as_ref()
                .and_then(|a| a.fallback_reason.clone());
            // Audio fallback changes adoption, not the evidence of why an
            // optional enhancement failed. Keep this run's diagnostics too.
            if let Some(candidate_reason) = &analyses[index].fallback_reason {
                let mut lines = reason
                    .as_deref()
                    .unwrap_or_default()
                    .lines()
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                for line in candidate_reason.lines() {
                    if !line.is_empty() && !lines.iter().any(|old| old == line) {
                        lines.push(line.into());
                    }
                }
                reason = (!lines.is_empty()).then(|| lines.join("\n"));
            }
            if translation.is_none() && !spec.target_language.is_empty() {
                let notice = "本句翻译未完成：原文版本没有可复用初译，已保留原文原声";
                reason = Some(match reason {
                    Some(old) => format!("{old}\n{notice}"),
                    None => notice.into(),
                });
            }
            original_analyses.push(SentenceAnalysis {
                word_timing_policy: None,
                sentence_id: id,
                script: None,
                target_language: spec.target_language.clone(),
                translation_source_hash: translation.as_ref().map(|_| hash),
                translation: translation.unwrap_or_default(),
                fallback_reason: reason,
            });
        }
        let candidate = PreparedCourseCandidate {
            expected,
            analyses,
            course,
            mute_spans: candidate_mute_plan(&snapshot)?,
            original_analyses,
        };
        match &spec.batch_review {
            Some(review) => {
                crate::batch_review::review(self, candidate, review, &spec.target_language).await
            }
            None => Ok(candidate),
        }
    }
    pub async fn prepare_course(
        &mut self,
        request: PrepareCourseRequest,
        now_ms: i64,
    ) -> Result<crate::workspace::CourseView, AppError> {
        self.prepare_course_with_completion(request, now_ms, |_, _| Ok(()))
            .await
    }
    /// Rebuild changed media from retained PCM after text is durable, before
    /// finishing the same request. Failed media never requires another model call.
    pub async fn prepare_course_with_recipe(
        &mut self,
        request: PrepareCourseRequest,
        recipe: Option<PreparationTranslationRecipe>,
        now_ms: i64,
    ) -> Result<crate::workspace::CourseView, AppError> {
        self.prepare_course_with_recipe_and_completion(request, recipe, now_ms, |_, _| Ok(()))
            .await
    }
    pub async fn prepare_course_with_completion<F>(
        &mut self,
        request: PrepareCourseRequest,
        now_ms: i64,
        complete: F,
    ) -> Result<crate::workspace::CourseView, AppError>
    where
        F: FnOnce(&App, &crate::workspace::CourseView) -> Result<(), AppError>,
    {
        self.prepare_course_with_recipe_and_completion(request, None, now_ms, complete)
            .await
    }
    pub async fn prepare_course_with_recipe_and_completion<F>(
        &mut self,
        request: PrepareCourseRequest,
        recipe: Option<PreparationTranslationRecipe>,
        now_ms: i64,
        complete: F,
    ) -> Result<crate::workspace::CourseView, AppError>
    where
        F: FnOnce(&App, &crate::workspace::CourseView) -> Result<(), AppError>,
    {
        self.check_cancelled()?;
        if request.batch_review.is_some() || request.text_batch_recipe.is_some() {
            return Err(AppError::Invalid(
                "batch review requires candidate completion".into(),
            ));
        }
        if !valid_request_id(&request.request_id) || request.target_language.trim().is_empty() {
            return Err(AppError::Invalid(
                "request UUID v7 and target language required".into(),
            ));
        }
        let fingerprint = prepare_fingerprint(&request, recipe, self.provider.identity());
        if let IdemBegin::Replayed(bytes) = self.stores.idempotency.begin_processing(
            &request.request_id,
            &fingerprint,
            self.prepare_provider_identity(),
            None,
            now_ms,
        )? {
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        let result = self
            .prepare_course_material_inner(
                PreparationTarget {
                    material_id: request.material_id,
                    target_language: request.target_language,
                    individual_verification: true,
                },
                recipe,
                PreparationAnalysisScope::default(),
                complete,
            )
            .await?;
        self.stores.idempotency.finish(
            &request.request_id,
            &fingerprint,
            &serde_json::to_vec(&result).map_err(|e| AppError::Invalid(e.to_string()))?,
        )?;
        Ok(result)
    }
    /// New explicit preparation keeps the same outer receipt, while the caller
    /// adopts one reviewed text/media candidate atomically through its platform.
    pub async fn prepare_course_candidate_with_completion<F>(
        &mut self,
        request: PrepareCourseRequest,
        recipe: Option<PreparationTranslationRecipe>,
        now_ms: i64,
        complete: F,
    ) -> Result<crate::workspace::CourseView, AppError>
    where
        F: for<'a> FnOnce(&'a App, PreparedCourseCandidate) -> CandidateCompletion<'a>,
    {
        self.check_cancelled()?;
        if !valid_request_id(&request.request_id) {
            return Err(AppError::Invalid("request UUID v7 required".into()));
        }
        if request.batch_review.is_none() && request.text_batch_recipe.is_none() {
            return Err(AppError::Invalid(
                "new candidate completion requires an explicit candidate recipe".into(),
            ));
        }
        let spec = CoursePreparationSpec {
            target_language: request.target_language.clone(),
            translation_recipe: recipe.unwrap_or(PreparationTranslationRecipe::NeighborContextV1),
            batch_review: request.batch_review.clone(),
            text_batch_recipe: request.text_batch_recipe,
        };
        spec.validate().map_err(|e| AppError::Invalid(e.into()))?;
        let fingerprint = prepare_fingerprint(&request, recipe, self.provider.identity());
        if let IdemBegin::Replayed(bytes) = self.stores.idempotency.begin_processing(
            &request.request_id,
            &fingerprint,
            self.prepare_provider_identity(),
            None,
            now_ms,
        )? {
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        let candidate = self
            .prepare_course_candidate(&request.material_id, &spec)
            .await?;
        self.check_cancelled()?;
        let result = complete(self, candidate).await?;
        self.check_cancelled()?;
        self.stores.idempotency.finish(
            &request.request_id,
            &fingerprint,
            &serde_json::to_vec(&result).map_err(|e| AppError::Invalid(e.to_string()))?,
        )?;
        Ok(result)
    }
    /// Same sentence preparation body, with no new request UUID or outer receipt.
    /// The caller owns its already-admitted parent completion and media policy.
    async fn prepare_course_material_inner<F>(
        &mut self,
        request: PreparationTarget,
        recipe: Option<PreparationTranslationRecipe>,
        scope: PreparationAnalysisScope,
        complete: F,
    ) -> Result<crate::workspace::CourseView, AppError>
    where
        F: FnOnce(&App, &crate::workspace::CourseView) -> Result<(), AppError>,
    {
        let isolated_candidate = scope.candidate.is_some();
        let course = scope.course(self, &request.material_id)?;
        let material = scope
            .material(self, &request.material_id)?
            .ok_or_else(|| AppError::Invalid("course not found".into()))?;
        let expose_rewrite = self.active_processing_job()?.is_none_or(|job| {
            job.stage.is_none_or(|old| {
                linewise_core::processing_queue::stage_rank(old)
                    <= linewise_core::processing_queue::stage_rank(Stage::Rewrite)
            })
        });
        let mut progress = PreparationProgress {
            sink: self.processing_progress_sink(),
            total: material.sentences.len() as u64,
            individual_verification: request.individual_verification,
            translate_enabled: !request.target_language.is_empty(),
            cleanup: 0,
            translated: 0,
            verification_total: 0,
            verified: 0,
            verification_failed: false,
            translation_failed: false,
            context_failed: Default::default(),
        };
        progress.cleanup(StageActivity::Running);
        progress.translation(StageActivity::Waiting);
        progress.verification(StageActivity::Waiting);
        let mut prefetched_cleanup: PrefetchedCleanup = None;
        for (index, sentence) in material.sentences.iter().enumerate() {
            self.check_cancelled()?;
            let prepared_candidate = match prefetched_cleanup.take() {
                Some((prepared_index, result)) if prepared_index == index => Some(result?),
                Some(_) => {
                    return Err(AppError::Invalid("prefetched cleanup index changed".into()))
                }
                None => None,
            };
            let cleanup_already_counted = prepared_candidate.is_some();
            let id = course.sentences[index].sentence_id.clone();
            let choice = scope.choice(self, &id)?;
            let context = recipe
                .map(|_| self.preparation_context(&material, &course, index, &scope))
                .transpose()?;
            if expose_rewrite {
                self.emit(Event::TaskStageChanged {
                    stage: Stage::Rewrite,
                    percent: (index * 100 / material.sentences.len().max(1)) as u8,
                })?;
            }

            let existing = scope.analysis(self, &id)?;
            let original_translation = existing
                .as_ref()
                .filter(|a| {
                    isolated_candidate
                        && a.target_language == request.target_language
                        && !a.translation.is_empty()
                        && a.translation_source_hash.as_deref()
                            == Some(content_hash(sentence.raw_text.as_bytes()).as_str())
                })
                .map(|a| a.translation.clone());
            let placeholder_reason = existing
                .as_ref()
                .filter(|a| {
                    a.target_language.is_empty() || (isolated_candidate && a.script.is_none())
                })
                .and_then(|a| a.fallback_reason.clone());
            let mut retained_translation = None;
            let (accepted, fallback, cleaned) = if let Some(existing) = existing.filter(|a| {
                !a.target_language.is_empty()
                    && (!isolated_candidate
                        || a.script.is_some()
                        || choice.restored
                        || choice.adopted_ungrounded)
            }) {
                let cleaned = crate::review::selected_text(
                    &sentence.raw_text,
                    existing.script.as_ref(),
                    &choice,
                );
                if recipe.is_some()
                    && existing.target_language == request.target_language
                    && !existing.translation.trim().is_empty()
                    && existing.translation_source_hash.as_deref()
                        == Some(content_hash(cleaned.as_bytes()).as_str())
                {
                    retained_translation = Some(existing.translation.clone());
                }
                if !cleanup_already_counted {
                    progress.cleanup += 1;
                }
                progress.cleanup(StageActivity::Running);
                if existing.target_language == request.target_language
                    && (context.is_none()
                        || self
                            .stores
                            .materials
                            .translation(&self.preparation_translation_key(
                                &material.raw.lang,
                                &request.target_language,
                                &cleaned,
                                context.as_ref(),
                            )?)?
                            .as_deref()
                            == Some(existing.translation.as_str()))
                    && existing.translation_source_hash.as_deref()
                        == Some(content_hash(cleaned.as_bytes()).as_str())
                {
                    progress.translated += 1;
                    progress.translation(StageActivity::Running);
                    continue;
                }
                (existing.script, existing.fallback_reason, cleaned)
            } else {
                progress.cleanup(StageActivity::WaitingForProvider);
                let (accepted, fallback) = match prepared_candidate {
                    Some(candidate) => candidate,
                    None => {
                        self.cleanup_candidate(&material.raw.lang, sentence, &mut progress)
                            .await?
                    }
                };
                let fallback = match (placeholder_reason, fallback) {
                    (Some(old), Some(reason)) if old != reason => Some(format!("{old}\n{reason}")),
                    (Some(old), _) => Some(old),
                    (_, reason) => reason,
                };
                let cleaned =
                    crate::review::selected_text(&sentence.raw_text, accepted.as_ref(), &choice);
                if !cleanup_already_counted {
                    progress.cleanup += 1;
                }
                progress.cleanup(StageActivity::Running);
                (accepted, fallback, cleaned)
            };
            if request.target_language.is_empty() {
                scope.save(
                    self,
                    &SentenceAnalysis {
                        word_timing_policy: None,
                        sentence_id: id,
                        script: accepted,
                        target_language: String::new(),
                        translation: String::new(),
                        translation_source_hash: None,
                        fallback_reason: fallback,
                    },
                )?;
                continue;
            }
            progress.translation(StageActivity::Running);
            // A deliberate later preparation may finish this translation.
            // Retain cleanup warnings while replacing only our prior notice.
            let fallback = cleanup_fallback_only(fallback);

            let cache_key = self.preparation_translation_key(
                &material.raw.lang,
                &request.target_language,
                &cleaned,
                context.as_ref(),
            )?;
            let translation = if let Some(cached) = self.stores.materials.translation(&cache_key)? {
                Ok(cached)
            } else if material.raw.lang == request.target_language {
                Ok(cleaned.clone())
            } else {
                progress.translation(StageActivity::WaitingForProvider);
                let next_index = index + 1;
                let prefetch_next = recipe.is_some()
                    && next_index < material.sentences.len()
                    && scope
                        .analysis(self, &course.sentences[next_index].sentence_id)?
                        .is_none_or(|a| a.target_language.is_empty());
                let lookahead =
                    prefetch_next.then(|| (next_index, &material.sentences[next_index]));
                let (translation, cleanup) = self
                    .preparation_translate_with_cleanup(
                        &material.raw.lang,
                        &request.target_language,
                        &cleaned,
                        context.as_ref(),
                        lookahead,
                        &mut progress,
                    )
                    .await;
                prefetched_cleanup = cleanup;
                translation
            };
            let translation = match translation {
                Ok(value) if !value.trim().is_empty() && value.len() <= 64 * 1024 => Ok(value),
                Ok(_) => Err("本句翻译未完成：译文为空或超过大小上限，已保留原文原声".to_owned()),
                Err(error) => {
                    self.check_cancelled()?;
                    match optional_translation_failure(&error) {
                        Some(reason) => Err(reason),
                        None => return Err(error),
                    }
                }
            };
            let translation = match translation {
                Ok(value) => value,
                Err(reason) => {
                    if let Some(original) = original_translation {
                        let notice = format!(
                            "本句翻译未完成：清洗版译文不可用，已保留原文原声与初译；{reason}"
                        );
                        let reason = Some(match fallback {
                            Some(old) => format!("{old}\n{notice}"),
                            None => notice,
                        });
                        scope.save(
                            self,
                            &SentenceAnalysis {
                                word_timing_policy: None,
                                translation_source_hash: Some(content_hash(
                                    sentence.raw_text.as_bytes(),
                                )),
                                sentence_id: id.clone(),
                                script: None,
                                target_language: request.target_language.clone(),
                                translation: original,
                                fallback_reason: reason,
                            },
                        )?;
                        progress.translated += 1;
                        progress.translation(StageActivity::Running);
                        continue;
                    }
                    if let Some(previous) = retained_translation {
                        let reason =
                            format!("译文上下文复核未完成：已保留初译，未自动重发请求；{reason}");
                        let fallback_reason = Some(match fallback {
                            Some(old) => format!("{old}\n{reason}"),
                            None => reason,
                        });
                        scope.save(
                            self,
                            &SentenceAnalysis {
                                word_timing_policy: None,
                                translation_source_hash: Some(content_hash(cleaned.as_bytes())),
                                sentence_id: id.clone(),
                                script: accepted,
                                target_language: request.target_language.clone(),
                                translation: previous,
                                fallback_reason,
                            },
                        )?;
                        progress.translated += 1;
                        progress.verification_total += 1;
                        progress.verified += 1;
                        progress.verification_failed = true;
                        progress.context_failed.insert(id);
                        progress.translation(StageActivity::Running);
                        progress.verification(StageActivity::Running);
                        continue;
                    }
                    let fallback_reason = match fallback {
                        Some(previous) => format!("{previous}\n{reason}"),
                        None => reason,
                    };
                    // No success cache or translated-source claim for an absent
                    // translation. Keep this sentence's text/audio on its original
                    // version; other sentences can still finish preparation.
                    scope.save(
                        self,
                        &SentenceAnalysis {
                            word_timing_policy: None,
                            translation_source_hash: None,
                            sentence_id: id,
                            script: None,
                            target_language: request.target_language.clone(),
                            translation: String::new(),
                            fallback_reason: Some(fallback_reason),
                        },
                    )?;
                    progress.translation_failed = true;
                    progress.translation(StageActivity::Running);
                    continue;
                }
            };
            let translation = self
                .stores
                .materials
                .save_translation(&cache_key, &translation)?;
            scope.save(
                self,
                &SentenceAnalysis {
                    word_timing_policy: None,
                    translation_source_hash: Some(content_hash(cleaned.as_bytes())),
                    sentence_id: id,
                    script: accepted,
                    target_language: request.target_language.clone(),
                    translation,
                    fallback_reason: fallback,
                },
            )?;
            progress.translated += 1;
            progress.translation(StageActivity::Running);
        }
        if recipe.is_some() {
            self.revise_translation_context(
                &material,
                &course,
                &request.target_language,
                &mut progress,
                &scope,
            )
            .await?;
        }
        progress.cleanup(StageActivity::Completed);
        progress.verification(if progress.verification_failed {
            StageActivity::Failed
        } else {
            StageActivity::Completed
        });
        progress.translation(if progress.translation_failed {
            StageActivity::Failed
        } else {
            StageActivity::Completed
        });
        if expose_rewrite {
            self.emit(Event::TaskStageChanged {
                stage: Stage::Rewrite,
                percent: 100,
            })?;
        }

        self.emit(Event::TaskStageChanged {
            stage: Stage::Translate,
            percent: 100,
        })?;
        if !isolated_candidate {
            self.invalidate_playback(&request.material_id)?;
        }
        self.check_cancelled()?;
        let result = scope.course(self, &request.material_id)?;
        complete(self, &result)?;
        self.check_cancelled()?;
        // Media completion can atomically retain original text/audio instead
        // of a failed optional enhancement. The receipt must describe that
        // durable result, not the candidate passed to the callback.
        let result = scope.course(self, &request.material_id)?;
        Ok(result)
    }
}
#[cfg(test)]
mod translation_context_tests {
    use super::*;
    #[test]
    fn context_is_one_neighbor_each_side_and_never_truncates_target_text() {
        let texts = vec![
            "甲".repeat(900),
            "source must remain intact".into(),
            "乙".repeat(900),
            "unrelated fourth sentence".into(),
        ];
        let c = context_from_texts(&texts, 1);
        assert_eq!(c.before.chars().count(), 800);
        assert_eq!(c.after.chars().count(), 800);
        assert_eq!(texts[1], "source must remain intact");
        assert!(!c.after.contains("unrelated"));
    }
}
