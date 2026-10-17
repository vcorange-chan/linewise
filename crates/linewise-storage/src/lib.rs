//! # linewise-storage
//!
//! 持久化层：SQLite 存储（项目、文本轨、编辑脚本、进度等）。
//!
//! 原生实现 core::ports，零 providers 依赖。首个实际消费者使用材料、
//! 请求检查点和命令幂等三端口；其他 Q4 端口随后按消费者增添。
#![forbid(unsafe_code)]
mod sqlite;
pub use sqlite::SqliteStores;
