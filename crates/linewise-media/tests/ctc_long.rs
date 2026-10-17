use linewise_media::{
    alignment::{parse_alignment_response, AlignmentStatus, CtcAlignmentRuntime},
    process::ProcessControl,
};
use std::path::PathBuf;

#[test]
#[ignore = "requires installed TorchAudio, local CTC weights and explicitly generated >120s speech fixture"]
fn actual_ctc_long_audio_uses_acoustic_anchors_and_preserves_every_original_slice() {
    let source =
        PathBuf::from(std::env::var_os("LINEWISE_CTC_LONG_FIXTURE").expect("set long PCM fixture"));
    let repeats: usize = std::env::var("LINEWISE_CTC_LONG_REPEATS")
        .expect("set repetition count")
        .parse()
        .unwrap();
    let body = " Hello. This is a local audio test. We keep every word on the same timeline.";
    let sentences = (0..repeats).map(|_| body.to_string()).collect::<Vec<_>>();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/ctc-long-proof")
        .join(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .to_string(),
        );
    let runtime = CtcAlignmentRuntime {
        python_executable: std::env::var_os("LINEWISE_CTC_PYTHON")
            .expect("set Python")
            .into(),
        model_path: std::env::var_os("LINEWISE_CTC_MODEL")
            .expect("set local model")
            .into(),
        job_root: root.clone(),
    };
    let raw = runtime
        .align_segments_raw(&source, &sentences, "en", &ProcessControl::default())
        .unwrap();
    std::fs::write(root.join("raw-response.json"), &raw).unwrap();
    let response = parse_alignment_response(&raw, &sentences, "en").unwrap();
    assert_eq!(
        response.status,
        AlignmentStatus::Aligned,
        "{}",
        String::from_utf8_lossy(&raw)
    );
    let subtitle = response.subtitle.unwrap();
    assert_eq!(
        subtitle
            .cues
            .iter()
            .map(|c| c.text.as_str())
            .collect::<String>(),
        sentences.concat()
    );
    assert_eq!(
        subtitle.cues.iter().map(|c| c.words.len()).sum::<usize>(),
        15 * repeats
    );
    assert!(subtitle.cues.last().unwrap().end_ms > 120_000);
    println!(
        "actual long CTC: {} original slices, {} real words, {}ms final evidence",
        repeats,
        15 * repeats,
        subtitle.cues.last().unwrap().end_ms
    );
}
