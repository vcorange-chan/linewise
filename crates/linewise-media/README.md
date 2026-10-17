# 本地媒体运行时

`MediaRuntime` 是探测/抽轨边界。桌面 `FfmpegRuntime` 显式接收 ffmpeg 与 ffprobe 路径，拒绝远程输入，探测后限制 4 小时，抽出 16kHz 单声道 PCM16 WAV。Android 可注入 MediaExtractor 实现；当前不假称已打包 FFmpeg。

`PcmWavRenderer::render` 消费 core 计算的 `MuteSpans`，不决定 grounded、删词或业务降级。区间是必须全零的内侧段；默认使用 30ms fade，必须在 20–50ms 内，fade 在零段外侧的保护带。core 使用 50ms 保护带时尚有 20ms 不变余量。创建新文件，拒绝覆盖源或既有目标，失败/取消清理本次新建文件。约 64KB 流式缓冲，无整片驻留。完成后独立回读 `verify_rendered`，核对采样率、帧数及各声道所有静音样本。

`RenderReport` 样本数按每声道 PCM 帧计数，另列 channels，与 core 的 samples/rate 时长定义一致。当前输出是无损 WAV；Opus/MKA 封装体积及编码 priming 仍需独立验收。

产物完成后另以 64KB 缓冲计算完整文件 SHA-256，返回 `RenderReport.file_sha256`。`checksum::file_sha256` 可用于重新校验存档；core 的整片字节哈希不用于读取长音频。回读发现非零静音样本或损坏时间轴时失败并清理本次产物。

`WhisperPythonRuntime` 是已安装 Python Whisper 的桌面适配器，显式配置 executable、ffmpeg、model_dir、model。传入本地模型文件路径，不触发模型下载。`transcribe_raw` 只返回原始 JSON，调用方先持久化再执行 `parse_whisper_response`。严格检查词戳/置信度，不伪造时间证据。`ForcedAlignmentRuntime` 是独立端口，尚无具体 forced-alignment 实现，不能用 ASR 冒充外部字幕对齐。

Android 已新增官方 whisper.cpp CPU JNI 与同一原始 JSON 边界，端内实际推理及 Rust 严格重解析通过；small 模型内存门尚未通过。构建、验证及具体限制见 [android/ASR.md](android/ASR.md)。

进程统一支持超时、取消及 kill/wait。构造零副作用；stderr 不记录（运行库可能打印正文）。这些接口是阻塞 IO，组合根须在工作线程调用。

## 2026-10-17 验证

- 单测：双声道样本数不变、静音段全零、保护带淡入淡出、空计划逐字节复制、原件及已有产物不可覆盖、无效区间/坏 WAV/取消不留产物、原始 ASR 响应保留及词戳拒错。
- Windows 真实 FFmpeg：48kHz 双声道音频抽为 16kHz 单声道，处理前后 1 秒；真实进程超时和取消回收。
- Windows 真实 Whisper Python + 已安装 small.pt：本地系统 TTS 生成英文语音，实际推理返回 hello 和有效词戳，原始 JSON 写盘后重解析通过。与上述测试合计 7 项通过、0 跳过，40.54 秒。并非 whisper.cpp 或 Android ASR 验收。
- release 4 小时流式压力实测：230,400,000 帧、46,080,000 静音帧；加入完整SHA256后重跑，渲染加独立回读验零与校验和共 2.147 秒，输出时间轴 14,400,000ms。源为非零常量 PCM（非语音听辨）；未覆盖手机体积/内存/耗电、主观边界正确率。
- Android API36.1 x86_64 模拟器：系统真实视频解码→同一 Rust 渲染，48,000 帧不变、19,200 静音帧全零；Windows/Android 产物逐字节相同。补测 0.5 秒起始偏移及尾部无声区，两端均保留完整 2 秒时间轴。专项测试包和完整App验收的区别、SHA256及重跑说明见 [android/README.md](android/README.md)。

真实运行测试用 `#[ignore]` 标明，需显式提供 `LINEWISE_FFMPEG`、`LINEWISE_FFPROBE`。Whisper 额外需要 `LINEWISE_WHISPER`、`LINEWISE_WHISPER_MODELS`、`LINEWISE_SPEECH_FIXTURE`（英文含 hello）。长音频测试单独运行 `cargo test -p linewise-media --release four_hour_streaming_render_keeps_every_frame -- --ignored --nocapture`。默认测试不把跳过的本地运行库验收计为完成。
