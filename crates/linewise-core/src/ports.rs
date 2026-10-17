//! Storage 边界③。按 Q4 先实现真实消费者所需方法，不预铺空实现。
use crate::execution::{Checkpoint, Material};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageError {
    Io(String),
    Corrupt(String),
    Conflict(String),
    Unsupported,
}
impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for StorageError {}

/// CheckpointRepo 的派发子协议；save/响应存储必须原子且持久。
pub trait CheckpointRepo: Send + Sync {
    fn latest(&self, task_id: &str) -> Result<Option<Checkpoint>, StorageError>;
    fn save(&self, checkpoint: &Checkpoint) -> Result<(), StorageError>;
    /// 原始响应和 ResponsePersisted 必须同一事务提交，先于任何语义解析。
    fn save_response(&self, checkpoint: &Checkpoint, bytes: &[u8]) -> Result<(), StorageError>;
    fn raw_response(&self, task_id: &str) -> Result<Option<Vec<u8>>, StorageError>;
    fn trace(&self, task_id: &str) -> Result<Vec<Checkpoint>, StorageError>;
}

pub trait MaterialRepo: Send + Sync {
    fn put(&self, material: &Material) -> Result<String, StorageError>;
    fn get(&self, id: &str) -> Result<Option<Material>, StorageError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdemBegin {
    Fresh,
    InProgress,
    Replayed(Vec<u8>),
}

/// UUID 防抖与 fingerprint 冲突检测，业务内容去重另由 MaterialRepo 承担。
pub trait IdempotencyStore: Send + Sync {
    fn begin(&self, key: &str, fingerprint: &str, now_ms: i64) -> Result<IdemBegin, StorageError>;
    fn finish(&self, key: &str, fingerprint: &str, result: &[u8]) -> Result<(), StorageError>;
}

/// 首个实际消费的三端口；后续能力按 Q4 增添，不能以缺省假成功替代。
pub struct StoreBundle {
    pub checkpoints: std::sync::Arc<dyn CheckpointRepo>,
    pub materials: std::sync::Arc<dyn MaterialRepo>,
    pub idempotency: std::sync::Arc<dyn IdempotencyStore>,
}
