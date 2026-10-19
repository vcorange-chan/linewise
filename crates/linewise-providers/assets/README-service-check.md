# 设置保存时的合成语音检查资产

`service-check-hello.pcm` 是项目既有 TTS 合成控制样本的首 1 秒，
不是用户自然录音、课程或麦克风输入。文件识别与实时听写检查共用该段；
仅用户明确保存服务设置、请求联网检查时发送。

- 原始控制样本：`target/listening-ready-pairs-20261019-01/05-synthetic-control.wav`
- 原始 SHA-256：`19aa120b27a7a9e99f404827913f70b65402a6fab3830c39fdd01ddc838200b0`
- 首词历史证据：`05-synthetic-whisper-chunk-original.json`，Hello 在 0–0.48 秒。
- 生成：FFmpeg 截首 1 秒，`-ac 1 -ar 16000 -c:a pcm_s16le -f s16le`。
- 格式：无文件头的 PCM16 little-endian，单声道，16000 Hz，16000 样本，32000 字节。
- 资产 SHA-256：`b5c40bd2c7936a70fc16d8c7aa60901b1a8ff2636c245a486ac080782f200f34`

源码以 `include_bytes!` 固定包含它；文件检查只添加标准 WAV 头，
实时检查按现有 PCM16 限制分包。不会读取该历史 target 路径或要求用户配置文件。
检查实际模型、认证及响应协议，不要求必须识别为 Hello，也不据此声称识别质量通过。
无文字、缺少最终响应等仍可返回“未验证”，不会为获得绿色状态更换服务、重试或降低协议要求。
