# Android 本地语音识别

`LocalWhisper.transcribeRaw(modelPath, audioPath, language, cancelled)` 使用已明确选定的本地 GGML 文件和 PCM16 WAV，返回 UTF8 `ByteArray`。JNI 不使用 `NewStringUTF` 搬运正文，避免 emoji/非 BMP 字符在 modified UTF8 中损坏；文件路径显式从 UTF16 编码为标准 UTF8。调用方先持久化原始字节，再交共享 Rust `parse_whisper_response` 验证，Dart 不转换成另一份业务字幕。

CPU 运行库固定官方 whisper.cpp v1.9.5 commit `d1be6fde11ac6e0407606b4e42fe72d34add8037`；关闭 GPU、OpenMP、FFmpeg 和依赖宿主 CPU 的编译选项，不假设 Android 设备有额外 SIMD 指令。模型不随 APK 打包，构造及启动不下载模型。显式选择的模型文件缺失或 JNI 未安装时返回错误。

处理有界：每次最多读取 30 秒 PCM，流式下混单声道，窗化 sinc 低通重采样至 16kHz，再调用同一上下文推理。所有时间戳加回原时间偏移。词戳缺失/乱序/非正区间/跨越句边界时不给伪造词级证据，保留原句而清空该句 words。BPE 碎片合并为有效 UTF8 后才输出词；无空格语言的细粒度词戳、30 秒窗口边界精度仍待单独质量夹具，不将一次英文合成语音通过视为全语种认证。

取消通过共享 AtomicBoolean 监测线程进入 native 原子标记，ggml abort callback 停止推理。上下文、文件和任务登记均有作用域回收。原始响应最大 16MB；音频最多 4 小时；不会将整片解码音频或浮点音频载入内存。模型自身内存仍随型号变化。

## 构建与模型准备

显式运行 `prepare_whisper.py` 获取/验证固定源码；脚本拒绝错误 commit 和被改动的源码。可用已装有 PyTorch 的 Python 运行该脚本的 `--convert-model <已有small.pt> --whisper-assets-root <包含whisper/assets的父目录> --output-dir <输出目录>`，调用官方转换器输出 `ggml-model.bin`。它不下载模型。

运行 `build_whisper.py --sdk <Android SDK路径> --abi x86_64 --abi arm64-v8a`。NDK CPU 静态依赖合入单个 JNI `.so`，16KB ELF 页对齐；输出在仓库 `target/media-android-jniLibs/<abi>`，Gradle sourceSets 已引用该目录。没有覆盖 Flutter 的原生 CMake 入口。`--quantizer` 额外构建官方离线量化工具（不入 APK）。模型转换/量化都生成新文件，不覆盖原件。

第三方许可见 [licenses/whisper.cpp-LICENSE.txt](licenses/whisper.cpp-LICENSE.txt)；官方源码和发布记录见 [whisper.cpp v1.9.5](https://github.com/ggml-org/whisper.cpp/releases/tag/v1.9.5)。

## 2026-10-17 实证及未通过门

- 两个 ABI NDK 编译及 strip 成功：x86_64 2,038,456 bytes，arm64-v8a 1,751,640 bytes。不含模型，也不依赖额外 FFmpeg `.so`。最后一次 JNI SHA256 为 x86_64 `df43ddb56ac155d1190741de4e2a67be56787d79b9c69cec19abd7bfe19df895`、arm64-v8a `8144076e3b6911b43c69941203ddffd927155736fb746d5b2f5f852dee0ab460`；只有 x86_64 已在模拟器运行，arm64 仍缺真机运行证据。
- API36.1 x86_64 模拟器实际推理：现有 small.pt 经官方转换得到 487,601,967 bytes GGML；22.05kHz、6.76 秒 Windows 本地 TTS 英文，经 JNI 内重采样后返回 1 段 15 词，37.218 秒。emoji 文件名路径正常。
- 原始 JSON 文件保存在 `target/media-android-proof/asr-response.json`；真实共享 Rust 重解析和词戳验证测试通过。
- 真实 JNI 取消：250ms 后设置同一取消标记，模型加载/推理停止且上下文释放，4,821ms 返回 CancellationException；设备 runner 通过。复跑正常推理39.884秒、15词、峰值746,168KB。
- **small F16 和 small Q4 均未通过 Android 400MB 设计门。** 不能把本地运行成功当作手机内存达标。
- 该项是 JNI/设备专项，主 Flutter/FFI 全集成安装包、真机、语言质量、词戳 ±40ms、长文件窗口边界均分别验收。

固定夹具为 6.76 秒本地 TTS 英文。runner 检查完整 15 词与预期原文一致、不是只检查有文本，同时验证取消成功和安装包中实际 JNI 的 SHA256。各次证据有独立 run_id，目录为 `target/media-android-proof/asr-runs/<run_id>/`，含原始响应、runner 输出和模型/音频/JNI hash；顶层文件仅为最新结果别名。Git 中 [validation](validation) 保存不可变摘要，模型不入 Git。

| 模型/选项 | 模型 bytes | ASR ms | 取消 ms | 峰值 RSS KB | run_id |
| --- | ---: | ---: | ---: | ---: | --- |
| small F16 | 487601967 | 39884 | 4821 | 746168 | 20261017T083303Z-a70785250bca |
| small Q4_0 | 145458015 | 5968 | 5623 | 444588 | 20261017T083410Z-179ee1db08fb |
| small Q4_0 + Flash Attention | 145458015 | 8763 | 5733 | 443492 | 20261017T083854Z-29de4e1e677f |
| base Q5_1 | 59707625 | 8835 | 6834 | 385016 | 20261017T084257Z-e539bafff7b8 |

Flash Attention 本夹具仅减约 1MB 且更慢，已回退关闭。base Q5_1 是显式取得的官方开发实测资源，不更改产品默认模型，不引入启动下载；SHA256 `422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898`。该次 JNI 组件峰值为 394,256,384 bytes，距十进制 400MB 仅约 6MB；测试未启动 Flutter，因此**整 App 同时运行模型的内存门仍未通过验收**。短英文合成夹具正确不代表真实语料/多语言质量。

显式量化：先 `build_whisper.py --sdk <SDK> --abi x86_64 --quantizer`，再 `quantize_model.py --adb <adb> --model <本地GGML> --output <新文件> --type q4_0`，运行固定官方离线工具且拒绝覆盖。

设备重跑：主包/测试包安装后，运行 `verify_asr.py --adb <adb> --model <显式模型> --audio <固定英文PCM夹具>`。Windows 的 `adb shell` 标准输入会在 0x1a 处截断；脚本使用二进制 adb push 后复制入测试应用私有目录，并逐文件 SHA256 核对，避免把截断文件误判成推理问题。
