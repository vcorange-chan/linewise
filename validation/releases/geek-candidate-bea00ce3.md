# bea00ce3 候选构建

固定源码 `bea00ce3174707baea0dab34f878fdc24237c348`，包含后端会话受理/关闭隔离、关闭失败传播及 Windows 系统关窗等待客户端保存与原生退出。852 个跟踪源码文件构建前后及静态检查前后字节相同；与主目录全量回归源码的换行差异在准备收条单列，不声称所有目录物理字节相同。

| 平台 | 当前状态 | 文件 |
|---|---|---|
| Windows x64 | 构建及独立静态通过；新实际接口、默认加载和可见GUI待验 | [ZIP](../../target/session-exit-release-source-01/target/geek-release/OMP-geek-windows-x64-bea00ce3.zip) |
| Android arm64 + x86_64 | 同源打包已准备，尚未启动或安装 | 待构建 |

Windows ZIP：37,631,714 字节，SHA256 `a89ea3bb7d8ccb3edb5d4a70b012b4ee6b321f172474eba6f822c4666ff6ef5b`。清单 SHA256 `15b6ffe1288fd3e90b26ddcd477522d68e5d70a572a17993c4f00c78165672a2`。

实际ZIP内 DLL：10,285,568 字节，SHA256 `41654f13ec96671e6922e1ef664fa5ece7d9b7b884c660604b8c55e4a5be80dc`，与旧55包不同。25个ZIP成员、23项本轮构建清单、10项核心文件、12个x64 PE/无Debug CRT均通过独立核验，清单文件与实际新Release逐字节相同；默认库名及源身份核对通过。这些是静态检查，不是可见程序启动、音频或模型实测。

源码回归：[Rust全量599 passed/20 ignored与严格Clippy](../session-close-full-rust-20261018-01.json)、[客户端129 passed/27环境跳过、19项关闭控制及完整分析](../windows-ui-close-20261018-01.json)。打包实际使用SkipChecks=true；独立回归不抹去环境跳过。新二进制接口须另验，不沿用旧55的24+1结果。

证据：[准备收条](../session-exit-release-preparation-20261018-01.json)、[本轮Windows静态核验](../windows-session-exit-candidate-static-20261018-01.json)。构建原始日志、真实exit与852输入表在 `target/session-exit-release-preparation-20261018-01/`；旧准备状态保留为当时事实。

仍待：新包实际接口及生产默认launch、真实模型普通关闭/原UUID恢复、两端完整流程、实际兼容API、五段人工试听、设备性能、最终安装和可见启动。Android安全提示由用户本人选择；不清数据、不代选。现有开发证书不等于正式发行身份，媒体源码与通知材料仍有缺口。运行中的四小时旧程序不含本轮关闭修复，其结果仅用于该次长课稳定性，不移记到新候选。

总进度仍 **41/60=68.3%**，以 `PROGRESS.md` 固定检查点为准。
