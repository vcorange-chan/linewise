//! 受限重写 → 规则锁 → 独立语义核对 → 翻译。每个外部响应先录制再解释。
use crate::{contract::Event, App, AppError};
use linewise_core::{
    cachekey::content_hash,
    course_batches::{
        CourseBatchStage, MeasuredStageProgress, ProgressBasis, ProgressUnit, StageActivity,
        StageProgressSink,
    },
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

struct PreparationProgress {
    sink: Option<std::sync::Arc<dyn StageProgressSink>>,
    total: u64,
    cleanup: u64,
    translated: u64,
    verification_total: u64,
    verified: u64,
    verification_failed: bool,
    translation_failed: bool,
}
impl PreparationProgress {
    fn report(&self, stage: CourseBatchStage, status: StageActivity, completed: u64, total: u64) {
        if let Some(sink) = &self.sink {
            sink.report(MeasuredStageProgress {
                stage,
                status,
                basis: ProgressBasis::ReceivedInput,
                unit: ProgressUnit::Items,
                completed,
                total: Some(total),
                batch: None,
            })
        }
    }
    fn cleanup(&self, status: StageActivity) {
        self.report(CourseBatchStage::Cleanup, status, self.cleanup, self.total)
    }
    fn translation(&self, status: StageActivity) {
        self.report(
            CourseBatchStage::Translation,
            status,
            self.translated,
            self.total,
        )
    }
    fn verification(&self, status: StageActivity) {
        self.report(
            CourseBatchStage::Verification,
            status,
            self.verified,
            self.verification_total,
        )
    }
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
        progress: &mut PreparationProgress,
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
        progress.verification_total += 1;
        progress.verification(StageActivity::WaitingForProvider);
        let verdict_result: Result<EquivalenceVerdict, AppError> = self
            .recorded(serde_json::json!({
                "operation":"verify_equivalence", "language":language,
                "original":sentence.raw_text, "edited":edited
            }))
            .await;
        progress.verified += 1;
        progress.verification_failed |= !matches!(&verdict_result, Ok(EquivalenceVerdict::Pass));
        progress.verification(StageActivity::Running);
        let verdict = match verdict_result {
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
        let expose_rewrite = self.active_processing_job()?.is_none_or(|job| {
            job.stage.is_none_or(|old| {
                linewise_core::processing_queue::stage_rank(old)
                    <= linewise_core::processing_queue::stage_rank(Stage::Rewrite)
            })
        });
        let mut progress = PreparationProgress {
            sink: self.processing_progress_sink(),
            total: material.sentences.len() as u64,
            cleanup: 0,
            translated: 0,
            verification_total: 0,
            verified: 0,
            verification_failed: false,
            translation_failed: false,
        };
        progress.cleanup(StageActivity::Running);
        progress.translation(StageActivity::Waiting);
        progress.verification(StageActivity::Waiting);
        for (index, sentence) in material.sentences.iter().enumerate() {
            self.check_cancelled()?;
            let id = course.sentences[index].sentence_id.clone();
            let choice = self.sentence_choice(&id)?;
            if expose_rewrite {
                self.emit(Event::TaskStageChanged {
                    stage: Stage::Rewrite,
                    percent: (index * 100 / material.sentences.len().max(1)) as u8,
                })?;
            }

            let (accepted, fallback, cleaned) = if let Some(existing) =
                self.stores.materials.analysis(&id)?
            {
                let cleaned = crate::review::selected_text(
                    &sentence.raw_text,
                    existing.script.as_ref(),
                    &choice,
                );
                progress.cleanup += 1;
                progress.cleanup(StageActivity::Running);
                if existing.target_language == request.target_language
                    && existing.translation_source_hash.as_deref()
                        == Some(content_hash(cleaned.as_bytes()).as_str())
                {
                    progress.translated += 1;
                    progress.translation(StageActivity::Running);
                    continue;
                }
                (existing.script, existing.fallback_reason, cleaned)
            } else {
                progress.cleanup(StageActivity::WaitingForProvider);
                let (accepted, fallback) = self
                    .cleanup_candidate(&material.raw.lang, sentence, &mut progress)
                    .await?;
                let cleaned =
                    crate::review::selected_text(&sentence.raw_text, accepted.as_ref(), &choice);
                progress.cleanup += 1;
                progress.cleanup(StageActivity::Running);
                (accepted, fallback, cleaned)
            };
            progress.translation(StageActivity::Running);
            // A deliberate later preparation may finish this translation.
            // Retain cleanup warnings while replacing only our prior notice.
            let fallback = cleanup_fallback_only(fallback);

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
                progress.translation(StageActivity::WaitingForProvider);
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
                    progress.translation_failed = true;
                    progress.translation(StageActivity::Running);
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
            progress.translated += 1;
            progress.translation(StageActivity::Running);
        }
        progress.cleanup(StageActivity::Completed);
        progress.verification(if progress.verification_failed {
            StageActivity::Failed
        } else {
            StageActivity::Completed
        });
        progress.translation(if progress.translation_failed {
            StageActivity::Failed
        } else {
            StageActivity::Completed
        });
        if expose_rewrite {
            self.emit(Event::TaskStageChanged {
                stage: Stage::Rewrite,
                percent: 100,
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
