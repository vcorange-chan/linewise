# TXT V2：真实模型和Windows GUI自动验收已完成

当前自动补检与a7d2c85f正常两端包均已完成；用户已授权公开geek-preview-20261024-a7d2c85f预发布，四文件服务器SHA-256已核，旧版和master不变。下一任务只读同目录HANDOFF-TXT-V2-LISTEN.md；人工试听最后，不重做推理/SDK/全仓回归。下文旧批次状态按其固定源码保留。

2026-10-24累计64/65，人工试听按用户要求最后，不得代签。接手者只读本卡及被分配模块，不通读全项目。

- 工作树 D:/Projects/Linewise-integration-20261020，分支codex/native-integration-20261020，master未动。GUI固定源码41cef0874ecd2645ce7e097251d8e9579b5f35ff，模型固定698fb752；后续文档/开发工具增量按git日志核。
- 只读validation/natural-txt-v2-runtime-20261024-01.json和validation/natural-txt-v2-gui-runtime-20261024-01.json。真实模型已完成，禁止重复推理。
- 25秒、316字符；59CTC词、780Silero帧；5原句→4单元、1合并粗块。完整阅读稿保留，词时间未核定，不提供逐词高亮/精确声音清洗。
- 原模型私例 D:/Projects/Linewise-ctc-boundary-20261024/target/natural-txt-v2-20261024-01，其私有ORT移到.absent-after-first以验重放不重推，不能当首次推理环境。
- GUI私例target/natural-txt-ui-native-20261024-05，两PID18892/25232实际退出0。四单元播放、EOF/shared/native pause、第2句模式往返和冷重开通过。全文/业务基础表计数/模型原件不变，无新模型/云请求。
- workspace行为复用target/integrated-v2-rust-20261024-03（仅3过期schema夹具失败）+04（修后49/49、workspace/all-targets Clippy0），不重跑全套。全仓fmt历史差异保留，本批受影响Rust单独格式0。
- Flutter106案例及11文件strict0；导航修复新增6案例，同文件14项通过。两入口稳定key保住异步context，真实离页的迟到回执仍不能拉回用户。
- GUI case01/02/03导航失败及04旧time-pos字符串恒等工具误判保留。现工具450ms窗观察暂停/EOF/句范围，原始时钟仅诊断，无新精度门槛。
- 本轮自动工作已完成：Android H264管理两进程验收及原78普通main恢复；b61994be正常Windows ZIP/setup与双ABI Android APK已构建验包。只读validation/native-v2-client-packages-b61994be-20261024-01.json与validation/course-removal-android-native-20261024-01.json。产物在target/geek-release，未安装/发布，勿从可变build目录交付。原MPEG4合成样本解码失败保留，不称所有编码可用。
- 接下来仅在用户方便时安排自然TXT人工试听；#33未完成，句级可用不冒充逐词已验。无新模块任务不得重做推理/构建，不合master、不发布、不操作正式用户库。包源码固定b61994be；随后仅文档/收条收尾，不需因此重编。

同类短样本单模型串行、监测内存、不并行重构建，低内存直接实测；周剩余低于20%停止并交接。
## 当前补检覆盖（2026-10-24）

- 09009aea共用播放错误分类修复，57关联检查和Android同MPEG4严格实机已过；Windows修后四单元/模式往返/冷重开两进程12720与27976实际0。真实模型不重跑。见本目录上级native-playback-failure-classification、android-playback-failure-classification与natural-txt-native-failure-regression三份20261024-01.json。
- 暂停试听入口已真实开闭actual0/PID18544，原件及基础表不变。完整开发runtime已冻结在C:/Users/1/Documents/OMP/working/windows-offline-20261022/listening-runtime-09009aea，避免被正常main构建覆盖。
- 人工私例target/natural-txt-listen-20261024-02仍未打开，最后由用户操作；C:/Users/1/Documents/OMP/working/windows-offline-20261022/open-natural-txt-listening-20261024.ps1为显式交互入口，不自动播放或记通过。不要启动人类试听。
- 旧MPEG4失败记录和旧包保留，当前问题已定位为可恢复vd日志误报；单视频流损坏但音频继续播放的情况，本守门器不据此推断整文件失败。
- 正常两端候选a7d2c85f已更新并实际验包，见validation/native-v2-client-packages-a7d2c85f-20261024-01.json；本轮没有新增模型、云服务或全Rust回归。唯一下一任务是同目录LISTEN小卡。
