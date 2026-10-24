//! Mathematical contracts only. No Torch/ORT, files, processes, model or audio IO.
use linewise_media::ctc::{
    self, AcousticWord, CtcError, Emissions, GreedyWords, Section, TextPlan, Vocabulary,
};

fn vocabulary() -> Vocabulary {
    Vocabulary::english(&[
        "-", "|", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P",
        "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z", "'",
    ])
    .unwrap()
}
fn peaked(v: &Vocabulary, frames: &[(char, f32)]) -> Vec<f32> {
    frames
        .iter()
        .flat_map(|(ch, probability)| {
            let selected = if *ch == '-' { 0 } else { v.token(*ch).unwrap() };
            (0..v.len()).map(move |i| {
                if i == selected {
                    probability.ln()
                } else {
                    ((1.0 - probability) / (v.len() - 1) as f32).ln()
                }
            })
        })
        .collect()
}
fn section(plan: &TextPlan, frames: usize) -> Section {
    Section {
        word_start: 0,
        word_end: plan.words().len(),
        frame_start: 0,
        frame_end: frames as u64,
    }
}

#[test]
fn original_slices_and_apostrophes_are_preserved_without_asr_replacement() {
    let v = vocabulary();
    let sentences = ["  Hello!\r\n", "Don’t change it."];
    let plan = TextPlan::english(&sentences, &v).unwrap();
    assert_eq!(
        plan.sentences()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        sentences
    );
    assert_eq!(plan.words()[1].original, "Don’t");
    assert_eq!(plan.words()[1].normalized, "DON'T");
    assert_eq!(plan.words()[1].sentence_index, 1);
    // Python str.upper expands sharp-s; keep the original surface word.
    let expanded = TextPlan::english(&["Straße"], &v).unwrap();
    assert_eq!(expanded.words()[0].original, "Straße");
    assert_eq!(expanded.words()[0].normalized, "STRASSE");
    for unsupported in ["中文正文", "a 42 test", "under_score", "café"] {
        assert_eq!(
            TextPlan::english(&[unsupported], &v).unwrap_err(),
            CtcError::CharactersNotInModel
        );
    }
    assert!(matches!(
        TextPlan::english(&["..."], &v),
        Err(CtcError::EmptySegment)
    ));
}

#[test]
fn explicit_vocabulary_rejects_missing_duplicate_or_wrong_model_axes() {
    assert_eq!(
        Vocabulary::english(&["-", "|", "A"]).unwrap_err(),
        CtcError::InvalidVocabulary
    );
    let mut labels = vec![
        "-", "|", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P",
        "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z", "'",
    ];
    labels[28] = "A";
    assert_eq!(
        Vocabulary::english(&labels).unwrap_err(),
        CtcError::InvalidVocabulary
    );
}

#[test]
fn acoustic_frames_not_word_count_define_boundaries_and_confidence() {
    let v = vocabulary();
    let plan = TextPlan::english(&[" A!"], &v).unwrap();
    let frames = [
        ('-', 0.99),
        ('-', 0.99),
        ('A', 0.8),
        ('A', 0.9),
        ('-', 0.99),
    ];
    let values = peaked(&v, &frames);
    let emissions = Emissions::new(&values, &v, 0).unwrap();
    let evidence = ctc::align_section(&plan, section(&plan, frames.len()), &emissions).unwrap();
    let word = &evidence.words[0];
    assert_eq!((word.start_frame, word.end_frame), (2, 4));
    // LS960 cell geometry + half-even rounding: 20*frame + 2ms.
    assert_eq!((word.start_ms, word.end_ms), (42, 82));
    assert!((word.confidence - 0.85).abs() < 0.000001);
    let subtitle = ctc::assemble_subtitle(&plan, &[evidence], "en", 100).unwrap();
    assert_eq!(subtitle.cues[0].text, " A!");
    assert_eq!(subtitle.cues[0].words[0].text, "A");
}

// Independent exhaustive token-path oracle: enumerate emitted labels, collapse
// repeats/blanks, and take the maximum score. No expanded-state trellis or
// implementation transition function is reused. Tiny lattices keep it bounded.
fn exhaustive_max(rows: &[Vec<f32>], target: &[usize]) -> f64 {
    fn visit(
        rows: &[Vec<f32>],
        target: &[usize],
        path: &mut Vec<usize>,
        score: f64,
        best: &mut f64,
    ) {
        if path.len() == rows.len() {
            let mut collapsed = Vec::new();
            let mut previous = None;
            for &token in path.iter() {
                if Some(token) != previous && token != 0 {
                    collapsed.push(token);
                }
                previous = Some(token);
            }
            if collapsed == target {
                *best = best.max(score);
            }
            return;
        }
        for token in 0..rows[path.len()].len() {
            let probability = rows[path.len()][token];
            if !probability.is_finite() {
                continue;
            }
            path.push(token);
            visit(rows, target, path, score + f64::from(probability), best);
            path.pop();
        }
    }
    let mut best = f64::NEG_INFINITY;
    visit(rows, target, &mut Vec::new(), 0.0, &mut best);
    best
}
#[test]
fn viterbi_matches_exhaustive_ctc_paths_with_repeats_and_word_separator() {
    let v = vocabulary();
    let cases: &[(&str, &[char])] = &[
        ("A", &['-', 'A', 'A', '-']),
        ("AA", &['A', '-', 'A', '-']),
        ("AB", &['A', 'A', 'B', '-']),
        ("A B", &['A', '|', 'B']),
        ("ABBA", &['A', 'B', '-', 'B', 'A']),
    ];
    let active = [
        0,
        v.token('A').unwrap(),
        v.token('B').unwrap(),
        v.token('|').unwrap(),
    ];
    for (text, acoustic) in cases {
        let plan = TextPlan::english(&[*text], &v).unwrap();
        let rows = acoustic
            .iter()
            .map(|ch| {
                let token = if *ch == '-' { 0 } else { v.token(*ch).unwrap() };
                (0..v.len())
                    .map(|i| {
                        if i == token {
                            0.88f32.ln()
                        } else if active.contains(&i) {
                            0.04f32.ln()
                        } else {
                            f32::NEG_INFINITY
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let target = text
            .chars()
            .map(|ch| v.token(if ch == ' ' { '|' } else { ch }).unwrap())
            .collect::<Vec<_>>();
        let expected = exhaustive_max(&rows, &target);
        let values = rows.concat();
        let emissions = Emissions::new(&values, &v, 0).unwrap();
        let result = ctc::align_section(&plan, section(&plan, acoustic.len()), &emissions).unwrap();
        assert!(
            (result.path_log_probability - expected).abs() < 1e-9,
            "{text}"
        );
    }
}

#[test]
fn repeated_character_requires_a_real_blank_and_no_path_is_not_uniform_timing() {
    let v = vocabulary();
    let plan = TextPlan::english(&["AA"], &v).unwrap();
    let too_short = peaked(&v, &[('A', 1.0), ('A', 1.0)]);
    assert_eq!(
        ctc::align_section(
            &plan,
            section(&plan, 2),
            &Emissions::new(&too_short, &v, 0).unwrap()
        )
        .unwrap_err(),
        CtcError::NoPath
    );
    let blank = peaked(&v, &[('-', 1.0), ('-', 1.0), ('-', 1.0)]);
    assert_eq!(
        ctc::align_section(
            &plan,
            section(&plan, 3),
            &Emissions::new(&blank, &v, 0).unwrap()
        )
        .unwrap_err(),
        CtcError::NoPath
    );
    let valid = peaked(&v, &[('A', 1.0), ('-', 1.0), ('A', 1.0)]);
    let result = ctc::align_section(
        &plan,
        section(&plan, 3),
        &Emissions::new(&valid, &v, 0).unwrap(),
    )
    .unwrap();
    assert_eq!(
        (result.words[0].start_frame, result.words[0].end_frame),
        (0, 3)
    );
}

#[test]
fn original_confidence_gate_is_inclusive_and_blanks_do_not_inflate_word_confidence() {
    let v = vocabulary();
    let plan = TextPlan::english(&["A"], &v).unwrap();
    let below = peaked(&v, &[('-', 1.0), ('A', 0.49), ('-', 1.0)]);
    assert_eq!(
        ctc::align_section(
            &plan,
            section(&plan, 3),
            &Emissions::new(&below, &v, 0).unwrap()
        )
        .unwrap_err(),
        CtcError::EvidenceBelowThreshold
    );
    let boundary = peaked(&v, &[('A', 0.5)]);
    let result = ctc::align_section(
        &plan,
        section(&plan, 1),
        &Emissions::new(&boundary, &v, 0).unwrap(),
    )
    .unwrap();
    assert_eq!(result.words[0].confidence, 0.5);
}

#[test]
fn greedy_anchor_stream_retains_blank_repeat_state_across_emission_blocks() {
    let v = vocabulary();
    let values = peaked(
        &v,
        &[
            ('A', 0.9),
            ('A', 0.9),
            ('-', 0.99),
            ('A', 0.9),
            ('|', 0.9),
            ('B', 0.9),
        ],
    );
    let mut greedy = GreedyWords::new(&v);
    greedy
        .push(&Emissions::new(&values[..2 * v.len()], &v, 0).unwrap())
        .unwrap();
    assert_eq!(
        greedy
            .push(&Emissions::new(&values[2 * v.len()..], &v, 3).unwrap())
            .unwrap_err(),
        CtcError::InvalidSection
    );
    greedy
        .push(&Emissions::new(&values[2 * v.len()..], &v, 2).unwrap())
        .unwrap();
    let words = greedy.finish();
    assert_eq!(
        words
            .iter()
            .map(|w| w.normalized.as_str())
            .collect::<Vec<_>>(),
        ["AA", "B"]
    );
    assert_eq!((words[0].start_frame, words[0].end_frame), (0, 4));
}

#[test]
fn global_frame_offsets_join_exact_original_sentences_and_reject_partial_or_late_evidence() {
    let v = vocabulary();
    let plan = TextPlan::english(&[" A,\r\n", "  b!"], &v).unwrap();
    let first = peaked(&v, &[('-', 1.0), ('A', 1.0), ('-', 1.0)]);
    let second = peaked(&v, &[('-', 1.0), ('B', 1.0), ('-', 1.0)]);
    let a = ctc::align_section(
        &plan,
        Section {
            word_start: 0,
            word_end: 1,
            frame_start: 0,
            frame_end: 3,
        },
        &Emissions::new(&first, &v, 0).unwrap(),
    )
    .unwrap();
    let b = ctc::align_section(
        &plan,
        Section {
            word_start: 1,
            word_end: 2,
            frame_start: 3,
            frame_end: 6,
        },
        &Emissions::new(&second, &v, 3).unwrap(),
    )
    .unwrap();
    assert_eq!((a.words[0].start_ms, a.words[0].end_ms), (22, 42));
    assert_eq!((b.words[0].start_ms, b.words[0].end_ms), (82, 102));
    assert_eq!(
        ctc::assemble_subtitle(&plan, &[b.clone(), a.clone()], "en", 120).unwrap_err(),
        CtcError::TargetCoverageMismatch
    );
    assert_eq!(
        ctc::assemble_subtitle(&plan, std::slice::from_ref(&a), "en", 120).unwrap_err(),
        CtcError::TargetCoverageMismatch
    );
    assert_eq!(
        ctc::assemble_subtitle(&plan, &[a.clone(), b.clone()], "en", 101).unwrap_err(),
        CtcError::EvidenceExceedsAudio
    );
    assert_eq!(
        ctc::assemble_subtitle(&plan, &[a.clone(), b.clone()], "zh", 120).unwrap_err(),
        CtcError::UnsupportedLanguage
    );
    let subtitle = ctc::assemble_subtitle(&plan, &[a, b], "en-US", 120).unwrap();
    assert_eq!(
        subtitle
            .cues
            .iter()
            .map(|c| c.text.as_str())
            .collect::<String>(),
        " A,\r\n  b!"
    );
    assert_eq!(subtitle.cues[1].words[0].text, "b");
}

#[test]
fn invalid_probabilities_and_working_sets_fail_before_trellis_allocation() {
    let v = vocabulary();
    for bad in [f32::NAN, f32::INFINITY, 0.1] {
        let mut values = peaked(&v, &[('A', 0.9)]);
        values[0] = bad;
        assert_eq!(
            Emissions::new(&values, &v, 0).unwrap_err(),
            CtcError::InvalidEmissions
        );
    }
    for values in [vec![f32::NEG_INFINITY; v.len()], vec![0.1f32.ln(); v.len()]] {
        assert_eq!(
            Emissions::new(&values, &v, 0).unwrap_err(),
            CtcError::InvalidEmissions
        );
    }
    let oversized = peaked(&v, &vec![('-', 1.0); ctc::MAX_SECTION_FRAMES + 1]);
    assert_eq!(
        Emissions::new(&oversized, &v, 0).unwrap_err(),
        CtcError::WindowWorkingSetExceeded
    );
    let plan = TextPlan::english(&["A".repeat(10_001)], &v).unwrap();
    let values = peaked(&v, &vec![('-', 1.0); 1000]);
    let emissions = Emissions::new(&values, &v, 0).unwrap();
    assert_eq!(
        ctc::align_section(&plan, section(&plan, 1000), &emissions).unwrap_err(),
        CtcError::WindowWorkingSetExceeded
    );
    let single = peaked(&v, &[('A', 1.0)]);
    assert_eq!(
        Emissions::new(&single, &v, u64::MAX).unwrap_err(),
        CtcError::ArithmeticOverflow
    );
}

#[test]
fn long_audio_without_reliable_acoustics_is_not_divided_by_text_length() {
    let v = vocabulary();
    let plan = TextPlan::english(&["hello ".repeat(100)], &v).unwrap();
    assert_eq!(
        ctc::plan_sections(&plan, &[], 7000).unwrap_err(),
        CtcError::ReliableAnchorUnavailable
    );
    let low = (0..100)
        .map(|i| AcousticWord {
            normalized: "HELLO".into(),
            start_frame: i * 40,
            end_frame: (i + 1) * 40,
            confidence: 0.2,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        ctc::plan_sections(&plan, &low, 7000).unwrap_err(),
        CtcError::ReliableAnchorUnavailable
    );
}

#[test]
fn repeated_phrases_and_changed_acoustic_word_boundaries_use_ordered_character_anchors() {
    let v = vocabulary();
    let target = "HELLO THIS IS A LOCAL AUDIO TEST WE KEEP EVERY WORD ON THE SAME TIMELINE";
    let acoustic = "HELLO THIS IS A LOCAL AUDIOTEST WE KEEP EVERY WORD ON THE SAME TIME LINE";
    let plan = TextPlan::english(&[(target.to_owned() + " ").repeat(22)], &v).unwrap();
    let recognized = acoustic
        .split_whitespace()
        .cycle()
        .take(acoustic.split_whitespace().count() * 22)
        .enumerate()
        .map(|(i, word)| AcousticWord {
            normalized: word.into(),
            start_frame: i as u64 * 22,
            end_frame: (i as u64 + 1) * 22,
            confidence: 0.99,
        })
        .collect::<Vec<_>>();
    let frames = recognized.last().unwrap().end_frame;
    let sections = ctc::plan_sections(&plan, &recognized, frames).unwrap();
    assert!((90..=130).contains(&sections[0].word_end));
    assert_eq!(sections.last().unwrap().word_end, 330);
    for pair in sections.windows(2) {
        assert_eq!(pair[0].word_end, pair[1].word_start);
        assert_eq!(pair[0].frame_end, pair[1].frame_start);
    }
}

#[test]
fn four_hour_schedule_covers_every_original_word_and_frame_without_a_full_lattice() {
    let v = vocabulary();
    let phrase = "ALPHA BRAVO CHARLIE DELTA ";
    let plan = TextPlan::english(&[phrase.repeat(6000)], &v).unwrap();
    let recognized = plan
        .words()
        .iter()
        .enumerate()
        .map(|(index, word)| AcousticWord {
            normalized: word.normalized.clone(),
            start_frame: index as u64 * 30,
            end_frame: (index as u64 + 1) * 30,
            confidence: 0.99,
        })
        .collect::<Vec<_>>();
    let sections = ctc::plan_sections(&plan, &recognized, ctc::MAX_AUDIO_FRAMES).unwrap();
    assert!(sections.len() > 250);
    assert_eq!(sections[0].word_start, 0);
    assert_eq!(sections[0].frame_start, 0);
    assert_eq!(sections.last().unwrap().word_end, plan.words().len());
    assert_eq!(sections.last().unwrap().frame_end, ctc::MAX_AUDIO_FRAMES);
    for pair in sections.windows(2) {
        assert_eq!(
            (pair[0].word_end, pair[0].frame_end),
            (pair[1].word_start, pair[1].frame_start)
        );
    }
    assert!(sections.iter().all(|s| s.frame_end > s.frame_start
        && s.frame_end - s.frame_start <= ctc::MAX_SECTION_FRAMES as u64));
}

#[test]
fn evidence_observer_identifies_low_score_without_changing_legacy_error() {
    let v = vocabulary();
    let plan = TextPlan::english(&["A."], &v).unwrap();
    let values = peaked(&v, &[('-', 0.99), ('A', 0.2), ('-', 0.99)]);
    let emissions = Emissions::new(&values, &v, 0).unwrap();
    let range = section(&plan, 3);
    let legacy_error = ctc::align_section(&plan, range, &emissions).unwrap_err();
    let mut observed = Vec::new();
    let error = ctc::align_section_observed(&plan, range, &emissions, &mut |failure| {
        observed.push(failure);
    })
    .unwrap_err();
    assert_eq!(error, legacy_error);
    assert_eq!(error, CtcError::EvidenceBelowThreshold);
    assert_eq!(observed.len(), 1);
    let failure = observed[0];
    assert_eq!(failure.stage, ctc::EvidenceStage::AlignSection);
    assert_eq!(
        failure.predicate,
        ctc::EvidencePredicate::BelowMinimumConfidence
    );
    assert_eq!((failure.word_index, failure.sentence_index), (0, 0));
    assert_eq!((failure.start_frame, failure.end_frame), (1, 2));
    assert!(failure.start_ms < failure.end_ms);
    assert!((failure.confidence.unwrap() - 0.2).abs() < 0.00001);
    assert_eq!(failure.minimum_confidence, ctc::MIN_WORD_CONFIDENCE);
    let json = serde_json::to_value(failure).unwrap();
    for forbidden in ["text", "original", "path", "audio", "model"] {
        assert!(json.get(forbidden).is_none());
    }
}

#[test]
fn evidence_observer_does_not_fire_or_change_successful_output() {
    let v = vocabulary();
    let plan = TextPlan::english(&["A."], &v).unwrap();
    let values = peaked(&v, &[('-', 0.99), ('A', 0.95), ('-', 0.99)]);
    let emissions = Emissions::new(&values, &v, 0).unwrap();
    let range = section(&plan, 3);
    let legacy = ctc::align_section(&plan, range, &emissions).unwrap();
    let evidence = ctc::align_section_observed(&plan, range, &emissions, &mut |_| {
        panic!("Successful evidence must not produce a rejection");
    })
    .unwrap();
    assert_eq!(evidence.path_log_probability, legacy.path_log_probability);
    let expected = ctc::assemble_subtitle(&plan, &[legacy], "en", 1000).unwrap();
    let actual = ctc::assemble_subtitle_observed(&plan, &[evidence], "en", 1000, &mut |_| {
        panic!("Successful assembly must not produce a rejection");
    })
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&actual).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
}

#[test]
fn evidence_observer_distinguishes_assembly_rejections_and_json_has_no_nan() {
    let v = vocabulary();
    let plan = TextPlan::english(&["A."], &v).unwrap();
    let values = peaked(&v, &[('-', 0.99), ('A', 0.95), ('-', 0.99)]);
    let emissions = Emissions::new(&values, &v, 0).unwrap();
    let original = ctc::align_section(&plan, section(&plan, 3), &emissions).unwrap();
    for (score, predicate) in [
        (0.49, ctc::EvidencePredicate::BelowMinimumConfidence),
        (1.01, ctc::EvidencePredicate::AboveMaximumConfidence),
        (f64::NAN, ctc::EvidencePredicate::NonFiniteConfidence),
        (f64::INFINITY, ctc::EvidencePredicate::NonFiniteConfidence),
    ] {
        let mut evidence = original.clone();
        evidence.words[0].confidence = score;
        let mut observed = Vec::new();
        assert_eq!(
            ctc::assemble_subtitle_observed(&plan, &[evidence], "en", 1000, &mut |failure| {
                observed.push(failure);
            })
            .unwrap_err(),
            CtcError::EvidenceBelowThreshold
        );
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].stage, ctc::EvidenceStage::AssembleSubtitle);
        assert_eq!(observed[0].predicate, predicate);
        let json = serde_json::to_value(observed[0]).unwrap();
        assert_eq!(json["confidence"].is_null(), !score.is_finite());
    }
}

#[test]
fn section_evaluation_keeps_words_after_the_first_low_confidence_word() {
    let v = vocabulary();
    let plan = TextPlan::english(&[" A, B C!"], &v).unwrap();
    let frames = [
        ('-', 0.99),
        ('A', 0.2),
        ('|', 0.99),
        ('B', 0.95),
        ('|', 0.99),
        ('C', 0.9),
        ('-', 0.99),
    ];
    let values = peaked(&v, &frames);
    let emissions = Emissions::new(&values, &v, 0).unwrap();
    let range = section(&plan, frames.len());
    let mut strict_rejections = Vec::new();
    assert_eq!(
        ctc::align_section_observed(&plan, range, &emissions, &mut |rejection| {
            strict_rejections.push(rejection);
        })
        .unwrap_err(),
        CtcError::EvidenceBelowThreshold
    );
    let evaluation = ctc::evaluate_section(&plan, range, &emissions).unwrap();
    assert_eq!(evaluation.rejections, strict_rejections);
    assert_eq!(evaluation.evidence.words.len(), 3);
    assert_eq!(evaluation.evidence.words[2].original, "C");
    assert_eq!(evaluation.evidence.words[2].word_index, 2);
    assert!(evaluation.evidence.words[2].confidence >= ctc::MIN_WORD_CONFIDENCE);
    assert_eq!(
        evaluation
            .evidence
            .words
            .iter()
            .map(|word| (word.word_index, word.sentence_index, word.original.as_str()))
            .collect::<Vec<_>>(),
        vec![(0, 0, "A"), (1, 0, "B"), (2, 0, "C")]
    );
    // An evaluation report cannot bypass the existing publication gate.
    assert_eq!(
        ctc::assemble_subtitle(&plan, &[evaluation.evidence], "en", 1000).unwrap_err(),
        CtcError::EvidenceBelowThreshold
    );
}

#[test]
fn section_evaluation_lists_all_low_words_with_original_sentence_indices() {
    let v = vocabulary();
    let plan = TextPlan::english(&["A B.", " C?"], &v).unwrap();
    let frames = [
        ('-', 0.99),
        ('A', 0.2),
        ('|', 0.99),
        ('B', 0.95),
        ('|', 0.99),
        ('C', 0.3),
        ('-', 0.99),
    ];
    let values = peaked(&v, &frames);
    let emissions = Emissions::new(&values, &v, 0).unwrap();
    let range = section(&plan, frames.len());
    let evaluation = ctc::evaluate_section(&plan, range, &emissions).unwrap();
    assert_eq!(evaluation.evidence.words.len(), plan.words().len());
    assert_eq!(
        evaluation
            .rejections
            .iter()
            .map(|failure| (
                failure.word_index,
                failure.sentence_index,
                failure.predicate
            ))
            .collect::<Vec<_>>(),
        vec![
            (0, 0, ctc::EvidencePredicate::BelowMinimumConfidence),
            (2, 1, ctc::EvidencePredicate::BelowMinimumConfidence),
        ]
    );
    let mut strict_rejections = Vec::new();
    assert_eq!(
        ctc::align_section_observed(&plan, range, &emissions, &mut |rejection| {
            strict_rejections.push(rejection);
        })
        .unwrap_err(),
        CtcError::EvidenceBelowThreshold
    );
    assert_eq!(strict_rejections, evaluation.rejections[..1]);
    for failure in &evaluation.rejections {
        let word = &evaluation.evidence.words[failure.word_index];
        assert_eq!(
            (failure.start_frame, failure.end_frame),
            (word.start_frame, word.end_frame)
        );
        assert_eq!(
            (failure.start_ms, failure.end_ms),
            (word.start_ms, word.end_ms)
        );
        assert_eq!(failure.confidence, Some(word.confidence));
    }
}

#[test]
fn section_evaluation_reliable_success_has_identical_evidence_and_subtitle_bytes() {
    let v = vocabulary();
    let plan = TextPlan::english(&[" A!", "B?"], &v).unwrap();
    let frames = [
        ('-', 0.99),
        ('A', 0.9),
        ('|', 0.99),
        ('B', 0.95),
        ('-', 0.99),
    ];
    let values = peaked(&v, &frames);
    let emissions = Emissions::new(&values, &v, 0).unwrap();
    let range = section(&plan, frames.len());
    let strict = ctc::align_section(&plan, range, &emissions).unwrap();
    let evaluation = ctc::evaluate_section(&plan, range, &emissions).unwrap();
    assert!(evaluation.rejections.is_empty());
    assert_eq!(strict.words, evaluation.evidence.words);
    assert_eq!(strict.section, evaluation.evidence.section);
    assert_eq!(
        strict.path_log_probability,
        evaluation.evidence.path_log_probability
    );
    assert_eq!(
        serde_json::to_vec(&ctc::assemble_subtitle(&plan, &[strict], "en", 1000).unwrap()).unwrap(),
        serde_json::to_vec(
            &ctc::assemble_subtitle(&plan, &[evaluation.evidence], "en", 1000).unwrap()
        )
        .unwrap()
    );
}

#[test]
fn section_evaluation_preserves_complete_word_and_frame_order_across_windows() {
    let v = vocabulary();
    let plan = TextPlan::english(&["A.", "B C!", "D?"], &v).unwrap();
    let frames = [
        vec![('-', 0.99), ('A', 0.95), ('-', 0.99)],
        vec![
            ('-', 0.99),
            ('B', 0.2),
            ('|', 0.99),
            ('C', 0.9),
            ('-', 0.99),
        ],
        vec![('-', 0.99), ('D', 0.95), ('-', 0.99)],
    ];
    let ranges = [
        Section {
            word_start: 0,
            word_end: 1,
            frame_start: 0,
            frame_end: 3,
        },
        Section {
            word_start: 1,
            word_end: 3,
            frame_start: 3,
            frame_end: 8,
        },
        Section {
            word_start: 3,
            word_end: 4,
            frame_start: 8,
            frame_end: 11,
        },
    ];
    let mut reports = Vec::new();
    for (frames, range) in frames.iter().zip(ranges) {
        let values = peaked(&v, frames);
        let emissions = Emissions::new(&values, &v, range.frame_start).unwrap();
        reports.push(ctc::evaluate_section(&plan, range, &emissions).unwrap());
    }
    let words = reports
        .iter()
        .flat_map(|report| &report.evidence.words)
        .collect::<Vec<_>>();
    assert_eq!(words.len(), plan.words().len());
    for (index, (actual, original)) in words.iter().zip(plan.words()).enumerate() {
        assert_eq!(actual.word_index, index);
        assert_eq!(actual.sentence_index, original.sentence_index);
        assert_eq!(actual.original, original.original);
        assert!(actual.start_frame < actual.end_frame);
        assert!(actual.start_ms < actual.end_ms);
    }
    assert!(
        words
            .windows(2)
            .all(|pair| pair[0].end_frame <= pair[1].start_frame
                && pair[0].end_ms <= pair[1].start_ms)
    );
    assert_eq!(reports[1].rejections.len(), 1);
    assert_eq!(reports[1].rejections[0].word_index, 1);
    assert_eq!(reports[1].rejections[0].sentence_index, 1);
    assert_eq!(reports[1].rejections[0].section_frame_start, 3);
    assert_eq!(reports[1].rejections[0].section_frame_end, 8);
    let mut evidence = reports
        .into_iter()
        .map(|report| report.evidence)
        .collect::<Vec<_>>();
    // Even rejected reports remain subject to exact target coverage and ordering.
    evidence[1].words.swap(0, 1);
    assert_eq!(
        ctc::assemble_subtitle(&plan, &evidence, "en", 1000).unwrap_err(),
        CtcError::TargetCoverageMismatch
    );
}

#[test]
fn section_evaluation_hard_invalid_sections_and_impossible_paths_produce_no_report() {
    let v = vocabulary();
    let plan = TextPlan::english(&["A."], &v).unwrap();
    let values = peaked(&v, &[('-', 0.99), ('A', 0.2), ('-', 0.99)]);
    let emissions = Emissions::new(&values, &v, 0).unwrap();
    for invalid in [
        Section {
            word_start: 0,
            word_end: 0,
            frame_start: 0,
            frame_end: 3,
        },
        Section {
            word_start: 0,
            word_end: 2,
            frame_start: 0,
            frame_end: 3,
        },
        Section {
            word_start: 0,
            word_end: 1,
            frame_start: 1,
            frame_end: 3,
        },
        Section {
            word_start: 0,
            word_end: 1,
            frame_start: 0,
            frame_end: 4,
        },
    ] {
        assert_eq!(
            ctc::evaluate_section(&plan, invalid, &emissions).unwrap_err(),
            CtcError::InvalidSection
        );
        assert_eq!(
            ctc::align_section(&plan, invalid, &emissions).unwrap_err(),
            CtcError::InvalidSection
        );
    }
    let alternate = Vocabulary::english(&[
        "-", "|", "B", "A", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P",
        "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z", "'",
    ])
    .unwrap();
    let alternate_values = peaked(&alternate, &[('-', 0.99), ('A', 0.2), ('-', 0.99)]);
    let alternate_emissions = Emissions::new(&alternate_values, &alternate, 0).unwrap();
    assert_eq!(
        ctc::evaluate_section(&plan, section(&plan, 3), &alternate_emissions).unwrap_err(),
        CtcError::InvalidSection
    );
    let repeats = TextPlan::english(&["AA"], &v).unwrap();
    let short = peaked(&v, &[('A', 0.9), ('A', 0.9)]);
    let short = Emissions::new(&short, &v, 0).unwrap();
    assert_eq!(
        ctc::evaluate_section(&repeats, section(&repeats, 2), &short).unwrap_err(),
        CtcError::NoPath
    );
    // Zero probability for a required target remains NoPath, never a low-score candidate.
    let mut impossible = vec![f32::NEG_INFINITY; v.len() * 3];
    for row in impossible.chunks_exact_mut(v.len()) {
        row[0] = 0.0;
    }
    let impossible = Emissions::new(&impossible, &v, 0).unwrap();
    assert_eq!(
        ctc::evaluate_section(&plan, section(&plan, 3), &impossible).unwrap_err(),
        CtcError::NoPath
    );
}

#[test]
fn section_evaluation_cannot_turn_invalid_numeric_inputs_into_candidates() {
    let v = vocabulary();
    let plan = TextPlan::english(&["A"], &v).unwrap();
    for invalid in [f32::NAN, f32::INFINITY, 0.1] {
        let mut values = peaked(&v, &[('A', 0.2)]);
        values[v.token('A').unwrap()] = invalid;
        let result = Emissions::new(&values, &v, 0)
            .and_then(|emissions| ctc::evaluate_section(&plan, section(&plan, 1), &emissions));
        assert_eq!(result.unwrap_err(), CtcError::InvalidEmissions);
    }
    let values = vec![f32::NEG_INFINITY; v.len()];
    let result = Emissions::new(&values, &v, 0)
        .and_then(|emissions| ctc::evaluate_section(&plan, section(&plan, 1), &emissions));
    assert_eq!(result.unwrap_err(), CtcError::InvalidEmissions);
    assert_eq!(
        TextPlan::english(&["unmapped 42"], &v).unwrap_err(),
        CtcError::CharactersNotInModel
    );
}
