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
    /// Preparation consumes the text registry only. Changing a file-ASR route
    /// must not change its admission or completed-business service identity.
    pub fn prepare_provider_identity(&self) -> &str {
        self.processing_identity_for(linewise_core::processing_queue::ProcessingOperation::Prepare)
    }
    async fn recorded<T: serde::de::DeserializeOwned>(
        &self,
        request: serde_json::Value,
    ) -> Result<T, AppError> {
        self.check_cancelled()?;
        let bytes = serde_json::to_vec(&request).map_err(|e| AppError::Invalid(e.to_string()))?;
        let task = content_hash(
            format!("{}:{}", self.provider.identity(), content_hash(&bytes)).as_bytes(),
        );
        let result = crate::executor::execute(
            self.stores.checkpoints.as_ref(),
            self.provider.as_ref(),
            &task,
            &bytes,
        )
        .await?;
        self.check_cancelled()?;
        Ok(result)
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
    pub async fn prepare_course_with_completion<F>(
        &mut self,
        request: PrepareCourseRequest,
        now_ms: i64,
        complete: F,
    ) -> Result<crate::workspace::CourseView, AppError>
    where
        F: FnOnce(&App, &crate::workspace::CourseView) -> Result<(), AppError>,
    {
        self.check_cancelled()?;
        if !valid_request_id(&request.request_id) || request.target_language.trim().is_empty() {
            return Err(AppError::Invalid(
                "request UUID v7 and target language required".into(),
            ));
        }
        let fingerprint=content_hash(serde_json::json!({"operation":"prepare_course","material_id":request.material_id,"target_language":request.target_language,"provider":self.provider.identity(),"version":1}).to_string().as_bytes());
        if let IdemBegin::Replayed(bytes) = self.stores.idempotency.begin_processing(
            &request.request_id,
            &fingerprint,
            self.prepare_provider_identity(),
            None,
            now_ms,
        )? {
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        let course = self.course(&request.material_id)?;
        let material = self
            .material(&request.material_id)?
            .ok_or_else(|| AppError::Invalid("course not found".into()))?;
        let mut prepared = Vec::new();
        for (index, sentence) in material.sentences.iter().enumerate() {
            let id = &course.sentences[index].sentence_id;
            let choice = self.sentence_choice(id)?;
            if let Some(existing) = self.stores.materials.analysis(id)? {
                let cleaned = crate::review::selected_text(
                    &sentence.raw_text,
                    existing.script.as_ref(),
                    &choice,
                );
                if existing.target_language == request.target_language
                    && existing.translation_source_hash.as_deref()
                        == Some(content_hash(cleaned.as_bytes()).as_str())
                {
                    continue;
                }
                prepared.push((
                    id.clone(),
                    existing.script,
                    existing.fallback_reason,
                    cleaned,
                ));
                continue;
            }
            self.emit(Event::TaskStageChanged {
                stage: Stage::Rewrite,
                percent: (index * 100 / material.sentences.len().max(1)) as u8,
            })?;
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
            let cleaned =
                crate::review::selected_text(&sentence.raw_text, accepted.as_ref(), &choice);
            prepared.push((id.clone(), accepted, fallback, cleaned));
        }
        self.emit(Event::TaskStageChanged {
            stage: Stage::Rewrite,
            percent: 100,
        })?;
        let total = prepared.len().max(1);
        for (index, (id, accepted, fallback, cleaned)) in prepared.into_iter().enumerate() {
            self.emit(Event::TaskStageChanged {
                stage: Stage::Translate,
                percent: (index * 100 / total) as u8,
            })?;
            let cache_key = linewise_core::cache::TranslationCacheKey {
                normalize_algo_version: linewise_core::cachekey::NORMALIZE_ALGO_VERSION,
                src_lang: material.raw.lang.clone(),
                tgt_lang: request.target_language.clone(),
                sentence_hash: linewise_core::cachekey::sentence_hash(&cleaned),
                context: Some("local-private".into()),
            };
            let translation = if let Some(cached) = self.stores.materials.translation(&cache_key)? {
                cached
            } else if material.raw.lang == request.target_language {
                cleaned.clone()
            } else {
                self.recorded::<Translation>(serde_json::json!({"operation":"translate","src_lang":material.raw.lang,"tgt_lang":request.target_language,"text":cleaned,"normalize_algo_version":1})).await?.translation
            };
            if translation.trim().is_empty() || translation.len() > 64 * 1024 {
                return Err(AppError::Invalid("empty or oversized translation".into()));
            }
            let translation = self
                .stores
                .materials
                .save_translation(&cache_key, &translation)?;
            self.stores.materials.save_analysis(&SentenceAnalysis {
                translation_source_hash: Some(content_hash(cleaned.as_bytes())),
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
        })?;
        self.invalidate_playback(&request.material_id)?;
        self.check_cancelled()?;
        let result = self.course(&request.material_id)?;
        complete(self, &result)?;
        self.check_cancelled()?;
        self.stores.idempotency.finish(
            &request.request_id,
            &fingerprint,
            &serde_json::to_vec(&result).map_err(|e| AppError::Invalid(e.to_string()))?,
        )?;
        Ok(result)
    }
}
