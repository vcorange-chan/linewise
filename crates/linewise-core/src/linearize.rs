//! 派生线性字幕轨。原始字幕永不改动；时间重叠不等于正文重复。
//! 重叠簇合为粗 cue，完整保留正文，清空无法保持词序的词级证据。
//! 非法源区间或词戳返回类型化错误，不通过删除正文掩盖错误。
use crate::subtitle::{Subtitle, SubtitleCue};
use crate::validate::{validate_subtitle, ValidationError};

/// 按起点稳定排序，严格重叠的 cue 合并。正文以换行分隔，
/// 不猜测滚动字幕的重复部分，不钳制/伪造词戳。
pub fn linearize(subtitle: &Subtitle) -> Result<Subtitle, Vec<ValidationError>> {
    let mut errors = Vec::new();
    for cue in &subtitle.cues {
        if let Err(mut e) = validate_subtitle(&Subtitle {
            cues: vec![cue.clone()],
            lang: subtitle.lang.clone(),
        }) {
            errors.append(&mut e);
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let mut cues = subtitle.cues.clone();
    cues.sort_by_key(|cue| cue.start_ms);
    let mut out: Vec<SubtitleCue> = Vec::with_capacity(cues.len());
    for cue in cues {
        if let Some(previous) = out.last_mut() {
            if cue.start_ms < previous.end_ms {
                previous.end_ms = previous.end_ms.max(cue.end_ms);
                previous.end_estimated |= cue.end_estimated;
                previous.text.push('\n');
                previous.text.push_str(&cue.text);
                previous.words.clear();
                continue;
            }
        }
        out.push(cue);
    }
    let linear = Subtitle {
        cues: out,
        lang: subtitle.lang.clone(),
    };
    validate_subtitle(&linear)?;
    Ok(linear)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{segment_cues, WordSpan};
    fn cue(id: u64, start_ms: u64, end_ms: u64, text: &str) -> SubtitleCue {
        SubtitleCue {
            end_estimated: false,
            id,
            start_ms,
            end_ms,
            text: text.into(),
            words: vec![],
        }
    }
    fn track(cues: Vec<SubtitleCue>) -> Subtitle {
        Subtitle {
            cues,
            lang: "en".into(),
        }
    }

    #[test]
    fn contained_and_rolling_captions_keep_all_source_text() {
        for cues in [
            vec![cue(1, 0, 2000, "长句"), cue(2, 500, 1500, "另一段正文")],
            vec![
                cue(1, 0, 2000, "hello world"),
                cue(2, 500, 2500, "world again"),
            ],
        ] {
            let raw = track(cues);
            let before = raw.clone();
            let linear = linearize(&raw).unwrap();
            assert_eq!(raw, before);
            assert_eq!(linear.cues.len(), 1);
            assert_eq!(
                linear.cues[0].text,
                format!("{}\n{}", raw.cues[0].text, raw.cues[1].text)
            );
            assert!(validate_subtitle(&linear).is_ok());
            let sentences = segment_cues(&linear.cues, &[vec![0]]).unwrap();
            assert_eq!(sentences[0].raw_text, linear.cues[0].text);
        }
    }
    #[test]
    fn sorted_non_overlapping_and_empty_tracks_remain_valid() {
        let raw = track(vec![cue(2, 1000, 2000, "b"), cue(1, 0, 1000, "a")]);
        let linear = linearize(&raw).unwrap();
        assert_eq!(
            linear.cues.iter().map(|c| c.id).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert!(linearize(&track(vec![])).unwrap().cues.is_empty());
    }
    #[test]
    fn invalid_word_evidence_is_rejected_without_fabricating_precision() {
        for ranges in [vec![(20, 10)], vec![(0, 80), (70, 90)], vec![(0, 101)]] {
            let mut c = cue(1, 0, 100, "hello world");
            c.words = ranges
                .into_iter()
                .map(|(start_ms, end_ms)| WordSpan {
                    start_ms,
                    end_ms,
                    text: "word".into(),
                    confidence: Some(1.0),
                })
                .collect();
            assert!(linearize(&track(vec![c])).is_err());
        }
        assert!(linearize(&track(vec![cue(1, 100, 50, "keep me for diagnosis")])).is_err());
    }
    #[test]
    fn merged_cue_does_not_claim_word_precision() {
        let mut a = cue(1, 0, 1000, "hello");
        a.words.push(WordSpan {
            start_ms: 0,
            end_ms: 1000,
            text: "hello".into(),
            confidence: Some(1.0),
        });
        let result = linearize(&track(vec![a, cue(2, 500, 1500, "world")])).unwrap();
        assert_eq!((result.cues[0].start_ms, result.cues[0].end_ms), (0, 1500));
        assert!(result.cues[0].words.is_empty());
    }
}
