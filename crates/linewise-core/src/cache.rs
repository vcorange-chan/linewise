//! 译文缓存键与隐私分类（ADR-U0-07）。
//!
//! 注意两个概念分立、不得混用（ADR-U0-05 Q13 厘清）：
//! - **同意流 scope**＝无枚举一揽子授权（见 [`crate::consent`]）；
//! - **缓存进入的隐私分类**＝本模块 [`CacheEntryClass`]（五期共识 #12）。

use serde::{Deserialize, Serialize};

/// 译文缓存键（五元组，发布前冻结；ADR-U0-07）。
///
/// 规范化算法版本进键——算法升级＝新键空间、旧缓存自然失效；
/// 发布后改键＝全量缓存作废，故结构发布前冻结。
/// 命中语义：键任一分量变（换规范化版本/源语言/…）→ 必不命中。
/// ER 列名映射（R6 注）：ER `translation_cache_local` 列名 `norm_version`/
/// `norm_hash` 对应本键字段 `normalize_algo_version`/`sentence_hash`
/// （core 侧命名自述优先，映射表在 storage 批迁移处固化）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranslationCacheKey {
    /// 规范化算法版本（进键：升级即新键空间）
    pub normalize_algo_version: u32,
    /// 源语言（BCP-47）
    pub src_lang: String,
    /// 目标语言（BCP-47）
    pub tgt_lang: String,
    /// 句规范化哈希（hex 摘要）
    pub sentence_hash: String,
    /// 上下文槽位：**公共域恒 `None`（冻结条款，保命中率）**；
    /// 私域是否填充＝L5 实现选项，不进本次冻结。
    /// 公共域键一律经 [`TranslationCacheKey::public_key`] 构造
    /// （编译时约定：不接受 context 值）。
    pub context: Option<String>,
}

impl TranslationCacheKey {
    /// 公共域键构造：`context` 恒 `None`（冻结条款——公共缓存只收标准素材库句 MT，
    /// 键恒五元组带空 context 槽，保命中率）。
    pub fn public_key(
        normalize_algo_version: u32,
        src_lang: String,
        tgt_lang: String,
        sentence_hash: String,
    ) -> Self {
        Self {
            normalize_algo_version,
            src_lang,
            tgt_lang,
            sentence_hash,
            context: None,
        }
    }
}

/// 缓存条目的隐私分类（ADR-U0-07 隐私分治；与同意流 scope 是两个概念、不混用）。
///
/// 公共缓存只收标准素材库句子 MT；私域课程/付费教材/明示私密内容
/// **物理不入公共缓存**（查询/写入公共缓存必 miss）；自导入素材默认账号内
/// 缓存（暂并入 `PrivateNeverPublic` 语义、由 context 槽承载行为——
/// 第三态待 #12 隐私分类枚举用户裁定后处置，R7 登记）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheEntryClass {
    /// 标准素材库句 MT：可进公共缓存（context 恒 None）
    Public,
    /// 私域内容：物理不入公共缓存档
    PrivateNeverPublic,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let json = serde_json::to_string(value).expect("serialize");
        serde_json::from_str(&json).expect("deserialize")
    }

    #[test]
    fn cache_key_serde_roundtrip() {
        let key = TranslationCacheKey {
            normalize_algo_version: 1,
            src_lang: "en".to_string(),
            tgt_lang: "zh-CN".to_string(),
            sentence_hash: "9f2c…".to_string(),
            context: None,
        };
        assert_eq!(roundtrip(&key), key);
    }

    #[test]
    fn public_key_forces_none_context() {
        // 冻结条款的类型级表达：公共域键 context 恒 None
        let key = TranslationCacheKey::public_key(
            1,
            "en".to_string(),
            "zh-CN".to_string(),
            "hash".to_string(),
        );
        assert_eq!(key.context, None);
        let json = serde_json::to_string(&key).expect("serialize");
        assert_eq!(
            json,
            r#"{"normalize_algo_version":1,"src_lang":"en","tgt_lang":"zh-CN","sentence_hash":"hash","context":null}"#
        );
    }

    #[test]
    fn key_component_change_breaks_equality() {
        // ADR-U0-07 命中判据：键任一分量变 → 必不命中（类型层：键不等）
        let base = TranslationCacheKey::public_key(
            1,
            "en".to_string(),
            "zh-CN".to_string(),
            "h".to_string(),
        );
        let mut variant = base.clone();
        variant.normalize_algo_version = 2;
        assert_ne!(variant, base);
        let mut variant = base.clone();
        variant.src_lang = "ja".to_string();
        assert_ne!(variant, base);
        let mut variant = base.clone();
        variant.tgt_lang = "ko".to_string();
        assert_ne!(variant, base);
        let mut variant = base.clone();
        variant.sentence_hash = "h2".to_string();
        assert_ne!(variant, base);
        let mut variant = base.clone();
        variant.context = Some("course-7".to_string());
        assert_ne!(variant, base);
    }

    #[test]
    fn cache_entry_class_serde_roundtrip() {
        assert_eq!(
            serde_json::to_string(&CacheEntryClass::Public).unwrap(),
            r#""public""#
        );
        assert_eq!(
            serde_json::to_string(&CacheEntryClass::PrivateNeverPublic).unwrap(),
            r#""private_never_public""#
        );
        assert_eq!(
            roundtrip(&CacheEntryClass::PrivateNeverPublic),
            CacheEntryClass::PrivateNeverPublic
        );
    }
}
