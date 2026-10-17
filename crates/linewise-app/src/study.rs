//! Daily study planning. Limits affect the automatic queue, not explicit practice.
use crate::{workspace::ReviewEntry, App, AppError};
use linewise_core::{
    cachekey::content_hash,
    fsrs,
    ports::IdemBegin,
    study::{study_day_id, DailyStudyUsage, StudyLimits},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetStudyLimitsRequest {
    pub request_id: String,
    pub new_per_day: Option<u32>,
    pub review_per_day: Option<u32>,
    pub now_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewQueueSummary {
    pub entries: Vec<ReviewEntry>,
    pub day_id: i64,
    pub utc_offset_minutes: i16,
    pub limits: StudyLimits,
    pub completed: DailyStudyUsage,
    pub remaining_new: Option<u32>,
    pub remaining_reviews: Option<u32>,
    pub deferred_new: u32,
    pub deferred_reviews: u32,
}
impl App {
    pub fn set_study_limits(
        &self,
        request: SetStudyLimitsRequest,
    ) -> Result<linewise_core::learning::LearningSettings, AppError> {
        crate::workspace::valid_command(&request.request_id, request.now_ms)?;
        let fingerprint = content_hash(
            &serde_json::to_vec(&request).map_err(|e| AppError::Invalid(e.to_string()))?,
        );
        if let IdemBegin::Replayed(bytes) =
            self.stores
                .idempotency
                .begin(&request.request_id, &fingerprint, request.now_ms)?
        {
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        let settings = self.learning_settings()?.with_study_limits(StudyLimits {
            new_per_day: request.new_per_day,
            review_per_day: request.review_per_day,
        });
        Ok(self
            .stores
            .learning
            .save_settings(&request.request_id, &fingerprint, &settings)?)
    }
    pub fn review_queue_summary(
        &self,
        now_ms: i64,
        utc_offset_minutes: i16,
    ) -> Result<ReviewQueueSummary, AppError> {
        let day_id =
            study_day_id(now_ms, utc_offset_minutes).map_err(|e| AppError::Invalid(e.into()))?;
        let limits = self.learning_settings()?.study_limits();
        let completed = self.stores.learning.daily_usage(day_id)?;
        let remaining = completed.remaining(limits.quota());
        let cards = self.stores.learning.cards()?;
        let (new, review): (Vec<_>, Vec<_>) = cards
            .into_iter()
            .filter(|c| c.due_at <= now_ms)
            .partition(|c| c.reps == 0);
        let queue = fsrs::build_daily_queue(&new, &review, now_ms, remaining);
        let owners = self.stores.learning.card_owners()?;
        let cards: std::collections::BTreeMap<_, _> = new
            .iter()
            .chain(&review)
            .map(|c| (c.sentence_id.as_str(), c))
            .collect();
        let entries = queue
            .review_sentence_ids
            .iter()
            .chain(&queue.new_sentence_ids)
            .filter_map(|id| {
                let card = cards.get(id.as_str())?;
                Some(ReviewEntry {
                    material_id: owners.get(id)?.clone(),
                    sentence_id: id.clone(),
                    due_at: card.due_at,
                    is_new: card.reps == 0,
                })
            })
            .collect();
        Ok(ReviewQueueSummary {
            entries,
            day_id,
            utc_offset_minutes,
            limits,
            completed,
            remaining_new: limits.new_per_day.map(|_| remaining.new_per_day),
            remaining_reviews: limits.review_per_day.map(|_| remaining.review_per_day),
            deferred_new: queue.deferred_new,
            deferred_reviews: queue.deferred_reviews,
        })
    }
}
