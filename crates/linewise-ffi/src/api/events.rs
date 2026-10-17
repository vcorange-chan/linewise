//! Legacy transport-health heartbeat. Business events use workspace_events and
//! the session EventLog; this counter never represents business progress.

use crate::frb_generated::StreamSink;
use std::sync::atomic::{AtomicU64, Ordering};

/// Process-local diagnostic counter shared only with ping. Independent from the
/// business EventLog sequence used by incremental workspace reads.
static SEQ: AtomicU64 = AtomicU64::new(0);

pub(crate) fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

/// Transport health only; never fold Echo into a task's business state.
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
