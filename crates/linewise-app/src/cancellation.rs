//! 独立读取端供FFI取消使用；不等待持有App的长处理锁。
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);
impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn reset(&self) {
        self.0.store(false, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    /// 仅组合根传入本地运行时；不序列化、不暴露给业务配置。
    pub fn shared_flag(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }
}
impl crate::App {
    pub fn cancellation_token(&self) -> CancellationToken {
        self.cancellation.clone()
    }
    /// 只在用户明确发起新操作/重试时由入口调用；流水线阶段间不能reset。
    pub fn reset_cancellation(&self) {
        self.cancellation.reset();
    }
    pub fn check_cancelled(&self) -> Result<(), crate::AppError> {
        if self.cancellation.is_cancelled() {
            Err(crate::AppError::Cancelled)
        } else {
            Ok(())
        }
    }
}
