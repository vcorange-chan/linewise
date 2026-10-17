//! frb API 面（`rust_input` 扫描根）：三通道最小目录。
//!
//! - [`handshake`]：init 握手 + ping（命令通道骨架）
//! - [`events`]：事件流 + 单调序号（事件通道骨架）
//! - [`echo`]：core DTO 原生映射回传（查询通道骨架，纯透传）
pub mod echo;
pub mod events;
pub mod handshake;
pub mod session;
pub mod workspace_events;
