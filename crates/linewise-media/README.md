# 本地媒体运行时

`MediaRuntime` 是探测/抽轨边界。桌面 `FfmpegRuntime` 显式接收 ffmpeg 与 ffprobe 路径，拒绝远程输入，探测后限制 4 小时，抽出 16kHz 单声道 PCM16 WAV。Android 可注入 MediaExtractor 实现；当前不假称已打包 FFmpeg。

`PcmWavRenderer::render` 消费 core 计算的 `MuteSpans`，不决定 grounded、删词或业务降级。区间是必须全零的内侧段；默认使用 30ms fade，必须在 20–50ms 内，fade 在零段外侧的保护带。core 使用 50ms 保护带时尚有 20ms 不变余量。创建新文件，拒绝覆盖源或既有目标，失败/取消清理本次新建文件。约 64KB 流式缓冲，无整片驻留。完成后独立回读 `verify_rendered`，核对采样率、帧数及各声道所有静音样本。

`RenderReport` 样本数按每声道 PCM 帧计数，另列 channels，与 core 的 samples/rate 时长定义一致。当前输出是无损 WAV；Opus/MKA 封装体积及编码 priming 仍需独立验收。

产物完成后另以 64KB 缓冲计算完整文件 SHA-256，返回 `RenderReport.file_sha256`。`checksum::file_sha256` 可用于重新校验存档；core 的整片字节哈希不用于读取长音频。回读发现非零静音样本或损坏时间轴时失败并清理本次产物。

Windows 本地识别采用随包 `linewise-whisper-worker.exe` 与已导入 GGML `.bin`，
运行时不依赖 Python。`WhisperChunkRuntime` 仍使用实际 suspended child 先绑定、单次模型加载、
每次授权一个 30 秒原帧窗口和原子 v2 raw；Windows/Android 共用 PCM/重采样/推理代码。
共享 Rust 验证词戳、切句、持久游标并管理取消退出证明。
旧 Python 身份仅保留完成原件的解码/重放，不再启动 Python。
新 native 模型和整包实测状态以本轮收条为准，详见 [WHISPER_SESSION.md](WHISPER_SESSION.md)。

`ForcedAlignmentRuntime` 保持独立端口。桌面 `CtcAlignmentRuntime` 使用已安装 TorchAudio 2.7 的 Wav2Vec2 英文 CTC，显式接收 Python、模型文件、作业目录。模型只从本地文件读取，运行时不下载。上层先语义划句并验证切片拼接等于全部 TXT，再将原句送入 CTC；完整原始 JSON 先落盘，随后验证原句、词戳、置信度与不重叠时间轴。失败实际保存阅读稿，界面时间戳为缺失值，不以 ASR 正文或均匀分配伪造对齐。

当前 CTC 验收覆盖英文约 6.7 秒/3 句/15 词的 SQLite 保存及重启复用，以及 148.797 秒重复语音的 22 原切片/330 词真实跨窗对齐（84.79 秒）。音频按 20 秒读取、左右 1 秒上下文；声学中间件映射到磁盘，以字符上下文单调锚点分成最多 60 秒的 forced_align 窗，每窗帧数×目标字符数最多一千万。总输入允许不超过四小时，但自然长片/四小时模型推理仍未验收；重复样本不替代自然长片。中文、数字和安装模型不支持的字符明确降级阅读稿，Android 尚无 forced-alignment runtime。完整设计、首次重复词失败与修复证据见 [ALIGNMENT.md](ALIGNMENT.md)。

依据 [TorchAudio 官方强制对齐教程](https://docs.pytorch.org/audio/2.7.0/tutorials/ctc_forced_alignment_api_tutorial.html) 与 [官方英文模型定义](https://docs.pytorch.org/audio/2.7.0/generated/torchaudio.pipelines.WAV2VEC2_ASR_BASE_960H.html)。本次明确下载的官方权重为 `wav2vec2_fairseq_base_ls960_asr_ls960.pth`，377,664,473 字节，SHA256 `488fd4f16de84438ffc945334278c1b9fb9b7159a806c1080b16111a958c945d`。权重不提交 Git。实际完整链测试需设置 `LINEWISE_CTC_PYTHON`、`LINEWISE_CTC_MODEL`、`LINEWISE_SPEECH_FIXTURE` 后运行 `cargo test -p linewise-bootstrap --features factory-media --test text_alignment actual_ctc -- --ignored --nocapture`；其中语义划句采用明确标注的 fixture，未冒称付费 LLM 端到端验收。

Android 已新增官方 whisper.cpp CPU JNI 与同一原始 JSON 边界，端内实际推理及 Rust 严格重解析通过；small 模型内存门尚未通过。构建、验证及具体限制见 [android/ASR.md](android/ASR.md)。

进程统一支持超时、取消及 kill/wait。构造零副作用；stderr 不记录（运行库可能打印正文）。这些接口是阻塞 IO，组合根须在工作线程调用。

## 2026-10-17 验证

- 单测：双声道样本数不变、静音段全零、保护带淡入淡出、空计划逐字节复制、原件及已有产物不可覆盖、无效区间/坏 WAV/取消不留产物、原始 ASR 响应保留及词戳拒错。
- Windows 真实 FFmpeg：48kHz 双声道音频抽为 16kHz 单声道，处理前后 1 秒；真实进程超时和取消回收。
- Windows 真实 Whisper Python + 已安装 small.pt：本地系统 TTS 生成英文语音，实际推理返回 hello 和有效词戳，原始 JSON 写盘后重解析通过。与上述测试合计 7 项通过、0 跳过，40.54 秒。并非 whisper.cpp 或 Android ASR 验收。
- release 4 小时流式压力实测：230,400,000 帧、46,080,000 静音帧；加入完整SHA256后重跑，渲染加独立回读验零与校验和共 2.147 秒，输出时间轴 14,400,000ms。源为非零常量 PCM（非语音听辨）；未覆盖手机体积/内存/耗电、主观边界正确率。
- Android API36.1 x86_64 模拟器：系统真实视频解码→同一 Rust 渲染，48,000 帧不变、19,200 静音帧全零；Windows/Android 产物逐字节相同。补测 0.5 秒起始偏移及尾部无声区，两端均保留完整 2 秒时间轴。专项测试包和完整App验收的区别、SHA256及重跑说明见 [android/README.md](android/README.md)。

真实运行测试用 `#[ignore]` 标明，需显式提供 `LINEWISE_FFMPEG`、`LINEWISE_FFPROBE`。原生 Whisper 实测需 `LINEWISE_CHUNK_NATIVE_WORKER`、`LINEWISE_CHUNK_MODEL`、`LINEWISE_CHUNK_WAV`（英文含 hello），执行 `whisper_session::tests::actual_installed_whisper_worker_preserves_v2_raw_word_evidence` 的显式 ignored 测试；旧 Python 环境变量只属于上述历史证据。长音频测试单独运行 `cargo test -p linewise-media --release four_hour_streaming_render_keeps_every_frame -- --ignored --nocapture`。默认测试不把跳过的本地运行库验收计为完成。
