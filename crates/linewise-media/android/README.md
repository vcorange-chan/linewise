# Android 系统媒体适配

`dev.linewise.media.LocalMediaDecoder.decode(sourcePath, targetPath, cancelled)` 在工作线程使用 Android MediaExtractor/MediaCodec，只读取本地文件，输出 PCM16 WAV。原始视频不上传、不覆盖。返回实际 sampleRateHz、channels、frames、durationMs、完整文件 SHA-256；不强称已归一化为 16k 单声道。ASR 的派生重采样由另一个适配步骤负责。

只做 IO：解码、PCM 格式转换、流式写文件与资源回收。Rust `core::mute::plan_mute` 决定所有静音区间，`linewise-media::wav` 执行共享渲染。解码器拒绝未知/超过 4 小时的时长、动态变更音轨格式、非支持 PCM、空产物及 RIFF 溢出；取消或失败删除本次新产物。PCM16 保留；浮点 PCM 保守转换成 PCM16，非法样本拒绝。

Flutter 的 `dev.linewise/media` 薄桥只收路径和 jobId，后台线程执行 `decode`，`cancel` 设置同一个取消标记。文件选择/SAF 授权必须先在平台层复制到私有目录；业务命令及幂等仍由 Rust app 负责。

main/test 源码和测试资产通过 Android app 的 sourceSets 引用，不另打媒体运行库 `.so`。测试 runner 是 `dev.linewise.media.MediaDecoderInstrumentation`，使用 Android 自带 Instrumentation，无外部 JUnit 依赖。10KB 固定夹具由本机 FFmpeg 生成，含 MPEG4 视频和 48kHz AAC 正弦音频，不含用户数据。

设备验证流程：

1. 构建安装主 APK 与 androidTest APK。
2. 交叉构建 Android x86_64 的 `render_pcm` 示例。NDK linker 为 `x86_64-linux-android23-clang.cmd`，目标 `x86_64-linux-android`。
3. 构建 Windows 同一示例，用于跨平台输出对比。
4. 用 Python 运行本目录 `verify.py --adb <adb绝对路径>`。

脚本先运行实际系统解码、校验原视频 SHA/解码帧数及取消/拒覆盖，再在模拟器内执行同一 Rust 渲染器，回读逐样本验零、时间轴及 SHA-256。若 Windows 示例存在，同时要求 Windows/Android 产物逐字节相同。证据写入 `target/media-android-proof/verification.json`。

模拟器结果与真机听辨、包体、耗电、后台生命周期和句末暂停延迟分别验收。媒体 IO 实证不能替代 Flutter 主流程接线或 Android ASR 验收。

2026-10-17 实测：API36.1 x86_64 模拟器真实 MediaExtractor/Codec 解码通过，48kHz 单声道 48,000 帧（1000ms，已按容器时长去除 AAC 尾部 padding）；共用 Rust 渲染后仍 48,000 帧，300–700ms 的 19,200 帧逐样本全零，完整 SHA256 `79b5ca43cf818fdd2dc79ad065b3f4b633ec50de2f3594fdfe3c724059f3ba20`。Windows 与 Android 渲染文件逐字节相同。原视频 hash 不变，拒覆盖和预取消均通过。

时间轴专项：视频 2 秒、音频从 0.5 秒才开始且 1 秒后结束。真实系统解码保持完整 96,000 帧，头 400ms / 尾 400ms 均为零，中间语音区间存在非零样本。Windows FFmpeg 同夹具抽轨 16k 单声道保持 32,000 帧。原来直接串接输出会删除音轨起始偏移和尾部无声区，现按音频 PTS 补间隙并保留容器时间零点；动态重叠时间戳显式失败，不默默错位。

本次专项测试包排除 Cargokit 构建任务（FFI 正同时更新）；测试不启动 Flutter/FFI。Android 端 Rust 渲染用本批实际交叉编译的独立可执行文件，不使用过期 `.so`。因此证明原生媒体和共享渲染，**不计当前 Flutter/FFI 主 APK 联调已通过**；集成包仍需全量重构建验证。

平台缓冲区/输出格式处理参考 [Android MediaCodec 官方文档](https://developer.android.com/reference/android/media/MediaCodec)。
