//! Public shared-parser tests. No HTML renderer or platform-side preprocessing.
use linewise_core::{decode_bytes, linearize, parse_cues, Subtitle, SubtitleFormat};

#[path = "../src/webvtt_entities.rs"]
mod entity_fixture;

fn text(payload: &str) -> String {
    let source = format!("WEBVTT\n\n00:00:01.000 --> 00:00:03.000\n{payload}\n");
    let cues = parse_cues(SubtitleFormat::Vtt, &source);
    assert_eq!(cues.len(), 1);
    assert_eq!((cues[0].start_ms, cues[0].end_ms), (1000, 3000));
    assert!(cues[0].words.is_empty());
    cues[0].text.clone()
}

#[test]
fn voices_nested_classes_languages_and_ruby_keep_text_in_original_order() {
    assert_eq!(
        text("<v 李 老师 English speaker><b.bold><i>你好</i></b> <u>class</u></v>"),
        "你好 class"
    );
    assert_eq!(
        text("<c.red.bg_blue><lang en-US>Hello\nworld</lang></c>"),
        "Hello\nworld"
    );
    // DOM textContent projection, not chapter-title extraction: rt text is
    // meaningful annotation and stays in order without invented separators.
    assert_eq!(
        text("<ruby>漢<rt>kan</rt>字<rt>ji</rt></ruby>"),
        "漢kan字ji"
    );
    assert_eq!(
        text("<v 中文 含空格>plain unclosed voice"),
        "plain unclosed voice"
    );
}

#[test]
fn timestamps_do_not_become_words_or_invent_a_new_time_axis() {
    assert_eq!(text("<00:+1:01.000>"), "<00:+1:01.000>");
    assert_eq!(
        text("one <00:01.500>two <00:00:02.000>three"),
        "one two three"
    );
    assert_eq!(
        text("<00:65.000> <1:01.000> <00:01.00>"),
        "<00:65.000> <1:01.000> <00:01.00>"
    );
    assert_eq!(text("<00:é000> <00:中00>"), "<00:é000> <00:中00>");
}

#[test]
fn named_numeric_and_multi_codepoint_references_decode_exactly_once() {
    assert_eq!(
        text("&lt;b&gt; &amp;lt; &quot; &apos; &nbsp; &lrm;&rlm;"),
        "<b> &lt; \" ' \u{a0} \u{200e}\u{200f}"
    );
    assert_eq!(
        text("&alpha; &NotEqualTilde; &#20013;&#x6587; &#128512;"),
        "α ≂\u{338} 中文 😀"
    );
    assert_eq!(
        text("&notit; &copy &unknown; &#; &#x;"),
        "¬it; © &unknown; &#; &#x;"
    );
    assert_eq!(
        text("&#0; &#xD800; &#x110000; &#999999999999999999999; &#128;"),
        "� � � � €"
    );
    assert_eq!(text("a&#10;b&#xA0;c"), "a\nb\u{a0}c");
}

#[test]
fn unknown_and_malformed_angle_brackets_are_literal_not_html_sanitized() {
    let literal = "x < y > z <数学> <x+y> <div>literal</div> <B>UPPER</B> <b = c> <c.>";
    assert_eq!(text(literal), literal);
    assert_eq!(
        text("before <v missing closer\nafter <x"),
        "before <v missing closer\nafter <x"
    );
    assert_eq!(text("<<b>hello</b>>"), "<hello>");
    assert_eq!(text("&lt;v speaker&gt;literal"), "<v speaker>literal");
}

#[test]
fn note_style_region_isolation_empty_visible_cues_and_other_formats() {
    let source = "WEBVTT\n\nNOTE comment\n00:00:01.000 --> 00:00:02.000\n<v private>ignore\n\nSTYLE\n::cue {color:red}\n\nREGION\nid:somewhere\n\nNOTEworthy-id\n00:00:02.000 --> 00:00:03.000\n<v visible>kept\n\n00:00:03.000 --> 00:00:04.000\n<v speaker><b> </b></v>\n\n00:00:04.000 --> 00:00:05.000\nNOTE is literal inside payload\n";
    let cues = parse_cues(SubtitleFormat::Vtt, source);
    assert_eq!(cues.len(), 2);
    assert_eq!(cues[0].text, "kept");
    assert_eq!(cues[1].text, "NOTE is literal inside payload");
    assert_eq!((cues[0].id, cues[1].id), (0, 1));
    assert_eq!(
        parse_cues(
            SubtitleFormat::Srt,
            "1\n00:00:01,000 --> 00:00:02,000\n<v speaker>literal"
        )[0]
        .text,
        "<v speaker>literal"
    );
}

#[test]
fn complete_official_named_reference_table_is_sorted_unique_and_decodes() {
    assert_eq!(entity_fixture::NAMED.len(), 2231);
    assert!(entity_fixture::NAMED
        .windows(2)
        .all(|rows| rows[0].0 < rows[1].0));
    assert_eq!(
        entity_fixture::NAMED
            .iter()
            .map(|(name, _)| name.len())
            .max(),
        Some(entity_fixture::MAX_NAME_BYTES)
    );
    for &(name, value) in entity_fixture::NAMED {
        assert_eq!(
            text(&format!("prefix &{name} suffix")),
            format!("prefix {value} suffix"),
            "{name}"
        );
    }
}

#[test]
fn repeated_unterminated_markup_and_ampersands_keep_complete_unicode_text() {
    let payload = format!(
        "{}{}尾部",
        "<未知".repeat(20_000),
        "&unknown".repeat(20_000)
    );
    assert_eq!(text(&payload), payload);
}

/// Explicit real-file evidence tool, never reads Downloads during normal tests.
/// Inputs/receipt directory must be supplied by this local validation run.
#[test]
#[ignore = "explicit private VTT input paths and workspace proof directory required"]
fn actual_vtt_files_parse_and_linearize_without_platform_precleaning() {
    use linewise_core::cachekey::content_hash;
    use std::{io::Write, path::PathBuf};
    let inputs: Vec<PathBuf> =
        serde_json::from_str(&std::env::var("LINEWISE_VTT_INPUTS_JSON").unwrap()).unwrap();
    let proof = PathBuf::from(std::env::var_os("LINEWISE_VTT_PROOF_DIR").unwrap());
    std::fs::create_dir_all(&proof).unwrap();
    let mut receipts = Vec::new();
    for path in inputs {
        let bytes = std::fs::read(&path).unwrap();
        let source_hash = content_hash(&bytes);
        let copy = proof.join(format!("{source_hash}.vtt"));
        match std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&copy)
        {
            Ok(mut owned) => {
                owned.write_all(&bytes).unwrap();
                owned.sync_all().unwrap();
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                assert_eq!(std::fs::read(&copy).unwrap(), bytes)
            }
            Err(error) => panic!("cannot preserve proof input: {error}"),
        }
        let (decoded, encoding) = decode_bytes(&bytes);
        let raw = Subtitle {
            lang: "en".into(),
            cues: parse_cues(SubtitleFormat::Vtt, &decoded),
        };
        assert!(!raw.cues.is_empty());
        let timed = decoded
            .lines()
            .filter(|line| line.contains(" --> "))
            .count();
        assert_eq!(raw.cues.len(), timed);
        let derived = linearize(&raw).unwrap();
        assert_eq!(
            derived.cues, raw.cues,
            "these actual source files contain no overlapping cues"
        );
        let voice_tags = decoded.matches("<v ").count();
        let remaining = raw
            .cues
            .iter()
            .map(|cue| cue.text.matches("<v ").count())
            .sum::<usize>();
        assert_eq!(voice_tags, raw.cues.len());
        assert_eq!(remaining, 0);
        let first = &raw.cues.first().unwrap().text;
        let last = &raw.cues.last().unwrap().text;
        println!(
            "{}: cues={} first={:?} last={:?}",
            path.file_name().unwrap().to_string_lossy(),
            raw.cues.len(),
            first,
            last
        );
        let transcript = raw
            .cues
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        receipts.push(serde_json::json!({
            "source_name": path.file_name().unwrap().to_string_lossy(),
            "source_sha256": source_hash, "source_bytes": bytes.len(), "encoding": encoding,
            "raw_cues": raw.cues.len(), "linear_cues": derived.cues.len(),
            "first_start_ms": raw.cues.first().unwrap().start_ms,
            "last_end_ms": raw.cues.last().unwrap().end_ms,
            "source_voice_tags": voice_tags, "remaining_voice_tags": remaining,
            "visible_transcript_sha256": content_hash(transcript.as_bytes()),
            "first_cue_sha256": content_hash(first.as_bytes()), "last_cue_sha256": content_hash(last.as_bytes()),
            "immutable_target_name": copy.file_name().unwrap().to_string_lossy()
        }));
    }
    let receipt = serde_json::json!({
        "scope": "actual original VTT bytes through shared Rust decode/parse/linearize; no ASR, LLM, queue, GUI or model-quality claim",
        "reference": "https://www.w3.org/TR/2026/CRD-webvtt1-20260520/#webvtt-cue-text-parsing-rules",
        "ruby_projection": "DOM textContent order including rt; no invented separators",
        "files": receipts
    });
    std::fs::write(
        proof.join("receipt.json"),
        serde_json::to_vec_pretty(&receipt).unwrap(),
    )
    .unwrap();
}
