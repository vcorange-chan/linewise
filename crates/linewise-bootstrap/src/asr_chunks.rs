//! Shared bounded-memory local-ASR journal coordination. Platform sessions own
//! model/process IO and real exit evidence; this module never grants liveness,
//! opens native work, or retries an external provider.
use linewise_core::{
    asr_chunks::{
        AsrChunkCursor, AsrChunkManifest, AsrChunkPlan, AsrChunkRawReceipt, AsrChunkWindow,
        CompleteChainProof, ValidatedChunkProof, MAX_CHUNK_RAW_BYTES,
    },
    cachekey::content_hash,
    native_stage::{
        NativeFileRef, NativeStageKey, NativeStageOperation, NativeStageRecord, NativeStageState,
    },
    ports::{AsrChunkRepo, NativeStageRepo, StorageError},
    Subtitle,
};
use linewise_media::speech::parse_whisper_response;
use serde::{Deserialize, Serialize};
#[path = "asr_projection.rs"]
mod projection;
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug)]
pub enum ChunkError {
    Storage(StorageError),
    Invalid(&'static str),
}
impl From<StorageError> for ChunkError {
    fn from(value: StorageError) -> Self {
        Self::Storage(value)
    }
}

/// Exact new-session wire, distinct from legacy whole-task Whisper JSON.
/// Metadata is strict and cannot be substituted with a final whole-task prefix.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChunkEnvelope {
    version: u32,
    plan_id: String,
    execution: NativeStageKey,
    window: AsrChunkWindow,
    complete: bool,
    response_sha256: String,
    response: Box<serde_json::value::RawValue>,
}

/// Verified in-memory prefix. No Deserialize: restoration checks each accepted
/// receipt in order without accumulating full-course raw or transcript text.
pub struct ChunkState {
    plan: AsrChunkPlan,
    cursor: AsrChunkCursor,
}
impl ChunkState {
    pub fn plan(&self) -> &AsrChunkPlan {
        &self.plan
    }
    pub fn cursor(&self) -> &AsrChunkCursor {
        &self.cursor
    }
    pub fn next_window(&self) -> Result<Option<AsrChunkWindow>, ChunkError> {
        if self.cursor.next_index == self.plan.chunk_count().map_err(ChunkError::Invalid)? {
            return Ok(None);
        }
        self.plan
            .window(self.cursor.next_index)
            .map(Some)
            .map_err(ChunkError::Invalid)
    }
}

pub struct ChunkCoordinator {
    journal: Arc<dyn AsrChunkRepo>,
}

#[derive(Serialize)]
struct TimingDegradation {
    cue_id: u64,
    code: String,
}
/// Derived transport only. The immutable raw journal remains the source of
/// truth; a normal projection has precisely the historical Subtitle JSON.
#[derive(Serialize)]
struct ChunkProjection {
    #[serde(flatten)]
    subtitle: Subtitle,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    timing_degradations: Vec<TimingDegradation>,
}

/// Incremental projection of the already accepted native journal. Each raw
/// chunk is decoded once per consumer execution, using the same wire decoder
/// as a final manifest. This value never authorizes inference or proves exit.
pub struct AcceptedChunkReader {
    journal: Arc<dyn AsrChunkRepo>,
    plan: AsrChunkPlan,
    cursor: AsrChunkCursor,
}
pub struct AcceptedChunkBatch {
    pub subtitle: Subtitle,
    pub degraded_ranges: Vec<std::ops::Range<u64>>,
    pub evidence: linewise_core::course_batch_publication::CourseBatchLocalChunkEvidence,
}
impl AcceptedChunkReader {
    pub fn for_task(
        journal: Arc<dyn AsrChunkRepo>,
        task: &str,
    ) -> Result<Option<Self>, ChunkError> {
        let Some(saved) = journal.journal_for_task(task)? else {
            return Ok(None);
        };
        let cursor = saved.plan.initial_cursor().map_err(ChunkError::Invalid)?;
        Ok(Some(Self {
            journal,
            plan: saved.plan,
            cursor,
        }))
    }
    pub fn plan(&self) -> &AsrChunkPlan {
        &self.plan
    }
    pub fn accepted_count(&self) -> Result<u64, ChunkError> {
        let saved = self
            .journal
            .journal(&self.plan.id().map_err(ChunkError::Invalid)?)?
            .ok_or(ChunkError::Invalid("accepted ASR plan missing"))?;
        if saved.plan != self.plan {
            return Err(ChunkError::Invalid("accepted ASR plan changed"));
        }
        saved
            .cursor
            .validate(&self.plan)
            .map_err(ChunkError::Invalid)?;
        Ok(saved.cursor.next_index)
    }
    pub fn read_until(&mut self, next_index: u64) -> Result<AcceptedChunkBatch, ChunkError> {
        if next_index < self.cursor.next_index || next_index > self.accepted_count()? {
            return Err(ChunkError::Invalid("ASR prefix is not yet accepted"));
        }
        let mut subtitle = Subtitle {
            lang: self.plan.language.clone(),
            cues: Vec::new(),
        };
        let mut degraded_ranges = Vec::new();
        let plan_id = self.plan.id().map_err(ChunkError::Invalid)?;
        while self.cursor.next_index < next_index {
            let (receipt, raw) = self
                .journal
                .raw_chunk(&plan_id, self.cursor.next_index)?
                .ok_or(ChunkError::Invalid("accepted ASR prefix has a hole"))?;
            validate_link(&self.plan, &self.cursor, &receipt, &raw)?;
            let chunk = project_wire(&self.plan, &receipt.execution, &receipt.window, &raw)?;
            for cue in &chunk.subtitle.cues {
                if chunk
                    .timing_degradations
                    .iter()
                    .any(|issue| issue.cue_id == cue.id)
                {
                    degraded_ranges.push(cue.start_ms..cue.end_ms);
                }
            }
            subtitle.cues.extend(chunk.subtitle.cues);
            self.cursor = advanced(&self.cursor, &receipt)?;
        }
        linewise_core::validate_subtitle(&subtitle)
            .map_err(|_| ChunkError::Invalid("accepted ASR range timeline invalid"))?;
        Ok(AcceptedChunkBatch {
            subtitle,
            degraded_ranges,
            evidence: linewise_core::course_batch_publication::CourseBatchLocalChunkEvidence {
                plan_id,
                parent_task_id: self.plan.parent_task_id.clone(),
                parent_request_hash: self.plan.parent_request_hash.clone(),
                next_index: self.cursor.next_index,
                next_frame: self.cursor.next_frame,
                chain_hash: self.cursor.chain_hash.clone(),
            },
        })
    }
}

/// One verified, atomically published final, never a partial or exit proof.
/// The embedded original key and response checksum are in the SAME file.
pub struct DurableChunkFile {
    plan_id: String,
    execution: NativeStageKey,
    window: AsrChunkWindow,
    file: NativeFileRef,
    raw: Vec<u8>,
}
impl DurableChunkFile {
    pub fn file(&self) -> &NativeFileRef {
        &self.file
    }
    pub fn raw(&self) -> &[u8] {
        &self.raw
    }
}

/// The exact shared path supplied to platform next(). An existing unrelated
/// final is never overwritten. Whole-session result.json remains separate.
pub fn chunk_final_path(record: &NativeStageRecord, index: u64) -> Result<PathBuf, ChunkError> {
    let output = Path::new(&record.output_path);
    let parent = output
        .parent()
        .ok_or(ChunkError::Invalid("missing ASR attempt directory"))?;
    if !output.is_absolute() || std::fs::canonicalize(parent).ok().as_deref() != Some(parent) {
        return Err(ChunkError::Invalid(
            "ASR attempt directory is not canonical",
        ));
    }
    Ok(parent.join(format!("chunk-{index:06}.json")))
}

/// Recover only AFTER the original stage's real exit/death was settled. A
/// complete file cannot prove that settlement, and a .part is never inspected.
pub fn collect_stopped_final(
    stages: &dyn NativeStageRepo,
    source: &NativeStageKey,
    plan: &AsrChunkPlan,
    window: &AsrChunkWindow,
) -> Result<Option<DurableChunkFile>, ChunkError> {
    let record = stages
        .get(source)?
        .ok_or(ChunkError::Invalid("ASR source execution missing"))?;
    if record.state != NativeStageState::Stopped
        || record.stop.is_none()
        || stages.execution_process(source)?.is_none()
    {
        return Err(ChunkError::Invalid(
            "ASR source execution has no confirmed exit/domain",
        ));
    }
    match &record.request.operation {
        NativeStageOperation::Transcribe {
            pcm,
            model,
            language,
        } if source.request_id == plan.request_id
            && pcm.sha256 == plan.source_pcm_hash
            && model.sha256 == plan.model_hash
            && language == &plan.language => {}
        _ => {
            return Err(ChunkError::Invalid(
                "ASR original file input differs from plan",
            ))
        }
    }
    read_final(&record, plan, window)
}

pub(crate) fn read_final(
    record: &NativeStageRecord,
    plan: &AsrChunkPlan,
    window: &AsrChunkWindow,
) -> Result<Option<DurableChunkFile>, ChunkError> {
    if plan.window(window.index).map_err(ChunkError::Invalid)? != *window {
        return Err(ChunkError::Invalid("ASR file frame window differs"));
    }
    let path = chunk_final_path(record, window.index)?;
    let mut file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(ChunkError::Invalid("ASR final cannot be opened")),
    };
    let metadata = file
        .metadata()
        .map_err(|_| ChunkError::Invalid("ASR final metadata unavailable"))?;
    if !metadata.is_file()
        || metadata.len() == 0
        || metadata.len() > MAX_CHUNK_RAW_BYTES as u64
        || std::fs::canonicalize(&path).ok().as_ref() != Some(&path)
    {
        return Err(ChunkError::Invalid(
            "ASR final is invalid or outside its attempt",
        ));
    }
    let mut raw = Vec::new();
    (&mut file)
        .take(MAX_CHUNK_RAW_BYTES as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|_| ChunkError::Invalid("ASR final read failed"))?;
    if raw.len() as u64 != metadata.len() {
        return Err(ChunkError::Invalid("ASR final length changed"));
    }
    // Only transport metadata/checksum is read here. Transcript semantics are
    // parsed by accept_saved AFTER preservation in the DB raw journal.
    parse_wire(plan, &record.key, window, &raw)?;
    Ok(Some(DurableChunkFile {
        plan_id: plan.id().map_err(ChunkError::Invalid)?,
        execution: record.key.clone(),
        window: window.clone(),
        file: NativeFileRef {
            path: path
                .to_str()
                .ok_or(ChunkError::Invalid("invalid ASR final path"))?
                .into(),
            sha256: content_hash(&raw),
            byte_len: raw.len() as u64,
        },
        raw,
    }))
}
impl ChunkCoordinator {
    pub fn new(journal: Arc<dyn AsrChunkRepo>) -> Self {
        Self { journal }
    }

    /// Call once per session, before any remaining inference. The caller must
    /// separately verify source/model/recipe and prior execution exit. Neither
    /// a valid prefix nor this value is permission to revive a native process.
    pub fn restore(&self, plan_id: &str) -> Result<ChunkState, ChunkError> {
        let saved = self
            .journal
            .journal(plan_id)?
            .ok_or(ChunkError::Invalid("missing ASR plan"))?;
        let mut verified = saved.plan.initial_cursor().map_err(ChunkError::Invalid)?;
        for index in 0..saved.cursor.next_index {
            let (receipt, raw) = self
                .journal
                .raw_chunk(plan_id, index)?
                .ok_or(ChunkError::Invalid("accepted ASR prefix has a hole"))?;
            validate_link(&saved.plan, &verified, &receipt, &raw)?;
            // Parse only an already-durable chunk and release its text here.
            validate_wire(&saved.plan, &receipt.execution, &receipt.window, &raw)?;
            verified = advanced(&verified, &receipt)?;
        }
        if verified != saved.cursor {
            return Err(ChunkError::Invalid("ASR prefix differs from cursor"));
        }
        Ok(ChunkState {
            plan: saved.plan,
            cursor: verified,
        })
    }

    /// Resolve a raw-saved / cursor-ACK gap before allowing native next(). It
    /// returns the accepted transcript when raw exists; callers MUST NOT infer
    /// that chunk again. Malformed raw stays durable and returns an error.
    pub fn accept_pending(
        &self,
        key: &NativeStageKey,
        state: &mut ChunkState,
    ) -> Result<Option<Subtitle>, ChunkError> {
        let Some(window) = state.next_window()? else {
            return Ok(None);
        };
        let Some((receipt, raw)) = self
            .journal
            .raw_chunk(&state.plan.id().map_err(ChunkError::Invalid)?, window.index)?
        else {
            return Ok(None);
        };
        self.accept_saved(key, state, receipt, &raw).map(Some)
    }

    /// Save exact raw FIRST. A later schema/timing failure cannot erase it or
    /// advance the cursor. No next-chunk dispatch is performed by this method.
    pub fn preserve_and_accept(
        &self,
        key: &NativeStageKey,
        state: &mut ChunkState,
        window: &AsrChunkWindow,
        raw: &[u8],
    ) -> Result<Subtitle, ChunkError> {
        if state.next_window()?.as_ref() != Some(window) {
            return Err(ChunkError::Invalid("unexpected ASR chunk window"));
        }
        let receipt = self.journal.preserve_raw(
            key,
            &state.plan.id().map_err(ChunkError::Invalid)?,
            state.cursor.revision,
            window,
            raw,
        )?;
        self.accept_saved(key, state, receipt, raw)
    }

    pub fn preserve_recovered_file(
        &self,
        key: &NativeStageKey,
        state: &mut ChunkState,
        file: &DurableChunkFile,
    ) -> Result<Subtitle, ChunkError> {
        if file.plan_id != state.plan.id().map_err(ChunkError::Invalid)?
            || state.next_window()?.as_ref() != Some(&file.window)
        {
            return Err(ChunkError::Invalid(
                "ASR recovered final is not the next chunk",
            ));
        }
        let receipt = self.journal.preserve_recovered_raw(
            key,
            &file.execution,
            &file.plan_id,
            state.cursor.revision,
            &file.window,
            &file.raw,
        )?;
        self.accept_saved(key, state, receipt, &file.raw)
    }

    fn accept_saved(
        &self,
        key: &NativeStageKey,
        state: &mut ChunkState,
        receipt: AsrChunkRawReceipt,
        raw: &[u8],
    ) -> Result<Subtitle, ChunkError> {
        validate_link(&state.plan, &state.cursor, &receipt, raw)?;
        let subtitle = validate_wire(&state.plan, &receipt.execution, &receipt.window, raw)?;
        let expected = advanced(&state.cursor, &receipt)?;
        let cursor = self.journal.accept_chunk(
            key,
            state.cursor.revision,
            &ValidatedChunkProof::after_validating_persisted_raw(receipt),
        )?;
        if cursor != expected {
            return Err(ChunkError::Invalid("ASR cursor acknowledgement differs"));
        }
        state.cursor = cursor;
        Ok(subtitle)
    }

    pub fn finish(
        &self,
        key: &NativeStageKey,
        state: &ChunkState,
    ) -> Result<AsrChunkManifest, ChunkError> {
        if state.next_window()?.is_some() {
            return Err(ChunkError::Invalid("incomplete ASR prefix"));
        }
        self.journal
            .finish_manifest(
                key,
                state.cursor.revision,
                &CompleteChainProof::after_verifying_contiguous_prefix(
                    state.plan.id().map_err(ChunkError::Invalid)?,
                    state.cursor.clone(),
                ),
            )
            .map_err(ChunkError::Storage)
    }

    /// Decode only an already committed complete manifest. Whole-course text
    /// joins the existing Subtitle business path; audio/raw remain chunked.
    pub fn decode_manifest(&self, manifest: &AsrChunkManifest) -> Result<Subtitle, ChunkError> {
        Ok(self.project_manifest(manifest)?.subtitle)
    }

    /// Existing shared ASR transport plus optional explicitly degraded cue IDs.
    /// The extension is absent for normal results, preserving historical bytes.
    pub fn decode_manifest_json(&self, manifest: &AsrChunkManifest) -> Result<Vec<u8>, ChunkError> {
        serde_json::to_vec(&self.project_manifest(manifest)?)
            .map_err(|_| ChunkError::Invalid("ASR subtitle encoding failed"))
    }

    fn project_manifest(&self, manifest: &AsrChunkManifest) -> Result<ChunkProjection, ChunkError> {
        let saved = self
            .journal
            .journal(&manifest.plan_id)?
            .ok_or(ChunkError::Invalid("ASR manifest plan missing"))?;
        let state = self.restore(&manifest.plan_id)?;
        if saved.manifest.as_ref() != Some(manifest)
            || state.next_window()?.is_some()
            || manifest.version != 1
            || manifest.chunk_count != state.cursor.next_index
            || manifest.total_frames != state.plan.total_frames
            || manifest.chain_hash != state.cursor.chain_hash
        {
            return Err(ChunkError::Invalid(
                "ASR manifest differs from complete journal",
            ));
        }
        let mut subtitle = Subtitle {
            lang: state.plan.language.clone(),
            cues: Vec::new(),
        };
        let mut timing_degradations = Vec::new();
        for index in 0..state.cursor.next_index {
            let (receipt, raw) = self
                .journal
                .raw_chunk(&manifest.plan_id, index)?
                .ok_or(ChunkError::Invalid("ASR manifest raw missing"))?;
            let chunk = project_wire(&state.plan, &receipt.execution, &receipt.window, &raw)?;
            subtitle.cues.extend(chunk.subtitle.cues);
            timing_degradations.extend(chunk.timing_degradations);
        }
        linewise_core::validate_subtitle(&subtitle)
            .map_err(|_| ChunkError::Invalid("ASR manifest transcript invalid"))?;
        Ok(ChunkProjection {
            subtitle,
            timing_degradations,
        })
    }
}

fn validate_link(
    plan: &AsrChunkPlan,
    cursor: &AsrChunkCursor,
    receipt: &AsrChunkRawReceipt,
    raw: &[u8],
) -> Result<(), ChunkError> {
    receipt.validate(plan, raw).map_err(ChunkError::Invalid)?;
    if receipt.window
        != plan
            .window(cursor.next_index)
            .map_err(ChunkError::Invalid)?
        || receipt.previous_chain_hash != cursor.chain_hash
    {
        return Err(ChunkError::Invalid(
            "ASR chunk is not the next contiguous link",
        ));
    }
    Ok(())
}
fn advanced(
    cursor: &AsrChunkCursor,
    receipt: &AsrChunkRawReceipt,
) -> Result<AsrChunkCursor, ChunkError> {
    Ok(AsrChunkCursor {
        next_index: cursor
            .next_index
            .checked_add(1)
            .ok_or(ChunkError::Invalid("ASR cursor overflow"))?,
        next_frame: receipt.window.end_frame,
        chain_hash: receipt.chain_hash.clone(),
        revision: cursor
            .revision
            .checked_add(1)
            .ok_or(ChunkError::Invalid("ASR revision overflow"))?,
    })
}

/// Convert one bounded response using the EXISTING Whisper evidence validator.
/// Original seconds must fit the exact frame window before millisecond rounding.
/// Empty silence chunks are valid; incomplete chunks or whole-task partials are
/// not. IDs encode chunk/index, keeping cues unique without a full-course count.
fn parse_wire(
    plan: &AsrChunkPlan,
    execution: &NativeStageKey,
    window: &AsrChunkWindow,
    raw: &[u8],
) -> Result<ChunkEnvelope, ChunkError> {
    if raw.len() > MAX_CHUNK_RAW_BYTES {
        return Err(ChunkError::Invalid("ASR chunk exceeds raw limit"));
    }
    let wire: ChunkEnvelope = serde_json::from_slice(raw)
        .map_err(|_| ChunkError::Invalid("invalid ASR chunk envelope"))?;
    if wire.version != 2
        || !wire.complete
        || wire.plan_id != plan.id().map_err(ChunkError::Invalid)?
        || &wire.execution != execution
        || &wire.window != window
        || wire.response_sha256 != content_hash(wire.response.get().as_bytes())
    {
        return Err(ChunkError::Invalid(
            "ASR chunk completion or identity mismatch",
        ));
    }
    Ok(wire)
}

fn validate_wire(
    plan: &AsrChunkPlan,
    execution: &NativeStageKey,
    window: &AsrChunkWindow,
    raw: &[u8],
) -> Result<Subtitle, ChunkError> {
    Ok(project_wire(plan, execution, window, raw)?.subtitle)
}

fn project_wire(
    plan: &AsrChunkPlan,
    execution: &NativeStageKey,
    window: &AsrChunkWindow,
    raw: &[u8],
) -> Result<ChunkProjection, ChunkError> {
    let wire = parse_wire(plan, execution, window, raw)?;
    let value: serde_json::Value = serde_json::from_str(wire.response.get())
        .map_err(|_| ChunkError::Invalid("invalid Whisper JSON"))?;
    if value
        .get("runtime")
        .and_then(|runtime| runtime.get("complete"))
        .is_some_and(|complete| complete != &serde_json::Value::Bool(true))
    {
        return Err(ChunkError::Invalid(
            "Whisper chunk reports an incomplete result",
        ));
    }
    let projected = if value.get("failed_projection").is_some() {
        projection::project(wire.response.get().as_bytes(), window, plan.sample_rate)?
    } else {
        let seconds = (window.end_frame - window.start_frame) as f64 / f64::from(plan.sample_rate);
        let raw_segments = value["segments"]
            .as_array()
            .ok_or(ChunkError::Invalid("missing ASR segments"))?;
        let within_window = |item: &serde_json::Value| {
            ["start", "end"].into_iter().all(|field| {
                item[field]
                    .as_f64()
                    .is_some_and(|stamp| stamp.is_finite() && stamp >= 0.0 && stamp <= seconds)
            })
        };
        // Check every original segment before projecting away decoder markers;
        // an empty marker must not hide an exact-frame overrun through rounding.
        if !raw_segments.iter().all(within_window) {
            return Err(ChunkError::Invalid(
                "ASR evidence exceeds exact chunk frames",
            ));
        }
        let mut subtitle = parse_whisper_response(wire.response.get().as_bytes())
            .map_err(|_| ChunkError::Invalid("invalid Whisper chunk evidence"))?;
        let mut projected_cues = subtitle.cues.iter_mut().peekable();
        for (index, segment) in raw_segments.iter().enumerate() {
            let Some(cue) = projected_cues.peek_mut() else {
                continue;
            };
            if cue.id != index as u64 {
                continue;
            }
            // A formerly rejected frame-overrun word must not sneak through
            // millisecond rounding. Drop this whole list, preserving the raw.
            if !cue.words.is_empty()
                && segment
                    .get("words")
                    .and_then(|words| words.as_array())
                    .is_none_or(|words| !words.iter().all(within_window))
            {
                cue.words.clear();
            }
            projected_cues.next();
        }
        ChunkProjection {
            subtitle,
            timing_degradations: Vec::new(),
        }
    };
    let ChunkProjection {
        mut subtitle,
        mut timing_degradations,
    } = projected;
    if subtitle.lang.split('-').next() != plan.language.split('-').next() {
        return Err(ChunkError::Invalid("ASR chunk language mismatch"));
    }
    subtitle.lang = plan.language.clone();
    let offset = ((u128::from(window.start_frame) * 1000 + u128::from(plan.sample_rate / 2))
        / u128::from(plan.sample_rate)) as u64;
    for cue in &mut subtitle.cues {
        if cue.id > u32::MAX as u64 || window.index > u32::MAX as u64 {
            return Err(ChunkError::Invalid("ASR cue identity overflow"));
        }
        cue.id |= window.index << 32;
        cue.start_ms += offset;
        cue.end_ms += offset;
        for word in &mut cue.words {
            word.start_ms += offset;
            word.end_ms += offset;
        }
    }
    for issue in &mut timing_degradations {
        issue.cue_id |= window.index << 32;
    }
    Ok(ChunkProjection {
        subtitle,
        timing_degradations,
    })
}


#[cfg(test)]
mod captured_chunk_replay {
    use super::*;
    #[test]
    #[ignore = "requires an explicitly supplied saved native chunk and its immutable plan; no model IO"]
    fn project_saved_native_chunk_without_inference() {
        let root=std::env::var("LINEWISE_CAPTURED_CHUNK_DIR").expect("explicit fixture directory");
        let root=Path::new(&root);
        let raw=std::fs::read(root.join("chunk.json")).unwrap();
        let before=content_hash(&raw);
        let plan:AsrChunkPlan=serde_json::from_slice(&std::fs::read(root.join("plan.json")).unwrap()).unwrap();
        let wire:ChunkEnvelope=serde_json::from_slice(&raw).unwrap();
        assert_eq!(plan.window(wire.window.index).unwrap(),wire.window);
        let result=project_wire(&plan,&wire.execution,&wire.window,&raw).unwrap();
        assert_eq!(result.subtitle.cues.len(),1);
        let cue=&result.subtitle.cues[0];
        assert!(cue.words.is_empty() && cue.end_estimated);
        assert_eq!((cue.start_ms,cue.end_ms),(870000,900000));
        assert!(cue.text.contains("Okay?"));
        assert_eq!(result.timing_degradations[0].code,projection::COARSE_WINDOW_RETAINED);
        assert_eq!(before,content_hash(&std::fs::read(root.join("chunk.json")).unwrap()));
        println!("observed_chunk_replay: {}",serde_json::to_string(&result).unwrap());
    }
}
