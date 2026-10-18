//! 命令通道骨架：api_version 握手 + ping。
//!
//! init 只做传输层握手（06 §3.4「握手各报各号」），零装配、零外呼——
//! 不验证 Key、不查余额、不启动模型、不派发供应商请求（Q9 §6 初始化红线）。

use anyhow::bail;

use super::events::next_seq;

/// 本 crate FFI 传输面的 api_version（与 domain_schema_version 正交）。
const API_VERSION: u32 = 3;

/// init 请求：壳侧上报其 api_version。
pub struct InitRequest {
    pub api_version: u32,
}

/// init 响应：服务端（Rust 核心）自报版本与能力位。
pub struct InitResponse {
    /// ffi crate 版本（CARGO_PKG_VERSION）
    pub server_version: String,
    /// 传输层能力位（三通道骨架；真实能力位由 GetCapabilities 装配注入，见 06 §3.1）
    pub capabilities: Vec<String>,
    /// 服务端 api_version（握手各报各号）
    pub api_version: u32,
}

/// Register panic diagnostics and warnings without logging transport payloads.
#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    // The FRB template enables Trace, including WebSocket audio and headers.
    // Provider failures reach the UI through typed results, not wire dumps.
    flutter_rust_bridge::setup_log_to_console(log::LevelFilter::Warn);
    flutter_rust_bridge::setup_backtrace();
}

/// ping 响应：全局单调序号（与事件流同一序号源，见 [`super::events`]）。
pub struct Pong {
    pub seq: u64,
}

/// api_version 握手：major 不符即拒（旧版留一个 minor 周期，06 §3.4）。
pub fn init(req: InitRequest) -> anyhow::Result<InitResponse> {
    if req.api_version != API_VERSION {
        bail!(
            "api_version mismatch: client={} server={API_VERSION}",
            req.api_version
        );
    }
    Ok(InitResponse {
        server_version: env!("CARGO_PKG_VERSION").to_string(),
        capabilities: vec![
            "command".to_string(),
            "query".to_string(),
            "event".to_string(),
        ],
        api_version: API_VERSION,
    })
}

/// 连通性探针：只取号，零副作用。
pub fn ping() -> Pong {
    Pong { seq: next_seq() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_ok_on_matching_version() {
        let resp = init(InitRequest {
            api_version: API_VERSION,
        })
        .expect("handshake");
        assert_eq!(resp.api_version, API_VERSION);
        assert_eq!(resp.capabilities, vec!["command", "query", "event"]);
        assert!(!resp.server_version.is_empty());
    }

    #[test]
    fn init_rejects_version_mismatch() {
        assert!(init(InitRequest {
            api_version: API_VERSION + 1
        })
        .is_err());
    }
}
