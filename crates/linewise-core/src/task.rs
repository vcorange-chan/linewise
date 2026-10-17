//! 任务外层状态与派发偏序（ADR-U0-05 Q16 七值定名＋Dispatched 落盘序）、
//! 取消结算三态（ADR-U0-03）。

use serde::{Deserialize, Serialize};
use std::fmt;

/// 任务外层生命周期状态。
///
/// 七值定名冻结（ADR-U0-05 Q16，原为推导名）＋终态沿用（Completed/Cancelled）；
/// 进 pipeline_spec 首版手写迁移表。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskLifecycle {
    /// 排队（§10.5 第二任务默认入队）
    Queued,
    /// 处理中（provider 派发偏序见 [`DispatchStep`]）
    Active,
    /// 等待重试（Ambiguous 错误落此态，只沿原 task_id 查账、禁直接重发）
    AwaitingRetry,
    /// 需人工处置
    NeedsManual,
    /// 取消中（结算态见 [`CancelSettlement`]）
    Cancelling,
    /// 中断（崩溃/断电后待恢复）
    Interrupted,
    /// 恢复中
    Restoring,
    /// 终态（沿用）：已完成
    Completed,
    /// 终态（沿用）：已取消；终态事件携带 [`CancelSettlement`]
    Cancelled,
}

impl TaskLifecycle {
    /// 是否终态（Completed / Cancelled）。
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled)
    }
}

/// 处理工序阶段（`TaskStageChanged` 事件的类型化枚举，06 §3.1）。
///
/// `Export`＝学习数据导出（错题/复习 JSON，用户可取文件）；
/// 处理产物（视频/音频）不打包导出；学习总结导出列未来需求登记（ADR-U0-05 Q21）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// 语音识别
    Asr,
    /// 切句
    Segment,
    /// 补全（refill）
    Refill,
    /// 重切句
    Resegment,
    /// 清洗改写
    Rewrite,
    /// 静音
    Mute,
    /// 翻译
    Translate,
    /// 学习数据导出
    Export,
}

/// Dispatched 派发偏序步骤（#9 outbox 纪律，ADR-U0-05 Q16）：
/// `意图落盘（Dispatched）→ 发送 → 原始响应先落盘 → 解析 → 推进状态`。
///
/// 不是第八个生命周期态，是 Active 内 provider 派发的偏序；
/// trace checker 断言**任何网络副作用（Sent 起）前必有 Dispatched 落盘事件**。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchStep {
    /// 意图落盘（Dispatched）——派发偏序第一步，先于一切网络副作用
    Dispatched,
    /// 网络发送
    Sent,
    /// 原始响应先落盘
    ResponsePersisted,
    /// 解析完成
    Parsed,
    /// 推进状态
    StateAdvanced,
}

impl DispatchStep {
    /// 偏序秩（仅用于顺序校验；越大越靠后）。
    pub const fn rank(self) -> u8 {
        match self {
            Self::Dispatched => 0,
            Self::Sent => 1,
            Self::ResponsePersisted => 2,
            Self::Parsed => 3,
            Self::StateAdvanced => 4,
        }
    }
}

/// 派发偏序违规（trace checker 判非法的载荷）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchOrderError {
    /// 首个落盘事件不是 Dispatched（网络副作用先于意图落盘）
    MissingDispatched {
        /// 实际首步
        first: DispatchStep,
    },
    /// 步骤乱序或重复
    OutOfOrder {
        /// 违规位置（trace 下标）
        at: usize,
        /// 前一步
        prev: DispatchStep,
        /// 当前步
        next: DispatchStep,
    },
}

impl fmt::Display for DispatchOrderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingDispatched { first } => {
                write!(
                    f,
                    "dispatch trace must start with Dispatched, got {first:?}"
                )
            }
            Self::OutOfOrder { at, prev, next } => {
                write!(
                    f,
                    "dispatch step out of order at {at}: {prev:?} -> {next:?}"
                )
            }
        }
    }
}

impl std::error::Error for DispatchOrderError {}

/// 校验一段派发 trace 的偏序：首步必须 Dispatched、秩严格递增（无回退无重复）。
///
/// **只查序、不查完备性**：跳步（如 `Dispatched → StateAdvanced`）与任意
/// 崩溃前缀均合法（R8-3 声明）；步骤完备性由状态机迁移表（13-LLD2）
/// 保证，本函数不校验。
pub fn validate_dispatch_order(log: &[DispatchStep]) -> Result<(), DispatchOrderError> {
    let Some(first) = log.first() else {
        return Ok(());
    };
    if *first != DispatchStep::Dispatched {
        return Err(DispatchOrderError::MissingDispatched { first: *first });
    }
    for (at, pair) in log.windows(2).enumerate() {
        let (prev, next) = (pair[0], pair[1]);
        if next.rank() <= prev.rank() {
            return Err(DispatchOrderError::OutOfOrder {
                at: at + 1,
                prev,
                next,
            });
        }
    }
    Ok(())
}

/// 取消结算三态（ADR-U0-03；`AsrProvider.cancel` 的返回）。
///
/// 只落供应商真实提供的数字；Unknown 不估算、不替供应商编造数字。
/// 语义条款：已发生用量必计、取消后不再产生新计量、契约不承诺取消免费。
///
/// 入站严格键集（A2 严格分支）：serde 内部 tag 枚举的
/// `deny_unknown_fields` 官方无效（未知字段静默丢弃），故 [`Deserialize`]
/// 手写——先收全量、按 `kind` 白名单分派到 `deny_unknown_fields`
/// 载荷结构，多余字段必拒——ADR-U0-03「Unknown 路径 DTO 不得出现
/// 估算值字段」负例由此可达。本 DTO 契约面为 JSON（FFI/OpenAPI），
/// 入站仅支持自描述格式。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CancelSettlement {
    /// 供应商已给出真实用量。
    KnownUsage {
        /// 已发生计费用量（毫秒）——只落供应商真实提供的数字
        billable_ms: u64,
        /// 用量凭证（供应商回执引用；商业版同步至服务端）
        usage_proof: String,
    },
    /// 已发出取消、用量未回；沿原 task_id 查账后回填。
    PendingSettlement {
        /// 查询凭证（沿原 task_id 查账的凭据）
        query_proof: String,
    },
    /// 无法获知；不估算（DTO 不携带任何估算值字段）。
    Unknown,
}

/// 内部 tag 拆分：`(tag 字面量, 去 tag 后的载荷)`。
/// 非对象 / 缺 tag / tag 非字符串 → 报错（走 serde custom 通道）。
///
/// 严格键集 tagged 枚举的共用拆分器（serde 内部 tag 枚举的
/// `deny_unknown_fields` 官方无效，见 [`CancelSettlement`] 注）——
/// `CancelSettlement`（`kind`）与 guard（`verdict`/`outcome`/`kind`）、
/// scoring（`outcome`）的手写 [`Deserialize`] 均经此分派到
/// `deny_unknown_fields` 载荷结构。
pub(crate) fn split_tagged(
    value: serde_json::Value,
    tag: &str,
) -> Result<(String, serde_json::Value), String> {
    let mut map = match value {
        serde_json::Value::Object(map) => map,
        other => {
            return Err(format!(
                "expected object with field `{tag}`, got {}",
                json_type_name(&other)
            ))
        }
    };
    let kind = match map.remove(tag) {
        Some(serde_json::Value::String(kind)) => kind,
        Some(other) => {
            return Err(format!(
                "field `{tag}` must be a string, got {}",
                json_type_name(&other)
            ))
        }
        None => return Err(format!("missing field `{tag}`")),
    };
    Ok((kind, serde_json::Value::Object(map)))
}

/// `serde_json::Value` 的 JSON 类型名（错误信息用）。
pub(crate) fn json_type_name(value: &serde_json::Value) -> &'static str {
    match value {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

impl<'de> Deserialize<'de> for CancelSettlement {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct KnownUsageFields {
            billable_ms: u64,
            usage_proof: String,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct PendingSettlementFields {
            query_proof: String,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct UnknownFields {}

        let value = serde_json::Value::deserialize(deserializer)?;
        let (kind, fields) = split_tagged(value, "kind").map_err(D::Error::custom)?;
        match kind.as_str() {
            "known_usage" => {
                let f: KnownUsageFields =
                    serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::KnownUsage {
                    billable_ms: f.billable_ms,
                    usage_proof: f.usage_proof,
                })
            }
            "pending_settlement" => {
                let f: PendingSettlementFields =
                    serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::PendingSettlement {
                    query_proof: f.query_proof,
                })
            }
            "unknown" => {
                serde_json::from_value::<UnknownFields>(fields).map_err(D::Error::custom)?;
                Ok(Self::Unknown)
            }
            other => Err(D::Error::custom(format!(
                "unknown variant `{other}`, expected one of `known_usage`, `pending_settlement`, `unknown`"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let json = serde_json::to_string(value).expect("serialize");
        serde_json::from_str(&json).expect("deserialize")
    }

    #[test]
    fn task_lifecycle_serde_roundtrip_and_terminal() {
        let all = [
            TaskLifecycle::Queued,
            TaskLifecycle::Active,
            TaskLifecycle::AwaitingRetry,
            TaskLifecycle::NeedsManual,
            TaskLifecycle::Cancelling,
            TaskLifecycle::Interrupted,
            TaskLifecycle::Restoring,
            TaskLifecycle::Completed,
            TaskLifecycle::Cancelled,
        ];
        assert_eq!(roundtrip(&all), all);
        for state in all {
            let terminal = matches!(state, TaskLifecycle::Completed | TaskLifecycle::Cancelled);
            assert_eq!(state.is_terminal(), terminal, "{state:?}");
        }
    }

    #[test]
    fn stage_serde_names_match_event_catalog() {
        // 06 §3.1 Stage 类型化枚举：asr/segment/refill/resegment/rewrite/mute/translate/export
        assert_eq!(serde_json::to_string(&Stage::Asr).unwrap(), r#""asr""#);
        assert_eq!(
            serde_json::to_string(&Stage::Segment).unwrap(),
            r#""segment""#
        );
        assert_eq!(
            serde_json::to_string(&Stage::Refill).unwrap(),
            r#""refill""#
        );
        assert_eq!(
            serde_json::to_string(&Stage::Resegment).unwrap(),
            r#""resegment""#
        );
        assert_eq!(
            serde_json::to_string(&Stage::Rewrite).unwrap(),
            r#""rewrite""#
        );
        assert_eq!(serde_json::to_string(&Stage::Mute).unwrap(), r#""mute""#);
        assert_eq!(
            serde_json::to_string(&Stage::Translate).unwrap(),
            r#""translate""#
        );
        assert_eq!(
            serde_json::to_string(&Stage::Export).unwrap(),
            r#""export""#
        );
        assert_eq!(
            roundtrip(&(Stage::Asr, Stage::Export)),
            (Stage::Asr, Stage::Export)
        );
    }

    #[test]
    fn dispatch_order_positive() {
        let trace = [
            DispatchStep::Dispatched,
            DispatchStep::Sent,
            DispatchStep::ResponsePersisted,
            DispatchStep::Parsed,
            DispatchStep::StateAdvanced,
        ];
        assert_eq!(validate_dispatch_order(&trace), Ok(()));
        // 允许未走完的偏序前缀（崩溃点任意）
        assert_eq!(validate_dispatch_order(&trace[..3]), Ok(()));
        assert_eq!(validate_dispatch_order(&[]), Ok(()));
    }

    #[test]
    fn dispatch_order_negative_sent_before_dispatched() {
        // 变异负例：网络副作用先于意图落盘——trace 必判非法（ADR-U0-05 Q16）
        let trace = [DispatchStep::Sent, DispatchStep::Dispatched];
        assert_eq!(
            validate_dispatch_order(&trace),
            Err(DispatchOrderError::MissingDispatched {
                first: DispatchStep::Sent
            })
        );
    }

    #[test]
    fn dispatch_order_negative_repeat_and_regression() {
        let repeated = [
            DispatchStep::Dispatched,
            DispatchStep::Sent,
            DispatchStep::Sent,
        ];
        assert_eq!(
            validate_dispatch_order(&repeated),
            Err(DispatchOrderError::OutOfOrder {
                at: 2,
                prev: DispatchStep::Sent,
                next: DispatchStep::Sent
            })
        );
        let regressed = [
            DispatchStep::Dispatched,
            DispatchStep::Sent,
            DispatchStep::ResponsePersisted,
            DispatchStep::Parsed,
            DispatchStep::ResponsePersisted,
        ];
        assert!(matches!(
            validate_dispatch_order(&regressed),
            Err(DispatchOrderError::OutOfOrder { at: 4, .. })
        ));
    }

    #[test]
    fn cancel_settlement_serde_roundtrip_three_states() {
        let states = vec![
            CancelSettlement::KnownUsage {
                billable_ms: 4_200,
                usage_proof: "receipt-001".to_string(),
            },
            CancelSettlement::PendingSettlement {
                query_proof: "task-abc".to_string(),
            },
            CancelSettlement::Unknown,
        ];
        assert_eq!(roundtrip(&states), states);
        // Unknown 路径不得出现估算值字段（ADR-U0-03 负例判据）
        assert_eq!(
            serde_json::to_string(&CancelSettlement::Unknown).unwrap(),
            r#"{"kind":"unknown"}"#
        );
    }

    #[test]
    fn cancel_settlement_outbound_literals_are_frozen() {
        // 出站字面量 golden：三态形态双锁（与 Unknown 的 {"kind":"unknown"} 合成全量）
        let known = CancelSettlement::KnownUsage {
            billable_ms: 4_200,
            usage_proof: "receipt-001".to_string(),
        };
        assert_eq!(
            serde_json::to_string(&known).unwrap(),
            r#"{"kind":"known_usage","billable_ms":4200,"usage_proof":"receipt-001"}"#
        );
        let pending = CancelSettlement::PendingSettlement {
            query_proof: "task-abc".to_string(),
        };
        assert_eq!(
            serde_json::to_string(&pending).unwrap(),
            r#"{"kind":"pending_settlement","query_proof":"task-abc"}"#
        );
    }

    #[test]
    fn cancel_settlement_strict_keyset_rejects_extra_fields() {
        // ADR-U0-03 负例判据：Unknown 路径携带估算值字段必杀（内部 tag 枚举
        // 的 deny_unknown_fields 官方无效，严格性由手写 Deserialize 承载）
        assert!(serde_json::from_str::<CancelSettlement>(
            r#"{"kind":"unknown","billable_ms":123}"#
        )
        .is_err());
        // 已知变体多余字段同样必拒（全部内部 tag 变体严格，非 Unknown 独有）
        assert!(serde_json::from_str::<CancelSettlement>(
            r#"{"kind":"known_usage","billable_ms":1,"usage_proof":"r","charged":true}"#
        )
        .is_err());
        // 未知 kind / 裸字符串 / 缺字段 / kind 非字符串 必拒
        assert!(serde_json::from_str::<CancelSettlement>(r#"{"kind":"mystery"}"#).is_err());
        assert!(serde_json::from_str::<CancelSettlement>(r#""unknown""#).is_err());
        assert!(serde_json::from_str::<CancelSettlement>(
            r#"{"kind":"known_usage","billable_ms":1}"#
        )
        .is_err());
        assert!(serde_json::from_str::<CancelSettlement>(r#"{"kind":42}"#).is_err());
    }
}
