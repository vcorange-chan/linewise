//! Shared, pure coarse projection of saved cue evidence. The duration must be
//! the actual recorded clip bound, never a vendor duration or a word point.
use linewise_core::{Subtitle, SubtitleCue};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct BoundedAsrProjection {
    #[serde(flatten)]
    pub subtitle: Subtitle,
    pub timing_degradations: Vec<BoundedTimingDegradation>,
}
#[derive(Debug, Serialize)]
pub struct BoundedTimingDegradation {
    pub cue_id: u64,
    pub code: &'static str,
}

/// Keep every text byte and independently valid word. A zero-width cue is not
/// given a word duration: merge it with real neighboring cues, bounded by the
/// actual recording at either edge. No filesystem, credentials or dispatch.
pub fn retain_zero_width_cues_within_duration(
    subtitle: Subtitle,
    duration_ms: u64,
) -> Result<BoundedAsrProjection, String> {
    if duration_ms == 0 || duration_ms > 14_400_000 {
        return Err("asr.invalid_recorded_duration".into());
    }
    let cues = subtitle.cues;
    for (index, cue) in cues.iter().enumerate() {
        if cue.start_ms > cue.end_ms
            || cue.end_ms > duration_ms
            || (index > 0 && cue.start_ms < cues[index - 1].end_ms)
        {
            return Err("asr.invalid_timing".into());
        }
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut cursor = 0;
    while cursor < cues.len() {
        if cues[cursor].start_ms < cues[cursor].end_ms {
            cursor += 1;
            continue;
        }
        let first = cursor;
        while cursor < cues.len() && cues[cursor].start_ms == cues[cursor].end_ms {
            cursor += 1;
        }
        let left = first.saturating_sub(1);
        let right = cursor.min(cues.len() - 1);
        if let Some(last) = ranges.last_mut().filter(|last| left <= last.1) {
            last.1 = right;
        } else {
            ranges.push((left, right));
        }
    }
    let mut output = Vec::with_capacity(cues.len());
    let mut timing_degradations = Vec::new();
    let mut input = cues.into_iter().enumerate().peekable();
    for (first, last) in ranges {
        while input.peek().is_some_and(|(index, _)| *index < first) {
            output.push(input.next().expect("peeked cue").1);
        }
        let mut coarse: SubtitleCue = input.next().ok_or("asr.invalid_timing")?.1;
        let starts_with_zero = coarse.start_ms == coarse.end_ms;
        let mut ends_with_zero = starts_with_zero;
        while input.peek().is_some_and(|(index, _)| *index <= last) {
            let next = input.next().expect("peeked cue").1;
            ends_with_zero = next.start_ms == next.end_ms;
            coarse.end_ms = next.end_ms;
            coarse.text.push_str(&next.text);
            coarse.words.extend(next.words);
        }
        if first == 0 && starts_with_zero {
            coarse.start_ms = 0;
        }
        if input.peek().is_none() && ends_with_zero {
            coarse.end_ms = duration_ms;
        }
        if coarse.start_ms >= coarse.end_ms {
            return Err("asr.invalid_timing".into());
        }
        coarse.words = linewise_core::timing::reliable_word_evidence_within_cue(
            coarse.start_ms,
            coarse.end_ms,
            coarse.words.into_iter().map(Some),
        );
        coarse.end_estimated = true;
        timing_degradations.push(BoundedTimingDegradation {
            cue_id: coarse.id,
            code: "asr.zero_width_segment_retained",
        });
        output.push(coarse);
    }
    output.extend(input.map(|(_, cue)| cue));
    let subtitle = Subtitle {
        cues: output,
        lang: subtitle.lang,
    };
    linewise_core::validate_subtitle(&subtitle).map_err(|_| "asr.invalid_timing")?;
    Ok(BoundedAsrProjection {
        subtitle,
        timing_degradations,
    })
}
