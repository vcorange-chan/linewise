use linewise_media::alignment::{parse_alignment_response, AlignmentStatus};
fn valid() -> serde_json::Value {
    serde_json::json!({"status":"aligned","reason":null,"subtitle":{"lang":"en","cues":[{"id":0,"start_ms":100,"end_ms":1000,"text":" Hello, world. ","words":[{"start_ms":100,"end_ms":500,"text":"Hello","confidence":0.9},{"start_ms":600,"end_ms":1000,"text":"world","confidence":0.9}]}]}})
}
#[test]
fn derived_acoustic_ranges_do_not_replace_or_shrink_word_evidence() {
    let mut value = valid();
    value["acoustic_boundaries"] = serde_json::json!({
        "recipe":"declared-acoustic-contract", "model_sha256":"a".repeat(64),
        "policy":linewise_core::acoustic_boundary::BoundaryPolicy::default(),
        "sentences":[{"evidence":{"start_ms":100,"end_ms":1000},"playback":{"start_ms":0,"end_ms":1100},"issues":[]}]
    });
    let expected = vec![" Hello, world. ".into()];
    let result =
        parse_alignment_response(&serde_json::to_vec(&value).unwrap(), &expected, "en").unwrap();
    let cue = &result.subtitle.as_ref().unwrap().cues[0];
    assert_eq!((cue.start_ms, cue.end_ms), (100, 1000));
    assert_eq!(cue.words[0].start_ms, 100);
    for mutation in ["trim_word", "changed_anchor", "excessive_padding"] {
        let mut changed = value.clone();
        match mutation {
            "trim_word" => {
                changed["acoustic_boundaries"]["sentences"][0]["playback"]["start_ms"] = 101.into()
            }
            "changed_anchor" => {
                changed["acoustic_boundaries"]["sentences"][0]["evidence"]["start_ms"] = 101.into()
            }
            _ => changed["acoustic_boundaries"]["sentences"][0]["playback"]["end_ms"] = 1200.into(),
        }
        assert!(
            parse_alignment_response(&serde_json::to_vec(&changed).unwrap(), &expected, "en")
                .is_err(),
            "{mutation}"
        );
    }
}
#[test]
fn forced_alignment_preserves_source_and_rejects_invented_or_overlap_evidence() {
    let expected = vec![" Hello, world. ".into()];
    let raw = serde_json::to_vec(&valid()).unwrap();
    let result = parse_alignment_response(&raw, &expected, "en").unwrap();
    assert_eq!(result.status, AlignmentStatus::Aligned);
    for mutation in [
        "changed_text",
        "invented_word",
        "omitted_first",
        "omitted_last",
        "low_confidence",
        "invalid_confidence",
        "unknown_confidence",
        "missing_confidence",
        "overlap",
        "no_words",
    ] {
        let mut value = valid();
        match mutation {
            "changed_text" => value["subtitle"]["cues"][0]["text"] = "Hello rewritten".into(),
            "invented_word" => value["subtitle"]["cues"][0]["words"][0]["text"] = "unspoken".into(),
            "low_confidence" => value["subtitle"]["cues"][0]["words"][0]["confidence"] = 0.1.into(),
            "invalid_confidence" => {
                value["subtitle"]["cues"][0]["words"][0]["confidence"] = 1.1.into()
            }
            "unknown_confidence" => {
                value["subtitle"]["cues"][0]["words"][0]["confidence"] = serde_json::Value::Null
            }
            "missing_confidence" => {
                value["subtitle"]["cues"][0]["words"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("confidence");
            }
            "omitted_first" => {
                value["subtitle"]["cues"][0]["words"]
                    .as_array_mut()
                    .unwrap()
                    .remove(0);
            }
            "omitted_last" => {
                value["subtitle"]["cues"][0]["words"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
            }
            "overlap" => value["subtitle"]["cues"][0]["words"][1]["start_ms"] = 400.into(),
            _ => value["subtitle"]["cues"][0]["words"] = serde_json::json!([]),
        }
        assert!(
            parse_alignment_response(&serde_json::to_vec(&value).unwrap(), &expected, "en")
                .is_err()
        );
    }
    let mut unavailable = valid();
    unavailable["status"] = "unsupported".into();
    assert!(
        parse_alignment_response(&serde_json::to_vec(&unavailable).unwrap(), &expected, "en")
            .is_err()
    );
    assert_eq!(
        parse_alignment_response(
            br#"{"status":"unsupported","subtitle":null,"reason":"language_not_installed"}"#,
            &expected,
            "zh"
        )
        .unwrap()
        .status,
        AlignmentStatus::Unsupported
    );
}
