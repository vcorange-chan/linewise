//! Versioned cue windows with a provisional tail. No source text is rewritten.
use super::*;
const MAX_CONFIRMED_CONTEXT: usize = 512;
const MAX_CARRY_READS: u8 = 2;
#[derive(Serialize)]
struct CueWindowV2<'a> {
    operation: &'static str,
    mode: &'static str,
    processing_version: u32,
    language: &'a str,
    window: Window<'a>,
    confirmed_context_before: Vec<String>,
    pending_tail_count: usize,
    source_complete: bool,
    cues: Vec<Fragment<'a>>,
}
fn evidence(
    journal: &dyn CheckpointRepo,
    provider: &dyn RawProvider,
    bytes: &[u8],
) -> Result<bool, AppError> {
    let Some(cp) = journal.latest(&task_id(provider, bytes))? else {
        return Ok(false);
    };
    if cp.request_hash != content_hash(bytes) {
        return Err(AppError::Invalid(
            "semantic request identity changed".into(),
        ));
    }
    Ok(true)
}
pub(super) fn has_v1_evidence(
    journal: &dyn CheckpointRepo,
    provider: &dyn RawProvider,
    source: &Subtitle,
) -> Result<bool, AppError> {
    let legacy = json(&LegacyCueRequest {
        operation: "group_fragments",
        processing_version: 1,
        language: &source.lang,
        cues: &source.cues,
    })?;
    if evidence(journal, provider, &legacy)? {
        return Ok(true);
    }
    let parent = content_hash(&legacy);
    for range in cue_windows(&source.cues) {
        if range.len() == 1 {
            continue;
        }
        let bytes = bounded_json(&CueRequest {
            operation: "group_fragments",
            mode: "bounded_cues",
            processing_version: 1,
            language: &source.lang,
            window: Window {
                version: 1,
                parent_request_hash: &parent,
                start: range.start,
                end: range.end,
            },
            cues: source.cues[range.clone()]
                .iter()
                .enumerate()
                .map(|(index, cue)| Fragment {
                    index,
                    text: &cue.text,
                })
                .collect(),
        })?;
        if evidence(journal, provider, &bytes)? {
            return Ok(true);
        }
    }
    Ok(false)
}
fn read_end(source: &Subtitle, start: usize) -> usize {
    let mut end = start;
    let mut characters = 0;
    while end < source.cues.len() && end - start < MAX_CUES {
        let next = source.cues[end].text.chars().count();
        if end > start && characters + next > MAX_CHARACTERS {
            break;
        }
        characters += next;
        end += 1;
        if characters >= MAX_CHARACTERS {
            break;
        }
    }
    end
}
fn text(source: &Subtitle, range: Range<usize>) -> Result<String, AppError> {
    let length = range.len();
    let joined = segment_cues(&source.cues[range], &[(0..length).collect()])
        .map_err(|e| AppError::Invalid(e.to_string()))?;
    Ok(joined[0].raw_text.clone())
}
fn context(source: &Subtitle, result: &CueGrouping) -> Result<Vec<String>, AppError> {
    let mut kept = Vec::new();
    let mut characters = 0;
    for group in result.groups.iter().rev().take(2) {
        if result
            .coarse_ranges
            .iter()
            .any(|range| group[0] < range.end && range.start <= *group.last().unwrap())
        {
            break;
        }
        let value = text(source, group[0]..group.last().unwrap() + 1)?;
        let size = value.chars().count();
        if characters + size > MAX_CONFIRMED_CONTEXT {
            break;
        }
        characters += size;
        kept.push(value);
    }
    kept.reverse();
    Ok(kept)
}
fn final_tail(source: &Subtitle, range: Range<usize>) -> Result<bool, AppError> {
    let value = text(source, range)?;
    if source.lang.split('-').next() == Some("en") {
        Ok(
            linewise_core::offline_sentences::english_sentence_spans(&value)
                .last()
                .is_none_or(|s| {
                    s.ending == linewise_core::offline_sentences::SentenceEnding::UnpunctuatedTail
                }),
        )
    } else {
        Ok(!sentence_boundary(&value))
    }
}
fn coarse(result: &mut CueGrouping, range: Range<usize>) {
    result.groups.push(range.clone().collect());
    result.coarse_ranges.push(range);
}
fn safe_window_failure(error: &AppError) -> String {
    match error {
        AppError::ResponseFormat(message) => {
            for prefix in [
                "response schema: ",
                "response envelope: response envelope JSON: ",
            ] {
                if let Some(value) = message.strip_prefix(prefix) {
                    let parts = value.split_whitespace().collect::<Vec<_>>();
                    if parts.len() == 3
                        && matches!(
                            parts[0],
                            "category=Syntax" | "category=Data" | "category=Eof" | "category=Io"
                        )
                        && parts[1]
                            .strip_prefix("line=")
                            .is_some_and(|n| n.parse::<usize>().is_ok())
                        && parts[2]
                            .strip_prefix("column=")
                            .is_some_and(|n| n.parse::<usize>().is_ok())
                    {
                        return message.clone();
                    }
                }
            }
            "响应格式或字段不可用，原始响应已保存".into()
        }
        AppError::ProviderDetailed(failure) => {
            if let Some(details) = &failure.details {
                // This adapter projection has already been redacted.
                let safe = |v: &str| {
                    v.chars()
                        .filter(|c| !c.is_control())
                        .take(1024)
                        .collect::<String>()
                };
                let mut fields = vec![];
                if let Some(status) = details.http_status {
                    fields.push(format!("HTTP {status}"));
                }
                if let Some(code) = &details.vendor_code {
                    fields.push(format!("服务码 {}", safe(code)));
                }
                if !details.message.is_empty() {
                    fields.push(safe(&details.message));
                }
                if let Some(id) = &details.request_id {
                    fields.push(format!("请求编号 {}", safe(id)));
                }
                if !fields.is_empty() {
                    return fields.join("；");
                }
            }
            safe_window_failure(&AppError::Provider(failure.error.clone()))
        }
        AppError::Provider(ProviderError::RejectedPermanent { code, .. }) => {
            format!("服务明确拒绝，状态码 {code}")
        }
        AppError::Provider(ProviderError::RateLimited { .. }) => "文字服务限流，未自动重发".into(),
        AppError::Provider(ProviderError::Unavailable { .. }) => {
            "文字服务暂不可用，未自动重发".into()
        }
        AppError::Provider(ProviderError::NotSent { .. }) => "文字请求未发送，已保留原文".into(),
        AppError::Provider(ProviderError::Ambiguous { .. }) | AppError::Ambiguous(_) => {
            "文字请求结果未知，凭据已保留且未自动重发".into()
        }
        // Only an exact historical permanent rejection receipt is eligible.
        AppError::Invalid(_) => "历史文字请求已明确拒绝，原有派发凭据保留".into(),
        _ => "文字处理未完成".into(),
    }
}
fn retain_failed_window(
    result: &mut CueGrouping,
    source: &Subtitle,
    range: Range<usize>,
    task_id: String,
    reason: String,
) {
    result.window_issues.push(AudioBatchWindowIssue {
        first_cue_index: range.start,
        end_cue_index: range.end,
        start_ms: source.cues[range.start].start_ms,
        end_ms: source.cues[range.end - 1].end_ms,
        task_id,
        reason,
    });
    coarse(result, range);
}
pub(super) async fn group(
    journal: &dyn CheckpointRepo,
    provider: &dyn RawProvider,
    source: &Subtitle,
    cancel: &CancellationToken,
    mut progress: impl FnMut(u8),
) -> Result<CueGrouping, AppError> {
    let parent = content_hash(&json(&LegacyCueRequest {
        operation: "group_fragments",
        processing_version: 2,
        language: &source.lang,
        cues: &source.cues,
    })?);
    let mut result = CueGrouping {
        groups: vec![],
        uncertain_boundaries: vec![],
        coarse_ranges: vec![],
        window_issues: vec![],
    };
    let mut start = 0;
    let mut pending_end = 0;
    let mut carry_reads = 0;
    while start < source.cues.len() {
        active(cancel)?;
        let end = read_end(source, start);
        if pending_end > start && end <= pending_end {
            // The retained group fills the actual request budget. Its original
            // range remains playable, but it is not a confirmed complete sentence.
            coarse(&mut result, start..pending_end);
            start = pending_end;
            pending_end = 0;
            carry_reads = 0;
            continue;
        }
        if end == start + 1 {
            let range = start..end;
            if source.cues[start].text.chars().count() > MAX_CHARACTERS
                || (end == source.cues.len() && final_tail(source, range.clone())?)
            {
                coarse(&mut result, range);
            } else {
                result.groups.push(vec![start]);
            }
            start = end;
            pending_end = 0;
            carry_reads = 0;
            continue;
        }
        let request = CueWindowV2 {
            operation: "group_fragments",
            mode: "bounded_cues",
            processing_version: 2,
            language: &source.lang,
            window: Window {
                version: 2,
                parent_request_hash: &parent,
                start,
                end,
            },
            confirmed_context_before: context(source, &result)?,
            pending_tail_count: pending_end.saturating_sub(start),
            source_complete: end == source.cues.len(),
            cues: source.cues[start..end]
                .iter()
                .enumerate()
                .map(|(index, cue)| Fragment {
                    index,
                    text: &cue.text,
                })
                .collect(),
        };
        let bytes = match bounded_json(&request) {
            Ok(bytes) => bytes,
            Err(AppError::Invalid(message))
                if message == "semantic request exceeds bounded window" =>
            {
                coarse(&mut result, start..end);
                start = end;
                pending_end = 0;
                carry_reads = 0;
                continue;
            }
            Err(error) => return Err(error),
        };
        let task = task_id(provider, &bytes);
        let response: Result<SentenceGrouping, AppError> =
            executor::execute(journal, provider, &task, &bytes).await;
        active(cancel)?;
        let grouped = match response {
            Ok(grouped) => grouped,
            Err(error) => {
                if !optional_seam_failure(&error, journal, &task, &bytes)? {
                    return Err(error);
                }
                let reason = if matches!(error, AppError::Invalid(_)) {
                    match journal
                        .dispatch_audit(&task)?
                        .last()
                        .map(|entry| &entry.event)
                    {
                        Some(DispatchAuditEvent::PermanentRejected { code, .. }) => {
                            format!("服务明确拒绝，状态码 {code}")
                        }
                        _ => safe_window_failure(&error),
                    }
                } else {
                    safe_window_failure(&error)
                };
                let actual = journal.latest(&task)?.map(|cp| cp.task_id).unwrap_or(task);
                retain_failed_window(&mut result, source, start..end, actual, reason);
                start = end;
                pending_end = 0;
                carry_reads = 0;
                progress((start.saturating_mul(99) / source.cues.len()) as u8);
                continue;
            }
        };
        if let Err(error) = segment_cues(&source.cues[start..end], &grouped.groups) {
            let reason = format!(
                "grouping coverage: {}",
                error.diagnostic(&grouped.groups, end - start)
            );
            let actual = journal.latest(&task)?.map(|cp| cp.task_id).unwrap_or(task);
            // Reject the whole candidate, never repair/reinterpret bad groups.
            retain_failed_window(&mut result, source, start..end, actual, reason);
            start = end;
            pending_end = 0;
            carry_reads = 0;
            progress((start.saturating_mul(99) / source.cues.len()) as u8);
            continue;
        }
        let mut groups: Vec<Vec<usize>> = grouped
            .groups
            .into_iter()
            .map(|group| group.into_iter().map(|index| start + index).collect())
            .collect();
        if end == source.cues.len() {
            if let Some(last) = groups.last() {
                let range = last[0]..last.last().unwrap() + 1;
                if final_tail(source, range.clone())? {
                    result.coarse_ranges.push(range);
                }
            }
            result.groups.extend(groups);
            start = end;
        } else {
            let tail = groups.pop().expect("validated nonempty partition");
            let next = tail[0];
            result.groups.extend(groups);
            carry_reads = if next == start && pending_end > start {
                carry_reads + 1
            } else {
                1
            };
            if carry_reads >= MAX_CARRY_READS {
                coarse(&mut result, next..end);
                start = end;
                pending_end = 0;
                carry_reads = 0;
            } else {
                start = next;
                pending_end = end;
            }
        }
        progress((start.saturating_mul(99) / source.cues.len()) as u8);
    }
    segment_cues(&source.cues, &result.groups).map_err(|error| {
        AppError::Invalid(format!(
            "internal v2 coverage: {}",
            error.diagnostic(&result.groups, source.cues.len())
        ))
    })?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use linewise_providers::ProviderError;
    use std::sync::Mutex;
    #[derive(Clone, Copy)]
    enum Behavior {
        Carry,
        All,
        Each,
        Unknown,
        Endpoints,
        FailSecond,
        MissingFirst,
        HttpFirst,
        JsonFirst,
        Cancelled,
    }
    struct Model {
        version: u32,
        upgrade: bool,
        behavior: Behavior,
        seen: Mutex<Vec<(String, serde_json::Value)>>,
    }
    impl Model {
        fn new(version: u32, behavior: Behavior) -> Self {
            Self {
                version,
                upgrade: false,
                behavior,
                seen: Mutex::default(),
            }
        }
    }
    #[async_trait]
    impl RawProvider for Model {
        fn identity(&self) -> &str {
            "cue-version-fixture"
        }
        fn cue_grouping_version(&self) -> u32 {
            self.version
        }
        fn cue_grouping_can_upgrade(&self) -> bool {
            self.upgrade
        }
        async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
            let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            let mut seen = self.seen.lock().unwrap();
            let call = seen.len();
            seen.push((task.into(), value.clone()));
            drop(seen);
            if matches!(self.behavior, Behavior::Cancelled) {
                return Err(ProviderError::Cancelled);
            }
            if call == 0 && matches!(self.behavior, Behavior::HttpFirst) {
                return Err(ProviderError::RejectedPermanent {
                    code: 400,
                    detail: "synthetic rejection".into(),
                });
            }
            if call == 0 && matches!(self.behavior, Behavior::JsonFirst) {
                return Ok(b"{\"groups\":".to_vec());
            }
            if matches!(self.behavior, Behavior::Unknown)
                || (matches!(self.behavior, Behavior::FailSecond) && call == 1)
            {
                return Err(ProviderError::Ambiguous {
                    task_ref: task.into(),
                });
            }
            if value["mode"] == "grouping_seam" {
                return Ok(br#"{"decision":"keep"}"#.to_vec());
            }
            if matches!(self.behavior, Behavior::Endpoints) {
                return Ok(br#"{"groups":[[0,18],[19,32],[33,41],[42,50]]}"#.to_vec());
            }
            let n = value["cues"].as_array().unwrap().len();
            if call == 0 && matches!(self.behavior, Behavior::MissingFirst) {
                return Ok(serde_json::to_vec(
                    &serde_json::json!({"groups":[(0..n-1).collect::<Vec<_>>()]}),
                )
                .unwrap());
            }
            let groups: Vec<Vec<usize>> = match self.behavior {
                Behavior::Each
                | Behavior::FailSecond
                | Behavior::MissingFirst
                | Behavior::HttpFirst
                | Behavior::JsonFirst => (0..n).map(|i| vec![i]).collect(),
                Behavior::Carry if call == 0 => vec![(0..n - 4).collect(), (n - 4..n).collect()],
                _ => vec![(0..n).collect()],
            };
            Ok(serde_json::to_vec(&serde_json::json!({"groups":groups})).unwrap())
        }
    }
    fn source(n: usize) -> Subtitle {
        Subtitle {
            lang: "en".into(),
            cues: (0..n)
                .map(|i| SubtitleCue {
                    id: (1000 + i) as u64,
                    start_ms: i as u64 * 100,
                    end_ms: (i + 1) as u64 * 100,
                    end_estimated: false,
                    text: format!("w{i}{}", if i == 59 || i + 1 == n { "." } else { "" }),
                    words: vec![],
                })
                .collect(),
        }
    }
    fn run(
        source: &Subtitle,
        journal: &dyn CheckpointRepo,
        model: &Model,
    ) -> Result<CueGrouping, AppError> {
        futures::executor::block_on(super::super::group_cues(
            journal,
            model,
            source,
            &CancellationToken::default(),
            |_| {},
        ))
    }
    #[test]
    fn provisional_tail_is_rejudged_with_new_local_indices_and_readonly_context() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let model = Model::new(2, Behavior::Carry);
        let input = source(70);
        let result = run(&input, &*stores.checkpoints, &model).unwrap();
        assert_eq!(
            result.groups,
            vec![(0..60).collect::<Vec<_>>(), (60..70).collect()]
        );
        assert!(result.coarse_ranges.is_empty());
        let seen = model.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1].1["processing_version"], 2);
        assert_eq!(seen[1].1["window"]["start"], 60);
        assert_eq!(seen[1].1["pending_tail_count"], 4);
        assert_eq!(seen[1].1["cues"][0]["index"], 0);
        assert_eq!(seen[1].1["cues"][0]["text"], "w60");
        assert!(seen[1].1["confirmed_context_before"][0]
            .as_str()
            .unwrap()
            .contains("w59."));
        assert!(seen[1].1["source_complete"].as_bool().unwrap());
        drop(seen);
        let cold = Model::new(2, Behavior::Unknown);
        let replay = run(&input, &*stores.checkpoints, &cold).unwrap();
        assert_eq!(result, replay);
        assert!(cold.seen.lock().unwrap().is_empty());
    }
    #[test]
    fn a_group_filling_the_window_is_coarse_once_instead_of_repeated_forever() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let model = Model::new(2, Behavior::All);
        let input = source(130);
        let result = run(&input, &*stores.checkpoints, &model).unwrap();
        assert_eq!(result.coarse_ranges, vec![0..64, 64..128]);
        assert_eq!(result.groups.concat(), (0..130).collect::<Vec<_>>());
        assert_eq!(model.seen.lock().unwrap().len(), 3);
    }
    #[test]
    fn source_ends_unfinished_or_single_cue_is_oversized_preserves_coarse_original() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let model = Model::new(2, Behavior::All);
        let mut input = source(3);
        input.cues[2].text = "and then".into();
        let result = run(&input, &*stores.checkpoints, &model).unwrap();
        assert_eq!(result.coarse_ranges, vec![0..3]);
        let mut huge = source(1);
        huge.cues[0].text = "x".repeat(MAX_CHARACTERS + 1);
        let before = model.seen.lock().unwrap().len();
        let result = run(&huge, &*stores.checkpoints, &model).unwrap();
        assert_eq!(result.groups, vec![vec![0]]);
        assert_eq!(result.coarse_ranges, vec![0..1]);
        assert_eq!(model.seen.lock().unwrap().len(), before);
    }
    #[test]
    fn endpoint_pairs_remain_invalid_and_the_saved_model_bytes_are_unchanged() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let model = Model::new(2, Behavior::Endpoints);
        let result = run(&source(51), &*stores.checkpoints, &model).unwrap();
        assert_eq!(result.groups, vec![(0..51).collect::<Vec<_>>()]);
        assert_eq!(result.coarse_ranges, vec![0..51]);
        let issue = &result.window_issues[0];
        assert!(issue.reason.contains("groups[0][1]") && issue.reason.contains("18"));
        assert_eq!(
            stores
                .checkpoints
                .raw_response(&issue.task_id)
                .unwrap()
                .unwrap(),
            br#"{"groups":[[0,18],[19,32],[33,41],[42,50]]}"#
        );
    }
    #[test]
    fn saved_v1_success_and_unknown_never_automatically_upgrade_or_send_v2() {
        for behavior in [Behavior::Each, Behavior::Unknown] {
            let stores = linewise_storage::SqliteStores::memory().unwrap();
            let old = Model::new(1, behavior);
            let input = source(5);
            let first = run(&input, &*stores.checkpoints, &old);
            let new = Model::new(2, Behavior::All);
            let replay = run(&input, &*stores.checkpoints, &new);
            assert_eq!(first.is_ok(), replay.is_ok());
            assert!(new.seen.lock().unwrap().is_empty());
        }
    }
    #[test]
    fn optional_window_failures_keep_complete_original_then_continue_and_replay_without_calls() {
        for behavior in [
            Behavior::MissingFirst,
            Behavior::HttpFirst,
            Behavior::JsonFirst,
        ] {
            let stores = linewise_storage::SqliteStores::memory().unwrap();
            let model = Model::new(2, behavior);
            let input = source(130);
            let result = run(&input, &*stores.checkpoints, &model).unwrap();
            assert_eq!(result.groups.concat(), (0..130).collect::<Vec<_>>());
            assert_eq!(result.coarse_ranges, vec![0..64]);
            assert_eq!(result.window_issues.len(), 1);
            let issue = &result.window_issues[0];
            assert_eq!((issue.first_cue_index, issue.end_cue_index), (0, 64));
            assert_eq!((issue.start_ms, issue.end_ms), (0, 6400));
            assert!(issue.review_notice().contains("句界待核对"));
            assert!(model.seen.lock().unwrap().len() > 1);
            if matches!(behavior, Behavior::HttpFirst) {
                assert!(issue.reason.contains("400"));
                assert!(stores
                    .checkpoints
                    .raw_response(&issue.task_id)
                    .unwrap()
                    .is_none());
                assert!(matches!(
                    stores
                        .checkpoints
                        .dispatch_audit(&issue.task_id)
                        .unwrap()
                        .last()
                        .unwrap()
                        .event,
                    DispatchAuditEvent::PermanentRejected { code: 400, .. }
                ));
            } else {
                let raw = stores
                    .checkpoints
                    .raw_response(&issue.task_id)
                    .unwrap()
                    .unwrap();
                if matches!(behavior, Behavior::MissingFirst) {
                    let bad: serde_json::Value = serde_json::from_slice(&raw).unwrap();
                    assert_eq!(bad["groups"][0].as_array().unwrap().len(), 63);
                    assert!(issue.reason.contains("63"));
                } else {
                    assert_eq!(raw, b"{\"groups\":");
                }
            }
            let before = stores.checkpoints.trace(&issue.task_id).unwrap();
            let cold = Model::new(2, Behavior::Unknown);
            assert_eq!(run(&input, &*stores.checkpoints, &cold).unwrap(), result);
            assert!(cold.seen.lock().unwrap().is_empty());
            assert_eq!(stores.checkpoints.trace(&issue.task_id).unwrap(), before);
        }
    }
    #[test]
    fn explicit_new_attempt_can_use_v2_even_with_an_old_successful_window() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let old = Model::new(1, Behavior::FailSecond);
        let input = source(70);
        assert!(run(&input, &*stores.checkpoints, &old).is_err());
        assert_eq!(old.seen.lock().unwrap().len(), 2);
        let mut new = Model::new(2, Behavior::Carry);
        new.upgrade = true;
        let result = run(&input, &*stores.checkpoints, &new).unwrap();
        assert_eq!(result.groups.concat(), (0..70).collect::<Vec<_>>());
        assert!(new
            .seen
            .lock()
            .unwrap()
            .iter()
            .all(|(_, value)| value["processing_version"] == 2));
    }
    struct BrokenJournal {
        identity: bool,
    }
    impl CheckpointRepo for BrokenJournal {
        fn latest(
            &self,
            task: &str,
        ) -> Result<Option<linewise_core::execution::Checkpoint>, StorageError> {
            if self.identity {
                Ok(Some(linewise_core::execution::Checkpoint {
                    task_id: task.into(),
                    request_hash: "f".repeat(64),
                    step: DispatchStep::Sent,
                    response_hash: None,
                }))
            } else {
                Err(StorageError::Corrupt("synthetic damaged journal".into()))
            }
        }
        fn save(&self, _: &linewise_core::execution::Checkpoint) -> Result<(), StorageError> {
            unreachable!()
        }
        fn save_response(
            &self,
            _: &linewise_core::execution::Checkpoint,
            _: &[u8],
        ) -> Result<(), StorageError> {
            unreachable!()
        }
        fn raw_response(&self, _: &str) -> Result<Option<Vec<u8>>, StorageError> {
            unreachable!()
        }
        fn trace(
            &self,
            _: &str,
        ) -> Result<Vec<linewise_core::execution::Checkpoint>, StorageError> {
            unreachable!()
        }
    }
    #[test]
    fn cancelled_and_integrity_failures_remain_hard_errors() {
        let input = source(70);
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let cancelled = Model::new(2, Behavior::Cancelled);
        assert!(matches!(
            run(&input, &*stores.checkpoints, &cancelled),
            Err(AppError::Provider(ProviderError::Cancelled))
        ));
        let model = Model::new(2, Behavior::Each);
        assert!(matches!(
            run(&input, &BrokenJournal { identity: false }, &model),
            Err(AppError::Storage(StorageError::Corrupt(_)))
        ));
        assert!(matches!(
            run(&input, &BrokenJournal { identity: true }, &model),
            Err(AppError::Invalid(_))
        ));
        assert!(model.seen.lock().unwrap().is_empty());
        let token = CancellationToken::default();
        token.cancel();
        assert!(matches!(
            futures::executor::block_on(super::group(
                &*stores.checkpoints,
                &model,
                &input,
                &token,
                |_| {}
            )),
            Err(AppError::Cancelled)
        ));
        assert!(model.seen.lock().unwrap().is_empty());
    }
    #[test]
    fn window_diagnostic_and_coarse_fidelity_reach_the_compatible_batch_build_result() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let model = std::sync::Arc::new(Model::new(2, Behavior::Endpoints));
        let mut app = crate::App::new(stores, model);
        let input = source(51);
        let built = futures::executor::block_on(app.build_audio_batch_material_with_issues(
            &"a".repeat(64),
            "recipe",
            input.clone(),
            input.clone(),
            vec![],
        ))
        .unwrap();
        assert_eq!(built.material.raw, input);
        assert_eq!(built.material.sentences.len(), 1);
        assert_eq!(
            built.material.sentences[0].fidelity,
            linewise_core::SplitFidelity::Degraded
        );
        assert!(built.material.sentences[0].words.is_empty());
        assert_eq!(built.window_issues[0].first_cue_index, 0);
        assert_eq!(built.window_issues[0].end_cue_index, 51);
        assert!(built.window_issues[0]
            .review_notice()
            .contains("groups[0][1]"));
        assert!(built.window_issues[0]
            .review_notice()
            .contains(&built.window_issues[0].task_id));
    }
    #[test]
    fn coarse_ranges_reach_saved_material_without_word_precision_claims() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let model = std::sync::Arc::new(Model::new(2, Behavior::All));
        let mut app = crate::App::new(stores, model);
        let input = source(70);
        let material = futures::executor::block_on(app.build_audio_batch_material(
            &"a".repeat(64),
            "recipe",
            input.clone(),
            input,
            vec![],
        ))
        .unwrap();
        assert_eq!(
            material.sentences[0].fidelity,
            linewise_core::SplitFidelity::Degraded
        );
        assert!(material.sentences[0].words.is_empty());
        assert_eq!(material.sentences[0].first_cue_index, 0);
        assert_eq!(material.sentences[0].last_cue_index, 63);
    }
}
