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
    CueGroupsAndTextV3,
    CueGroupsAndTextV4,
    SemanticTextFirstV5,
    ReferencedProcessedTextV6,
    EndpointProcessedTextV7,
    EndpointProcessedTextV8,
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
    ProcessSourceTextBatchV1,
    ReviewSourceTextBatchV1,
    ProcessReferencedTextBatchV1,
    ReviewReferencedTextBatchV1,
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
/// V3 separates valid source ownership from optional cleanup/MT field errors.
/// Missing and explicit null are distinct, so two aliases can never silently win.
#[derive(Debug, Clone, Default)]
pub enum BatchOptionalField {
    #[default]
    Missing,
    Present(Box<serde_json::value::RawValue>),
}
impl BatchOptionalField {
    pub fn is_missing(&self) -> bool {
        matches!(self, Self::Missing)
    }
}
impl<'de> Deserialize<'de> for BatchOptionalField {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Box::<serde_json::value::RawValue>::deserialize(deserializer).map(Self::Present)
    }
}
impl Serialize for BatchOptionalField {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Missing => serializer.serialize_unit(),
            Self::Present(value) => value.serialize(serializer),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranscriptBatchResponseV3 {
    pub schema_version: u32,
    pub groups: Vec<ProcessedCueGroupV3>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessedCueGroupV3 {
    pub cue_indices: Vec<usize>,
    #[serde(default, skip_serializing_if = "BatchOptionalField::is_missing")]
    pub edit_script: BatchOptionalField,
    #[serde(default, skip_serializing_if = "BatchOptionalField::is_missing")]
    pub script: BatchOptionalField,
    #[serde(default, skip_serializing_if = "BatchOptionalField::is_missing")]
    pub translation: BatchOptionalField,
}
#[derive(Debug, Clone, Default)]
pub struct DecodedCueGroupAux {
    pub script: Option<EditScript>,
    pub translation: Option<String>,
    pub edit_error: Option<String>,
    pub translation_error: Option<String>,
}
impl ProcessedCueGroupV3 {
    /// Field shape only. Source-span/evidence safety still requires the existing
    /// per-sentence guard. An invalid edit also invalidates its associated MT.
    pub fn decode_auxiliary(&self) -> DecodedCueGroupAux {
        let mut decoded = DecodedCueGroupAux::default();
        if !self.edit_script.is_missing() && !self.script.is_missing() {
            decoded.edit_error = Some("both edit_script and script are present".into());
            return decoded;
        }
        let edit = if self.edit_script.is_missing() {
            &self.script
        } else {
            &self.edit_script
        };
        if let BatchOptionalField::Present(value) = edit {
            if value.get().trim() != "null" {
                match serde_json::from_str::<EditScript>(value.get()) {
                    Ok(script) if script.schema_version == crate::EDIT_SCRIPT_SCHEMA_VERSION => {
                        decoded.script = Some(script)
                    }
                    _ => {
                        decoded.edit_error =
                            Some("edit program must be an EditScript v2 object or null".into());
                        return decoded;
                    }
                }
            }
        }
        if let BatchOptionalField::Present(value) = &self.translation {
            match serde_json::from_str::<Option<String>>(value.get()) {
                Ok(None) => {}
                Ok(Some(text)) if !text.trim().is_empty() => decoded.translation = Some(text),
                _ => {
                    decoded.translation_error =
                        Some("translation must be a nonempty string or null".into())
                }
            }
        }
        decoded
    }
}
/// Same strict coverage/order/schema rules as V1/V2, independent of auxiliary
/// field validity. Never repair, sort, fill or discard a known source group.
pub fn validate_grouped_response_v3(
    source: &[SubtitleCue],
    response: &TranscriptBatchResponseV3,
) -> Result<Vec<Sentence>, String> {
    let partition = TranscriptBatchResponse {
        schema_version: response.schema_version,
        groups: response
            .groups
            .iter()
            .map(|group| ProcessedCueGroup {
                cue_indices: group.cue_indices.clone(),
                script: None,
                translation: None,
            })
            .collect(),
    };
    validate_grouped_response(source, &partition)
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
/// The accepted text plan's author, never a quota/failover preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinalTextOrigin {
    Primary,
    Review,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinalTranslationCompletion {
    pub schema_version: u32,
    pub origin: FinalTextOrigin,
    pub origin_members: Vec<Vec<FinalTextOrigin>>,
    pub final_text_hashes: Vec<String>,
}
impl FinalTranslationCompletion {
    pub fn validate(&self, items: &[TranslationBatchItem]) -> Result<(), &'static str> {
        if self.schema_version != 1
            || self.origin_members.len() != items.len()
            || self.final_text_hashes.len() != items.len()
        {
            return Err("invalid final translation scope");
        }
        for ((members, hash), item) in self
            .origin_members
            .iter()
            .zip(&self.final_text_hashes)
            .zip(items)
        {
            if members.is_empty()
                || members.windows(2).any(|p| p[0] >= p[1])
                || *hash != crate::cachekey::content_hash(item.text.as_bytes())
                || self.origin
                    != if members.contains(&FinalTextOrigin::Review) {
                        FinalTextOrigin::Review
                    } else {
                        FinalTextOrigin::Primary
                    }
            {
                return Err("final translation origin or text differs");
            }
        }
        Ok(())
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion: Option<FinalTranslationCompletion>,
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
    crate::batch_audio_seam::reconcile(&mut prefix, &mut next);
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
        assert_eq!(
            serde_json::to_value(BatchTextRecipe::CueGroupsAndTextV3).unwrap(),
            "cue_groups_and_text_v3"
        );
        assert_eq!(
            serde_json::to_value(BatchTextRecipe::CueGroupsAndTextV4).unwrap(),
            "cue_groups_and_text_v4"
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
    fn response_v3(value: serde_json::Value) -> TranscriptBatchResponseV3 {
        serde_json::from_str(&value.to_string()).unwrap()
    }
    fn program() -> serde_json::Value {
        serde_json::json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":11},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
    }
    #[test]
    fn v3_preserves_valid_partition_while_rejecting_bad_edits_and_their_mt_locally() {
        let response = response_v3(serde_json::json!({"schema_version":1,"groups":[
            {"cue_indices":[0,1],"edit_script":"copied source is not an edit program","translation":"must be discarded"},
            {"cue_indices":[2],"edit_script":null,"translation":"valid translation"}]}));
        let sentences = validate_grouped_response_v3(&cues(), &response).unwrap();
        assert_eq!(sentences.len(), 2);
        assert_eq!(sentences[0].first_cue_index, 0);
        assert_eq!(sentences[0].last_cue_index, 1);
        let bad = response.groups[0].decode_auxiliary();
        assert!(bad.edit_error.is_some());
        assert!(bad.script.is_none());
        assert!(bad.translation.is_none());
        let good = response.groups[1].decode_auxiliary();
        assert!(good.edit_error.is_none());
        assert_eq!(good.translation.as_deref(), Some("valid translation"));
        assert_eq!(response.groups[0].cue_indices, vec![0, 1]);
    }
    #[test]
    fn v3_presence_distinguishes_missing_from_null_and_rejects_both_aliases() {
        let missing: ProcessedCueGroupV3 = serde_json::from_str(r#"{"cue_indices":[0]}"#).unwrap();
        assert!(missing.edit_script.is_missing());
        assert!(missing.script.is_missing());
        assert!(serde_json::to_value(&missing)
            .unwrap()
            .get("edit_script")
            .is_none());
        let null: ProcessedCueGroupV3 =
            serde_json::from_str(r#"{"cue_indices":[0],"edit_script":null}"#).unwrap();
        assert!(!null.edit_script.is_missing());
        assert_eq!(
            serde_json::to_value(null).unwrap()["edit_script"],
            serde_json::Value::Null
        );
        for (canonical, alias) in [
            (serde_json::Value::Null, serde_json::Value::Null),
            (program(), serde_json::Value::Null),
            (serde_json::Value::Null, program()),
        ] {
            let response = response_v3(
                serde_json::json!({"schema_version":1,"groups":[{"cue_indices":[0,1,2],"edit_script":canonical,"script":alias,"translation":"discard"}]}),
            );
            assert!(validate_grouped_response_v3(&cues(), &response).is_ok());
            let aux = response.groups[0].decode_auxiliary();
            assert!(aux.edit_error.is_some());
            assert!(aux.script.is_none() && aux.translation.is_none());
        }
        let alias = response_v3(
            serde_json::json!({"schema_version":1,"groups":[{"cue_indices":[0,1,2],"script":program(),"translation":"kept"}]}),
        );
        let aux = alias.groups[0].decode_auxiliary();
        assert!(aux.edit_error.is_none());
        assert!(aux.script.is_some());
        assert_eq!(aux.translation.as_deref(), Some("kept"));
    }
    #[test]
    fn v3_invalid_translation_does_not_discard_a_well_formed_edit_program() {
        for mt in [
            serde_json::json!(12),
            serde_json::json!(true),
            serde_json::json!({"text":"not a string"}),
            serde_json::json!([]),
            serde_json::json!("  "),
        ] {
            let response = response_v3(
                serde_json::json!({"schema_version":1,"groups":[{"cue_indices":[0,1,2],"edit_script":program(),"translation":mt}]}),
            );
            let aux = response.groups[0].decode_auxiliary();
            assert!(aux.script.is_some());
            assert!(aux.edit_error.is_none());
            assert!(aux.translation_error.is_some());
            assert!(aux.translation.is_none());
        }
    }
    #[test]
    fn v3_bad_edit_types_schema_and_internal_duplicates_are_not_repaired() {
        for edit in [
            serde_json::json!("source"),
            serde_json::json!([]),
            serde_json::json!(true),
            serde_json::json!(7),
            serde_json::json!({"text":"source"}),
            serde_json::json!({"schema_version":99,"ops":[]}),
        ] {
            let response = response_v3(
                serde_json::json!({"schema_version":1,"groups":[{"cue_indices":[0,1,2],"edit_script":edit,"translation":"discard"}]}),
            );
            let aux = response.groups[0].decode_auxiliary();
            assert!(aux.edit_error.is_some());
            assert!(aux.script.is_none() && aux.translation.is_none());
        }
        let response:TranscriptBatchResponseV3=serde_json::from_str(r#"{"schema_version":1,"groups":[{"cue_indices":[0,1,2],"edit_script":{"schema_version":2,"schema_version":2,"ops":[]},"translation":"discard"}]}"#).unwrap();
        assert!(validate_grouped_response_v3(&cues(), &response).is_ok());
        assert!(response.groups[0].decode_auxiliary().edit_error.is_some());
    }
    #[test]
    fn v3_schema_and_coverage_stay_strict_independent_of_auxiliary_fields() {
        for groups in [
            vec![vec![0, 1]],
            vec![vec![0, 1], vec![1, 2]],
            vec![vec![1, 0], vec![2]],
            vec![vec![0, 1, 3]],
        ] {
            let response = response_v3(
                serde_json::json!({"schema_version":1,"groups":groups.into_iter().map(|cue_indices|serde_json::json!({"cue_indices":cue_indices,"edit_script":null})).collect::<Vec<_>>()}),
            );
            assert!(validate_grouped_response_v3(&cues(), &response).is_err());
        }
        for raw in [
            r#"{"schema_version":1,"groups":[{"cue_indices":[0],"edit_script":null,"edit_script":null}]}"#,
            r#"{"schema_version":1,"groups":[{"cue_indices":[true],"edit_script":null}]}"#,
            r#"{"schema_version":1,"groups":[{"cue_indices":[0],"unexpected":true}]}"#,
        ] {
            assert!(serde_json::from_str::<TranscriptBatchResponseV3>(raw).is_err());
        }
        let wrong =
            response_v3(serde_json::json!({"schema_version":2,"groups":[{"cue_indices":[0,1,2]}]}));
        assert!(validate_grouped_response_v3(&cues(), &wrong).is_err());
        assert!(serde_json::from_str::<TranscriptBatchResponse>(r#"{"schema_version":1,"groups":[{"cue_indices":[0],"script":"still invalid for historical V1/V2"}]}"#).is_err());
    }
}
