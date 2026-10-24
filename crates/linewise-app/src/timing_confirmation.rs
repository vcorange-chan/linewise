//! Shared local confirmation: original evidence stays immutable and no model runs.
use crate::AppError;
use linewise_core::{
    ports::MaterialRepo,
    sentence_timing_confirmation::{
        validate_confirmation, ConfirmSentenceTimingRequest, SentenceTimingConfirmation,
        TimingConfirmationMutation, TimingReviewBinding,
    },
    sentence_timing_review::SentenceTimingReview,
};

pub fn record(
    materials: &dyn MaterialRepo,
    request: ConfirmSentenceTimingRequest,
    expected: &TimingReviewBinding,
    review: &SentenceTimingReview,
) -> Result<SentenceTimingConfirmation, AppError> {
    let confirmation = validate_confirmation(&request, expected, review)
        .map_err(|error| AppError::Invalid(error.into()))?;
    let fingerprint = request
        .fingerprint()
        .map_err(|error| AppError::Invalid(error.into()))?;
    let result =
        serde_json::to_vec(&confirmation).map_err(|error| AppError::Invalid(error.to_string()))?;
    let bytes = materials.commit_sentence_timing_confirmation(&TimingConfirmationMutation {
        fingerprint,
        confirmation,
        result,
    })?;
    serde_json::from_slice(&bytes).map_err(|error| AppError::Invalid(error.to_string()))
}
