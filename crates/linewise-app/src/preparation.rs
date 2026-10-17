//! 受限重写 → 规则锁 → 独立语义核对 → 翻译。每个外部响应先录制再解释。
use crate::{contract::Event, App, AppError};
use linewise_core::{
    cachekey::content_hash,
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
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Translation {
    translation: String,
}
impl App {
    async fn recorded<T: serde::de::DeserializeOwned>(
        &self,
        request: serde_json::Value,
    ) -> Result<T, AppError> {
        let bytes = serde_json::to_vec(&request).map_err(|e| AppError::Invalid(e.to_string()))?;
        let task = content_hash(
            format!("{}:{}", self.provider.identity(), content_hash(&bytes)).as_bytes(),
        );
        crate::executor::execute(
            self.stores.checkpoints.as_ref(),
            self.provider.as_ref(),
            &task,
            &bytes,
        )
        .await
    }
    pub async fn prepare_course(
        &mut self,
        request: PrepareCourseRequest,
        now_ms: i64,
    ) -> Result<crate::workspace::CourseView, AppError> {
        if !valid_request_id(&request.request_id) || request.target_language.trim().is_empty() {
            return Err(AppError::Invalid(
                "request UUID v7 and target language required".into(),
            ));
        }
        let fingerprint=content_hash(serde_json::json!({"operation":"prepare_course","material_id":request.material_id,"target_language":request.target_language,"provider":self.provider.identity(),"version":1}).to_string().as_bytes());
        if let IdemBegin::Replayed(bytes) =
            self.stores
                .idempotency
                .begin(&request.request_id, &fingerprint, now_ms)?
        {
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        let course = self.course(&request.material_id)?;
        let material = self
            .material(&request.material_id)?
            .ok_or_else(|| AppError::Invalid("course not found".into()))?;
        let mut prepared = Vec::new();
        for (index, sentence) in material.sentences.iter().enumerate() {
            let id = &course.sentences[index].sentence_id;
            if let Some(existing) = self.stores.materials.analysis(id)? {
                if existing.target_language == request.target_language {
                    continue;
                }
            }
            self.emit(Event::TaskStageChanged {
                stage: Stage::Rewrite,
                percent: (index * 100 / material.sentences.len().max(1)) as u8,
            });
            let script:EditScript=self.recorded(serde_json::json!({"operation":"rewrite_sentence","language":material.raw.lang,"sentence":sentence})).await?;
            let mut fallback = None;
            let accepted = match linewise_core::validate::validate_edit_script(
                &sentence.raw_text,
                &script,
            ) {
                Err(_) => {
                    fallback = Some("编辑格式未通过，已保留原句".into());
                    None
                }
                Ok(()) => match enforce_rule_lock(&sentence.raw_text, &script, &NoProperNouns) {
                    Err(_) => {
                        fallback = Some("修改超出允许范围，已保留原句".into());
                        None
                    }
                    Ok(()) => {
                        let edited = apply_edit_script(&sentence.raw_text, &script);
                        if edited == sentence.raw_text {
                            Some(script)
                        } else {
                            let verdict:EquivalenceVerdict=self.recorded(serde_json::json!({"operation":"verify_equivalence","language":material.raw.lang,"original":sentence.raw_text,"edited":edited})).await?;
                            match verdict {
                                EquivalenceVerdict::Pass => Some(script),
                                EquivalenceVerdict::Mismatch { .. } => {
                                    fallback = Some("语义核对未通过，已保留原句".into());
                                    None
                                }
                            }
                        }
                    }
                },
            };
            let cleaned = accepted
                .as_ref()
                .map(|s| apply_edit_script(&sentence.raw_text, s))
                .unwrap_or_else(|| sentence.raw_text.clone());
            prepared.push((id.clone(), accepted, fallback, cleaned));
        }
        self.emit(Event::TaskStageChanged {
            stage: Stage::Rewrite,
            percent: 100,
        });
        let total = prepared.len().max(1);
        for (index, (id, accepted, fallback, cleaned)) in prepared.into_iter().enumerate() {
            self.emit(Event::TaskStageChanged {
                stage: Stage::Translate,
                percent: (index * 100 / total) as u8,
            });
            let translation = if material.raw.lang == request.target_language {
                cleaned.clone()
            } else {
                self.recorded::<Translation>(serde_json::json!({"operation":"translate","src_lang":material.raw.lang,"tgt_lang":request.target_language,"text":cleaned,"normalize_algo_version":1})).await?.translation
            };
            if translation.trim().is_empty() || translation.len() > 64 * 1024 {
                return Err(AppError::Invalid("empty or oversized translation".into()));
            }
            self.stores.materials.save_analysis(&SentenceAnalysis {
                sentence_id: id,
                script: accepted,
                target_language: request.target_language.clone(),
                translation,
                fallback_reason: fallback,
            })?;
        }
        self.emit(Event::TaskStageChanged {
            stage: Stage::Translate,
            percent: 100,
        });
        let result = self.course(&request.material_id)?;
        self.stores.idempotency.finish(
            &request.request_id,
            &fingerprint,
            &serde_json::to_vec(&result).map_err(|e| AppError::Invalid(e.to_string()))?,
        )?;
        Ok(result)
    }
}
