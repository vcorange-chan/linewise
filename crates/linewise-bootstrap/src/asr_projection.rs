//! Projection of complete native segment evidence; never a new inference or
//! replacement raw response. Zero-width text may join reliable neighbours;
//! completed text with an overrun retains the trusted PCM window as a coarse block.
use super::{ChunkError, ChunkProjection, TimingDegradation};
use linewise_core::{asr_chunks::AsrChunkWindow, Subtitle, SubtitleCue};
use serde::Deserialize;

pub(super) const ZERO_WIDTH_RETAINED: &str = "asr.zero_width_segment_retained";
pub(super) const COARSE_WINDOW_RETAINED: &str = "asr.segment_timing_coarse_window";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    language: String,
    runtime: Runtime,
    failed_projection: Failure,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Runtime {
    complete: bool,
    #[serde(rename = "cancelled_after_completion")]
    _cancelled_after_completion: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Failure {
    version: u32,
    code: String,
    engine_segments: Vec<OriginalSegment>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OriginalSegment {
    index: u64,
    t0_10ms: i64,
    t1_10ms: i64,
    text_bytes_hex: String,
}
struct Segment {
    index: u64,
    start: u64,
    end: u64,
    text: String,
}
fn invalid() -> ChunkError {
    ChunkError::Invalid("invalid native failed-projection evidence")
}
fn text(hex: &str) -> Result<String, ChunkError> {
    if !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let bytes: Result<Vec<_>, _> = hex
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| invalid())?, 16)
                .map_err(|_| invalid())
        })
        .collect();
    String::from_utf8(bytes?).map_err(|_| invalid())
}

pub(super) fn project(
    raw: &[u8],
    window: &AsrChunkWindow,
    sample_rate: u32,
) -> Result<ChunkProjection, ChunkError> {
    let response: Response = serde_json::from_slice(raw).map_err(|_| invalid())?;
    if !response.runtime.complete
        || response.failed_projection.version != 1
        || response.failed_projection.code != "invalid_segment_evidence"
        || response.language.is_empty()
        || response.failed_projection.engine_segments.is_empty()
    {
        return Err(invalid());
    }
    let frames = window
        .end_frame
        .checked_sub(window.start_frame)
        .ok_or_else(invalid)?;
    if frames == 0 || sample_rate == 0 { return Err(invalid()); }
    let mut previous = 0;
    let mut beyond_window = false;
    let mut segments = Vec::new();
    for (index, original) in response
        .failed_projection
        .engine_segments
        .into_iter()
        .enumerate()
    {
        let start = u64::try_from(original.t0_10ms)
            .ok()
            .and_then(|v| v.checked_mul(10))
            .ok_or_else(invalid)?;
        let end = u64::try_from(original.t1_10ms)
            .ok()
            .and_then(|v| v.checked_mul(10))
            .ok_or_else(invalid)?;
        if original.index != index as u64
            || start > end
            || start < previous
        {
            return Err(invalid());
        }
        beyond_window |= u128::from(end) * u128::from(sample_rate) > u128::from(frames) * 1000;
        let text = text(&original.text_bytes_hex)?;
        previous = end;
        segments.push(Segment {
            index: original.index,
            start,
            end,
            text,
        });
    }
    if beyond_window {
        // The worker completed and preserved all original UTF-8 text, while its
        // segment clocks do not fit the verified PCM slice. Keep the slice as a
        // coarse unit, not a clamped claim of exact segment/word alignment.
        let text: String = segments.iter().map(|s| s.text.as_str()).collect();
        if text.trim().is_empty() { return Err(invalid()); }
        let duration = ((u128::from(frames) * 1000 + u128::from(sample_rate / 2))
            / u128::from(sample_rate)) as u64;
        if duration == 0 { return Err(invalid()); }
        return Ok(ChunkProjection {
            subtitle: Subtitle { lang: response.language, cues: vec![SubtitleCue {
                id: 0, start_ms: 0, end_ms: duration, end_estimated: true, text, words: vec![],
            }]},
            timing_degradations: vec![TimingDegradation { cue_id: 0, code: COARSE_WINDOW_RETAINED.into() }],
        });
    }
    let positive = |s: &Segment| s.start < s.end && !s.text.is_empty();
    let mut groups: Vec<(usize, usize)> = Vec::new();
    for (index, segment) in segments.iter().enumerate() {
        if segment.start != segment.end || segment.text.is_empty() {
            continue;
        }
        let left = segments[..index].iter().rposition(positive);
        let right = segments[index + 1..]
            .iter()
            .position(positive)
            .map(|i| index + 1 + i);
        let (first, last) = match (left, right) {
            (Some(left), Some(right)) => (left, right),
            (None, Some(right)) if segment.start == segments[right].start => (0, right),
            (Some(left), None) if segment.end == segments[left].end => (left, segments.len() - 1),
            _ => return Err(invalid()),
        };
        if let Some(old) = groups.last_mut().filter(|old| first <= old.1) {
            old.1 = old.1.max(last);
        } else {
            groups.push((first, last));
        }
    }
    if groups.is_empty() {
        return Err(invalid());
    }
    let mut cues = Vec::new();
    let mut timing_degradations = Vec::new();
    let mut index = 0;
    let mut group = 0;
    while index < segments.len() {
        let segment = &segments[index];
        if groups.get(group).is_some_and(|(first, _)| *first == index) {
            let (_, last) = groups[group];
            let text = segments[index..=last]
                .iter()
                .map(|s| s.text.as_str())
                .collect();
            cues.push(SubtitleCue {
                id: segment.index,
                start_ms: segment.start,
                end_ms: segments[last].end,
                end_estimated: false,
                text,
                words: Vec::new(),
            });
            timing_degradations.push(TimingDegradation {
                cue_id: segment.index,
                code: ZERO_WIDTH_RETAINED.into(),
            });
            index = last + 1;
            group += 1;
        } else {
            if !segment.text.is_empty() {
                cues.push(SubtitleCue {
                    id: segment.index,
                    start_ms: segment.start,
                    end_ms: segment.end,
                    end_estimated: false,
                    text: segment.text.clone(),
                    words: Vec::new(),
                });
            }
            index += 1;
        }
    }
    let subtitle = Subtitle {
        lang: response.language,
        cues,
    };
    linewise_core::validate_subtitle(&subtitle).map_err(|_| invalid())?;
    Ok(ChunkProjection {
        subtitle,
        timing_degradations,
    })
}
