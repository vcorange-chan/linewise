//! 确定性折叠（ADR-U0-04 fold 终案；策略①append-only 的合并实现）。
//!
//! FoldInput（同一未折叠事件集的任意乱序副本）→ canonical 折叠序快照：
//! 排序（[`sort_for_fold`]：分区键 `(material_id, sentence_id)` → 排序键
//! `(device_id, local_seq, event_id)`）→ 幂等校验（幂等键＝event_id 单键，
//! 同 id 异负载显式报错）→ 合法重复折叠为一份（保留 canonical 序首位
//! 副本、并轨较大 server_seq）。
//!
//! 不变式（practice 模块冻结条款的实现面）：**任意副本相同未折叠事件集
//! → 折叠结果字节一致**（[`fold_canonical_bytes`] 即该判据）。server_seq
//! 仅审计、不进排序键——写回进度不影响**折叠序**；各副本写回进度不同
//! 即事件集不同，字节一致按「相同未折叠事件集」口径成立（合并层同时
//! 持有写回前后两份即收敛）。本模块只产出事件并集规范序，尚非 FSRS
//! 状态重放器。ADR-U0-04 设备规范序不是复习时间/因果序，接调度前需
//! 另定跨设备时钟偏差及迟到政策，不能直接把该序交给 FSRS。

use crate::practice::{
    payload_mismatch, sort_for_fold, FoldDuplicateKey, FoldInput, FoldPartitionKey, PracticeEvent,
};
use std::collections::HashMap;

/// 折叠快照：canonical 序事件＋分区分组视图。
#[derive(Debug, Clone, PartialEq)]
pub struct FoldedSnapshot {
    /// canonical 折叠序事件（合法重复已折叠为一份）
    pub events: Vec<PracticeEvent>,
    /// 分区视图（`events` 的连续半开区间 `[start, end)`，按分区键升序）
    pub partitions: Vec<FoldPartitionView>,
}

/// 单个 fold 分区（`(material_id, sentence_id)`；canonical 序内连续段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldPartitionView {
    /// 分区键
    pub key: FoldPartitionKey,
    /// `snapshot.events` 的半开区间 `[start, end)`
    pub start: usize,
    pub end: usize,
}

/// server_seq 全序：`None`（未上行）< `Some(_)`，`Some` 间按值比较。
fn server_rank(server_seq: Option<i64>) -> i64 {
    server_seq.unwrap_or(i64::MIN)
}

/// 确定性折叠：排序 → 幂等校验 → 合法去重 → 分区。
///
/// 幂等键＝event_id 单键（与 practice 契约一致；device_id/local_seq 仅
/// 排序键）：同 event_id 异负载（kind/payload/client_ts 不一致，含
/// device_id/local_seq 异形副本）＝幂等键违反，显式返回
/// [`FoldDuplicateKey`]（R8-2：前提违反不得静默）；同 event_id 同负载的
/// 重复副本折叠为一份——保留 canonical 序首位副本，仅并轨较大
/// server_seq（去重不扰动折叠序）。同集任意乱序副本折叠结果逐字节相等
/// （见 [`fold_canonical_bytes`]）。
pub fn fold(input: &FoldInput) -> Result<FoldedSnapshot, FoldDuplicateKey> {
    let mut sorted = input.clone();
    sort_for_fold(&mut sorted);

    let mut events: Vec<PracticeEvent> = Vec::with_capacity(sorted.len());
    let mut slot_by_event_id: HashMap<String, usize> = HashMap::with_capacity(sorted.len());
    for (at, event) in sorted.into_iter().enumerate() {
        match slot_by_event_id.get(&event.event_id) {
            Some(&slot) => {
                if payload_mismatch(&events[slot], &event) {
                    return Err(FoldDuplicateKey {
                        at,
                        event_id: event.event_id.clone(),
                    });
                }
                // 合法重复（如 server_seq 写回前后的同一事件）：保留首位
                // 副本，仅并轨较大 server_seq——折叠序不受写回进度扰动
                if server_rank(event.server_seq) > server_rank(events[slot].server_seq) {
                    events[slot].server_seq = event.server_seq;
                }
            }
            None => {
                slot_by_event_id.insert(event.event_id.clone(), events.len());
                events.push(event);
            }
        }
    }

    let mut partitions: Vec<FoldPartitionView> = Vec::new();
    let mut start = 0;
    for i in 1..=events.len() {
        let boundary = i == events.len()
            || events[i].fold_partition_key() != events[i - 1].fold_partition_key();
        if boundary {
            partitions.push(FoldPartitionView {
                key: events[start].fold_partition_key(),
                start,
                end: i,
            });
            start = i;
        }
    }
    Ok(FoldedSnapshot { events, partitions })
}

/// 折叠结果的 canonical 字节（JSON）——「同集字节一致」不变式的判据：
/// 同一未折叠事件集的任意乱序副本，本函数输出逐字节相等。
pub fn fold_canonical_bytes(input: &FoldInput) -> Result<Vec<u8>, FoldDuplicateKey> {
    let snapshot = fold(input)?;
    // 纯数据结构序列化（struct 字段序固定），失败即程序性错误
    Ok(serde_json::to_vec(&snapshot.events).expect("serde_json 序列化事件数组不会失败"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event_id: &str, device: &str, local_seq: u64, sentence: &str) -> PracticeEvent {
        PracticeEvent {
            event_id: event_id.to_string(),
            device_id: device.to_string(),
            local_seq,
            material_id: "mat-1".to_string(),
            sentence_id: sentence.to_string(),
            kind: "dictation".to_string(),
            payload: r#"{"verdict":"correct"}"#.to_string(),
            client_ts: 1_760_000_000_000 + local_seq as i64,
            server_seq: None,
        }
    }

    fn base_set() -> FoldInput {
        vec![
            event("evt-1", "device-a", 1, "sent-1"),
            event("evt-5", "device-b", 9, "sent-1"),
            event("evt-2", "device-a", 2, "sent-1"),
            event("evt-9", "device-b", 1, "sent-2"),
            event("evt-3", "device-a", 3, "sent-2"),
        ]
    }

    #[test]
    fn fold_orders_and_partitions_canonically() {
        let snapshot = fold(&base_set()).expect("合法集必折成功");
        let ids: Vec<&str> = snapshot
            .events
            .iter()
            .map(|e| e.event_id.as_str())
            .collect();
        // canonical 序 = 分区键 → device → local_seq → event_id（延续 practice 用例）
        assert_eq!(ids, ["evt-1", "evt-2", "evt-5", "evt-3", "evt-9"]);
        // 分区视图：两个分区、区间连续且键升序
        assert_eq!(snapshot.partitions.len(), 2);
        assert_eq!(
            snapshot.partitions[0],
            FoldPartitionView {
                key: FoldPartitionKey {
                    material_id: "mat-1".to_string(),
                    sentence_id: "sent-1".to_string(),
                },
                start: 0,
                end: 3,
            }
        );
        assert_eq!(snapshot.partitions[1].key.sentence_id, "sent-2");
        assert_eq!(
            (snapshot.partitions[1].start, snapshot.partitions[1].end),
            (3, 5)
        );
        // 分区事件与全序切片一致
        let p = &snapshot.partitions[0];
        assert_eq!(&snapshot.events[p.start..p.end][0].event_id, "evt-1");
    }

    #[test]
    fn fold_is_byte_identical_across_shuffled_copies() {
        // 不变式：同集任意乱序副本 → 快照相等 + canonical 字节逐字节一致
        let base = base_set();
        let mut reversed = base.clone();
        reversed.reverse();
        let mut by_client_ts = base.clone();
        by_client_ts.sort_by_key(|e| e.client_ts);
        let mut rotated = base.clone();
        rotated.rotate_left(2);

        let reference = fold(&base).expect("fold base");
        let reference_bytes = fold_canonical_bytes(&base).expect("bytes base");
        for copy in [reversed, by_client_ts, rotated] {
            assert_eq!(fold(&copy).expect("fold copy"), reference);
            assert_eq!(
                fold_canonical_bytes(&copy).expect("bytes copy"),
                reference_bytes
            );
        }
        // 幂等：已折叠快照再折一次不变
        assert_eq!(
            fold_canonical_bytes(&reference.events).unwrap(),
            reference_bytes
        );
    }

    #[test]
    fn duplicate_copies_with_different_server_seq_collapse_to_max() {
        // server_seq 写回前后的同一事件：折叠为一份、保留较大 server_seq
        let mut written_back = event("evt-1", "device-a", 1, "sent-1");
        written_back.server_seq = Some(42);
        let mut superseded = event("evt-1", "device-a", 1, "sent-1");
        superseded.server_seq = Some(7);
        let mut input = base_set();
        input.push(written_back.clone());
        input.push(superseded);
        let snapshot = fold(&input).expect("合法重复必折成功");
        assert_eq!(snapshot.events.len(), 5, "重复副本折叠为一份");
        let evt1 = snapshot
            .events
            .iter()
            .find(|e| e.event_id == "evt-1")
            .unwrap();
        assert_eq!(evt1.server_seq, Some(42));
        // 字节一致性不受写回进度影响：无 server_seq 的副本折叠出同样的事件数
        let mut stale = base_set();
        stale.push(event("evt-1", "device-a", 1, "sent-1"));
        assert_eq!(fold(&stale).unwrap().events.len(), 5);
        let _ = written_back;
    }

    #[test]
    fn idempotency_violation_is_rejected_regardless_of_input_order() {
        // 同 event_id 异 payload（幂等键违反）→ 显式报错，与输入序无关
        let mut conflicting = event("evt-1", "device-a", 1, "sent-1");
        conflicting.payload = r#"{"different":true}"#.to_string();
        let mut order_a = base_set();
        order_a.push(conflicting.clone());
        let mut order_b = order_a.clone();
        order_b.reverse();
        let (Err(e1), Err(e2)) = (fold(&order_a).map(|_| ()), fold(&order_b).map(|_| ())) else {
            panic!("幂等键违反必须在两种输入序下都被检出");
        };
        assert_eq!(e1.event_id, "evt-1");
        assert_eq!(e2.event_id, "evt-1");
    }

    #[test]
    fn same_event_id_across_devices_folds_to_one_copy() {
        // 幂等键＝event_id 单键：同 id 异 device_id/local_seq 的同负载副本
        // 不再排序分离双存活，折叠为一份（保留 canonical 序首位副本）
        // 同一事件的异形副本：负载（含 client_ts）与原副本一致，仅
        // device_id/local_seq/server_seq 不同
        let mut migrated = event("evt-1", "device-b", 9, "sent-1");
        migrated.client_ts = 1_760_000_000_000 + 1;
        migrated.server_seq = Some(5);
        let mut input = base_set();
        input.push(migrated);
        let snapshot = fold(&input).expect("同 id 同负载＝合法重复");
        assert_eq!(snapshot.events.len(), 5, "异形副本折叠为一份");
        let evt1 = snapshot
            .events
            .iter()
            .find(|e| e.event_id == "evt-1")
            .unwrap();
        assert_eq!(evt1.device_id, "device-a", "保留 canonical 序首位副本");
        assert_eq!(evt1.server_seq, Some(5), "并轨较大 server_seq");
        // 负载冲突的异形副本仍显式报错，与输入序无关
        let mut conflicting = event("evt-1", "device-b", 9, "sent-1");
        conflicting.payload = r#"{"different":true}"#.to_string();
        let mut order_a = base_set();
        order_a.push(conflicting);
        let mut order_b = order_a.clone();
        order_b.reverse();
        assert!(fold(&order_a).is_err(), "异形冲突副本必须检出");
        assert!(fold(&order_b).is_err(), "与输入序无关");
    }

    #[test]
    fn empty_input_folds_to_empty_snapshot() {
        let snapshot = fold(&Vec::new()).expect("空集必折成功");
        assert!(snapshot.events.is_empty());
        assert!(snapshot.partitions.is_empty());
        assert_eq!(fold_canonical_bytes(&Vec::new()).unwrap(), b"[]");
    }
}
