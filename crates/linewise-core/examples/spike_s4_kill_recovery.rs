//! 历史 S4 现在仅演示顺序助手的限定职责。
//! 真实杀进程恢复测试：cargo test -p linewise-app --test recovery_process
//! 不再根据日志行数伪造 ResponsePersisted/Parsed/StateAdvanced。
use linewise_core::{
    cachekey::content_hash,
    execution::{validate_checkpoint, Checkpoint},
};
use linewise_core::{validate_dispatch_order, DispatchStep};

fn main() {
    let intent = Checkpoint {
        task_id: "example".into(),
        request_hash: content_hash(b"request"),
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    let mut skipped = intent.clone();
    skipped.step = DispatchStep::StateAdvanced;
    // 顺序助手故意允许跳步；实际执行器不能因此制造响应证据。
    assert!(
        validate_dispatch_order(&[DispatchStep::Dispatched, DispatchStep::StateAdvanced]).is_ok()
    );
    assert!(validate_checkpoint(Some(&intent), &skipped, None).is_err());
    println!("ordering-only demonstration passed; real process recovery: cargo test -p linewise-app --test recovery_process");
}
