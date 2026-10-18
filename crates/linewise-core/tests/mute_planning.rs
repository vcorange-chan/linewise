use linewise_core::{
    edit_script::{EditOp, EditOpKind, EditScript, Reason, Span},
    mute::plan_mute,
    timing::{WordSpan, WordSpanRange},
    SubtitleCue,
};
fn input() -> (linewise_core::Sentence, EditScript) {
    let cue = SubtitleCue {
        id: 1,
        start_ms: 0,
        end_ms: 1000,
        end_estimated: false,
        text: "um hello".into(),
        words: vec![
            WordSpan {
                start_ms: 0,
                end_ms: 400,
                text: "um".into(),
                confidence: Some(0.9),
            },
            WordSpan {
                start_ms: 450,
                end_ms: 1000,
                text: "hello".into(),
                confidence: Some(0.9),
            },
        ],
    };
    let sentence = linewise_core::segment_cues(&[cue], &[vec![0]])
        .unwrap()
        .remove(0);
    let script = EditScript {
        schema_version: 2,
        ops: vec![
            EditOp {
                op: EditOpKind::Delete,
                src_span: Span { start: 0, end: 3 },
                new_text: None,
                ts: Some(WordSpanRange {
                    from_word: 0,
                    to_word: 1,
                }),
                grounded: Some(true),
                reason: Some(Reason::Filler),
            },
            EditOp {
                op: EditOpKind::Keep,
                src_span: Span { start: 3, end: 8 },
                new_text: None,
                ts: None,
                grounded: None,
                reason: None,
            },
        ],
    };
    (sentence, script)
}
#[test]
fn only_evidenced_complete_word_interval_mutes_inside_protection_band() {
    let (mut sentence, mut script) = input();
    let plan = plan_mute(&sentence, &script, 50).unwrap();
    assert_eq!(
        (
            plan.mute_spans.spans[0].start_ms,
            plan.mute_spans.spans[0].end_ms
        ),
        (50, 350)
    );
    script.ops[0].ts = Some(WordSpanRange {
        from_word: 1,
        to_word: 2,
    });
    let wrong_position = plan_mute(&sentence, &script, 50).unwrap();
    assert!(wrong_position.mute_spans.spans.is_empty());
    assert_eq!(wrong_position.degraded_ops, [0]);
    script.ops[0].ts = None;
    script.ops[0].grounded = Some(false);
    assert!(plan_mute(&sentence, &script, 50)
        .unwrap()
        .mute_spans
        .spans
        .is_empty());
    sentence.words.clear();
    script.ops[0].grounded = Some(true);
    assert!(plan_mute(&sentence, &script, 50)
        .unwrap()
        .mute_spans
        .spans
        .is_empty());
    assert!(plan_mute(&sentence, &script, 0).is_err());
}

#[test]
fn unknown_confidence_does_not_invalidate_exact_word_times_or_invent_a_score() {
    let (mut sentence, script) = input();
    sentence.words[0].confidence = None;
    let original_words = sentence.words.clone();
    let plan = plan_mute(&sentence, &script, 50).unwrap();
    assert_eq!(plan.mute_spans.spans.len(), 1);
    assert_eq!(plan.mute_spans.spans[0].start_ms, 50);
    assert_eq!(plan.mute_spans.spans[0].end_ms, 350);
    assert!(plan.degraded_ops.is_empty());
    assert_eq!(sentence.words, original_words);
    assert_eq!(
        (sentence.words[0].start_ms, sentence.words[0].end_ms),
        (0, 400)
    );
}

#[test]
fn saved_null_grounding_uses_complete_evidence_without_rewriting_the_script() {
    // Sanitized shape of the real response: 13 preceding words, then a filler
    // at Unicode span [69,73), with its actual saved 18.34..18.56s word times.
    let mut texts = vec!["abcdefgh"];
    texts.extend(["word"; 12]);
    texts.extend(["um,", "tail", "end."]);
    let mut sentence = input().0;
    sentence.raw_text = texts.join(" ");
    sentence.start_ms = 12_540;
    sentence.end_ms = 19_900;
    sentence.words = texts
        .into_iter()
        .enumerate()
        .map(|(index, text)| {
            let (start_ms, end_ms) = match index {
                13 => (18_340, 18_560),
                14 => (18_600, 19_000),
                15 => (19_200, 19_900),
                _ => (12_540 + index as u64 * 300, 12_740 + index as u64 * 300),
            };
            WordSpan {
                text: text.into(),
                start_ms,
                end_ms,
                confidence: None,
            }
        })
        .collect();
    let mut script = input().1;
    script.ops.insert(
        0,
        EditOp {
            op: EditOpKind::Keep,
            src_span: Span { start: 0, end: 69 },
            new_text: None,
            ts: None,
            grounded: None,
            reason: None,
        },
    );
    script.ops[1].src_span = Span { start: 69, end: 73 };
    script.ops[1].ts = None;
    script.ops[1].grounded = None;
    script.ops[2].src_span = Span {
        start: 73,
        end: sentence.raw_text.chars().count() as u32,
    };
    let saved = serde_json::to_vec(&script).unwrap();
    let original_words = sentence.words.clone();
    // This applied text Delete was already exempt in dictation. Deriving its
    // acoustic range changes neither that rule nor the saved script.
    assert_eq!(
        linewise_core::scoring::exempt_words(&sentence.raw_text, &script),
        ["um"]
    );
    let plan = plan_mute(&sentence, &script, 50).unwrap();
    assert!(plan.degraded_ops.is_empty());
    assert_eq!(plan.mute_spans.spans.len(), 1);
    assert_eq!(plan.mute_spans.spans[0].start_ms, 18_390);
    assert_eq!(plan.mute_spans.spans[0].end_ms, 18_510);
    assert_eq!(serde_json::to_vec(&script).unwrap(), saved);
    assert_eq!(sentence.words, original_words);
    // The derived range agrees with [13,14), never another equal word.
    script.ops[1].ts = Some(WordSpanRange {
        from_word: 13,
        to_word: 14,
    });
    assert_eq!(plan_mute(&sentence, &script, 50).unwrap(), plan);
    script.ops[1].ts = Some(WordSpanRange {
        from_word: 12,
        to_word: 13,
    });
    let contradictory = plan_mute(&sentence, &script, 50).unwrap();
    assert!(contradictory.mute_spans.spans.is_empty());
    assert_eq!(contradictory.degraded_ops, [1]);
}

#[test]
fn derivation_never_upgrades_denied_or_partial_word_evidence() {
    let (mut sentence, mut script) = input();
    script.ops[0].ts = None;
    script.ops[0].grounded = Some(false);
    let denied = plan_mute(&sentence, &script, 50).unwrap();
    assert!(denied.mute_spans.spans.is_empty());
    assert_eq!(denied.degraded_ops, [0]);
    script.ops[0].grounded = None;
    // A single ASR interval spans both words. Its first token cannot acquire
    // a made-up subinterval just because the text edit selects that token.
    sentence.words = vec![WordSpan {
        text: "um hello".into(),
        start_ms: 0,
        end_ms: 1000,
        confidence: None,
    }];
    let partial = plan_mute(&sentence, &script, 50).unwrap();
    assert!(partial.mute_spans.spans.is_empty());
    assert_eq!(partial.degraded_ops, [0]);
}

#[test]
fn incomplete_or_invalid_acoustic_evidence_is_still_degraded() {
    let (sentence, mut script) = input();
    script.ops[0].ts = None;
    script.ops[0].grounded = None;
    let mut invalid = Vec::new();
    for confidence in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
        let mut changed = sentence.clone();
        changed.words[0].confidence = Some(confidence);
        invalid.push(changed);
    }
    let mut overlap = sentence.clone();
    overlap.words[1].start_ms = 350;
    invalid.push(overlap);
    let mut outside = sentence.clone();
    outside.words[1].end_ms = 1001;
    invalid.push(outside);
    let mut zero = sentence.clone();
    zero.words[0].end_ms = zero.words[0].start_ms;
    invalid.push(zero);
    let mut missing = sentence.clone();
    missing.words.clear();
    invalid.push(missing);
    let mut repeated = sentence.clone();
    repeated.raw_text = "um um hello".into();
    invalid.push(repeated);
    for changed in invalid {
        let mut matching_script = script.clone();
        matching_script.ops[1].src_span.end = changed.raw_text.chars().count() as u32;
        let plan = plan_mute(&changed, &matching_script, 50).unwrap();
        assert!(plan.mute_spans.spans.is_empty());
        assert_eq!(plan.degraded_ops, [0]);
    }
}

#[test]
fn grounding_uses_unicode_scalars_and_exact_text_without_normalization() {
    let (mut sentence, mut script) = input();
    sentence.raw_text = "啊 e\u{301} um, 世界".into();
    sentence.words = [
        ("啊", 0, 100),
        ("e\u{301}", 150, 300),
        ("um,", 350, 600),
        ("世界", 650, 1000),
    ]
    .into_iter()
    .map(|(text, start_ms, end_ms)| WordSpan {
        text: text.into(),
        start_ms,
        end_ms,
        confidence: None,
    })
    .collect();
    script.ops.insert(
        0,
        EditOp {
            op: EditOpKind::Keep,
            src_span: Span { start: 0, end: 5 },
            new_text: None,
            ts: None,
            grounded: None,
            reason: None,
        },
    );
    script.ops[1].src_span = Span { start: 5, end: 9 };
    script.ops[1].ts = None;
    script.ops[1].grounded = None;
    script.ops[2].src_span = Span { start: 9, end: 11 };
    let plan = plan_mute(&sentence, &script, 50).unwrap();
    assert!(plan.degraded_ops.is_empty());
    assert_eq!(plan.mute_spans.spans[0].start_ms, 400);
    assert_eq!(plan.mute_spans.spans[0].end_ms, 550);
    sentence.words[1].text = "é".into();
    let changed_unicode = plan_mute(&sentence, &script, 50).unwrap();
    assert!(changed_unicode.mute_spans.spans.is_empty());
    assert_eq!(changed_unicode.degraded_ops, [1]);
}

#[test]
fn established_punctuation_matching_keeps_complete_word_evidence() {
    let (mut sentence, mut script) = input();
    sentence.raw_text = "“um,” hello!".into();
    script.ops[0].src_span = Span { start: 0, end: 6 };
    script.ops[1].src_span = Span { start: 6, end: 12 };
    // The old contract ignores punctuation/spacing as lexical tokens. Both
    // service representations must retain the same full-word acoustic match.
    for (filler, kept) in [("um", "hello"), ("um,", "hello!")] {
        sentence.words[0].text = filler.into();
        sentence.words[1].text = kept.into();
        let saved_words = sentence.words.clone();
        let plan = plan_mute(&sentence, &script, 50).unwrap();
        assert!(plan.degraded_ops.is_empty());
        assert_eq!(plan.mute_spans.spans[0].start_ms, 50);
        assert_eq!(plan.mute_spans.spans[0].end_ms, 350);
        assert_eq!(sentence.words, saved_words);
    }
}
