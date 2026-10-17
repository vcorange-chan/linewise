//! 脏字幕线性化（04-业务逻辑 §1 前置预处理、05-工作流程「脏字幕线性化」、
//! 08-术语表「脏字幕线性化」；13-测试与夹具 §1.2 夹具的实现载体）。
//!
//! 字幕解析/ASR 自动字幕（时间戳重叠、无标点、跨句交织）必须先线性化
//! 才能切句：[`crate::validate::validate_subtitle`] 对重叠/乱序 cue 直接
//! 拒绝，[`linearize`] 即该前置条件的产出方。跨句交织的语义重组归工序 1
//! LLM 分组，不在此层。
//!
//! 无损边界（文档化）：按 start 稳定排序重建线性序列；部分重叠的 cue
//! 钳制起点到前一 cue 末尾（文本不动）；**完全被前 cue 覆盖（或区间为
//! 空/倒挂）的 cue 被去除**——其时间轴在线性序列中不可表达，保留只会
//! 产出零时长非法 cue（04 §1「去重叠 cue」）。词戳随 cue 钳制：越出
//! 新区间的词戳去除、跨界词戳起点钳制（单调性保持：钳制为保序映射）。

use crate::subtitle::{Subtitle, SubtitleCue};

/// 脏字幕线性化：去重叠 cue、按时间重建线性序列。
///
/// - 按 `start_ms` 稳定排序（同 start 保持原相对序）；
/// - 顺序钳制重叠：`start < 前一保留 cue 的 end` 时钳到该 end；
/// - 钳制后 `start >= end`（完全被覆盖/空区间/倒挂）的 cue 去除；
/// - 词戳：`end <= cue 新 start` 的去除，其余 `start` 钳到新 start。
///
/// 产出满足 [`crate::validate::validate_subtitle`] 的时间轴规则
/// （单调不重叠、非空区间、词戳在 cue 内按序）。不修改任何文本。
pub fn linearize(subtitle: &Subtitle) -> Subtitle {
    let mut cues: Vec<SubtitleCue> = subtitle.cues.clone();
    cues.sort_by_key(|cue| cue.start_ms); // 稳定排序：同 start 保原序

    let mut out: Vec<SubtitleCue> = Vec::with_capacity(cues.len());
    let mut prev_end: Option<u64> = None;
    for mut cue in cues {
        if let Some(previous) = prev_end {
            if cue.start_ms < previous {
                cue.start_ms = previous;
                clamp_words_to_cue_start(&mut cue, previous);
            }
        }
        if cue.start_ms >= cue.end_ms {
            continue; // 完全被覆盖／空区间／倒挂：线性序列不可表达，去除
        }
        prev_end = Some(prev_end.map_or(cue.end_ms, |previous| previous.max(cue.end_ms)));
        out.push(cue);
    }
    Subtitle {
        cues: out,
        lang: subtitle.lang.clone(),
    }
}

/// 词戳钳制到 cue 新起点：越出（end <= 新 start）的去除，跨界的起点
/// 钳到新 start（钳制为保序映射，词序单调性不破坏；变为空区间的词戳
/// 已被「end <= 新 start」分支覆盖，不会产出零时长词戳）。
fn clamp_words_to_cue_start(cue: &mut SubtitleCue, new_start: u64) {
    cue.words.retain(|word| word.end_ms > new_start);
    for word in &mut cue.words {
        if word.start_ms < new_start {
            word.start_ms = new_start;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timing::WordSpan;
    use crate::validate::validate_subtitle;

    fn cue(id: u64, start_ms: u64, end_ms: u64, text: &str) -> SubtitleCue {
        SubtitleCue {
            id,
            start_ms,
            end_ms,
            text: text.to_string(),
            words: Vec::new(),
        }
    }

    fn track(cues: Vec<SubtitleCue>) -> Subtitle {
        Subtitle {
            cues,
            lang: "zh-CN".to_string(),
        }
    }

    #[test]
    fn already_linear_track_passes_through_unchanged() {
        let subtitle = track(vec![
            cue(1, 0, 1000, "a"),
            cue(2, 1000, 2000, "b"),
            cue(3, 2000, 3000, "c"),
        ]);
        let linear = linearize(&subtitle);
        assert_eq!(linear, subtitle);
        assert!(validate_subtitle(&linear).is_ok());
    }

    #[test]
    fn out_of_order_cues_are_sorted_by_start() {
        // 按时间重建线性序列：乱序输入排序后仍连续有效
        let subtitle = track(vec![
            cue(2, 1000, 2000, "b"),
            cue(1, 0, 1000, "a"),
            cue(3, 2000, 3000, "c"),
        ]);
        let linear = linearize(&subtitle);
        assert_eq!(
            linear.cues.iter().map(|cue| cue.id).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert!(validate_subtitle(&linear).is_ok());
    }

    #[test]
    fn equal_start_cues_keep_original_relative_order() {
        let subtitle = track(vec![cue(9, 0, 500, "先"), cue(2, 0, 600, "后")]);
        let linear = linearize(&subtitle);
        assert_eq!(
            linear.cues.iter().map(|cue| cue.id).collect::<Vec<_>>(),
            vec![9, 2],
            "稳定排序：同 start 保持输入相对序"
        );
        // 后 cue 与前 cue 部分重叠 → 起点钳到 500
        assert_eq!((linear.cues[1].start_ms, linear.cues[1].end_ms), (500, 600));
        assert!(validate_subtitle(&linear).is_ok());
    }

    #[test]
    fn partial_overlap_clamps_start_and_keeps_text() {
        let subtitle = track(vec![cue(1, 0, 1000, "第一句"), cue(2, 600, 1600, "第二句")]);
        let linear = linearize(&subtitle);
        assert_eq!(linear.cues.len(), 2);
        assert_eq!(
            (linear.cues[1].start_ms, linear.cues[1].end_ms),
            (1000, 1600)
        );
        assert_eq!(linear.cues[1].text, "第二句", "钳制只动时间轴，不动文本");
        assert!(validate_subtitle(&linear).is_ok());
    }

    #[test]
    fn fully_covered_cue_is_dropped_but_partial_kept() {
        let subtitle = track(vec![
            cue(1, 0, 2000, "长句"),
            cue(2, 500, 1500, "完全包含"),  // 去除：线性序列不可表达
            cue(3, 1800, 2600, "部分重叠"), // 保留：钳到 2000
        ]);
        let linear = linearize(&subtitle);
        assert_eq!(
            linear.cues.iter().map(|cue| cue.id).collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert_eq!(linear.cues[1].start_ms, 2000);
        assert!(validate_subtitle(&linear).is_ok());
    }

    #[test]
    fn empty_and_inverted_interval_cues_are_dropped() {
        let subtitle = track(vec![
            cue(1, 0, 100, "a"),
            cue(2, 200, 200, "空区间"),
            cue(3, 500, 400, "倒挂"),
            cue(4, 100, 300, "b"),
        ]);
        let linear = linearize(&subtitle);
        assert_eq!(
            linear.cues.iter().map(|cue| cue.id).collect::<Vec<_>>(),
            vec![1, 4]
        );
        assert!(validate_subtitle(&linear).is_ok());
    }

    #[test]
    fn word_stamps_are_clamped_with_their_cue() {
        let word = |start_ms: u64, end_ms: u64, text: &str| WordSpan {
            start_ms,
            end_ms,
            text: text.to_string(),
            confidence: 0.9,
        };
        let mut second = cue(2, 600, 1600, "b c d");
        second.words = vec![
            word(600, 900, "b"),   // 越出（end 900 <= 钳后 start 1000）→ 去除
            word(950, 1100, "c"),  // 跨界 → 起点钳到 1000
            word(1100, 1500, "d"), // 原样
        ];
        let subtitle = track(vec![cue(1, 0, 1000, "a"), second]);
        let linear = linearize(&subtitle);
        assert_eq!(linear.cues[1].words.len(), 2);
        assert_eq!(
            linear.cues[1]
                .words
                .iter()
                .map(|word| (word.start_ms, word.end_ms, word.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(1000, 1100, "c"), (1100, 1500, "d")]
        );
        assert!(validate_subtitle(&linear).is_ok(), "词戳仍落 cue 内且按序");
    }

    #[test]
    fn linearized_dirty_track_can_feed_segmentation() {
        // 13 §1.2「脏字幕 → 线性化后正确分组」前置：线性化产物可过
        // validate_subtitle 并直接进入 segment_cues
        use crate::segmentation::segment_cues;
        let subtitle = track(vec![
            cue(1, 0, 1000, "今天天气"),
            cue(2, 500, 1500, "很好"),
            cue(3, 1500, 2500, "再见"),
        ]);
        let linear = linearize(&subtitle);
        assert!(validate_subtitle(&linear).is_ok());
        let sentences = segment_cues(&linear.cues, &[vec![0, 1], vec![2]]).expect("切句成功");
        assert_eq!(sentences[0].raw_text, "今天天气很好");
        assert_eq!(sentences[1].raw_text, "再见");
    }

    #[test]
    fn empty_track_stays_empty() {
        let subtitle = track(Vec::new());
        let linear = linearize(&subtitle);
        assert!(linear.cues.is_empty());
        assert_eq!(linear.lang, "zh-CN");
        assert!(validate_subtitle(&linear).is_ok());
    }
}
