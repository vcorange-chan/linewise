# 35a8c1b5 自用测试候选

固定源码 `35a8c1b520c925e8b8e00c1d04c7904d714f3b1e`。在前一候选基础上补齐随包媒体通知及两端共用打包检查。本候选不包含随后正在 main 验证的设置读取竞态、暂停失败恢复和取消动作投影修复。

| 平台 | 文件 | 已验证范围 |
|---|---|---|
| Windows x64 | [完整 ZIP](../../target/geek-notices-source-01/target/geek-release/OMP-geek-windows-x64-35a8c1b5.zip) | 构建、独立静态、24 项实际接口及 1 项生产默认加载；可见界面尚待验 |
| Android arm64 + x86_64 | [APK](../../target/geek-notices-source-01/target/geek-release/OMP-geek-android-35a8c1b5.apk) | 构建、独立静态和通知核对；本候选尚未安装 |

Windows ZIP 37,852,461 字节，SHA256 `84ed3bf4e7aa987860daf9f7287ea179203fed9df26b665b44a73ec2f10604bf`；同源 headless 9,998,848 字节，SHA256 `9d788bc9707be313992a8ac49837109271b2a7b993a3c761599e1229883c7993`。实际接口与默认加载均零失败、零跳过；22 个新数据库及自有旧库副本的正常升级检查通过，原库不打开、不修改。接口使用已保存原件和明确的回环服务，不代表新模型或真实外部服务验收。

Android APK 130,258,072 字节，SHA256 `1fa194323e61645e8a1518fe9b12064ba835153c7f15b6c89521c0c3659492bd`。18 个原生库、双 ABI、ELF/ZIP 16KiB、官方 ORT 原字节、JNI 导出、默认加载来源与 26 文件媒体通知已核对；开发签名不变。手机授权已由用户处理，但旧候选安装记录不能移记本候选。

证据：[Windows 静态](../windows-notices-candidate-static-20261018-01.json)、[Windows 实际接口](../windows-notices-native-contract-20261018-01.json)、[Android 静态](../android-notices-candidate-static-20261018-01.json)。929 个固定源码输入与 2802 个已有文件保全。媒体完整对应源码材料仍有 8 项缺口；未作公开分发准备完成声明。

按[首次使用说明](../../GEEK_QUICKSTART.md)自配工具、模型及兼容服务，按[人工清单](../MANUAL_GEEK_ACCEPTANCE.md)执行短素材流程、重启恢复和至少五段试听。真实 CTC 模型链、两端完整界面、设备性能及新 APK 安装仍待验；当前总进度 **41/60＝68.3%**。
