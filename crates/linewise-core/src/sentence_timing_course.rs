//! Pure derivation plan from explicit, current listening decisions. The plan
//! preserves candidate facts and never creates trusted word times or a course.
use crate::{
    cachekey::content_hash,
    execution::valid_request_id,
    sentence_timing_confirmation::{
        current_confirmations, validate_confirmation, SentenceTimingConfirmation, TimingDecision,
        TimingReviewBinding,
    },
    sentence_timing_review::{SentenceTimingCandidate, SentenceTimingReview},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const COURSE_RECIPE: &str = "sentence-timing-course-v1";
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateSentenceTimingCourseRequest {
    pub request_id: String,
    pub binding: TimingReviewBinding,
    pub confirmation_request_ids: Vec<String>,
    pub now_ms: i64,
}
impl CreateSentenceTimingCourseRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.binding.validate()?;
        if !valid_request_id(&self.request_id)
            || self.request_id == self.binding.source_request_id
            || !(0..=253_402_214_400_000).contains(&self.now_ms)
            || self.confirmation_request_ids.is_empty()
        {
            return Err("sentence_timing_course_invalid_request");
        }
        let mut ids = BTreeSet::new();
        for id in &self.confirmation_request_ids {
            if !valid_request_id(id)
                || *id == self.request_id
                || *id == self.binding.source_request_id
                || !ids.insert(id)
            {
                return Err("sentence_timing_course_invalid_confirmation_ids");
            }
        }
        Ok(())
    }
    /// Literal command identity; retries reuse UUID, selection order and clock.
    pub fn fingerprint(&self) -> Result<String, &'static str> {
        serde_json::to_vec(self)
            .map(|bytes| content_hash(&bytes))
            .map_err(|_| "sentence_timing_course_fingerprint_failed")
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceTimingCoursePlan {
    pub recipe: String,
    pub binding: TimingReviewBinding,
    /// Current accepted declarations, ordered by their candidate sentence index.
    pub confirmation_request_ids: Vec<String>,
    /// All candidates in the saved source review, including unselected ones.
    pub source_sentence_count: usize,
    pub complete_source_coverage: bool,
    /// Business identity excludes this creation command's UUID and wall clock.
    pub identity: String,
    /// Exact unmodified candidates, not trusted word times or acceptance flags.
    pub sentences: Vec<SentenceTimingCandidate>,
}
impl SentenceTimingCoursePlan {
    /// Structural and business-identity validation only. Saved report authenticity
    /// and current human declarations still require plan() with trusted inputs.
    pub fn validate(&self) -> Result<(), &'static str> {
        self.binding.validate()?;
        if self.recipe != COURSE_RECIPE
            || self.sentences.is_empty()
            || self.sentences.len() != self.confirmation_request_ids.len()
            || self.source_sentence_count < self.sentences.len()
        {
            return Err("sentence_timing_course_invalid_plan");
        }
        let mut ids = BTreeSet::new();
        for id in &self.confirmation_request_ids {
            if !valid_request_id(id) || *id == self.binding.source_request_id || !ids.insert(id) {
                return Err("sentence_timing_course_invalid_plan");
            }
        }
        for candidate in &self.sentences {
            if candidate.sentence_index >= self.source_sentence_count
                || candidate.start_ms >= candidate.end_ms
                || candidate.text.is_empty()
                || candidate.source_end.checked_sub(candidate.source_start)
                    != Some(candidate.text.len())
                || candidate.word_start >= candidate.word_end
                || candidate.production_accepted
                || candidate.human_listening_performed
                || candidate
                    .low_word_indices
                    .iter()
                    .any(|&index| index < candidate.word_start || index >= candidate.word_end)
                || candidate
                    .low_word_indices
                    .windows(2)
                    .any(|pair| pair[0] >= pair[1])
            {
                return Err("sentence_timing_course_invalid_plan");
            }
        }
        if self.sentences.windows(2).any(|pair| {
            pair[0].sentence_index >= pair[1].sentence_index
                || pair[0].end_ms > pair[1].start_ms
                || pair[0].word_end > pair[1].word_start
        }) {
            return Err("sentence_timing_course_invalid_plan");
        }
        let complete = self.sentences.len() == self.source_sentence_count
            && self
                .sentences
                .iter()
                .enumerate()
                .all(|(index, candidate)| candidate.sentence_index == index);
        if self.complete_source_coverage != complete
            || self.identity != self.canonical_identity()?
        {
            return Err("sentence_timing_course_identity_mismatch");
        }
        Ok(())
    }
    fn canonical_identity(&self) -> Result<String, &'static str> {
        #[derive(Serialize)]
        struct Identity<'a> {
            recipe: &'a str,
            binding: &'a TimingReviewBinding,
            confirmation_request_ids: &'a [String],
            source_sentence_count: usize,
            complete_source_coverage: bool,
            sentences: &'a [SentenceTimingCandidate],
        }
        serde_json::to_vec(&Identity {
            recipe: &self.recipe,
            binding: &self.binding,
            confirmation_request_ids: &self.confirmation_request_ids,
            source_sentence_count: self.source_sentence_count,
            complete_source_coverage: self.complete_source_coverage,
            sentences: &self.sentences,
        })
        .map(|bytes| content_hash(&bytes))
        .map_err(|_| "sentence_timing_course_identity_failed")
    }
}
/// History is in storage sequence order. Only selected latest exact-binding
/// decisions contribute; unselected sentences remain outside this derivation.
pub fn plan(
    request: &CreateSentenceTimingCourseRequest,
    expected: &TimingReviewBinding,
    review: &SentenceTimingReview,
    history: &[SentenceTimingConfirmation],
) -> Result<SentenceTimingCoursePlan, &'static str> {
    request.validate()?;
    expected.validate()?;
    if request.binding != *expected {
        return Err("sentence_timing_course_binding_mismatch");
    }
    if review.sentences.is_empty() {
        return Err("sentence_timing_course_empty_review");
    }
    let current = current_confirmations(history, expected);
    let mut selected = BTreeMap::new();
    for id in &request.confirmation_request_ids {
        let record = current
            .iter()
            .find(|record| record.request.request_id == *id)
            .ok_or("sentence_timing_course_confirmation_not_current")?;
        record.validate()?;
        let validated = validate_confirmation(&record.request, expected, review)?;
        if validated != *record
            || record.request.decision != TimingDecision::Accept
            || !record.request.listened
        {
            return Err("sentence_timing_course_acceptance_required");
        }
        let index = record.request.sentence_index;
        let candidate = review
            .sentences
            .get(index)
            .ok_or("sentence_timing_course_invalid_candidate")?;
        if selected
            .insert(index, (id.clone(), candidate.clone()))
            .is_some()
        {
            return Err("sentence_timing_course_duplicate_sentence");
        }
    }
    let complete_source_coverage = selected.len() == review.sentences.len()
        && selected
            .keys()
            .enumerate()
            .all(|(index, &selected)| index == selected);
    let (confirmation_request_ids, sentences): (Vec<_>, Vec<_>) = selected.into_values().unzip();
    let mut output = SentenceTimingCoursePlan {
        recipe: COURSE_RECIPE.into(),
        binding: expected.clone(),
        confirmation_request_ids,
        source_sentence_count: review.sentences.len(),
        complete_source_coverage,
        identity: String::new(),
        sentences,
    };
    output.identity = output.canonical_identity()?;
    output.validate()?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        offline_sentences::SentenceEnding,
        sentence_timing_confirmation::CONFIRMATION_RECIPE,
        sentence_timing_review::{self, ReviewSentence, ReviewWord, REVIEW_RECIPE},
    };
    fn uuid(number: u8) -> String {
        format!("019a0000-0000-7000-8000-{number:012}")
    }
    fn fixture() -> (
        CreateSentenceTimingCourseRequest,
        TimingReviewBinding,
        SentenceTimingReview,
        Vec<SentenceTimingConfirmation>,
    ) {
        let binding = TimingReviewBinding {
            source_request_id: uuid(1),
            report_sha256: "a".repeat(64),
            pcm_sha256: "b".repeat(64),
            sentences_sha256: "c".repeat(64),
            review_recipe: REVIEW_RECIPE.into(),
        };
        let review = sentence_timing_review::evaluate(
            &[
                ReviewSentence {
                    source_sentence_index: 0,
                    source_start: 0,
                    source_end: 9,
                    text: "A soft C.".into(),
                    ending: SentenceEnding::TerminalPunctuation,
                    word_start: 0,
                    word_end: 3,
                },
                ReviewSentence {
                    source_sentence_index: 1,
                    source_start: 0,
                    source_end: 6,
                    text: "Next! ".into(),
                    ending: SentenceEnding::TerminalPunctuation,
                    word_start: 3,
                    word_end: 4,
                },
            ],
            &[
                ReviewWord {
                    word_index: 0,
                    start_ms: 100,
                    end_ms: 200,
                    confidence: 0.9,
                },
                ReviewWord {
                    word_index: 1,
                    start_ms: 300,
                    end_ms: 400,
                    confidence: 0.2,
                },
                ReviewWord {
                    word_index: 2,
                    start_ms: 500,
                    end_ms: 600,
                    confidence: 0.9,
                },
                ReviewWord {
                    word_index: 3,
                    start_ms: 700,
                    end_ms: 900,
                    confidence: 0.9,
                },
            ],
            1000,
        )
        .unwrap();
        let history = review
            .sentences
            .iter()
            .map(|candidate| {
                validate_confirmation(
                    &crate::sentence_timing_confirmation::ConfirmSentenceTimingRequest {
                        request_id: uuid(candidate.sentence_index as u8 + 2),
                        binding: binding.clone(),
                        sentence_index: candidate.sentence_index,
                        start_ms: candidate.start_ms,
                        end_ms: candidate.end_ms,
                        decision: TimingDecision::Accept,
                        listened: true,
                        now_ms: 100,
                    },
                    &binding,
                    &review,
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        let request = CreateSentenceTimingCourseRequest {
            request_id: uuid(4),
            binding: binding.clone(),
            confirmation_request_ids: history
                .iter()
                .map(|record| record.request.request_id.clone())
                .collect(),
            now_ms: 200,
        };
        (request, binding, review, history)
    }
    #[test]
    fn full_accepted_plan_preserves_interior_low_word_evidence_without_promoting_candidate_flags() {
        let (request, binding, review, history) = fixture();
        let before = review.clone();
        let output = plan(&request, &binding, &review, &history).unwrap();
        assert_eq!(output.recipe, COURSE_RECIPE);
        assert!(output.complete_source_coverage);
        assert_eq!(output.source_sentence_count, 2);
        assert_eq!(output.sentences, review.sentences);
        assert_eq!(output.sentences[0].low_word_indices, [1]);
        assert!(output.sentences.iter().all(
            |candidate| !candidate.production_accepted && !candidate.human_listening_performed
        ));
        assert_eq!(review, before);
        assert_eq!(output.identity.len(), 64);
    }
    #[test]
    fn selected_excerpt_is_explicit_and_never_claims_complete_source_coverage() {
        let (mut request, binding, review, history) = fixture();
        request.confirmation_request_ids.remove(0);
        let output = plan(&request, &binding, &review, &history).unwrap();
        assert!(!output.complete_source_coverage);
        assert_eq!(output.source_sentence_count, 2);
        assert_eq!(output.sentences.len(), 1);
        assert_eq!(output.sentences[0].sentence_index, 1);
        assert_eq!(output.confirmation_request_ids, [uuid(3)]);
    }
    #[test]
    fn later_reject_invalidates_old_accept_and_later_new_accept_has_new_identity() {
        let (mut request, binding, review, mut history) = fixture();
        let original = plan(&request, &binding, &review, &history).unwrap();
        let mut rejected = history[0].clone();
        rejected.request.request_id = uuid(5);
        rejected.request.decision = TimingDecision::Reject;
        rejected.request.listened = false;
        rejected.request.now_ms = 1;
        history.push(rejected.clone());
        assert!(plan(&request, &binding, &review, &history).is_err());
        request.confirmation_request_ids[0] = uuid(5);
        assert!(plan(&request, &binding, &review, &history).is_err());
        let mut accepted = history[0].clone();
        accepted.request.request_id = uuid(6);
        accepted.request.now_ms = 0;
        history.push(accepted);
        request.confirmation_request_ids[0] = uuid(6);
        let next = plan(&request, &binding, &review, &history).unwrap();
        assert_ne!(next.identity, original.identity);
        assert!(next.complete_source_coverage);
    }
    #[test]
    fn stale_binding_unknown_duplicate_and_invalid_uuids_are_rejected() {
        let (request, binding, review, history) = fixture();
        for edit in [
            |request: &mut CreateSentenceTimingCourseRequest| {
                request.confirmation_request_ids.push(uuid(2));
            },
            |request: &mut CreateSentenceTimingCourseRequest| {
                request.confirmation_request_ids[0] = uuid(9);
            },
            |request: &mut CreateSentenceTimingCourseRequest| {
                request.confirmation_request_ids[0] = "bad".into();
            },
            |request: &mut CreateSentenceTimingCourseRequest| {
                request.confirmation_request_ids[0] = request.request_id.clone();
            },
            |request: &mut CreateSentenceTimingCourseRequest| {
                request.confirmation_request_ids[0] = request.binding.source_request_id.clone();
            },
            |request: &mut CreateSentenceTimingCourseRequest| {
                request.confirmation_request_ids.clear();
            },
            |request: &mut CreateSentenceTimingCourseRequest| {
                request.request_id = request.binding.source_request_id.clone();
            },
            |request: &mut CreateSentenceTimingCourseRequest| {
                request.request_id = "bad".into();
            },
            |request: &mut CreateSentenceTimingCourseRequest| {
                request.now_ms = -1;
            },
            |request: &mut CreateSentenceTimingCourseRequest| {
                request.binding.report_sha256 = "d".repeat(64);
            },
        ] {
            let mut invalid = request.clone();
            edit(&mut invalid);
            assert!(plan(&invalid, &binding, &review, &history).is_err());
        }
        let mut foreign = history.clone();
        foreign[0].request.binding.report_sha256 = "d".repeat(64);
        assert!(plan(&request, &binding, &review, &foreign).is_err());
    }
    #[test]
    fn saved_confirmation_is_revalidated_against_exact_current_range_recipe_and_eligibility() {
        let (request, binding, review, history) = fixture();
        let mut changed = review.clone();
        changed.sentences[0].start_ms += 1;
        assert!(plan(&request, &binding, &changed, &history).is_err());
        changed = review.clone();
        changed.sentences[0].eligible_for_listening_confirmation = false;
        assert!(plan(&request, &binding, &changed, &history).is_err());
        changed = review.clone();
        changed.recipe = "future".into();
        assert!(plan(&request, &binding, &changed, &history).is_err());
        let mut bad = history.clone();
        bad[0].word_timing_verified = true;
        assert!(plan(&request, &binding, &review, &bad).is_err());
        bad = history.clone();
        bad[0].confirmation_recipe = "future".into();
        assert!(plan(&request, &binding, &review, &bad).is_err());
        bad = history;
        bad[0].request.listened = false;
        assert!(plan(&request, &binding, &review, &bad).is_err());
    }
    #[test]
    fn content_identity_is_selection_order_independent_and_excludes_creation_and_confirmation_clocks(
    ) {
        let (request, binding, review, history) = fixture();
        let original = plan(&request, &binding, &review, &history).unwrap();
        let mut again = request.clone();
        again.request_id = uuid(7);
        again.now_ms = 300;
        again.confirmation_request_ids.reverse();
        let mut older_clocks = history;
        older_clocks[0].request.now_ms = 0;
        older_clocks[1].request.now_ms = 1;
        assert_eq!(
            plan(&again, &binding, &review, &older_clocks).unwrap(),
            original
        );
        assert_ne!(request.fingerprint().unwrap(), again.fingerprint().unwrap());
    }
    #[test]
    fn another_bound_report_or_candidate_text_has_a_different_business_identity() {
        let (request, binding, review, history) = fixture();
        let original = plan(&request, &binding, &review, &history).unwrap();
        let mut other_binding = binding.clone();
        other_binding.report_sha256 = "d".repeat(64);
        let mut other_request = request;
        other_request.binding = other_binding.clone();
        let mut other_history = history;
        for record in &mut other_history {
            record.request.binding = other_binding.clone();
        }
        assert_ne!(
            plan(&other_request, &other_binding, &review, &other_history)
                .unwrap()
                .identity,
            original.identity
        );
        let mut changed = review;
        changed.sentences[0].text = "A SOFT C.".into();
        assert_ne!(
            plan(&other_request, &other_binding, &changed, &other_history)
                .unwrap()
                .identity,
            original.identity
        );
    }
    #[test]
    fn plan_structural_validation_rejects_changed_identity_coverage_or_candidate_metadata() {
        let (request, binding, review, history) = fixture();
        let original = plan(&request, &binding, &review, &history).unwrap();
        original.validate().unwrap();
        for edit in [
            |output: &mut SentenceTimingCoursePlan| {
                output.identity = "d".repeat(64);
            },
            |output: &mut SentenceTimingCoursePlan| {
                output.complete_source_coverage = false;
            },
            |output: &mut SentenceTimingCoursePlan| {
                output.sentences[0].start_ms += 1;
            },
            |output: &mut SentenceTimingCoursePlan| {
                output.sentences[0].text = "changed".into();
            },
            |output: &mut SentenceTimingCoursePlan| {
                output.sentences[0].production_accepted = true;
            },
            |output: &mut SentenceTimingCoursePlan| {
                output.confirmation_request_ids[0] = uuid(9);
            },
            |output: &mut SentenceTimingCoursePlan| {
                output.confirmation_request_ids.swap(0, 1);
            },
            |output: &mut SentenceTimingCoursePlan| {
                output.source_sentence_count += 1;
            },
        ] {
            let mut changed = original.clone();
            edit(&mut changed);
            assert!(changed.validate().is_err());
        }
    }
    #[test]
    fn request_fingerprint_is_literal_and_plan_roundtrips_with_no_word_claim() {
        let (request, binding, review, history) = fixture();
        assert_eq!(
            request.fingerprint().unwrap(),
            content_hash(&serde_json::to_vec(&request).unwrap())
        );
        let output = plan(&request, &binding, &review, &history).unwrap();
        let value = serde_json::to_value(&output).unwrap();
        assert_eq!(
            serde_json::from_value::<SentenceTimingCoursePlan>(value.clone()).unwrap(),
            output
        );
        assert!(value["sentences"]
            .as_array()
            .unwrap()
            .iter()
            .all(|candidate| candidate.get("words").is_none()));
        assert!(history
            .iter()
            .all(|record| record.confirmation_recipe == CONFIRMATION_RECIPE
                && !record.word_timing_verified));
    }
}
