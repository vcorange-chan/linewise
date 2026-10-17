//! 事件通道骨架：Stream 主通道 + 单调序号（06 §3.1「负载带单调序号，
//! 轮询兜底只拉增量」——本骨架先落主通道，序号全局单调为增量轮询留位）。

use crate::frb_generated::StreamSink;
use std::sync::atomic::{AtomicU64, Ordering};

/// 全局单调序号源：进程内唯一、只增不减；事件负载与 ping 共用，
/// 轮询兜底按「上次已见 seq 之后只拉增量」对齐（spike S3 回放确定性：
/// 墙钟时间戳→单调序号的骨架级预演）。
static SEQ: AtomicU64 = AtomicU64::new(0);

pub(crate) fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

/// 最小事件目录：`Echo` 占位变体，后续 TaskStageChanged 等按 06 §3.1 增补。
pub enum AppEvent {
    /// 回声事件：携带单调序号与载荷
    Echo { seq: u64, payload: String },
}

/// 事件流订阅：每 500ms 推一条 Echo，序号取自全局单调源；
/// 壳侧断开（sink 关闭）即停，零业务、零外呼。
pub fn subscribe_events(sink: StreamSink<AppEvent>) {
    std::thread::spawn(move || loop {
        let event = AppEvent::Echo {
            seq: next_seq(),
            payload: "echo".to_string(),
        };
        if sink.add(event).is_err() {
            break; // 壳侧已取消订阅
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    });
}
