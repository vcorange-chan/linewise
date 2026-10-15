//! # linewise-storage
//!
//! 持久化层：SQLite 存储（项目、文本轨、编辑脚本、进度等）。
//!
//! 占位说明：schema 与读写 API 待核心数据模型稳定后在此 crate 内落地，
//! 届时通过 `linewise-providers::ProgressStore` trait 暴露进度存取能力。
