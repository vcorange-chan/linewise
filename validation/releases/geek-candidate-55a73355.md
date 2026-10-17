# 55a73355 候选构建

固定源码：`55a733559471d8b5c63a142e2c7fc171d9fd65e9`，包含普通关闭后原 UUID 恢复修复 `2ff068c`。明确用户取消仍为 Cancelled 终态；不迁移旧 Cancelled 任务。

| 平台 | 本轮状态 | 文件 |
|---|---|---|
| Windows x64 | ZIP 已构建；静态、实际接口和生产默认加载通过；可见 GUI/干净机待验 | [ZIP](../../target/shutdown-release-source-01/target/geek-release/OMP-geek-windows-x64-55a73355.zip) |
| Android arm64 + x86_64 | APK已构建及独立静态核验；未安装，不替代旧96实机证据 | [APK](../../target/shutdown-release-source-01/target/geek-release/OMP-geek-android-55a73355.apk) |

Android APK：88,432,521 字节，SHA256 `6f9f4544c64a36231bc1c2c5bbe0c7b1db33b0960065de6cc2478cb1c747afc0`。833源输入前后相同；两种ABI的FFI/whisper共四库ELF/16KiB及ZIP成员对齐、JNI六源metadata、AOT布局均通过独立静态核验。manifest中debuggable/testOnly均未设（有效false）；签名校验通过，仍为原开发证书 `90672631504565476d74bae8f51b0a2d791a8aedefa7b71c80c8e0653dfe212c`，发行身份未确认。构建单worker/2GB JVM参数有实际进程记录；未安装、未启动应用或模型。详见[Android静态核验](../android-shutdown-candidate-static-20261018-01.json)。

Windows ZIP：37,615,255 字节，SHA256 `e7ca2ba0641327ece81411c09c68ef8bd4530d711803f5fbc974af03c999bfd2`。

实际 ZIP 内 `linewise_ffi.dll`：10,275,328 字节，SHA256 `7c51352de0941061dd891cc9367a32d42471f05b76ca4cbca7c6377fe0d04cf6`。25 个包成员、10 项核心文件、23 条本轮构建清单、12 个 x64 PE 的普通/延迟导入核验通过，无 Debug CRT。旧包额外的空顶层 native_assets.json 未再生成；资产内空 NativeAssetsManifest.json 和 Flutter 引擎 DLL 与旧包字节相同。首轮继承旧24条计数而失败的记录保留。

实际接口：新 ZIP DLL 与同源新构建 headless，一次命令24 passed/0 skip；另生产 launch() 默认库名加载1 passed/0 skip。833 个源输入和二进制/测试输入 SHA 前后相同。默认加载只提供库所在目录，没有指定库文件名；它不是可见打包 EXE 或干净机验证。共享播放状态命令也不是扬声器或人工试听证据。

完整自动回归：Rust597 passed/20 ignored、严格Clippy；客户端110 passed/27 skips、完整目录Dart analyze NoIssues。包装调用的 SkipChecks=true 如实保留，实际回归收条独立关联；不把环境跳过项改为通过。保存的真实 ASR 原件用于接口输入身份，不在本轮重新推理；语义服务为明确本机协议夹具。

证据：[完整回归](../shutdown-full-regression-20261018-01.json)、[静态包核验](../windows-shutdown-candidate-static-20261018-01.json)、[实际接口与默认加载](../windows-shutdown-native-contract-20261018-01.json)、[关闭恢复受控验证](../native-runtime-shutdown-recovery-20261018-01.json)。

仍待：新包真实模型/GUI关闭恢复、两端完整流程、实际兼容API、人工试听和目标设备性能；发行签名身份、媒体对应源码与通知材料各自未收口。手机安全选择留给用户，不安装/清数据或关闭保护。四小时旧headless压力测试独立运行，不作为本修复版本的关闭恢复证明。e515媒体诊断收尾修正是此候选之后的显式诊断入口变化，另行固定源码构建，不把本候选当该诊断包。

总进度仍 **41/60=68.3%**，以根目录 PROGRESS.md 为准。
