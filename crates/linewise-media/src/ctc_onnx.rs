//! Explicit, dynamically loaded ORT CTC adapter. Never downloads a runtime or
//! model. `inspect_model` does not load ORT or allocate a model-sized buffer.
//! Native execution and legacy Python replay retain distinct identities.
use crate::{
    alignment::{AlignmentResponse, AlignmentStatus},
    ctc,
    ctc_evaluation::{CompleteAlignmentEvaluation, EvaluationBinding, EvaluationPcmBinding},
};
use linewise_core::Subtitle;
use ort::{
    session::{run_options::RunOptions, Session},
    tensor::TensorElementType,
    value::{TensorRef, ValueType},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fmt,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};

const MAX_MODEL_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_METADATA_BYTES: u64 = 64 * 1024;
const MAX_PROTO_DEPTH: u8 = 32;
const CORE_SAMPLES: u64 = 20 * 16_000;
const CONTEXT_SAMPLES: u64 = 16_000;
pub const DECODER_RECIPE_VERSION: &str = "linewise-ctc-viterbi-f64-stay-advance-skip-v1";

#[derive(Debug)]
pub enum OnnxCtcError {
    Io(std::io::Error),
    Json(serde_json::Error),
    Invalid(&'static str),
    Runtime(String),
    Alignment(ctc::CtcError),
    Cancelled,
}
impl OnnxCtcError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "ctc_onnx_io_failed",
            Self::Json(_) => "ctc_onnx_invalid_metadata",
            Self::Invalid(c) => c,
            Self::Runtime(_) => "ctc_onnx_runtime_failed",
            Self::Alignment(e) => e.code(),
            Self::Cancelled => "cancelled",
        }
    }
}
impl fmt::Display for OnnxCtcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{}: {e}", self.code()),
            Self::Json(e) => write!(f, "{}: {e}", self.code()),
            Self::Runtime(e) => write!(f, "{}: {e}", self.code()),
            _ => f.write_str(self.code()),
        }
    }
}
impl std::error::Error for OnnxCtcError {}
impl From<std::io::Error> for OnnxCtcError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<serde_json::Error> for OnnxCtcError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}
impl From<ctc::CtcError> for OnnxCtcError {
    fn from(e: ctc::CtcError) -> Self {
        Self::Alignment(e)
    }
}
pub type Result<T> = std::result::Result<T, OnnxCtcError>;

/// Business response stays byte-compatible; numeric failure evidence can be
/// persisted separately by the existing native output owner.
#[derive(Debug)]
pub struct AlignmentAttempt {
    pub raw: Vec<u8>,
    pub evidence_rejection: Option<ctc::EvidenceRejection>,
}

/// Explicit full evidence alongside the unchanged strict business response.
/// Neither a complete report nor a low-score list is a sentence acceptance.
#[derive(Debug)]
pub struct EvaluatedAlignmentAttempt {
    pub strict: AlignmentAttempt,
    pub complete_evaluation: Option<CompleteAlignmentEvaluation>,
    pub evaluation_failure: Option<String>,
}
fn invalid<T>(reason: &'static str) -> Result<T> {
    Err(OnnxCtcError::Invalid(reason))
}
fn ort_error(e: ort::Error) -> OnnxCtcError {
    OnnxCtcError::Runtime(e.to_string())
}
fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn is_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRecipe {
    pub format: String,
    pub original_checkpoint_sha256: String,
    pub language: String,
    pub sample_rate: u32,
    pub stride_samples: u32,
    pub receptive_samples: u32,
    pub labels: Vec<String>,
    pub blank_index: usize,
    pub projection_axes: Vec<usize>,
    pub output: String,
    pub opset_version: u32,
    pub quantized: bool,
    pub external_data: bool,
    /// Describes the export's Python reference, NOT the new Rust decoder identity.
    pub alignment_algorithm_sha256: String,
    pub min_word_confidence: f64,
    /// Audit-only parity fixture identity; never compared with a user's course PCM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_pcm_sha256: Option<String>,
}
impl ModelRecipe {
    fn validate(&self) -> Result<()> {
        if self.format != "linewise-ctc-onnx-ls960-v1"
            || self.language != "en"
            || self.sample_rate != 16_000
            || self.stride_samples != 320
            || self.receptive_samples != 400
            || self.blank_index != 0
            || self.projection_axes != [vec![0], (4..32).collect()].concat()
            || self.output != "unnormalized_float32_logits"
            || self.opset_version != 17
            || self.quantized
            || self.external_data
            || self.min_word_confidence != 0.5
            || !is_sha(&self.original_checkpoint_sha256)
            || !is_sha(&self.alignment_algorithm_sha256)
            || self.input_pcm_sha256.as_ref().is_some_and(|s| !is_sha(s))
        {
            return invalid("incompatible_ctc_model_recipe");
        }
        ctc::Vocabulary::english(&self.labels.iter().map(String::as_str).collect::<Vec<_>>())?;
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TensorDescriptor {
    pub name: String,
    pub element_type: u64,
    pub dimensions: Vec<Option<u64>>,
}
#[derive(Debug, Clone, Serialize)]
pub struct InspectedModel {
    pub model_sha256: String,
    pub model_bytes: u64,
    pub ir_version: u64,
    pub recipe: ModelRecipe,
    pub recipe_sha256: String,
    pub input: TensorDescriptor,
    pub output: TensorDescriptor,
    /// Checked by traversing all supported TensorProto-bearing protobuf locations.
    pub external_tensor_data_rejected: bool,
}

// Minimal bounded wire reader for the official ONNX IR <=10 container schema.
// Tensor raw_data and packed numeric fields are seek-skipped, never allocated.
// Training/functions are explicitly rejected instead of leaving unchecked paths.
fn varint(file: &mut File, end: u64) -> Result<u64> {
    let mut value = 0;
    for shift in (0..70).step_by(7) {
        if file.stream_position()? >= end {
            return invalid("ctc_onnx_truncated_protobuf");
        }
        let mut b = [0];
        file.read_exact(&mut b)?;
        if shift == 63 && b[0] > 1 {
            return invalid("ctc_onnx_protobuf_overflow");
        }
        value |= u64::from(b[0] & 127) << shift;
        if b[0] & 128 == 0 {
            return Ok(value);
        }
    }
    invalid("ctc_onnx_protobuf_overflow")
}
#[derive(Clone, Copy)]
struct Field {
    number: u64,
    wire: u64,
    start: u64,
    end: u64,
    value: u64,
}
fn fields(
    file: &mut File,
    start: u64,
    end: u64,
    mut visitor: impl FnMut(&mut File, Field) -> Result<()>,
) -> Result<()> {
    file.seek(SeekFrom::Start(start))?;
    let mut count = 0;
    while file.stream_position()? < end {
        count += 1;
        if count > 1_000_000 {
            return invalid("ctc_onnx_protobuf_fields_exceeded");
        }
        let key = varint(file, end)?;
        let (number, wire) = (key >> 3, key & 7);
        if number == 0 {
            return invalid("ctc_onnx_invalid_protobuf_tag");
        }
        let value = if wire == 0 { varint(file, end)? } else { 0 };
        let size = match wire {
            0 => 0,
            1 => 8,
            2 => varint(file, end)?,
            5 => 4,
            _ => return invalid("ctc_onnx_unsupported_protobuf_wire"),
        };
        let position = file.stream_position()?;
        let next = position
            .checked_add(size)
            .ok_or(OnnxCtcError::Invalid("ctc_onnx_protobuf_overflow"))?;
        if next > end {
            return invalid("ctc_onnx_truncated_protobuf");
        }
        visitor(
            file,
            Field {
                number,
                wire,
                start: position,
                end: next,
                value,
            },
        )?;
        file.seek(SeekFrom::Start(next))?;
    }
    Ok(())
}
fn text(file: &mut File, f: Field) -> Result<String> {
    if f.wire != 2 || f.end - f.start > MAX_METADATA_BYTES {
        return invalid("ctc_onnx_metadata_size_exceeded");
    }
    let mut data = vec![0; (f.end - f.start) as usize];
    file.seek(SeekFrom::Start(f.start))?;
    file.read_exact(&mut data)?;
    String::from_utf8(data).map_err(|_| OnnxCtcError::Invalid("ctc_onnx_invalid_utf8"))
}
#[derive(Clone, Copy)]
enum Container {
    Graph,
    Node,
    Attribute,
    Tensor,
    Sparse,
}
fn scan_tensors(file: &mut File, start: u64, end: u64, kind: Container, depth: u8) -> Result<()> {
    if depth > MAX_PROTO_DEPTH {
        return invalid("ctc_onnx_protobuf_depth_exceeded");
    }
    fields(file, start, end, |file, f| {
        let nested = match (kind, f.number) {
            (Container::Graph, 1) => Some(Container::Node),
            (Container::Graph, 5) => Some(Container::Tensor),
            (Container::Graph, 15) => Some(Container::Sparse),
            (Container::Node, 5) => Some(Container::Attribute),
            (Container::Attribute, 5 | 10) => Some(Container::Tensor),
            (Container::Attribute, 6 | 11) => Some(Container::Graph),
            (Container::Attribute, 22 | 23) => Some(Container::Sparse),
            (Container::Sparse, 1 | 2) => Some(Container::Tensor),
            (Container::Tensor, 13) => return invalid("ctc_onnx_external_tensor_data_forbidden"),
            (Container::Tensor, 14) if f.wire != 0 || f.value != 0 => {
                return invalid("ctc_onnx_external_tensor_data_forbidden")
            }
            _ => None,
        };
        if let Some(nested) = nested {
            if f.wire != 2 {
                return invalid("ctc_onnx_invalid_protobuf_wire");
            }
            scan_tensors(file, f.start, f.end, nested, depth + 1)?;
        }
        Ok(())
    })
}
fn tensor_descriptor(file: &mut File, start: u64, end: u64) -> Result<TensorDescriptor> {
    let (mut name, mut element_type, mut dimensions) = (None, None, None);
    fields(file, start, end, |file, f| {
        match f.number {
            1 => {
                if name.is_some() {
                    return invalid("ctc_onnx_duplicate_value_name");
                }
                name = Some(text(file, f)?);
            }
            2 => {
                if f.wire != 2 {
                    return invalid("ctc_onnx_invalid_value_type");
                }
                fields(file, f.start, f.end, |file, ty| {
                    if ty.number != 1 || ty.wire != 2 {
                        return invalid("ctc_onnx_non_tensor_io");
                    }
                    fields(file, ty.start, ty.end, |file, tensor| {
                        match tensor.number {
                            1 if tensor.wire == 0 => {
                                if element_type.replace(tensor.value).is_some() {
                                    return invalid("ctc_onnx_duplicate_value_type");
                                }
                            }
                            2 if tensor.wire == 2 => {
                                if dimensions.is_some() {
                                    return invalid("ctc_onnx_duplicate_tensor_shape");
                                }
                                let mut dims = Vec::new();
                                fields(file, tensor.start, tensor.end, |file, dim| {
                                    if dim.number != 1 || dim.wire != 2 || dims.len() >= 8 {
                                        return invalid("ctc_onnx_invalid_tensor_shape");
                                    }
                                    let (mut value, mut symbolic, mut seen) = (None, false, false);
                                    fields(file, dim.start, dim.end, |file, d| {
                                        match d.number {
                                            1 if d.wire == 0 => {
                                                if seen || d.value > i64::MAX as u64 {
                                                    return invalid("ctc_onnx_invalid_dimension");
                                                }
                                                value = Some(d.value);
                                                seen = true;
                                            }
                                            2 => {
                                                if seen || text(file, d)?.is_empty() {
                                                    return invalid("ctc_onnx_invalid_dimension");
                                                }
                                                symbolic = true;
                                                seen = true;
                                            }
                                            3 => {}
                                            _ => return invalid("ctc_onnx_invalid_dimension"),
                                        }
                                        Ok(())
                                    })?;
                                    // A dimension with neither oneof field is an anonymous unknown axis.
                                    // Keep it as None, while explicit zero remains unsupported.
                                    if !symbolic && value == Some(0) {
                                        return invalid("ctc_onnx_invalid_dimension");
                                    }
                                    dims.push(value);
                                    Ok(())
                                })?;
                                dimensions = Some(dims);
                            }
                            _ => return invalid("ctc_onnx_invalid_tensor_type"),
                        }
                        Ok(())
                    })
                })?;
            }
            3 | 4 => {}
            _ => return invalid("ctc_onnx_unsupported_value_info"),
        }
        Ok(())
    })?;
    Ok(TensorDescriptor {
        name: name.ok_or(OnnxCtcError::Invalid("ctc_onnx_io_name_missing"))?,
        element_type: element_type.ok_or(OnnxCtcError::Invalid("ctc_onnx_io_type_missing"))?,
        dimensions: dimensions.ok_or(OnnxCtcError::Invalid("ctc_onnx_io_shape_missing"))?,
    })
}
fn entry(file: &mut File, f: Field) -> Result<(String, String)> {
    if f.wire != 2 || f.end - f.start > MAX_METADATA_BYTES {
        return invalid("ctc_onnx_metadata_size_exceeded");
    }
    let (mut key, mut value) = (None, None);
    fields(file, f.start, f.end, |file, part| {
        match part.number {
            1 => {
                if key.replace(text(file, part)?).is_some() {
                    return invalid("ctc_onnx_duplicate_metadata");
                }
            }
            2 => {
                if value.replace(text(file, part)?).is_some() {
                    return invalid("ctc_onnx_duplicate_metadata");
                }
            }
            _ => return invalid("ctc_onnx_invalid_metadata_entry"),
        }
        Ok(())
    })?;
    Ok((
        key.ok_or(OnnxCtcError::Invalid("ctc_onnx_metadata_key_missing"))?,
        value.ok_or(OnnxCtcError::Invalid("ctc_onnx_metadata_value_missing"))?,
    ))
}
/// Lightweight local import validation. It checks this supported ONNX container
/// subset, external tensor references, metadata, tensor descriptors and file hash.
/// It does NOT assert all ONNX operators are valid; actual ORT open verifies that.
pub fn inspect_model(path: &Path, expected_hash: Option<&str>) -> Result<InspectedModel> {
    if expected_hash.is_some_and(|h| !is_sha(h)) {
        return invalid("ctc_onnx_invalid_expected_sha256");
    }
    let mut file = File::open(path)?;
    let bytes = file.metadata()?.len();
    if bytes == 0 || bytes > MAX_MODEL_BYTES {
        return invalid("ctc_onnx_model_size_exceeded");
    }
    let (mut ir, mut graph, mut opset) = (None, None, None);
    let mut metadata = BTreeMap::new();
    let mut metadata_bytes = 0u64;
    fields(&mut file, 0, bytes, |file, f| {
        match f.number {
            1 if f.wire == 0 && ir.replace(f.value).is_some() => {
                return invalid("ctc_onnx_duplicate_ir");
            }
            7 if f.wire == 2 && graph.replace((f.start, f.end)).is_some() => {
                return invalid("ctc_onnx_duplicate_graph");
            }
            8 if f.wire == 2 => {
                if opset.is_some() {
                    return invalid("ctc_onnx_multiple_opsets_unsupported");
                }
                let (mut domain, mut version) = (String::new(), None);
                fields(file, f.start, f.end, |file, x| {
                    match x.number {
                        1 => domain = text(file, x)?,
                        2 if x.wire == 0 => version = Some(x.value),
                        _ => return invalid("ctc_onnx_invalid_opset"),
                    }
                    Ok(())
                })?;
                if !domain.is_empty() || version != Some(17) {
                    return invalid("ctc_onnx_unsupported_opset");
                }
                opset = version;
            }
            14 => {
                metadata_bytes = metadata_bytes
                    .checked_add(f.end - f.start)
                    .ok_or(OnnxCtcError::Invalid("ctc_onnx_metadata_size_exceeded"))?;
                if metadata_bytes > MAX_METADATA_BYTES || metadata.len() >= 64 {
                    return invalid("ctc_onnx_metadata_size_exceeded");
                }
                let (key, value) = entry(file, f)?;
                if metadata.insert(key, value).is_some() {
                    return invalid("ctc_onnx_duplicate_metadata");
                }
            }
            20 | 25 => return invalid("ctc_onnx_training_or_functions_unsupported"),
            _ => {}
        }
        Ok(())
    })?;
    let ir = ir.ok_or(OnnxCtcError::Invalid("ctc_onnx_ir_missing"))?;
    if !(7..=10).contains(&ir) || opset != Some(17) {
        return invalid("ctc_onnx_unsupported_ir_or_opset");
    }
    let (start, end) = graph.ok_or(OnnxCtcError::Invalid("ctc_onnx_graph_missing"))?;
    scan_tensors(&mut file, start, end, Container::Graph, 0)?;
    let (mut inputs, mut outputs) = (Vec::new(), Vec::new());
    fields(&mut file, start, end, |file, f| {
        if f.number == 11 || f.number == 12 {
            if f.wire != 2 {
                return invalid("ctc_onnx_invalid_graph_io");
            }
            let list = if f.number == 11 {
                &mut inputs
            } else {
                &mut outputs
            };
            if !list.is_empty() {
                return invalid("ctc_onnx_multiple_io_unsupported");
            }
            list.push(tensor_descriptor(file, f.start, f.end)?);
        }
        Ok(())
    })?;
    if inputs.len() != 1 || outputs.len() != 1 {
        return invalid("ctc_onnx_io_missing");
    }
    let input = inputs.remove(0);
    let output = outputs.remove(0);
    if input.name != "waveform"
        || input.element_type != 1
        || input.dimensions != [Some(1), None]
        || output.name != "logits"
        || output.element_type != 1
        || !matches!(
            output.dimensions.as_slice(),
            [None | Some(1), None, Some(29)]
        )
    {
        return invalid("ctc_onnx_incompatible_io");
    }
    let raw = metadata
        .get("linewise_ctc_recipe_json")
        .ok_or(OnnxCtcError::Invalid("ctc_onnx_recipe_missing"))?;
    let recipe_sha256 = metadata
        .get("linewise_ctc_recipe_sha256")
        .ok_or(OnnxCtcError::Invalid("ctc_onnx_recipe_hash_missing"))?
        .to_ascii_lowercase();
    if !is_sha(&recipe_sha256) || sha(raw.as_bytes()) != recipe_sha256 {
        return invalid("ctc_onnx_recipe_hash_mismatch");
    }
    let recipe: ModelRecipe = serde_json::from_str(raw)?;
    recipe.validate()?;
    file.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    let model_sha256 = format!("{hash:x}", hash = hash.finalize());
    if expected_hash.is_some_and(|h| !h.eq_ignore_ascii_case(&model_sha256)) {
        return invalid("ctc_onnx_model_hash_mismatch");
    }
    Ok(InspectedModel {
        model_sha256,
        model_bytes: bytes,
        ir_version: ir,
        recipe,
        recipe_sha256,
        input,
        output,
        external_tensor_data_rejected: true,
    })
}

/// Separate from the Python reference hash embedded in the emission model.
pub fn decoder_identity() -> String {
    format!("{DECODER_RECIPE_VERSION}:{}", sha(include_bytes!("ctc.rs")))
}

#[derive(Debug, Clone, Serialize)]
pub struct InspectedSileroModel {
    pub format: &'static str,
    pub model_sha256: String,
    pub model_bytes: u64,
}
/// Reuses the bounded ONNX container reader. Import checks do not initialize ORT.
/// Operator support/actual probability shape are checked only by explicit use.
pub fn inspect_silero_model(
    path: &Path,
    expected_hash: Option<&str>,
) -> Result<InspectedSileroModel> {
    if expected_hash.is_some_and(|hash| !is_sha(hash)) {
        return invalid("silero_invalid_expected_sha256");
    }
    let mut file = File::open(path)?;
    let bytes = file.metadata()?.len();
    if bytes == 0 || bytes > 32 * 1024 * 1024 {
        return invalid("silero_model_size_unsupported");
    }
    let (mut graph, mut ir, mut opset) = (None, None, None);
    fields(&mut file, 0, bytes, |file, field| {
        match field.number {
            1 if field.wire == 0 && ir.replace(field.value).is_some() => {
                return invalid("silero_duplicate_ir");
            }
            7 if field.wire == 2 && graph.replace((field.start, field.end)).is_some() => {
                return invalid("silero_duplicate_graph");
            }
            8 if field.wire == 2 => {
                if opset.is_some() {
                    return invalid("silero_multiple_opsets_unsupported");
                }
                let (mut domain, mut version) = (String::new(), None);
                fields(file, field.start, field.end, |file, value| {
                    match value.number {
                        1 => domain = text(file, value)?,
                        2 if value.wire == 0 => version = Some(value.value),
                        _ => return invalid("silero_invalid_opset"),
                    }
                    Ok(())
                })?;
                if !domain.is_empty() || !matches!(version, Some(16 | 17)) {
                    return invalid("silero_unsupported_opset");
                }
                opset = version;
            }
            20 | 25 => return invalid("silero_training_or_functions_unsupported"),
            _ => {}
        }
        Ok(())
    })?;
    if !matches!(ir, Some(7..=10)) || opset.is_none() {
        return invalid("silero_unsupported_ir_or_opset");
    }
    let (start, end) = graph.ok_or(OnnxCtcError::Invalid("silero_graph_missing"))?;
    scan_tensors(&mut file, start, end, Container::Graph, 0)?;
    let (mut inputs, mut outputs) = (BTreeMap::new(), BTreeMap::new());
    fields(&mut file, start, end, |file, field| {
        if field.number == 11 || field.number == 12 {
            if field.wire != 2 {
                return invalid("silero_invalid_graph_io");
            }
            let tensor = tensor_descriptor(file, field.start, field.end)?;
            let values = if field.number == 11 {
                &mut inputs
            } else {
                &mut outputs
            };
            if values.insert(tensor.name.clone(), tensor).is_some() {
                return invalid("silero_duplicate_io");
            }
        }
        Ok(())
    })?;
    fn descriptor(
        values: &BTreeMap<String, TensorDescriptor>,
        name: &str,
        element_type: u64,
        dims: &[u64],
    ) -> bool {
        values.get(name).is_some_and(|tensor| {
            tensor.element_type == element_type
                && tensor.dimensions.len() == dims.len()
                && tensor
                    .dimensions
                    .iter()
                    .zip(dims)
                    .all(|(actual, expected)| actual.is_none_or(|actual| actual == *expected))
        })
    }
    if inputs.len() != 3
        || outputs.len() != 2
        || !descriptor(&inputs, "input", 1, &[1, 576])
        || !descriptor(&inputs, "state", 1, &[2, 1, 128])
        || !descriptor(&inputs, "sr", 7, &[])
        || !descriptor(&outputs, "output", 1, &[1, 1])
        || !descriptor(&outputs, "stateN", 1, &[2, 1, 128])
    {
        return invalid("silero_incompatible_io");
    }
    file.seek(SeekFrom::Start(0))?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    let model_sha256 = format!("{:x}", digest.finalize());
    if expected_hash.is_some_and(|hash| !hash.eq_ignore_ascii_case(&model_sha256)) {
        return invalid("silero_model_identity_changed");
    }
    Ok(InspectedSileroModel {
        format: "silero-onnx-16k-recurrent-v1",
        model_sha256,
        model_bytes: bytes,
    })
}

#[derive(Default, Clone)]
pub struct CtcCancellation {
    inner: Arc<CancellationInner>,
}
#[derive(Default)]
struct CancellationInner {
    requested: Arc<AtomicBool>,
    active: Mutex<Option<Arc<RunOptions>>>,
}
impl CtcCancellation {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn is_cancelled(&self) -> bool {
        self.inner.requested.load(Ordering::Acquire)
    }
    pub(crate) fn shared_flag(&self) -> Arc<AtomicBool> {
        self.inner.requested.clone()
    }
    /// Only requests termination. The caller must still wait for align/open to
    /// return and for Session ownership to be dropped before claiming native exit.
    pub fn cancel(&self) -> Result<()> {
        self.inner.requested.store(true, Ordering::Release);
        let guard = self
            .inner
            .active
            .lock()
            .map_err(|_| OnnxCtcError::Invalid("ctc_onnx_cancel_lock_poisoned"))?;
        if let Some(options) = guard.as_ref() {
            options.terminate().map_err(ort_error)?;
        }
        Ok(())
    }
    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(OnnxCtcError::Cancelled)
        } else {
            Ok(())
        }
    }
    pub(crate) fn register(&self, options: Arc<RunOptions>) -> Result<RunRegistration<'_>> {
        let mut guard = self
            .inner
            .active
            .lock()
            .map_err(|_| OnnxCtcError::Invalid("ctc_onnx_cancel_lock_poisoned"))?;
        if guard.is_some() {
            return invalid("ctc_onnx_cancel_handle_already_active");
        }
        self.check()?;
        *guard = Some(options);
        Ok(RunRegistration { cancel: self })
    }
}
pub(crate) struct RunRegistration<'a> {
    cancel: &'a CtcCancellation,
}
impl Drop for RunRegistration<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.cancel.inner.active.lock() {
            *active = None;
        }
    }
}

#[derive(Debug, Clone)]
pub struct OnnxCtcConfig {
    pub runtime_library: PathBuf,
    pub model_path: PathBuf,
    pub expected_model_sha256: String,
    pub intra_threads: usize,
}
pub struct OnnxCtcRuntime {
    session: Session,
    model: InspectedModel,
    runtime_sha256: String,
}
struct RuntimeBinding {
    path: PathBuf,
    runtime_sha256: String,
    ready: bool,
}
static LOADED_RUNTIME: OnceLock<Mutex<Option<RuntimeBinding>>> = OnceLock::new();
/// CTC and VAD share one process-wide explicitly selected native library.
pub(crate) fn initialize_runtime(library: &Path) -> Result<String> {
    let (path, runtime_sha256) = resolve_runtime_library(library)?;
    let text = path
        .to_str()
        .ok_or(OnnxCtcError::Invalid("ctc_onnx_runtime_path_not_utf8"))?;
    let mut selected = LOADED_RUNTIME
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| OnnxCtcError::Invalid("ctc_onnx_loader_lock_poisoned"))?;
    if selected
        .as_ref()
        .is_some_and(|old| old.path != path || old.runtime_sha256 != runtime_sha256)
    {
        return invalid("ctc_onnx_runtime_already_bound_to_other_library");
    }
    if selected.as_ref().is_some_and(|old| !old.ready) {
        return invalid("ctc_onnx_runtime_initialization_previously_failed");
    }
    if selected.is_none() {
        *selected = Some(RuntimeBinding {
            path: path.clone(),
            runtime_sha256: runtime_sha256.clone(),
            ready: false,
        });
        let committed = std::panic::catch_unwind(|| ort::init_from(text).commit())
            .map_err(|_| OnnxCtcError::Invalid("ctc_onnx_runtime_load_failed"))?
            .map_err(ort_error)?;
        if !committed {
            return invalid("ctc_onnx_runtime_initialized_outside_adapter");
        }
        selected.as_mut().unwrap().ready = true;
    }
    Ok(runtime_sha256)
}
impl OnnxCtcRuntime {
    /// Cancellation before open performs zero model/runtime IO; during synchronous
    /// ORT construction it is observed after construction, then Session is dropped.
    pub fn open(config: &OnnxCtcConfig, cancel: &CtcCancellation) -> Result<Self> {
        cancel.check()?;
        if !(1..=4).contains(&config.intra_threads) {
            return invalid("ctc_onnx_invalid_thread_count");
        }
        let model = inspect_model(&config.model_path, Some(&config.expected_model_sha256))?;
        cancel.check()?;
        let runtime_sha256 = initialize_runtime(&config.runtime_library)?;
        cancel.check()?;
        let session = Session::builder()
            .map_err(ort_error)?
            .with_intra_threads(config.intra_threads)
            .map_err(ort_error)?
            .with_inter_threads(1)
            .map_err(ort_error)?
            .commit_from_file(&config.model_path)
            .map_err(ort_error)?;
        cancel.check()?;
        if session.inputs.len() != 1
            || session.outputs.len() != 1
            || session.inputs[0].name != "waveform"
            || session.outputs[0].name != "logits"
        {
            return invalid("ctc_onnx_runtime_io_mismatch");
        }
        for (kind, output) in [
            (&session.inputs[0].input_type, false),
            (&session.outputs[0].output_type, true),
        ] {
            match kind {
                ValueType::Tensor {
                    ty: TensorElementType::Float32,
                    shape,
                    ..
                } if if output {
                    valid_output_metadata(shape.as_ref())
                } else {
                    shape.as_ref() == [1, -1]
                } => {}
                _ => return invalid("ctc_onnx_runtime_io_mismatch"),
            }
        }
        let actual = session.metadata().map_err(ort_error)?;
        if actual
            .custom("linewise_ctc_recipe_sha256")
            .map_err(ort_error)?
            .as_deref()
            != Some(model.recipe_sha256.as_str())
        {
            return invalid("ctc_onnx_runtime_metadata_mismatch");
        }
        drop(actual);
        if hash_file(&config.model_path)? != model.model_sha256 {
            return invalid("ctc_onnx_model_changed_during_open");
        }
        Ok(Self {
            session,
            model,
            runtime_sha256,
        })
    }
    fn infer(&mut self, samples: &[f32], cancel: &CtcCancellation) -> Result<Vec<f32>> {
        cancel.check()?;
        if samples.len() < 400
            || samples.len() > 22 * 16_000
            || samples.iter().any(|x| !x.is_finite())
        {
            return invalid("ctc_onnx_invalid_input_window");
        }
        let tensor =
            TensorRef::from_array_view(([1usize, samples.len()], samples)).map_err(ort_error)?;
        let options = Arc::new(RunOptions::new().map_err(ort_error)?);
        let registration = cancel.register(Arc::clone(&options))?;
        let result = self
            .session
            .run_with_options(ort::inputs!["waveform"=>tensor], &options);
        let output = match result {
            Ok(output) => output,
            Err(_) if cancel.is_cancelled() => return Err(OnnxCtcError::Cancelled),
            Err(e) => return Err(ort_error(e)),
        };
        let (shape, values) = output["logits"]
            .try_extract_tensor::<f32>()
            .map_err(ort_error)?;
        let frames = (samples.len() - 400) / 320 + 1;
        validate_output_shape(shape.as_ref(), values.len(), frames)?;
        let values = logits_to_log_probabilities(values)?;
        drop(output);
        drop(registration);
        // A successful final inference is consumed even if a late cancel just arrived;
        // its completed raw response belongs to the shared durable executor.
        Ok(values)
    }
}

// Exporters may leave the declared output batch symbolic. Each actual run is
// still a single supplied waveform and must return exactly [1, frames, 29].
fn valid_output_metadata(shape: &[i64]) -> bool {
    matches!(shape, [1 | -1, -1, 29])
}
fn validate_output_shape(shape: &[i64], values: usize, frames: usize) -> Result<()> {
    if shape != [1, frames as i64, 29] || values != frames * 29 {
        return invalid("ctc_onnx_output_shape_mismatch");
    }
    Ok(())
}

/// Stable FP32 log-softmax. Reject non-finite logits instead of manufacturing
/// confidence. It does not perform any waveform mean/variance normalization.
pub fn logits_to_log_probabilities(logits: &[f32]) -> Result<Vec<f32>> {
    if logits.is_empty()
        || !logits.len().is_multiple_of(29)
        || logits.iter().any(|v| !v.is_finite())
    {
        return invalid("ctc_onnx_invalid_logits");
    }
    let mut result = Vec::with_capacity(logits.len());
    for row in logits.chunks_exact(29) {
        let maximum = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let total = row.iter().map(|v| (v - maximum).exp()).sum::<f32>().ln();
        result.extend(row.iter().map(|v| v - maximum - total));
    }
    Ok(result)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmissionWindow {
    pub core_start: u64,
    pub core_end: u64,
    pub read_start: u64,
    pub read_end: u64,
}
/// A bounded first-pass block; caller owns persistence and its privacy policy.
pub type EmissionCapture<'a> = dyn FnMut(EmissionWindow, u64, &[f32]) -> std::io::Result<()> + 'a;

pub fn emission_windows(total_samples: u64) -> Result<Vec<EmissionWindow>> {
    if !(400..=14_400 * 16_000).contains(&total_samples) {
        return invalid("ctc_onnx_audio_duration_unsupported");
    }
    let mut result = Vec::new();
    let mut start = 0;
    while start < total_samples {
        let end = (start + CORE_SAMPLES).min(total_samples);
        result.push(EmissionWindow {
            core_start: start,
            core_end: end,
            read_start: start.saturating_sub(CONTEXT_SAMPLES),
            read_end: (end + CONTEXT_SAMPLES).min(total_samples),
        });
        start = end;
    }
    Ok(result)
}
fn retained(window: EmissionWindow, log_probs: &[f32], expected_start: u64) -> Result<Vec<f32>> {
    let mut output = Vec::new();
    let mut first = None;
    for (index, row) in log_probs.chunks_exact(29).enumerate() {
        let centre = window.read_start + 200 + index as u64 * 320;
        if centre >= window.core_start && centre < window.core_end {
            if first.is_none() {
                first = Some((centre - 200) / 320);
            }
            output.extend_from_slice(row);
        }
    }
    if first.is_some_and(|frame| frame != expected_start) {
        return invalid("ctc_onnx_noncontiguous_emission_grid");
    }
    Ok(output)
}

fn hash_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn media_error(error: crate::MediaError) -> OnnxCtcError {
    match error {
        crate::MediaError::Cancelled => OnnxCtcError::Cancelled,
        crate::MediaError::Invalid(code) => OnnxCtcError::Invalid(code),
        crate::MediaError::Io(e) => OnnxCtcError::Io(e),
        e => OnnxCtcError::Runtime(e.to_string()),
    }
}
fn duration_ms(frames: u64, rate: u32) -> u64 {
    let value = frames * 1000;
    let denominator = u64::from(rate);
    let whole = value / denominator;
    let rem = value % denominator;
    whole + u64::from(rem * 2 > denominator || (rem * 2 == denominator && whole % 2 == 1))
}
impl OnnxCtcRuntime {
    pub fn model(&self) -> &InspectedModel {
        &self.model
    }
    /// Identity of the native library actually bound when this session opened.
    /// Model/recipe identities remain available through model() and recipe_identity().
    pub fn runtime_sha256(&self) -> &str {
        &self.runtime_sha256
    }
    /// Must enter a NEW provider recipe, never replace legacy Python replay keys.
    pub fn recipe_identity(&self) -> Result<String> {
        alignment_identity(&self.model, &self.runtime_sha256)
    }
    /// Owns the Session until return. A late cancel after complete evidence/raw is
    /// retained as a completed raw response; cancellation before completion is Err.
    /// There is no detached watcher; RunOptions registration ends after Run returns.
    pub fn align_segments_raw(
        self,
        audio: &Path,
        sentences: &[String],
        language: &str,
        cancel: &CtcCancellation,
    ) -> Result<Vec<u8>> {
        self.align_segments_raw_detailed(audio, sentences, language, cancel)
            .map(|attempt| attempt.raw)
    }

    pub fn align_segments_raw_detailed(
        mut self,
        audio: &Path,
        sentences: &[String],
        language: &str,
        cancel: &CtcCancellation,
    ) -> Result<AlignmentAttempt> {
        let result = self.align_segments_raw_detailed_reusing(audio, sentences, language, cancel);
        drop(self);
        result
    }

    /// Sequential use of this already-open model. Every call owns fresh decoding
    /// state and each inference owns new RunOptions; no cancellation token is cached.
    /// The caller owns session lifetime and must drop it before claiming resource exit.
    pub fn align_segments_raw_detailed_reusing(
        &mut self,
        audio: &Path,
        sentences: &[String],
        language: &str,
        cancel: &CtcCancellation,
    ) -> Result<AlignmentAttempt> {
        self.align_segments_raw_captured_reusing(
            audio,
            sentences,
            language,
            cancel,
            &mut |_, _, _| Ok(()),
        )
    }

    /// Explicit developer capture only: first-pass, retained global-grid log
    /// probabilities. Normal calls use a no-op and perform no diagnostic IO.
    /// Capture errors are errors of this explicit diagnostic invocation.
    pub fn align_segments_raw_captured(
        mut self,
        audio: &Path,
        sentences: &[String],
        language: &str,
        cancel: &CtcCancellation,
        capture: &mut EmissionCapture<'_>,
    ) -> Result<AlignmentAttempt> {
        let result =
            self.align_segments_raw_captured_reusing(audio, sentences, language, cancel, capture);
        drop(self);
        result
    }
    fn align_segments_raw_captured_reusing(
        &mut self,
        audio: &Path,
        sentences: &[String],
        language: &str,
        cancel: &CtcCancellation,
        capture: &mut EmissionCapture<'_>,
    ) -> Result<AlignmentAttempt> {
        let mut evidence_rejection = None;
        let result = self.align(
            audio,
            sentences,
            language,
            cancel,
            &mut |failure| {
                evidence_rejection = Some(failure);
            },
            capture,
        );
        alignment_attempt(result, evidence_rejection)
    }

    /// Explicit review evidence only. Reuses the same inference windows and one
    /// DP per section, collecting later legal words after the first low score.
    /// Hard failures produce no complete report; cancellation still returns Err.
    pub fn align_segments_raw_evaluated(
        mut self,
        audio: &Path,
        sentences: &[String],
        language: &str,
        cancel: &CtcCancellation,
    ) -> Result<EvaluatedAlignmentAttempt> {
        let result = self.align_segments_raw_evaluated_reusing(audio, sentences, language, cancel);
        drop(self);
        result
    }
    /// Reuse model/session allocation, never evaluation results or per-run controls.
    /// A cancelled call leaves its own token cancelled; a fresh token may run next.
    pub fn align_segments_raw_evaluated_reusing(
        &mut self,
        audio: &Path,
        sentences: &[String],
        language: &str,
        cancel: &CtcCancellation,
    ) -> Result<EvaluatedAlignmentAttempt> {
        let artifacts = EvaluationArtifacts {
            model_sha256: self.model.model_sha256.clone(),
            model_recipe_sha256: self.model.recipe_sha256.clone(),
            runtime_sha256: self.runtime_sha256.clone(),
            alignment_identity: self.recipe_identity()?,
        };
        let labels = self.model.recipe.labels.clone();
        evaluated_with_inference(
            audio,
            sentences,
            language,
            cancel,
            &labels,
            artifacts,
            &mut |samples, cancel| self.infer(samples, cancel),
        )
    }
    fn align(
        &mut self,
        audio: &Path,
        sentences: &[String],
        language: &str,
        cancel: &CtcCancellation,
        observe: &mut dyn FnMut(ctc::EvidenceRejection),
        capture: &mut EmissionCapture<'_>,
    ) -> Result<Subtitle> {
        let labels = self.model.recipe.labels.clone();
        align_with_inference(
            audio,
            sentences,
            language,
            cancel,
            &labels,
            &mut |samples, cancel| self.infer(samples, cancel),
            AlignmentCallbacks {
                observe,
                capture,
                evaluation: None,
            },
        )
    }
}

fn evaluated_with_inference(
    audio: &Path,
    sentences: &[String],
    language: &str,
    cancel: &CtcCancellation,
    labels: &[String],
    artifacts: EvaluationArtifacts,
    infer: &mut WindowInference<'_>,
) -> Result<EvaluatedAlignmentAttempt> {
    let mut evaluation = EvaluationRun::new(artifacts);
    let mut evidence_rejection = None;
    let result = align_with_inference(
        audio,
        sentences,
        language,
        cancel,
        labels,
        infer,
        AlignmentCallbacks {
            observe: &mut |failure| {
                evidence_rejection.get_or_insert(failure);
            },
            capture: &mut |_, _, _| Ok(()),
            evaluation: Some(&mut evaluation),
        },
    );
    evaluated_attempt(result, evidence_rejection, evaluation)
}

struct EvaluationArtifacts {
    model_sha256: String,
    model_recipe_sha256: String,
    runtime_sha256: String,
    alignment_identity: String,
}
struct EvaluationRun {
    artifacts: EvaluationArtifacts,
    report: Option<CompleteAlignmentEvaluation>,
    failure: Option<String>,
}
impl EvaluationRun {
    fn new(artifacts: EvaluationArtifacts) -> Self {
        Self {
            artifacts,
            report: None,
            failure: None,
        }
    }
}
type WindowInference<'a> = dyn FnMut(&[f32], &CtcCancellation) -> Result<Vec<f32>> + 'a;
struct AlignmentCallbacks<'a, 'capture> {
    observe: &'a mut dyn FnMut(ctc::EvidenceRejection),
    capture: &'a mut EmissionCapture<'capture>,
    evaluation: Option<&'a mut EvaluationRun>,
}
pub(crate) struct EvaluationPcmSource {
    file: File,
    info: crate::wav::WavInfo,
    sha256: String,
    bytes: u64,
}
impl EvaluationPcmSource {
    pub(crate) fn reader(&self) -> Result<crate::ctc_pcm::Pcm16kReader> {
        crate::ctc_pcm::Pcm16kReader::from_file(self.file.try_clone()?).map_err(media_error)
    }

    pub(crate) fn binding(
        &self,
        output_samples_16k: u64,
        emission_frames: u64,
    ) -> EvaluationPcmBinding {
        EvaluationPcmBinding {
            sha256: self.sha256.clone(),
            bytes: self.bytes,
            sample_rate_hz: self.info.sample_rate_hz,
            channels: self.info.channels,
            frames: self.info.frames,
            output_samples_16k,
            emission_frames,
        }
    }

    pub(crate) fn open(path: &Path, cancel: &CtcCancellation) -> Result<Self> {
        cancel.check()?;
        let mut file = File::open(path)?;
        let info = crate::wav::inspect_file(&mut file).map_err(media_error)?;
        if info.frames == 0 || info.frames > u64::from(info.sample_rate_hz) * 14_400 {
            return invalid("ctc_onnx_audio_duration_unsupported");
        }
        let bytes = file.metadata()?.len();
        let sha256 = hash_pcm_handle(&mut file, Some(cancel))?;
        Ok(Self {
            file,
            info,
            sha256,
            bytes,
        })
    }
    pub(crate) fn finish(
        mut self,
        output_samples_16k: u64,
        emission_frames: u64,
    ) -> Result<EvaluationPcmBinding> {
        // Hash the very same read handle, not a reopened path. Only this explicit
        // report does bounded-buffer pre/post PCM hashing; model/runtime hashes
        // are reused from the already verified session. No course copy is made.
        if self.file.metadata()?.len() != self.bytes
            || hash_pcm_handle(&mut self.file, None)? != self.sha256
        {
            return invalid("ctc_onnx_evaluation_pcm_changed");
        }
        Ok(self.binding(output_samples_16k, emission_frames))
    }
}
fn hash_pcm_handle(file: &mut File, cancel: Option<&CtcCancellation>) -> Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn align_section_for_run(
    plan: &ctc::TextPlan,
    section: ctc::Section,
    emissions: &ctc::Emissions<'_>,
    callbacks: &mut AlignmentCallbacks<'_, '_>,
    rejections: &mut Vec<ctc::EvidenceRejection>,
) -> Result<ctc::SectionEvidence> {
    if callbacks.evaluation.is_none() {
        return Ok(ctc::align_section_observed(
            plan,
            section,
            emissions,
            callbacks.observe,
        )?);
    }
    let evaluation = ctc::evaluate_section(plan, section, emissions)?;
    for rejection in evaluation.rejections {
        if rejections.is_empty() {
            (callbacks.observe)(rejection);
        }
        rejections.push(rejection);
    }
    Ok(evaluation.evidence)
}
fn alignment_attempt(
    result: Result<Subtitle>,
    evidence_rejection: Option<ctc::EvidenceRejection>,
) -> Result<AlignmentAttempt> {
    let response = match result {
        Ok(subtitle) => AlignmentResponse {
            acoustic_boundaries: None,
            status: AlignmentStatus::Aligned,
            subtitle: Some(subtitle),
            reason: None,
        },
        Err(OnnxCtcError::Cancelled) => return Err(OnnxCtcError::Cancelled),
        Err(error) => {
            let unsupported = matches!(
                error,
                OnnxCtcError::Alignment(
                    ctc::CtcError::EmptySegment
                        | ctc::CtcError::CharactersNotInModel
                        | ctc::CtcError::ReliableAnchorUnavailable
                        | ctc::CtcError::RemainingAudioHasNoTextAnchor
                        | ctc::CtcError::UnsupportedLanguage
                        | ctc::CtcError::WindowWorkingSetExceeded
                )
            );
            AlignmentResponse {
                acoustic_boundaries: None,
                status: if unsupported {
                    AlignmentStatus::Unsupported
                } else {
                    AlignmentStatus::Failed
                },
                subtitle: None,
                reason: Some(error.code().into()),
            }
        }
    };
    Ok(AlignmentAttempt {
        raw: serde_json::to_vec(&response)?,
        evidence_rejection,
    })
}
fn evaluated_attempt(
    result: Result<Subtitle>,
    first_rejection: Option<ctc::EvidenceRejection>,
    mut evaluation: EvaluationRun,
) -> Result<EvaluatedAlignmentAttempt> {
    if matches!(result, Err(OnnxCtcError::Cancelled)) {
        return Err(OnnxCtcError::Cancelled);
    }
    if evaluation.report.is_none() && evaluation.failure.is_none() {
        evaluation.failure = result.as_ref().err().map(|error| error.code().into());
    }
    // A later evaluation-only failure must not replace the original strict
    // first-low rejection. Its own cause stays separate; no report is returned.
    let strict_result = if first_rejection.is_some_and(|failure| {
        failure.predicate == ctc::EvidencePredicate::BelowMinimumConfidence
            && failure
                .confidence
                .is_some_and(|score| score.is_finite() && (0.0..=1.0).contains(&score))
    }) {
        Err(ctc::CtcError::EvidenceBelowThreshold.into())
    } else {
        result
    };
    Ok(EvaluatedAlignmentAttempt {
        strict: alignment_attempt(strict_result, first_rejection)?,
        complete_evaluation: evaluation.report,
        evaluation_failure: evaluation.failure,
    })
}
fn align_with_inference(
    audio: &Path,
    sentences: &[String],
    language: &str,
    cancel: &CtcCancellation,
    labels: &[String],
    infer: &mut WindowInference<'_>,
    mut callbacks: AlignmentCallbacks<'_, '_>,
) -> Result<Subtitle> {
    cancel.check()?;
    if !crate::alignment::CtcAlignmentRuntime::supports_language(language) {
        return Err(ctc::CtcError::UnsupportedLanguage.into());
    }
    let labels = labels.iter().map(String::as_str).collect::<Vec<_>>();
    let vocabulary = ctc::Vocabulary::english(&labels)?;
    let plan = ctc::TextPlan::english(sentences, &vocabulary)?;
    let mut bound_pcm = if callbacks.evaluation.is_some() {
        Some(EvaluationPcmSource::open(audio, cancel)?)
    } else {
        None
    };
    let info = if let Some(source) = &bound_pcm {
        source.info.clone()
    } else {
        crate::wav::inspect(audio).map_err(media_error)?
    };
    // Validate duration before kernel/read allocations; original PCM need not be
    // mono16k. Resampling is an independently versioned bounded global lattice.
    if info.frames == 0 || info.frames > u64::from(info.sample_rate_hz) * 14_400 {
        return invalid("ctc_onnx_audio_duration_unsupported");
    }
    cancel.check()?;
    let mut reader = if let Some(source) = &mut bound_pcm {
        crate::ctc_pcm::Pcm16kReader::from_file(source.file.try_clone()?).map_err(media_error)?
    } else {
        crate::ctc_pcm::Pcm16kReader::open(audio).map_err(media_error)?
    };
    cancel.check()?;
    let control =
        crate::process::ProcessControl::from_shared_cancel(Arc::clone(&cancel.inner.requested));
    let windows = emission_windows(reader.frames())?;
    let frames_expected = (reader.frames() - 400) / 320 + 1;
    let short = frames_expected <= ctc::MAX_SECTION_FRAMES as u64;
    let mut greedy = ctc::GreedyWords::new(&vocabulary);
    let mut short_values = Vec::new();
    let mut frame_count = 0u64;
    for window in &windows {
        cancel.check()?;
        let samples = reader
            .read_window(window.read_start, window.read_end, &control)
            .map_err(media_error)?;
        let values = infer(&samples, cancel)?;
        let retained = retained(*window, &values, frame_count)?;
        if retained.is_empty() {
            continue;
        }
        let emissions = ctc::Emissions::new(&retained, &vocabulary, frame_count)?;
        (callbacks.capture)(*window, frame_count, &retained)?;
        frame_count += emissions.frames() as u64;
        if short {
            short_values.extend_from_slice(&retained);
        } else {
            greedy.push(&emissions)?;
        }
    }
    if frame_count != frames_expected {
        return invalid("ctc_onnx_frame_coverage_mismatch");
    }
    let sections = ctc::plan_sections(
        &plan,
        &if short { Vec::new() } else { greedy.finish() },
        frame_count,
    )?;
    let mut evidence = Vec::with_capacity(sections.len());
    let mut rejections = Vec::new();
    if short {
        evidence.push(align_section_for_run(
            &plan,
            sections[0],
            &ctc::Emissions::new(&short_values, &vocabulary, 0)?,
            &mut callbacks,
            &mut rejections,
        )?);
    } else {
        // Second pass uses identical 20s+1s model context, not independent 60s
        // inferences. At most one alignment section's logits remain resident.
        let mut section_index = 0;
        let mut pending = Vec::new();
        let mut base = 0;
        for window in &windows {
            cancel.check()?;
            let samples = reader
                .read_window(window.read_start, window.read_end, &control)
                .map_err(media_error)?;
            let values = infer(&samples, cancel)?;
            let retained = retained(*window, &values, base)?;
            let chunk_frames = retained.len() / 29;
            let mut offset = 0;
            while offset < chunk_frames {
                let section = *sections.get(section_index).ok_or(OnnxCtcError::Invalid(
                    "ctc_onnx_second_pass_coverage_mismatch",
                ))?;
                let needed = usize::try_from(section.frame_end - (base + offset as u64))
                    .map_err(|_| OnnxCtcError::Invalid("ctc_onnx_second_pass_coverage_mismatch"))?;
                let take = needed.min(chunk_frames - offset);
                pending.extend_from_slice(&retained[offset * 29..(offset + take) * 29]);
                offset += take;
                if base + offset as u64 == section.frame_end {
                    evidence.push(align_section_for_run(
                        &plan,
                        section,
                        &ctc::Emissions::new(&pending, &vocabulary, section.frame_start)?,
                        &mut callbacks,
                        &mut rejections,
                    )?);
                    pending.clear();
                    section_index += 1;
                }
            }
            base += chunk_frames as u64;
        }
        if section_index != sections.len() || !pending.is_empty() || base != frame_count {
            return invalid("ctc_onnx_second_pass_coverage_mismatch");
        }
    }
    if let (Some(evaluation), Some(source)) = (callbacks.evaluation.as_deref_mut(), bound_pcm) {
        let result = source.finish(reader.frames(), frame_count).and_then(|pcm| {
            let binding = EvaluationBinding {
                language: language.into(),
                pcm,
                sentences: sentences.to_vec(),
                sentences_sha256: sha(&serde_json::to_vec(sentences)?),
                model_sha256: evaluation.artifacts.model_sha256.clone(),
                model_recipe_sha256: evaluation.artifacts.model_recipe_sha256.clone(),
                runtime_sha256: evaluation.artifacts.runtime_sha256.clone(),
                alignment_identity: evaluation.artifacts.alignment_identity.clone(),
                decoder_identity: decoder_identity(),
                resampler_recipe: crate::ctc_pcm::RESAMPLER_RECIPE_ID.into(),
            };
            CompleteAlignmentEvaluation::from_sections(binding, &evidence, &rejections)
                .map_err(|error| OnnxCtcError::Invalid(error.code()))
        });
        match result {
            Ok(report) => evaluation.report = Some(report),
            Err(error) => evaluation.failure = Some(error.code().into()),
        }
    }
    if !rejections.is_empty() {
        return Err(ctc::CtcError::EvidenceBelowThreshold.into());
    }
    // Do not discard a fully completed result because a late cancel arrived
    // between the final synchronous Run return and raw serialization.
    Ok(ctc::assemble_subtitle_observed(
        &plan,
        &evidence,
        language,
        duration_ms(info.frames, info.sample_rate_hz),
        callbacks.observe,
    )?)
}

/// Pure recipe construction: callers can inspect/import once, then persist a new
/// operation identity without creating a Session or loading ORT in the worker.
pub fn alignment_identity(model: &InspectedModel, runtime_library_sha256: &str) -> Result<String> {
    if !is_sha(&model.model_sha256)
        || !is_sha(&model.recipe_sha256)
        || !is_sha(runtime_library_sha256)
    {
        return invalid("ctc_onnx_invalid_identity_sha256");
    }
    Ok(sha(format!(
        "onnx-api22:{}:{}:{}:{}:{}:{}:{}",
        model.model_sha256.to_ascii_lowercase(),
        model.recipe_sha256.to_ascii_lowercase(),
        runtime_library_sha256.to_ascii_lowercase(),
        decoder_identity(),
        crate::ctc_pcm::RESAMPLER_RECIPE_ID,
        sha(include_bytes!("ctc_pcm.rs")),
        sha(include_bytes!("ctc_onnx.rs"))
    )
    .as_bytes()))
}
#[cfg(target_os = "android")]
struct AndroidRuntimeBinding {
    path: PathBuf,
    sha256: String,
}
#[cfg(target_os = "android")]
static ANDROID_RUNTIME: OnceLock<AndroidRuntimeBinding> = OnceLock::new();
/// Trust boundary: only this App's ClassLoader resolver/private JNI may bind.
/// The hash must be streamed from the actual resolved file or current APK entry,
/// not accepted from a model/user request. APK!/lib paths intentionally remain
/// virtual and are handed verbatim to Android's dlopen implementation.
#[cfg(target_os = "android")]
pub fn bind_android_runtime(path: &Path, actual_entry_sha256: &str) -> Result<()> {
    if !path.is_absolute()
        || path.file_name().and_then(|n| n.to_str()) != Some("libonnxruntime.so")
        || path.to_str().is_none_or(|s| s.contains('\0'))
        || !is_sha(actual_entry_sha256)
    {
        return invalid("ctc_onnx_invalid_android_runtime_binding");
    }
    let candidate = AndroidRuntimeBinding {
        path: path.to_path_buf(),
        sha256: actual_entry_sha256.to_ascii_lowercase(),
    };
    let selected = ANDROID_RUNTIME.get_or_init(|| candidate);
    if selected.path != path || !selected.sha256.eq_ignore_ascii_case(actual_entry_sha256) {
        return invalid("ctc_onnx_android_runtime_already_bound");
    }
    Ok(())
}
#[cfg(target_os = "android")]
fn resolve_runtime_library(path: &Path) -> Result<(PathBuf, String)> {
    let bound = ANDROID_RUNTIME
        .get()
        .ok_or(OnnxCtcError::Invalid("ctc_onnx_android_runtime_not_bound"))?;
    if bound.path != path {
        return invalid("ctc_onnx_android_runtime_path_not_trusted");
    }
    Ok((bound.path.clone(), bound.sha256.clone()))
}
#[cfg(not(target_os = "android"))]
fn resolve_runtime_library(path: &Path) -> Result<(PathBuf, String)> {
    let path = path.canonicalize()?;
    let hash = hash_file(&path)?;
    Ok((path, hash))
}

#[cfg(test)]
mod window_controls {
    use super::*;
    #[test]
    fn symbolic_batch_metadata_does_not_allow_batched_actual_output() {
        assert!(valid_output_metadata(&[-1, -1, 29]));
        assert!(valid_output_metadata(&[1, -1, 29]));
        for shape in [[2, -1, 29], [-1, -1, 32], [-1, -1, -1]] {
            assert!(!valid_output_metadata(&shape));
        }
        assert!(validate_output_shape(&[1, 10, 29], 290, 10).is_ok());
        for (shape, length) in [
            ([2, 10, 29], 580),
            ([-1, 10, 29], 290),
            ([1, 9, 29], 261),
            ([1, 10, 32], 320),
            ([1, 10, 29], 289),
        ] {
            assert_eq!(
                validate_output_shape(&shape, length, 10)
                    .unwrap_err()
                    .code(),
                "ctc_onnx_output_shape_mismatch"
            );
        }
    }
    #[test]
    fn centre_crop_counts_real_terminal_frames_including_empty_final_core() {
        for samples in [95 * 16000, 20 * 16000 + 50, 60 * 16000, 400] {
            let mut base = 0;
            for window in emission_windows(samples).unwrap() {
                let frames = (window.read_end - window.read_start - 400) / 320 + 1;
                let rows = vec![-(29f32).ln(); frames as usize * 29];
                let kept = retained(window, &rows, base).unwrap();
                base += kept.len() as u64 / 29;
            }
            assert_eq!(base, (samples - 400) / 320 + 1);
            if samples == 95 * 16000 {
                assert_eq!(base, 4749);
            }
        }
    }
}

#[cfg(test)]
mod evaluation_controls {
    use super::*;
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::sync::atomic::AtomicU64;

    struct OwnedAudio {
        path: PathBuf,
    }
    impl OwnedAudio {
        fn new(frames: u32) -> Self {
            static COUNT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::var_os("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("ctc-evaluation-controls");
            fs::create_dir_all(&root).unwrap();
            let directory = root.join(format!(
                "{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                COUNT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&directory).unwrap();
            let path = directory.join("controlled.wav");
            let mut bytes = Vec::new();
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&(36 + frames * 2).to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt ");
            bytes.extend_from_slice(&16u32.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&16000u32.to_le_bytes());
            bytes.extend_from_slice(&32000u32.to_le_bytes());
            bytes.extend_from_slice(&2u16.to_le_bytes());
            bytes.extend_from_slice(&16u16.to_le_bytes());
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&(frames * 2).to_le_bytes());
            bytes.resize(44 + frames as usize * 2, 0);
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap()
                .write_all(&bytes)
                .unwrap();
            Self { path }
        }
    }
    impl Drop for OwnedAudio {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
            let _ = fs::remove_dir(self.path.parent().unwrap());
        }
    }
    fn artifacts() -> EvaluationArtifacts {
        EvaluationArtifacts {
            model_sha256: "b".repeat(64),
            model_recipe_sha256: "c".repeat(64),
            runtime_sha256: "d".repeat(64),
            alignment_identity: "e".repeat(64),
        }
    }
    fn labels() -> Vec<String> {
        [
            "-", "|", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O",
            "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z", "'",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    }
    enum Fault {
        None,
        InvalidEmissions,
        MutatedSource,
    }
    struct ControlledResult {
        result: Result<Subtitle>,
        first: Option<ctc::EvidenceRejection>,
        evaluation: EvaluationRun,
        inferences: usize,
        captures: Vec<(EmissionWindow, u64, Vec<f32>)>,
    }
    fn run(
        audio: &OwnedAudio,
        evaluated: bool,
        first_probability: f32,
        fault: Fault,
    ) -> ControlledResult {
        let cancel = CtcCancellation::new();
        let mut evaluation = EvaluationRun::new(artifacts());
        let labels = labels();
        let vocabulary =
            ctc::Vocabulary::english(&labels.iter().map(String::as_str).collect::<Vec<_>>())
                .unwrap();
        let windows = emission_windows(21 * 16000).unwrap();
        let mut inferences = 0;
        let mut captures = Vec::new();
        let mut first = None;
        let result = align_with_inference(
            &audio.path,
            &[" A, B!".into()],
            "en",
            &cancel,
            &labels,
            &mut |samples, _| {
                let window = windows[inferences];
                inferences += 1;
                assert_eq!(samples.len() as u64, window.read_end - window.read_start);
                let count = (samples.len() - 400) / 320 + 1;
                let mut values = Vec::with_capacity(count * 29);
                for frame in 0..count {
                    let global = window.read_start / 320 + frame as u64;
                    let (token, probability) = match global {
                        1 => (vocabulary.token('A').unwrap(), first_probability),
                        2 => (vocabulary.token('|').unwrap(), 0.99),
                        1001 => (vocabulary.token('B').unwrap(), 0.95),
                        _ => (0, 0.99),
                    };
                    values.extend((0..29).map(|index| {
                        if index == token {
                            probability.ln()
                        } else {
                            ((1.0 - probability) / 28.0).ln()
                        }
                    }));
                }
                if matches!(fault, Fault::InvalidEmissions) {
                    values[0] = f32::NAN;
                }
                if matches!(fault, Fault::MutatedSource) && inferences == 1 {
                    OpenOptions::new()
                        .append(true)
                        .open(&audio.path)
                        .unwrap()
                        .write_all(b"mutated")
                        .unwrap();
                }
                Ok(values)
            },
            AlignmentCallbacks {
                observe: &mut |failure| {
                    first.get_or_insert(failure);
                },
                capture: &mut |window, frame, values| {
                    captures.push((window, frame, values.to_vec()));
                    Ok(())
                },
                evaluation: if evaluated {
                    Some(&mut evaluation)
                } else {
                    None
                },
            },
        );
        ControlledResult {
            result,
            first,
            evaluation,
            inferences,
            captures,
        }
    }
    struct ReusedMockInference {
        token: char,
        confidence: f32,
        cancel_next: bool,
        corrupt_next: bool,
        calls: usize,
    }
    impl ReusedMockInference {
        fn infer(&mut self, samples: &[f32], cancel: &CtcCancellation) -> Result<Vec<f32>> {
            self.calls += 1;
            if std::mem::take(&mut self.cancel_next) {
                cancel.cancel()?;
                return Err(OnnxCtcError::Cancelled);
            }
            let names = labels();
            let vocabulary =
                ctc::Vocabulary::english(&names.iter().map(String::as_str).collect::<Vec<_>>())
                    .unwrap();
            let token = vocabulary.token(self.token).unwrap();
            let count = (samples.len() - 400) / 320 + 1;
            let mut values = Vec::with_capacity(count * 29);
            for frame in 0..count {
                let (selected, probability) = if frame == 1 {
                    (token, self.confidence)
                } else {
                    (0, 0.99)
                };
                values.extend((0..29).map(|index| {
                    if index == selected {
                        probability.ln()
                    } else {
                        ((1.0 - probability) / 28.0).ln()
                    }
                }));
            }
            if std::mem::take(&mut self.corrupt_next) {
                values[0] = f32::NAN;
            }
            Ok(values)
        }
        fn run(
            &mut self,
            audio: &OwnedAudio,
            text: &str,
            cancel: &CtcCancellation,
        ) -> Result<EvaluatedAlignmentAttempt> {
            evaluated_with_inference(
                &audio.path,
                &[text.into()],
                "en",
                cancel,
                &labels(),
                artifacts(),
                &mut |samples, cancel| self.infer(samples, cancel),
            )
        }
    }
    #[test]
    fn reusing_evaluation_is_request_local_and_cancelled_or_bad_run_does_not_stick() {
        let first_audio = OwnedAudio::new(16000);
        let next_audio = OwnedAudio::new(8000);
        let mut mock = ReusedMockInference {
            token: 'A',
            confidence: 0.2,
            cancel_next: false,
            corrupt_next: false,
            calls: 0,
        };
        let first = mock
            .run(&first_audio, "A", &CtcCancellation::new())
            .unwrap();
        assert!(first.strict.evidence_rejection.is_some());
        assert!(!first.complete_evaluation.unwrap().rejections.is_empty());
        mock.token = 'B';
        mock.confidence = 0.95;
        let next = mock.run(&next_audio, "B", &CtcCancellation::new()).unwrap();
        assert!(next.strict.evidence_rejection.is_none());
        assert!(next.evaluation_failure.is_none());
        let report = next.complete_evaluation.unwrap();
        report.validate().unwrap();
        assert!(report.rejections.is_empty());
        assert_eq!(report.binding.sentences, ["B"]);
        assert_eq!(
            report.binding.pcm.sha256,
            hash_file(&next_audio.path).unwrap()
        );
        assert_ne!(
            report.binding.pcm.sha256,
            hash_file(&first_audio.path).unwrap()
        );
        let cancelled = CtcCancellation::new();
        mock.cancel_next = true;
        assert!(matches!(
            mock.run(&first_audio, "B", &cancelled),
            Err(OnnxCtcError::Cancelled)
        ));
        assert!(cancelled.is_cancelled());
        let calls = mock.calls;
        assert!(matches!(
            mock.run(&first_audio, "B", &cancelled),
            Err(OnnxCtcError::Cancelled)
        ));
        assert_eq!(
            mock.calls, calls,
            "an already cancelled request does not reach inference"
        );
        mock.token = 'C';
        let recovered = mock
            .run(&first_audio, "C", &CtcCancellation::new())
            .unwrap();
        assert!(recovered.strict.evidence_rejection.is_none());
        assert!(recovered.evaluation_failure.is_none());
        assert_eq!(
            recovered.complete_evaluation.unwrap().binding.sentences,
            ["C"]
        );
        mock.corrupt_next = true;
        let corrupt = mock
            .run(&first_audio, "C", &CtcCancellation::new())
            .unwrap();
        assert!(corrupt.complete_evaluation.is_none());
        assert_eq!(
            corrupt.evaluation_failure.as_deref(),
            Some("ctc_invalid_log_probabilities")
        );
        mock.token = 'D';
        let recovered = mock.run(&next_audio, "D", &CtcCancellation::new()).unwrap();
        assert!(recovered.evaluation_failure.is_none());
        assert!(recovered.strict.evidence_rejection.is_none());
        let report = recovered.complete_evaluation.unwrap();
        assert_eq!(report.binding.sentences, ["D"]);
        assert!(report.rejections.is_empty());
    }

    #[test]
    #[ignore = "requires explicit local ORT/model/two-window fixture; no downloads"]
    fn reusing_real_model_two_windows_matches_consuming_sessions() {
        #[derive(Deserialize)]
        struct Input {
            audio: PathBuf,
            sentences: Vec<String>,
            language: String,
        }
        #[derive(Deserialize)]
        struct Fixture {
            runtime: PathBuf,
            model: PathBuf,
            model_sha256: String,
            first: Input,
            second: Input,
        }
        let path = std::env::var_os("LINEWISE_CTC_REUSE_FIXTURE")
            .expect("set private two-window fixture JSON");
        let fixture: Fixture = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let config = OnnxCtcConfig {
            runtime_library: fixture.runtime,
            model_path: fixture.model,
            expected_model_sha256: fixture.model_sha256,
            intra_threads: 1,
        };
        let mut runtime = OnnxCtcRuntime::open(&config, &CtcCancellation::new()).unwrap();
        let identity = runtime.recipe_identity().unwrap();
        let runtime_hash = runtime.runtime_sha256().to_owned();
        for input in [&fixture.first, &fixture.second, &fixture.first] {
            let reused = runtime
                .align_segments_raw_evaluated_reusing(
                    &input.audio,
                    &input.sentences,
                    &input.language,
                    &CtcCancellation::new(),
                )
                .unwrap();
            let consumed = OnnxCtcRuntime::open(&config, &CtcCancellation::new())
                .unwrap()
                .align_segments_raw_evaluated(
                    &input.audio,
                    &input.sentences,
                    &input.language,
                    &CtcCancellation::new(),
                )
                .unwrap();
            assert_eq!(reused.strict.raw, consumed.strict.raw);
            assert_eq!(
                reused.strict.evidence_rejection,
                consumed.strict.evidence_rejection
            );
            assert_eq!(reused.evaluation_failure, consumed.evaluation_failure);
            assert_eq!(reused.complete_evaluation, consumed.complete_evaluation);
            let detailed = runtime
                .align_segments_raw_detailed_reusing(
                    &input.audio,
                    &input.sentences,
                    &input.language,
                    &CtcCancellation::new(),
                )
                .unwrap();
            assert_eq!(detailed.raw, reused.strict.raw);
            assert_eq!(runtime.recipe_identity().unwrap(), identity);
            assert_eq!(runtime.runtime_sha256(), runtime_hash);
        }
        let cancelled = CtcCancellation::new();
        cancelled.cancel().unwrap();
        assert!(matches!(
            runtime.align_segments_raw_evaluated_reusing(
                &fixture.first.audio,
                &fixture.first.sentences,
                &fixture.first.language,
                &cancelled
            ),
            Err(OnnxCtcError::Cancelled)
        ));
        let after = runtime
            .align_segments_raw_evaluated_reusing(
                &fixture.first.audio,
                &fixture.first.sentences,
                &fixture.first.language,
                &CtcCancellation::new(),
            )
            .unwrap();
        assert_eq!(
            after.complete_evaluation.unwrap().binding.sentences,
            fixture.first.sentences
        );
    }

    #[test]
    fn evaluated_two_window_run_keeps_later_words_without_duplicate_inference_or_changed_strict_raw(
    ) {
        let audio = OwnedAudio::new(21 * 16000);
        let strict = run(&audio, false, 0.2, Fault::None);
        let evaluated = run(&audio, true, 0.2, Fault::None);
        assert_eq!(strict.inferences, 2);
        assert_eq!(evaluated.inferences, 2);
        assert_eq!(strict.captures, evaluated.captures);
        assert_eq!(strict.first, evaluated.first);
        let legacy = alignment_attempt(strict.result, strict.first).unwrap();
        let attempt =
            evaluated_attempt(evaluated.result, evaluated.first, evaluated.evaluation).unwrap();
        assert_eq!(
            legacy.raw,
            br#"{"status":"failed","subtitle":null,"reason":"ctc_evidence_below_threshold"}"#
        );
        assert_eq!(attempt.strict.raw, legacy.raw);
        let report = attempt.complete_evaluation.unwrap();
        report.validate().unwrap();
        assert_eq!(report.words.len(), 2);
        assert_eq!(report.words[1].original, "B");
        assert_eq!(report.rejections.len(), 1);
        assert_eq!(report.binding.pcm.sha256, hash_file(&audio.path).unwrap());
        assert_eq!(report.binding.pcm.emission_frames, 1049);
        assert!(attempt.evaluation_failure.is_none());
        let decoded: CompleteAlignmentEvaluation =
            serde_json::from_slice(&serde_json::to_vec(&report).unwrap()).unwrap();
        decoded.validate().unwrap();
        assert_eq!(decoded.binding, report.binding);
        assert_eq!(decoded.words, report.words);
        assert_eq!(decoded.rejections, report.rejections);
        assert_eq!(decoded.sections.len(), report.sections.len());
        for (decoded, original) in decoded.sections.iter().zip(&report.sections) {
            assert_eq!(
                (
                    decoded.word_start,
                    decoded.word_end,
                    decoded.frame_start,
                    decoded.frame_end
                ),
                (
                    original.word_start,
                    original.word_end,
                    original.frame_start,
                    original.frame_end
                )
            );
            // JSON parsing may round the diagnostic f64 path sum by one ULP.
            assert!(
                (decoded.path_log_probability - original.path_log_probability).abs()
                    <= f64::EPSILON * original.path_log_probability.abs().max(1.0)
            );
        }
    }
    #[test]
    fn evaluated_normal_success_and_capture_are_byte_identical_to_strict() {
        let audio = OwnedAudio::new(21 * 16000);
        let strict = run(&audio, false, 0.95, Fault::None);
        let evaluated = run(&audio, true, 0.95, Fault::None);
        assert_eq!(strict.captures, evaluated.captures);
        let legacy = alignment_attempt(strict.result, strict.first).unwrap();
        let attempt =
            evaluated_attempt(evaluated.result, evaluated.first, evaluated.evaluation).unwrap();
        assert_eq!(legacy.raw, attempt.strict.raw);
        assert!(attempt.complete_evaluation.unwrap().rejections.is_empty());
        assert!(attempt.evaluation_failure.is_none());
        crate::alignment::parse_alignment_response(&attempt.strict.raw, &[" A, B!".into()], "en")
            .unwrap();
    }
    #[test]
    fn invalid_inference_returns_no_partial_candidate_and_keeps_legacy_failure() {
        let audio = OwnedAudio::new(21 * 16000);
        let strict = run(&audio, false, 0.2, Fault::InvalidEmissions);
        let evaluated = run(&audio, true, 0.2, Fault::InvalidEmissions);
        assert_eq!(strict.inferences, 1);
        assert_eq!(evaluated.inferences, 1);
        let legacy = alignment_attempt(strict.result, strict.first).unwrap();
        let attempt =
            evaluated_attempt(evaluated.result, evaluated.first, evaluated.evaluation).unwrap();
        assert_eq!(legacy.raw, attempt.strict.raw);
        assert!(attempt.complete_evaluation.is_none());
        assert_eq!(
            attempt.evaluation_failure.as_deref(),
            Some("ctc_invalid_log_probabilities")
        );
    }
    #[test]
    fn changing_source_bytes_discards_report_without_replacing_first_strict_rejection() {
        let audio = OwnedAudio::new(21 * 16000);
        let evaluated = run(&audio, true, 0.2, Fault::MutatedSource);
        let attempt =
            evaluated_attempt(evaluated.result, evaluated.first, evaluated.evaluation).unwrap();
        assert!(attempt.complete_evaluation.is_none());
        assert_eq!(
            attempt.evaluation_failure.as_deref(),
            Some("ctc_onnx_evaluation_pcm_changed")
        );
        assert_eq!(
            attempt.strict.raw,
            br#"{"status":"failed","subtitle":null,"reason":"ctc_evidence_below_threshold"}"#
        );
    }
    #[test]
    fn cancellation_and_later_hard_failure_cannot_become_a_confirmable_candidate() {
        let audio = OwnedAudio::new(21 * 16000);
        let original = run(&audio, false, 0.2, Fault::None);
        let failure = original.first.unwrap();
        let attempt = evaluated_attempt(
            Err(OnnxCtcError::Invalid("controlled_later_failure")),
            Some(failure),
            EvaluationRun::new(artifacts()),
        )
        .unwrap();
        assert!(attempt.complete_evaluation.is_none());
        assert_eq!(
            attempt.evaluation_failure.as_deref(),
            Some("controlled_later_failure")
        );
        assert_eq!(attempt.strict.evidence_rejection, Some(failure));
        assert_eq!(
            attempt.strict.raw,
            alignment_attempt(original.result, Some(failure))
                .unwrap()
                .raw
        );
        assert!(matches!(
            evaluated_attempt(
                Err(OnnxCtcError::Cancelled),
                Some(failure),
                EvaluationRun::new(artifacts())
            ),
            Err(OnnxCtcError::Cancelled)
        ));
        let cancel = CtcCancellation::new();
        cancel.cancel().unwrap();
        let mut evaluation = EvaluationRun::new(artifacts());
        let result = align_with_inference(
            Path::new("must-not-open.wav"),
            &["A".into()],
            "en",
            &cancel,
            &labels(),
            &mut |_, _| panic!("Cancelled alignment must not infer"),
            AlignmentCallbacks {
                observe: &mut |_| {},
                capture: &mut |_, _, _| Ok(()),
                evaluation: Some(&mut evaluation),
            },
        );
        assert!(matches!(result, Err(OnnxCtcError::Cancelled)));
        assert!(evaluation.report.is_none());
    }
    #[test]
    fn unsupported_and_hard_error_serialization_keep_existing_alignment_response_schema() {
        for (error, status, reason) in [
            (
                ctc::CtcError::CharactersNotInModel,
                "unsupported",
                "characters_not_in_installed_model",
            ),
            (ctc::CtcError::NoPath, "failed", "ctc_path_unavailable"),
        ] {
            let attempt = alignment_attempt(Err(error.into()), None).unwrap();
            assert_eq!(
                attempt.raw,
                format!("{{\"status\":\"{status}\",\"subtitle\":null,\"reason\":\"{reason}\"}}")
                    .as_bytes()
            );
            let response: AlignmentResponse = serde_json::from_slice(&attempt.raw).unwrap();
            assert!(response.subtitle.is_none());
            assert!(response.acoustic_boundaries.is_none());
        }
    }
}
