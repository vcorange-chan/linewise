//! No ORT load, model inference, SDK or external fixture required by these tests.
#![cfg(feature = "ctc-onnx")]
use linewise_media::{
    ctc,
    ctc_onnx::{self, CtcCancellation, OnnxCtcConfig, OnnxCtcError},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn var(mut value: u64) -> Vec<u8> {
    let mut data = Vec::new();
    loop {
        let next = (value & 127) as u8;
        value >>= 7;
        data.push(next | if value != 0 { 128 } else { 0 });
        if value == 0 {
            return data;
        }
    }
}
fn scalar(field: u64, value: u64) -> Vec<u8> {
    [var(field << 3), var(value)].concat()
}
fn blob(field: u64, value: &[u8]) -> Vec<u8> {
    [var(field << 3 | 2), var(value.len() as u64), value.to_vec()].concat()
}
fn descriptor(name: &str, dims: &[Option<u64>]) -> Vec<u8> {
    descriptor_typed(name, dims, 1)
}
fn descriptor_typed(name: &str, dims: &[Option<u64>], element_type: u64) -> Vec<u8> {
    let shape = dims
        .iter()
        .flat_map(|dim| {
            blob(
                1,
                &match dim {
                    Some(n) => scalar(1, *n),
                    None => blob(2, b"dynamic"),
                },
            )
        })
        .collect::<Vec<_>>();
    [
        blob(1, name.as_bytes()),
        blob(
            2,
            &blob(1, &[scalar(1, element_type), blob(2, &shape)].concat()),
        ),
    ]
    .concat()
}
fn recipe() -> Value {
    json!({"format":"linewise-ctc-onnx-ls960-v1","original_checkpoint_sha256":"a".repeat(64),"language":"en","sample_rate":16000,"stride_samples":320,"receptive_samples":400,"labels":["-","|","A","B","C","D","E","F","G","H","I","J","K","L","M","N","O","P","Q","R","S","T","U","V","W","X","Y","Z","'"],"blank_index":0,"projection_axes":[0,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31],"output":"unnormalized_float32_logits","opset_version":17,"quantized":false,"external_data":false,"alignment_algorithm_sha256":"c".repeat(64),"min_word_confidence":0.5,"input_pcm_sha256":"b".repeat(64)})
}
fn metadata(recipe: &Value) -> Vec<u8> {
    let raw = serde_json::to_vec(recipe).unwrap();
    [
        blob(
            14,
            &[blob(1, b"linewise_ctc_recipe_json"), blob(2, &raw)].concat(),
        ),
        blob(
            14,
            &[
                blob(1, b"linewise_ctc_recipe_sha256"),
                blob(2, hash(&raw).as_bytes()),
            ]
            .concat(),
        ),
    ]
    .concat()
}
fn graph(extra: &[u8], output: &[Option<u64>]) -> Vec<u8> {
    [
        blob(11, &descriptor("waveform", &[Some(1), None])),
        blob(12, &descriptor("logits", output)),
        extra.to_vec(),
    ]
    .concat()
}
fn model(recipe: &Value, graph_extra: &[u8]) -> Vec<u8> {
    [
        scalar(1, 10),
        blob(8, &scalar(2, 17)),
        metadata(recipe),
        blob(7, &graph(graph_extra, &[Some(1), None, Some(29)])),
    ]
    .concat()
}
fn silero(sr_type: u64, graph_extra: &[u8]) -> Vec<u8> {
    let graph = [
        blob(11, &descriptor("input", &[None, None])),
        blob(11, &descriptor("state", &[Some(2), None, Some(128)])),
        blob(11, &descriptor_typed("sr", &[], sr_type)),
        blob(12, &descriptor("output", &[None, Some(1)])),
        blob(12, &descriptor("stateN", &[Some(2), None, Some(128)])),
        graph_extra.to_vec(),
    ]
    .concat();
    [scalar(1, 10), blob(8, &scalar(2, 16)), blob(7, &graph)].concat()
}
#[test]
fn silero_import_checks_shared_container_without_loading_runtime() {
    let bytes = silero(7, &[]);
    let fixture = Owned::new(&bytes);
    let inspected = ctc_onnx::inspect_silero_model(&fixture.path, Some(&hash(&bytes))).unwrap();
    assert_eq!(inspected.format, "silero-onnx-16k-recurrent-v1");
    assert_eq!(inspected.model_bytes, bytes.len() as u64);
    assert_eq!(inspected.model_sha256, hash(&bytes));
    assert!(ctc_onnx::inspect_silero_model(&fixture.path, Some(&"0".repeat(64))).is_err());
    assert!(ctc_onnx::inspect_silero_model(&Owned::new(&silero(1, &[])).path, None).is_err());
    let external = blob(5, &blob(13, &blob(1, b"external")));
    assert!(ctc_onnx::inspect_silero_model(&Owned::new(&silero(7, &external)).path, None).is_err());
}
// Each item is the exact protobuf content of one Dimension, including an empty
// message for anonymous unknown axes. These fixtures never initialize ORT.
fn descriptor_dimension_fields(name: &str, dims: &[Vec<u8>], element_type: u64) -> Vec<u8> {
    let shape = dims.iter().flat_map(|dim| blob(1, dim)).collect::<Vec<_>>();
    [
        blob(1, name.as_bytes()),
        blob(
            2,
            &blob(1, &[scalar(1, element_type), blob(2, &shape)].concat()),
        ),
    ]
    .concat()
}
fn silero_with_dimension_fields(
    input: &[Vec<u8>],
    state_output: &[Vec<u8>],
    input_type: u64,
) -> Vec<u8> {
    let graph = [
        blob(11, &descriptor_dimension_fields("input", input, input_type)),
        blob(11, &descriptor("state", &[Some(2), None, Some(128)])),
        blob(11, &descriptor_typed("sr", &[], 7)),
        blob(12, &descriptor("output", &[None, Some(1)])),
        blob(12, &descriptor_dimension_fields("stateN", state_output, 1)),
    ]
    .concat();
    [scalar(1, 8), blob(8, &scalar(2, 16)), blob(7, &graph)].concat()
}
#[test]
fn anonymous_unknown_dimensions_are_accepted_in_supported_ctc_axes() {
    // An axis may also have only optional denotation, without a value/symbol.
    let bytes = [
        scalar(1, 10),
        blob(8, &scalar(2, 17)),
        metadata(&recipe()),
        blob(
            7,
            &[
                blob(
                    11,
                    &descriptor_dimension_fields("waveform", &[scalar(1, 1), vec![]], 1),
                ),
                blob(
                    12,
                    &descriptor_dimension_fields(
                        "logits",
                        &[vec![], blob(3, b"TIME"), scalar(1, 29)],
                        1,
                    ),
                ),
            ]
            .concat(),
        ),
    ]
    .concat();
    let file = Owned::new(&bytes);
    let inspected = ctc_onnx::inspect_model(&file.path, Some(&hash(&bytes))).unwrap();
    assert_eq!(inspected.input.dimensions, [Some(1), None]);
    assert_eq!(inspected.output.dimensions, [None, None, Some(29)]);
    assert_eq!(inspected.recipe.min_word_confidence, 0.5);
    assert_eq!(inspected.model_sha256, hash(&bytes));
}
#[test]
fn silero_accepts_the_official_anonymous_axis_layout_without_loading_runtime() {
    // The official graph has two anonymous input axes and three anonymous
    // stateN axes, rather than symbolic dim_param strings.
    let bytes = silero_with_dimension_fields(&[vec![], vec![]], &[vec![], vec![], vec![]], 1);
    let file = Owned::new(&bytes);
    let inspected = ctc_onnx::inspect_silero_model(&file.path, Some(&hash(&bytes))).unwrap();
    assert_eq!(inspected.format, "silero-onnx-16k-recurrent-v1");
    assert_eq!(inspected.model_sha256, hash(&bytes));
    assert_eq!(inspected.model_bytes, bytes.len() as u64);
}
#[test]
fn anonymous_axes_do_not_relax_explicit_dimensions_oneof_or_io_contracts() {
    for dimension in [
        scalar(1, 0),
        scalar(1, u64::MAX), // protobuf int64 -1
        [scalar(1, 1), scalar(1, 1)].concat(),
        [blob(2, b"N"), blob(2, b"N")].concat(),
        [scalar(1, 1), blob(2, b"N")].concat(),
        [blob(2, b"N"), scalar(1, 1)].concat(),
        blob(2, b""),
        blob(1, b"not a varint"),
        scalar(4, 1),
    ] {
        let bytes =
            silero_with_dimension_fields(&[dimension, vec![]], &[vec![], vec![], vec![]], 1);
        let error = ctc_onnx::inspect_silero_model(&Owned::new(&bytes).path, None).unwrap_err();
        assert_eq!(error.code(), "ctc_onnx_invalid_dimension");
    }
    for (input, state, element_type, expected) in [
        (vec![vec![]], vec![vec![]; 3], 1, "silero_incompatible_io"),
        (
            vec![vec![]; 2],
            vec![vec![]; 2],
            1,
            "silero_incompatible_io",
        ),
        (
            vec![vec![]; 2],
            vec![vec![]; 3],
            7,
            "silero_incompatible_io",
        ),
        (
            vec![vec![]; 9],
            vec![vec![]; 3],
            1,
            "ctc_onnx_invalid_tensor_shape",
        ),
        (
            vec![scalar(1, 2), vec![]],
            vec![vec![]; 3],
            1,
            "silero_incompatible_io",
        ),
    ] {
        let bytes = silero_with_dimension_fields(&input, &state, element_type);
        let error = ctc_onnx::inspect_silero_model(&Owned::new(&bytes).path, None).unwrap_err();
        assert_eq!(error.code(), expected);
    }
}
#[test]
#[ignore = "requires an explicitly supplied real local Silero file; metadata inspection only"]
fn explicit_local_silero_metadata_inspection_without_loading_runtime() {
    let path = PathBuf::from(
        std::env::var_os("LINEWISE_TEST_SILERO_MODEL").expect("set LINEWISE_TEST_SILERO_MODEL"),
    );
    let expected_hash =
        std::env::var("LINEWISE_TEST_SILERO_SHA256").expect("set LINEWISE_TEST_SILERO_SHA256");
    let expected_bytes = std::env::var("LINEWISE_TEST_SILERO_BYTES")
        .expect("set LINEWISE_TEST_SILERO_BYTES")
        .parse::<u64>()
        .unwrap();
    let inspected = ctc_onnx::inspect_silero_model(&path, Some(&expected_hash)).unwrap();
    assert_eq!(inspected.format, "silero-onnx-16k-recurrent-v1");
    assert_eq!(inspected.model_sha256, expected_hash);
    assert_eq!(inspected.model_bytes, expected_bytes);
    println!(
        "metadata inspection only: {} {} {}",
        inspected.format, inspected.model_bytes, inspected.model_sha256
    );
}
struct Owned {
    path: PathBuf,
}
impl Owned {
    fn new(data: &[u8]) -> Self {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ctc-onnx-controls");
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
        let path = directory.join("fixture.onnx");
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap()
            .write_all(data)
            .unwrap();
        Self { path }
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(self.path.parent().unwrap());
    }
}
fn rejected(data: &[u8]) -> String {
    ctc_onnx::inspect_model(&Owned::new(data).path, None)
        .unwrap_err()
        .code()
        .into()
}

#[test]
fn inspect_preserves_bound_axes_and_audit_pcm_without_loading_runtime() {
    let bytes = model(&recipe(), &blob(5, &blob(9, b"opaque weights")));
    let file = Owned::new(&bytes);
    let inspected = ctc_onnx::inspect_model(&file.path, Some(&hash(&bytes))).unwrap();
    assert_eq!(inspected.model_sha256, hash(&bytes));
    assert_eq!(inspected.model_bytes, bytes.len() as u64);
    assert_eq!(inspected.input.dimensions, [Some(1), None]);
    assert_eq!(inspected.output.dimensions, [Some(1), None, Some(29)]);
    assert_eq!(inspected.recipe.labels[2], "A");
    assert_eq!(inspected.recipe.input_pcm_sha256, Some("b".repeat(64)));
    assert!(inspected.external_tensor_data_rejected);
    assert_eq!(
        ctc_onnx::inspect_model(&file.path, Some(&"f".repeat(64)))
            .unwrap_err()
            .code(),
        "ctc_onnx_model_hash_mismatch"
    );
}
#[test]
fn exported_symbolic_output_batch_is_accepted_but_fixed_two_is_rejected() {
    let container = |batch| {
        [
            scalar(1, 10),
            blob(8, &scalar(2, 17)),
            metadata(&recipe()),
            blob(7, &graph(&[], &[batch, None, Some(29)])),
        ]
        .concat()
    };
    let bytes = container(None);
    let file = Owned::new(&bytes);
    let inspected = ctc_onnx::inspect_model(&file.path, Some(&hash(&bytes))).unwrap();
    assert_eq!(inspected.output.dimensions, [None, None, Some(29)]);
    assert_eq!(inspected.recipe.min_word_confidence, 0.5);
    assert_eq!(rejected(&container(Some(2))), "ctc_onnx_incompatible_io");
}
#[test]
fn external_tensor_locations_are_rejected_in_initializers_attributes_graphs_and_sparse_values() {
    let external = blob(
        13,
        &[blob(1, b"location"), blob(2, b"../outside.bin")].concat(),
    );
    let variants = [
        blob(5, &external),
        blob(5, &scalar(14, 1)),
        blob(1, &blob(5, &blob(5, &external))),
        blob(1, &blob(5, &blob(6, &blob(5, &external)))),
        blob(15, &blob(1, &external)),
        blob(1, &blob(5, &blob(22, &blob(2, &external)))),
    ];
    for extra in variants {
        assert_eq!(
            rejected(&model(&recipe(), &extra)),
            "ctc_onnx_external_tensor_data_forbidden"
        );
    }
    for field in [20, 25] {
        assert_eq!(
            rejected(&[model(&recipe(), &[]), blob(field, &[])].concat()),
            "ctc_onnx_training_or_functions_unsupported"
        );
    }
}
#[test]
fn opaque_tensor_payload_is_not_misparsed_as_external_reference() {
    let fake_tag = blob(13, b"not a protobuf reference inside raw_data");
    let file = Owned::new(&model(&recipe(), &blob(5, &blob(9, &fake_tag))));
    assert!(ctc_onnx::inspect_model(&file.path, None).is_ok());
}
#[test]
fn malformed_protobuf_depth_shape_and_recipe_are_not_trusted() {
    assert_eq!(rejected(&[0]), "ctc_onnx_invalid_protobuf_tag");
    assert_eq!(rejected(&[0x3a, 0x7f]), "ctc_onnx_truncated_protobuf");
    let mut deep = Vec::new();
    for _ in 0..12 {
        deep = blob(1, &blob(5, &blob(6, &deep)));
    }
    assert_eq!(
        rejected(&model(&recipe(), &deep)),
        "ctc_onnx_protobuf_depth_exceeded"
    );
    let bad_shape = [
        scalar(1, 10),
        blob(8, &scalar(2, 17)),
        metadata(&recipe()),
        blob(7, &graph(&[], &[Some(1), None, Some(32)])),
    ]
    .concat();
    assert_eq!(rejected(&bad_shape), "ctc_onnx_incompatible_io");
    for (field, value) in [
        ("sample_rate", json!(48000)),
        ("quantized", json!(true)),
        ("external_data", json!(true)),
        ("blank_index", json!(1)),
        ("min_word_confidence", json!(0.49)),
        ("projection_axes", json!((0..29).collect::<Vec<_>>())),
        ("input_pcm_sha256", json!("not a sha")),
    ] {
        let mut data = recipe();
        data[field] = value;
        assert_eq!(
            rejected(&model(&data, &[])),
            "incompatible_ctc_model_recipe"
        );
    }
    let mut duplicate = recipe();
    duplicate["labels"][28] = json!("A");
    assert_eq!(
        rejected(&model(&duplicate, &[])),
        "incompatible_ctc_model_vocabulary"
    );
}
#[test]
fn streaming_inspection_skip_handles_large_payload_without_a_model_session() {
    // Real file content with a large skipped tensor raw_data; metadata/hash still
    // validated. This is a protobuf IO fixture, not a runnable/quality model.
    let bytes = model(&recipe(), &blob(5, &blob(9, &vec![0xa5; 4 * 1024 * 1024])));
    let file = Owned::new(&bytes);
    let result = ctc_onnx::inspect_model(&file.path, None).unwrap();
    assert_eq!(result.model_sha256, hash(&bytes));
}
#[test]
fn log_softmax_is_shift_stable_and_rejects_invalid_logits() {
    let row = (0..29).map(|i| i as f32 - 14.0).collect::<Vec<_>>();
    let shifted = row.iter().map(|x| x + 100_000.0).collect::<Vec<_>>();
    let a = ctc_onnx::logits_to_log_probabilities(&row).unwrap();
    let b = ctc_onnx::logits_to_log_probabilities(&shifted).unwrap();
    assert_eq!(a, b);
    assert!((a.iter().map(|v| v.exp()).sum::<f32>() - 1.0).abs() < 0.00001);
    for invalid in [
        Vec::new(),
        vec![0.; 28],
        vec![f32::NAN; 29],
        vec![f32::INFINITY; 29],
        vec![f32::NEG_INFINITY; 29],
    ] {
        assert!(ctc_onnx::logits_to_log_probabilities(&invalid).is_err());
    }
    let identical = ctc_onnx::logits_to_log_probabilities(&[f32::MAX; 29]).unwrap();
    assert!(identical.iter().all(|x| x.is_finite()));
}
#[test]
fn twenty_second_grid_retains_context_and_does_not_pad_terminal_audio() {
    let windows = ctc_onnx::emission_windows(95 * 16000).unwrap();
    assert_eq!(windows.len(), 5);
    assert_eq!(
        (windows[0].read_start, windows[0].read_end),
        (0, 21 * 16000)
    );
    assert_eq!(
        (windows[1].read_start, windows[1].read_end),
        (19 * 16000, 41 * 16000)
    );
    assert_eq!(
        (windows[4].read_start, windows[4].read_end),
        (79 * 16000, 95 * 16000)
    );
    for pair in windows.windows(2) {
        assert_eq!(pair[0].core_end, pair[1].core_start);
    }
    assert!(ctc_onnx::emission_windows(399).is_err());
    assert!(ctc_onnx::emission_windows(14_400 * 16000 + 1).is_err());
}
#[test]
fn cancellation_can_precede_open_without_any_runtime_or_file_io() {
    let signal = CtcCancellation::new();
    let same = signal.clone();
    signal.cancel().unwrap();
    assert!(same.is_cancelled());
    let config = OnnxCtcConfig {
        runtime_library: PathBuf::from("does-not-exist/runtime.so"),
        model_path: PathBuf::from("does-not-exist/model.onnx"),
        expected_model_sha256: "invalid-before-io".into(),
        intra_threads: 0,
    };
    assert!(matches!(
        ctc_onnx::OnnxCtcRuntime::open(&config, &same),
        Err(OnnxCtcError::Cancelled)
    ));
    assert!(!CtcCancellation::new().is_cancelled());
}
#[test]
fn new_decoder_identity_explicitly_keeps_true_max_path_at_legacy_tie_boundary() {
    assert!(
        ctc_onnx::decoder_identity().starts_with("linewise-ctc-viterbi-f64-stay-advance-skip-v1:")
    );
    let labels = recipe()["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    let vocab =
        ctc::Vocabulary::english(&labels.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
    let a = vocab.token('A').unwrap();
    let b = vocab.token('B').unwrap();
    let mut values = vec![f32::NEG_INFINITY; 3 * 29];
    for (frame, probabilities) in [[0.5f32, 0.5, 0.0], [0.45, 0.45, 0.1], [0.5, 0.0, 0.5]]
        .into_iter()
        .enumerate()
    {
        for (token, p) in [0, a, b].into_iter().zip(probabilities) {
            values[frame * 29 + token] = p.ln();
        }
    }
    // A separator is an acoustic target token, so use original AB (one word):
    // true-max A,blank,B confidence .5 versus known legacy tie-path A,B,B .3667.
    let plan = ctc::TextPlan::english(&["AB"], &vocab).unwrap();
    let evidence = ctc::align_section(
        &plan,
        ctc::Section {
            word_start: 0,
            word_end: 1,
            frame_start: 0,
            frame_end: 3,
        },
        &ctc::Emissions::new(&values, &vocab, 0).unwrap(),
    )
    .unwrap();
    assert_eq!(evidence.words[0].confidence, 0.5);
    assert_eq!(
        (evidence.words[0].start_frame, evidence.words[0].end_frame),
        (0, 3)
    );
}

#[test]
fn pure_identity_requires_artifact_hashes_and_changes_with_actual_runtime() {
    let file = Owned::new(&model(&recipe(), &[]));
    let model = ctc_onnx::inspect_model(&file.path, None).unwrap();
    let a = ctc_onnx::alignment_identity(&model, &"a".repeat(64)).unwrap();
    let b = ctc_onnx::alignment_identity(&model, &"b".repeat(64)).unwrap();
    assert_ne!(a, b);
    assert_eq!(a.len(), 64);
    assert_eq!(
        a,
        ctc_onnx::alignment_identity(&model, &"A".repeat(64)).unwrap()
    );
    assert!(ctc_onnx::alignment_identity(&model, "not a digest").is_err());
}
