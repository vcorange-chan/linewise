//! Developer-only natural-input diagnosis. Never used by the client entrypoint.
//! Saves emissions once so decoder comparisons need no second model invocation.
#[cfg(feature = "ctc-onnx")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use linewise_media::{
        checksum::file_sha256,
        ctc_onnx::{CtcCancellation, OnnxCtcConfig, OnnxCtcRuntime},
        process::ProcessControl,
    };
    use std::{fs::OpenOptions, io::Write, path::PathBuf};
    let arguments: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if arguments.len() != 5 {
        return Err("Usage: ctc_diagnose <ORT.dll> <model.onnx> <audio.wav> <sentences.json> <new-output-dir>".into());
    }
    let [runtime, model, audio, text, output] = arguments.as_slice() else {
        unreachable!()
    };
    // New output directory protects both old evidence and previous model runs.
    std::fs::create_dir(output)?;
    let sentences: Vec<String> = serde_json::from_reader(std::fs::File::open(text)?)?;
    let control = ProcessControl::default();
    let model_hash = file_sha256(model, &control)?;
    let input = serde_json::json!({
        "schema_version":1,
        "model_sha256":model_hash,
        "runtime_sha256":file_sha256(runtime, &control)?,
        "audio_sha256":file_sha256(audio, &control)?,
        "sentences_file_sha256":file_sha256(text, &control)?,
        "sentence_count":sentences.len(),
        "source": "explicit developer capture; no application or cloud service"
    });
    let write_json = |name: &str, value: &serde_json::Value| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output.join(name))?;
        serde_json::to_writer_pretty(&mut file, value)?;
        file.write_all(b"\n")?;
        file.sync_all()
    };
    write_json("inputs.json", &input)?;
    let cancel = CtcCancellation::default();
    let session = OnnxCtcRuntime::open(
        &OnnxCtcConfig {
            runtime_library: runtime.clone(),
            model_path: model.clone(),
            expected_model_sha256: model_hash,
            intra_threads: 1,
        },
        &cancel,
    )?;
    write_json(
        "model-recipe.json",
        &serde_json::to_value(&session.model().recipe)?,
    )?;
    let mut index = 0usize;
    let mut capture =
        |window: linewise_media::ctc_onnx::EmissionWindow, base: u64, values: &[f32]| {
            let name = format!("emissions-{index:03}.f32le");
            let destination = output.join(&name);
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&destination)?;
            for value in values {
                file.write_all(&value.to_le_bytes())?;
            }
            file.sync_all()?;
            write_json(
                &format!("emissions-{index:03}.json"),
                &serde_json::json!({
                    "schema_version":1,"global_frame_start":base,"frames":values.len()/29,
                    "classes":29,"encoding":"float32-little-endian-log-probabilities",
                    "core_start_sample":window.core_start,"core_end_sample":window.core_end,
                    "read_start_sample":window.read_start,"read_end_sample":window.read_end,
                    "sha256":file_sha256(&destination,&control).map_err(std::io::Error::other)?,
                    "file":name
                }),
            )?;
            index += 1;
            Ok(())
        };
    let attempt =
        session.align_segments_raw_captured(audio, &sentences, "en", &cancel, &mut capture)?;
    let mut raw = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output.join("response.json"))?;
    raw.write_all(&attempt.raw)?;
    raw.sync_all()?;
    let parsed: serde_json::Value = serde_json::from_slice(&attempt.raw)?;
    write_json(
        "diagnosis.json",
        &serde_json::json!({
            "schema_version":1,"status":parsed["status"],"reason":parsed["reason"],
            "evidence_rejection":attempt.evidence_rejection,
            "emission_windows_saved":index,
            "threshold_changed":false,
            "model_invocations_are_not_decoder_replays":true
        }),
    )?;
    println!("CTC diagnostic capture saved; inspect diagnosis.json for success or failure.");
    Ok(())
}

#[cfg(not(feature = "ctc-onnx"))]
fn main() {
    eprintln!("Build this developer example with --features ctc-onnx.");
    std::process::exit(2);
}
