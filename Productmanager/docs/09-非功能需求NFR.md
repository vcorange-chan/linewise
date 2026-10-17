# 09 · 非功能需求（NFR）

> 时序 / 性能 / 静音 / 多语种输入渲染 / 内存 / OTA / 任务队列 / 平台 / 隐私。
> 全部来自三轮讨论与用户决策，数值为验收口径。

---

## 1. 播放时序

| 编号 | 需求 | 指标 |
|---|---|---|
| NFR-T1 | 句末自动暂停误差 | **≤80ms**（libmpv 音频时钟，实测目标 ≤50ms） |
| NFR-T2 | 变速 | 0.5–2.0x，scaletempo 保音高 |
| NFR-T3 | AB 循环 / 重播本句 | 支持，到点精确 |
| NFR-T4 | 双音频换源 | 仅在句边界切换（绝不在句中切源）；切换保留播放位置；重载中断 100–300ms 可接受 |
| NFR-T5 | 时间轴不变量 | 处理后音频与原始**解码域 PCM 样本数相等**（静音不裁剪，不以压缩帧计；ADR-U0-01），句 start/end 静音前后不变 |

## 2. 处理性能

| 编号 | 需求 | 指标 |
|---|---|---|
| NFR-P1 | 1h 素材全流程（抽轨→云端 ASR→切句→二次切分→重写→静音→入库，不含翻译缓存未命中排队） | 目标 **≤3min** |
| NFR-P2 | 4h 素材全流程 | 任务可中断、关应用后可恢复，完成系统通知；桌面 CPU 本地 ASR 转写约 40–120min 属预期（进度页可见） |
| NFR-P3 | **静音预处理性能** | **4h 音频桌面渲染 ≤8 分钟**（词级时间戳已就绪；FFmpeg 近实时线性处理，本地 CPU、服务端 0 成本） |
| NFR-P4 | 自带字幕轻量对齐 | 仅对含 delete 的句子跑词级 forced alignment；全片对齐非必需（若跑全片，4h 桌面约 10–30min，进度页单列"音频对齐"步骤） |
| NFR-P5 | B 类听写延迟 | 单句 3–10s，端到端 ≤1.5s（云）/ ≤1s（本地） |

## 3. 音频静音规格

| 编号 | 需求 | 规格 |
|---|---|---|
| NFR-M1 | fade 时长 | 静音段两端 **20–50ms** 淡入淡出，消除边界爆音 |
| NFR-M2 | 保护间隙 | 词级区间前后各留 30–60ms，避免截相邻词起声/尾音 |
| NFR-M3 | 连续静音段 | 合并为单一静音段，减少碎片停顿感 |
| NFR-M4 | 处理方式 | 幅度归零（volume=0/anull 或 PCM 置零+线性斜坡）；无 TTS、无重录、无变速、无音高改动 |
| NFR-M5 | 产物 | 独立新文件（Opus 32kbps，与原始同格式）；`mute_spans+checksum`；原始音频永不覆盖；幂等可一键重建 |
| NFR-M6 | 失败策略 | 对不齐的词只删文本不静音；substitute 默认不静音；grounded=false 永不静音 |
| NFR-M7 | 存储 | 4h 双份音频 ≈110MB；可重建，按缓存策略清理 |

## 4. 多语种输入与渲染

- **IME**：判分监听 `compositionend`，中文/日文输入法组词期间不判分、不标错。
- **RTL**：阿拉伯语/乌尔都语 `dir=auto`，Flutter Directionality 自动；阿英混排（句中夹英文词）须入 T3 验收用例。
- **归一化插件**（每语种 2–5 人日，T3 需母语者审校）：阿语 hamza/变音符号、印地 matra、乌尔都 Nastaliq/Naskh 同词异拼、CJK 全半角。
- 编码探测：UTF-8/GBK/UTF-16（charset-normalizer）。
- 字幕：SRT/VTT/ASS/LRC/TXT；PGS 位图字幕不支持并提示。TXT 无时间轴时经 LLM 划句 + forced alignment（WhisperX）反填时间轴后**支持逐句播放**；对齐失败降级为阅读稿并明确提示（4h 素材全片对齐桌面约 10–30 分钟，进度页单列"音频对齐"步骤，见 NFR-P4）。

## 5. 内存与稳定性（内存纪律）

- 4h/约 60MB Opus 全程**流式分块**（Silero VAD 切块送 ASR），任何时刻不持有整片音频/字幕到内存。
- 峰值内存优化目标：桌面 **≤1GB**；Android 中端机 **≤400MB**。2026-10-17 用户批准 ADR-CODEX-02：Android 400MB 暂不阻挡六阶段推进，先完成完整功能和正式包；最终发布门槛依据目标真机长任务、播放并行、取消后内存释放及系统终止情况实测确定。未达 400MB 如实记录，不自动记为性能达标；模拟器 profile 数值不能代替真机 release 结论。
- Silero VAD 切块防 Whisper 长音频静音幻觉；LLM 分块处理、块间 1–2 句重叠。

## 6. 模型 OTA

- Whisper 模型不进安装包，首次启用按语种 OTA（base ~140MB / small ~460MB，量化 40–150MB），存 app 私有目录。
- 下载失败/中断自动回退云端 ASR；iOS 以数据文件下发 OTA、不下发可执行代码。
- libmpv 随包 +15–25MB/平台。

## 7. 可恢复任务队列

- SQLite 持久化任务状态机，每块处理状态落盘；崩溃/关应用可恢复续跑。
- Android 前台服务 + 通知栏进度；Windows 系统托盘任务；完成系统通知。
- 静音渲染幂等（清单确定），失败可重新生成。

## 8. 平台与分发

- **Windows + Android 同源一套 Dart 代码**（Flutter 单壳）；L1 Rust 核心五端可编译（Linux/macOS/iOS 为编译目标）。
- Windows：NSIS/MSIX，标准 cargo 出 DLL；Android：APK，cargo-ndk 打 arm64-v8a（必要时 armeabi-v7a），CI 矩阵化。
- L1 禁止链接平台专有库，平台差异全部沉到 adapter crate。
- 不依赖已归档的 ffmpeg-kit：libmpv 内部 FFmpeg 负责 demux/静音渲染，缺口用 sidecar 或 cargo-ndk 自编译。
- 首个 spike 验证：flutter_rust_bridge / media_kit / sherpa-onnx 成熟度（用户判定已成熟）。

## 9. 隐私与数据保留

- 视频字节零上云（抓包/流量审计可验证）；视频最长 4h。
- 上云仅 16kHz 单声道 Opus ≈15MB/h；服务端音频处理完即删、72h 硬 TTL（删除日志化）。
- BYO key 存 Keystore/Credential Manager，加密、不上传、不打日志。
- 学习记录本地必存；商业版云同步按类别三策略（答题＝append-only 事件流、偏好＝句级 LWW、课程修订＝版本并存，ADR-U0-04）。

## 10. AI 工程纪律（NFR）

- 接口定义先行：core trait 签名锁定为统一契约规范后再实现。
- 跨 AI review：每段代码由另一个 AI 审。
- FFI 边界收窄，集成测试必须覆盖 flutter_rust_bridge 边界。
- Rust 核心靠类型系统 + 夹具测试 + clippy 兜底 AI 生成质量；多模态模型只画图识图，不写逻辑代码。
