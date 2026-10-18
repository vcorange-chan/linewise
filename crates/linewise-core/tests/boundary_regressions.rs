use linewise_core::*;

fn changed(source: &str, start: u32, end: u32) -> EditScript {
    let keep = |start, end| EditOp {
        op: EditOpKind::Keep,
        src_span: Span { start, end },
        new_text: None,
        ts: None,
        grounded: None,
        reason: None,
    };
    let mut ops = vec![];
    if start > 0 {
        ops.push(keep(0, start));
    }
    ops.push(EditOp {
        op: EditOpKind::Substitute,
        src_span: Span { start, end },
        new_text: Some("P".into()),
        ts: None,
        grounded: Some(false),
        reason: Some(Reason::AsrError),
    });
    if end < source.chars().count() as u32 {
        ops.push(keep(end, source.chars().count() as u32));
    }
    EditScript {
        ops,
        schema_version: EDIT_SCRIPT_SCHEMA_VERSION,
    }
}
struct Names;
impl ProperNounLexicon for Names {
    fn is_proper_noun(&self, word: &str) -> bool {
        word == "London"
    }
}

#[test]
fn links_and_formulas_lock_symbols_and_partial_operands_with_scalar_offsets() {
    for literal in [
        "https://example.org/path?q=cat&lang=zh#part",
        "(HTTPS://example.org/α/β)",
        "www.example.org/help",
        "mailto:learner@example.org",
        "learner@example.org",
        "x + y = z",
        "x=-y",
        "-x=y",
        "x\u{302} + y",
        "α < β",
        "α > β",
        "α × β ≠ γ",
        "(x + y) / z",
        "f(x)",
        "f\u{302}(x)",
        "sin(θ)",
        "√x",
        "$x + y$",
        "$x$2",
        "\\(x\\)",
        "\\[\\frac{a}{b}\\]",
    ] {
        let prefix = "🧭 e\u{301} we carefully preserve this exact source literal here ";
        let source = format!("{prefix}{literal} while all the ordinary surrounding words remain available for normal cleaning");
        let start = prefix.chars().count() as u32;
        for offset in 0..literal.chars().count() as u32 {
            let script = changed(&source, start + offset, start + offset + 1);
            // Test through the public rule boundary; an empty entity dictionary
            // must not make literal punctuation editable.
            assert!(
                enforce_rule_lock(&source, &script, &NoProperNouns)
                    .unwrap_err()
                    .iter()
                    .any(|v| v.rule == GuardRule::ImmutableToken),
                "unprotected scalar {offset} in {literal:?}"
            );
        }
    }
    let source = "um we study x + y = z in this longer mathematical example today";
    let mut filler = changed(source, 0, 3);
    filler.ops[0].op = EditOpKind::Delete;
    filler.ops[0].new_text = None;
    filler.ops[0].reason = Some(Reason::Filler);
    assert!(enforce_rule_lock(source, &filler, &NoProperNouns).is_ok());
    let source = "I paid $5 um and $6 for lunch at this local cafe today";
    let start = source.find("um").unwrap() as u32;
    let mut filler = changed(source, start, start + 3);
    filler.ops[1].op = EditOpKind::Delete;
    filler.ops[1].new_text = None;
    filler.ops[1].reason = Some(Reason::Filler);
    assert!(
        enforce_rule_lock(source, &filler, &NoProperNouns).is_ok(),
        "two currency amounts are not a TeX delimiter pair"
    );
}

#[test]
fn unmatched_formula_delimiters_do_not_rescan_suffixes_or_lock_unrelated_text() {
    for prefix in ["\\(".repeat(20_000), "f(".repeat(20_000)] {
        let source =
            format!("{prefix} um we preserve this ordinary sentence with all its normal words");
        let start = prefix.chars().count() as u32 + 1;
        let mut filler = changed(&source, start, start + 3);
        filler.ops[1].op = EditOpKind::Delete;
        filler.ops[1].new_text = None;
        filler.ops[1].reason = Some(Reason::Filler);
        assert!(enforce_rule_lock(&source, &filler, &NoProperNouns).is_ok());
    }
}

#[test]
fn partial_protected_token_edits_are_blocked_below_change_rate_threshold() {
    for source in [
        "London is a very big city and I enjoy visiting it",
        "three cats sit on a mat while we watch them sleep",
        "-3.14 is the number we use in this long example",
    ] {
        let script = changed(source, 0, 1);
        let violations = enforce_rule_lock(source, &script, &Names).unwrap_err();
        assert!(violations
            .iter()
            .any(|v| v.rule == GuardRule::ImmutableToken));
        assert!(!violations.iter().any(|v| v.rule == GuardRule::ChangeRate));
    }
    let source = "-3.14 is the number we use in this long example";
    let mut deletion = changed(source, 0, 1);
    deletion.ops[0].op = EditOpKind::Delete;
    deletion.ops[0].new_text = None;
    deletion.ops[0].reason = Some(Reason::Filler);
    assert!(enforce_rule_lock(source, &deletion, &Names).is_err());
}

#[test]
fn adopting_text_never_upgrades_audio_evidence() {
    let source = "teh cat sits here";
    let script = changed(source, 0, 3);
    assert_eq!(apply_edit_script(source, &script), source);
    let adopted = adopt_ungrounded(&script);
    assert_eq!(adopted.apply(source), "P cat sits here");
    assert_eq!(adopted.script(), &script);
    assert_eq!(adopted.script().ops[0].grounded, Some(false));
    let mut invalid_audio_claim = adopted.script().clone();
    invalid_audio_claim.ops[0].ts = Some(WordSpanRange {
        from_word: 0,
        to_word: 1,
    });
    assert!(validate_edit_script(source, &invalid_audio_claim)
        .unwrap_err()
        .iter()
        .any(|e| e.rule == ValidationRule::UngroundedNoMute));
}

#[test]
fn fsrs_rejects_invalid_configuration_at_all_construction_boundaries() {
    use linewise_core::fsrs::DEFAULT_WEIGHTS;
    for retention in [0.0, -0.1, 1.0, 1.1, f32::NAN, f32::INFINITY] {
        assert!(FsrsParams::new(DEFAULT_WEIGHTS, retention, 36500).is_err());
    }
    assert!(FsrsParams::new(DEFAULT_WEIGHTS, 0.9, 0).is_err());
    for weight in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut w = DEFAULT_WEIGHTS;
        w[8] = weight;
        assert!(FsrsParams::new(w, 0.9, 36500).is_err());
    }
    let valid = serde_json::to_value(FsrsParams::default()).unwrap();
    for (key, value) in [
        ("maximum_interval_days", serde_json::json!(0)),
        ("desired_retention", serde_json::json!(1.0)),
    ] {
        let mut invalid = valid.clone();
        invalid[key] = value;
        assert!(serde_json::from_value::<FsrsParams>(invalid).is_err());
    }
}

#[test]
fn lrc_tail_remains_estimated_until_real_media_end_is_available() {
    use linewise_core::parse::resolve_lrc_tail;
    for duration in [None, Some(12_000), Some(25_000)] {
        let mut cues = parse_cues(SubtitleFormat::Lrc, "[00:10.00]last line");
        assert!(cues[0].end_estimated);
        let sentence = segment_cues(&cues, &[vec![0]]).unwrap();
        assert_eq!(sentence[0].fidelity, SplitFidelity::Degraded);
        resolve_lrc_tail(&mut cues, duration).unwrap();
        assert_eq!(cues[0].end_estimated, duration.is_none());
        assert_eq!(cues[0].end_ms, duration.unwrap_or(15_000));
    }
    let mut cues = parse_cues(SubtitleFormat::Lrc, "[00:10.00]last line");
    assert!(resolve_lrc_tail(&mut cues, Some(9000)).is_err());
    assert!(cues[0].end_estimated);
}

#[test]
fn word_resplit_can_reconstruct_every_source_character() {
    for text in [" hello , world ! ", "hello, world", "「你好 ， 世界。」"] {
        let cjk = text.contains('你');
        let cue = SubtitleCue {
            id: 1,
            start_ms: 0,
            end_ms: 30_000,
            end_estimated: false,
            text: text.into(),
            words: vec![
                WordSpan {
                    start_ms: 0,
                    end_ms: 15_000,
                    text: if cjk { "你好" } else { "hello" }.into(),
                    confidence: Some(1.0),
                },
                WordSpan {
                    start_ms: 15_000,
                    end_ms: 30_000,
                    text: if cjk { "世界" } else { "world" }.into(),
                    confidence: Some(1.0),
                },
            ],
        };
        let sentences = segment_cues(std::slice::from_ref(&cue), &[vec![0]]).unwrap();
        let split = resegment(&[cue], &sentences).unwrap();
        assert_eq!(
            split
                .iter()
                .map(|s| s.raw_text.as_str())
                .collect::<String>(),
            text
        );
    }
}
