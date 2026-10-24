//! Developer replay of one captured short CTC lattice; no model or network.
use linewise_media::ctc::{self, Emissions, GreedyWords, TextPlan, Vocabulary};
use std::{fs::OpenOptions, io::Write, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let (capture, text, output, evaluation_audio) = match args.as_slice() {
        [capture, text, output] => (capture, text, output, None),
        [capture, text, output, mode, audio]
            if mode.as_os_str() == std::ffi::OsStr::new("--full-evidence") =>
        {
            (capture, text, output, Some(audio))
        }
        _ => return Err("Usage: ctc_replay <capture-dir> <sentences.json> <new-output.json> [--full-evidence <audio.wav>]".into()),
    };
    let recipe: serde_json::Value =
        serde_json::from_reader(std::fs::File::open(capture.join("model-recipe.json"))?)?;
    let labels: Vec<&str> = recipe["labels"]
        .as_array()
        .ok_or("Missing labels")?
        .iter()
        .map(|v| v.as_str().ok_or("Invalid label"))
        .collect::<Result<_, _>>()?;
    let vocabulary = Vocabulary::english(&labels)?;
    let sentences: Vec<String> = serde_json::from_reader(std::fs::File::open(text)?)?;
    let plan = TextPlan::english(&sentences, &vocabulary)?;
    let mut files: Vec<_> = std::fs::read_dir(capture)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("emissions-") && n.ends_with(".json"))
        })
        .collect();
    files.sort();
    let mut values = Vec::new();
    let control = linewise_media::process::ProcessControl::default();
    for metadata_path in files {
        let metadata: serde_json::Value =
            serde_json::from_reader(std::fs::File::open(metadata_path)?)?;
        if metadata["global_frame_start"].as_u64() != Some(values.len() as u64 / 29)
            || metadata["classes"].as_u64() != Some(29)
        {
            return Err("Non-contiguous capture or wrong class count".into());
        }
        let name = metadata["file"]
            .as_str()
            .ok_or("Missing capture filename")?;
        if !name.starts_with("emissions-")
            || !name.ends_with(".f32le")
            || name.contains(['/', '\\', ':'])
        {
            return Err("Invalid capture filename".into());
        }
        let path = capture.join(name);
        if metadata["sha256"].as_str()
            != Some(linewise_media::checksum::file_sha256(&path, &control)?.as_str())
        {
            return Err("Capture hash mismatch".into());
        }
        let bytes = std::fs::read(path)?;
        if bytes.len() % (4 * 29) != 0
            || metadata["frames"].as_u64() != Some(bytes.len() as u64 / (4 * 29))
        {
            return Err("Capture shape mismatch".into());
        }
        if values.len() + bytes.len() / 4 > ctc::MAX_SECTION_FRAMES * 29 {
            return Err("This diagnostic is limited to one short section; use production streaming for long input".into());
        }
        values.extend(
            bytes
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap())),
        );
    }
    let emissions = Emissions::new(&values, &vocabulary, 0)?;
    let mut greedy = GreedyWords::new(&vocabulary);
    greedy.push(&emissions)?;
    let greedy = greedy.finish();
    let sections = ctc::plan_sections(&plan, &[], emissions.frames() as u64)?;
    let mut rejection = None;
    let mut full_evidence = None;
    let result = if let Some(audio) = evaluation_audio {
        // Explicit developer evidence only. Bind the complete path to the same
        // actual PCM/text/capture; never accept a substituted transcript or WAV.
        let inputs_path = capture.join("inputs.json");
        let inputs: serde_json::Value =
            serde_json::from_reader(std::fs::File::open(&inputs_path)?)?;
        let audio_hash = linewise_media::checksum::file_sha256(audio, &control)?;
        let text_hash = linewise_media::checksum::file_sha256(text, &control)?;
        if inputs["schema_version"] != 1
            || inputs["audio_sha256"].as_str() != Some(audio_hash.as_str())
            || inputs["sentences_file_sha256"].as_str() != Some(text_hash.as_str())
            || recipe["min_word_confidence"].as_f64() != Some(ctc::MIN_WORD_CONFIDENCE)
        {
            return Err(
                "Complete evaluation requires the original captured PCM, text and policy".into(),
            );
        }
        let duration = linewise_media::wav::inspect(audio)?.duration_ms();
        let evaluation = ctc::evaluate_section(&plan, sections[0], &emissions).and_then(|value| {
            if value
                .evidence
                .words
                .iter()
                .any(|word| word.end_ms > duration)
            {
                Err(ctc::CtcError::EvidenceExceedsAudio)
            } else {
                Ok(value)
            }
        });
        match evaluation {
            Ok(value) => {
                let words: Vec<_> = value.evidence.words.iter().map(|word| {
                    serde_json::json!({
                        "word_index":word.word_index,"sentence_index":word.sentence_index,
                        "original":word.original,"normalized":plan.words()[word.word_index].normalized,
                        "start_frame":word.start_frame,"end_frame":word.end_frame,
                        "start_ms":word.start_ms,"end_ms":word.end_ms,"confidence":word.confidence,
                        "meets_historical_word_gate":word.confidence >= ctc::MIN_WORD_CONFIDENCE
                    })
                }).collect();
                full_evidence = Some(serde_json::json!({
                    "recipe":"linewise-ctc-complete-evidence-v1","complete":true,
                    "word_source":"native Rust CTC over saved probabilities",
                    "audio_sha256":audio_hash,"audio_duration_ms":duration,
                    "source_text_sha256":text_hash,
                    "capture_inputs_sha256":linewise_media::checksum::file_sha256(&inputs_path,&control)?,
                    "capture_recipe_sha256":linewise_media::checksum::file_sha256(&capture.join("model-recipe.json"),&control)?,
                    "word_evidence":words,"rejections":value.rejections,
                    "production_accepted":false,"human_listening_performed":false,
                    "word_gate_is_not_sentence_acceptance":true
                }));
                if let Some(first) = value.rejections.first().copied() {
                    rejection = Some(first);
                    Err(ctc::CtcError::EvidenceBelowThreshold)
                } else {
                    Ok(value.evidence)
                }
            }
            Err(error) => {
                full_evidence = Some(serde_json::json!({
                    "recipe":"linewise-ctc-complete-evidence-v1","complete":false,
                    "hard_failure":error.code(),"word_evidence":[],"production_accepted":false
                }));
                Err(error)
            }
        }
    } else {
        ctc::align_section_observed(&plan, sections[0], &emissions, &mut |v| rejection = Some(v))
    };
    let (status, error, subtitle) = match result {
        Ok(evidence) => {
            match ctc::assemble_subtitle_observed(&plan, &[evidence], "en", u64::MAX, &mut |v| {
                rejection = Some(v)
            }) {
                Ok(subtitle) => ("aligned", None, Some(subtitle)),
                Err(error) => ("rejected", Some(error.code()), None),
            }
        }
        Err(error) => ("rejected", Some(error.code()), None),
    };
    let word = rejection
        .and_then(|r| plan.words().get(r.word_index))
        .map(|w| serde_json::json!({"original":w.original,"normalized":w.normalized}));
    let mut report = serde_json::json!({
        "schema_version":1,"status":status,"error":error,"evidence_rejection":rejection,
        "rejected_word":word,"frames":emissions.frames(),"target_words":plan.words().len(),
        "greedy_words":greedy.iter().map(|w|serde_json::json!({"text":w.normalized,"start_frame":w.start_frame,"end_frame":w.end_frame,"confidence":w.confidence})).collect::<Vec<_>>(),
        "subtitle":subtitle,"model_inference":false,"acceptance_threshold_changed":false,
        "scope":"Private developer replay may contain transcript; never a client runtime log"
    });
    if let Some(evidence) = full_evidence {
        report
            .as_object_mut()
            .unwrap()
            .insert("complete_evaluation".into(), evidence);
    }
    let mut destination = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?;
    serde_json::to_writer_pretty(&mut destination, &report)?;
    destination.write_all(b"\n")?;
    destination.sync_all()?;
    println!("CTC decoder replay saved; no model was loaded.");
    Ok(())
}
