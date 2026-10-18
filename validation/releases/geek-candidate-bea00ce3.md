# bea00ce3 候选构建

固定源码 `bea00ce3174707baea0dab34f878fdc24237c348`，包含后端会话受理/关闭隔离、关闭失败传播及 Windows 系统关窗等待客户端保存与原生退出。852 个跟踪源码文件构建前后及静态检查前后字节相同；与主目录全量回归源码的换行差异在准备收条单列，不声称所有目录物理字节相同。

| 平台 | 当前状态 | 文件 |
|---|---|---|
| Windows x64 | 构建、静态、实际接口及生产默认加载通过；可见GUI待验 | [ZIP](../../target/session-exit-release-source-01/target/geek-release/OMP-geek-windows-x64-bea00ce3.zip) |
| Android arm64 + x86_64 | 同源APK构建与独立静态通过；尚未安装 | [APK](../../target/session-exit-release-source-01/target/geek-release/OMP-geek-android-bea00ce3.apk) |

Windows ZIP：37,631,714 字节，SHA256 `a89ea3bb7d8ccb3edb5d4a70b012b4ee6b321f172474eba6f822c4666ff6ef5b`。清单 SHA256 `15b6ffe1288fd3e90b26ddcd477522d68e5d70a572a17993c4f00c78165672a2`。

Android APK：88,448,905字节，SHA256 `ab716710a984cdf4794dd8bd9c7e827664d0943008398a03a423c91393592d74`；清单SHA256 `c8bcab7fd69207b9de2995f257a81f104f882cfb987b833b217045c05326f40d`。原构建86123真实exit0，852源与Windows产物前后不变；独立双ABI FFI/whisper四库ELF/ZIP16KiB、JNI六源metadata、AOT无kernel、默认库名与API3源码绑定检查通过，manifest的debuggable/testOnly有效false。公开签名验证仍为原开发证书 `90672631504565476d74bae8f51b0a2d791a8aedefa7b71c80c8e0653dfe212c`，发行身份未确认。实际Gradle单worker/2GB进程argv已采集并关联，不是手机内存测量。见[Android静态核验](../android-session-exit-candidate-static-20261018-01.json)，未安装/启动设备。

实际ZIP内 DLL：10,285,568 字节，SHA256 `41654f13ec96671e6922e1ef664fa5ece7d9b7b884c660604b8c55e4a5be80dc`，与旧55包不同。25个ZIP成员、23项本轮构建清单、10项核心文件、12个x64 PE/无Debug CRT均通过独立核验，清单文件与实际新Release逐字节相同；默认库名及源身份核对通过。这些是静态检查，不是可见程序启动、音频或模型实测。

实际新二进制接口：新ZIP DLL配同源构建headless（9,662,976B，SHA `6b4c8b6f41a357a98a18dca1ff6a7d125129dc218c830633857e27f7015f8911`），9文件24 passed/0 skip，另生产默认launch 1 passed/0 skip，两命令实际exit0。源码852/二进制/保存的输入与工具均保持相同。原核验包装器整体exit1保留：两个主库SHA不变，RO连接自身产生空WAL/32KiB SHM，严格sidecar比较误判；独立02只复制22个测试库、显式关闭副本连接，重现现象且全部完整性/计数一致，原库及sidecar复核前后不变。详见[实际接口与独立副本复核](../windows-session-exit-native-contract-20261018-01.json)，不将原wrapper写成0，也没有重跑SDK。

源码回归：[Rust全量599 passed/20 ignored与严格Clippy](../session-close-full-rust-20261018-01.json)、[客户端129 passed/27环境跳过、19项关闭控制及完整分析](../windows-ui-close-20261018-01.json)。打包实际使用SkipChecks=true；独立回归不抹去环境跳过。接口输入使用已保存真实ASR原件，语义为明确回环夹具，本轮不启动模型或真实服务；默认launch只提供实际ZIP库目录，非可见EXE/WM_CLOSE或干净机通过。

证据：[准备收条](../session-exit-release-preparation-20261018-01.json)、[本轮Windows静态核验](../windows-session-exit-candidate-static-20261018-01.json)。构建原始日志、真实exit与852输入表在 `target/session-exit-release-preparation-20261018-01/`；旧准备状态保留为当时事实。

真实识别普通关闭/同UUID恢复的驱动已绑定本新headless，8离线控制及语法检查通过，见[准备02](../windows-shutdown-asr-recovery-preparation-20261018-02.json)。旧55准备记录保留，本次真实关闭恢复执行数仍0，等待四小时原任务和模型真实退出，不并行启动第二模型。

最新[媒体诊断Profile APK](../../target/session-exit-media-profile-preparation-20261018-01/app-profile.apk)已从同一bea源构建并独立静态通过：52,061,109B，SHA256 `e1691660b70143a3cc04db4b1d4bbc6465551ba94c66e02452426ad2d0aa091d`；852源/显式entry与define、实际8个arm64库ELF和ZIP16KiB、AOT无kernel、原开发证书及旧产物/props保全，见[独立收条](../android-session-exit-media-profile-build-20261018-01.json)。Profile为可调试的显式诊断入口，非默认Release、未部署，不计播放/模型/内存/生命周期通过。旧6eProfile后台依赖不同，不移记其结果。本人按[待执行验收单](user-acceptance-checklist.md)记录默认包及动作；本单不代表已通过。

仍待：真实模型普通关闭/原UUID恢复、两端完整流程、实际兼容API、五段人工试听、设备性能、最终安装和可见启动。Android安全提示由用户本人选择；不清数据、不代选。现有开发证书不等于正式发行身份，媒体源码与通知材料仍有缺口。运行中的四小时旧程序不含本轮关闭修复，其结果仅用于该次长课稳定性，不移记到新候选。

总进度仍 **41/60=68.3%**，以 `PROGRESS.md` 固定检查点为准。
