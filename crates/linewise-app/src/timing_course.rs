//! Original-text sentence listening content from an already validated plan.
//! Publication and its provenance receipt must be committed together by storage.
use crate::AppError;
use linewise_core::{
    cachekey::content_hash,
    execution::{Material, ReadingDraft, SentenceAnalysis},
    sentence_timing_course::{SentenceTimingCoursePlan, COURSE_RECIPE},
    Sentence, SplitFidelity, Subtitle, SubtitleCue,
};

pub struct ConfirmedCourseContent {
    pub material: Material,
    pub analyses: Vec<SentenceAnalysis>,
}

/// The caller checked this PCM against the immutable saved report. This helper
/// owns selection/planning and publication, without files or a playback session.
pub struct PublishConfirmedTimingCourse<'a> {
    pub materials: &'a dyn linewise_core::ports::MaterialRepo,
    pub request: linewise_core::sentence_timing_course::CreateSentenceTimingCourseRequest,
    pub expected: &'a linewise_core::sentence_timing_confirmation::TimingReviewBinding,
    pub review: &'a linewise_core::sentence_timing_review::SentenceTimingReview,
    pub source: &'a ReadingDraft,
    pub pcm: crate::playback::AuditionMedia,
}

pub fn publish(
    context: PublishConfirmedTimingCourse<'_>,
) -> Result<linewise_core::ports::TimingCoursePublicationReceipt, AppError> {
    use linewise_core::{
        execution::MediaAssets,
        mute::{MuteSpans, ProcessedAudioContract},
        ports::{TimingCoursePublicationMutation, TimingCoursePublicationReceipt},
        sentence_timing_confirmation::current_confirmations,
        sentence_timing_course::plan,
    };
    if let Some(bytes) = context
        .materials
        .get_confirmed_timing_course(&context.request)?
    {
        return serde_json::from_slice(&bytes)
            .map_err(|error| AppError::Invalid(error.to_string()));
    }
    let history = context
        .materials
        .sentence_timing_confirmations(&context.expected.source_request_id)?;
    let plan = plan(&context.request, context.expected, context.review, &history)
        .map_err(|error| AppError::Invalid(error.into()))?;
    if context.source.sentences.concat() != context.source.raw_text {
        return Err(AppError::Invalid(
            "confirmed sentence source coverage differs".into(),
        ));
    }
    let content = build_content(&plan, context.source)?;
    let pcm = context.pcm;
    if pcm.path.is_empty()
        || pcm.sha256 != context.expected.pcm_sha256
        || pcm.frames == 0
        || pcm.channels == 0
        || pcm.sample_rate_hz == 0
    {
        return Err(AppError::Invalid(
            "confirmed sentence course PCM invalid".into(),
        ));
    }
    let media = MediaAssets {
        acoustic_media_identity: None,
        acoustic_boundaries: None,
        source_media_path: None,
        material_id: plan.identity.clone(),
        raw_audio_path: pcm.path.clone(),
        clean_audio_path: pcm.path,
        rendered_sha256: pcm.sha256,
        contract: ProcessedAudioContract {
            source_pcm_samples: pcm.frames,
            rendered_pcm_samples: pcm.frames,
            sample_rate_hz: pcm.sample_rate_hz,
            mute_spans: MuteSpans::default(),
        },
    };
    let selected = plan
        .sentences
        .iter()
        .map(|candidate| candidate.sentence_index)
        .collect::<std::collections::BTreeSet<_>>();
    let expected_confirmations = current_confirmations(&history, context.expected)
        .into_iter()
        .filter(|record| selected.contains(&record.request.sentence_index))
        .collect();
    let receipt = TimingCoursePublicationReceipt {
        request: context.request.clone(),
        plan: plan.clone(),
        material_id: content.material.material_id.clone(),
    };
    let result =
        serde_json::to_vec(&receipt).map_err(|error| AppError::Invalid(error.to_string()))?;
    let bytes =
        context
            .materials
            .commit_confirmed_timing_course(&TimingCoursePublicationMutation {
                request: context.request,
                plan,
                expected_confirmations,
                material: content.material,
                analyses: content.analyses,
                media,
                result,
            })?;
    serde_json::from_slice(&bytes).map_err(|error| AppError::Invalid(error.to_string()))
}

/// `plan` must be produced from the authoritative report and current saved
/// confirmations. No user command may supply a plan as an acceptance shortcut.
pub fn build_content(
    plan: &SentenceTimingCoursePlan,
    source: &ReadingDraft,
) -> Result<ConfirmedCourseContent, AppError> {
    plan.validate()
        .map_err(|error| AppError::Invalid(error.into()))?;
    let invalid = || AppError::Invalid("confirmed sentence course source mismatch".into());
    let source_sentences = serde_json::to_vec(&source.sentences).map_err(|_| invalid())?;
    if plan.recipe != COURSE_RECIPE
        || plan.sentences.is_empty()
        || plan.identity.len() != 64
        || !plan.identity.bytes().all(|b| b.is_ascii_hexdigit())
        || source.source_hash.len() != 64
        || !source.source_hash.bytes().all(|b| b.is_ascii_hexdigit())
        || content_hash(&source_sentences) != plan.binding.sentences_sha256
        || !source
            .language
            .split('-')
            .next()
            .is_some_and(|v| v.eq_ignore_ascii_case("en"))
    {
        return Err(invalid());
    }
    let mut units = Vec::with_capacity(plan.sentences.len());
    for (index, candidate) in plan.sentences.iter().enumerate() {
        let original = source
            .sentences
            .get(candidate.source_sentence_index)
            .ok_or_else(invalid)?;
        if original.get(candidate.source_start..candidate.source_end)
            != Some(candidate.text.as_str())
            || candidate.start_ms >= candidate.end_ms
            || (index > 0 && plan.sentences[index - 1].end_ms > candidate.start_ms)
        {
            return Err(invalid());
        }
        units.push(OriginalSentenceUnit {
            text: candidate.text.clone(),
            start_ms: candidate.start_ms,
            end_ms: candidate.end_ms,
            fidelity: SplitFidelity::Evidenced,
        });
    }
    original_content(
        &plan.identity,
        &plan.identity,
        source,
        units,
        "句界已由用户试听确认；逐词时间未核定，不提供逐词高亮或精确声音清洗。",
    )
}

pub(crate) struct OriginalSentenceUnit {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub fidelity: SplitFidelity,
}
/// Content construction only. Each caller must first establish its own
/// authoritative report/plan or listening authorization; none is granted here.
pub(crate) fn original_content(
    identity: &str,
    fingerprint: &str,
    source: &ReadingDraft,
    units: Vec<OriginalSentenceUnit>,
    reason: &str,
) -> Result<ConfirmedCourseContent, AppError> {
    let mut cues = Vec::with_capacity(units.len());
    let mut sentences = Vec::with_capacity(units.len());
    for (index, unit) in units.into_iter().enumerate() {
        let cue_index = u32::try_from(index)
            .map_err(|_| AppError::Invalid("too many original sentence units".into()))?;
        cues.push(SubtitleCue {
            id: index as u64,
            start_ms: unit.start_ms,
            end_ms: unit.end_ms,
            end_estimated: false,
            text: unit.text.clone(),
            words: vec![],
        });
        sentences.push(Sentence {
            id: index as u64,
            first_cue_index: cue_index,
            last_cue_index: cue_index,
            start_ms: unit.start_ms,
            end_ms: unit.end_ms,
            raw_text: unit.text,
            words: vec![],
            fidelity: unit.fidelity,
        });
    }
    let subtitle = Subtitle {
        cues,
        lang: source.language.clone(),
    };
    if !subtitle.cues.is_empty() {
        linewise_core::validate_subtitle(&subtitle)
            .map_err(|e| AppError::Invalid(format!("original sentence content: {e:?}")))?;
    }
    let material = Material {
        material_id: identity.into(),
        source_hash: source.source_hash.clone(),
        processing_fingerprint: fingerprint.into(),
        raw: subtitle.clone(),
        linear: subtitle,
        sentences,
    };
    let analyses = material
        .sentence_ids()
        .into_iter()
        .map(|sentence_id| SentenceAnalysis {
            word_timing_policy: None,
            sentence_id,
            translation_source_hash: None,
            script: None,
            target_language: String::new(),
            translation: String::new(),
            fallback_reason: Some(reason.into()),
        })
        .collect();
    Ok(ConfirmedCourseContent { material, analyses })
}

#[cfg(test)]
mod tests {
    use super::*;
    use linewise_core::{
        execution::ReadingReason,
        offline_sentences::SentenceEnding,
        sentence_timing_confirmation::{
            validate_confirmation, ConfirmSentenceTimingRequest, TimingDecision,
            TimingReviewBinding,
        },
        sentence_timing_course::{plan as course_plan, CreateSentenceTimingCourseRequest},
        sentence_timing_review::{
            SentenceTimingCandidate, SentenceTimingReview, HISTORICAL_MIN_WORD_CONFIDENCE,
            REVIEW_RECIPE,
        },
    };
    fn fixture() -> (SentenceTimingCoursePlan, ReadingDraft) {
        fixture_selection(false)
    }
    fn fixture_selection(complete: bool) -> (SentenceTimingCoursePlan, ReadingDraft) {
        let source = ReadingDraft {
            material_id: "f".repeat(64),
            source_hash: "f".repeat(64),
            processing_fingerprint: "old-reading".into(),
            language: "en".into(),
            raw_text: "A soft C. Next one.".into(),
            sentences: vec!["A soft C.".into(), "Next one.".into()],
            reason: ReadingReason::AlignmentFailed,
        };
        let candidate = SentenceTimingCandidate {
            sentence_index: 0,
            source_sentence_index: 0,
            source_start: 0,
            source_end: 9,
            text: "A soft C.".into(),
            ending: SentenceEnding::TerminalPunctuation,
            word_start: 0,
            word_end: 3,
            start_ms: 100,
            end_ms: 600,
            low_word_indices: vec![1],
            issues: vec![],
            eligible_for_listening_confirmation: true,
            production_accepted: false,
            human_listening_performed: false,
        };
        let binding = TimingReviewBinding {
            source_request_id: "019a0000-0000-7000-8000-000000000071".into(),
            report_sha256: "b".repeat(64),
            pcm_sha256: "c".repeat(64),
            sentences_sha256: content_hash(&serde_json::to_vec(&source.sentences).unwrap()),
            review_recipe: REVIEW_RECIPE.into(),
        };
        let mut next = candidate.clone();
        next.sentence_index = 1;
        next.source_sentence_index = 1;
        next.text = "Next one.".into();
        next.start_ms = 700;
        next.end_ms = 900;
        next.word_start = 3;
        next.word_end = 5;
        next.low_word_indices.clear();
        let review = SentenceTimingReview {
            recipe: REVIEW_RECIPE.into(),
            historical_min_word_confidence: HISTORICAL_MIN_WORD_CONFIDENCE,
            word_count: 5,
            low_word_count: 1,
            sentences: vec![candidate, next],
        };
        let history: Vec<_> = review
            .sentences
            .iter()
            .map(|candidate| {
                let request = ConfirmSentenceTimingRequest {
                    request_id: format!(
                        "019a0000-0000-7000-8000-{:012}",
                        72 + candidate.sentence_index
                    ),
                    binding: binding.clone(),
                    sentence_index: candidate.sentence_index,
                    start_ms: candidate.start_ms,
                    end_ms: candidate.end_ms,
                    decision: TimingDecision::Accept,
                    listened: true,
                    now_ms: 100,
                };
                validate_confirmation(&request, &binding, &review).unwrap()
            })
            .collect();
        let request = CreateSentenceTimingCourseRequest {
            request_id: "019a0000-0000-7000-8000-000000000074".into(),
            binding: binding.clone(),
            now_ms: 101,
            confirmation_request_ids: history
                .iter()
                .take(if complete { 2 } else { 1 })
                .map(|c| c.request.request_id.clone())
                .collect(),
        };
        let plan = course_plan(&request, &binding, &review, &history).unwrap();
        (plan, source)
    }
    #[test]
    fn selected_sentence_preserves_original_draft_and_never_promotes_word_evidence() {
        let (plan, source) = fixture();
        let before = source.clone();
        let content = build_content(&plan, &source).unwrap();
        assert_eq!(source, before);
        assert_ne!(content.material.material_id, source.material_id);
        assert_eq!(content.material.source_hash, source.source_hash);
        assert_eq!(content.material.sentences[0].raw_text, "A soft C.");
        assert_eq!(content.material.sentences[0].start_ms, 100);
        assert_eq!(content.material.sentences[0].end_ms, 600);
        assert!(content.material.sentences[0].words.is_empty());
        assert!(content.material.raw.cues[0].words.is_empty());
        assert!(linewise_core::playback_text::timed_text(
            &content.material.sentences[0],
            "A soft C.",
            None,
            false
        )
        .iter()
        .all(|span| span.start_ms.is_none() && span.end_ms.is_none()));
        assert!(content.analyses[0].script.is_none());
        assert!(content.analyses[0].translation.is_empty());
        assert!(content.analyses[0]
            .fallback_reason
            .as_ref()
            .unwrap()
            .contains("逐词时间未核定"));
        assert!(!plan.complete_source_coverage);
    }
    #[test]
    fn complete_selection_retains_each_sentence_without_new_segmentation() {
        let (plan, source) = fixture_selection(true);
        let content = build_content(&plan, &source).unwrap();
        assert_eq!(content.material.sentences.len(), 2);
        assert_eq!(content.material.sentence_ids().len(), 2);
        assert_ne!(
            content.material.sentence_ids()[0],
            content.material.sentence_ids()[1]
        );
        assert_eq!(content.material.sentences[1].raw_text, "Next one.");
    }
    #[test]
    fn changed_source_or_mismatched_slice_is_rejected_without_repair() {
        let (mut plan, mut source) = fixture();
        source.sentences[0] = "Different".into();
        assert!(build_content(&plan, &source).is_err());
        let (_, original) = fixture();
        source = original;
        plan.sentences[0].source_end = 8;
        assert!(build_content(&plan, &source).is_err());
    }
    #[test]
    fn invalid_or_overlapping_ranges_are_not_silently_clamped() {
        let (mut plan, source) = fixture();
        plan.sentences[0].end_ms = 100;
        assert!(build_content(&plan, &source).is_err());
        let (mut plan, source) = fixture();
        plan.sentences.push(plan.sentences[0].clone());
        assert!(build_content(&plan, &source).is_err());
    }
}
