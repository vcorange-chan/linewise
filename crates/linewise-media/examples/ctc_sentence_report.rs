//! Developer-only sentence summary over saved reference words; no model or network.
//! Candidates remain unaccepted. Never consumed by a client production entrypoint.
use linewise_core::offline_sentences::{english_sentence_spans, ENGLISH_OFFLINE_SENTENCE_RECIPE};
use linewise_media::{checksum::file_sha256, ctc, process::ProcessControl, wav};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize, Serialize)]
struct SavedWord {
    word_index: usize,
    sentence_index: usize,
    original: String,
    normalized: String,
    start_frame: u64,
    end_frame: u64,
    start_ms: u64,
    end_ms: u64,
    confidence: f64,
    accepted: bool,
}
#[derive(Deserialize)]
struct SavedReference {
    schema_version: u32,
    reference_sha256: String,
    frames: u64,
    target_words: usize,
    model_loaded: bool,
    neural_inference: bool,
    acceptance_threshold_changed: bool,
    word_evidence: Vec<SavedWord>,
}
fn read_json(path: &Path) -> Result<Value, Box<dyn std::error::Error>> {
    Ok(serde_json::from_reader(File::open(path)?)?)
}
fn sha(path: &Path) -> Result<String, Box<dyn std::error::Error>> {
    Ok(file_sha256(path, &ProcessControl::default())?)
}
fn word_issues(
    word: &SavedWord,
    previous_end: u64,
    frames: u64,
    duration: u64,
) -> Vec<&'static str> {
    let mut issues = Vec::new();
    if word.start_frame >= word.end_frame || word.end_frame > frames {
        issues.push("frame_range_invalid");
    }
    if word.start_ms >= word.end_ms || word.end_ms > duration {
        issues.push("audio_range_invalid");
    }
    if word.start_ms < previous_end {
        issues.push("word_ranges_overlap_or_reverse");
    }
    if !word.confidence.is_finite() || !(0.0..=1.0).contains(&word.confidence) {
        issues.push("confidence_not_finite_or_outside_unit_range");
    }
    if word.accepted
        != (word.start_ms < word.end_ms
            && (ctc::MIN_WORD_CONFIDENCE..=1.0).contains(&word.confidence))
    {
        issues.push("saved_reference_acceptance_inconsistent");
    }
    issues
}
fn summarize(
    source: &[String],
    saved: &SavedReference,
    vocabulary: &ctc::Vocabulary,
    duration: u64,
) -> Result<Value, Box<dyn std::error::Error>> {
    let original = ctc::TextPlan::english(source, vocabulary)?;
    let mut candidates = Vec::new();
    let mut ranges = Vec::new();
    for (source_index, text) in source.iter().enumerate() {
        for span in english_sentence_spans(text) {
            candidates.push(text[span.start..span.end].to_owned());
            ranges.push((source_index, span));
        }
    }
    let derived = ctc::TextPlan::english(&candidates, vocabulary)?;
    if saved.target_words != saved.word_evidence.len()
        || original.words().len() != saved.target_words
        || derived.words().len() != saved.target_words
    {
        return Err("Saved reference does not cover every source word".into());
    }
    let mut previous_end = 0;
    let mut issues = Vec::new();
    for (index, ((word, original), candidate)) in saved
        .word_evidence
        .iter()
        .zip(original.words())
        .zip(derived.words())
        .enumerate()
    {
        if word.word_index != index
            || word.sentence_index != original.sentence_index
            || word.original != original.original
            || word.normalized != original.normalized
            || candidate.original != original.original
            || candidate.normalized != original.normalized
        {
            return Err("Saved reference/source/derived word identity mismatch".into());
        }
        let found = word_issues(word, previous_end, saved.frames, duration);
        if !found.is_empty() {
            issues.push(json!({"word_index":index,"issues":found}));
        }
        previous_end = word.end_ms;
    }
    let mut sentences = Vec::new();
    let mut cut_points = Vec::new();
    let mut cursor = 0;
    for (sentence_index, (source_index, span)) in ranges.iter().enumerate() {
        let start = cursor;
        while derived
            .words()
            .get(cursor)
            .is_some_and(|w| w.sentence_index == sentence_index)
        {
            cursor += 1;
        }
        let words = &saved.word_evidence[start..cursor];
        let (first, last) = (
            words.first().ok_or("Empty candidate")?,
            words.last().unwrap(),
        );
        let low: Vec<_> = words
            .iter()
            .filter(|w| w.confidence < ctc::MIN_WORD_CONFIDENCE)
            .collect();
        let structural: Vec<_> = issues
            .iter()
            .filter(|item| {
                item["word_index"]
                    .as_u64()
                    .is_some_and(|v| v >= start as u64 && v < cursor as u64)
            })
            .collect();
        sentences.push(json!({
            "sentence_index":sentence_index,"source_sentence_index":source_index,
            "source_utf8_range":{"start":span.start,"end":span.end},"ending":span.ending,
            "text":candidates[sentence_index],"word_index_start":start,"word_index_end_exclusive":cursor,
            "word_count":words.len(),"first_word":first,"last_word":last,
            "candidate_range_ms":{"start":first.start_ms,"end":last.end_ms},
            "words":words,"low_words":low,"low_word_count":low.len(),
            "structural_issues":structural,
            "boundary_anchor_scores_meet_historical_gate":
                first.confidence >= ctc::MIN_WORD_CONFIDENCE && last.confidence >= ctc::MIN_WORD_CONFIDENCE,
            "every_word_score_meets_historical_gate":low.is_empty(),
            "human_listening_performed":false,"production_accepted":false
        }));
        if cursor < saved.word_evidence.len() {
            let next = &saved.word_evidence[cursor];
            cut_points.push(json!({
                "left_sentence_index":sentence_index,"right_sentence_index":sentence_index+1,
                "left_word":last,"right_word":next,
                "gap_ms":i128::from(next.start_ms)-i128::from(last.end_ms),
                "both_neighbor_scores_meet_historical_gate":
                    last.confidence >= ctc::MIN_WORD_CONFIDENCE && next.confidence >= ctc::MIN_WORD_CONFIDENCE,
                "actual_cut_selected":false,"human_listening_performed":false
            }));
        }
    }
    if cursor != saved.target_words {
        return Err("Derived sentence mapping left words uncovered".into());
    }
    Ok(json!({
        "source_text_bytes":source.iter().map(String::len).sum::<usize>(),
        "source_sentence_count":source.len(),"candidate_sentence_count":sentences.len(),
        "source_and_candidate_words_match_exactly":true,"full_word_count":saved.target_words,
        "low_word_count":saved.word_evidence.iter().filter(|w|w.confidence < ctc::MIN_WORD_CONFIDENCE).count(),
        "structural_issues":issues,"sentences":sentences,"cut_points":cut_points
    }))
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [capture, text, reference_path, audio, output] = args.as_slice() else {
        return Err("Usage: ctc_sentence_report <capture-dir> <sentences.json> <saved-reference.json> <audio.wav> <new-output.json>".into());
    };
    let inputs = read_json(&capture.join("inputs.json"))?;
    let recipe = read_json(&capture.join("model-recipe.json"))?;
    let diagnosis = read_json(&capture.join("diagnosis.json"))?;
    let saved: SavedReference = serde_json::from_reader(File::open(reference_path)?)?;
    let text_sha = sha(text)?;
    let audio_sha = sha(audio)?;
    if inputs["sentences_file_sha256"].as_str() != Some(text_sha.as_str())
        || inputs["audio_sha256"].as_str() != Some(audio_sha.as_str())
        || recipe["alignment_algorithm_sha256"].as_str() != Some(saved.reference_sha256.as_str())
        || recipe["min_word_confidence"].as_f64() != Some(ctc::MIN_WORD_CONFIDENCE)
        || diagnosis["status"] != "failed"
        || diagnosis["threshold_changed"] != false
        || saved.schema_version != 1
        || saved.model_loaded
        || saved.neural_inference
        || saved.acceptance_threshold_changed
    {
        return Err("Input identity, saved diagnostic, or reference policy mismatch".into());
    }
    let mut files: Vec<_> = std::fs::read_dir(capture)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    files.retain(|p| {
        p.file_name()
            .and_then(|v| v.to_str())
            .is_some_and(|v| v.starts_with("emissions-") && v.ends_with(".json"))
    });
    files.sort();
    let mut frames = 0u64;
    for metadata in files {
        let item = read_json(&metadata)?;
        let name = item["file"].as_str().ok_or("Missing emissions filename")?;
        if !name.starts_with("emissions-")
            || !name.ends_with(".f32le")
            || name.contains(['/', '\\', ':'])
        {
            return Err("Invalid emissions filename".into());
        }
        let path = capture.join(name);
        let count = item["frames"].as_u64().ok_or("Missing emissions frames")?;
        if item["global_frame_start"].as_u64() != Some(frames)
            || item["classes"].as_u64() != Some(29)
            || item["sha256"].as_str() != Some(sha(&path)?.as_str())
            || std::fs::metadata(path)?.len() != count.checked_mul(116).ok_or("Shape overflow")?
        {
            return Err("Saved emissions identity or continuity mismatch".into());
        }
        frames = frames.checked_add(count).ok_or("Frame count overflow")?;
    }
    if frames != saved.frames || frames == 0 || frames > ctc::MAX_SECTION_FRAMES as u64 {
        return Err(
            "Captured probability frame count mismatch or diagnostic scope exceeded".into(),
        );
    }
    let labels = recipe["labels"]
        .as_array()
        .ok_or("Missing labels")?
        .iter()
        .map(|v| v.as_str().ok_or("Invalid label"))
        .collect::<Result<Vec<_>, _>>()?;
    let vocabulary = ctc::Vocabulary::english(&labels)?;
    let source: Vec<String> = serde_json::from_reader(File::open(text)?)?;
    let duration = wav::inspect(audio)?.duration_ms();
    let summary = summarize(&source, &saved, &vocabulary, duration)?;
    let report = json!({
        "schema_version":1,"kind":"private_saved_ctc_sentence_evaluation",
        "sentence_recipe":ENGLISH_OFFLINE_SENTENCE_RECIPE,
        "word_source":"Previously saved TorchAudio reference word_evidence; not complete native Rust word evidence",
        "source_text_sha256":text_sha,"saved_reference_sha256":sha(reference_path)?,
        "audio_sha256":audio_sha,"audio_duration_ms":duration,"capture_inputs":inputs,
        "capture_recipe_sha256":sha(&capture.join("model-recipe.json"))?,
        "captured_probabilities_verified":true,"frames":frames,
        "strict_native_diagnosis_preserved":diagnosis,
        "historical_minimum_word_confidence":ctc::MIN_WORD_CONFIDENCE,
        "summary":summary,"model_loaded":false,"neural_inference":false,
        "acceptance_threshold_changed":false,"production_accepted":false,
        "human_listening_performed":false,
        "limitations":[
            "A non-low boundary score is a candidate fact, not proof of audible completeness.",
            "Complete native Rust word-list parity has not been established.",
            "Sentence candidates do not authorize word highlighting, audio cleaning or production adoption.",
            "The two historical captures have distinct audio/text identities and must not be conflated.",
            "Source hashes and saved emissions are checked; no model or runtime library is loaded."
        ]
    });
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?;
    serde_json::to_writer_pretty(&mut file, &report)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    println!("Private CTC sentence evaluation saved; no model or production acceptance.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn vocabulary() -> ctc::Vocabulary {
        let labels: Vec<String> = ["-".to_owned(), "|".to_owned(), "'".to_owned()]
            .into_iter()
            .chain(('A'..='Z').map(|v| v.to_string()))
            .collect();
        ctc::Vocabulary::english(&labels.iter().map(String::as_str).collect::<Vec<_>>()).unwrap()
    }
    fn reference() -> SavedReference {
        let words = ["Hello", "there", "Next", "one"]
            .into_iter()
            .enumerate()
            .map(|(i, text)| SavedWord {
                word_index: i,
                sentence_index: 0,
                original: text.into(),
                normalized: text.to_uppercase(),
                start_frame: (i * 10) as u64,
                end_frame: (i * 10 + 5) as u64,
                start_ms: (i * 200 + 2) as u64,
                end_ms: (i * 200 + 102) as u64,
                confidence: if i == 1 { 0.2 } else { 0.9 },
                accepted: i != 1,
            })
            .collect();
        SavedReference {
            schema_version: 1,
            reference_sha256: "fixture".into(),
            frames: 40,
            target_words: 4,
            model_loaded: false,
            neural_inference: false,
            acceptance_threshold_changed: false,
            word_evidence: words,
        }
    }
    #[test]
    fn shared_sentence_rules_preserve_low_words_and_expose_cut_neighbors() {
        let report = summarize(
            &["Hello there. Next one!".into()],
            &reference(),
            &vocabulary(),
            1000,
        )
        .unwrap();
        assert_eq!(report["candidate_sentence_count"], 2);
        assert_eq!(report["low_word_count"], 1);
        assert_eq!(report["sentences"][0]["low_words"][0]["word_index"], 1);
        assert_eq!(report["sentences"][1]["source_utf8_range"]["start"], 12);
        assert_eq!(
            report["cut_points"][0]["both_neighbor_scores_meet_historical_gate"],
            false
        );
        assert_eq!(report["sentences"][0]["production_accepted"], false);
    }
    #[test]
    fn reordered_or_missing_original_words_fail_mapping() {
        let mut saved = reference();
        saved.word_evidence.swap(0, 1);
        assert!(summarize(
            &["Hello there. Next one!".into()],
            &saved,
            &vocabulary(),
            1000
        )
        .is_err());
        saved.word_evidence.pop();
        assert!(summarize(
            &["Hello there. Next one!".into()],
            &saved,
            &vocabulary(),
            1000
        )
        .is_err());
    }
    #[test]
    fn malformed_word_ranges_are_reported_without_becoming_accepted() {
        let mut saved = reference();
        saved.word_evidence[1].start_ms = 102;
        saved.word_evidence[1].end_ms = 102;
        let report = summarize(
            &["Hello there. Next one!".into()],
            &saved,
            &vocabulary(),
            1000,
        )
        .unwrap();
        assert!(!report["structural_issues"].as_array().unwrap().is_empty());
        assert_eq!(report["sentences"][0]["production_accepted"], false);
    }
}
