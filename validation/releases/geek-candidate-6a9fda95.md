# 6a9fda95 自用测试候选

固定源码 `6a9fda959bfe958e5b03b5521cd288794d956b4f`。本候选包含普通关闭隔离、TXT 对齐后的媒体补全、可靠词戳高亮、Android 文稿对齐模型导入及原生队列接线，以及 ORT 打包字节保全修复。Android 实际对齐模型、最新两端完整界面流程及最终安装仍待验收；本页不是六阶段完成声明。

| 平台 | 文件 | 已取得的结果 |
|---|---|---|
| Windows x64 | [完整 ZIP](../../target/geek-ctc-source-02/target/geek-release/OMP-geek-windows-x64-6a9fda95.zip) | 构建、独立静态、实际接口 24 项及默认加载 1 项通过；可见程序启动待验 |
| Android arm64 + x86_64 | [APK](../../target/geek-ctc-source-02/target/geek-release/OMP-geek-android-6a9fda95.apk) | 构建、两项独立静态检查及合并通过；未安装本候选 |

Windows ZIP：37,742,183 字节，SHA256 `6d52aaa89afa2f43cd9ef62a6a159039f411ec0fefa7561693902f9f37e436ec`。实际 ZIP 内 DLL：10,622,976 字节，SHA256 `675bb2284a61477d5dd7fb8d240fbaf5afc06cc6ca1b71c26c50a16cbbe52acb`。同源后台程序：9,998,848 字节，SHA256 `4a478c3550a72f56874dde9dd5eddbd50dd608e9153b3f620277c3e54b5695d4`。25 个 ZIP 成员与实际 Release 一致，内容、PE、默认库名及固定源码身份检查通过，见 [Windows 静态记录](../windows-ctc-candidate-static-20261018-02.json)。构建使用 `SkipChecks`；独立回归与接口结果另列，不将打包代替测试。

Windows 新包接口实际结果为 24 passed、0 failed、0 skipped；生产默认加载另为 1 passed、0 failed、0 skipped，两个命令及外层进程均实际 exit0，22 个新测试数据库通过完整性检查。旧 schema17 数据库仅复制到自有副本，由新后台程序的公开查询入口正常升级到18，原业务列、原始响应及课程不变；原库与封存副本保持原字节。首轮启动被沙箱 SDK 写锁权限阻住，未运行 Dart 测试；该轮失败记录保留。正常权限下的独立第二轮才取得以上通过结果。见 [正式接口记录](../windows-ctc-native-contract-20261018-02.json) 及 [本轮执行收条](../../target/geek-ctc-release-preparation-20261018-02/native-attempt-02/native-contract-execution-01.json)。接口使用已保存识别原件和明确的回环服务，不代表新识别、真实外部服务、可见 EXE 或完整界面通过。

Android APK：130,149,739 字节，SHA256 `4f4a89211b7b41a76c9277d715c51ea3ae7036be15ca66228881ce27c357b748`。18 个原生库的 ABI、ELF/ZIP 16KiB 对齐及存储方式、四个 ORT 官方原字节、两 ABI 的实际 JNI 导出、两份 ORT 通知、默认库名及 API3 来源均独立核对，见 [Android 静态记录](../android-ctc-candidate-static-20261018-02.json)。APK 仍用原开发证书 `90672631504565476d74bae8f51b0a2d791a8aedefa7b71c80c8e0653dfe212c`，发行身份未确认。此前 `474e924a` APK 的 ORT 字节检查失败仍保持失败，不作为可选测试包。

896 个固定源码输入及 1795 个已有文件在构建、静态检查与归档中保全。源码回归分别见 [Rust 650 项及严格检查](../native-text-streaming-upgrade-20261018-01.json)、[客户端 136 项及分析](../android-ctc-client-20261018-01.json)、[Android 编译与适配检查](../android-ctc-jni-adapter-20261018-01.json)。这些记录各有自己的输入范围和环境跳过，不能合并成完整 App 通过。

使用前按 [首次制课说明](../../GEEK_QUICKSTART.md) 自配工具、模型与已有兼容服务。Android 的 Whisper GGML、Windows 的 Whisper PT、英文对齐模型分别使用各自入口，不能相互替代；Android OMP 格式对齐模型的真实运行尚待验证。首次真实 API、至少五段人工试听及设备操作按 [人工验收单](../MANUAL_GEEK_ACCEPTANCE.md) 执行。

仍待完成：原任务真实模型续推、TXT 实际对齐与播放、两端完整默认界面操作、真实兼容服务、设备性能、最新 APK 安装及 Windows 可见启动。媒体库的专属通知与对应源码取得材料仍有缺口，本候选未取得公开分发准备完成的结论。旧包和失败记录保留用于追溯。

总进度仍为 **41/60＝68.3%**，以 [固定检查点](../../PROGRESS.md) 为准。
