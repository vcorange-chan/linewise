//! 练习事件流（ADR-U0-04 三策略之①：append-only）与 fold 输入类型。
//!
//! 端侧永不 update/overwrite（扩铁律 6）；event_id 幂等、服务端合并。
//! fold 终案（ADR 三要件）：
//! - 分区键 `(material_id, sentence_id)`；
//! - 排序键 `(device_id, local_seq 本地单调序, event_id 字典序)`；
//! - HLC 仅为 local_seq 推荐实现、非契约项；
//! - server_seq 仅审计/同步游标、**不参与 fold**。
//!
//! 不变式：任意副本相同未折叠事件集 → 折叠结果**字节一致**；
//! 派生快照（含 srs，ADR-U0-02）纯函数可重放。
//! （另两策略：偏好＝LWW(updated_at)、课程修订＝版本并存，随 storage 落。）

use serde::{Deserialize, Serialize};
use std::fmt;

/// 单条练习事件（practice_events 行形态；append-only，端侧永不 update 覆盖）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PracticeEvent {
    /// 事件幂等键（字典序 tie-break；端生成）
    pub event_id: String,
    /// 设备标识
    pub device_id: String,
    /// 设备内单调序（HLC 为推荐实现、非契约项）
    pub local_seq: u64,
    /// 素材标识（分区键之一）
    pub material_id: String,
    /// 句标识（分区键之二）
    pub sentence_id: String,
    /// 事件类别（dictation|review|srs_rating 等；开放集，本层不判别）
    pub kind: String,
    /// 负载（结构由 kind 决定；落库 blob，本层不解析）
    pub payload: String,
    /// 客户端时间（i64 ms UTC）
    pub client_ts: i64,
    /// 服务端写回序号：仅审计/同步游标，**不参与 fold**（None＝未上行）
    pub server_seq: Option<i64>,
}

/// fold 分区键 `(material_id, sentence_id)`（ADR-U0-04 终案）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoldPartitionKey {
    /// 素材标识
    pub material_id: String,
    /// 句标识
    pub sentence_id: String,
}

/// fold 排序键 `(device_id, local_seq, event_id 字典序)`。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoldSortKey {
    /// 设备标识
    pub device_id: String,
    /// 设备内单调序
    pub local_seq: u64,
    /// 事件幂等键（字典序 tie-break）
    pub event_id: String,
}

impl PracticeEvent {
    /// 该事件的 fold 分区键。
    pub fn fold_partition_key(&self) -> FoldPartitionKey {
        FoldPartitionKey {
            material_id: self.material_id.clone(),
            sentence_id: self.sentence_id.clone(),
        }
    }

    /// 该事件的 fold 排序键。
    pub fn fold_sort_key(&self) -> FoldSortKey {
        FoldSortKey {
            device_id: self.device_id.clone(),
            local_seq: self.local_seq,
            event_id: self.event_id.clone(),
        }
    }
}

/// fold 输入：同一未折叠事件集（任意来源序的乱序副本）。
pub type FoldInput = Vec<PracticeEvent>;

/// 将未折叠事件集排为 canonical fold 序：先分区键、再排序键。
///
/// 同一事件集的任意乱序副本（多 device 交错、server_seq 缺失/乱序）排序后
/// 逐条相等——折叠确定性的前置；server_seq 不参与排序。
///
/// **前提：event_id 幂等键无违反**。同 event_id 异 payload 时排序键全等、
/// 稳定排序保留输入序，两个乱序副本可折叠出不同结果（字节一致不变式
/// 静默失效）——前提校验用 [`sort_for_fold_checked`]（显式报错）。
pub fn sort_for_fold(events: &mut [PracticeEvent]) {
    events.sort_by(|a, b| {
        a.material_id
            .cmp(&b.material_id)
            .then_with(|| a.sentence_id.cmp(&b.sentence_id))
            .then_with(|| a.device_id.cmp(&b.device_id))
            .then_with(|| a.local_seq.cmp(&b.local_seq))
            .then_with(|| a.event_id.cmp(&b.event_id))
    });
}

/// fold 幂等键违反：排序键全等的相邻事件对且负载不一致
/// （同 event_id 异 kind/payload/client_ts——append-only 幂等前提被破坏，
/// 「折叠结果字节一致」不变式失效）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoldDuplicateKey {
    /// 违规位置（排序后下标，指向重复对的后一条）
    pub at: usize,
    /// 被违反幂等性的 event_id
    pub event_id: String,
}

impl fmt::Display for FoldDuplicateKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "duplicate fold key at {}: event_id `{}` carries conflicting payloads",
            self.at, self.event_id
        )
    }
}

impl std::error::Error for FoldDuplicateKey {}

/// [`sort_for_fold`] 的校验版：排序后检测排序键全等的相邻事件对（同
/// event_id）。负载一致（kind/payload/client_ts 全等）的重复副本——如
/// server_seq 写回前后的同一事件——合法；负载不一致即幂等键违反，显式
/// 返回 [`FoldDuplicateKey`]（R8-2：把前提违反从静默变显式）。
pub fn sort_for_fold_checked(events: &mut [PracticeEvent]) -> Result<(), FoldDuplicateKey> {
    sort_for_fold(events);
    for at in 1..events.len() {
        let (prev, cur) = (&events[at - 1], &events[at]);
        if prev.event_id == cur.event_id
            && prev.device_id == cur.device_id
            && prev.local_seq == cur.local_seq
            && (prev.kind != cur.kind
                || prev.payload != cur.payload
                || prev.client_ts != cur.client_ts)
        {
            return Err(FoldDuplicateKey {
                at,
                event_id: cur.event_id.clone(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let json = serde_json::to_string(value).expect("serialize");
        serde_json::from_str(&json).expect("deserialize")
    }

    fn event(event_id: &str, device: &str, local_seq: u64, sentence: &str) -> PracticeEvent {
        PracticeEvent {
            event_id: event_id.to_string(),
            device_id: device.to_string(),
            local_seq,
            material_id: "mat-1".to_string(),
            sentence_id: sentence.to_string(),
            kind: "dictation".to_string(),
            payload: "{}".to_string(),
            client_ts: 1_760_000_000_000,
            server_seq: None,
        }
    }

    fn conflicting_event(
        event_id: &str,
        device: &str,
        local_seq: u64,
        sentence: &str,
    ) -> PracticeEvent {
        let mut e = event(event_id, device, local_seq, sentence);
        e.payload = r#"{"different":true}"#.to_string();
        e
    }

    #[test]
    fn practice_event_serde_roundtrip() {
        let e = event("evt-3", "device-b", 7, "sent-9");
        assert_eq!(roundtrip(&e), e);
    }

    #[test]
    fn fold_order_is_deterministic_across_shuffled_copies() {
        // ADR-U0-04 fold 确定性：乱序副本（多 device 交错）→ canonical 序一致
        let base = vec![
            event("evt-1", "device-a", 1, "sent-1"),
            event("evt-5", "device-b", 9, "sent-1"),
            event("evt-2", "device-a", 2, "sent-1"),
            event("evt-9", "device-b", 1, "sent-2"),
            event("evt-3", "device-a", 3, "sent-2"),
        ];
        let mut copy1 = base.clone();
        let mut copy2 = base.clone();
        copy2.reverse();
        copy1.sort_by(|a, b| a.event_id.cmp(&b.event_id)); // 第三种乱序
        sort_for_fold(&mut copy1);
        sort_for_fold(&mut copy2);
        assert_eq!(copy1, copy2);
        // canonical 序 = 分区键 → device → local_seq → event_id
        let ids: Vec<&str> = copy1.iter().map(|e| e.event_id.as_str()).collect();
        assert_eq!(ids, ["evt-1", "evt-2", "evt-5", "evt-3", "evt-9"]);
    }

    #[test]
    fn server_seq_never_participates_in_fold_order() {
        // server_seq 仅审计/同步游标：不同 server_seq 的副本排序结果不变
        let mut a = event("evt-1", "device-a", 1, "sent-1");
        let mut b = event("evt-1", "device-a", 1, "sent-1");
        a.server_seq = None;
        b.server_seq = Some(42);
        let key_a = (a.fold_partition_key(), a.fold_sort_key());
        let key_b = (b.fold_partition_key(), b.fold_sort_key());
        assert_eq!(key_a, key_b);
    }

    #[test]
    fn event_id_breaks_ties_lexicographically() {
        let mut events = vec![
            event("evt-10", "device-a", 1, "sent-1"),
            event("evt-2", "device-a", 1, "sent-1"),
        ];
        sort_for_fold(&mut events);
        assert_eq!(events[0].event_id, "evt-10"); // 字典序："evt-10" < "evt-2"
        assert_eq!(events[1].event_id, "evt-2");
    }

    #[test]
    fn fold_duplicate_key_checked_catches_idempotency_violation() {
        // R8-2 负例：同 event_id 异 payload（幂等键违反）——原 sort_for_fold
        // 静默保留输入序（字节一致破口），checked 版显式报错且与输入序无关
        let mut order_a = vec![
            event("evt-1", "device-a", 1, "sent-1"),
            conflicting_event("evt-1", "device-a", 1, "sent-1"),
        ];
        let mut order_b = order_a.clone();
        order_b.reverse();
        let (Err(e1), Err(e2)) = (
            sort_for_fold_checked(&mut order_a),
            sort_for_fold_checked(&mut order_b),
        ) else {
            panic!("idempotency violation must be detected in both input orders");
        };
        assert_eq!(e1.event_id, "evt-1");
        assert_eq!(e2.event_id, "evt-1");
    }

    #[test]
    fn fold_identical_copies_with_different_server_seq_are_legal() {
        // server_seq 写回前后的同一事件副本：排序键与负载全等，合法重复
        let mut written_back = event("evt-1", "device-a", 1, "sent-1");
        written_back.server_seq = Some(42);
        let mut events = vec![event("evt-1", "device-a", 1, "sent-1"), written_back];
        assert_eq!(sort_for_fold_checked(&mut events), Ok(()));
    }
}
