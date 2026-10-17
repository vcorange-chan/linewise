# 极客版自用候选：14e011d5

2026-10-18，两端从同一固定生产源构建。当前总进度仍为 **41/60=68.3%**；候选构建和原生专项不代替完整用户验收。安装及工具配置见 [首次制课指南](../../GEEK_QUICKSTART.md)，醒后手动项目见 [人工验收清单](../MANUAL_GEEK_ACCEPTANCE.md)。

| 平台 | 候选文件 | 大小 | SHA256 |
| --- | --- | ---: | --- |
| Windows x64 | [ZIP](../../target/geek-release-source-01/target/geek-release/OMP-geek-windows-x64-14e011d5.zip) | 37,681,491 B | `ddc23235dc13abd22d002985914b2dc9f89a8adeec871c7b15431626793a387c` |
| Android arm64/x86_64 | [APK](../../target/geek-release-source-01/target/geek-release/OMP-geek-android-14e011d5.apk) | 88,383,369 B | `8941220b3a0fdab6f6b7e621def8ffd49d0f6bd71358c8fa8e716c3e3751eecd` |

产物在本机工作区的 `target` 中，不在 Git；请按上述文件名和哈希区分候选，旧 d724/ecd5 包及失败记录保留。

本版含不可靠词列表按句降级、空正文/空词/原始零宽 Whisper 标记过滤、Android 进程级引擎保留及 CTC 模型文件文案修正。完整原始响应保留，所有原始句段仍按精确 chunk 帧界校验，不通过修改原件或钳位来放行错误时间。

## 本候选已验证

- 两次独立单端构建成功，各有完整 manifest；719 项受版本控制文件在构建前后字节不变。Windows 使用短路径，Android 使用原盘路径，不把旧 Both 失败记为成功。
- Windows 解包 27 文件与包内字节相符，10 项核心文件和 25 项安装清单守门通过。实际新 DLL/同 Rust 源 headless 的 8 项测试全部通过，6 组独立数据库和原件哈希核对通过。
- Android 双 ABI、16 KiB、JNI 固定源码身份、许可文本和签名校验通过。Whisper JNI 二进制沿用已校验版本，未因本次 Rust/界面改动重建。
- 生产源另轮完整回归为 Rust 590 passed/20 ignored、严格 Clippy、Flutter 100 passed/8 个环境 skips、全项目 analyze 通过。打包命令明确使用 `-SkipChecks` 复用这轮检查；没有把打包脚本描述为重新执行了全套回归。

## 当前保留的验收边界

14e Android APK **尚未安装**。实体设备上的 ecd5 Release 已通过界面真正重建、后台继续、服务自动退出及新文件选择；该设备正在跑四小时素材，先不为升级中断它。此轮实机证据不能冒充 14e 新包已经运行。

Windows 默认 GUI/文件选择器全流程、干净机启动、真实外部语义服务和五段人工试听仍待验。静态依赖核对已确认本 ZIP 未带所需的 VC v14 x64 运行库，安装前置及微软官方入口已补入首次制课指南；不是干净机已通过。

进一步盘点发现随包 `zlib.dll` 导入 `ucrtbased.dll` 与 `vcruntime140d.dll`，属于调试运行库依赖，不能认为普通 Release VC 运行库会补齐。正在追溯来源和实际加载关系、修正打包及守门；本候选保留用于问题复现，不作为最终干净机交付。不复制开发机调试 DLL 来掩盖缺口。

完整处理接口的多入口对照还在补充，8 项原生专项不据此宣称完整业务通过。两端四小时真实推理正在运行，未预先宣告完成或长期内存稳定。

Android 是 Release 优化、不可调试构建，仍用开发证书签名，发行证书身份尚未确认；mpv/FFmpeg 许可交付也未收口。当前为自用候选，正式交付检查点保持未勾选。

## 证据

- [构建、源码与两端 manifest 摘要](geek-candidate-14e011d5-build.json)
- [最新 Windows 8 项原生专项](../windows-entry-expanded-14e011d5-20261018-01.json)
- [完整回归](../current-regression-20261018-05.json)
- [已安装 ecd5 的实际生命周期](../../crates/linewise-media/android/validation/android-release-lifecycle-20261018-02.json)
