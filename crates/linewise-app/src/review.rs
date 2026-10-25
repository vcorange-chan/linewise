//! 显式审查选择与声音证据分离，永不修改原始脚本 grounded。
use crate::{App, AppError};
use linewise_core::{
    cachekey::content_hash,
    edit_script::EditScript,
    execution::{valid_request_id, SentenceChoice},
    guard::{adopt_ungrounded, apply_edit_script},
    ports::IdemBegin,
};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewAction {
    Restore,
    UseClean,
    AdoptUngrounded,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequest {
    pub request_id: String,
    pub material_id: String,
    pub sentence_id: String,
    pub action: ReviewAction,
    pub now_ms: i64,
}
pub(crate) fn selected_text(
    raw: &str,
    script: Option<&EditScript>,
    choice: &SentenceChoice,
) -> String {
    if choice.restored {
        return raw.into();
    }
    match script {
        Some(script) if choice.adopted_ungrounded => adopt_ungrounded(script).apply(raw),
        Some(script) => apply_edit_script(raw, script),
        None => raw.into(),
    }
}
impl App {
    pub(crate) fn sentence_choice(&self, id: &str) -> Result<SentenceChoice, AppError> {
        Ok(self
            .stores
            .materials
            .sentence_choice(id)?
            .unwrap_or(SentenceChoice {
                sentence_id: id.into(),
                ..SentenceChoice::default()
            }))
    }
    pub fn review_sentence(
        &self,
        request: ReviewRequest,
    ) -> Result<crate::workspace::CourseView, AppError> {
        if !valid_request_id(&request.request_id)
            || !(0..=253_402_214_400_000).contains(&request.now_ms)
        {
            return Err(AppError::Invalid("request UUID v7 required".into()));
        }
        let fingerprint = content_hash(
            &serde_json::to_vec(&request).map_err(|e| AppError::Invalid(e.to_string()))?,
        );
        if let IdemBegin::Replayed(bytes) =
            self.stores
                .idempotency
                .begin(&request.request_id, &fingerprint, request.now_ms)?
        {
            return self.named_course(
                serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()))?,
            );
        }
        let snapshot = self
            .stores
            .materials
            .review_snapshot(&request.material_id)?
            .ok_or_else(|| AppError::Invalid("course not found".into()))?;
        let ids = snapshot.material.sentence_ids();
        let index = ids
            .iter()
            .position(|id| *id == request.sentence_id)
            .ok_or_else(|| AppError::Invalid("sentence not in course".into()))?;
        let analysis = snapshot.analyses[index].as_ref();
        if matches!(request.action, ReviewAction::AdoptUngrounded)
            && !analysis
                .and_then(|a| a.script.as_ref())
                .is_some_and(|script| script.ops.iter().any(|op| op.grounded == Some(false)))
        {
            return Err(AppError::Invalid(
                "sentence has no speculative suggestion".into(),
            ));
        }
        let choice = SentenceChoice {
            sentence_id: request.sentence_id,
            restored: matches!(request.action, ReviewAction::Restore),
            adopted_ungrounded: matches!(request.action, ReviewAction::AdoptUngrounded),
            playback_bounds: snapshot.choices[index].playback_bounds.clone(),
        };
        let mut changed = snapshot.clone();
        changed.choices[index] = choice.clone();
        let original_result =
            serde_json::to_vec(&crate::workspace::course_from_snapshot(&changed)?)
                .map_err(|e| AppError::Invalid(e.to_string()))?;
        let revision_id = content_hash(
            format!("review-revision-v1:{}:{}", request.material_id, fingerprint).as_bytes(),
        );
        changed.material.material_id = revision_id.clone();
        for (ordinal, id) in changed.material.sentence_ids().into_iter().enumerate() {
            changed.choices[ordinal].sentence_id = id.clone();
            if let Some(analysis) = changed.analyses[ordinal].as_mut() {
                analysis.sentence_id = id;
            }
        }
        let revision_result =
            serde_json::to_vec(&crate::workspace::course_from_snapshot(&changed)?)
                .map_err(|e| AppError::Invalid(e.to_string()))?;
        let bytes = self.stores.materials.commit_sentence_review(
            &linewise_core::execution::SentenceReviewMutation {
                request_id: request.request_id,
                fingerprint,
                expected: snapshot,
                choice,
                revision_id,
                original_result,
                revision_result,
                now_ms: request.now_ms,
            },
        )?;
        self.invalidate_playback(&request.material_id)?;
        self.named_course(
            serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()))?,
        )
    }
}
