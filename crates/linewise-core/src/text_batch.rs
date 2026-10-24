//! Explicit bounded batch-text protocol. No IO, dispatch or generated timing.
use crate::{EditScript, Sentence, SubtitleCue, WordSpan};
use serde::{Deserialize, Serialize};
pub const MAX_CUES: usize = 24;
pub const MAX_ITEMS: usize = 16;
pub const MAX_TEXT_CHARACTERS: usize = 2400;
pub const MAX_INPUT_BYTES: usize = 24 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;
pub const MAX_CONTEXT_CHARACTERS: usize = 512;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchTextRecipe {
    CueGroupsAndTextV1,
    CueGroupsAndTextV2,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextBatchCapability {
    pub joint: bool,
    pub rewrite: bool,
    pub translate: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextBatchOperation {
    ProcessTranscriptBatchV1,
    RewriteBatchV1,
    TranslateBatchV1,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextBatchWindow {
    pub parent_request_hash: String,
    pub start: usize,
    pub end: usize,
    pub pending_tail_count: usize,
    pub source_complete: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextBatchCue {
    pub index: usize,
    pub text: String,
    pub words: Vec<WordSpan>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranscriptBatchRequest {
    pub operation: TextBatchOperation,
    pub recipe: BatchTextRecipe,
    pub schema_version: u32,
    pub language: String,
    pub target_language: String,
    pub window: TextBatchWindow,
    pub context_before: Vec<String>,
    pub context_after: Vec<String>,
    pub cues: Vec<TextBatchCue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_groups: Option<Vec<Vec<usize>>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranscriptBatchResponse {
    pub schema_version: u32,
    pub groups: Vec<ProcessedCueGroup>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessedCueGroup {
    pub cue_indices: Vec<usize>,
    pub script: Option<EditScript>,
    pub translation: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RewriteBatchItem {
    pub index: usize,
    pub raw_text: String,
    pub words: Vec<WordSpan>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RewriteBatchRequest {
    pub operation: TextBatchOperation,
    pub recipe: BatchTextRecipe,
    pub schema_version: u32,
    pub language: String,
    pub target_language: String,
    pub window: TextBatchWindow,
    pub context_before: Vec<String>,
    pub context_after: Vec<String>,
    pub items: Vec<RewriteBatchItem>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RewriteBatchResponse {
    pub schema_version: u32,
    pub items: Vec<RewrittenBatchItem>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RewrittenBatchItem {
    pub index: usize,
    pub script: Option<EditScript>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranslationBatchItem {
    pub index: usize,
    pub text: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranslateBatchRequest {
    pub operation: TextBatchOperation,
    pub recipe: BatchTextRecipe,
    pub schema_version: u32,
    pub language: String,
    pub target_language: String,
    pub window: TextBatchWindow,
    pub context_before: Vec<String>,
    pub context_after: Vec<String>,
    pub items: Vec<TranslationBatchItem>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranslateBatchResponse {
    pub schema_version: u32,
    pub items: Vec<TranslatedBatchItem>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranslatedBatchItem {
    pub index: usize,
    pub translation: String,
}

/// Validate the whole source ownership partition before any edit/translation
/// is adopted. A malformed grouping is never sorted, deduplicated or repaired.
pub fn validate_grouped_response(
    source: &[SubtitleCue],
    response: &TranscriptBatchResponse,
) -> Result<Vec<Sentence>, String> {
    if response.schema_version != 1 {
        return Err("batch text response schema_version must be 1".into());
    }
    let groups = response
        .groups
        .iter()
        .map(|g| g.cue_indices.clone())
        .collect::<Vec<_>>();
    crate::segment_cues(source, &groups).map_err(|error| error.diagnostic(&groups, source.len()))
}
/// Unreturned known items can be marked locally unavailable. Unknown or
/// duplicate indices invalidate the whole item response, never just that row.
pub fn validate_item_indices(
    indices: impl IntoIterator<Item = usize>,
    total: usize,
) -> Result<Vec<usize>, String> {
    let mut seen = std::collections::BTreeSet::new();
    for index in indices {
        if index >= total {
            return Err(format!(
                "batch items index={index} outside expected 0..{total}"
            ));
        }
        if !seen.insert(index) {
            return Err(format!("batch items duplicate index={index}"));
        }
    }
    Ok((0..total).filter(|i| !seen.contains(i)).collect())
}
/// Existing append-only coordinate mapping, moved here so the new batch
/// candidate and the old bootstrap path use one implementation.
pub fn compose_prefix(
    mut prefix: crate::execution::Material,
    mut next: crate::execution::Material,
    coarse_tail: bool,
) -> crate::execution::Material {
    let raw_id = prefix.raw.cues.last().map_or(0, |cue| cue.id + 1);
    let linear_id = prefix.linear.cues.last().map_or(0, |cue| cue.id + 1);
    let cue_offset = prefix.linear.cues.len() as u32;
    let sentence_offset = prefix.sentences.len() as u64;
    for cue in &mut next.raw.cues {
        cue.id += raw_id;
    }
    for cue in &mut next.linear.cues {
        cue.id += linear_id;
    }
    for sentence in &mut next.sentences {
        sentence.id += sentence_offset;
        sentence.first_cue_index += cue_offset;
        sentence.last_cue_index += cue_offset;
    }
    if coarse_tail {
        if let Some(last) = next.sentences.last_mut() {
            last.fidelity = crate::SplitFidelity::Degraded;
            last.words.clear();
        }
    }
    prefix.raw.cues.extend(next.raw.cues);
    prefix.linear.cues.extend(next.linear.cues);
    prefix.sentences.extend(next.sentences);
    prefix
}
#[cfg(test)]
mod tests {
    use super::*;
    fn cues() -> Vec<SubtitleCue> {
        (0..3)
            .map(|i| SubtitleCue {
                id: i,
                start_ms: i * 1000,
                end_ms: (i + 1) * 1000,
                text: format!("Fragment {i}."),
                end_estimated: false,
                words: vec![],
            })
            .collect()
    }
    fn response(groups: Vec<Vec<usize>>) -> TranscriptBatchResponse {
        TranscriptBatchResponse {
            schema_version: 1,
            groups: groups
                .into_iter()
                .map(|cue_indices| ProcessedCueGroup {
                    cue_indices,
                    script: None,
                    translation: None,
                })
                .collect(),
        }
    }
    #[test]
    fn complete_group_coverage_is_checked_before_any_edit_or_translation() {
        let source = cues();
        assert_eq!(
            validate_grouped_response(&source, &response(vec![vec![0, 1], vec![2]]))
                .unwrap()
                .len(),
            2
        );
        let error = validate_grouped_response(&source, &response(vec![vec![0, 2]])).unwrap_err();
        assert!(error.contains("groups[0][1]"));
        assert!(
            validate_grouped_response(&source, &response(vec![vec![0, 1], vec![1, 2]])).is_err()
        );
        assert!(validate_grouped_response(&source, &response(vec![vec![0, 1]])).is_err());
    }
    #[test]
    fn item_scope_rejects_duplicates_and_unknowns_but_reports_missing_separately() {
        assert_eq!(validate_item_indices([0, 2], 3).unwrap(), vec![1]);
        assert!(validate_item_indices([0, 0], 3)
            .unwrap_err()
            .contains("duplicate"));
        assert!(validate_item_indices([0, 3], 3)
            .unwrap_err()
            .contains("outside"));
    }
    #[test]
    fn protocol_names_and_optional_fixed_groups_have_stable_json_shapes() {
        assert_eq!(
            serde_json::to_value(TextBatchOperation::ProcessTranscriptBatchV1).unwrap(),
            "process_transcript_batch_v1"
        );
        assert_eq!(
            serde_json::to_value(BatchTextRecipe::CueGroupsAndTextV1).unwrap(),
            "cue_groups_and_text_v1"
        );
        assert_eq!(
            serde_json::to_value(BatchTextRecipe::CueGroupsAndTextV2).unwrap(),
            "cue_groups_and_text_v2"
        );
        let req = TranscriptBatchRequest {
            operation: TextBatchOperation::ProcessTranscriptBatchV1,
            recipe: BatchTextRecipe::CueGroupsAndTextV1,
            schema_version: 1,
            language: "en".into(),
            target_language: String::new(),
            window: TextBatchWindow {
                parent_request_hash: "a".repeat(64),
                start: 0,
                end: 1,
                pending_tail_count: 0,
                source_complete: true,
            },
            context_before: vec![],
            context_after: vec![],
            cues: vec![TextBatchCue {
                index: 0,
                text: "One whole sentence.".into(),
                words: vec![],
            }],
            fixed_groups: None,
        };
        let wire = serde_json::to_value(&req).unwrap();
        assert!(wire.get("fixed_groups").is_none());
        let mut known = req;
        known.fixed_groups = Some(vec![vec![0]]);
        assert_eq!(
            serde_json::to_value(known).unwrap()["fixed_groups"],
            serde_json::json!([[0]])
        );
    }
    #[test]
    fn source_join_keeps_original_boundary_whitespace() {
        let mut source = cues();
        source.truncate(2);
        source[0].text = "  I".into();
        source[1].text = " study  ".into();
        assert_eq!(
            validate_grouped_response(&source, &response(vec![vec![0, 1]])).unwrap()[0].raw_text,
            "  I study  "
        );
    }
    #[test]
    fn compose_uses_the_existing_single_global_coordinate_mapping() {
        let mut source = cues();
        source.truncate(1);
        let sentence = crate::segment_cues(&source, &[vec![0]]).unwrap();
        let base = crate::execution::Material {
            material_id: "course".into(),
            source_hash: "a".repeat(64),
            processing_fingerprint: "p".into(),
            raw: crate::Subtitle {
                lang: "en".into(),
                cues: source.clone(),
            },
            linear: crate::Subtitle {
                lang: "en".into(),
                cues: source,
            },
            sentences: sentence,
        };
        let mut next = base.clone();
        next.raw.cues[0].start_ms = 1000;
        next.raw.cues[0].end_ms = 2000;
        next.linear.cues = next.raw.cues.clone();
        next.sentences[0].start_ms = 1000;
        next.sentences[0].end_ms = 2000;
        let composed = compose_prefix(base.clone(), next, true);
        assert_eq!(composed.raw.cues[1].id, 1);
        assert_eq!(composed.sentences[1].first_cue_index, 1);
        assert_eq!(composed.sentences[1].id, 1);
        assert_eq!(composed.sentences[0], base.sentences[0]);
        assert_eq!(
            composed.sentences[1].fidelity,
            crate::SplitFidelity::Degraded
        );
    }
}
