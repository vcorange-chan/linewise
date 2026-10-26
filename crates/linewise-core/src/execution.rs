//! 实际执行器的完整前置条件，与只校偏序的 task 助手分离。零 IO。
use crate::{cachekey::content_hash, DispatchStep, Sentence, Subtitle};
use serde::{Deserialize, Serialize};

/// 原始材料和派生结果一起保留；当前最小消费者为字幕处理链。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    pub material_id: String,
    pub source_hash: String,
    pub processing_fingerprint: String,
    pub raw: Subtitle,
    pub linear: Subtitle,
    pub sentences: Vec<Sentence>,
}
impl Material {
    pub fn sentence_ids(&self) -> Vec<String> {
        let mut ordinals = std::collections::BTreeMap::new();
        self.sentences
            .iter()
            .map(|sentence| {
                let ordinal = ordinals
                    .entry((sentence.first_cue_index, sentence.last_cue_index))
                    .or_insert(0);
                let id = sentence.stable_id(&self.material_id, *ordinal).0;
                *ordinal += 1;
                id
            })
            .collect()
    }
}

/// A consistent review baseline; analysis and choices follow material sentence order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialReviewSnapshot {
    pub material: Material,
    pub analyses: Vec<Option<SentenceAnalysis>>,
    pub choices: Vec<SentenceChoice>,
}
/// Final prepared text and optional sealed same-timeline audio commit together.
/// Media must be paired: both Some preserves the original serialized shape;
/// both None is a genuinely media-free course, never a request to remove audio.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedCourseMutation {
    pub parent_request_id: String,
    pub worker: crate::processing_queue::WorkerLease,
    pub generation: u64,
    pub expected: MaterialReviewSnapshot,
    pub expected_media: Option<MediaAssets>,
    pub analyses: Vec<SentenceAnalysis>,
    pub next_media: Option<MediaAssets>,
}
/// Choice, optional revision fork and command response commit in one transaction.
pub struct SentenceReviewMutation {
    pub request_id: String,
    pub fingerprint: String,
    pub expected: MaterialReviewSnapshot,
    pub choice: SentenceChoice,
    pub revision_id: String,
    pub original_result: Vec<u8>,
    pub revision_result: Vec<u8>,
    pub now_ms: i64,
}

/// A manual structural revision and its receipt share the existing review transaction.
/// `unchanged` maps old/new ordinals and is revalidated before retaining SRS state.
pub struct SentenceStructureMutation {
    pub request_id: String,
    pub fingerprint: String,
    pub expected: MaterialReviewSnapshot,
    pub revised: MaterialReviewSnapshot,
    pub expected_media: MediaAssets,
    pub unchanged: Vec<(usize, usize)>,
    pub result: Vec<u8>,
    pub now_ms: i64,
}

/// 每句的持久清洗证据与译文；清洗文本始终从原句和脚本派生。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceAnalysis {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_timing_policy: Option<crate::mute::WordTimingPolicy>,
    #[serde(default)]
    pub translation_source_hash: Option<String>,
    pub sentence_id: String,
    pub script: Option<crate::edit_script::EditScript>,
    pub target_language: String,
    pub translation: String,
    pub fallback_reason: Option<String>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceChoice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback_bounds: Option<crate::sentence_playback_bounds::UserPlaybackBounds>,
    pub sentence_id: String,
    pub restored: bool,
    pub adopted_ungrounded: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadingReason {
    MissingAudio,
    SegmentationFailed,
    AlignmentUnavailable,
    AlignmentFailed,
    /// Complete original text retained alongside an automatic playable excerpt.
    SentenceSource,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadingDraft {
    pub material_id: String,
    pub source_hash: String,
    pub processing_fingerprint: String,
    pub language: String,
    pub raw_text: String,
    pub sentences: Vec<String>,
    pub reason: ReadingReason,
}

/// Persistent source coverage of an automatically produced sentence course.
/// This is not a listening confirmation and never verifies word clocks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeSentenceCourseProvenance {
    pub recipe: String,
    pub source_request_id: String,
    pub source_reading_id: String,
    pub source_hash: String,
    pub report_sha256: String,
    pub pcm_sha256: String,
    pub sentences_sha256: String,
    pub duration_ms: u64,
    pub source_sentence_count: usize,
    pub playable_source_sentence_count: usize,
    pub complete_source_coverage: bool,
    pub units: Vec<NativeSentenceUnitCoverage>,
    pub word_timing_verified: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeSentenceUnitCoverage {
    pub sentence_start: usize,
    pub sentence_end: usize,
    pub course_sentence_index: Option<usize>,
    pub kind: crate::sentence_boundary_v2::BoundaryKindV2,
    pub playback: Option<crate::acoustic_boundary::TimeRange>,
    pub issues: Vec<crate::sentence_boundary_v2::BoundaryIssueV2>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeSentenceCoverageSummary {
    pub source_reading_id: String,
    pub source_sentence_count: usize,
    pub playable_source_sentence_count: usize,
    pub playable_unit_count: usize,
    pub coarse_unit_count: usize,
    pub complete_source_coverage: bool,
    pub word_timing_verified: bool,
}
impl NativeSentenceCourseProvenance {
    pub fn validate(&self) -> Result<(), &'static str> {
        use crate::sentence_boundary_v2::{BoundaryKindV2, SENTENCE_BOUNDARY_RECIPE_V2};
        let hash = |value: &str| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit());
        if self.recipe != SENTENCE_BOUNDARY_RECIPE_V2
            || !valid_request_id(&self.source_request_id)
            || [
                &self.source_reading_id,
                &self.source_hash,
                &self.report_sha256,
                &self.pcm_sha256,
                &self.sentences_sha256,
            ]
            .iter()
            .any(|v| !hash(v))
            || self.word_timing_verified
            || self.duration_ms == 0
            || self.source_sentence_count == 0
            || self.units.is_empty()
        {
            return Err("invalid native sentence provenance identity");
        }
        let (mut source, mut playable, mut index, mut previous_end) = (0, 0, 0, 0);
        for unit in &self.units {
            if unit.sentence_start != source
                || unit.sentence_end <= source
                || unit.sentence_end > self.source_sentence_count
                || (unit.kind == BoundaryKindV2::Unresolved) != unit.playback.is_none()
            {
                return Err("invalid native sentence coverage partition");
            }
            match (unit.course_sentence_index, unit.playback) {
                (Some(actual), Some(range))
                    if actual == index
                        && range.start_ms < range.end_ms
                        && range.start_ms >= previous_end
                        && range.end_ms <= self.duration_ms =>
                {
                    index += 1;
                    playable += unit.sentence_end - unit.sentence_start;
                    previous_end = range.end_ms;
                }
                (None, None) => {}
                _ => return Err("invalid native sentence playable coverage"),
            }
            source = unit.sentence_end;
        }
        if source != self.source_sentence_count
            || playable != self.playable_source_sentence_count
            || self.complete_source_coverage != (playable == source)
        {
            return Err("native sentence coverage total differs");
        }
        Ok(())
    }
    pub fn summary(&self) -> NativeSentenceCoverageSummary {
        use crate::sentence_boundary_v2::BoundaryKindV2;
        NativeSentenceCoverageSummary {
            source_reading_id: self.source_reading_id.clone(),
            source_sentence_count: self.source_sentence_count,
            playable_source_sentence_count: self.playable_source_sentence_count,
            playable_unit_count: self.units.iter().filter(|u| u.playback.is_some()).count(),
            coarse_unit_count: self
                .units
                .iter()
                .filter(|u| {
                    u.playback.is_some()
                        && (u.sentence_end - u.sentence_start > 1
                            || !matches!(
                                u.kind,
                                BoundaryKindV2::Acoustic | BoundaryKindV2::ReliableCtc
                            ))
                })
                .count(),
            complete_source_coverage: self.complete_source_coverage,
            word_timing_verified: false,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaAssets {
    /// Local projection identity, sealed only after checking the saved Align
    /// artifact and its PCM. Not part of the model response or request identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acoustic_media_identity: Option<AcousticMediaIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acoustic_boundaries: Option<crate::acoustic_boundary::AcousticBoundaries>,
    #[serde(default)]
    pub source_media_path: Option<String>,
    pub material_id: String,
    pub raw_audio_path: String,
    pub clean_audio_path: String,
    pub rendered_sha256: String,
    pub contract: crate::mute::ProcessedAudioContract,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcousticMediaIdentity {
    pub pcm_sha256: String,
    pub material_evidence_hash: String,
}
impl AcousticMediaIdentity {
    pub fn validate(&self) -> bool {
        [&self.pcm_sha256, &self.material_evidence_hash]
            .iter()
            .all(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
    }
}

/// 一次请求身份内的最后持久步骤，响应引用必须由真实字节验证。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub task_id: String,
    pub request_hash: String,
    pub step: DispatchStep,
    pub response_hash: Option<String>,
}

/// 完整执行步骤：只允许连续前缀，不允许跳过响应证据。
pub fn validate_checkpoint(
    previous: Option<&Checkpoint>,
    next: &Checkpoint,
    raw: Option<&[u8]>,
) -> Result<(), &'static str> {
    if next.task_id.is_empty() || next.request_hash.len() != 64 {
        return Err("invalid task identity");
    }
    match previous {
        None if next.step != DispatchStep::Dispatched => return Err("missing dispatch intent"),
        Some(prev) if prev.task_id != next.task_id || prev.request_hash != next.request_hash => {
            return Err("request identity conflict")
        }
        Some(prev) if next.step.rank() != prev.step.rank() + 1 => {
            return Err("execution steps must be contiguous")
        }
        _ => {}
    }
    if next.step.rank() >= DispatchStep::ResponsePersisted.rank() {
        let bytes = raw.ok_or("missing raw response evidence")?;
        if next.response_hash.as_deref() != Some(content_hash(bytes).as_str()) {
            return Err("raw response digest mismatch");
        }
    } else if next.response_hash.is_some() || raw.is_some() {
        return Err("response evidence precedes response persistence");
    }
    if let Some(prev) = previous {
        if prev.response_hash.is_some() && prev.response_hash != next.response_hash {
            return Err("response evidence changed");
        }
    }
    Ok(())
}

/// 请求 UUID v7 是传输身份；不接受内容哈希或 draft_id 冒充。
pub fn valid_request_id(id: &str) -> bool {
    id.len() == 36
        && id.as_bytes().iter().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        && id.as_bytes()[14] == b'7'
        && matches!(
            id.as_bytes()[19].to_ascii_lowercase(),
            b'8' | b'9' | b'a' | b'b'
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn execution_rejects_skip_and_missing_or_changed_response() {
        let a = Checkpoint {
            task_id: "task".into(),
            request_hash: content_hash(b"req"),
            step: DispatchStep::Dispatched,
            response_hash: None,
        };
        let mut b = a.clone();
        b.step = DispatchStep::StateAdvanced;
        assert!(validate_checkpoint(Some(&a), &b, None).is_err());
        b.step = DispatchStep::Sent;
        assert!(validate_checkpoint(Some(&a), &b, None).is_ok());
        let mut c = b.clone();
        c.step = DispatchStep::ResponsePersisted;
        c.response_hash = Some(content_hash(b"actual"));
        assert!(validate_checkpoint(Some(&b), &c, None).is_err());
        assert!(validate_checkpoint(Some(&b), &c, Some(b"other")).is_err());
        assert!(validate_checkpoint(Some(&b), &c, Some(b"actual")).is_ok());
    }
}
