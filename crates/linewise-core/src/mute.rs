//! 静音契约类型（ADR-U0-01 不删时双断言＋三级降级语义的类型级表达）。
//!
//! mute 计算（core 纯逻辑）与渲染（media 只执行归零＋fade）分层；
//! 静音只改音量、**音频时长不变**（D1 用户终审）。

use serde::{Deserialize, Serialize};

/// 静音原因域（Delete 域子集，R2 收窄）：静音语义只来自 Delete 操作
/// （ADR-U0-05 Q14 组合矩阵 Delete 行四值）；Substitute 域
/// （`AsrError`/`SelfCorrection`）不触发静音、不得入此枚举。
///
/// 越域字面量（`asr_error`/`self_correction`）serde 层必拒（闭集枚举
/// 默认拒未知值，负例见本模块测试）；运行时域断言由
/// [`crate::validate::ValidationRule::MuteReasonDomain`] 承载。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MuteReason {
    /// 结巴重复（Delete 域）
    StutterRepeat,
    /// 填充词（Delete 域）
    Filler,
    /// 语气插入词（Delete 域）
    Interjection,
    /// 非语音内容（Delete/Strip 域）
    NonSpeech,
}

/// 单个静音区间（mute_spans 表行形态；processed_audio 聚合子结构）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MuteSpan {
    /// 起始（毫秒，含）
    pub start_ms: u64,
    /// 结束（毫秒，不含）
    pub end_ms: u64,
    /// 静音原因（Delete 域子集 [`MuteReason`]——非全六值
    /// [`crate::edit_script::Reason`]，AsrError/SelfCorrection 不触发静音）
    pub reason: MuteReason,
}

/// 静音区间集合（连续段合并、30–60ms 保护间隙的产出；三级降级见下）。
///
/// 三级降级（判定全在 core 纯函数，06 §3.5）：词级戳齐备→精确静音；
/// 区间越界→保护间隙裁剪（钳制句内）；对不齐→只删文本不静音（L3，
/// 产出 `SilenceDegraded` 事件、mute_spans 为空——时长仍不变，无条件）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MuteSpans {
    /// 依时间序排列的静音区间
    pub spans: Vec<MuteSpan>,
}

/// 纯计算产出；degraded_ops 表示只删文本、没有充分词戳可静音的操作。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutePlan {
    pub mute_spans: MuteSpans,
    pub degraded_ops: Vec<usize>,
}

/// Locate complete ASR words through the existing Unicode word-token contract.
/// Punctuation/spacing may be attached differently by a service, but every
/// spoken token must match once in full order. No substring search, case folding
/// or repeated-word guessing can establish audio evidence.
fn source_word_spans(
    sentence: &crate::segmentation::Sentence,
) -> Option<Vec<crate::edit_script::Span>> {
    use crate::edit_script::Span;
    if sentence.words.is_empty() || sentence.start_ms >= sentence.end_ms {
        return None;
    }
    let source = crate::guard::word_segments(&sentence.raw_text);
    let mut cursor: usize = 0;
    let mut spans = Vec::with_capacity(sentence.words.len());
    for (index, word) in sentence.words.iter().enumerate() {
        if word.start_ms >= word.end_ms
            || word.start_ms < sentence.start_ms
            || word.end_ms > sentence.end_ms
            || word
                .confidence
                .is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value))
            || (index > 0 && sentence.words[index - 1].end_ms > word.start_ms)
        {
            return None;
        }
        let tokens = crate::guard::word_segments(&word.text);
        let end = cursor.checked_add(tokens.len())?;
        let matched = source.get(cursor..end)?;
        if tokens.is_empty()
            || matched
                .iter()
                .zip(&tokens)
                .any(|(source, evidence)| source.text != evidence.text)
        {
            return None;
        }
        spans.push(Span {
            start: matched.first()?.span.start,
            end: matched.last()?.span.end,
        });
        cursor = end;
    }
    (cursor == source.len()).then_some(spans)
}

/// A returned range is derived grounding for this Delete only. Neither the
/// persisted script nor the ASR words are changed. An explicit denial or a
/// contradictory supplied range cannot be repaired by this derivation.
fn grounded_delete_range(
    op: &crate::edit_script::EditOp,
    words: &[crate::edit_script::Span],
) -> Option<crate::timing::WordSpanRange> {
    use crate::{edit_script::EditOpKind, timing::WordSpanRange};
    if op.op != EditOpKind::Delete || op.grounded == Some(false) {
        return None;
    }
    let overlaps = |word: &crate::edit_script::Span| {
        word.start < op.src_span.end && op.src_span.start < word.end
    };
    let first = words.iter().position(overlaps)?;
    let last = words.iter().rposition(overlaps)?;
    if words[first..=last]
        .iter()
        .any(|word| word.start < op.src_span.start || word.end > op.src_span.end)
    {
        return None;
    }
    let range = WordSpanRange {
        from_word: first.try_into().ok()?,
        to_word: (last + 1).try_into().ok()?,
    };
    if op.ts.is_some_and(|supplied| supplied != range) {
        return None;
    }
    Some(range)
}

/// 将有据 Delete 展开为内侧全零区间。两侧保护带保留给渲染器 fade，
/// 缺失的词下标只从完整原词证据派生，不推测词戳，不静音 Substitute/Strip。
pub fn plan_mute(
    sentence: &crate::segmentation::Sentence,
    script: &crate::edit_script::EditScript,
    protection_ms: u64,
) -> Result<MutePlan, String> {
    use crate::edit_script::{EditOpKind, Reason};
    if !(30..=60).contains(&protection_ms) {
        return Err("mute protection must be 30..60 ms".into());
    }
    crate::validate::validate_edit_script(&sentence.raw_text, script)
        .map_err(|e| format!("invalid edit script: {e:?}"))?;
    let source_words = source_word_spans(sentence);
    let mut plan = MutePlan {
        mute_spans: MuteSpans::default(),
        degraded_ops: vec![],
    };
    for (index, op) in script.ops.iter().enumerate() {
        if op.op != EditOpKind::Delete {
            continue;
        }
        let Some(range) = source_words
            .as_deref()
            .and_then(|words| grounded_delete_range(op, words))
        else {
            plan.degraded_ops.push(index);
            continue;
        };
        let from = range.from_word as usize;
        let to = range.to_word as usize;
        let start = sentence.words[from]
            .start_ms
            .saturating_add(protection_ms)
            .max(sentence.start_ms);
        let end = sentence.words[to - 1]
            .end_ms
            .saturating_sub(protection_ms)
            .min(sentence.end_ms);
        if start >= end {
            plan.degraded_ops.push(index);
            continue;
        }
        let reason = match op.reason {
            Some(Reason::StutterRepeat) => MuteReason::StutterRepeat,
            Some(Reason::Filler) => MuteReason::Filler,
            Some(Reason::Interjection) => MuteReason::Interjection,
            Some(Reason::NonSpeech) => MuteReason::NonSpeech,
            _ => return Err("delete reason outside mute domain".into()),
        };
        if let Some(previous) = plan.mute_spans.spans.last_mut() {
            if start <= previous.end_ms && previous.reason == reason {
                previous.end_ms = previous.end_ms.max(end);
                continue;
            }
        }
        plan.mute_spans.spans.push(MuteSpan {
            start_ms: start,
            end_ms: end,
            reason,
        });
    }
    Ok(plan)
}

/// 处理版音频契约：**不删时双断言**的类型级表达（ADR-U0-01）。
///
/// - 断言① [`ProcessedAudioContract::verify_length_unchanged`]：渲染前后同采样率
///   **解码域有效 PCM 样本数相等**（时长不变、时间轴 1:1；**不以压缩帧计**）；
/// - 断言②：mute_spans 覆盖段**样本全零**（解码域校验；段边界 20–50ms fade 属
///   保护带，带宽由 LLD1 夹具定义）——零性校验属渲染器/解码域侧，
///   本类型承载区间定义域合法性（[`ProcessedAudioContract::verify_mute_spans`]）。
///
/// 不变量**无条件成立**（不随三级降级条件化）；编码容差 ≤1 编码帧
/// （Opus 典型 ≈20ms，preskip/priming 元数据一致）归 spike#3 实测，不进本断言。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessedAudioContract {
    /// 源音频解码域有效 PCM 样本数
    pub source_pcm_samples: u64,
    /// 渲染产物解码域有效 PCM 样本数（断言①：与源相等）
    pub rendered_pcm_samples: u64,
    /// 采样率（Hz）；断言前提＝渲染前后同采样率
    pub sample_rate_hz: u32,
    /// 静音区间集合（断言②的区间定义；三级降级 L3 时为空集）
    pub mute_spans: MuteSpans,
}

impl ProcessedAudioContract {
    /// 断言①：渲染前后解码域有效 PCM 样本数相等（不删时双断言第一条）。
    pub const fn verify_length_unchanged(&self) -> bool {
        self.source_pcm_samples == self.rendered_pcm_samples
    }

    /// 源时长（毫秒，向下取整）＝解码域样本数按采样率换算；采样率非法（0）时为 0。
    pub const fn source_duration_ms(&self) -> u64 {
        if self.sample_rate_hz == 0 {
            0
        } else {
            self.source_pcm_samples.saturating_mul(1000) / self.sample_rate_hz as u64
        }
    }

    /// 断言②的区间定义域侧：mute spans 单调、不重叠、落在 `[0, source_duration_ms]`。
    /// （覆盖段样本全零属解码域校验，由 LLD1 渲染器与 golden 夹具承载。）
    ///
    /// 单一事实源（R5/K7）：校验逻辑全权委托
    /// [`crate::validate::validate_mute_spans`]；total 恒由
    /// [`Self::source_duration_ms`]（样本数÷采样率，向下取整）派生，
    /// 不取调用方传值——两处口径不分离。
    pub fn verify_mute_spans(&self) -> bool {
        crate::validate::validate_mute_spans(self.source_duration_ms(), &self.mute_spans).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let json = serde_json::to_string(value).expect("serialize");
        serde_json::from_str(&json).expect("deserialize")
    }

    fn contract(mute: MuteSpans) -> ProcessedAudioContract {
        // 16_000 Hz × 1_000 ms ＝ 16_000 样本
        ProcessedAudioContract {
            source_pcm_samples: 16_000,
            rendered_pcm_samples: 16_000,
            sample_rate_hz: 16_000,
            mute_spans: mute,
        }
    }

    #[test]
    fn mute_spans_serde_roundtrip() {
        let spans = MuteSpans {
            spans: vec![
                MuteSpan {
                    start_ms: 100,
                    end_ms: 400,
                    reason: MuteReason::Filler,
                },
                MuteSpan {
                    start_ms: 600,
                    end_ms: 900,
                    reason: MuteReason::StutterRepeat,
                },
            ],
        };
        assert_eq!(roundtrip(&spans), spans);
    }

    #[test]
    fn length_assertion_positive_and_negative() {
        assert!(contract(MuteSpans::default()).verify_length_unchanged());
        // 变异负例：删段公式残留（渲染样本数 < 源）必杀——时长不变是硬不变量
        let mutated = ProcessedAudioContract {
            rendered_pcm_samples: 15_600,
            ..contract(MuteSpans::default())
        };
        assert!(!mutated.verify_length_unchanged());
    }

    #[test]
    fn mute_span_domain_checks() {
        let in_bounds = MuteSpans {
            spans: vec![MuteSpan {
                start_ms: 100,
                end_ms: 400,
                reason: MuteReason::Filler,
            }],
        };
        assert!(contract(in_bounds.clone()).verify_mute_spans());
        // 越出源时长
        let mut out_of_bounds = in_bounds;
        out_of_bounds.spans[0].end_ms = 2_000;
        assert!(!contract(out_of_bounds).verify_mute_spans());
        // 空区间
        let empty_span = MuteSpans {
            spans: vec![MuteSpan {
                start_ms: 300,
                end_ms: 300,
                reason: MuteReason::NonSpeech,
            }],
        };
        assert!(!contract(empty_span).verify_mute_spans());
        // 重叠/乱序
        let overlapping = MuteSpans {
            spans: vec![
                MuteSpan {
                    start_ms: 0,
                    end_ms: 500,
                    reason: MuteReason::Filler,
                },
                MuteSpan {
                    start_ms: 400,
                    end_ms: 800,
                    reason: MuteReason::Filler,
                },
            ],
        };
        assert!(!contract(overlapping).verify_mute_spans());
    }

    #[test]
    fn invalid_sample_rate_yields_zero_duration() {
        let mut zeroed = contract(MuteSpans::default());
        zeroed.sample_rate_hz = 0;
        assert_eq!(zeroed.source_duration_ms(), 0);
        // 任何非空 span 在 0 时长域内都不合法
        let spans = MuteSpans {
            spans: vec![MuteSpan {
                start_ms: 0,
                end_ms: 1,
                reason: MuteReason::Filler,
            }],
        };
        zeroed.mute_spans = spans;
        assert!(!zeroed.verify_mute_spans());
    }

    #[test]
    fn mute_reason_domain_is_closed_at_serde_layer() {
        // 变异负例（MuteReasonDomain 规则种子）：Substitute 域 reason 越入静音域必拒
        for bad_reason in ["\"asr_error\"", "\"self_correction\""] {
            let bad = format!(r#"{{"start_ms":0,"end_ms":1,"reason":{bad_reason}}}"#);
            assert!(
                serde_json::from_str::<MuteSpan>(&bad).is_err(),
                "out-of-domain reason {bad_reason} must be rejected"
            );
        }
    }

    #[test]
    fn verify_mute_spans_uses_floor_division_total() {
        // K7：total 恒由契约自派生（样本数÷采样率向下取整），不接受调用方口径
        // ——16_001 样本 @16kHz → 1000ms，end=1001 的 span 越界必杀
        let contract = ProcessedAudioContract {
            source_pcm_samples: 16_001,
            rendered_pcm_samples: 16_001,
            sample_rate_hz: 16_000,
            mute_spans: MuteSpans {
                spans: vec![MuteSpan {
                    start_ms: 0,
                    end_ms: 1_001,
                    reason: MuteReason::Filler,
                }],
            },
        };
        assert_eq!(contract.source_duration_ms(), 1_000);
        assert!(!contract.verify_mute_spans());
    }

    #[test]
    fn contract_serde_roundtrip() {
        assert_eq!(
            roundtrip(&contract(MuteSpans::default())),
            contract(MuteSpans::default())
        );
    }
}
