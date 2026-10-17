# 极客版 Windows 自用候选：0c1f0b3f

2026-10-18，新 Windows 候选已构建并通过 14 项实际原生测试。总进度仍为 **41/60=68.3%**；完整 GUI、干净机及用户试听仍待验，不算最终发布包。

后续源码已升级 API 3（业务事件流及完整 Material 查询），本候选仍为升级前固定版本。其当轮结果保留；不要手动混入新 Dart/DLL，也不代表新增功能已在此包运行。API 3 安装包另构建验收。

| 平台 | 文件 | 大小 | SHA256 |
| --- | --- | ---: | --- |
| Windows x64 | [ZIP](../../target/geek-release-source-01/target/geek-release/OMP-geek-windows-x64-0c1f0b3f.zip) | 37,603,317 B | `a270962fba50dc76abbe06f34e17f7409469f667cd922c7af99d18dc4c426c87` |

ZIP 位于本机 `target`，不入 Git。固定构建源 `0c1f0b3f09ecb7a16108e3e0bc05da6ab275c47b`，默认入口 `lib/main.dart`；733 项受控文件构建前后不变。Windows 使用短盘符，打包命令明确复用另轮完整回归而非重新运行全部检查。此轮未构建/安装 Android，实体设备仍为 ecd5bc5，14e Android APK 另存。

本版修复 ANGLE 已知辅助库携带 Debug CRT 的打包问题：仅 non-Debug 排除精确来源及 SHA 的 `zlib.dll`，未知输入/旧输出拒绝且保留，Debug 保留，厂商缓存不变。新包 26 文件、12 个 PE 的普通与延迟导入检查通过，没有 Debug CRT 依赖；旧 14e 失败包及记录保留。

实际新 ZIP 的 DLL 与相同 Rust 源 headless 共 **14 passed/0 skipped/0 failed**；独立数据库、响应原件、业务投影及完整 Assets/物理 WAV 身份核对通过。三个音频入口的本轮对照包含真实环境/平台拒绝，不表示新模型推理成功；语义服务使用受控本机协议回复，不表示外部模型质量。旧离屏图形测试所用五个库与新包字节一致，没有重复图形测试，不外推完整播放器或视频纹理共享。

运行前须安装匹配 x64、版本不低于构建工具链的 VC v14 运行库，见 [首次制课指南](../../GEEK_QUICKSTART.md)。开发机已有运行库不能证明干净机可用；此轮未下载安装运行库。真实 API、至少五段试听及默认文件选择器流程留待用户醒后，见 [人工验收清单](../MANUAL_GEEK_ACCEPTANCE.md)。媒体许可交付与 Android 发行证书身份分别待收口。

证据：[构建与产物身份](geek-candidate-0c1f0b3f-build.json)、[14 项原生验证](../windows-native-contract-0c1f0b3f-20261018-01.json)、[CMake 与离屏图形边界](../windows-angle-auxiliary-20261018-01.json)、[完整 Rust 回归](../current-regression-20261018-05.json)、[最新默认 Flutter 回归](../current-client-regression-20261018-10.json)。
