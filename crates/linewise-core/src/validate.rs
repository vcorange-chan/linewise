//! core 边界校验器（S0 骨架）。
//!
//! 规则清单＝[`ValidationRule`]，每条规则至少配一个负例（变异种子）测试——
//! 06 铁律 8「漂移负例夹具」在类型层的落点。
//! 三校验分界（06 §3.6）：格式校验＋词级 diff 在 core 纯逻辑，
//! 语义等价在 provider——能用代码判定的留 core。

use std::fmt;

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::edit_script::{EditOpKind, EditScript};
use crate::mute::{MuteReason, MuteSpans};
use crate::subtitle::Subtitle;

/// 校验规则清单（规则 ↔ 负例一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationRule {
    /// 编辑脚本版本必须受当前核心支持；旧版须先经显式迁移。
    SchemaVersion,
    /// 时间单调不重叠：cue 时间轴单调、区间互不重叠；mute spans 同规则承载。
    TimeMonotonicNonOverlapping,
    /// 词序在 cue 内：词级时间戳落在所属 cue 时间范围内、按出现序单调不重叠。
    WordSpansWithinCue,
    /// 轨道对应：EditScript 的 src_span 落在原文内、依序不回退、不重叠
    /// （raw→clean 双轨对应）。
    TrackCorrespondence,
    /// `grounded=false` 禁带静音 ts：无据修正仅角标，永不驱动静音（06 §3.5 硬约束）。
    UngroundedNoMute,
    /// span 不切 grapheme cluster：src_span 边界必须落在（扩展）grapheme
    /// cluster 边界上。
    GraphemeBoundary,
    /// reason 与 op 组合非法即拒（ADR-U0-05 Q14；变异种子含 Strip 带 AsrError 等）。
    ReasonOpCombination,
    /// EditOp 字段形态（类图 06 字段规则矩阵）：new_text 仅 Substitute 必携；
    /// ts 仅 Delete/Substitute（Strip 免）；Keep 不携 new_text/ts；
    /// ts 词下标区间非空。
    OpFieldShape,
    /// 静音原因域＝Delete 域四值闭集（[`crate::mute::MuteReason`]）：
    /// Substitute 域（AsrError/SelfCorrection）不触发静音、不得越入。
    /// 执行点在类型层（serde 越域字面量必拒，负例种子在 mute 模块）；
    /// 本规则的运行时检查为穷尽匹配——新增 MuteReason 值时编译期
    /// 强制在此同步裁决是否仍属静音域。
    MuteReasonDomain,
}

/// 单条校验失败：命中规则＋定位描述。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationError {
    /// 命中的规则
    pub rule: ValidationRule,
    /// 定位与差异描述（op/词/cue 下标与边界值）
    pub detail: String,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "validation failed [{:?}]: {}", self.rule, self.detail)
    }
}

impl std::error::Error for ValidationError {}

fn err(rule: ValidationRule, detail: String) -> ValidationError {
    ValidationError { rule, detail }
}

/// 校验编辑脚本（LLM 输出校验边界，06 §3.3 边界④）。
///
/// `source`＝脚本所作用的原文。`ts` 的词下标域校验需句上下文
/// （`Sentence.words` 合并序列，切句后集成点承接），S0 骨架只校文本域
/// 与字段形态。
/// 返回全部命中的规则（一次报全，供诊断与变异夹具断言）。
pub fn validate_edit_script(source: &str, script: &EditScript) -> Result<(), Vec<ValidationError>> {
    let mut errors = Vec::new();
    if script.schema_version != crate::edit_script::EDIT_SCRIPT_SCHEMA_VERSION {
        errors.push(err(
            ValidationRule::SchemaVersion,
            format!("unsupported edit schema_version {}", script.schema_version),
        ));
    }

    // grapheme 边界表（Unicode 标量值序数域）
    let char_len = source.chars().count();
    let mut grapheme_start = vec![false; char_len + 1];
    grapheme_start[0] = true;
    let mut acc = 0usize;
    for cluster in source.graphemes(true) {
        acc += cluster.chars().count();
        grapheme_start[acc] = true;
    }

    let mut prev_end: Option<u32> = None;
    for (index, op) in script.ops.iter().enumerate() {
        let span = op.src_span;

        // 规则：轨道对应（区间形态 + 越界 + 回退/重叠）
        if span.start >= span.end {
            errors.push(err(
                ValidationRule::TrackCorrespondence,
                format!("op[{index}] src_span 空区间（start>=end）: {span:?}"),
            ));
        }
        if span.end > char_len as u32 {
            errors.push(err(
                ValidationRule::TrackCorrespondence,
                format!(
                    "op[{index}] src_span 越出原文（end={span_end} > char_len={char_len}）",
                    span_end = span.end,
                ),
            ));
        }
        if let Some(previous) = prev_end {
            if span.start < previous {
                errors.push(err(
                    ValidationRule::TrackCorrespondence,
                    format!(
                        "op[{index}] src_span 回退/重叠（start={span_start} < 前一区间 end={previous}）",
                        span_start = span.start,
                    ),
                ));
            }
        }
        prev_end = Some(prev_end.map_or(span.end, |previous| previous.max(span.end)));

        // 规则：span 不切 grapheme cluster（越界时已报，跳过避免重复噪声）
        if span.start <= char_len as u32
            && span.end <= char_len as u32
            && (!grapheme_start[span.start as usize] || !grapheme_start[span.end as usize])
        {
            errors.push(err(
                ValidationRule::GraphemeBoundary,
                format!("op[{index}] src_span 切开 grapheme cluster: {span:?}"),
            ));
        }

        // 规则：EditOp 字段形态（类图 06 字段规则矩阵）
        match op.op {
            EditOpKind::Keep => {
                if op.new_text.is_some() {
                    errors.push(err(
                        ValidationRule::OpFieldShape,
                        format!("op[{index}] Keep 不得携带 new_text"),
                    ));
                }
                if op.ts.is_some() {
                    errors.push(err(
                        ValidationRule::OpFieldShape,
                        format!("op[{index}] Keep 不得携带 ts"),
                    ));
                }
            }
            EditOpKind::Delete => {
                if op.new_text.is_some() {
                    errors.push(err(
                        ValidationRule::OpFieldShape,
                        format!("op[{index}] Delete 不得携带 new_text"),
                    ));
                }
            }
            EditOpKind::Substitute => {
                if op.new_text.is_none() {
                    errors.push(err(
                        ValidationRule::OpFieldShape,
                        format!("op[{index}] Substitute 必携 new_text"),
                    ));
                }
            }
            EditOpKind::Strip => {
                if op.new_text.is_some() {
                    errors.push(err(
                        ValidationRule::OpFieldShape,
                        format!("op[{index}] Strip 不得携带 new_text"),
                    ));
                }
                if op.ts.is_some() {
                    errors.push(err(
                        ValidationRule::OpFieldShape,
                        format!("op[{index}] Strip 免音频 ts（不静音）"),
                    ));
                }
            }
        }
        if let Some(ts) = op.ts {
            if ts.from_word >= ts.to_word {
                errors.push(err(
                    ValidationRule::OpFieldShape,
                    format!("op[{index}] ts 词下标空区间: {ts:?}"),
                ));
            }
        }

        // 规则：reason 与 op 组合（ADR-U0-05 Q14；Keep 携任何 reason 均非法）
        if let Some(reason) = op.reason {
            if !reason.is_legal_for(op.op) {
                errors.push(err(
                    ValidationRule::ReasonOpCombination,
                    format!("op[{index}] reason {reason:?} 与 op {:?} 组合非法", op.op),
                ));
            }
        }

        // 规则：grounded=false 禁带静音 ts
        if op.grounded == Some(false) && op.ts.is_some() {
            errors.push(err(
                ValidationRule::UngroundedNoMute,
                format!("op[{index}] grounded=false（无据修正）不得携带静音 ts"),
            ));
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// 校验字幕轨：cue 时间单调不重叠＋词级时间戳在 cue 内且按序。
pub fn validate_subtitle(subtitle: &Subtitle) -> Result<(), Vec<ValidationError>> {
    let mut errors = Vec::new();

    let mut cue_prev_end: Option<u64> = None;
    for (cue_index, cue) in subtitle.cues.iter().enumerate() {
        if cue.start_ms >= cue.end_ms {
            errors.push(err(
                ValidationRule::TimeMonotonicNonOverlapping,
                format!(
                    "cue[{cue_index}](id={cue_id}) 空区间（start={start} >= end={end}）",
                    cue_id = cue.id,
                    start = cue.start_ms,
                    end = cue.end_ms,
                ),
            ));
        }
        if let Some(previous) = cue_prev_end {
            if cue.start_ms < previous {
                errors.push(err(
                    ValidationRule::TimeMonotonicNonOverlapping,
                    format!(
                        "cue[{cue_index}](id={cue_id}) 与前一 cue 重叠/乱序（start={start} < 前一 end={previous}）",
                        cue_id = cue.id,
                        start = cue.start_ms,
                    ),
                ));
            }
        }
        cue_prev_end = Some(cue_prev_end.map_or(cue.end_ms, |previous| previous.max(cue.end_ms)));

        let mut word_prev_end: Option<u64> = None;
        for (word_index, word) in cue.words.iter().enumerate() {
            if word.start_ms >= word.end_ms {
                errors.push(err(
                    ValidationRule::WordSpansWithinCue,
                    format!(
                        "cue[{cue_index}](id={cue_id}).words[{word_index}] 空区间",
                        cue_id = cue.id,
                    ),
                ));
            }
            if word.start_ms < cue.start_ms || word.end_ms > cue.end_ms {
                errors.push(err(
                    ValidationRule::WordSpansWithinCue,
                    format!(
                        "cue[{cue_index}](id={cue_id}).words[{word_index}] 越出 cue 时间范围",
                        cue_id = cue.id,
                    ),
                ));
            }
            if let Some(previous) = word_prev_end {
                if word.start_ms < previous {
                    errors.push(err(
                        ValidationRule::WordSpansWithinCue,
                        format!(
                            "cue[{cue_index}](id={cue_id}).words[{word_index}] 词序回退/重叠",
                            cue_id = cue.id,
                        ),
                    ));
                }
            }
            word_prev_end =
                Some(word_prev_end.map_or(word.end_ms, |previous| previous.max(word.end_ms)));
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// 校验静音区间集合：单调、不重叠、落在 `[0, total_ms]` 定义域内。
pub fn validate_mute_spans(total_ms: u64, spans: &MuteSpans) -> Result<(), Vec<ValidationError>> {
    let mut errors = Vec::new();
    let mut prev_end = 0u64;
    for (index, span) in spans.spans.iter().enumerate() {
        // MuteReasonDomain：穷尽匹配（编译期守卫——MuteReason 增值时此处
        // 必须同步裁决，防新值静默滑入静音域）
        match span.reason {
            MuteReason::StutterRepeat
            | MuteReason::Filler
            | MuteReason::Interjection
            | MuteReason::NonSpeech => {}
        }
        if span.start_ms >= span.end_ms {
            errors.push(err(
                ValidationRule::TimeMonotonicNonOverlapping,
                format!("mute[{index}] 空区间（start>=end）"),
            ));
        }
        if span.end_ms > total_ms {
            errors.push(err(
                ValidationRule::TimeMonotonicNonOverlapping,
                format!(
                    "mute[{index}] 越出音频总时长（end={} > {total_ms}）",
                    span.end_ms
                ),
            ));
        }
        if span.start_ms < prev_end {
            errors.push(err(
                ValidationRule::TimeMonotonicNonOverlapping,
                format!(
                    "mute[{index}] 回退/重叠（start={} < 前一区间 end={prev_end}）",
                    span.start_ms
                ),
            ));
        }
        prev_end = prev_end.max(span.end_ms);
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit_script::{EditOp, Reason, Span, EDIT_SCRIPT_SCHEMA_VERSION};
    use crate::mute::{MuteReason, MuteSpan};
    use crate::subtitle::SubtitleCue;
    use crate::timing::{WordSpan, WordSpanRange};

    // —— 测试夹具 ——

    fn op(kind: EditOpKind, start: u32, end: u32) -> EditOp {
        EditOp {
            op: kind,
            src_span: Span { start, end },
            new_text: None,
            ts: None,
            grounded: None,
            reason: None,
        }
    }

    fn script(ops: Vec<EditOp>) -> EditScript {
        EditScript {
            ops,
            schema_version: EDIT_SCRIPT_SCHEMA_VERSION,
        }
    }

    fn cue(id: u64, start_ms: u64, end_ms: u64, words: Vec<WordSpan>) -> SubtitleCue {
        SubtitleCue {
            end_estimated: false,
            id,
            start_ms,
            end_ms,
            text: "text".to_string(),
            words,
        }
    }

    fn word(start_ms: u64, end_ms: u64) -> WordSpan {
        WordSpan {
            start_ms,
            end_ms,
            text: "w".to_string(),
            confidence: Some(0.9),
        }
    }

    fn assert_hits(errors: Vec<ValidationError>, rule: ValidationRule) {
        assert!(
            errors.iter().any(|error| error.rule == rule),
            "expected rule {rule:?}, got {errors:?}"
        );
    }

    // —— 正例 ——

    #[test]
    fn valid_edit_script_passes() {
        let mut keep = op(EditOpKind::Keep, 0, 5);
        keep.grounded = Some(true);
        let mut delete = op(EditOpKind::Delete, 6, 12);
        delete.ts = Some(WordSpanRange {
            from_word: 1,
            to_word: 2,
        });
        delete.grounded = Some(true);
        delete.reason = Some(Reason::Filler);
        let mut substitute = op(EditOpKind::Substitute, 13, 18);
        substitute.new_text = Some("worlds".to_string());
        substitute.ts = Some(WordSpanRange {
            from_word: 3,
            to_word: 4,
        });
        substitute.grounded = Some(true);
        substitute.reason = Some(Reason::AsrError);
        let mut strip = op(EditOpKind::Strip, 19, 25);
        strip.reason = Some(Reason::NonSpeech);
        let ops = vec![keep, delete, substitute, strip];
        assert_eq!(ops.iter().map(|o| o.src_span.end).max(), Some(25));
        let source = "a".repeat(25);
        assert_eq!(validate_edit_script(&source, &script(ops)), Ok(()));
    }

    #[test]
    fn valid_subtitle_passes() {
        let subtitle = Subtitle {
            cues: vec![
                cue(1, 0, 900, vec![word(0, 400), word(420, 880)]),
                cue(2, 900, 1_800, vec![word(900, 1_200)]),
            ],
            lang: "en".to_string(),
        };
        assert_eq!(validate_subtitle(&subtitle), Ok(()));
    }

    #[test]
    fn valid_mute_spans_pass() {
        let spans = MuteSpans {
            spans: vec![
                MuteSpan {
                    start_ms: 100,
                    end_ms: 300,
                    reason: MuteReason::Filler,
                },
                MuteSpan {
                    start_ms: 400,
                    end_ms: 500,
                    reason: MuteReason::StutterRepeat,
                },
            ],
        };
        assert_eq!(validate_mute_spans(1_000, &spans), Ok(()));
    }

    // —— 负例（变异种子）：每规则至少一条 ——

    // 规则 TimeMonotonicNonOverlapping
    #[test]
    fn negative_cues_overlap() {
        let subtitle = Subtitle {
            cues: vec![cue(1, 0, 1_000, vec![]), cue(2, 500, 1_500, vec![])],
            lang: "en".to_string(),
        };
        assert_hits(
            validate_subtitle(&subtitle).unwrap_err(),
            ValidationRule::TimeMonotonicNonOverlapping,
        );
    }

    #[test]
    fn negative_cue_empty_interval() {
        let subtitle = Subtitle {
            cues: vec![cue(1, 800, 800, vec![])],
            lang: "en".to_string(),
        };
        assert_hits(
            validate_subtitle(&subtitle).unwrap_err(),
            ValidationRule::TimeMonotonicNonOverlapping,
        );
    }

    #[test]
    fn negative_mute_spans_overlap_and_overflow() {
        let overlapping = MuteSpans {
            spans: vec![
                MuteSpan {
                    start_ms: 0,
                    end_ms: 600,
                    reason: MuteReason::Filler,
                },
                MuteSpan {
                    start_ms: 500,
                    end_ms: 900,
                    reason: MuteReason::Filler,
                },
            ],
        };
        assert_hits(
            validate_mute_spans(1_000, &overlapping).unwrap_err(),
            ValidationRule::TimeMonotonicNonOverlapping,
        );
        let overflow = MuteSpans {
            spans: vec![MuteSpan {
                start_ms: 900,
                end_ms: 1_500,
                reason: MuteReason::Filler,
            }],
        };
        assert_hits(
            validate_mute_spans(1_000, &overflow).unwrap_err(),
            ValidationRule::TimeMonotonicNonOverlapping,
        );
    }

    // 规则 WordSpansWithinCue
    #[test]
    fn negative_word_outside_cue_bounds() {
        let subtitle = Subtitle {
            cues: vec![cue(1, 100, 900, vec![word(0, 500)])],
            lang: "en".to_string(),
        };
        assert_hits(
            validate_subtitle(&subtitle).unwrap_err(),
            ValidationRule::WordSpansWithinCue,
        );
    }

    #[test]
    fn negative_words_out_of_order() {
        let subtitle = Subtitle {
            cues: vec![cue(1, 0, 900, vec![word(400, 600), word(100, 300)])],
            lang: "en".to_string(),
        };
        assert_hits(
            validate_subtitle(&subtitle).unwrap_err(),
            ValidationRule::WordSpansWithinCue,
        );
    }

    // 规则 TrackCorrespondence
    #[test]
    fn negative_span_out_of_bounds() {
        let source = "hello world"; // 11 chars
        let mutated = script(vec![
            op(EditOpKind::Keep, 0, 5),
            op(EditOpKind::Delete, 8, 20),
        ]);
        assert_hits(
            validate_edit_script(source, &mutated).unwrap_err(),
            ValidationRule::TrackCorrespondence,
        );
    }

    #[test]
    fn negative_spans_regression_overlap() {
        let source = "hello world";
        let mutated = script(vec![
            op(EditOpKind::Keep, 6, 11),
            op(EditOpKind::Delete, 0, 5),
        ]);
        assert_hits(
            validate_edit_script(source, &mutated).unwrap_err(),
            ValidationRule::TrackCorrespondence,
        );
    }

    #[test]
    fn negative_span_empty_interval() {
        let mutated = script(vec![op(EditOpKind::Keep, 3, 3)]);
        assert_hits(
            validate_edit_script("hello", &mutated).unwrap_err(),
            ValidationRule::TrackCorrespondence,
        );
    }

    // 规则 UngroundedNoMute
    #[test]
    fn negative_ungrounded_carries_mute_ts() {
        let mut mutated = op(EditOpKind::Delete, 0, 5);
        mutated.grounded = Some(false);
        mutated.ts = Some(WordSpanRange {
            from_word: 0,
            to_word: 1,
        });
        mutated.reason = Some(Reason::Filler);
        assert_hits(
            validate_edit_script("hello", &script(vec![mutated])).unwrap_err(),
            ValidationRule::UngroundedNoMute,
        );
    }

    // 规则 GraphemeBoundary
    #[test]
    fn negative_span_splits_combining_mark() {
        // "e" + U+0301 组合锐音符：一个 grapheme，两个标量值
        let source = "e\u{0301}a";
        let mutated = script(vec![op(EditOpKind::Keep, 0, 1)]); // 边界 1 落在 cluster 内部
        assert_hits(
            validate_edit_script(source, &mutated).unwrap_err(),
            ValidationRule::GraphemeBoundary,
        );
    }

    #[test]
    fn negative_span_splits_zwj_emoji_family() {
        // 家庭 emoji（4 标量 + 3 ZWJ＝7 个标量值、1 个 grapheme cluster）
        let source = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let mutated = script(vec![op(EditOpKind::Keep, 0, 3)]);
        assert_hits(
            validate_edit_script(source, &mutated).unwrap_err(),
            ValidationRule::GraphemeBoundary,
        );
    }

    #[test]
    fn grapheme_aligned_spans_pass() {
        let source = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}!";
        let whole = script(vec![op(EditOpKind::Keep, 0, 5), op(EditOpKind::Keep, 5, 6)]);
        assert_eq!(validate_edit_script(source, &whole), Ok(()));
    }

    // 规则 ReasonOpCombination（ADR-U0-05 Q14 变异种子：Strip 带 AsrError 等 4+）
    #[test]
    fn negative_reason_op_combinations() {
        let seeds: Vec<(EditOpKind, Reason)> = vec![
            (EditOpKind::Strip, Reason::AsrError), // 种子①：Strip 带 AsrError
            (EditOpKind::Delete, Reason::AsrError), // 种子②：Delete 带 Substitute 域 reason
            (EditOpKind::Delete, Reason::SelfCorrection), // 种子③：Delete 带 Substitute 域 reason
            (EditOpKind::Substitute, Reason::Filler), // 种子④：Substitute 带 Delete 域 reason
            (EditOpKind::Substitute, Reason::NonSpeech),
            (EditOpKind::Keep, Reason::Filler), // Keep 携任何 reason 均非法
        ];
        for (kind, reason) in seeds {
            let mut mutated = op(kind, 0, 5);
            mutated.reason = Some(reason);
            if kind == EditOpKind::Substitute {
                mutated.new_text = Some("x".to_string());
            }
            let errors = validate_edit_script("hello", &script(vec![mutated]))
                .expect_err("mutation must be killed");
            assert!(
                errors
                    .iter()
                    .any(|error| error.rule == ValidationRule::ReasonOpCombination),
                "seed ({kind:?},{reason:?}) not killed by ReasonOpCombination: {errors:?}"
            );
        }
    }

    // 规则 OpFieldShape
    #[test]
    fn negative_op_field_shape_mutations() {
        let source = "hello world";

        // Delete 携 new_text
        let mut delete_with_new_text = op(EditOpKind::Delete, 0, 5);
        delete_with_new_text.new_text = Some("why".to_string());
        assert_hits(
            validate_edit_script(source, &script(vec![delete_with_new_text])).unwrap_err(),
            ValidationRule::OpFieldShape,
        );

        // Strip 携 ts（免音频 ts）
        let mut strip_with_ts = op(EditOpKind::Strip, 0, 5);
        strip_with_ts.ts = Some(WordSpanRange {
            from_word: 0,
            to_word: 1,
        });
        strip_with_ts.reason = Some(Reason::NonSpeech);
        assert_hits(
            validate_edit_script(source, &script(vec![strip_with_ts])).unwrap_err(),
            ValidationRule::OpFieldShape,
        );

        // Substitute 缺 new_text
        assert_hits(
            validate_edit_script(source, &script(vec![op(EditOpKind::Substitute, 0, 5)]))
                .unwrap_err(),
            ValidationRule::OpFieldShape,
        );

        // Keep 携 ts
        let mut keep_with_ts = op(EditOpKind::Keep, 0, 5);
        keep_with_ts.ts = Some(WordSpanRange {
            from_word: 0,
            to_word: 1,
        });
        assert_hits(
            validate_edit_script(source, &script(vec![keep_with_ts])).unwrap_err(),
            ValidationRule::OpFieldShape,
        );

        // ts 词下标空区间
        let mut empty_ts = op(EditOpKind::Delete, 0, 5);
        empty_ts.ts = Some(WordSpanRange {
            from_word: 2,
            to_word: 2,
        });
        assert_hits(
            validate_edit_script(source, &script(vec![empty_ts])).unwrap_err(),
            ValidationRule::OpFieldShape,
        );
    }

    #[test]
    fn validation_error_displays_rule_and_detail() {
        let error = err(ValidationRule::UngroundedNoMute, "op[0] demo".to_string());
        let text = format!("{error}");
        assert!(text.contains("UngroundedNoMute"));
        assert!(text.contains("op[0] demo"));
    }
}
