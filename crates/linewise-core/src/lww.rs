//! LWW 合并纯逻辑＋三策略路由器（ADR-U0-04）。
//!
//! 练习历史三策略终案：
//! - ①答题记录＝append-only 事件流（端侧永不覆盖；合并＝事件流确定性
//!   折叠，实现在 [`crate::fold::fold`]）；
//! - ②偏好＝LWW by `updated_at`（本模块 [`lww_merge`]）；
//! - ③课程修订＝版本并存（不删旧版、读取按版本选择；本模块
//!   [`merge_revisions`]/[`pick_revision`]）。
//!
//! 合并函数全部纯且**与输入序无关**：任意副本以任意顺序合并收敛到同一
//! 结果（fold「字节一致」不变式在偏好/修订域的对应物）。

use crate::practice::PracticeEvent;
use serde::{Deserialize, Serialize};

/// 偏好记录（preferences 行形态；ER 列名对齐：scope/payload/updated_at，
/// updated_at＝LWW 时钟）。合并策略②：LWW——`updated_at` 高者胜。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreferenceRecord {
    /// 偏好域键（preferences 主键，如 "theme"）
    pub scope: String,
    /// 偏好值（blob；本层不解析）
    pub payload: String,
    /// LWW 时钟（i64 ms UTC）
    pub updated_at: i64,
}

/// LWW 全序决胜键：`(updated_at, payload, scope)`——updated_at 高者胜；
/// 平手按 payload、scope 字典序决胜。决胜键含全字段 ⇒ 合并结果与输入序
/// 无关（`lww_merge(a,b) == lww_merge(b,a)` 恒取同一记录）。
fn lww_key(record: &PreferenceRecord) -> (i64, &str, &str) {
    (record.updated_at, record.payload.as_str(), record.scope.as_str())
}

/// LWW 纯合并（两条同 scope 副本）：返回胜者（借用，不克隆）。
pub fn lww_merge<'a>(local: &'a PreferenceRecord, remote: &'a PreferenceRecord) -> &'a PreferenceRecord {
    if lww_key(local) >= lww_key(remote) {
        local
    } else {
        remote
    }
}

/// LWW 归并全集：空集返回 `None`，否则返回决胜键最大者。
/// 同集任意顺序调用结果一致（max 对全序恒定）。
pub fn lww_merge_all(records: &[PreferenceRecord]) -> Option<&PreferenceRecord> {
    records.iter().max_by(|a, b| lww_key(a).cmp(&lww_key(b)))
}

/// 课程修订（sentence_revisions 行形态；ER 列名对齐）。合并策略③：
/// 版本并存——旧版本**不删除**，读取按版本选择（[`pick_revision`]）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseRevision {
    /// 所属句（与 version 联合主键）
    pub sentence_id: String,
    /// 版本号（单调递增）
    pub version: u32,
    /// 修订内容（blob；本层不解析）
    pub payload: String,
    /// 发布时间（i64 ms UTC）
    pub created_at: i64,
    /// 冲突标人工（同版本异内容并发修订：合并保留确定性胜者并置位，供人工复核）
    pub conflict_flag: bool,
}

/// 修订合并（纯）：两副本按 `(sentence_id, version)` 联合主键求并集。
/// - 异键（异句或异版本）：并存（全部保留，按 `(sentence_id, version)`
///   升序输出——跨句同版本号互不折叠、不误标冲突）；
/// - 同键同内容：折叠为一份（保留较大 created_at）；
/// - 同键异内容：保留确定性胜者（`(created_at, payload)` 大者）并置
///   `conflict_flag=true`（不静默丢弃任何一方线索——败者内容仍在 payload
///   语义域外，由人工经冲突标记处置）。已置位的冲突标记不回落。
pub fn merge_revisions(local: &[CourseRevision], remote: &[CourseRevision]) -> Vec<CourseRevision> {
    let mut merged: Vec<CourseRevision> = Vec::with_capacity(local.len() + remote.len());
    for rev in local.iter().chain(remote) {
        match merged
            .iter_mut()
            .find(|m| m.sentence_id == rev.sentence_id && m.version == rev.version)
        {
            Some(slot) => {
                if slot.payload == rev.payload {
                    slot.created_at = slot.created_at.max(rev.created_at);
                    slot.conflict_flag |= rev.conflict_flag;
                } else {
                    if (rev.created_at, rev.payload.as_str()) > (slot.created_at, slot.payload.as_str()) {
                        *slot = rev.clone();
                    }
                    slot.conflict_flag = true;
                }
            }
            None => merged.push(rev.clone()),
        }
    }
    merged.sort_by(|a, b| a.sentence_id.cmp(&b.sentence_id).then(a.version.cmp(&b.version)));
    merged
}

/// 版本并存读取选择（按 `(sentence_id, version)` 联合主键）：在指定
/// `sentence_id` 内，`pinned=None` 取最高版本；`Some(v)` 取 `<= v` 的最高
/// 版本（旧版跟读场景）——跨句最高版本不串读。无满足候选（含句无任何
/// 修订）返回 `None`；旧版本永不因选择而消失。
pub fn pick_revision<'a>(
    revisions: &'a [CourseRevision],
    sentence_id: &str,
    pinned: Option<u32>,
) -> Option<&'a CourseRevision> {
    revisions
        .iter()
        .filter(|rev| rev.sentence_id == sentence_id)
        .filter(|rev| pinned.is_none_or(|cap| rev.version <= cap))
        .max_by_key(|rev| rev.version)
}

/// 同步记录三形态（三策略路由输入）。
#[derive(Debug, Clone, PartialEq)]
pub enum SyncRecord {
    /// ①答题记录：append-only（合并＝事件流 fold，见 [`crate::fold::fold`]）
    Practice(PracticeEvent),
    /// ②偏好：LWW by updated_at（[`lww_merge`]）
    Preference(PreferenceRecord),
    /// ③课程修订：版本并存（[`merge_revisions`]＋[`pick_revision`]）
    Revision(CourseRevision),
}

/// 合并策略（ADR-U0-04 三策略终案）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeStrategy {
    /// ①答题＝append-only 事件流（端侧永不 update/overwrite）
    AppendOnly,
    /// ②偏好＝LWW by updated_at
    LastWriteWins,
    /// ③课程修订＝版本并存
    VersionedCoexistence,
}

impl SyncRecord {
    /// 三策略路由器：按记录形态路由到合并策略。
    pub fn merge_strategy(&self) -> MergeStrategy {
        match self {
            SyncRecord::Practice(_) => MergeStrategy::AppendOnly,
            SyncRecord::Preference(_) => MergeStrategy::LastWriteWins,
            SyncRecord::Revision(_) => MergeStrategy::VersionedCoexistence,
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

    fn pref(scope: &str, payload: &str, updated_at: i64) -> PreferenceRecord {
        PreferenceRecord {
            scope: scope.to_string(),
            payload: payload.to_string(),
            updated_at,
        }
    }

    fn rev(sentence: &str, version: u32, payload: &str, created_at: i64) -> CourseRevision {
        CourseRevision {
            sentence_id: sentence.to_string(),
            version,
            payload: payload.to_string(),
            created_at,
            conflict_flag: false,
        }
    }

    #[test]
    fn record_forms_serde_roundtrip_and_strict_keys() {
        let p = pref("theme", r#"{"mode":"dark"}"#, 1_760_000_000_000);
        assert_eq!(roundtrip(&p), p);
        assert!(serde_json::from_str::<PreferenceRecord>(
            r#"{"scope":"theme","payload":"{}","updated_at":0,"extra":1}"#
        )
        .is_err());
        let r = rev("cue-0003", 3, "{}", 1_760_000_000_000);
        assert_eq!(roundtrip(&r), r);
        assert!(serde_json::from_str::<CourseRevision>(
            r#"{"sentence_id":"s","version":1,"payload":"{}","created_at":0,"conflict_flag":false,"x":1}"#
        )
        .is_err());
    }

    #[test]
    fn lww_conflict_three_branches_and_symmetry() {
        let older = pref("theme", "light", 100);
        let newer = pref("theme", "dark", 200);
        // 分支一：本地新
        assert_eq!(lww_merge(&newer, &older).payload, "dark");
        // 分支二：远端新
        assert_eq!(lww_merge(&older, &newer).payload, "dark");
        // 分支三：时钟平手 → 字典序决胜（payload "dark" > "bright"），且与输入序无关
        let a = pref("theme", "bright", 150);
        let b = pref("theme", "dark", 150);
        assert_eq!(lww_merge(&a, &b).payload, "dark");
        assert_eq!(lww_merge(&b, &a).payload, "dark");
        assert!(std::ptr::eq(lww_merge(&a, &b), &b), "平手胜者必须是同一记录");
        // 对称性总检：任意两副本合并与参数序无关
        for (x, y) in [(&older, &newer), (&a, &b), (&newer, &a)] {
            assert!(std::ptr::eq(lww_merge(x, y), lww_merge(y, x)));
        }
    }

    #[test]
    fn lww_merge_all_converges_across_orders() {
        let records = vec![
            pref("theme", "light", 100),
            pref("theme", "bright", 300),
            pref("theme", "dark", 200),
        ];
        let winner = pref("theme", "bright", 300);
        // 任意输入序 → 同一胜者（收敛）
        let mut orders: Vec<Vec<PreferenceRecord>> = vec![records.clone(), records.clone()];
        orders[0].reverse();
        orders[1].sort_by_key(|r| r.payload.clone());
        for order in &orders {
            assert_eq!(lww_merge_all(order), Some(&winner));
        }
        assert_eq!(lww_merge_all(&[]), None);
        let single = pref("theme", "solo", 1);
        assert_eq!(lww_merge_all(std::slice::from_ref(&single)), Some(&single));
    }

    #[test]
    fn revisions_merge_coexists_versions_and_folds_identical() {
        let local = vec![rev("cue-0003", 1, "v1", 100), rev("cue-0003", 2, "v2", 200)];
        let remote = vec![rev("cue-0003", 2, "v2", 200), rev("cue-0003", 3, "v3", 300)];
        let merged = merge_revisions(&local, &remote);
        // 并存：三个版本全在（旧版不删），升序
        assert_eq!(
            merged.iter().map(|r| r.version).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        // 同版本同内容折叠为一份（不产生冲突标记）
        assert_eq!(merged.len(), 3);
        assert!(merged.iter().all(|r| !r.conflict_flag));
        // 与输入序无关
        assert_eq!(merge_revisions(&remote, &local), merged);
    }

    #[test]
    fn revisions_same_version_same_payload_keeps_max_created_at() {
        let a = rev("cue-0003", 2, "v2", 200);
        let b = rev("cue-0003", 2, "v2", 999);
        let merged = merge_revisions(std::slice::from_ref(&a), std::slice::from_ref(&b));
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].created_at, 999);
        assert!(!merged[0].conflict_flag);
    }

    #[test]
    fn revisions_same_version_conflicting_payload_keeps_deterministic_winner_and_flags() {
        let old_win = rev("cue-0003", 2, "zebra", 100); // created_at 高者胜（与字典序相反，验证口径）
        let challenger = rev("cue-0003", 2, "alpha", 50);
        let merged = merge_revisions(std::slice::from_ref(&old_win), std::slice::from_ref(&challenger));
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].payload, "zebra", "created_at 优先于 payload 字典序");
        assert!(merged[0].conflict_flag, "同版本异内容必标冲突人工复核");
        // 与输入序无关：胜者与标记一致
        assert_eq!(
            merge_revisions(std::slice::from_ref(&challenger), std::slice::from_ref(&old_win)),
            merged
        );
        // created_at 平手 → payload 字典序决胜，仍与输入序无关
        let x = rev("cue-0003", 2, "aaa", 100);
        let y = rev("cue-0003", 2, "bbb", 100);
        assert_eq!(merge_revisions(std::slice::from_ref(&x), std::slice::from_ref(&y))[0].payload, "bbb");
        assert_eq!(merge_revisions(std::slice::from_ref(&y), std::slice::from_ref(&x))[0].payload, "bbb");
        // 已置位的冲突标记不回落（后续同内容合并不清标）
        let later_same = rev("cue-0003", 2, "zebra", 500);
        let still = merge_revisions(&merged, &[later_same]);
        assert!(still[0].conflict_flag);
    }

    #[test]
    fn pick_revision_latest_or_pinned() {
        let revisions = vec![
            rev("cue-0003", 1, "v1", 100),
            rev("cue-0003", 2, "v2", 200),
            rev("cue-0003", 5, "v5", 500),
        ];
        // 默认取该句最高版本
        assert_eq!(
            pick_revision(&revisions, "cue-0003", None).map(|r| r.version),
            Some(5)
        );
        // pinned：取 <= v 的最高版本（存在精确版本 / 回落低版本）
        assert_eq!(
            pick_revision(&revisions, "cue-0003", Some(5)).map(|r| r.version),
            Some(5)
        );
        assert_eq!(
            pick_revision(&revisions, "cue-0003", Some(3)).map(|r| r.version),
            Some(2)
        );
        assert_eq!(
            pick_revision(&revisions, "cue-0003", Some(1)).map(|r| r.version),
            Some(1)
        );
        // 钉在所有版本之下 / 空集 → 无候选
        assert_eq!(pick_revision(&revisions, "cue-0003", Some(0)), None);
        assert_eq!(pick_revision(&[], "cue-0003", None), None);
    }

    #[test]
    fn revisions_keyed_by_sentence_and_version_across_sentences() {
        // (sentence_id, version) 联合主键：跨句同版本号不折叠、不误标冲突、
        // 读取不串句（原实现只按 version 键，多句输入会把 A 句 v2 与 B 句
        // v2 视作同版本异内容）
        let a1 = rev("cue-0001", 1, "a-v1", 100);
        let a2 = rev("cue-0001", 2, "a-v2", 200);
        let b1 = rev("cue-0002", 1, "b-v1", 50);
        let b2 = rev("cue-0002", 2, "b-v2", 300); // 与 A 句同版本号、异句
        let merged = merge_revisions(&[a1, b2], &[a2, b1]);
        assert_eq!(merged.len(), 4, "跨句同版本号不折叠");
        assert!(
            merged.iter().all(|r| !r.conflict_flag),
            "异句同版本号非冲突"
        );
        assert_eq!(
            merged
                .iter()
                .map(|r| (r.sentence_id.as_str(), r.version))
                .collect::<Vec<_>>(),
            vec![("cue-0001", 1), ("cue-0001", 2), ("cue-0002", 1), ("cue-0002", 2)]
        );
        // 读取按句选择：B 句最高版本是 v2 且为 B 句自己的负载
        assert_eq!(
            pick_revision(&merged, "cue-0002", None).map(|r| r.payload.as_str()),
            Some("b-v2")
        );
        assert_eq!(
            pick_revision(&merged, "cue-0001", Some(1)).map(|r| r.version),
            Some(1)
        );
        // 句无任何修订 → 无候选
        assert_eq!(pick_revision(&merged, "cue-9999", None), None);
    }

    #[test]
    fn router_maps_three_strategies() {
        let practice = SyncRecord::Practice(PracticeEvent {
            event_id: "evt-1".to_string(),
            device_id: "dev-a".to_string(),
            local_seq: 1,
            material_id: "mat-1".to_string(),
            sentence_id: "cue-0003".to_string(),
            kind: "dictation".to_string(),
            payload: "{}".to_string(),
            client_ts: 1_760_000_000_000,
            server_seq: None,
        });
        let preference = SyncRecord::Preference(pref("theme", "dark", 1));
        let revision = SyncRecord::Revision(rev("cue-0003", 2, "v2", 1));
        assert_eq!(practice.merge_strategy(), MergeStrategy::AppendOnly);
        assert_eq!(preference.merge_strategy(), MergeStrategy::LastWriteWins);
        assert_eq!(revision.merge_strategy(), MergeStrategy::VersionedCoexistence);
        // 词表形态（snake_case 字面量）
        assert_eq!(
            serde_json::to_string(&MergeStrategy::AppendOnly).unwrap(),
            r#""append_only""#
        );
        assert_eq!(
            serde_json::to_string(&MergeStrategy::LastWriteWins).unwrap(),
            r#""last_write_wins""#
        );
        assert_eq!(
            serde_json::to_string(&MergeStrategy::VersionedCoexistence).unwrap(),
            r#""versioned_coexistence""#
        );
    }
}
