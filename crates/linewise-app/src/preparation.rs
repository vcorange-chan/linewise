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

fn optional_cleanup_failure(error: &AppError, verification: bool) -> Option<&'static str> {
    match error {
        AppError::ResponseFormat(_) => Some(if verification {
            "核对结果格式未通过，已保留原句"
        } else {
            "编辑响应格式未通过，已保留原句"
        }),
        AppError::Provider(_) | AppError::ProviderDetailed(_) | AppError::Ambiguous(_) => {
            Some(if verification {
                "本次修改未完成独立核对，已保留原句；未自动重发请求"
            } else {
                "本次可选清洗未完成，已保留原句；未自动重发请求"
            })
        }
        // Cancellation, damaged raw evidence, changed identity and persistence
        // failures are not a model's optional suggestion and stay strict.
        _ => None,
    }
}

fn optional_translation_failure(error: &AppError) -> Option<&'static str> {
    match error {
        AppError::ResponseFormat(_) => Some("本句翻译未完成：响应格式未通过，已保留原文原声"),
        AppError::Provider(linewise_providers::ProviderError::Cancelled) => None,
        AppError::ProviderDetailed(failure)
            if failure.error == linewise_providers::ProviderError::Cancelled =>
        {
            None
        }
        AppError::Provider(_) | AppError::ProviderDetailed(_) | AppError::Ambiguous(_) => {
            Some("本句翻译未完成：服务未返回可用译文，已保留原文原声；未自动重发请求")
        }
        // Cancellation, persistence and raw/identity integrity errors still
        // stop processing. An optional translation cannot conceal them.
        _ => None,
    }
}

fn cleanup_fallback_only(reason: Option<String>) -> Option<String> {
    let reason = reason?;
    let retained = reason
        .lines()
        .filter(|line| !line.starts_with("本句翻译未完成："))
        .collect::<Vec<_>>()
        .join("\n");
    (!retained.is_empty()).then_some(retained)
}
impl App {
    /// The platform has verified this retained original PCM. Reverting text
    /// and selecting that PCM must commit together, never sentence by sentence.
    pub fn retain_original_prepared_media(
        &self,
        expected_media: &linewise_core::execution::MediaAssets,
        original_media: &linewise_core::execution::MediaAssets,
    ) -> Result<(), AppError> {
        self.check_cancelled()?;
        let snapshot = self
            .stores
            .materials
            .review_snapshot(&original_media.material_id)?
            .ok_or_else(|| AppError::Invalid("course not found".into()))?;
        let mut analyses = Vec::with_capacity(snapshot.analyses.len());
        for (sentence, existing) in snapshot.material.sentences.iter().zip(&snapshot.analyses) {
            let mut analysis = existing
                .clone()
                .ok_or_else(|| AppError::Invalid("prepared sentence analysis missing".into()))?;
            analysis.script = None;
            let mut reasons = analysis.fallback_reason.take().unwrap_or_default();
            if !analysis.translation.is_empty()
                && analysis.translation_source_hash.as_deref()
                    != Some(content_hash(sentence.raw_text.as_bytes()).as_str())
            {
                analysis.translation.clear();
                analysis.translation_source_hash = None;
                if !reasons.is_empty() {
                    reasons.push('\n');
                }
                reasons
                    .push_str("本句翻译未完成：处理音轨回退后译文与原文版本不符，未采用修改版译文");
            }
            const REASON: &str = "处理音轨未完成：已保留原文原声，可继续学习";
            if !reasons.lines().any(|line| line == REASON) {
                if !reasons.is_empty() {
                    reasons.push('\n');
                }
                reasons.push_str(REASON);
            }
            analysis.fallback_reason = Some(reasons);
            analyses.push(analysis);
        }
        self.check_cancelled()?;
        self.stores.materials.commit_original_media_fallback(
            &snapshot,
            expected_media,
            &analyses,
            original_media,
        )?;
        self.invalidate_playback(&original_media.material_id)
    }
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
    async fn cleanup_candidate(
        &self,
        language: &str,
        sentence: &linewise_core::Sentence,
    ) -> Result<(Option<EditScript>, Option<String>), AppError> {
        let reject = |reason: &str| Ok((None, Some(reason.to_owned())));
        // Keep the original request bytes, task identity and saved-raw replay.
        // Only adoption of a new suggestion becomes narrower; no extra retry.
        let script: EditScript = match self
            .recorded(serde_json::json!({
                "operation":"rewrite_sentence", "language":language, "sentence":sentence
            }))
            .await
        {
            Ok(script) => script,
            Err(error) => {
                self.check_cancelled()?;
                return match optional_cleanup_failure(&error, false) {
                    Some(reason) => reject(reason),
                    None => Err(error),
                };
            }
        };
        if linewise_core::validate::validate_edit_script(&sentence.raw_text, &script).is_err() {
            return reject("编辑格式未通过，已保留原句");
        }
        if enforce_rule_lock(&sentence.raw_text, &script, &NoProperNouns).is_err() {
            return reject("修改超出允许范围，已保留原句");
        }
        if let Err(reason) =
            linewise_core::basic_cleanup::check_candidate(language, sentence, &script)
        {
            return reject(reason);
        }
        let edited = apply_edit_script(&sentence.raw_text, &script);
        if edited == sentence.raw_text {
            return Ok((Some(script), None));
        }
        let verdict: EquivalenceVerdict = match self
            .recorded(serde_json::json!({
                "operation":"verify_equivalence", "language":language,
                "original":sentence.raw_text, "edited":edited
            }))
            .await
        {
            Ok(verdict) => verdict,
            Err(error) => {
                self.check_cancelled()?;
                return match optional_cleanup_failure(&error, true) {
                    Some(reason) => reject(reason),
                    None => Err(error),
                };
            }
        };
        match verdict {
            EquivalenceVerdict::Pass => Ok((Some(script), None)),
            EquivalenceVerdict::Mismatch { .. } => reject("语义核对未通过，已保留原句"),
        }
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
            let (accepted, fallback) = self.cleanup_candidate(&material.raw.lang, sentence).await?;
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
            // A deliberate later preparation may finish this translation.
            // Retain cleanup warnings while replacing only our prior notice.
            let fallback = cleanup_fallback_only(fallback);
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
                Ok(cached)
            } else if material.raw.lang == request.target_language {
                Ok(cleaned.clone())
            } else {
                self.recorded::<Translation>(serde_json::json!({"operation":"translate","src_lang":material.raw.lang,"tgt_lang":request.target_language,"text":cleaned,"normalize_algo_version":1})).await.map(|response| response.translation)
            };
            let translation = match translation {
                Ok(value) if !value.trim().is_empty() && value.len() <= 64 * 1024 => Ok(value),
                Ok(_) => Err("本句翻译未完成：译文为空或超过大小上限，已保留原文原声"),
                Err(error) => {
                    self.check_cancelled()?;
                    match optional_translation_failure(&error) {
                        Some(reason) => Err(reason),
                        None => return Err(error),
                    }
                }
            };
            let translation = match translation {
                Ok(value) => value,
                Err(reason) => {
                    let fallback_reason = match fallback {
                        Some(previous) => format!("{previous}\n{reason}"),
                        None => reason.into(),
                    };
                    // No success cache or translated-source claim for an absent
                    // translation. Keep this sentence's text/audio on its original
                    // version; other sentences can still finish preparation.
                    self.stores.materials.save_analysis(&SentenceAnalysis {
                        translation_source_hash: None,
                        sentence_id: id,
                        script: None,
                        target_language: request.target_language.clone(),
                        translation: String::new(),
                        fallback_reason: Some(fallback_reason),
                    })?;
                    continue;
                }
            };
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
        // Media completion can atomically retain original text/audio instead
        // of a failed optional enhancement. The receipt must describe that
        // durable result, not the candidate passed to the callback.
        let result = self.course(&request.material_id)?;
        self.stores.idempotency.finish(
            &request.request_id,
            &fingerprint,
            &serde_json::to_vec(&result).map_err(|e| AppError::Invalid(e.to_string()))?,
        )?;
        Ok(result)
    }
}
