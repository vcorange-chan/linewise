//! Atomic append-only publication into one course. No dispatch or new queue.
use crate::{
    cachekey::content_hash,
    course_batches::CourseBatchPlan,
    execution::{
        valid_request_id, Material, MaterialReviewSnapshot, MediaAssets, SentenceAnalysis,
    },
    processing_queue::WorkerLease,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchRawEvidence {
    pub task_id: String,
    pub request_hash: String,
    pub response_hash: String,
}
/// Immutable accepted native prefix; never a whole-response or exit proof.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchLocalChunkEvidence {
    pub plan_id: String,
    pub parent_task_id: String,
    pub parent_request_hash: String,
    pub next_index: u64,
    pub next_frame: u64,
    pub chain_hash: String,
}
/// A reviewed suffix and its full-source audio become visible together. The
/// prior published prefix is compared; only evidence-bound seam padding may
/// be reclaimed atomically with the new suffix, without editing source/words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchPreparedMedia {
    pub expected_prefix: Option<MaterialReviewSnapshot>,
    pub expected_media: MediaAssets,
    pub next_media: MediaAssets,
}
/// Trusted shared-engine input. Lease/generation are repository-checked facts,
/// never accepted as an unverified public UI assertion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchAppendMutation {
    pub parent_request_id: String,
    pub worker: WorkerLease,
    pub generation: u64,
    pub plan: CourseBatchPlan,
    pub batch_index: u64,
    pub expected_next_index: u64,
    /// Complete new prefix on the course timeline; old elements must be exact.
    pub next_material: Material,
    /// Analyses for newly inserted sentences only, using their global IDs.
    pub new_analyses: Vec<SentenceAnalysis>,
    /// First publication needs sealed whole-source original media. Subsequent
    /// publications may omit this; any supplied value must be identical.
    pub initial_media: Option<MediaAssets>,
    /// References to already durable original responses, never copied payloads.
    pub raw_evidence: Vec<CourseBatchRawEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_chunk_evidence: Option<CourseBatchLocalChunkEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared_media: Option<CourseBatchPreparedMedia>,
}
impl CourseBatchAppendMutation {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.plan.validate()?;
        if !valid_request_id(&self.parent_request_id)
            || self.worker.owner_id.is_empty()
            || self.worker.owner_id.chars().any(char::is_control)
            || self.worker.term == 0
            || self.generation == 0
            || self.batch_index >= self.plan.batch_count()?
            || self.expected_next_index > self.plan.batch_count()?
            || self.next_material.material_id != self.plan.course_id()?
            || self.next_material.source_hash != self.plan.source_hash
            || self.next_material.processing_fingerprint != self.plan.id()?
            || self.next_material.raw.lang.is_empty()
            || self.next_material.raw.lang != self.next_material.linear.lang
            || (self.raw_evidence.is_empty() && self.local_chunk_evidence.is_none())
        {
            return Err("invalid course batch publication binding");
        }
        crate::validate_subtitle(&self.next_material.raw)
            .map_err(|_| "invalid course batch source timeline")?;
        crate::validate_subtitle(&self.next_material.linear)
            .map_err(|_| "invalid course batch linear timeline")?;
        for track in [&self.next_material.raw, &self.next_material.linear] {
            let mut ids = std::collections::BTreeSet::new();
            if track
                .cues
                .iter()
                .any(|c| c.end_ms > self.plan.duration_ms || !ids.insert(c.id))
            {
                return Err("invalid course batch cue identity or bounds");
            }
        }
        let mut previous = 0;
        for sentence in &self.next_material.sentences {
            if sentence.start_ms >= sentence.end_ms
                || sentence.end_ms > self.plan.duration_ms
                || sentence.start_ms < previous
                || sentence.raw_text.is_empty()
                || sentence.first_cue_index > sentence.last_cue_index
                || sentence.last_cue_index as usize >= self.next_material.linear.cues.len()
            {
                return Err("invalid course batch sentence timeline");
            }
            previous = sentence.end_ms;
        }
        let hash = |v: &str| {
            v.len() == 64
                && v.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        };
        let mut tasks = std::collections::BTreeSet::new();
        if self.raw_evidence.iter().any(|e| {
            e.task_id.is_empty()
                || !tasks.insert(&e.task_id)
                || !hash(&e.request_hash)
                || !hash(&e.response_hash)
        }) {
            return Err("invalid course batch original-response reference");
        }
        if let Some(e) = &self.local_chunk_evidence {
            if !hash(&e.plan_id)
                || !hash(&e.parent_task_id)
                || !hash(&e.parent_request_hash)
                || !hash(&e.chain_hash)
                || e.next_index == 0
                || e.next_frame == 0
            {
                return Err("invalid course batch accepted-chunk reference");
            }
        }
        if let Some(prepared) = &self.prepared_media {
            if prepared.expected_prefix.is_none() != (self.batch_index == 0)
                || prepared.expected_media.material_id != self.next_material.material_id
                || prepared.next_media.material_id != self.next_material.material_id
            {
                return Err("invalid prepared batch media binding");
            }
        }
        Ok(())
    }
    /// Business identity excludes ephemeral CAS position and worker ownership.
    /// A newer owner can replay the identical committed batch without rewriting
    /// today's larger prefix. Changed content under one batch remains conflict.
    pub fn fingerprint(&self) -> Result<String, &'static str> {
        self.validate()?;
        if let Some(prepared) = &self.prepared_media {
            return serde_json::to_vec(&(
                "course-batch-prepared-append-v1",
                &self.parent_request_id,
                self.plan.id()?,
                self.batch_index,
                &self.next_material,
                &self.new_analyses,
                &self.initial_media,
                &self.raw_evidence,
                &self.local_chunk_evidence,
                prepared,
            ))
            .map(|bytes| content_hash(&bytes))
            .map_err(|_| "invalid prepared batch publication encoding");
        }
        if let Some(local) = &self.local_chunk_evidence {
            return serde_json::to_vec(&(
                "course-batch-append-local-prefix-v1",
                &self.parent_request_id,
                self.plan.id()?,
                self.batch_index,
                &self.next_material,
                &self.new_analyses,
                &self.initial_media,
                &self.raw_evidence,
                local,
            ))
            .map(|bytes| content_hash(&bytes))
            .map_err(|_| "invalid local course batch publication encoding");
        }
        // Absent optional evidence retains the historical byte-exact recipe.
        serde_json::to_vec(&(
            "course-batch-append-v1",
            &self.parent_request_id,
            self.plan.id()?,
            self.batch_index,
            &self.next_material,
            &self.new_analyses,
            &self.initial_media,
            &self.raw_evidence,
        ))
        .map(|bytes| content_hash(&bytes))
        .map_err(|_| "invalid course batch publication encoding")
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchAppendReceipt {
    pub parent_request_id: String,
    pub plan_id: String,
    pub batch_id: String,
    pub batch_index: u64,
    pub material_id: String,
    pub published_batches: u64,
    pub total_batches: u64,
    pub sentence_count: u64,
    pub published_until_ms: u64,
    pub source_duration_ms: u64,
    pub prefix_hash: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchAppendOutcome {
    pub receipt: CourseBatchAppendReceipt,
    pub replayed: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchCursor {
    pub parent_request_id: String,
    pub plan_id: String,
    pub material_id: String,
    pub next_index: u64,
    pub total_batches: u64,
    pub published_until_ms: u64,
    pub source_duration_ms: u64,
    pub sentence_count: u64,
    pub prefix_hash: String,
}

/// Translation/diagnostic updates for an already published immutable prefix.
/// This neither dispatches work nor changes sentence/audio/scoring identities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchAnalysisUpdate {
    pub expected: SentenceAnalysis,
    pub next: SentenceAnalysis,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchAnalysisMutation {
    pub parent_request_id: String,
    pub worker: WorkerLease,
    pub generation: u64,
    pub material_id: String,
    pub expected_prefix_hash: String,
    pub updates: Vec<CourseBatchAnalysisUpdate>,
}
impl CourseBatchAnalysisMutation {
    pub fn validate(&self) -> Result<(), &'static str> {
        let hash = |value: &str| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        };
        if !valid_request_id(&self.parent_request_id)
            || self.worker.owner_id.is_empty()
            || self.worker.owner_id.chars().any(char::is_control)
            || self.worker.term == 0
            || self.generation == 0
            || !hash(&self.material_id)
            || !hash(&self.expected_prefix_hash)
        {
            return Err("invalid course batch analysis binding");
        }
        let mut ids = std::collections::BTreeSet::new();
        for update in &self.updates {
            let expected = &update.expected;
            let next = &update.next;
            if expected.sentence_id.is_empty()
                || expected.sentence_id != next.sentence_id
                || !ids.insert(&expected.sentence_id)
                || expected.script != next.script
                || (!next.translation.is_empty()
                    && (next.translation.trim().is_empty()
                        || next.target_language.trim().is_empty()))
                || (next.translation.is_empty() && next.translation_source_hash.is_some())
            {
                return Err("invalid course batch analysis update");
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchAnalysisOutcome {
    /// Includes an identical already-applied value; no second write is needed.
    pub updated_sentence_ids: Vec<String>,
    /// These rows belong to a newer analysis/user choice and were left intact.
    pub conflicted_sentence_ids: Vec<String>,
}
