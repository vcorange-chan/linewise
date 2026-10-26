//! 两端共用的课程查询、听写、复习命令及 UI 投影。UI 不接触 FSRS 内部参数。
use crate::{App, AppError};
use linewise_core::{
    cachekey::content_hash,
    execution::valid_request_id,
    fsrs::{self, Rating},
    learning::SentenceCard,
    ports::LearningMutation,
    practice::PracticeEvent,
    scoring::{self, ScoreOutcome},
    segmentation::SentenceId,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DictationRequest {
    pub request_id: String,
    pub material_id: String,
    pub sentence_id: String,
    pub input: String,
    pub composition_active: bool,
    pub now_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RatingRequest {
    pub request_id: String,
    pub material_id: String,
    pub sentence_id: String,
    pub rating: Rating,
    pub now_ms: i64,
    #[serde(default, skip_serializing_if = "is_zero_offset")]
    pub utc_offset_minutes: i16,
}
fn is_zero_offset(value: &i16) -> bool {
    *value == 0
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetLearningSettingsRequest {
    pub request_id: String,
    pub desired_retention: f32,
    pub now_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_coverage: Option<linewise_core::execution::NativeSentenceCoverageSummary>,
    #[serde(default)]
    pub display_name: String,
    pub reading_only: bool,
    pub material_id: String,
    pub language: String,
    pub sentence_count: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceView {
    pub restored: bool,
    pub adopted_ungrounded: bool,
    pub has_ungrounded: bool,
    pub fallback_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback_bounds: Option<linewise_core::acoustic_boundary::TimeRange>,
    /// Shared risk projection; diagnostic presence alone is not a warning.
    #[serde(default)]
    pub review_reason: Option<String>,
    #[serde(default)]
    pub information: Option<String>,
    pub diff: Vec<linewise_core::guard::TokenDiff>,
    pub sentence_id: String,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    pub raw_text: String,
    pub clean_text: String,
    #[serde(default)]
    pub raw_text_spans: Vec<linewise_core::playback_text::TimedTextSpan>,
    #[serde(default)]
    pub clean_text_spans: Vec<linewise_core::playback_text::TimedTextSpan>,
    pub translation: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_coverage: Option<linewise_core::execution::NativeSentenceCoverageSummary>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub display_name: String,
    pub reading_only: bool,
    pub reading_notice: Option<String>,
    pub material_id: String,
    pub language: String,
    pub sentences: Vec<SentenceView>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewEntry {
    pub material_id: String,
    pub sentence_id: String,
    pub due_at: i64,
    pub is_new: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum WorkspaceCommand {
    SentenceStructureDraft(crate::sentence_structure::StructureReference),
    SentenceStructureAdjust(crate::sentence_structure::AdjustStructureRequest),
    SentenceStructurePreview(crate::sentence_structure::PreviewStructureRequest),
    SentenceStructureSave(crate::sentence_structure::SaveStructureRequest),
    SentenceBoundaryDraft(crate::manual_playback_bounds::SentenceBoundaryReference),
    SentenceBoundaryAdjust(crate::manual_playback_bounds::AdjustSentenceBoundaryRequest),
    SentenceBoundaryPreview {
        draft: crate::manual_playback_bounds::SentenceBoundaryDraft,
    },
    SentenceBoundarySave(crate::manual_playback_bounds::SaveSentenceBoundaryRequest),
    SetStudyLimits(crate::study::SetStudyLimitsRequest),
    ReviewQueueSummary {
        now_ms: i64,
        #[serde(default)]
        utc_offset_minutes: i16,
    },
    SavePlayback(crate::playback::SavePlaybackRequest),
    LearningSettings {},
    SetLearningSettings(SetLearningSettingsRequest),
    Review(crate::review::ReviewRequest),
    EventsSince {
        seq: u64,
    },
    Playback {
        material_id: String,
        intent: crate::playback::PlaybackIntent,
    },
    Library {},
    RemoveCourse(linewise_core::course_deletion::RemoveMyCourseRequest),
    RenameCourse {
        material_id: String,
        display_name: String,
    },
    Course {
        material_id: String,
    },
    Dictation(DictationRequest),
    Rate(RatingRequest),
    ReviewQueue {
        now_ms: i64,
        #[serde(default)]
        utc_offset_minutes: i16,
    },
    Export {
        material_id: String,
    },
}
fn seed_card(id: &str, now: i64) -> SentenceCard {
    SentenceCard {
        sentence_id: id.into(),
        due_at: now,
        stability: 0.0,
        difficulty: 0.0,
        reps: 0,
        lapses: 0,
        last_review_at: 0,
        updated_at: now,
    }
}
pub(crate) fn valid_command(id: &str, now: i64) -> Result<(), AppError> {
    if !valid_request_id(id) || !(0..=253_402_214_400_000).contains(&now) {
        return Err(AppError::Invalid(
            "valid request UUID v7 and timestamp required".into(),
        ));
    }
    Ok(())
}
const COARSE_BOUNDARY_REVIEW: &str =
    "本段按原始范围保留为粗块，句界或逐词定位待确认；仍可播放原始范围。";
#[cfg(test)]
const NORMAL_PROCESSING_INFORMATION: &str =
    "程序保留完整句切点；组级脚本/译文未拆贴，按新句单元批量补处理。";
#[cfg(test)]
const REVIEW_RESCUE_INFORMATION_PREFIX: &str = "主处理候选未采用，已采用独立核对的完整原文计划；";
fn sentence_diagnostics(
    sentence: &linewise_core::Sentence,
    analysis: Option<&linewise_core::execution::SentenceAnalysis>,
    selected_text: &str,
    has_ungrounded: bool,
) -> (Option<String>, Option<String>, Option<String>) {
    let existing = analysis.and_then(|a| a.fallback_reason.clone());
    // Retain the original diagnostic projection for compatibility/audit details.
    let saved = if sentence.fidelity == linewise_core::SplitFidelity::Degraded {
        Some(existing.map_or_else(
            || COARSE_BOUNDARY_REVIEW.into(),
            |r| format!("{COARSE_BOUNDARY_REVIEW}\n{r}"),
        ))
    } else {
        existing
    };
    let mut review = Vec::<String>::new();
    let mut information = Vec::<String>::new();
    for line in saved
        .as_deref()
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        // Persisted fallback text describes processing history, not a current
        // defect in the usable course. Keep it accessible without requiring
        // the learner to review every unused proposal or retained coarse block.
        if !information.iter().any(|old| old == line) {
            information.push(line.into());
        }
    }

    if has_ungrounded {
        review.push("文字建议尚未核对到原音；采纳不会改变音频证据。".into());
    }
    if analysis.is_some_and(|a| {
        !a.target_language.is_empty()
            && (a.translation.trim().is_empty()
                || a.translation_source_hash.as_deref()
                    != Some(content_hash(selected_text.as_bytes()).as_str()))
    }) {
        review.push("本句译文未完成或与当前正文版本不符；原文原声仍可使用。".into());
    }
    let join = |parts: Vec<String>| (!parts.is_empty()).then(|| parts.join("\n"));
    (saved, join(review), join(information))
}
pub(crate) fn course_from_snapshot(
    snapshot: &linewise_core::execution::MaterialReviewSnapshot,
) -> Result<CourseView, AppError> {
    let material = &snapshot.material;
    if snapshot.analyses.len() != material.sentences.len()
        || snapshot.choices.len() != material.sentences.len()
    {
        return Err(AppError::Invalid("incomplete review snapshot".into()));
    }
    let sentences = material
        .sentences
        .iter()
        .zip(material.sentence_ids())
        .enumerate()
        .map(|(index, (sentence, id))| {
            let analysis = snapshot.analyses[index].as_ref();
            let choice = &snapshot.choices[index];
            let clean_text = crate::review::selected_text(
                &sentence.raw_text,
                analysis.and_then(|a| a.script.as_ref()),
                choice,
            );
            let has_ungrounded = analysis
                .and_then(|a| a.script.as_ref())
                .is_some_and(|script| script.ops.iter().any(|op| op.grounded == Some(false)));
            let mut diagnostics =
                sentence_diagnostics(sentence, analysis, &clean_text, has_ungrounded);
            if choice
                .playback_bounds
                .as_ref()
                .is_some_and(|b| !b.matches(&material.source_hash, sentence))
            {
                let notice = "原始材料已变化，旧手调播放范围未采用；请重新核对句界。";
                diagnostics.1 = Some(
                    diagnostics
                        .1
                        .map_or_else(|| notice.into(), |r| format!("{r}\n{notice}")),
                );
            }
            SentenceView {
                restored: choice.restored,
                adopted_ungrounded: choice.adopted_ungrounded,
                has_ungrounded: analysis
                    .and_then(|a| a.script.as_ref())
                    .is_some_and(|script| script.ops.iter().any(|op| op.grounded == Some(false))),
                fallback_reason: diagnostics.0,
                playback_bounds: choice
                    .playback_bounds
                    .as_ref()
                    .filter(|b| b.matches(&material.source_hash, sentence))
                    .map(|b| b.playback),
                review_reason: diagnostics.1,
                information: diagnostics.2,
                diff: analysis
                    .and_then(|a| a.script.as_ref())
                    .map(|script| linewise_core::guard::token_diff(&sentence.raw_text, script))
                    .unwrap_or_default(),
                sentence_id: id,
                start_ms: Some(sentence.start_ms),
                end_ms: Some(sentence.end_ms),
                raw_text: sentence.raw_text.clone(),
                raw_text_spans: linewise_core::playback_text::timed_text(
                    sentence,
                    &sentence.raw_text,
                    None,
                    false,
                ),
                clean_text_spans: linewise_core::playback_text::timed_text(
                    sentence,
                    &clean_text,
                    analysis.and_then(|a| a.script.as_ref()),
                    choice.adopted_ungrounded,
                ),
                translation: analysis
                    .filter(|a| {
                        a.translation_source_hash.as_deref()
                            == Some(content_hash(clean_text.as_bytes()).as_str())
                    })
                    .map(|a| a.translation.clone()),
                clean_text,
            }
        })
        .collect();
    Ok(CourseView {
        source_coverage: None,
        display_name: String::new(),
        reading_only: false,
        reading_notice: None,
        material_id: material.material_id.clone(),
        language: material.raw.lang.clone(),
        sentences,
    })
}
impl App {
    pub fn learning_settings(&self) -> Result<linewise_core::learning::LearningSettings, AppError> {
        Ok(self.stores.learning.settings()?)
    }
    pub fn set_learning_settings(
        &self,
        request: SetLearningSettingsRequest,
    ) -> Result<linewise_core::learning::LearningSettings, AppError> {
        valid_command(&request.request_id, request.now_ms)?;
        linewise_core::learning::LearningSettings::new(request.desired_retention)
            .map_err(|e| AppError::Invalid(e.to_string()))?;
        let fingerprint = content_hash(
            &serde_json::to_vec(&request).map_err(|e| AppError::Invalid(e.to_string()))?,
        );
        if let linewise_core::ports::IdemBegin::Replayed(bytes) =
            self.stores
                .idempotency
                .begin(&request.request_id, &fingerprint, request.now_ms)?
        {
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        let settings = self
            .learning_settings()?
            .with_retention(request.desired_retention)
            .map_err(|e| AppError::Invalid(e.to_string()))?;
        Ok(self
            .stores
            .learning
            .save_settings(&request.request_id, &fingerprint, &settings)?)
    }
    pub fn library(&self) -> Result<Vec<CourseSummary>, AppError> {
        let mut library: Vec<_> = self
            .stores
            .materials
            .list()?
            .iter()
            .filter(|m| !m.sentences.is_empty())
            .map(|m| CourseSummary {
                source_coverage: None,
                display_name: String::new(),
                reading_only: false,
                material_id: m.material_id.clone(),
                language: m.raw.lang.clone(),
                sentence_count: m.sentences.len(),
            })
            .collect();
        let material_ids: std::collections::BTreeSet<_> =
            library.iter().map(|m| m.material_id.clone()).collect();
        for draft in self.stores.materials.list_reading()? {
            if !material_ids.contains(&draft.material_id) {
                library.push(CourseSummary {
                    source_coverage: None,
                    display_name: String::new(),
                    reading_only: true,
                    material_id: draft.material_id,
                    language: draft.language,
                    sentence_count: draft.sentences.len(),
                });
            }
        }
        library.sort_by(|a, b| a.material_id.cmp(&b.material_id));
        for (index, course) in library.iter_mut().enumerate() {
            course.source_coverage = self
                .stores
                .materials
                .course_provenance(&course.material_id)?
                .map(|p| p.summary());
            course.display_name = self
                .stores
                .materials
                .display_name(&course.material_id)?
                .unwrap_or_else(|| format!("课程{}", index + 1));
        }
        Ok(library)
    }
    pub fn rename_course(
        &self,
        id: &str,
        display_name: &str,
    ) -> Result<serde_json::Value, AppError> {
        let name = linewise_core::processing_queue::normalize_display_name(display_name)
            .map_err(|e| AppError::Invalid(e.into()))?;
        let display_name = self.stores.materials.rename_course(id, &name)?;
        Ok(serde_json::json!({"material_id":id,"display_name":display_name}))
    }
    pub fn course(&self, id: &str) -> Result<CourseView, AppError> {
        let snapshot = match self.stores.materials.review_snapshot(id)? {
            Some(snapshot) => snapshot,
            None => {
                let draft = self
                    .stores
                    .materials
                    .get_reading(id)?
                    .ok_or_else(|| AppError::Invalid("course not found".into()))?;
                return Ok(CourseView {
                    source_coverage: None,
                    display_name: self
                        .stores
                        .materials
                        .display_name(id)?
                        .unwrap_or_else(|| "课程".into()),
                    reading_only: true,
                    reading_notice: Some(
                        if draft.reason == linewise_core::execution::ReadingReason::SentenceSource {
                            "这里保留全部原文；可播放内容另存为句级课程，未对齐部分仍可在此阅读。"
                                .into()
                        } else {
                            "尚无可靠的音频定位，当前为阅读稿。原文已保留，可配置对齐后重新处理。"
                                .into()
                        },
                    ),
                    material_id: draft.material_id.clone(),
                    language: draft.language,
                    sentences: draft
                        .sentences
                        .into_iter()
                        .enumerate()
                        .map(|(index, text)| SentenceView {
                            restored: false,
                            adopted_ungrounded: false,
                            has_ungrounded: false,
                            fallback_reason: None,
                            playback_bounds: None,
                            review_reason: None,
                            information: None,
                            diff: vec![],
                            sentence_id: format!("reading:{}:{index}", draft.material_id),
                            start_ms: None,
                            end_ms: None,
                            raw_text: text.clone(),
                            clean_text: text,
                            raw_text_spans: vec![],
                            clean_text_spans: vec![],
                            translation: None,
                        })
                        .collect(),
                });
            }
        };
        self.named_course(course_from_snapshot(&snapshot)?)
    }
    /// Names are live presentation metadata, never immutable review receipts.
    pub(crate) fn named_course(&self, mut course: CourseView) -> Result<CourseView, AppError> {
        course.source_coverage = self
            .stores
            .materials
            .course_provenance(&course.material_id)?
            .map(|p| p.summary());
        if let Some(coverage) = &course.source_coverage {
            course.reading_notice = Some(format!(
                "{}/{}句可播放，含{}个粗块；{}句待对齐。完整原文保留在原稿中；逐词时间未核定。",
                coverage.playable_source_sentence_count,
                coverage.source_sentence_count,
                coverage.coarse_unit_count,
                coverage.source_sentence_count - coverage.playable_source_sentence_count
            ));
        }
        course.display_name = self
            .stores
            .materials
            .display_name(&course.material_id)?
            .unwrap_or_else(|| "课程".into());
        Ok(course)
    }
    fn sentence(
        &self,
        material: &str,
        id: &str,
    ) -> Result<(linewise_core::Sentence, String), AppError> {
        let view = self.course(material)?;
        let index = view
            .sentences
            .iter()
            .position(|s| s.sentence_id == id)
            .ok_or_else(|| AppError::Invalid("sentence not in course".into()))?;
        let mut sentence = self
            .material(material)?
            .ok_or_else(|| AppError::Invalid("course not found".into()))?
            .sentences[index]
            .clone();
        sentence.raw_text = view.sentences[index].clean_text.clone();
        Ok((sentence, view.language))
    }
    pub fn submit_dictation(&self, request: DictationRequest) -> Result<ScoreOutcome, AppError> {
        valid_command(&request.request_id, request.now_ms)?;
        if request.input.chars().count() > 8192 {
            return Err(AppError::Invalid("dictation input too long".into()));
        }
        let fingerprint = content_hash(
            &serde_json::to_vec(&request).map_err(|e| AppError::Invalid(e.to_string()))?,
        );
        if let Some(bytes) = self
            .stores
            .learning
            .result(&request.request_id, &fingerprint)?
        {
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        let (sentence, language) = self.sentence(&request.material_id, &request.sentence_id)?;
        let normalization: &dyn scoring::NormalizeRule =
            match language.split('-').next().unwrap_or("") {
                "en" => &scoring::EnNormalize,
                "zh" => &scoring::ZhNormalize,
                _ => {
                    return Err(AppError::Invalid(
                        "dictation currently supports English and Chinese".into(),
                    ))
                }
            };
        let original = self
            .course(&request.material_id)?
            .sentences
            .into_iter()
            .find(|s| s.sentence_id == request.sentence_id)
            .ok_or_else(|| AppError::Invalid("sentence not in course".into()))?;
        let choice = self.sentence_choice(&request.sentence_id)?;
        let exempt = if choice.restored {
            vec![]
        } else {
            self.stores
                .materials
                .analysis(&request.sentence_id)?
                .and_then(|a| a.script)
                .map(|script| {
                    scoring::exempt_words_selected(
                        &original.raw_text,
                        &script,
                        choice.adopted_ungrounded,
                    )
                })
                .unwrap_or_default()
        };
        let outcome = scoring::score(
            &SentenceId(request.sentence_id.clone()),
            &sentence,
            &request.input,
            normalization,
            &exempt,
            request.composition_active,
        );
        let ScoreOutcome::Scored(scored) = &outcome else {
            return Ok(outcome);
        };
        let expected = self.stores.learning.card(&request.sentence_id)?;
        let next = if scored.has_wrong() && expected.is_none() {
            Some(seed_card(&request.sentence_id, request.now_ms))
        } else {
            expected.clone()
        };
        let old_words = self.stores.learning.wrong_words(&request.sentence_id)?;
        let mut unique = std::collections::BTreeSet::new();
        let words = scored
            .wrong_words()
            .into_iter()
            .filter(|w| unique.insert((*w).to_owned()))
            .map(|word| {
                old_words
                    .iter()
                    .find(|w| w.word == word)
                    .map(fsrs::bump_wrong_word)
                    .unwrap_or_else(|| {
                        fsrs::new_wrong_word(&request.sentence_id, word, request.now_ms)
                    })
            })
            .collect();
        let bytes = serde_json::to_vec(&outcome).map_err(|e| AppError::Invalid(e.to_string()))?;
        let event = PracticeEvent {
            event_id: request.request_id.clone(),
            device_id: "local".into(),
            local_seq: request.now_ms as u64,
            material_id: request.material_id,
            sentence_id: request.sentence_id,
            kind: "dictation".into(),
            payload: serde_json::to_string(&outcome)
                .map_err(|e| AppError::Invalid(e.to_string()))?,
            client_ts: request.now_ms,
            server_seq: None,
        };
        let persisted = self.stores.learning.commit(
            &LearningMutation {
                study: None,
                event,
                result: bytes,
                expected_card: expected,
                next_card: next,
                wrong_words: words,
            },
            &fingerprint,
        )?;
        serde_json::from_slice(&persisted).map_err(|e| AppError::Invalid(e.to_string()))
    }
    pub fn rate(&self, request: RatingRequest) -> Result<ReviewEntry, AppError> {
        valid_command(&request.request_id, request.now_ms)?;
        let day_id = linewise_core::study::study_day_id(request.now_ms, request.utc_offset_minutes)
            .map_err(|e| AppError::Invalid(e.into()))?;
        let fingerprint = content_hash(
            &serde_json::to_vec(&request).map_err(|e| AppError::Invalid(e.to_string()))?,
        );
        if let Some(bytes) = self
            .stores
            .learning
            .result(&request.request_id, &fingerprint)?
        {
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        self.sentence(&request.material_id, &request.sentence_id)?;
        let expected = self.stores.learning.card(&request.sentence_id)?;
        let admission = linewise_core::study::StudyAdmission {
            day_id,
            is_new: expected.as_ref().is_none_or(|c| c.reps == 0),
        };
        if expected
            .as_ref()
            .is_some_and(|c| c.last_review_at > request.now_ms || c.reps == u32::MAX)
        {
            return Err(AppError::Invalid(
                "review clock is older than saved review".into(),
            ));
        }
        let parameters = self.learning_settings()?.fsrs_params();
        let next = parameters
            .schedule(
                &expected
                    .clone()
                    .unwrap_or_else(|| seed_card(&request.sentence_id, request.now_ms)),
                request.rating,
                request.now_ms,
            )
            .card;
        let entry = ReviewEntry {
            material_id: request.material_id.clone(),
            sentence_id: request.sentence_id.clone(),
            due_at: next.due_at,
            is_new: false,
        };
        let bytes = serde_json::to_vec(&entry).map_err(|e| AppError::Invalid(e.to_string()))?;
        let event = PracticeEvent {
            event_id: request.request_id.clone(),
            device_id: "local".into(),
            local_seq: request.now_ms as u64,
            material_id: request.material_id,
            sentence_id: request.sentence_id,
            kind: "srs_rating".into(),
            payload: serde_json::json!({"schema_version":1,"rating":request.rating,"fsrs_params":parameters,"study_day_id":day_id,"utc_offset_minutes":request.utc_offset_minutes}).to_string(),
            client_ts: request.now_ms,
            server_seq: None,
        };
        let persisted = self.stores.learning.commit(
            &LearningMutation {
                study: Some(admission),
                event,
                result: bytes,
                expected_card: expected,
                next_card: Some(next),
                wrong_words: vec![],
            },
            &fingerprint,
        )?;
        serde_json::from_slice(&persisted).map_err(|e| AppError::Invalid(e.to_string()))
    }
    pub fn review_queue(&self, now: i64) -> Result<Vec<ReviewEntry>, AppError> {
        Ok(self.review_queue_summary(now, 0)?.entries)
    }
    pub fn workspace_command(&self, json: &str) -> Result<String, AppError> {
        let command: WorkspaceCommand =
            serde_json::from_str(json).map_err(|e| AppError::Invalid(e.to_string()))?;
        let value = match command {
            WorkspaceCommand::SentenceStructureDraft(request) => {
                serde_json::to_value(self.sentence_structure_draft(request)?)
            }
            WorkspaceCommand::SentenceStructureAdjust(request) => {
                serde_json::to_value(self.adjust_sentence_structure(request)?)
            }
            WorkspaceCommand::SentenceStructurePreview(request) => {
                serde_json::to_value(self.preview_sentence_structure(request)?)
            }
            WorkspaceCommand::SentenceStructureSave(request) => {
                serde_json::to_value(self.save_sentence_structure(request)?)
            }
            WorkspaceCommand::SentenceBoundaryDraft(request) => {
                serde_json::to_value(self.sentence_boundary_draft(request)?)
            }
            WorkspaceCommand::SentenceBoundaryAdjust(request) => {
                serde_json::to_value(self.adjust_sentence_boundary(request)?)
            }
            WorkspaceCommand::SentenceBoundaryPreview { draft } => {
                serde_json::to_value(self.preview_sentence_boundary(draft)?)
            }
            WorkspaceCommand::SentenceBoundarySave(request) => {
                serde_json::to_value(self.save_sentence_boundary(request)?)
            }
            WorkspaceCommand::SetStudyLimits(request) => {
                serde_json::to_value(self.set_study_limits(request)?)
            }
            WorkspaceCommand::ReviewQueueSummary {
                now_ms,
                utc_offset_minutes,
            } => serde_json::to_value(self.review_queue_summary(now_ms, utc_offset_minutes)?),
            WorkspaceCommand::SavePlayback(request) => {
                serde_json::to_value(self.save_playback(request)?)
            }
            WorkspaceCommand::LearningSettings {} => {
                serde_json::to_value(self.learning_settings()?)
            }
            WorkspaceCommand::SetLearningSettings(request) => {
                serde_json::to_value(self.set_learning_settings(request)?)
            }
            WorkspaceCommand::Review(request) => {
                serde_json::to_value(self.review_sentence(request)?)
            }
            WorkspaceCommand::EventsSince { seq } => serde_json::to_value(self.events_since(seq)),
            WorkspaceCommand::Playback {
                material_id,
                intent,
            } => serde_json::to_value(self.playback(&material_id, intent)?),
            WorkspaceCommand::RenameCourse {
                material_id,
                display_name,
            } => serde_json::to_value(self.rename_course(&material_id, &display_name)?),
            WorkspaceCommand::Library {} => serde_json::to_value(self.library()?),
            WorkspaceCommand::RemoveCourse(request) => {
                serde_json::to_value(self.remove_my_course(request)?)
            }
            WorkspaceCommand::Course { material_id } => {
                serde_json::to_value(self.course(&material_id)?)
            }
            WorkspaceCommand::Dictation(request) => {
                serde_json::to_value(self.submit_dictation(request)?)
            }
            WorkspaceCommand::Rate(request) => serde_json::to_value(self.rate(request)?),
            WorkspaceCommand::ReviewQueue {
                now_ms,
                utc_offset_minutes,
            } => serde_json::to_value(
                self.review_queue_summary(now_ms, utc_offset_minutes)?
                    .entries,
            ),
            WorkspaceCommand::Export { material_id } => {
                serde_json::to_value(self.course(&material_id)?)
            }
        }
        .map_err(|e| AppError::Invalid(e.to_string()))?;
        serde_json::to_string(&value).map_err(|e| AppError::Invalid(e.to_string()))
    }
}

#[cfg(test)]
mod review_projection_tests {
    use super::*;
    use linewise_core::{execution::SentenceAnalysis, SplitFidelity, SubtitleCue};
    fn sentence() -> linewise_core::Sentence {
        linewise_core::segment_cues(
            &[SubtitleCue {
                id: 0,
                start_ms: 100,
                end_ms: 2100,
                text: "A complete sentence.".into(),
                words: vec![],
                end_estimated: false,
            }],
            &[vec![0]],
        )
        .unwrap()
        .remove(0)
    }
    fn analysis(reason: &str) -> SentenceAnalysis {
        SentenceAnalysis {
            word_timing_policy: None,
            sentence_id: "fixture".into(),
            script: None,
            target_language: "zh".into(),
            translation: "完整译文".into(),
            translation_source_hash: Some(content_hash(b"A complete sentence.")),
            fallback_reason: Some(reason.into()),
        }
    }
    #[test]
    fn absent_word_times_alone_and_successful_processing_do_not_invent_a_finding() {
        let sentence = sentence();
        assert_eq!(sentence.fidelity, SplitFidelity::Evidenced);
        assert!(sentence.words.is_empty());
        assert!(
            sentence_diagnostics(&sentence, None, &sentence.raw_text, false)
                .1
                .is_none()
        );
        let a = analysis(NORMAL_PROCESSING_INFORMATION);
        let before = serde_json::to_vec(&(&sentence, &a)).unwrap();
        let (saved, review, information) =
            sentence_diagnostics(&sentence, Some(&a), &sentence.raw_text, false);
        assert!(review.is_none());
        assert_eq!(information.as_deref(), Some(NORMAL_PROCESSING_INFORMATION));
        assert_eq!(saved, a.fallback_reason);
        assert_eq!(serde_json::to_vec(&(&sentence, &a)).unwrap(), before);
    }
    #[test]
    fn processing_fallbacks_are_information_but_missing_translation_remains_red() {
        let mut s = sentence();
        let reason = format!("{REVIEW_RESCUE_INFORMATION_PREFIX}response_format：原始响应已保存");
        let mut a = analysis(&reason);
        let before = serde_json::to_vec(&a).unwrap();
        let (_, review, information) = sentence_diagnostics(&s, Some(&a), &s.raw_text, false);
        assert!(review.is_none());
        assert_eq!(information.as_deref(), Some(reason.as_str()));
        assert_eq!(serde_json::to_vec(&a).unwrap(), before);
        s.fidelity = SplitFidelity::Degraded;
        a.translation.clear();
        a.translation_source_hash = None;
        let (_, review, information) = sentence_diagnostics(&s, Some(&a), &s.raw_text, false);
        let review = review.unwrap();
        assert!(!review.contains(COARSE_BOUNDARY_REVIEW));
        assert!(review.contains("译文未完成"));
        assert!(!review.contains(REVIEW_RESCUE_INFORMATION_PREFIX));
        assert!(information.unwrap().contains(COARSE_BOUNDARY_REVIEW));
        let failed = analysis("批次核对未完成：已保留主处理的原文计划与译文；result_unknown");
        let (_, review, information) =
            sentence_diagnostics(&sentence(), Some(&failed), &sentence().raw_text, false);
        assert!(review.is_none());
        assert!(information.unwrap().contains("批次核对未完成"));
    }
    #[test]
    fn current_translation_and_ungrounded_findings_are_separate_from_history() {
        let mut sentence = sentence();
        sentence.fidelity = SplitFidelity::Degraded;
        let mut a = analysis(&format!(
            "{}\n本句联合清洗与关联译文未采用：编辑格式未通过。",
            NORMAL_PROCESSING_INFORMATION
        ));
        a.translation.clear();
        a.translation_source_hash = None;
        let (_, review, information) =
            sentence_diagnostics(&sentence, Some(&a), &sentence.raw_text, true);
        let review = review.unwrap();
        assert!(!review.contains("编辑格式未通过"));
        assert!(review.contains("译文未完成或与当前正文版本不符"));
        assert!(review.contains("文字建议尚未核对到原音"));
        assert!(!review.contains(NORMAL_PROCESSING_INFORMATION));
        assert!(information.unwrap().contains(NORMAL_PROCESSING_INFORMATION));
        // Retained coarse ranges and unfinished optional cleanup are usable
        // results, not mandatory learner review tasks.
        for reason in [
            COARSE_BOUNDARY_REVIEW,
            "该源范围的核对候选不可采用，保留主处理的完整句、正文及对应译文",
            "清洗目标声音定位未完成，保留原声；目标词仍缺少足够证据，不借用邻词的时间",
            "V6 translation unavailable for adopted text",
            "完整原文与粗句范围保留；内部词时间或完整句界待核对，未按长度强拆。",
            "句级原文原声范围已保留供学习；内部安全切点或完整句界证据待核对，未按长度强拆。",
        ] {
            let a = analysis(reason);
            let (_, review, information) =
                sentence_diagnostics(&sentence, Some(&a), &sentence.raw_text, false);
            assert!(review.is_none());
            assert!(information.unwrap().contains(reason));
        }
        // Unknown historical wording also stays in the processing record; a new
        // provider message cannot invent a mandatory learner review task.
        let a = analysis("跨窗尾部尚未确认，保留完整粗范围，不强拆或漏掉尾cue");
        let (_, review, information) =
            sentence_diagnostics(&sentence, Some(&a), &sentence.raw_text, false);
        assert!(review.is_none());
        assert!(information.unwrap().contains("跨窗尾部尚未确认"));
    }
}
