# 2026-10-24 当前增量状态

- **2026-10-24 本期六阶段收口：65/65（100%，仅指用户确认的本期范围）。** 用户已逐项试听自然TXT四单元并确认首尾完整、不串句、不自行重播，最后合并两原句的粗块整段正常；窗口正常收尾、原件和基础表不变。用户随后明确“本期以句级收口，逐词留后续”，登记ADR-CODEX-14，关闭#33本期句级部分；精确词时间/逐词高亮未通过、仍关闭且留后续，不作无证100%能力承诺。a7d2c85f已在GitHub预发布，包代码及摘要不变，不重建、不覆盖安装；master仍f236f34f。实际验收限已测素材/设备与后端；Android开发证书、正常新包未覆盖正式资料、历史工具失败及依赖源码对应限制继续公开。见validation/natural-txt-human-listening-20261024-01.json和validation/geek-six-phase-completion-audit-20261024-01.json。

- **2026-10-24 用户授权的新候选已公开到GitHub预发布，仍64/65。** 发布geek-preview-20261024-a7d2c85f，固定构建源码a7d2c85f；Windows安装包/便携ZIP、Android APK及SHA256SUMS四文件均已上传，GitHub服务器SHA-256与本地已验包摘要一致。说明明确自然TXT人工试听待完成、逐词时间未核定，不以发布冒充验收通过。旧78c4d861预发布保留，master仍f236f34f，未合并或执行安装。见validation/github-prerelease-a7d2c85f-20261024-01.json及validation/releases/geek-preview-20261024-a7d2c85f.md；下载：https://github.com/vcorange-chan/linewise/releases/tag/geek-preview-20261024-a7d2c85f 。

- **2026-10-24 a7d2c85f正常两端候选已更新，自动工作收口，仍64/65（98.5%）。** 固定源码含09009aea播放错误分类修复及已通过的两端实际回归。Windows标准ZIP/setup构建210秒，实际68文件、15原生清单组件及FFI/AOT检查通过，FFI仍b8e、GPU worker仍e820、无用户Python依赖；Android标准双ABI APK增量64秒，签名/16KiB门通过，实际原生组件与b619逐字节不变，两ABI正常AOT均已更新。正常包没有安装或发布，master f236f34f及b619旧包不变，平板已恢复原78普通Main。无新增模型或供应商请求，最后人工试听私例仍未打开；句级/粗块试听留到用户方便时，未核定的词时间保持关闭，不冒充逐词通过。见validation/native-v2-client-packages-a7d2c85f-20261024-01.json；下一任务仅validation/tasks/HANDOFF-TXT-V2-LISTEN.md，不重跑模型/SDK/全量回归。

- **2026-10-24 播放误报修复及两端自动补检通过，仍64/65。** 固定09009aea：恢复性硬解日志仅作诊断，真实整文件退出仍失败，57项关联及真实缺失/损坏文件控制通过；Windows普通/扩展路径同源已归一。Android同MPEG4两条原生错误保留、软件回退后实际画面/声音时钟正常、onError为0、退出0，已保数据恢复原78普通Main。Windows四单元播放/EOF/第2句模式往返与冷重开两进程均0，暂停试听入口正常WM_CLOSE和完整native/workspace收尾0；全文/模型原件/基础表未变，无新增推理。旧隐藏窗口监督失败保留。正常两端候选将从本次收条提交后的固定源码更新，不改master或发布；自然TXT人工试听最后，词时间未核定。见validation/native-playback-failure-classification-20261024-01.json、validation/android-playback-failure-classification-20261024-01.json、validation/natural-txt-native-failure-regression-20261024-01.json及validation/natural-txt-listening-opening-close-20261024-01.json。

- **2026-10-24 本轮自动验收及b61994be正常两端候选已完成，仍64/65。** Windows ZIP/setup与Android双ABI APK标准构建、实际文件/组件摘要、正常主入口及签名/16KiB检查通过；Windows FFI同已通过自然TXT GUI的b8e、GPU worker未重编、不依赖用户Python。Android私例H264两进程实际退出0，课程/学习删除、不再共用raw/clean/视频副本消失、原文件和另一课保留、冷重开不复活，随后已保数据恢复原78普通main。原MPEG4合成样本两条解码错保留，H264对照通过不代表全部编码支持。新正常候选未安装/发布，master不变；剩余自然TXT人工试听按用户要求最后，词时间未核定。见validation/native-v2-client-packages-b61994be-20261024-01.json与validation/course-removal-android-native-20261024-01.json。

- **2026-10-24 自然TXT句级完整链自动验收通过，累计64/65=98.5%。** 真实CTC/Silero已保存的316字课堂稿，在实际Windows Shell/FFI/MediaKit中打开全文与四个播放单元（5原句、1合并粗块）；每个单元时钟推进、原生EOF及共享/原生暂停一致，第2句连续→暂停→逐句→直接播放无需换句，冷重开全文/覆盖不变。两个OS进程均实际退出0，SQLite完整性/业务基础计数/原始模型产物不变，无新增推理。关闭#21；#33的自然TXT人工试听仍按用户要求放最后，逐词时间未核定，不冒充逐词高亮通过。课程列表异步导航已修复，两入口稳定key和14项相关回归通过；旧工具时钟字符串相等误判及前轮失败保留。新正常两端包及Android管理实测仍在进行，不改已发布master。见validation/natural-txt-v2-gui-runtime-20261024-01.json与validation/course-library-context-navigation-20261024-01.json。
以下保留此前候选/验收历史，旧候选不能代替当前源码。

# 独立原生版当前状态（2026-10-23）

> 最新正常Windows候选为 **0e998200**：标准入口构建ZIP/setup成功，新DLL f354与真实GPU关闭重开版本字节一致，e820 worker显式复用；实际ZIP内原生清单逐件匹配，AOT与开发测试入口不同，无私有设置/库/日志文件。未安装/发布，不改63/65，见[本轮包收条](../windows-native-package-0e998200-20261023-01.json)。

> 2026-10-23此前候选：**7acaac6f** Windows ZIP/setup已构建，含ADR13词时间/翻译/接缝/音轨回退与部分完成提示；实际包内DLL对健康资料复制件读写/连接重开及integrity通过，原件不变。未安装/发布，未新验原任务整课/GUI试听；后补#20恢复验收见下文。见[最新包收条](../windows-course-continuity-package-20261023-02.json)。

> 2026-10-23前一候选：**5a0354a7**已构建Windows ZIP/setup，含跨服务商词时间降级、逐句翻译失败保原版及SQLite3.51.3；包内实际DLL对健康资料复制件的读写/连接重开及integrity检查通过，原件不变。未安装/发布，未新验整课/GUI试听，不增加检查点。见[本轮包收条](../windows-course-continuity-package-20261023-01.json)。

累计能力验收 **63/65 = 96.9%**。此前关闭#19/#20/#62；本轮GPU中真实关窗、保存收尾与冷重开补齐并关闭 **#63**。当前发布云基线仍为 **59/65**，本轮未安装/发布。历史人工试听5/5不增加。

| 阶段 | 已验收 | 比例 |
| --- | ---: | ---: |
| 1 契约与平台风险 | 11/11 | 100% |
| 2 真实制课链 | 11/12 | 91.7% |
| 3 媒体与播放 | 9/10 | 90% |
| 4 Windows 学习闭环 | 11/11 | 100% |
| 5 Android 产品化 | 11/11 | 100% |
| 6 稳定与发布 | 10/10 | 100% |

继承基线：主仓库 f236f34f 的 `validation/releases/remaining-current.md` 为59/65（文件SHA在正式收条）；不改主目录文件，不用本轮结果重写历史签收。

新增证据：[新建GUI正式收条](../windows-gpu-offline-gui-import-20261022-01.json)。包内实际DLL0e27205e；开发工具6d6223d。空schema20私库，真实设置本地路由/GPU确认/模型流导入/保存，普通媒体确认→真实GPU识别→三句原文原声/无翻译→第2句实际播放/暂停/模式往返→正常退出；第二个OS进程保留同课、媒体、三个ASR产物，无新导入/推理。两个进程均退出0。

文件选择器注入真实文件流，未新验系统对话框；只验20.16秒、当前GPU，未人工试听/视频/长任务；零云请求根据无配置和本地路径，不称网络抓包。固定候选包和正式资料均未改变。

## 本轮新增验收

- [x] #20：真实GPU30秒chunk取消保留完整前缀，Cancelled冷重开终态；另组实际中断后Interrupted→同UUID只续后缀[1,2]。旧块及收条不变，原生均退出。见[真实恢复收条](../windows-gpu-cancel-recovery-20261023-01.json)。不代签整课听感或长任务。

- [x] #62：真实4小时不重复自然课堂组合480块/完整课程、旧课播放并行、另一素材取消保6块及0/5/15/30秒无worker。工作集合计峰值约891MiB，私有提交峰值约1.87GiB；400MB仍优化目标。取消工具原空锁哈希失败保持，独立业务/资源核验通过，见[收条](../windows-gpu-four-hour-and-cancel-20261023-01.json)。

- [x] #63：真实GPU识别/旧课播放/待保存位置并行时直接WM_CLOSE，正常退出0约1.28秒；冷重开另一PID退出0，无新ASR，11完整块及收条不变，原UUID保存请求可完成。原观察器旧阶段信号失败保留，独立业务/OS核验0；不归因所有历史卡死。见[关闭重开收条](../windows-gpu-close-reopen-20261023-01.json)。

## TXT源码进展（未改变验收数）

**2026-10-24 已确认句子的共享成品生成命令通过，仍63/65。** queue_create_alignment_course复用core plan/App构造/SQLite原子发布；只读永久收条先于现文件与确认检查，首次按原Completed结果读取真实阅读稿，核报告/原PCM，再生成独立课程。原稿/任务/原件不改，无文字服务/推理；受控内部低词夹具经显式测试确认可生成、按句播放投影自然停，删外部源/模型/PCM后冷重放仍同收条且0新增执行。App4/SQLite新增lookup1/Bootstrap9共14项与四包严格检查通过，无首败。GUI生成入口在接，无真人/实际MediaKit/新模型/包/安装；真实删除仍待实现。见validation/confirmed-course-publication-20261024-01.json。

**2026-10-23 已确认句子的派生课程基础通过32项，仍63/65。** Core9项负责当前确认/独立派生身份/明确节选覆盖；App4项保原文原范围、清空未核定词戳且无翻译清洗；SQLite19项验证课程/句子/分析/音轨与现有永久收条同事务、所选最新确认CAS、冷重放/TTL/跨操作/学过数据不覆写和注入回滚。三包all-target strict最终0，core旧测试样式首败与App文字投影测试预期首败保留。无新schema/队列/模型/API/包/真人；尚未接共享发布命令和GUI采用。用户句子优先、弱首尾结合邻词及声音停顿，已另记评估顶部；不固定扩200ms、不修改原词戳。见validation/confirmed-sentence-course-foundation-20261023-01.json。

**2026-10-23 候选原声试听与人工确认记录接通，仍63/65。** 临时多句会话复用Rust播放状态机与既有MediaKitDevice；只开会话时核原PCM，换句不重哈希。原课原生暂停屏障、代次隔离、EOF暂停、后台/主播放/关闭排空均有受控回归；不写试听书签。用户明确勾已试听后可接受合格候选，拒绝可未试听；确认outbox固定UUID/时间，重开可查且原阅读稿/原件不变，词级verified仍false。本批99唯一案例（App6、Bootstrap41、Flutter52）及三包/7Dart文件严格检查通过；首轮旧JSON预期2败与6条Dart lint保留。无新模型/API/新包/真人试听，确认后派生课程尚未实现，#21/#33仍开放。见validation/sentence-timing-audition-confirmation-20261023-01.json。

当前源码新增schema21确认记录基础，core8/SQLite54已验，App/试听/GUI上层仍在接线；不是新包/真人确认。旧候选及既有运行证据仍是其原schema20，不据此改写历史。见[基础收条](../sentence-timing-confirmation-storage-20261023-01.json)。

显式Windows英文TXT本地入口已接通，复用同一队列、原件和原生CTC；GUI可选“本地英文划句，不翻译”，默认文字服务路线保留。135定向案例与严格检查通过；无API配置的实际headless可保存完整阅读稿，删除原文后冷重开沿同UUID复用，无新模型/安装包/人工签收。见[本批收条](../offline-english-txt-entry-20261023-01.json)。自然对齐与真实词级播放仍按下面两项单独验收。

只读对齐候选已接GUI和共用JSON查询，86案例/严格检查通过；新本地TXT会保留完整报告，旧请求不变。本条为此前只读批次；候选试听与确认上层受控验证见本节最新记录，显式派生课程仍未接，未打包，不增加验收数。见[候选查看收条](../sentence-timing-review-query-20261023-01.json)。

## 剩余两项
- [ ] #21：自然TXT真实CTC完整对齐、原文与可靠时间持久化；现阅读稿/无据不造时间已通过。用户已允许句级候选试听，当前表示稍后试听，尚无确认；未改逐词门槛。
- [ ] #33：使用真实TXT对齐成品验证逐词/逐句播放。句级可用不能冒充词级通过。

CTC前文对照表明分数随上下文变化，Anyways0.222→0.796而同后缀其他词有降分；整段严格对齐仍失败。[句级评估](../tasks/offline-ctc-sentence-evaluation-20261022.md)仅提出候选证据/人工句界确认/禁用低词高亮，不是新验收通过。

后续只需先读本页及[GPU交接](../tasks/windows-offline-next-handoff.md)。最新固定生产候选为0e998200，历史0e27205e保留其原GUI验收来源；交付取对应ZIP/setup，不能把后来开发target覆盖的build/Release直接当成产品目录。
