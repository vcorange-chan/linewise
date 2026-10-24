//! Immutable listening decisions over an exact saved review binding.
//! A sentence decision never verifies low word times or mutates its source report.
use crate::{
    cachekey::content_hash,
    execution::valid_request_id,
    sentence_timing_review::{SentenceTimingReview, HISTORICAL_MIN_WORD_CONFIDENCE, REVIEW_RECIPE},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CONFIRMATION_RECIPE: &str = "sentence-timing-confirmation-v1";
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimingReviewBinding {
    pub source_request_id: String,
    pub report_sha256: String,
    pub pcm_sha256: String,
    pub sentences_sha256: String,
    pub review_recipe: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimingDecision {
    Accept,
    Reject,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmSentenceTimingRequest {
    pub request_id: String,
    pub binding: TimingReviewBinding,
    pub sentence_index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub decision: TimingDecision,
    pub listened: bool,
    pub now_ms: i64,
}
impl TimingReviewBinding {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_request_id(&self.source_request_id)
            || ![
                self.report_sha256.as_str(),
                self.pcm_sha256.as_str(),
                self.sentences_sha256.as_str(),
            ]
            .iter()
            .all(|value| hash(value))
            || self.review_recipe != REVIEW_RECIPE
        {
            return Err("sentence_timing_confirmation_invalid_binding");
        }
        Ok(())
    }
}
impl ConfirmSentenceTimingRequest {
    /// Storage-level syntax only; actual candidate eligibility still needs the
    /// authoritative binding and review in validate_confirmation.
    pub fn validate(&self) -> Result<(), &'static str> {
        self.binding.validate()?;
        if !valid_request_id(&self.request_id)
            || self.request_id == self.binding.source_request_id
            || !(0..=253_402_214_400_000).contains(&self.now_ms)
            || self.start_ms >= self.end_ms
        {
            return Err("sentence_timing_confirmation_invalid_request");
        }
        if self.decision == TimingDecision::Accept && !self.listened {
            return Err("sentence_timing_confirmation_listening_required");
        }
        Ok(())
    }
    /// Literal command identity, including decision, listening declaration and
    /// clock. A retry must reuse the whole request, not refresh its timestamp.
    pub fn fingerprint(&self) -> Result<String, &'static str> {
        serde_json::to_vec(self)
            .map(|bytes| content_hash(&bytes))
            .map_err(|_| "sentence_timing_confirmation_fingerprint_failed")
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceTimingConfirmation {
    pub request: ConfirmSentenceTimingRequest,
    pub confirmation_recipe: String,
    /// Always false: sentence listening is not independent word-time validation.
    pub word_timing_verified: bool,
}
impl SentenceTimingConfirmation {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.request.validate()?;
        if self.confirmation_recipe != CONFIRMATION_RECIPE || self.word_timing_verified {
            return Err("sentence_timing_confirmation_invalid_record");
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimingConfirmationMutation {
    pub fingerprint: String,
    pub confirmation: SentenceTimingConfirmation,
    pub result: Vec<u8>,
}
fn hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
/// The expected binding and review must come from the saved authoritative
/// artifact, not from the command. Only the command is a user's declaration.
pub fn validate_confirmation(
    request: &ConfirmSentenceTimingRequest,
    expected: &TimingReviewBinding,
    review: &SentenceTimingReview,
) -> Result<SentenceTimingConfirmation, &'static str> {
    request.validate()?;
    expected.validate()?;
    if review.recipe != REVIEW_RECIPE
        || review.historical_min_word_confidence != HISTORICAL_MIN_WORD_CONFIDENCE
    {
        return Err("sentence_timing_confirmation_invalid_binding");
    }
    if request.binding != *expected {
        return Err("sentence_timing_confirmation_binding_mismatch");
    }
    let candidate = review
        .sentences
        .get(request.sentence_index)
        .ok_or("sentence_timing_confirmation_invalid_candidate")?;
    if candidate.sentence_index != request.sentence_index
        || candidate.start_ms >= candidate.end_ms
        || request.start_ms != candidate.start_ms
        || request.end_ms != candidate.end_ms
    {
        return Err("sentence_timing_confirmation_range_mismatch");
    }
    if request.decision == TimingDecision::Accept && !candidate.eligible_for_listening_confirmation
    {
        return Err("sentence_timing_confirmation_ineligible");
    }
    Ok(SentenceTimingConfirmation {
        request: request.clone(),
        confirmation_recipe: CONFIRMATION_RECIPE.into(),
        word_timing_verified: false,
    })
}

/// Storage supplies already validated immutable rows in its sequence order.
/// Last row per sentence wins even when wall clocks run backwards. Other bound
/// reports/sources never contribute; returned order is by sentence index.
pub fn current_confirmations(
    records: &[SentenceTimingConfirmation],
    expected: &TimingReviewBinding,
) -> Vec<SentenceTimingConfirmation> {
    let mut latest = BTreeMap::new();
    for record in records
        .iter()
        .filter(|record| record.request.binding == *expected)
    {
        latest.insert(record.request.sentence_index, record.clone());
    }
    latest.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        offline_sentences::SentenceEnding,
        sentence_timing_review::{self, ReviewSentence, ReviewWord},
    };
    fn fixture() -> (
        ConfirmSentenceTimingRequest,
        TimingReviewBinding,
        SentenceTimingReview,
    ) {
        let binding = TimingReviewBinding {
            source_request_id: "019a0000-0000-7000-8000-000000000071".into(),
            report_sha256: "a".repeat(64),
            pcm_sha256: "b".repeat(64),
            sentences_sha256: "c".repeat(64),
            review_recipe: REVIEW_RECIPE.into(),
        };
        let review = sentence_timing_review::evaluate(
            &[ReviewSentence {
                source_sentence_index: 0,
                source_start: 0,
                source_end: 9,
                text: "A soft C.".into(),
                ending: SentenceEnding::TerminalPunctuation,
                word_start: 0,
                word_end: 3,
            }],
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
            ],
            1000,
        )
        .unwrap();
        let request = ConfirmSentenceTimingRequest {
            request_id: "019a0000-0000-7000-8000-000000000072".into(),
            binding: binding.clone(),
            sentence_index: 0,
            start_ms: 100,
            end_ms: 600,
            decision: TimingDecision::Accept,
            listened: true,
            now_ms: 100,
        };
        (request, binding, review)
    }
    #[test]
    fn eligible_listened_accept_keeps_low_word_unverified_and_source_review_unchanged() {
        let (request, binding, review) = fixture();
        let before = review.clone();
        let confirmation = validate_confirmation(&request, &binding, &review).unwrap();
        assert_eq!(confirmation.request, request);
        assert_eq!(confirmation.confirmation_recipe, CONFIRMATION_RECIPE);
        assert!(!confirmation.word_timing_verified);
        assert_eq!(review, before);
        assert_eq!(review.sentences[0].low_word_indices, [1]);
        assert!(!review.sentences[0].production_accepted);
        assert!(!review.sentences[0].human_listening_performed);
    }
    #[test]
    fn accept_requires_listening_and_current_eligibility_but_reject_does_not() {
        let (mut request, binding, mut review) = fixture();
        request.listened = false;
        assert!(validate_confirmation(&request, &binding, &review).is_err());
        request.listened = true;
        review.sentences[0].eligible_for_listening_confirmation = false;
        assert!(validate_confirmation(&request, &binding, &review).is_err());
        request.decision = TimingDecision::Reject;
        request.listened = false;
        let rejected = validate_confirmation(&request, &binding, &review).unwrap();
        assert_eq!(rejected.request.decision, TimingDecision::Reject);
        assert!(!rejected.request.listened);
        assert!(!rejected.word_timing_verified);
    }
    #[test]
    fn both_uuids_clock_and_positive_range_must_be_valid_and_confirmation_is_a_new_action() {
        let (source, binding, review) = fixture();
        for edit in [
            |request: &mut ConfirmSentenceTimingRequest| {
                request.request_id = "not-a-uuid".into();
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.request_id.replace_range(14..15, "4");
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.binding.source_request_id = "not-a-uuid".into();
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.request_id = request.binding.source_request_id.clone();
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.now_ms = -1;
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.now_ms = 253_402_214_400_001;
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.end_ms = request.start_ms;
            },
        ] {
            let mut request = source.clone();
            edit(&mut request);
            assert!(validate_confirmation(&request, &binding, &review).is_err());
        }
    }
    #[test]
    fn exact_report_pcm_text_source_and_recipe_binding_prevent_stale_or_other_material_confirmation(
    ) {
        let (source, binding, review) = fixture();
        for edit in [
            |request: &mut ConfirmSentenceTimingRequest| {
                request.binding.report_sha256 = "d".repeat(64);
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.binding.pcm_sha256 = "e".repeat(64);
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.binding.sentences_sha256 = "f".repeat(64);
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.binding.source_request_id = "019a0000-0000-7000-8000-000000000073".into();
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.binding.review_recipe = "future-recipe".into();
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.binding.report_sha256 = "invalid".into();
            },
        ] {
            let mut request = source.clone();
            edit(&mut request);
            assert!(validate_confirmation(&request, &binding, &review).is_err());
        }
        let mut altered = review.clone();
        altered.recipe = "other".into();
        assert!(validate_confirmation(&source, &binding, &altered).is_err());
        altered = review;
        altered.historical_min_word_confidence = 0.3;
        assert!(validate_confirmation(&source, &binding, &altered).is_err());
    }
    #[test]
    fn sentence_index_and_range_are_exact_not_adjusted_or_clamped() {
        let (source, binding, review) = fixture();
        for edit in [
            |request: &mut ConfirmSentenceTimingRequest| {
                request.sentence_index = 1;
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.start_ms += 1;
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.end_ms -= 1;
            },
        ] {
            let mut request = source.clone();
            edit(&mut request);
            assert!(validate_confirmation(&request, &binding, &review).is_err());
        }
        let mut wrong = review;
        wrong.sentences[0].sentence_index = 1;
        assert!(validate_confirmation(&source, &binding, &wrong).is_err());
    }
    #[test]
    fn literal_fingerprint_is_shared_and_changes_for_every_command_field() {
        let (request, _, _) = fixture();
        let fingerprint = request.fingerprint().unwrap();
        assert_eq!(
            fingerprint,
            content_hash(&serde_json::to_vec(&request).unwrap())
        );
        for edit in [
            |request: &mut ConfirmSentenceTimingRequest| {
                request.request_id = "019a0000-0000-7000-8000-000000000074".into();
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.binding.report_sha256 = "d".repeat(64);
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.sentence_index = 1;
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.start_ms += 1;
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.end_ms += 1;
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.decision = TimingDecision::Reject;
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.listened = false;
            },
            |request: &mut ConfirmSentenceTimingRequest| {
                request.now_ms += 1;
            },
        ] {
            let mut changed = request.clone();
            edit(&mut changed);
            assert_ne!(changed.fingerprint().unwrap(), fingerprint);
        }
    }
    #[test]
    fn current_decisions_fold_only_exact_binding_in_storage_order_not_clock_order() {
        let (request, binding, review) = fixture();
        let accepted = validate_confirmation(&request, &binding, &review).unwrap();
        let mut request = request.clone();
        request.request_id = "019a0000-0000-7000-8000-000000000073".into();
        request.decision = TimingDecision::Reject;
        request.listened = false;
        request.now_ms = 1;
        let rejected = validate_confirmation(&request, &binding, &review).unwrap();
        let mut foreign = accepted.clone();
        foreign.request.binding.report_sha256 = "d".repeat(64);
        assert_eq!(
            current_confirmations(&[accepted.clone(), rejected.clone(), foreign], &binding),
            [rejected]
        );
        assert_eq!(current_confirmations(&[], &binding), []);
        assert_eq!(
            current_confirmations(std::slice::from_ref(&accepted), &binding),
            [accepted]
        );
    }
    #[test]
    fn confirmation_serde_preserves_declared_decision_and_never_claims_verified_words() {
        let (request, binding, review) = fixture();
        let confirmed = validate_confirmation(&request, &binding, &review).unwrap();
        let value = serde_json::to_value(&confirmed).unwrap();
        assert_eq!(value["request"]["decision"], "accept");
        assert_eq!(value["word_timing_verified"], false);
        assert_eq!(
            serde_json::from_value::<SentenceTimingConfirmation>(value).unwrap(),
            confirmed
        );
        confirmed.validate().unwrap();
        let mut invalid = confirmed.clone();
        invalid.word_timing_verified = true;
        assert!(invalid.validate().is_err());
        invalid = confirmed;
        invalid.confirmation_recipe = "future".into();
        assert!(invalid.validate().is_err());
        let mut rejected = request;
        rejected.decision = TimingDecision::Reject;
        rejected.listened = false;
        assert_eq!(
            serde_json::to_value(&rejected).unwrap()["decision"],
            "reject"
        );
    }
}
