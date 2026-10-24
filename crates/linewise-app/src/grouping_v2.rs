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
        let grouped: SentenceGrouping =
            executor::execute(journal, provider, &task, &bytes)
                .await
                .map_err(|error| text_failure_version(journal, &task, error, 2))?;
        active(cancel)?;
        segment_cues(&source.cues[start..end], &grouped.groups).map_err(|error| {
            text_failure_version(
                journal,
                &task,
                AppError::ResponseFormat(format!(
                    "grouping coverage: {}",
                    error.diagnostic(&grouped.groups, end - start)
                )),
                2,
            )
        })?;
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
            let groups: Vec<Vec<usize>> = match self.behavior {
                Behavior::Each | Behavior::FailSecond => (0..n).map(|i| vec![i]).collect(),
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
        let error = run(&source(51), &*stores.checkpoints, &model).unwrap_err();
        let AppError::TextStageFailure { task_id, cause, .. } = error else {
            panic!("typed semantic failure required")
        };
        assert!(
            matches!(*cause,AppError::ResponseFormat(ref reason) if reason.contains("groups[0][1]")&&reason.contains("18"))
        );
        assert_eq!(
            stores.checkpoints.raw_response(&task_id).unwrap().unwrap(),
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
