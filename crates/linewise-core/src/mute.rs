//! 静音契约类型（ADR-U0-01 不删时双断言＋三级降级语义的类型级表达）。
//!
//! mute 计算（core 纯逻辑）与渲染（media 只执行归零＋fade）分层；
//! 静音只改音量、**音频时长不变**（D1 用户终审）。

use crate::edit_script::Reason;
use serde::{Deserialize, Serialize};

/// 单个静音区间（mute_spans 表行形态；processed_audio 聚合子结构）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MuteSpan {
    /// 起始（毫秒，含）
    pub start_ms: u64,
    /// 结束（毫秒，不含）
    pub end_ms: u64,
    /// 静音原因（源自触发静音的编辑操作 [`Reason`]）
    pub reason: Reason,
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
            self.source_pcm_samples * 1000 / self.sample_rate_hz as u64
        }
    }

    /// 断言②的区间定义域侧：mute spans 单调、不重叠、落在 `[0, source_duration_ms]`。
    /// （覆盖段样本全零属解码域校验，由 LLD1 渲染器与 golden 夹具承载。）
    pub fn verify_mute_spans(&self) -> bool {
        let total = self.source_duration_ms();
        let mut prev_end = 0;
        for span in &self.mute_spans.spans {
            if span.start_ms >= span.end_ms || span.end_ms > total || span.start_ms < prev_end {
                return false;
            }
            prev_end = span.end_ms;
        }
        true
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
                    reason: Reason::Filler,
                },
                MuteSpan {
                    start_ms: 600,
                    end_ms: 900,
                    reason: Reason::StutterRepeat,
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
                reason: Reason::Filler,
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
                reason: Reason::NonSpeech,
            }],
        };
        assert!(!contract(empty_span).verify_mute_spans());
        // 重叠/乱序
        let overlapping = MuteSpans {
            spans: vec![
                MuteSpan {
                    start_ms: 0,
                    end_ms: 500,
                    reason: Reason::Filler,
                },
                MuteSpan {
                    start_ms: 400,
                    end_ms: 800,
                    reason: Reason::Filler,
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
                reason: Reason::Filler,
            }],
        };
        zeroed.mute_spans = spans;
        assert!(!zeroed.verify_mute_spans());
    }

    #[test]
    fn contract_serde_roundtrip() {
        assert_eq!(
            roundtrip(&contract(MuteSpans::default())),
            contract(MuteSpans::default())
        );
    }
}
