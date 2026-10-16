//! 隐私同意状态（ADR-U0-05 Q13；06 §3.7 授权状态机）。
//!
//! 同意流 **scope 首版不设枚举**（无枚举一揽子：单一语义＝云端处理授权，
//! 用户裁定 0018）。告知策略＝产品隐私文件文本＋商业版会员付费时一次性告知；
//! 功能触发时一概不告知、不弹窗、不打断学习操作（红线 1 告知侧延伸：
//! 预检查/估价/弹窗打扰与告知打断同罪）。
//!
//! 概念厘清：「某内容是否进入公共缓存」的隐私分类另属
//! [`crate::cache::CacheEntryClass`]（ADR-U0-07 承载）——两概念分立、不得混用。
//! 开源版本地处理不出端，不触发同意门。

use serde::{Deserialize, Serialize};

/// 云端处理授权状态（ViewState.consent 投影源；`CloudConsentChanged` 事件驱动）。
///
/// 未同意时需上云的命令返回 `LW-CORE-CONSENT-REQUIRED`，壳凭错误码与
/// ViewState 渲染同意提示（`prompt_pending`），不自持逻辑；
/// 拒绝后降级路径＝路由回本地 ASR，本地不可用则显式呈现原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsentState {
    /// 是否已授权云端处理（一揽子，无 scope 枚举）
    pub granted: bool,
    /// 是否有待处理的同意提示（壳渲染同意提示的依据）
    pub prompt_pending: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consent_state_serde_roundtrip() {
        let state = ConsentState {
            granted: true,
            prompt_pending: false,
        };
        let json = serde_json::to_string(&state).expect("serialize");
        assert_eq!(json, r#"{"granted":true,"prompt_pending":false}"#);
        let back: ConsentState = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, state);
    }

    #[test]
    fn consent_state_has_no_scope_field() {
        // ADR-U0-05 Q13：同意流无 scope 枚举——带 scope 字段的 DTO 必拒
        // （与缓存隐私分类 CacheEntryClass 分立，两概念不得混入彼此）
        let bad = r#"{"granted":true,"prompt_pending":false,"scope":"public_cache"}"#;
        assert!(serde_json::from_str::<ConsentState>(bad).is_err());
    }
}
