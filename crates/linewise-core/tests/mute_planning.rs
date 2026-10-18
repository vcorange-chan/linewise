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
fn unknown_confidence_retains_word_times_but_does_not_authorize_muting() {
    let (mut sentence, script) = input();
    sentence.words[0].confidence = None;
    let original_words = sentence.words.clone();
    let plan = plan_mute(&sentence, &script, 50).unwrap();
    assert!(plan.mute_spans.spans.is_empty());
    assert_eq!(plan.degraded_ops, [0]);
    assert_eq!(sentence.words, original_words);
    assert_eq!(
        (sentence.words[0].start_ms, sentence.words[0].end_ms),
        (0, 400)
    );
}
