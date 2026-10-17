//! FSRS 复习调度器纯逻辑（ADR-U0-02；03-PRD §7 唯一事实源；06 §10.1）。
//!
//! 卡片粒度＝句级卡（[`SentenceCard`]）；四档自评＝FSRS rating
//! （忘了→again／困难→hard／良好→good／简单→easy，PRD §7）；间隔由记忆
//! 模型计算，不设固定数值间隔。记忆模型＝**FSRS-5 长期递推**（难度
//! 均值回归目标固定 `D0(4)`；无 short-term stability、无 linear
//! damping——rs-fsrs 同口径）＋FSRS-5 官方缺省 19 权重（来源：
//! awesome-fsrs wiki「FSRS-5 Default parameters」；可整体替换为训练
//! 产物，替换时公式不变）。全链路 f32（IEEE-754 严格舍入，跨平台
//! 确定），与官方 f64 参考值有 ≤1e-4 量级差：
//! - 初始稳定度 `S0(G) = w[G−1]`；初始难度 `D0(G) = clamp(w4 − e^(w5·(G−1)) + 1, 1, 10)`；
//! - 难度递推 `D' = clamp(w7·D0(4) + (1−w7)·(D − w6·(G−3)), 1, 10)`（均值
//!   回归目标固定 `D0(4)`＝Easy 初值——FSRS-5 口径，≤4.5 为 D0(3)）；
//! - 成功复习 `S' = S·(1 + e^w8·(11−D)·S^(−w9)·(e^(w10·(1−R)) − 1)·hardPenalty·easyBonus)`
//!   （hardPenalty＝w15（仅 hard）、easyBonus＝w16（仅 easy））；
//! - 遗忘 `S' = w11·D^(−w12)·((S+1)^w13 − 1)·e^(w14·(1−R))`；
//!   稳定度递推取**更新前**难度（ts/py-fsrs 开源实现同口径）；
//! - 间隔 `I(r,S) = S/FACTOR·(r^(1/DECAY) − 1)`，round 后 clamp 到
//!   `[1, maximum_interval_days]` 天；r=0.9 时 `I=S`（FACTOR 与 DECAY 共轭）。
//!
//! 快照桥接（ViewState 批待落地，先登记防两套口径）：[`DailyQueue`]
//! 是纯调度中间量；对外 `SrsQueueSnapshot`（06 类图）按 ViewState 准入
//! 收窄——只露 sentence_id/due_at 投影＋档位统计（due_new/due_review），
//! stability/difficulty 等内部字段留 core（learning.rs 准入清单）。
//!
//! 错词记录（[`WrongWordRecord`]）**不做 FSRS 调度**（裁定 #68/0021）：仅
//! 错题画像计数，见 [`new_wrong_word`]/[`bump_wrong_word`]。
//! fsrs_state 五字段（Q17 冻结）服务端全记、UI 不显。集成点：scoring 产出
//! →调度输入（06 §10.1）。三不变量（间隔单调不减／错卡重置／配额守恒）
//! 表驱动测试见本模块 tests。

use crate::learning::{SentenceCard, WrongWordRecord};
use serde::{Deserialize, Serialize};

/// FSRS 幂律遗忘曲线指数（标准值 −0.5）。
pub const DECAY: f32 = -0.5;
/// 遗忘曲线因子＝`0.9^(1/DECAY) − 1`＝19/81（与 R(S)=0.9 共轭）。
pub const FACTOR: f32 = 19.0 / 81.0;
/// 一天折算毫秒（i64 ms UTC 口径）。
pub const MS_PER_DAY: i64 = 86_400_000;
/// 缺省目标记忆保持率（设置页可调，PRD §7）。
pub const DEFAULT_DESIRED_RETENTION: f32 = 0.9;
/// 缺省间隔上限（天）＝100 年（FSRS 标准 maximum_interval）。
pub const DEFAULT_MAXIMUM_INTERVAL_DAYS: u32 = 36_500;
/// 稳定度下限（天）。
const STABILITY_MIN: f32 = 0.1;
/// 难度范围 [1,10]。
const DIFFICULTY_MIN: f32 = 1.0;
const DIFFICULTY_MAX: f32 = 10.0;

/// FSRS-5 官方缺省 19 权重（来源：awesome-fsrs wiki「FSRS-5 Default
/// parameters」，open-spaced-repetition 发布）：`w[0..3]` 初始稳定度、
/// `w[4..7]` 难度、`w[8..10]` 成功递推、`w[11..14]` 遗忘递推、
/// `w[15..16]` hard 罚/easy 奖；`w[17..18]` 属 short-term stability，
/// 本实现预留不用（同日复习走长期支，见模块头口径声明）。
pub const DEFAULT_WEIGHTS: [f32; 19] = [
    0.40255, 1.18385, 3.173, 15.69105, 7.1949, 0.5345, 1.4604, 0.0046, 1.54575, 0.1192, 1.01925,
    1.9395, 0.11, 0.29605, 2.2698, 0.2315, 2.9898, 0.51655, 0.6621,
];

/// 四档自评＝FSRS rating（PRD §7：忘了→again／困难→hard／良好→good／
/// 简单→easy）；判别值 1..4 即 FSRS 评分 G。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rating {
    /// 忘了（G=1，遗忘）
    Again = 1,
    /// 困难（G=2）
    Hard = 2,
    /// 良好（G=3）
    Good = 3,
    /// 简单（G=4）
    Easy = 4,
}

/// FSRS 参数集：权重（可整体替换为训练产物）＋ desired_retention（设置页
/// 可调项，PRD §7）＋间隔上限。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawFsrsParams")]
pub struct FsrsParams {
    /// 19 权重（FSRS-5 参数集；替换训练产物时公式不变）
    w: [f32; 19],
    /// 目标记忆保持率 (0,1)；间隔按它反解（r=0.9 时 I=S）
    desired_retention: f32,
    /// 间隔上限（天）
    maximum_interval_days: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFsrsParams {
    w: [f32; 19],
    desired_retention: f32,
    maximum_interval_days: u32,
}

/// 非法配置在构造及反序列化边界被拒绝。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidFsrsParams(pub &'static str);

impl std::fmt::Display for InvalidFsrsParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid FSRS parameter: {}", self.0)
    }
}
impl std::error::Error for InvalidFsrsParams {}

impl TryFrom<RawFsrsParams> for FsrsParams {
    type Error = InvalidFsrsParams;
    fn try_from(raw: RawFsrsParams) -> Result<Self, Self::Error> {
        Self::new(raw.w, raw.desired_retention, raw.maximum_interval_days)
    }
}

impl Default for FsrsParams {
    fn default() -> Self {
        Self {
            w: DEFAULT_WEIGHTS,
            desired_retention: DEFAULT_DESIRED_RETENTION,
            maximum_interval_days: DEFAULT_MAXIMUM_INTERVAL_DAYS,
        }
    }
}

/// 一次调度的产出：新卡状态（srs_records 快照行形态）＋审计量。
/// 纯计算结果，不落库（落库的是内嵌 `card`）。
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduledCard {
    /// 新卡状态（含下次 due_at；updated_at＝本次复习时刻）
    pub card: SentenceCard,
    /// 计算所得间隔（天，clamp 后）
    pub interval_days: u32,
    /// 复习时可提取性 R（新卡恒 1.0）——落库记录、UI 不显（红线 3）
    pub retrievability: f32,
}

fn constrain_difficulty(d: f32) -> f32 {
    d.clamp(DIFFICULTY_MIN, DIFFICULTY_MAX)
}

impl FsrsParams {
    /// 唯一外部构造入口；字段私有，已验证参数不可被原地改坏。
    pub fn new(
        w: [f32; 19],
        desired_retention: f32,
        maximum_interval_days: u32,
    ) -> Result<Self, InvalidFsrsParams> {
        if !desired_retention.is_finite()
            || !(0.0..1.0).contains(&desired_retention)
            || desired_retention == 0.0
        {
            return Err(InvalidFsrsParams("desired_retention must be in (0, 1)"));
        }
        if maximum_interval_days == 0 {
            return Err(InvalidFsrsParams("maximum_interval_days must be positive"));
        }
        if w.iter().any(|w| !w.is_finite()) {
            return Err(InvalidFsrsParams("weights must be finite"));
        }
        Ok(Self {
            w,
            desired_retention,
            maximum_interval_days,
        })
    }

    /// 当前目标保持率。
    pub fn desired_retention(&self) -> f32 {
        self.desired_retention
    }
    /// 当前间隔上限。
    pub fn maximum_interval_days(&self) -> u32 {
        self.maximum_interval_days
    }
    /// 当前权重的只读引用。
    pub fn weights(&self) -> &[f32; 19] {
        &self.w
    }

    fn constrain_stability(&self, s: f32) -> f32 {
        s.clamp(STABILITY_MIN, self.maximum_interval_days as f32)
    }

    /// 初始稳定度（首评新卡）：`S0(G) = clamp(w[G−1], 0.1, max)`。
    pub fn init_stability(&self, rating: Rating) -> f32 {
        self.constrain_stability(self.w[rating as usize - 1])
    }

    /// 初始难度（首评新卡）：`D0(G) = clamp(w4 − e^(w5·(G−1)) + 1, 1, 10)`。
    pub fn init_difficulty(&self, rating: Rating) -> f32 {
        let g = rating as usize as f32;
        constrain_difficulty(self.w[4] - (self.w[5] * (g - 1.0)).exp() + 1.0)
    }

    /// 难度递推（均值回归，w7 权衡）：`D' = clamp(w7·D0(4) + (1−w7)·
    /// (D − w6·(G−3)), 1, 10)`——回归目标固定 `D0(4)`＝Easy 初值（
    /// `init_difficulty(Rating::Easy)`；FSRS-5 口径，≤4.5 为 D0(3)，
    /// rs-fsrs/ts-fsrs 同实现）。
    pub fn next_difficulty(&self, difficulty: f32, rating: Rating) -> f32 {
        let g = rating as usize as f32;
        constrain_difficulty(
            self.w[7] * self.init_difficulty(Rating::Easy)
                + (1.0 - self.w[7]) * (difficulty - self.w[6] * (g - 3.0)),
        )
    }

    /// 可提取性 `R(t,S) = exp(DECAY·ln(1 + FACTOR·t/S))`（幂律遗忘曲线）。
    /// `elapsed_ms < 0`（提前复习）按 0 计。前提：`stability > 0`。
    pub fn retrievability(&self, elapsed_ms: i64, stability: f32) -> f32 {
        let t_days = elapsed_ms.max(0) as f32 / MS_PER_DAY as f32;
        (1.0 + FACTOR * t_days / stability).powf(DECAY)
    }

    /// 稳定度递推（难度取**更新前**值）。成功（hard/good/easy）走增长支，
    /// again 走遗忘支（间隔重置的来源）。
    pub fn next_stability(
        &self,
        difficulty: f32,
        stability: f32,
        retrievability: f32,
        rating: Rating,
    ) -> f32 {
        if rating == Rating::Again {
            return self.constrain_stability(
                self.w[11]
                    * difficulty.powf(-self.w[12])
                    * ((stability + 1.0).powf(self.w[13]) - 1.0)
                    * (self.w[14] * (1.0 - retrievability)).exp(),
            );
        }
        let hard_penalty = if rating == Rating::Hard {
            self.w[15]
        } else {
            1.0
        };
        let easy_bonus = if rating == Rating::Easy {
            self.w[16]
        } else {
            1.0
        };
        self.constrain_stability(
            stability
                * (1.0
                    + self.w[8].exp()
                        * (11.0 - difficulty)
                        * stability.powf(-self.w[9])
                        * ((self.w[10] * (1.0 - retrievability)).exp() - 1.0)
                        * hard_penalty
                        * easy_bonus),
        )
    }

    /// 间隔（天）：`I(r,S) = S/FACTOR·(r^(1/DECAY) − 1)`，round 后 clamp 到
    /// `[1, maximum_interval_days]`。r=0.9 时 I=S（FACTOR/DECAY 共轭）。
    pub fn interval_days(&self, stability: f32) -> u32 {
        let raw = stability / FACTOR * (self.desired_retention.powf(1.0 / DECAY) - 1.0);
        (raw.round() as i64).clamp(1, self.maximum_interval_days as i64) as u32
    }

    /// 调度一次复习：`(card, rating, now)` → 新卡状态（新 due_at/五字段
    /// fsrs_state/计数）＋审计量。新卡（reps=0）走初始支；已见卡先算复习时
    /// 可提取性 R 再递推。lapses 只对**已见卡**的 again 递增（新卡无从遗忘）。
    pub fn schedule(&self, card: &SentenceCard, rating: Rating, now_ms: i64) -> ScheduledCard {
        let (stability, difficulty, retrievability) = if card.reps == 0 {
            (
                self.init_stability(rating),
                self.init_difficulty(rating),
                1.0,
            )
        } else {
            let r = self.retrievability(now_ms - card.last_review_at, card.stability);
            (
                self.next_stability(card.difficulty, card.stability, r, rating),
                self.next_difficulty(card.difficulty, rating),
                r,
            )
        };
        let interval_days = self.interval_days(stability);
        let new_card = SentenceCard {
            sentence_id: card.sentence_id.clone(),
            due_at: now_ms + interval_days as i64 * MS_PER_DAY,
            stability,
            difficulty,
            reps: card.reps + 1,
            lapses: card.lapses + u32::from(card.reps > 0 && rating == Rating::Again),
            last_review_at: now_ms,
            updated_at: now_ms,
        };
        ScheduledCard {
            card: new_card,
            interval_days,
            retrievability,
        }
    }
}

/// 每日配额（06 §10.1 三不变量之「每日新卡/复习卡配额守恒」的调度侧输入）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailyQuota {
    /// 每日新卡上限
    pub new_per_day: u32,
    /// 每日复习卡上限
    pub review_per_day: u32,
}

/// 每日队列构建结果。守恒口径：`selected + deferred == 到期候选`
/// （新卡候选＝全部待学卡；复习候选＝`due_at <= now` 的卡；未到期卡不进
/// 当日账、不消灭）。定序：复习按 `(due_at, sentence_id)`、新卡按
/// `sentence_id`——同输入集任意副本结果一致。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyQueue {
    /// 出队新卡（sentence_id，定序后取前 quota 项）
    pub new_sentence_ids: Vec<String>,
    /// 出队复习卡（sentence_id）
    pub review_sentence_ids: Vec<String>,
    /// 被配额挡下的新卡数
    pub deferred_new: u32,
    /// 被配额挡下的复习卡数
    pub deferred_reviews: u32,
}

/// 构建当日复习队列（纯函数）：过滤到期复习卡＋定序＋按配额截断。
/// 配额不消灭卡片——被挡下的计数留在 `deferred_*`（守恒不变量）。
pub fn build_daily_queue(
    new_cards: &[SentenceCard],
    review_cards: &[SentenceCard],
    now_ms: i64,
    quota: DailyQuota,
) -> DailyQueue {
    let mut new_order: Vec<&SentenceCard> = new_cards.iter().collect();
    new_order.sort_by(|a, b| a.sentence_id.cmp(&b.sentence_id));

    let mut due: Vec<&SentenceCard> = review_cards
        .iter()
        .filter(|card| card.due_at <= now_ms)
        .collect();
    due.sort_by(|a, b| {
        a.due_at
            .cmp(&b.due_at)
            .then_with(|| a.sentence_id.cmp(&b.sentence_id))
    });

    let take = |cards: &[&SentenceCard], limit: u32| -> (Vec<String>, u32) {
        let limit = limit as usize;
        let selected = cards
            .iter()
            .take(limit)
            .map(|card| card.sentence_id.clone())
            .collect();
        (selected, cards.len().saturating_sub(limit) as u32)
    };
    let (new_sentence_ids, deferred_new) = take(&new_order, quota.new_per_day);
    let (review_sentence_ids, deferred_reviews) = take(&due, quota.review_per_day);
    DailyQueue {
        new_sentence_ids,
        review_sentence_ids,
        deferred_new,
        deferred_reviews,
    }
}

/// 新建错词记录（count=1；首错时间＝now）。错词不做 FSRS 调度（裁定
/// #68/0021）——仅 wrong_words 画像计数。
pub fn new_wrong_word(sentence_id: &str, word: &str, now_ms: i64) -> WrongWordRecord {
    WrongWordRecord {
        sentence_id: sentence_id.to_string(),
        word: word.to_string(),
        first_wrong_at: now_ms,
        count: 1,
    }
}

/// 错词计数更新：`count += 1`（首错时间不变——首次记错时刻是历史事实）。
pub fn bump_wrong_word(record: &WrongWordRecord) -> WrongWordRecord {
    WrongWordRecord {
        count: record.count + 1,
        ..record.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = MS_PER_DAY;
    const T0: i64 = 1_700_000_000_000;

    fn new_card(sentence: &str) -> SentenceCard {
        SentenceCard {
            sentence_id: sentence.to_string(),
            due_at: 0,
            stability: 0.0,
            difficulty: 0.0,
            reps: 0,
            lapses: 0,
            last_review_at: 0,
            updated_at: 0,
        }
    }

    /// 从新卡起按 ratings 序列连续复习（每次恰在 due 时刻），返回
    /// (最终卡, 间隔序列, 最终调度审计)。
    fn run_sequence(ratings: &[Rating]) -> (SentenceCard, Vec<u32>, ScheduledCard) {
        let params = FsrsParams::default();
        let mut card = new_card("sent-1");
        let mut now = T0;
        let mut intervals = Vec::new();
        let mut last = params.schedule(&card, ratings[0], now);
        intervals.push(last.interval_days);
        card = last.card.clone();
        for &rating in &ratings[1..] {
            now += last.interval_days as i64 * DAY;
            last = params.schedule(&card, rating, now);
            intervals.push(last.interval_days);
            card = last.card.clone();
        }
        (card, intervals, last)
    }

    fn roundtrip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let json = serde_json::to_string(value).expect("serialize");
        serde_json::from_str(&json).expect("deserialize")
    }

    #[test]
    fn rating_maps_to_fsrs_grades_and_serde_snake_case() {
        // 四档映射 FSRS 评分 G=1..4（ADR-U0-02）
        assert_eq!(Rating::Again as usize, 1);
        assert_eq!(Rating::Hard as usize, 2);
        assert_eq!(Rating::Good as usize, 3);
        assert_eq!(Rating::Easy as usize, 4);
        assert_eq!(serde_json::to_string(&Rating::Again).unwrap(), r#""again""#);
        for rating in [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy] {
            assert_eq!(roundtrip(&rating), rating);
        }
    }

    #[test]
    fn params_default_and_roundtrip() {
        let params = FsrsParams::default();
        assert_eq!(params.desired_retention, DEFAULT_DESIRED_RETENTION);
        assert_eq!(params.w, DEFAULT_WEIGHTS);
        assert_eq!(roundtrip(&params), params);
        // 未知字段必杀（字段集冻结，不得旁加）
        let bad = r#"{"w":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"desired_retention":0.9,"maximum_interval_days":36500,"extra":1}"#;
        assert!(serde_json::from_str::<FsrsParams>(bad).is_err());
    }

    #[test]
    fn retrievability_curve_shape_and_conjugate_point() {
        let params = FsrsParams::default();
        // R(0)=1；R 随 t 单调下降（幂律遗忘曲线）
        assert!((params.retrievability(0, 3.173) - 1.0).abs() < 1e-6);
        let mut prev = 1.0f32;
        for day in 1..10 {
            let r = params.retrievability(day * DAY, 3.173);
            assert!(r < prev, "R 必须随时间下降: day={day} R={r}");
            prev = r;
        }
        // 共轭点：t=S 处 R=0.9（FACTOR=19/81 与 DECAY=−0.5 的关系）
        assert!((params.retrievability(DAY, 1.0) - 0.9).abs() < 1e-3);
        // 提前复习（负 elapsed）按 0 计
        assert!((params.retrievability(-DAY, 1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn interval_conjugates_stability_at_default_retention() {
        // r=0.9 时 I(S)=round(S)（FACTOR 与 DECAY 共轭）；clamp [1, 36500]
        let params = FsrsParams::default();
        for s in [
            0.1f32, 0.40255, 1.18385, 3.173, 15.69105, 100.4923, 3387.9884,
        ] {
            assert_eq!(params.interval_days(s), s.round().max(1.0) as u32, "S={s}");
        }
        assert_eq!(params.interval_days(100_000.0), 36_500);
        assert_eq!(params.interval_days(0.0), 1);
        // r≠0.9 时间隔随 retention 反向变化：保 0.8（更宽松）→ 同稳定度间隔更长
        let loose = FsrsParams {
            desired_retention: 0.8,
            ..FsrsParams::default()
        };
        assert!(loose.interval_days(3.173) > params.interval_days(3.173));
    }

    #[test]
    fn first_review_matches_init_formulas_and_orders_ratings() {
        // 表驱动：首评 S0/D0 与间隔（FSRS-5 缺省权重的解析值，独立实现核对）
        let params = FsrsParams::default();
        let cases: [(Rating, f32, f32, u32); 4] = [
            (Rating::Again, 0.40255, 7.19490, 1),
            (Rating::Hard, 1.18385, 6.48831, 1),
            (Rating::Good, 3.173, 5.28243, 3),
            (Rating::Easy, 15.69105, 3.22450, 16),
        ];
        let mut prev_interval = 0;
        let mut prev_stability = 0.0f32;
        for (rating, s0, d0, iv) in cases {
            let out = params.schedule(&new_card("sent-1"), rating, T0);
            assert!((out.card.stability - s0).abs() < 1e-4, "{rating:?}");
            assert!((out.card.difficulty - d0).abs() < 1e-4, "{rating:?}");
            assert_eq!(out.interval_days, iv);
            assert_eq!(out.card.due_at, T0 + iv as i64 * DAY);
            assert_eq!(out.card.reps, 1);
            assert_eq!(out.card.lapses, 0, "新卡无从遗忘，again 不计 lapse");
            assert_eq!(out.card.last_review_at, T0);
            assert_eq!(out.card.updated_at, T0);
            // 间隔单调不减（again/hard 同被 clamp 到 1 天下限）；稳定度严格递增
            assert!(out.interval_days >= prev_interval, "四档间隔单调不减");
            assert!(out.card.stability > prev_stability, "四档稳定度严格递增");
            prev_interval = out.interval_days;
            prev_stability = out.card.stability;
        }
    }

    #[test]
    fn same_state_intervals_order_again_hard_good_easy() {
        // 同状态下四档间隔序：again < hard < good < easy（hard 罚/easy 奖缩放增量）
        let params = FsrsParams::default();
        let first = params.schedule(&new_card("sent-1"), Rating::Good, T0);
        let now = T0 + first.interval_days as i64 * DAY;
        let card = first.card;
        let intervals: Vec<u32> = [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy]
            .iter()
            .map(|&rating| params.schedule(&card, rating, now).interval_days)
            .collect();
        assert_eq!(intervals, vec![1, 5, 11, 26]);
    }

    #[test]
    fn next_difficulty_matches_official_mean_reversion_values() {
        // 对标官方实现解析值（rs-fsrs parameters.rs / ts-fsrs algorithm.ts：
        // mean_reversion(D0(Easy), D − w6·(G−3))——回归目标固定
        // D0(4)=3.2245，不随评分 G 变化）。从 D0(Good)=5.28243 出发：
        let params = FsrsParams::default();
        let cases: [(Rating, f32); 4] = [
            (Rating::Again, 8.180327),
            (Rating::Hard, 6.726646),
            (Rating::Good, 5.272964),
            (Rating::Easy, 3.819282),
        ];
        for (rating, expected) in cases {
            let got = params.next_difficulty(5.28243, rating);
            assert!(
                (got - expected).abs() < 1e-3,
                "{rating:?}: got {got}, official {expected}"
            );
        }
    }

    #[test]
    fn invariant_success_interval_monotone_nondecreasing() {
        // 不变量①：成功复习（any hard/good/easy）间隔单调不减——
        // 三条混合序列×连续 due 时刻复习，表驱动
        let sequences: [&[Rating]; 3] = [
            &[Rating::Good; 8],
            &[
                Rating::Good,
                Rating::Good,
                Rating::Good,
                Rating::Good,
                Rating::Easy,
                Rating::Easy,
                Rating::Easy,
                Rating::Easy,
            ],
            &[
                Rating::Hard,
                Rating::Good,
                Rating::Easy,
                Rating::Good,
                Rating::Hard,
                Rating::Good,
                Rating::Easy,
                Rating::Hard,
            ],
        ];
        for ratings in sequences {
            let (_, intervals, _) = run_sequence(ratings);
            for pair in intervals.windows(2) {
                assert!(
                    pair[0] <= pair[1],
                    "成功时间隔不得回退: {ratings:?} -> {intervals:?}"
                );
            }
        }
        // 连续 good 的解析值锚点（独立实现复算，f64/f32 一致）：3,11,35,101,269,669,1563,3454
        let (_, intervals, _) = run_sequence(&[Rating::Good; 8]);
        assert_eq!(intervals, vec![3, 11, 35, 101, 269, 669, 1563, 3454]);
    }

    #[test]
    fn invariant_daily_quota_is_conserved() {
        // 不变量③：配额守恒——出队 + 滞留 == 到期候选（每卡恰记一次账）；
        // 未到期卡不进当日账；零配额零选；同集任意乱序副本结果一致
        let mk = |id: &str, due: i64, reps: u32| SentenceCard {
            sentence_id: id.to_string(),
            due_at: due,
            stability: 3.0,
            difficulty: 5.0,
            reps,
            lapses: 0,
            last_review_at: T0,
            updated_at: T0,
        };
        let new_cards = vec![mk("new-c", 0, 0), mk("new-a", 0, 0), mk("new-b", 0, 0)];
        let review_cards = vec![
            mk("rev-late", T0 + 5 * DAY, 1), // 未到期：不算候选
            mk("rev-3", T0 - DAY, 1),
            mk("rev-1", T0 - 3 * DAY, 1),
            mk("rev-2b", T0 - 2 * DAY, 1), // 同 due 按 sentence_id 决胜
            mk("rev-2a", T0 - 2 * DAY, 1),
        ];
        let quota = DailyQuota {
            new_per_day: 2,
            review_per_day: 3,
        };
        let queue = build_daily_queue(&new_cards, &review_cards, T0, quota);
        // 新卡：定序 sentence_id 取前 2，剩 1 滞留
        assert_eq!(queue.new_sentence_ids, vec!["new-a", "new-b"]);
        assert_eq!(queue.deferred_new, 1);
        // 复习：到期 4 张按 (due_at, sentence_id) 取前 3，剩 1 滞留；未到期不计
        assert_eq!(queue.review_sentence_ids, vec!["rev-1", "rev-2a", "rev-2b"]);
        assert_eq!(queue.deferred_reviews, 1);
        // 守恒：selected + deferred == 候选数
        assert_eq!(queue.new_sentence_ids.len() as u32 + queue.deferred_new, 3);
        assert_eq!(
            queue.review_sentence_ids.len() as u32 + queue.deferred_reviews,
            4
        );
        // 零配额：全部滞留、零出队（守恒仍在）
        let zero = build_daily_queue(
            &new_cards,
            &review_cards,
            T0,
            DailyQuota {
                new_per_day: 0,
                review_per_day: 0,
            },
        );
        assert_eq!(zero.new_sentence_ids.len(), 0);
        assert_eq!(zero.review_sentence_ids.len(), 0);
        assert_eq!(zero.deferred_new, 3);
        assert_eq!(zero.deferred_reviews, 4);
        // 同输入任意副本（乱序传入）结果一致——确定性
        let mut shuffled = review_cards.clone();
        shuffled.reverse();
        let q2 = build_daily_queue(&new_cards, &shuffled, T0, quota);
        assert_eq!(q2, queue);
    }

    #[test]
    fn invariant_lapse_resets_interval_and_counts() {
        // 不变量②：错卡重置——again 后间隔骤降、stability 回落、lapses+1、
        // 之后 good 恢复增长（3 次 good 成熟卡再 again：101 -> 6 天）
        let params = FsrsParams::default();
        let (mature, intervals, _) =
            run_sequence(&[Rating::Good, Rating::Good, Rating::Good, Rating::Good]);
        assert_eq!(intervals, vec![3, 11, 35, 101]);
        let interval_before = params.interval_days(mature.stability);
        let stability_before = mature.stability;
        let now = mature.last_review_at + interval_before as i64 * DAY;
        let reset = params.schedule(&mature, Rating::Again, now);
        assert_eq!(reset.card.lapses, 1);
        assert_eq!(reset.card.reps, 5, "4 次 good 后再一次 again");
        assert!(
            reset.interval_days < interval_before,
            "again 必须重置间隔: {} -> {}",
            interval_before,
            reset.interval_days
        );
        assert_eq!(reset.interval_days, 6);
        assert!(reset.card.stability < stability_before);
        assert!((reset.card.stability - 5.9430).abs() < 1e-3);
        assert!((reset.card.difficulty - 8.1522).abs() < 1e-3);
        assert!(reset.retrievability < 1.0 && reset.retrievability > 0.0);
        // 重置后恢复：good 增长不受污染
        let now2 = reset.card.due_at;
        let recover = params.schedule(&reset.card, Rating::Good, now2);
        assert!(recover.interval_days >= reset.interval_days);
        assert_eq!(recover.card.lapses, 1, "good 不改 lapse 计数");
    }

    #[test]
    fn wrong_word_helpers_count_and_keep_first_seen() {
        let record = new_wrong_word("cue-0003", "rhythm", T0);
        assert_eq!(record.count, 1);
        assert_eq!(record.first_wrong_at, T0);
        let bumped = bump_wrong_word(&record);
        assert_eq!(bumped.count, 2);
        assert_eq!(
            bumped.first_wrong_at, T0,
            "首错时间是历史事实，不随计数更新"
        );
        assert_eq!(bump_wrong_word(&bumped).count, 3);
    }
}
