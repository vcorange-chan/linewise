#![cfg(feature = "http")]
use linewise_core::{cachekey::content_hash, Subtitle};
use linewise_providers::{
    cloud_asr::{cloud_asr_provider, CloudAsrConfig, CloudAsrKind},
    config::{Secret, SecretResolver},
    transport::RawProvider,
    ProviderError,
};
use serde_json::{json, Value};
use std::sync::Arc;

struct DecodeOnly;
impl SecretResolver for DecodeOnly {
    fn resolve(&self, _: &str) -> Result<Secret, ProviderError> {
        panic!("pure saved-original decoder must not resolve credentials")
    }
}
fn provider(kind: CloudAsrKind) -> Arc<dyn RawProvider> {
    cloud_asr_provider(
        CloudAsrConfig {
            provider: kind,
            endpoint: "https://example.invalid/saved-only".into(),
            model: match kind {
                CloudAsrKind::ElevenLabs => "scribe_v2",
                CloudAsrKind::OpenAiWhisper => "whisper-1",
                _ => "bigmodel",
            }
            .into(),
            credential_ref: "no-credential-access".into(),
            timeout_ms: 1000,
        },
        Arc::new(DecodeOnly),
    )
    .unwrap()
}
fn request() -> Vec<u8> {
    serde_json::to_vec(&json!({"operation":"transcribe_audio",
        "audio_path":"absent-audio.wav", "source_hash":"a".repeat(64), "language":"en-US"}))
    .unwrap()
}
fn eleven(parts: &[(&str, f64, f64)]) -> Vec<u8> {
    let mut words = Vec::new();
    for (i, (text, start, end)) in parts.iter().enumerate() {
        if i > 0 {
            words.push(json!({"text":" ", "start":start, "end":start, "type":"spacing"}));
        }
        words.push(json!({"text":text, "start":start, "end":end, "type":"word"}));
    }
    serde_json::to_vec(&json!({"language_code":"eng", "text":parts.iter().map(|p|p.0).collect::<Vec<_>>().join(" "),
        "words":words, "audio_duration_secs":999999.0})).unwrap()
}
fn bounded(p: &dyn RawProvider, raw: &[u8], duration: u64) -> Value {
    let bytes = p
        .decode_response_for_recorded_duration(&request(), raw, duration)
        .unwrap();
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    let subtitle: Subtitle = serde_json::from_slice(&bytes).unwrap();
    linewise_core::validate_subtitle(&subtitle).unwrap();
    v
}
fn text(v: &Value) -> String {
    v["cues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["text"].as_str().unwrap())
        .collect()
}
#[test]
fn bounded_tail_keeps_full_text_good_word_and_actual_recorded_end() {
    let p = provider(CloudAsrKind::ElevenLabs);
    let raw = eleven(&[("good", 0.2, 0.5), ("tail", 0.9, 0.9)]);
    assert_eq!(
        p.decode_response_for(&request(), &raw).unwrap_err(),
        "asr.invalid_timing"
    );
    let original_hash = content_hash(&raw);
    let identity = p.identity().to_owned();
    let v = bounded(p.as_ref(), &raw, 1000);
    assert_eq!(text(&v), "good tail");
    assert_eq!(v["cues"].as_array().unwrap().len(), 1);
    assert_eq!(
        (
            v["cues"][0]["start_ms"].as_u64(),
            v["cues"][0]["end_ms"].as_u64()
        ),
        (Some(200), Some(1000))
    );
    assert_eq!(v["cues"][0]["end_estimated"], true);
    assert_eq!(v["cues"][0]["words"].as_array().unwrap().len(), 1);
    assert_eq!(v["cues"][0]["words"][0]["text"], "good");
    assert_eq!(v["cues"][0]["words"][0]["end_ms"], 500);
    assert_eq!(
        v["timing_degradations"][0]["code"],
        "asr.zero_width_segment_retained"
    );
    assert_eq!(content_hash(&raw), original_hash);
    assert_eq!(p.identity(), identity);
    // The opt-in projection never changes the old direct decoder.
    assert!(p.decode_response_for(&request(), &raw).is_err());
}
#[test]
fn bounded_leading_zero_keeps_text_and_right_word_without_invented_word_clock() {
    let p = provider(CloudAsrKind::ElevenLabs);
    let v = bounded(
        p.as_ref(),
        &eleven(&[("head", 0.1, 0.1), ("right", 0.3, 0.8)]),
        1000,
    );
    assert_eq!(text(&v), "head right");
    assert_eq!(v["cues"][0]["start_ms"], 0);
    assert_eq!(v["cues"][0]["end_ms"], 800);
    assert_eq!(v["cues"][0]["words"].as_array().unwrap().len(), 1);
    assert_eq!(v["cues"][0]["words"][0]["start_ms"], 300);
}
#[test]
fn bounded_all_zero_retains_every_text_byte_as_recording_envelope_without_words() {
    let p = provider(CloudAsrKind::ElevenLabs);
    let v = bounded(
        p.as_ref(),
        &eleven(&[("all", 0.1, 0.1), ("text", 0.9, 0.9)]),
        1000,
    );
    assert_eq!(text(&v), "all text");
    assert_eq!(v["cues"][0]["start_ms"], 0);
    assert_eq!(v["cues"][0]["end_ms"], 1000);
    assert!(v["cues"][0]["words"].as_array().unwrap().is_empty());
}
#[test]
fn bounded_requires_actual_duration_and_rejects_basic_invalid_ranges() {
    let p = provider(CloudAsrKind::ElevenLabs);
    let raw = eleven(&[("good", 0.1, 0.3), ("tail", 0.8, 0.8)]);
    assert_eq!(
        p.decode_response_for_recorded_duration(&request(), &raw, 0)
            .unwrap_err(),
        "asr.invalid_recorded_duration"
    );
    assert!(p
        .decode_response_for_recorded_duration(&request(), &raw, 700)
        .is_err());
    assert!(p
        .decode_response_for_recorded_duration(&request(), &raw, 14_400_001)
        .is_err());
    for parts in [
        vec![("bad", 0.4, 0.3), ("tail", 0.9, 0.9)],
        vec![("bad", -0.1, 0.3), ("tail", 0.9, 0.9)],
        vec![
            ("left", 0.1, 0.6),
            ("overlap", 0.5, 0.8),
            ("tail", 0.9, 0.9),
        ],
    ] {
        assert!(p
            .decode_response_for_recorded_duration(&request(), &eleven(&parts), 1000)
            .is_err());
    }
}
#[test]
fn bounded_valid_and_historical_strict_decoding_bytes_remain_identical() {
    let p = provider(CloudAsrKind::ElevenLabs);
    let raw = eleven(&[("good", 0.1, 0.3), ("right", 0.5, 0.8)]);
    let old = p.decode_response_for(&request(), &raw).unwrap();
    assert_eq!(
        p.decode_response_for_recorded_duration(&request(), &raw, 1000)
            .unwrap(),
        old
    );
    let strict = p.historical_response_versions().into_iter().next().unwrap();
    let bad = eleven(&[("good", 0.1, 0.3), ("tail", 0.9, 0.9)]);
    assert!(strict
        .decode_response_for_recorded_duration(&request(), &bad, 1000)
        .is_err());
    assert_eq!(
        strict.decode_response_for(&request(), &raw).unwrap(),
        strict
            .decode_response_for_recorded_duration(&request(), &raw, 1000)
            .unwrap()
    );
}
#[test]
fn bounded_shared_helper_covers_openai_and_doubao_zero_cue_envelopes() {
    for kind in [CloudAsrKind::OpenAiWhisper, CloudAsrKind::DoubaoFileFlash] {
        let raw = match kind {
            CloudAsrKind::OpenAiWhisper => serde_json::to_vec(&json!({"language":"english",
                "text":"good tail", "segments":[{"start":0.1,"end":0.3,"text":"good "},{"start":0.9,"end":0.9,"text":"tail"}],
                "words":[{"word":"good","start":0.1,"end":0.3},{"word":"tail","start":0.9,"end":0.9}]})).unwrap(),
            _ => serde_json::to_vec(&json!({"result":{"text":"good tail","utterances":[
                {"start_time":100,"end_time":300,"text":"good ","words":[{"text":"good","start_time":100,"end_time":300}]},
                {"start_time":900,"end_time":900,"text":"tail","words":[{"text":"tail","start_time":900,"end_time":900}]}]}})).unwrap(),
        };
        let p = provider(kind);
        assert!(p.decode_response_for(&request(), &raw).is_err());
        let v = bounded(p.as_ref(), &raw, 1000);
        assert_eq!(text(&v), "good tail");
        assert_eq!(v["cues"][0]["end_ms"], 1000);
        assert_eq!(v["cues"][0]["words"][0]["text"], "good");
    }
}
#[test]
fn bounded_shared_anchor_ranges_merge_once_without_duplicate_or_lost_text() {
    let p = provider(CloudAsrKind::ElevenLabs);
    let raw = eleven(&[("head", 0.1, 0.1), ("middle", 0.2, 0.5), ("tail", 0.9, 0.9)]);
    let v = bounded(p.as_ref(), &raw, 1000);
    assert_eq!(text(&v), "head middle tail");
    assert_eq!(v["cues"].as_array().unwrap().len(), 1);
    assert_eq!(v["timing_degradations"].as_array().unwrap().len(), 1);
    assert_eq!(v["cues"][0]["words"].as_array().unwrap().len(), 1);
}
#[test]
#[ignore = "requires explicit private saved-original fixture; never sends audio"]
fn bounded_saved_course3_sixth_original_replays_without_audio_or_credentials() {
    let path = std::env::var_os("LINEWISE_ASR_SAVED_REPLAY")
        .expect("explicit saved-original fixture path");
    let raw = std::fs::read(path).unwrap();
    assert_eq!(
        content_hash(&raw),
        "56b5feab606119e9d862048a977971d8b6af257eec403c63b05bd0c6cb324202"
    );
    let original: Value = serde_json::from_slice(&raw).unwrap();
    let p = provider(CloudAsrKind::ElevenLabs);
    assert_eq!(
        p.decode_response_for(&request(), &raw).unwrap_err(),
        "asr.invalid_timing"
    );
    let v = bounded(p.as_ref(), &raw, 600_000);
    assert_eq!(text(&v), original["text"].as_str().unwrap());
    let subtitle: Subtitle = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(
        subtitle.cues.iter().map(|c| c.words.len()).sum::<usize>(),
        1871
    );
    assert_eq!(v["timing_degradations"].as_array().unwrap().len(), 3);
    let last = subtitle.cues.last().unwrap();
    assert_eq!((last.start_ms, last.end_ms), (599_808, 600_000));
    assert_eq!(
        (last.words[0].start_ms, last.words[0].end_ms),
        (599_808, 599_928)
    );
}
