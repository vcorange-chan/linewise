//! FSRS 复习卡片类型（用户定案 FSRS=A，**裁定 #68/0021**：复习卡片 v1＝
//! 句级卡＋错词记录；ADR-U0-02）。
//!
//! 卡片粒度＝**句级卡**（sentence_id 单主键）——「句级＋错词级两层**复习卡**」
//! 无五期共识与用户裁定来源，不进 v1 冻结；错词级**复习卡**登记 #21 计划
//! 需求册待用户裁定，trait/schema 只增不改留扩展。（错词**记录**≠错词级
//! 复习卡：前者已由 #68 裁定保留，见 [`WrongWordRecord`]。）
//! fsrs_state 字段集冻结为 stability/difficulty/lapses/reps/last_review_at
//! （Q17 裁定）：**服务端全记、UI 一律不显**（红线 3：界面只露四按钮，
//! ViewState/ViewContract 字段准入清单无 stability/difficulty——
//! SrsQueueSnapshot 对外仅露 sentence_id/due_at 投影＋档位统计（06 类图
//! SrsQueueEntry），本类型整卡留 core）。
//! srs_records 为派生快照，由答题事件流（[`crate::practice`]）可重放；
//! 四档按钮语义＝FSRS rating（忘了→again/困难→hard/良好→good/简单→easy），
//! 间隔由调度器按记忆模型计算，文档不定义固定数值间隔。

use serde::{Deserialize, Serialize};

/// User-facing learning preference; scheduler weights and card state stay private.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawLearningSettings")]
pub struct LearningSettings {
    desired_retention: f32,
    study_limits: crate::study::StudyLimits,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLearningSettings {
    desired_retention: f32,
    #[serde(default)]
    study_limits: crate::study::StudyLimits,
}
impl LearningSettings {
    pub fn new(desired_retention: f32) -> Result<Self, crate::fsrs::InvalidFsrsParams> {
        crate::fsrs::FsrsParams::new(
            crate::fsrs::DEFAULT_WEIGHTS,
            desired_retention,
            crate::fsrs::DEFAULT_MAXIMUM_INTERVAL_DAYS,
        )?;
        Ok(Self {
            desired_retention,
            study_limits: Default::default(),
        })
    }
    pub fn desired_retention(&self) -> f32 {
        self.desired_retention
    }
    pub fn study_limits(&self) -> crate::study::StudyLimits {
        self.study_limits
    }
    pub fn with_study_limits(mut self, limits: crate::study::StudyLimits) -> Self {
        self.study_limits = limits;
        self
    }
    pub fn with_retention(&self, retention: f32) -> Result<Self, crate::fsrs::InvalidFsrsParams> {
        Ok(Self::new(retention)?.with_study_limits(self.study_limits))
    }
    pub fn fsrs_params(&self) -> crate::fsrs::FsrsParams {
        crate::fsrs::FsrsParams::new(
            crate::fsrs::DEFAULT_WEIGHTS,
            self.desired_retention,
            crate::fsrs::DEFAULT_MAXIMUM_INTERVAL_DAYS,
        )
        .expect("validated learning settings")
    }
}
impl Default for LearningSettings {
    fn default() -> Self {
        Self {
            desired_retention: crate::fsrs::DEFAULT_DESIRED_RETENTION,
            study_limits: Default::default(),
        }
    }
}
impl TryFrom<RawLearningSettings> for LearningSettings {
    type Error = crate::fsrs::InvalidFsrsParams;
    fn try_from(raw: RawLearningSettings) -> Result<Self, Self::Error> {
        Ok(Self::new(raw.desired_retention)?.with_study_limits(raw.study_limits))
    }
}

/// 句级复习卡（srs_records 行形态；sentence_id 单主键）。
/// ER 列形态映射（R6 注）：ER `srs_records.fsrs_state` 为单列 text 内嵌
/// `{stability,difficulty,lapses,reps,last_review_at}`；core 扁平化为顶层
/// 字段（类型安全收益），列名映射在 storage 批迁移处固化。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceCard {
    /// 所属句（srs_records 主键）
    pub sentence_id: String,
    /// 下次到期时间（i64 ms UTC）
    pub due_at: i64,
    /// FSRS stability（记忆稳定性）——落库记录、UI 不显
    pub stability: f32,
    /// FSRS difficulty（难度）——落库记录、UI 不显
    pub difficulty: f32,
    /// 复习次数
    pub reps: u32,
    /// 遗忘（lapse）次数
    pub lapses: u32,
    /// 最近一次复习时间（i64 ms UTC）——落库记录、UI 不显
    pub last_review_at: i64,
    /// 快照更新时间（i64 ms UTC；派生快照重放时钟）
    pub updated_at: i64,
}

/// 错词记录（用户定案 FSRS=A，**裁定 #68/0021**）：**非 FSRS 调度**——
/// 不进 srs_records、不产生到期与间隔；服务端全记、UI 不显；入错题表
/// wrong_words 供画像/推荐。字段集以 wrong_words 表迁移链为准（ER 冻结
/// 四列两主键，serde 形态随链版本演进）；错词级**复习卡**仍登记 #21 待裁。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WrongWordRecord {
    /// 所属句
    pub sentence_id: String,
    /// 错词文本
    pub word: String,
    /// 首次记错时间（i64 ms UTC）
    pub first_wrong_at: i64,
    /// 累计记错次数
    pub count: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let json = serde_json::to_string(value).expect("serialize");
        serde_json::from_str(&json).expect("deserialize")
    }

    #[test]
    fn sentence_card_serde_roundtrip() {
        let card = SentenceCard {
            sentence_id: "sent-042".to_string(),
            due_at: 1_761_000_000_000,
            stability: 3.5,
            difficulty: 5.0,
            reps: 4,
            lapses: 1,
            last_review_at: 1_760_000_000_000,
            updated_at: 1_760_000_000_001,
        };
        assert_eq!(roundtrip(&card), card);
    }

    #[test]
    fn sentence_card_unknown_field_is_rejected() {
        // 变异负例：加未知字段必杀（fsrs_state 字段集冻结，不得旁加）
        let bad = r#"{"sentence_id":"s","due_at":0,"stability":1.0,"difficulty":1.0,"reps":0,"lapses":0,"last_review_at":0,"updated_at":0,"ease_factor":2.5}"#;
        assert!(serde_json::from_str::<SentenceCard>(bad).is_err());
    }

    #[test]
    fn wrong_word_record_serde_roundtrip() {
        let record = WrongWordRecord {
            sentence_id: "sent-042".to_string(),
            word: "pronunciation".to_string(),
            first_wrong_at: 1_760_000_000_000,
            count: 3,
        };
        assert_eq!(roundtrip(&record), record);
    }
}
