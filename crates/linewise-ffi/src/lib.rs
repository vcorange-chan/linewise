//! # linewise-ffi
//!
//! FFI 边界：flutter_rust_bridge 生成代码的宿主 crate。
//!
//! 最小面（06 §3.1/§4.1 三通道骨架 + Q9 初始化红线）：
//! - 命令/握手：[`api::handshake::init`]（api_version 握手）、[`api::handshake::ping`]
//! - 业务事件：[`api::workspace_events::subscribe_workspace_events`]（共享 EventLog，增量补拉同源）
//! - 健康诊断：[`api::events::subscribe_events`]（Echo，不代表业务进度）
//! - DTO 复用：[`api::echo`] 直接携带 core serde 类型，frb 原生映射
//!
//! 铁律：本 crate 只传输零业务——判分/护栏/状态机等规则一律不入；
//! init 不验证 Key、不查余额、不启动模型、不派发任何供应商请求
//!（Q9 §6；真实装配属 `linewise-bootstrap`，随第一个真实消费者落地）。
//!
//! 版本口径（06 §3.4）：`API_VERSION` 管辖 FFI 传输面，与
//! `domain_schema_version`/`provider_contract_version` 正交，握手各报各号。

#[cfg(any(target_os = "android", test))]
pub mod android_audio_platform;
pub mod api;
mod bootstrap;
mod frb_generated;
#[cfg(any(target_os = "android", test))]
pub mod native_chunk_adapter;
#[cfg(any(target_os = "android", all(test, feature = "native-ctc")))]
pub mod native_ctc;
#[cfg(any(target_os = "android", test))]
pub mod native_jvm;
#[cfg(any(target_os = "android", test))]
pub mod native_stage_adapter;
