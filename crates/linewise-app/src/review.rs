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
        if !valid_request_id(&request.request_id) {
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
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        let course = self.course(&request.material_id)?;
        if !course
            .sentences
            .iter()
            .any(|s| s.sentence_id == request.sentence_id)
        {
            return Err(AppError::Invalid("sentence not in course".into()));
        }
        let analysis = self.stores.materials.analysis(&request.sentence_id)?;
        if matches!(request.action, ReviewAction::AdoptUngrounded)
            && !analysis
                .as_ref()
                .and_then(|a| a.script.as_ref())
                .is_some_and(|s| s.ops.iter().any(|op| op.grounded == Some(false)))
        {
            return Err(AppError::Invalid(
                "sentence has no speculative suggestion".into(),
            ));
        }
        let choice = SentenceChoice {
            sentence_id: request.sentence_id,
            restored: matches!(request.action, ReviewAction::Restore),
            adopted_ungrounded: matches!(request.action, ReviewAction::AdoptUngrounded),
        };
        self.stores.materials.save_sentence_choice(&choice)?;
        self.invalidate_playback(&request.material_id)?;
        let result = self.course(&request.material_id)?;
        self.stores.idempotency.finish(
            &request.request_id,
            &fingerprint,
            &serde_json::to_vec(&result).map_err(|e| AppError::Invalid(e.to_string()))?,
        )?;
        Ok(result)
    }
}
