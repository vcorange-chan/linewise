use super::*;
use linewise_core::offline_sentences::{english_sentence_spans, SentenceEnding};
fn empty_grouping() -> crate::grouping::CueGrouping {
    crate::grouping::CueGrouping {
        groups: vec![],
        uncertain_boundaries: vec![],
        coarse_ranges: vec![],
        window_issues: vec![],
    }
}
fn joined(source: &Subtitle, range: Range<usize>) -> Result<Sentence, AppError> {
    let n = range.len();
    linewise_core::segment_cues(&source.cues[range], &[(0..n).collect()])
        .map_err(|e| AppError::Invalid(e.to_string()))?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::Invalid("empty batch cue range".into()))
}
fn tail(source: &Subtitle, range: Range<usize>) -> Result<bool, AppError> {
    let text = joined(source, range)?.raw_text;
    if source.lang.split(['-', '_']).next() == Some("en") {
        Ok(english_sentence_spans(&text)
            .last()
            .is_none_or(|s| s.ending == SentenceEnding::UnpunctuatedTail))
    } else {
        Ok(!text
            .trim_end()
            .trim_end_matches(['\"', '\'', '”', '’', '」', '』', ')', '）'])
            .ends_with(['.', '!', '?', '。', '！', '？']))
    }
}
fn end_cues(source: &Subtitle, start: usize) -> usize {
    let mut end = start;
    let mut chars = 0;
    while end < source.cues.len() && end - start < MAX_CUES {
        let next = source.cues[end].text.chars().count();
        if end > start && chars + next > MAX_TEXT_CHARACTERS {
            break;
        }
        chars += next;
        end += 1;
        if chars >= MAX_TEXT_CHARACTERS {
            break;
        }
    }
    end
}
fn end_items(indices: &[usize], texts: &[String], start: usize) -> usize {
    let mut end = start;
    let mut chars = 0;
    while end < indices.len() && end - start < MAX_ITEMS {
        let next = texts[indices[end]].chars().count();
        if end > start && chars + next > MAX_TEXT_CHARACTERS {
            break;
        }
        chars += next;
        end += 1;
        if chars >= MAX_TEXT_CHARACTERS {
            break;
        }
    }
    end
}
pub(super) fn clear_mt_notice(analysis: &mut SentenceAnalysis) {
    let kept = analysis
        .fallback_reason
        .take()
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.starts_with("本句翻译未完成："))
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .join("\n");
    analysis.fallback_reason = (!kept.is_empty()).then_some(kept);
}
fn hold_original(
    result: &mut Grouped,
    source: &Subtitle,
    range: Range<usize>,
    reason: &str,
    task: Option<String>,
) -> Result<(), AppError> {
    let mut sentence = joined(source, range.clone())?;
    sentence.first_cue_index = range.start as u32;
    sentence.last_cue_index = (range.end - 1) as u32;
    if let Some(task_id) = task {
        result.grouping.window_issues.push(AudioBatchWindowIssue {
            first_cue_index: range.start,
            end_cue_index: range.end,
            start_ms: sentence.start_ms,
            end_ms: sentence.end_ms,
            task_id,
            reason: reason.into(),
        });
    }
    result.grouping.groups.push(range.clone().collect());
    result.grouping.coarse_ranges.push(range);
    result.proposals.push(Proposal {
        word_timing_policy: None,
        sentence,
        script: None,
        translation: None,
        failure: Some(reason.into()),
        auxiliary_issue: AuxiliaryIssue::default(),
    });
    Ok(())
}
impl App {
    pub(super) async fn joint_cue_groups(
        &self,
        source: &Subtitle,
        prefix: &Material,
        spec: &CoursePreparationSpec,
    ) -> Result<Grouped, AppError> {
        let parent = content_hash(
            &serde_json::to_vec(&(
                spec.text_batch_recipe
                    .unwrap_or(BatchTextRecipe::CueGroupsAndTextV1),
                &prefix.processing_fingerprint,
                source,
                spec,
            ))
            .map_err(|_| AppError::Invalid("batch text scope serialization failed".into()))?,
        );
        let mut result = Grouped {
            grouping: empty_grouping(),
            proposals: vec![],
        };
        let mut start = 0;
        let mut pending_end = 0;
        let mut carries = 0;
        while start < source.cues.len() {
            self.check_cancelled()?;
            let mut end = end_cues(source, start);
            if pending_end > start && end <= pending_end {
                hold_original(
                    &mut result,
                    source,
                    start..pending_end,
                    "暂留话语已达输入预算，保留原文粗范围，未截句",
                    None,
                )?;
                start = pending_end;
                pending_end = 0;
                carries = 0;
                continue;
            }
            let mut before = prefix
                .sentences
                .iter()
                .rev()
                .take_while(|s| s.fidelity != linewise_core::SplitFidelity::Degraded)
                .take(2)
                .map(|s| s.raw_text.clone())
                .collect::<Vec<_>>();
            before.reverse();
            before.extend(
                result
                    .proposals
                    .iter()
                    .rev()
                    .take_while(|p| p.failure.is_none())
                    .take(2)
                    .map(|p| p.sentence.raw_text.clone())
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev(),
            );
            while before.iter().map(|s| s.chars().count()).sum::<usize>() > MAX_CONTEXT_CHARACTERS {
                before.remove(0);
            }
            let request = loop {
                let request = value(TranscriptBatchRequest {
                    operation: TextBatchOperation::ProcessTranscriptBatchV1,
                    recipe: spec
                        .text_batch_recipe
                        .unwrap_or(BatchTextRecipe::CueGroupsAndTextV1),
                    schema_version: 1,
                    language: source.lang.clone(),
                    target_language: spec.target_language.clone(),
                    window: TextBatchWindow {
                        parent_request_hash: parent.clone(),
                        start,
                        end,
                        pending_tail_count: pending_end.saturating_sub(start),
                        source_complete: end == source.cues.len(),
                    },
                    context_before: before.clone(),
                    context_after: vec![],
                    cues: source.cues[start..end]
                        .iter()
                        .enumerate()
                        .map(|(index, cue)| TextBatchCue {
                            index,
                            text: cue.text.clone(),
                            words: cue.words.clone(),
                        })
                        .collect(),
                    fixed_groups: None,
                })?;
                if bounded(&request) || end == start + 1 {
                    break request;
                }
                end -= 1;
            };
            if !bounded(&request)
                || source.cues[start..end]
                    .iter()
                    .map(|c| c.text.chars().count())
                    .sum::<usize>()
                    > MAX_TEXT_CHARACTERS
                || (pending_end > start && end <= pending_end)
            {
                hold_original(
                    &mut result,
                    source,
                    start..end,
                    "完整原文单元超过批文本请求预算，未强拆或发送超大请求",
                    None,
                )?;
                start = end;
                pending_end = 0;
                carries = 0;
                continue;
            }
            report(
                self,
                CourseBatchStage::Text,
                StageActivity::WaitingForProvider,
                start as u64,
                source.cues.len() as u64,
            );
            let bytes = serde_json::to_vec(&request)
                .map_err(|_| AppError::Invalid("batch request serialization failed".into()))?;
            let task = content_hash(
                format!("{}:{}", self.provider.identity(), content_hash(&bytes)).as_bytes(),
            );
            let response = self
                .recorded_joint_response(request, spec, &source.cues[start..end], false)
                .await;
            self.check_cancelled()?;
            let response = match response {
                Ok(reply) => reply,
                Err(error) => {
                    let reason = optional(error)?;
                    hold_original(&mut result, source, start..end, &reason, Some(task))?;
                    start = end;
                    pending_end = 0;
                    carries = 0;
                    continue;
                }
            };
            let auxiliary_issues = response.auxiliary_issues;
            let response = response.response;
            let sentences = match validate_grouped_response(&source.cues[start..end], &response) {
                Ok(sentences) => sentences,
                Err(reason) => {
                    hold_original(
                        &mut result,
                        source,
                        start..end,
                        &format!("批文本分组未采用：{reason}"),
                        Some(task),
                    )?;
                    start = end;
                    pending_end = 0;
                    carries = 0;
                    continue;
                }
            };
            let mut rows = response
                .groups
                .into_iter()
                .zip(sentences)
                .zip(auxiliary_issues)
                .collect::<Vec<_>>();
            let retained_tail = if end < source.cues.len() {
                rows.pop()
            } else {
                None
            };
            for ((group, mut sentence), auxiliary_issue) in rows {
                let global = group
                    .cue_indices
                    .iter()
                    .map(|i| start + i)
                    .collect::<Vec<_>>();
                sentence.first_cue_index = global[0] as u32;
                sentence.last_cue_index = *global.last().unwrap() as u32;
                let incomplete = end == source.cues.len()
                    && global.last() == Some(&(end - 1))
                    && tail(source, global[0]..end)?;
                if incomplete {
                    result.grouping.coarse_ranges.push(global[0]..end);
                }
                let proposal = Proposal {
                    word_timing_policy: None,
                    sentence,
                    script: if incomplete { None } else { group.script },
                    translation: if incomplete { None } else { group.translation },
                    failure: incomplete
                        .then(|| "原文末尾话语尚未完整，保留原文粗范围，未冒充整句".into()),
                    auxiliary_issue,
                };
                // Persist successful MT cache immediately after its raw response,
                // before the next model window; provisional tail has no adoption.
                if proposal.failure.is_none() && proposal.auxiliary_issue.edit_error.is_none() {
                    let blank = SentenceAnalysis {
                        word_timing_policy: None,
                        sentence_id: String::new(),
                        script: None,
                        target_language: spec.target_language.clone(),
                        translation: String::new(),
                        translation_source_hash: None,
                        fallback_reason: None,
                    };
                    if let Ok(accepted) = apply_joint(
                        &source.lang,
                        &proposal.sentence,
                        &blank,
                        &SentenceChoice::default(),
                        proposal.script.clone(),
                        proposal.translation.clone(),
                        &spec.target_language,
                    ) {
                        if !accepted.translation.is_empty() {
                            let text =
                                selected(&proposal.sentence, &accepted, &SentenceChoice::default());
                            let key = self.batch_translation_cache_key(
                                &source.lang,
                                &spec.target_language,
                                &text,
                                &before.join("\n"),
                                "",
                            )?;
                            self.stores
                                .materials
                                .save_translation(&key, &accepted.translation)?;
                        }
                    }
                }
                result.grouping.groups.push(global);
                result.proposals.push(proposal);
            }
            if let Some(((group, _), _)) = retained_tail {
                let next = start + group.cue_indices[0];
                carries = if next == start && pending_end > start {
                    carries + 1
                } else {
                    1
                };
                if carries >= 2 {
                    hold_original(
                        &mut result,
                        source,
                        next..end,
                        "跨窗尾部尚未确认，保留完整粗范围，不强拆或漏掉尾cue",
                        None,
                    )?;
                    start = end;
                    pending_end = 0;
                    carries = 0;
                } else {
                    start = next;
                    pending_end = end;
                }
            } else {
                start = end;
                pending_end = 0;
                carries = 0;
            }
            report(
                self,
                CourseBatchStage::Text,
                StageActivity::Running,
                start as u64,
                source.cues.len() as u64,
            );
        }
        linewise_core::segment_cues(&source.cues, &result.grouping.groups).map_err(|e| {
            AppError::Invalid(format!(
                "internal batch ownership: {}",
                e.diagnostic(&result.grouping.groups, source.cues.len())
            ))
        })?;
        report(
            self,
            CourseBatchStage::Text,
            if result.grouping.window_issues.is_empty() {
                StageActivity::Completed
            } else {
                StageActivity::Failed
            },
            source.cues.len() as u64,
            source.cues.len() as u64,
        );
        Ok(result)
    }
    pub(super) async fn joint_existing(
        &self,
        expected: &MaterialReviewSnapshot,
        work: &mut [SentenceAnalysis],
        active: &[bool],
        state: PurposeState<'_>,
        spec: &CoursePreparationSpec,
    ) -> Result<(), AppError> {
        let PurposeState {
            rewrite,
            translate,
            clean_ok,
            report_cleanup: _,
        } = state;
        let all = expected
            .material
            .sentences
            .iter()
            .map(|s| s.raw_text.clone())
            .collect::<Vec<_>>();
        let indices = active
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.then_some(i))
            .collect::<Vec<_>>();
        let parent = content_hash(
            &serde_json::to_vec(&("known-sentence-batch-v1", &expected.material, spec))
                .map_err(|_| AppError::Invalid("batch text scope serialization failed".into()))?,
        );
        let mut start = 0;
        while start < indices.len() {
            let mut end = end_items(&indices, &all, start);
            let request = loop {
                let part = &indices[start..end];
                let (before, after) = context(&all, part[0], part.last().unwrap() + 1);
                let request = value(TranscriptBatchRequest {
                    operation: TextBatchOperation::ProcessTranscriptBatchV1,
                    recipe: spec
                        .text_batch_recipe
                        .unwrap_or(BatchTextRecipe::CueGroupsAndTextV1),
                    schema_version: 1,
                    language: expected.material.raw.lang.clone(),
                    target_language: spec.target_language.clone(),
                    window: window(&parent, part[0], part.last().unwrap() + 1),
                    context_before: before,
                    context_after: after,
                    cues: part
                        .iter()
                        .enumerate()
                        .map(|(index, &i)| TextBatchCue {
                            index,
                            text: all[i].clone(),
                            words: expected.material.sentences[i].words.clone(),
                        })
                        .collect(),
                    fixed_groups: Some((0..part.len()).map(|i| vec![i]).collect()),
                })?;
                if bounded(&request) || end == start + 1 {
                    break request;
                }
                end -= 1;
            };
            let part = &indices[start..end];
            if !bounded(&request)
                || part.iter().map(|&i| all[i].chars().count()).sum::<usize>() > MAX_TEXT_CHARACTERS
            {
                for &i in part {
                    notice(&mut work[i], "完整句超过联合请求预算，保留当前版本，未强拆");
                }
                start = end;
                continue;
            }
            let source = part
                .iter()
                .enumerate()
                .map(|(index, &i)| {
                    let sentence = &expected.material.sentences[i];
                    linewise_core::SubtitleCue {
                        id: index as u64,
                        start_ms: sentence.start_ms,
                        end_ms: sentence.end_ms,
                        end_estimated: false,
                        text: sentence.raw_text.clone(),
                        words: sentence.words.clone(),
                    }
                })
                .collect::<Vec<_>>();
            let response = self
                .recorded_joint_response(request, spec, &source, true)
                .await;
            self.check_cancelled()?;
            let response = match response {
                Ok(v) => v,
                Err(e) => {
                    let detail = optional(e)?;
                    for &i in part {
                        notice(&mut work[i], &format!("联合批文本未完成：{detail}"));
                    }
                    start = end;
                    continue;
                }
            };
            let auxiliary_issues = response.auxiliary_issues;
            let response = response.response;
            let fixed = response.schema_version == 1
                && response.groups.len() == part.len()
                && response
                    .groups
                    .iter()
                    .enumerate()
                    .all(|(index, g)| g.cue_indices == vec![index]);
            if !fixed {
                for &i in part {
                    notice(
                        &mut work[i],
                        "已知课程的固定句分组被改变，本窗候选整份未采用",
                    );
                }
                start = end;
                continue;
            }
            for ((&i, group), auxiliary_issue) in
                part.iter().zip(response.groups).zip(auxiliary_issues)
            {
                if let Some(reason) = auxiliary_issue.edit_error {
                    notice(
                        &mut work[i],
                        &format!("本句联合清洗候选未采用：{reason}；保留当前正文，关联译文未采用"),
                    );
                    rewrite[i] = false;
                    translate[i] = !spec.target_language.is_empty();
                    continue;
                }
                if let Some(reason) = auxiliary_issue.translation_error {
                    notice(&mut work[i], &format!("本句联合译文未采用：{reason}"));
                }
                match apply_joint(
                    &expected.material.raw.lang,
                    &expected.material.sentences[i],
                    &work[i],
                    &expected.choices[i],
                    group.script,
                    group.translation,
                    &spec.target_language,
                ) {
                    Ok(next) => {
                        work[i] = next;
                        clean_ok[i] = true;
                        translate[i] =
                            !spec.target_language.is_empty() && work[i].translation.is_empty();
                        rewrite[i] = false;
                    }
                    Err(reason) => {
                        notice(
                            &mut work[i],
                            &format!("本句联合清洗与关联译文未采用：{reason}"),
                        );
                        translate[i] = !spec.target_language.is_empty();
                    }
                }
                if !spec.target_language.is_empty()
                    && !work[i].translation.is_empty()
                    && work[i].translation_source_hash.as_deref()
                        == Some(
                            content_hash(
                                selected(
                                    &expected.material.sentences[i],
                                    &work[i],
                                    &expected.choices[i],
                                )
                                .as_bytes(),
                            )
                            .as_str(),
                        )
                {
                    let text = selected(
                        &expected.material.sentences[i],
                        &work[i],
                        &expected.choices[i],
                    );
                    let mt = work[i].translation.clone();
                    self.save_batch_translation(
                        expected,
                        work,
                        i,
                        &spec.target_language,
                        &text,
                        &mt,
                    )
                    .await?;
                }
            }
            start = end;
        }
        Ok(())
    }
    pub(super) async fn complete_purpose_batches(
        &self,
        expected: &MaterialReviewSnapshot,
        work: &mut [SentenceAnalysis],
        state: PurposeState<'_>,
        spec: &CoursePreparationSpec,
        cap: TextBatchCapability,
        completion: Option<&FinalTranslationContext>,
    ) -> Result<(), AppError> {
        let PurposeState {
            rewrite,
            translate,
            clean_ok,
            report_cleanup,
        } = state;
        let baseline = work.to_vec();
        for (index, requested) in translate.iter().enumerate() {
            if *requested && !spec.target_language.is_empty() && !cap.translate {
                notice(
                    &mut work[index],
                    "本句翻译未完成：未配置可用的批翻译用途，保留当前版本",
                );
            }
        }
        let raw = expected
            .material
            .sentences
            .iter()
            .map(|s| s.raw_text.clone())
            .collect::<Vec<_>>();
        let parent = content_hash(
            &if let Some(context) = completion {
                serde_json::to_vec(&("final-text-bounded-v1", &expected.material, spec, context))
            } else {
                serde_json::to_vec(&("purpose-batch-v1", &expected.material, spec))
            }
            .map_err(|_| AppError::Invalid("batch text scope serialization failed".into()))?,
        );
        let indices = rewrite
            .iter()
            .enumerate()
            .filter_map(|(i, b)| (*b && cap.rewrite).then_some(i))
            .collect::<Vec<_>>();
        let mut start = 0;
        while start < indices.len() {
            self.check_cancelled()?;
            let mut end = end_items(&indices, &raw, start);
            let request = loop {
                let part = &indices[start..end];
                let (before, after) = context(&raw, part[0], part.last().unwrap() + 1);
                let req = value(RewriteBatchRequest {
                    operation: TextBatchOperation::RewriteBatchV1,
                    recipe: spec
                        .text_batch_recipe
                        .unwrap_or(BatchTextRecipe::CueGroupsAndTextV1),
                    schema_version: 1,
                    language: expected.material.raw.lang.clone(),
                    target_language: spec.target_language.clone(),
                    window: window(&parent, part[0], part.last().unwrap() + 1),
                    context_before: before,
                    context_after: after,
                    items: part
                        .iter()
                        .enumerate()
                        .map(|(index, &i)| RewriteBatchItem {
                            index,
                            raw_text: raw[i].clone(),
                            words: expected.material.sentences[i].words.clone(),
                        })
                        .collect(),
                })?;
                if bounded(&req) || end == start + 1 {
                    break req;
                }
                end -= 1;
            };
            let part = &indices[start..end];
            if !bounded(&request)
                || part.iter().map(|&i| raw[i].chars().count()).sum::<usize>() > MAX_TEXT_CHARACTERS
            {
                for &i in part {
                    notice(&mut work[i], "完整句超过批清洗预算，未截句或逐句调用");
                }
                start = end;
                continue;
            }
            let response: Result<RewriteBatchResponse, AppError> = self.recorded(request).await;
            self.check_cancelled()?;
            match response {
                Ok(response) => {
                    let valid = response.schema_version == 1
                        && validate_item_indices(
                            response.items.iter().map(|i| i.index),
                            part.len(),
                        )
                        .is_ok();
                    if !valid {
                        for &i in part {
                            notice(&mut work[i], "批清洗响应版本或索引身份不合法，本窗未采用");
                        }
                    } else {
                        let missing = validate_item_indices(
                            response.items.iter().map(|i| i.index),
                            part.len(),
                        )
                        .map_err(AppError::Invalid)?;
                        for index in missing {
                            notice(&mut work[part[index]], "本句未获得批清洗输出，保留原文");
                        }
                        for item in response.items {
                            let i = part[item.index];
                            if let Some(script) = &item.script {
                                if let Err(reason) = validate_cleanup_script(
                                    &expected.material.raw.lang,
                                    &expected.material.sentences[i],
                                    script,
                                ) {
                                    notice(&mut work[i], &format!("本句批清洗未采用：{reason}"));
                                    continue;
                                }
                            }
                            work[i].script = item.script;
                            clean_ok[i] = true;
                            let text = selected(
                                &expected.material.sentences[i],
                                &work[i],
                                &expected.choices[i],
                            );
                            if work[i].translation_source_hash.as_deref()
                                != Some(content_hash(text.as_bytes()).as_str())
                            {
                                work[i].translation.clear();
                                work[i].translation_source_hash = None;
                            }
                        }
                    }
                }
                Err(error) => {
                    let detail = optional(error)?;
                    for &i in part {
                        notice(&mut work[i], &format!("批清洗未完成：{detail}"));
                    }
                }
            }
            start = end;
        }
        if !spec.target_language.is_empty() {
            let texts = completion
                .map(|context| context.texts.clone())
                .unwrap_or_else(|| {
                    expected
                        .material
                        .sentences
                        .iter()
                        .zip(work.iter())
                        .zip(&expected.choices)
                        .map(|((s, a), c)| selected(s, a, c))
                        .collect::<Vec<_>>()
                });
            let roles = if completion.is_some() {
                vec![
                    Some(FinalTextOrigin::Primary),
                    Some(FinalTextOrigin::Review),
                ]
            } else {
                vec![None]
            };
            for role in roles {
                let indices = translate
                    .iter()
                    .enumerate()
                    .filter_map(|(i, b)| {
                        (*b && cap.translate
                            && completion.is_none_or(|context| Some(context.origin(i)) == role))
                        .then_some(i)
                    })
                    .collect::<Vec<_>>();
                let mut start = 0;
                while start < indices.len() {
                    self.check_cancelled()?;
                    let mut end = end_items(&indices, &texts, start);
                    let request = loop {
                        let part = &indices[start..end];
                        let (before, after) = context(&texts, part[0], part.last().unwrap() + 1);
                        let req = value(TranslateBatchRequest {
                            operation: TextBatchOperation::TranslateBatchV1,
                            recipe: spec
                                .text_batch_recipe
                                .unwrap_or(BatchTextRecipe::CueGroupsAndTextV1),
                            schema_version: 1,
                            language: expected.material.raw.lang.clone(),
                            target_language: spec.target_language.clone(),
                            window: window(&parent, part[0], part.last().unwrap() + 1),
                            context_before: before,
                            context_after: after,
                            items: part
                                .iter()
                                .enumerate()
                                .map(|(index, &i)| TranslationBatchItem {
                                    index,
                                    text: texts[i].clone(),
                                })
                                .collect(),
                            completion: completion.zip(role).map(|(context, origin)| {
                                FinalTranslationCompletion {
                                    schema_version: 1,
                                    origin,
                                    origin_members: part
                                        .iter()
                                        .map(|&i| context.origins[i].clone())
                                        .collect(),
                                    final_text_hashes: part
                                        .iter()
                                        .map(|&i| content_hash(texts[i].as_bytes()))
                                        .collect(),
                                }
                            }),
                        })?;
                        if bounded(&req) || end == start + 1 {
                            break req;
                        }
                        end -= 1;
                    };
                    let part = &indices[start..end];
                    if !bounded(&request)
                        || part
                            .iter()
                            .map(|&i| texts[i].chars().count())
                            .sum::<usize>()
                            > MAX_TEXT_CHARACTERS
                    {
                        for &i in part {
                            notice(
                                &mut work[i],
                                "本句翻译未完成：完整句超过批翻译预算，未截句或降为逐句请求",
                            );
                        }
                        start = end;
                        continue;
                    }
                    let response: Result<TranslateBatchResponse, AppError> =
                        self.recorded(request).await;
                    self.check_cancelled()?;
                    match response {
                        Ok(response) => {
                            let valid = response.schema_version == 1
                                && validate_item_indices(
                                    response.items.iter().map(|i| i.index),
                                    part.len(),
                                )
                                .is_ok();
                            if !valid {
                                for &i in part {
                                    notice(
                                        &mut work[i],
                                        "本句翻译未完成：批翻译响应版本或索引身份不合法",
                                    );
                                }
                            } else {
                                let missing = validate_item_indices(
                                    response.items.iter().map(|i| i.index),
                                    part.len(),
                                )
                                .map_err(AppError::Invalid)?;
                                for index in missing {
                                    notice(
                                        &mut work[part[index]],
                                        "本句翻译未完成：本句未获得批翻译输出",
                                    );
                                }
                                for item in response.items {
                                    let i = part[item.index];
                                    if item.translation.trim().is_empty()
                                        || item.translation.len() > MAX_RESPONSE_BYTES
                                    {
                                        notice(
                                            &mut work[i],
                                            "本句翻译未完成：批译文为空或超出预算",
                                        );
                                        continue;
                                    }
                                    if let Some(context) = completion {
                                        self.save_final_batch_translation(
                                            expected,
                                            work,
                                            i,
                                            &spec.target_language,
                                            context,
                                            &item.translation,
                                        )?;
                                    } else {
                                        self.save_batch_translation(
                                            expected,
                                            work,
                                            i,
                                            &spec.target_language,
                                            &texts[i],
                                            &item.translation,
                                        )
                                        .await?;
                                    }
                                    clear_mt_notice(&mut work[i]);
                                }
                            }
                        }
                        Err(error) => {
                            let detail = optional(error)?;
                            for &i in part {
                                notice(
                                    &mut work[i],
                                    &format!("本句翻译未完成：批翻译未完成；{detail}"),
                                );
                            }
                        }
                    }
                    start = end;
                }
            }
        }
        // If optional MT failed after a new body was proposed, preserve an
        // already usable same-version prior translation/body rather than retag.
        for i in 0..work.len() {
            let old_text = selected(
                &expected.material.sentences[i],
                &baseline[i],
                &expected.choices[i],
            );
            let current = selected(
                &expected.material.sentences[i],
                &work[i],
                &expected.choices[i],
            );
            if completion.is_none()
                && old_text != current
                && !baseline[i].translation.is_empty()
                && work[i].translation.is_empty()
                && baseline[i].translation_source_hash.as_deref()
                    == Some(content_hash(old_text.as_bytes()).as_str())
            {
                let reason = work[i].fallback_reason.clone();
                work[i] = baseline[i].clone();
                if let Some(reason) = reason {
                    notice(&mut work[i], &reason);
                }
                notice(&mut work[i], "新正文未获得同版译文，保留此前可用正文与译文");
            }
        }
        let cleaned = clean_ok.iter().filter(|v| **v).count() as u64;
        if report_cleanup {
            report(
                self,
                CourseBatchStage::Cleanup,
                if cleaned == work.len() as u64 {
                    StageActivity::Completed
                } else {
                    StageActivity::Failed
                },
                cleaned,
                work.len() as u64,
            );
        }
        if !spec.target_language.is_empty() {
            let translated = work
                .iter()
                .zip(&expected.material.sentences)
                .zip(&expected.choices)
                .enumerate()
                .filter(|(i, ((a, s), c))| {
                    let text = completion
                        .map_or_else(|| selected(s, a, c), |context| context.texts[*i].clone());
                    a.target_language == spec.target_language
                        && !a.translation.is_empty()
                        && a.translation_source_hash.as_deref()
                            == Some(content_hash(text.as_bytes()).as_str())
                })
                .count() as u64;
            report(
                self,
                CourseBatchStage::Translation,
                if translated == work.len() as u64 {
                    StageActivity::Completed
                } else {
                    StageActivity::Failed
                },
                translated,
                work.len() as u64,
            );
        }
        self.check_cancelled()?;
        Ok(())
    }
}
