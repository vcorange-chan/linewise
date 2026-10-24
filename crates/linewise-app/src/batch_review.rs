//! Optional bounded review of an unpublished text/translation draft.
//! Review failures retain that draft. Raw responses remain in the existing journal.
use crate::{preparation::PreparedCourseCandidate, App, AppError};
use linewise_core::{
    cachekey::content_hash,
    course_batches::{BatchReviewMode, BatchReviewSpec},
    edit_script::EditScript,
    execution::SentenceAnalysis,
    guard::{apply_edit_script, enforce_rule_lock, NoProperNouns},
    DispatchStep,
};
use serde::{Deserialize, Serialize};
const MAX_ITEMS: usize = 32;
const MAX_REQUEST_BYTES: usize = 32 * 1024;
#[derive(Serialize)]
struct Item<'a> {
    sentence_id: &'a str,
    raw_text: &'a str,
    words: &'a [linewise_core::WordSpan],
    script: Option<&'a EditScript>,
    clean_text: String,
    translation: &'a str,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    schema_version: u32,
    corrections: Vec<Correction>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Correction {
    sentence_id: String,
    script: Option<EditScript>,
    translation: Option<String>,
}
fn notice(analyses: &mut [SentenceAnalysis], reason: &str) {
    for analysis in analyses {
        let next = format!("批次核对未完成：已采用当前整理结果与译文；{reason}");
        let old = analysis.fallback_reason.take().unwrap_or_default();
        analysis.fallback_reason = Some(if old.lines().any(|line| line == next) {
            old
        } else if old.is_empty() {
            next
        } else {
            format!("{old}\n{next}")
        });
    }
}
fn request(
    draft: &PreparedCourseCandidate,
    spec: &BatchReviewSpec,
    target: &str,
    range: std::ops::Range<usize>,
) -> Result<serde_json::Value, AppError> {
    let items = draft.expected.material.sentences[range.clone()]
        .iter()
        .zip(&draft.analyses[range.clone()])
        .zip(&draft.expected.choices[range.clone()])
        .map(|((sentence, analysis), choice)| Item {
            sentence_id: &analysis.sentence_id,
            raw_text: &sentence.raw_text,
            words: &sentence.words,
            script: analysis.script.as_ref(),
            clean_text: crate::review::selected_text(
                &sentence.raw_text,
                analysis.script.as_ref(),
                choice,
            ),
            translation: &analysis.translation,
        })
        .collect::<Vec<_>>();
    let scope_hash = content_hash(
        &serde_json::to_vec(&(
            "batch-review-v1",
            &draft.expected.material.source_hash,
            &draft.expected.material.processing_fingerprint,
            target,
            &items,
        ))
        .map_err(|_| AppError::Invalid("review input serialization failed".into()))?,
    );
    Ok(
        serde_json::json!({"operation":"review_batch","review_recipe":"batch_review_v1","thinking_recipe":spec.thinking_recipe,"scope_hash":scope_hash,"language":draft.expected.material.raw.lang,"target_language":target,"items":items}),
    )
}
fn apply_optional(raw: &str, script: Option<&EditScript>) -> String {
    script
        .map(|s| apply_edit_script(raw, s))
        .unwrap_or_else(|| raw.into())
}
struct CorrectionApplication {
    analyses: Vec<SentenceAnalysis>,
    rejected: usize,
}
fn clear_review_notice(analysis: &mut SentenceAnalysis) {
    let retained = analysis
        .fallback_reason
        .take()
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.starts_with("批次核对未完成："))
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .join("\n");
    analysis.fallback_reason = (!retained.is_empty()).then_some(retained);
}
fn apply_correction(
    draft: &PreparedCourseCandidate,
    index: usize,
    target: &str,
    correction: Correction,
) -> Result<SentenceAnalysis, String> {
    let mut next = draft.analyses[index].clone();
    let sentence = &draft.expected.material.sentences[index];
    let choice = &draft.expected.choices[index];
    if choice.restored || choice.adopted_ungrounded {
        return Err("核对修正不能覆盖用户已确认的版本".into());
    }
    let previous_text = apply_optional(&sentence.raw_text, next.script.as_ref());
    if let Some(script) = correction.script {
        linewise_core::validate::validate_edit_script(&sentence.raw_text, &script).map_err(
            |errors| {
                errors
                    .iter()
                    .take(4)
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("；")
            },
        )?;
        enforce_rule_lock(&sentence.raw_text, &script, &NoProperNouns)
            .map_err(|_| "核对修改超出受保护规则")?;
        linewise_core::basic_cleanup::check_candidate(
            &draft.expected.material.raw.lang,
            sentence,
            &script,
        )
        .map_err(str::to_owned)?;
        next.script = Some(script);
    }
    let text = apply_optional(&sentence.raw_text, next.script.as_ref());
    if text != previous_text && !next.translation.is_empty() && correction.translation.is_none() {
        return Err("核对改动正文时缺少对应版本译文".into());
    }
    if let Some(translation) = correction.translation {
        if target.is_empty() {
            return Err("未选择译文语言，不能采用核对服务新增的译文".into());
        }
        if translation.trim().is_empty() || translation.len() > 64 * 1024 {
            return Err("核对译文为空或超过大小上限".into());
        }
        next.translation = translation;
        next.translation_source_hash = Some(content_hash(text.as_bytes()));
        next.target_language = target.into();
        // This sentence now has a validated MT for the actual selected text.
        // Only its obsolete unfinished-MT projection is superseded; dispatch
        // audit/raw evidence and unrelated acoustic/cleanup warnings remain.
        let retained = next
            .fallback_reason
            .take()
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.starts_with("本句翻译未完成："))
            .map(str::to_owned)
            .collect::<Vec<_>>()
            .join("\n");
        next.fallback_reason = (!retained.is_empty()).then_some(retained);
    } else if text != previous_text {
        next.translation_source_hash = None;
    }
    Ok(next)
}
fn corrections(
    draft: &PreparedCourseCandidate,
    range: std::ops::Range<usize>,
    target: &str,
    response: Response,
) -> Result<CorrectionApplication, String> {
    if response.schema_version != 1 {
        return Err("不支持的核对响应版本".into());
    }
    // Validate the complete response scope before adopting ANY local result.
    // Duplicate/unknown identities are never repaired by dropping a row.
    let baseline = &draft.analyses[range.clone()];
    let mut seen = std::collections::BTreeSet::new();
    let mut located = Vec::with_capacity(response.corrections.len());
    for correction in response.corrections {
        if !seen.insert(correction.sentence_id.clone()) {
            return Err("核对修正包含重复句子编号".into());
        }
        let local = baseline
            .iter()
            .position(|a| a.sentence_id == correction.sentence_id)
            .ok_or("核对修正引用范围外或未知句子")?;
        located.push((local, correction));
    }
    let mut next = baseline.to_vec();
    for analysis in &mut next {
        clear_review_notice(analysis);
    }
    let mut rejected = 0;
    for (local, correction) in located {
        match apply_correction(draft, range.start + local, target, correction) {
            Ok(mut analysis) => {
                clear_review_notice(&mut analysis);
                next[local] = analysis;
            }
            Err(reason) => {
                // Script and its corresponding translation are one candidate.
                // Never take the MT from a rejected text/audio modification.
                next[local] = baseline[local].clone();
                let detail = format!(
                    "句子 {} 的本句核对候选未采用：{reason}",
                    next[local].sentence_id
                );
                notice(&mut next[local..local + 1], &detail);
                rejected += 1;
            }
        }
    }
    Ok(CorrectionApplication {
        analyses: next,
        rejected,
    })
}

async fn recorded(app: &App, input: &serde_json::Value) -> Result<Response, AppError> {
    use linewise_core::dispatch_audit::DispatchAuditEvent;
    use linewise_providers::ProviderError;
    let bytes = serde_json::to_vec(input)
        .map_err(|_| AppError::Invalid("review input serialization failed".into()))?;
    let task =
        content_hash(format!("{}:{}", app.provider.identity(), content_hash(&bytes)).as_bytes());
    if let Some(cp) = app.stores.checkpoints.latest(&task)? {
        if cp.request_hash != content_hash(&bytes) {
            return Err(AppError::Invalid("review request identity changed".into()));
        }
        // A saved unsuccessful review is a decision to keep the draft, not an
        // automatic second attempt on resume. Never retry an unknown request.
        if cp.step.rank() < DispatchStep::ResponsePersisted.rank() {
            let audit = app.stores.checkpoints.dispatch_audit(&task)?;
            if let Some(last) = audit.last() {
                match &last.event {
                    DispatchAuditEvent::PermanentRejected { code, details } => {
                        return Err(if let Some(details) = details {
                            AppError::ProviderDetailed(
                                linewise_providers::transport::ProviderFailure {
                                    error: ProviderError::RejectedPermanent {
                                        code: *code,
                                        detail: "recorded review rejection".into(),
                                    },
                                    details: Some(details.clone()),
                                },
                            )
                        } else {
                            AppError::Provider(ProviderError::RejectedPermanent {
                                code: *code,
                                detail: "recorded review rejection".into(),
                            })
                        })
                    }
                    DispatchAuditEvent::Cancelled => return Err(AppError::Cancelled),
                    DispatchAuditEvent::RateLimited { .. } => {
                        return Err(AppError::Provider(ProviderError::RateLimited {
                            retry_after: None,
                        }))
                    }
                    DispatchAuditEvent::Unavailable { .. } => {
                        return Err(AppError::Provider(ProviderError::Unavailable {
                            source_detail: "recorded review service unavailable".into(),
                        }))
                    }
                    DispatchAuditEvent::NotSent { proof } => {
                        use linewise_core::dispatch_audit::NotSentProof;
                        use linewise_providers::NotSentCause;
                        let detail = "recorded review request was not sent".into();
                        let cause = match proof {
                            NotSentProof::InvalidInput => NotSentCause::InvalidInput { detail },
                            NotSentProof::UnsupportedLanguage => {
                                NotSentCause::UnsupportedLanguage { detail }
                            }
                            NotSentProof::TransportBeforeSend => {
                                NotSentCause::TransportBeforeSend { detail }
                            }
                        };
                        return Err(AppError::Provider(ProviderError::NotSent { cause }));
                    }
                    DispatchAuditEvent::Ambiguous => return Err(AppError::Ambiguous(task)),
                    _ => {}
                }
            }
        }
    }
    crate::executor::execute(&*app.stores.checkpoints, &*app.provider, &task, &bytes).await
}
pub(crate) async fn review(
    app: &App,
    draft: PreparedCourseCandidate,
    spec: &BatchReviewSpec,
    target: &str,
) -> Result<PreparedCourseCandidate, AppError> {
    if spec.mode != BatchReviewMode::Configured {
        return Ok(draft);
    }
    spec.validate().map_err(|e| AppError::Invalid(e.into()))?;
    app.check_cancelled()?;
    let mut analyses = draft.analyses.clone();
    use linewise_core::course_batches::{
        CourseBatchStage, MeasuredStageProgress, ProgressBasis, ProgressUnit, StageActivity,
    };
    let sink = app.processing_progress_sink();
    let total = analyses.len() as u64;
    let report = |status, completed| {
        if let Some(sink) = &sink {
            sink.report(MeasuredStageProgress {
                stage: CourseBatchStage::Verification,
                status,
                basis: ProgressBasis::ReceivedInput,
                unit: ProgressUnit::Items,
                completed,
                total: Some(total),
                batch: None,
            });
        }
    };
    let mut reviewed = 0;
    let mut failed = false;
    let mut start = 0;
    while start < analyses.len() {
        app.check_cancelled()?;
        let mut end = (start + MAX_ITEMS).min(analyses.len());
        let mut input = request(&draft, spec, target, start..end)?;
        while serde_json::to_vec(&input)
            .map_err(|_| AppError::Invalid("review input serialization failed".into()))?
            .len()
            > MAX_REQUEST_BYTES
            && end > start + 1
        {
            end -= 1;
            input = request(&draft, spec, target, start..end)?;
        }
        if serde_json::to_vec(&input)
            .map_err(|_| AppError::Invalid("review input serialization failed".into()))?
            .len()
            > MAX_REQUEST_BYTES
        {
            notice(
                &mut analyses[start..end],
                "该句超出有界核对输入上限，未调用核对服务",
            );
            failed = true;
            start = end;
            continue;
        }
        report(StageActivity::WaitingForProvider, reviewed);
        let response = recorded(app, &input).await;
        app.check_cancelled()?;
        match response {
            Ok(response) => match corrections(&draft, start..end, target, response) {
                Ok(next) => {
                    analyses[start..end].clone_from_slice(&next.analyses);
                    reviewed += (end - start - next.rejected) as u64;
                    failed |= next.rejected != 0;
                }
                Err(reason) => {
                    failed = true;
                    notice(&mut analyses[start..end], &reason);
                }
            },
            Err(error) => {
                if crate::preparation::optional_cleanup_failure(&error, true).is_none() {
                    return Err(error);
                }
                failed = true;
                notice(
                    &mut analyses[start..end],
                    &crate::preparation::optional_failure_detail(&error),
                );
            }
        }
        start = end;
    }
    app.check_cancelled()?;
    report(
        if failed {
            StageActivity::Failed
        } else {
            StageActivity::Completed
        },
        reviewed,
    );
    match draft.with_reviewed_analyses(analyses) {
        Ok(candidate) => Ok(candidate),
        Err(AppError::Invalid(_)) => {
            let mut fallback = draft.analyses.clone();
            notice(
                &mut fallback,
                "核对修改与声音版本不能安全对应，未采用本次修改",
            );
            draft.with_reviewed_analyses(fallback)
        }
        Err(error) => Err(error),
    }
}
