//! # linewise-media
//!
//! L3 媒体运行时绑定：libmpv（播放）、whisper.cpp（本地 ASR）、
//! sherpa-onnx（流式 ASR）。
//!
//! 占位说明：各运行时将以 adapter 形式实现 `linewise-providers`
//! 的 trait，具体绑定待选型与构建脚本确定后在此 crate 内落地。
