# 六阶段进度

- **2026-10-30 +17 Windows包已上传私有GitHub Release，旧Release/19份本地旧包已清理。** v1.0.2-rc.13固定01575e48、内部1.0.2+17，安装器/ZIP/摘要三个附件的GitHub digest与字节均同本地；仓库仍PRIVATE。删除旧rc.9 Release及三个附件，当前仅rc.13；Git标签/分支/历史保留。19份核验旧安装器/ZIP/APK已删除，观测D盘释放5.18 GiB、C盘0.52 GiB，最新包、当前安装、源码/模型/课程/密钥及旧构建日志保留。另发现12份旧测试APK；自动审批以可能仍用于回归、超出已核定19项为由拒绝删除，全部保留待用户明确授权，未绕过。见[发布及清理收条](validation/release17-github-and-cleanup-20261030.json)。

- **2026-10-30 Windows +17已保资料安装，基本流程与冷重开通过。** 固定01575e48、1.0.2+17，标准构建900秒，GPU worker复用；4主要组件与ZIP一致，安装前后8份C盘配置/凭据及当前D盘库/设置摘要不变。实际客户端4课保留，0922共473单元可重开，视频画面推进、播放/暂停响应，正常关闭2321ms，冷重开仍第440句/1:39:59暂停；两次新会话无暂停确认错误。任务4、原件145、native阶段81、发布19和全部4课materials JSON在基本检查前后不变；未运行制课、ASR/API/CTC。修复可选声学几何失败、跨批播放缓存及手动范围绑定；0922首批额外语言元数据与核对局部回退造成整窗粗块的代码已修，保存原件在内存App重放140单元/首段0–14680ms。按不重跑制课要求，用户库历史20分钟粗块未自动改写。旧首次开课暂停问题根因未证实，仅补阶段/耗时日志，本次未复现；不宣称所有设备解决。旧Release及Android保留。见[交付收条](validation/windows-business-flow-patch-20261030.json)及[定向记录](validation/reviews/business-flow-audit-20261029.md)。

- **2026-10-29 完成课程与局部增强提示已修源码，38项相关Flutter检查通过。** 0924实际发布3/3、边界81/81，历史CTC计数2且总量未知；完成卡改为“课程已保存，可开始学习”，局部CTC失败仍保留，未知总量改为未记录，不再声称仍待确认或擅自归因空批。Dart分析通过，无业务/数据/API变化；本轮未构建安装包，本机仍+16。见[展示口径补充](docs/empty-tail-stage-progress.md)。

- **2026-10-29 0922最后一批已无新请求恢复，Windows+16已原位安装并冷重开。** 实际资料库5/6→6/6、439→473学习单元，952原始片段保留；108份派发/原始响应、240识别块、55原生记录逐行不变，0新ASR/API/原生推理，前438单元、旧分析和其他课程不变。仅收回接缝100ms可选余量，不改源/词证据。120项相关检查、5库严格检查、Dart与24对文档标记检查通过；09cee19标准包821秒构建，GPU worker复用；8份C盘旧资料与D盘恢复库安装前后摘要一致、4组件同包。实际GUI显示保存/音频6/6，第440句视频/原文/译文可打开，进度定位联动，逐句在约1:40:08自然暂停。首次开课曾有暂停确认提示，显式播放后清除，后续定位和范围结束正常；不代签人工听感。保留51项粗句/原版说明及1条缺译文，不为补译重发请求。旧Release与Android未动。见[安装恢复收条](validation/0922-batch-seam-windows-installed-20261029.json)。

- **2026-10-29 跨批声音余量冲突修复，0922副本无新请求恢复6/6。** 源接缝5980320ms，前批额外100ms已原子撤回，439→473单元；108份原始响应、240识别块、55原生记录逐行未变，无新识别/API/推理。前438单元与原始全文不变，局部增强失败沿用粗块和原声；发布错误报告声音衔接/保存阶段。120项相关检查、严格检查和Dart分析通过。Windows+16待固定源码构建与原位安装，实际用户库尚未恢复；见[接缝规则和证据](docs/batch-audio-seam-recovery.md)。

- **2026-10-29 空尾批进度修复97项定向检查通过，Windows+15已安装并实证旧任务显示。** 新空批对已启用的增强阶段明确无需处理；旧已完成任务去掉过时批号、标明最近一次实际处理量，保留真实失败/计数，不伪造100%。完成后旧服务快照和“下一批”提示隐藏；较早批次和已跳过同批的迟到回调不能恢复旧活动。首/中/尾空批及取消围栏回归通过，相关3库严格检查和Dart分析通过；不重跑真实课程、不改用户数据库。标准包增量构建829秒，GPU worker复用；实际C盘安装副本保资料更新，7份既有文件及4组件核对通过。旧0917进度页五增强阶段已无旧批号/服务等待/下一批提示，保存及媒体4/4保留；两课程1377条分析、63份模型原件、126派发记录及原progress_json摘要完全不变，0新增模型响应。见[规则](docs/empty-tail-stage-progress.md)、[定向检查](validation/empty-tail-progress-fix-20261029.json)及[安装验收](validation/empty-tail-progress-windows-install-20261029.json)。

- **2026-10-29 0915真实新任务完整制课与Windows+14冷重开通过。** 源码e76b13c修复“旧任务删除后半成品课程阻断同文件新导入”；110项相关检查、严格检查通过。119:58真实素材在全新D盘资料库、正常GUI以豆包文件ASR＋Claude＋DeepSeek及CTC/Silero从头制作，约20分54秒完成6/6批、893单元/893译文，832片段原文词序完整。12个新ASR响应包含1个20000003正常静音收条，静音未阻断；18原生对齐/边界收条、媒体摘要/同样本数/SQLite检查通过。标准+14正式包已原位安装，7份旧资料字节未变，四组件同包；冷重开893单元及视频播放/暂停正常、45份原件不增加。保留粗句与声音增强未完成说明，不代签人工听感；Android本轮未建、旧私有Release保留。见[验收](validation/reviews/0915-full-course-20261029.md)及[收条](validation/0915-full-course-and-windows-install-20261029.json)。


- **2026-10-29 Windows静音/局部时间修复+13已安装并同步私有Release，旧包与旧编译产物已清理。** 固定1062c116、1.0.2+13，77项定向检查/3库严格Clippy/文档漂移检查通过；标准包增量续建492秒，GPU worker复用。实际C盘已安装副本原位保资料更新，8份数据库/设置/凭据安装前后全同、4组件同包；正常启动、课程列表762句保留。点击09151原任务继续后，原失败第29块及前30块原件收条均复用，240/240识别块接纳、119:58全程ASR完成；原失败raw摘要不变，文字处理仍运行，不宣称整课完成，已取消豆包任务不复活。私有v1.0.2-rc.9的Windows安装器/ZIP/摘要3附件服务器摘要一致；删除旧rc.8 Release及附件，Git标签/历史保留。本地7个旧包路径及旧主工作树4个生成目录实际释放23.13 GiB，D余约40.8 GiB，源码状态不变，当前缓存/模型/原件/课程/凭据保留，定时监控未开启。本轮Android未重建。见[交付收条](validation/windows-asr-repair-release-and-cleanup-20261029.json)。
- **2026-10-29 同课Whisper局部时间异常已修源码，双故障共77项定向检查及3库严格Clippy通过；未更新安装包。** 第29号30秒块原始Okay?为7→7秒，另一片段20→32秒；原生留failed_projection，旧Rust又因越界拒绝整块。现完整UTF8/身份/顺序合法的完成原件可保留全文，按可信PCM窗口显式降粗块、无逐词时间并保留诊断，App共享解码已接新标记。真实1647字节原件及原冻结plan离线重放为14:30–15:00一粗块，全段文字逐字相同、原件SHA不变、0推理；20块级/4共享解码等回归覆盖游标、落盘及重开。另云端首/中/尾空块6项通过，28多供应商契约通过（1无关私例未跑），24对文档标记检查通过。当前+12及用户实际任务未修改/续作；新的安装包和真实继续原任务仍待执行。见[双故障验证](validation/asr-silence-and-local-timing-recovery-20261029.json)及[共用处理边界](docs/asr-silence-and-coarse-window-recovery.md)。

- **2026-10-29 豆包正常静音终态已修源码，18项定向检查通过，尚未更新安装包。** 实际+12程序及Rust DLL与发布包一致；0915最后一块HTTP200/20000003被旧适配器误分永久失败，未进入共享空块流程。现保存头协议/原始body收条后归一为空块；旧精确审计回执可无联网恢复，body缺失明确记null，不新增Intent、不改旧审计，取消guard已转发。11传输/6恢复重试/1wrapper回归通过；用户库未修改。见[静音修复收条](validation/doubao-terminal-silence-20261029.json)。同课Whisper14:30的完成原件时间异常已定位并离线粗块重放通过，仍在补验，不与静音混称。

- **2026-10-27 +12已同步私有GitHub Release并清理旧包。** v1.0.2-rc.8对应1.0.2+12/13a30bfa；三安装包与SHA256SUMS的GitHub digest、字节及标签提交核对通过。删除rc.7/rc.3/rc.2 Release及附件，Git标签/分支/历史保留，仓库仍private。D盘101个旧包路径清理实际释放16.53 GiB、余约19.06 GiB；C盘过期测试库、静音夹具及Flutter临时目录分批实测释放4.59 GiB。2个历史摘要不匹配的旧APK及近期/活跃文件跳过。当前包、已装客户端、模型、源码、课程、凭据、构建依赖和原件保留，D盘定时监控仍停止。见[交付及清理记录](validation/release-and-disk-cleanup-20261027.json)。

- **2026-10-27 红标策略补丁+12两端已安装。** 固定13a30bfa、1.0.2+12；已验证21项相关检查及静态检查的ecbfac4分类修正进入两端正式包。Windows保资料安装D:/Apps/Linewise，6份数据库/设置/凭据安装前后全同、4组件同包；实际客户端读取原2126句课程，83条处理记录保留为普通信息、红色待审0，审查页与去学习按钮、视频27:58/第251句恢复正常。平板同签名保资料升级code12，已装APK摘要同包、首次安装时间保留，就绪与页面切换通过。不重做制课、不调用模型；旧包/Release保留。本轮新包为本地候选，未新建GitHub Release。见[安装收条](validation/review-policy-client-install-20261027.json)。

- **2026-10-27 第三课V8缓存续作完成，+11两端补丁已安装。** 17份ASR原件复用，9/9批、2126句/译文；55粗块83诊断如实保留，30分09秒仅为恢复续作耗时。修复处理音轨生成/保存策略不一致、原件文件证明重复读取、恢复批次计数及Windows 272字符外挂音轨地址；56播放定向、真实同DLL传输及分析通过。固定6f9044a、1.0.2+11两端标准包同源，Windows保资料安装/实际播放与模式切换/正常关闭/冷重开通过，平板保资料升级与可见基本导航通过。未代签本轮听感，不将缓存续作当全新识别速度。GitHub私有预发布v1.0.2-rc.7四附件服务器摘要匹配，源码及收条已同步；旧发布及B10失败证据保留，见[项目验收记录](validation/reviews/course3-v8-completion-and-long-path-20261027.md)。

- **2026-10-26 rc.3八项修正补丁已交付，两端已安装。** 固定源码f81ec577、内部1.0.2+7；144项相关定向检查、五业务包及FFI严格检查、Dart静态检查通过（另2项native/headless fixture明确未跑）。Windows标准构建18分42秒，保数据安装D:/Apps/Linewise，4主要组件同包、5份资料文件在首次启动前后安装对照全同；正常就绪、页面切换、关闭及私有Astro447单元重开/视频推进/暂停/关闭通过。Android先真实增量重建双ABI适配38秒、8静态库未重编，再构建29分18秒；SM-X520同签名install-r为code7，首次安装时间保留、读回APK同SHA、正式就绪及导入/课程页通过。四附件服务器SHA一致后发布rc.3预发布，rc.2逐项未变、源码继续PRIVATE。第三份真实实验保持取消，未重跑模型或代签本候选听感；不将本批收条扩写成所有真实服务组合通过。见[交付收条](validation/github-prerelease-v1.0.2-rc.3-20261026-01.json)及[下载说明](validation/releases/linewise-v1.0.2-rc.3.md)。

- **2026-10-26 C盘历史项目占用补查及去重迁移完成。** 上轮仅迁最新两批，仍留早期归档；原清单确认80份历史debug PDB从D临时归到C、共8.049GiB，现无构建/调试使用，逐项核路径/大小后清除并保清单。C交付目录、历史release及1.0.0发布工作区共6.398GiB/115文件已全SHA核对迁D；26份与D已有同字节安装包共用存储，实际仅新增D1.319GiB，C旧路径以目录连接兼容，所有发布/当前包保留。当前C约392.6GiB/D约16.7GiB可用；C还留约1.75GiB其它实验、6.42GiB在用用户工作区、1.96GiB旧Python Whisper权重，另有共享Gradle5.18/PyTorch5.51，不能全归为本项目新增。未搬活跃用户库/全局Python环境、不改系统设置，避免D低于15GiB。见validation/c-drive-project-footprint-20261026-01.json及D:/Projects/Linewise-artifacts/maintenance/c-drive-audit-20261025-01。

- **2026-10-25 按用户要求两端已保数据安装最新候选，项目新增产物迁D并清理缓存。** Windows安装器exit0到D:/Apps/Linewise，实际5组件与发布包一致，408份用户文件安装前后全同；正式Main已就绪/课程页导航/正常关闭进程归0/冷重开已就绪，现留窗可用。平板install-r成功、1.0.2/code3，实际base APK SHA等于GitHub附件、首次安装时间保留，MainActivity与可见就绪屏通过。人工试听仍待，不扩大为整课新验收。已核无活跃构建及链接，清debug增量/deps实际回收22.637GiB；C仅删未发布95过渡副本与旧Cargo release缓存，三目录共12327文件迁至D:/Projects/Linewise-artifacts/working，逐文件SHA与大小匹配后删原副本，以C目录连接兼容历史引用。发布包/原件/模型/任务结果/用户资料保留；当前C约379.45/D约18.01GiB。D盘存储原则已入AGENTS；详细收条validation/client-install-and-disk-migration-20261025-01.json，实际资料D:/Projects/Linewise-artifacts/maintenance/install-cleanup-20261025-01。

- **2026-10-25 用户授权后代码与v1.0.2-rc.1预发布已同步GitHub。** 开发分支及固定4b2c0de8打包分支均已推送；候选标签指向实际构建源码4b2，程序内部1.0.2+3。Windows setup/便携ZIP、Android universal APK及SHA256SUMS共4附件已上传，GitHub服务器SHA256与本地逐项一致后才由草稿转预发布。v1.0.1仍为稳定最新版，master和PRIVATE可见性保持，不含10项旧未提交WIP。发布说明明确最终可见GUI/基本操作复测和新531单元人工试听待完成，不把预发布当作验收签收。见validation/github-prerelease-v1.0.2-rc.1-20261025-01.json及validation/releases/linewise-v1.0.2-rc.1.md；下载：https://github.com/vcorange-chan/linewise/releases/tag/v1.0.2-rc.1 。

- **2026-10-25 4b2c0de8两端最终候选已生成并验包，最终可见GUI/人工试听待继续。** 正式main、1.0.2+3：Windows标准构建605.823秒，安装器/ZIP实际摘要与清单一致，解压后15原生组件逐一比对，默认loader及Unicode/持久命令重放2项通过；GPU worker复用、无新识别/API。Android标准双ABI包及新JNI/16KiB/签名通过，已保数据安装并完成22词CTC真机组件；详见其独立收条。窗口控制收到physical Esc后停止，没有改用其他桌面操控；因此最终版本可见启动/基本UI与新531单元人工试听仍待。C盘已备独立试听客户端及私库，不重跑模型、不改正式资料。所有包来自干净独立candidate，已发布v1.0.1未改、未push/release。见validation/thirty-minute-client-packages-4b2c0de8-20261025-01.json。

- **2026-10-25 Android可选CTC与共享锚点备用接线、正式APK和真机组件通过。** 固定4b2c0de8双ABI正式候选1.0.2+3已保数据升级SM-X520，首次安装时间不变；Dart/Bootstrap/Storage/JNI复用共用V5规则，CTC配置不改变ASR身份，旧None不升级。6558ms真实StageRunner→JNI→ORT返回22完整词/strict aligned/实际退出，同Windows既有row45所有词起止毫秒一致，模型/PCM未改，无新ASR/API。首个Kotlin测试受release压缩影响在推理前失败，已用独立Java组件工具修复，未改正式APK或压缩设置。仅为组件证据，正式Android队列整课和本候选GUI/人工试听不代签；本机Whisper仍先识别再文字批处理。Windows最终包正在独立构建，已发布v1.0.1保留。见validation/android-complete-words-release-java-device-20261025-01.json及ADR-CODEX-24。

- **2026-10-25 30分钟业务批次＋有界锚点备用的Astro真实整课和冷重开通过。** 固定50dbd3aa新release headless复用154块Whisper原件，DeepSeek思考模式真实3次联合请求、3/3同课发布、531单元/531译文、无补译或输出截断；754.344秒包含新文字和55次局部CTC，不含新识别，不作受控提速结论。7条真实备用链追加8次；其中一条发生第二轮文本/声音双收窄，2条最终保留句界，其余5条合在3个粗块中继续；全课37个粗块留标记。原文/译文版本/范围/原件/SQLite等30项、实际媒体3项通过，视频和原声PCM摘要/73722800样本不变，56native全stopped；真实冷重开课程可学、零新原件或识别。新EXE旧完成UUID9项重放和空缓存拒绝亦通过。仅证明共享Windows命令行实际运行，未重建GUI/两端包、未试听、未更新v1.0.1。见validation/astro-v5-thirty-minute-full-headless-20261025-01.json及validation/astro-v5-anchored-fallback-real-20261025-01.json。
- **2026-10-25 新V5三十分钟业务窗与大文字预算已接共享链，69项相关检查通过，真实组合待跑。** CoreProvider13、CoreStorage27、App/队列/公开cloud/Native及旧None29去重；新预算48k/256KiB/512KiB/1MiB，DeepSeek131072输出，旧None保10分钟/12k字节。90分钟cloud模拟9安全子窗合成3同课发布，取消退出/unknown恢复/61个30秒Native块先发布30分钟前缀及EOF均过；文字/业务身份不耦回云ASR路径，旧原件/Native9不改。三组指定strict0，文档md/html24对漂移检查通过（不代签全文一致性）；实际API/模型、冷重开和备用触发证据仍待新冻结程序。见validation/source-text-large-budget-core-provider-20261025-01.json、validation/thirty-minute-business-identity-20261025-01.json及validation/thirty-minute-batch-consumer-and-budget-20261025-01.json。
- **2026-10-25 有界锚点备用已接共享Rust并通过42项相关检查，未代签新模型/安装包。** 初次局部CTC之外最多3个不同、有双侧声学锚的备用窗，后续文本/声音界同时严格内缩；无锚/同scope/超60秒/运行库不可用提前保粗块，不凑次数、不造时间。已降级raw词不再当锚，局部词映射/零时长只结束搜索并保课程；取消/未知/原件身份/存储仍严格。新V5有CTC才冻结独立策略，旧None字节/ASR身份和Native9源不变。CoreStorage19、Queue4、App及小接线19共42唯一案例、指定strict0；首轮类型和fixture lint失败如实保留。此前8dbc整课不含此新备用或30分钟计划。见validation/semantic-alignment-anchored-fallback-app-20261025-01.json及两份contract/queue收条。
- **2026-10-25 V5跨批尾句真实整课及冷重开通过，仍不扩大此前65项范围。** 固定8dbc2b9新headless复用154块Whisper，真实DeepSeek思考主处理8/8批、757单元/757译文、68个局部CTC窗口；实际运行1134.125秒（含新文字和CTC，不含新识别）。45项覆盖/身份/保存/冷重开及尾续接检查通过，7个非末批均保留尾部、EOF完整收尾；原SSR cable./of Astro.接缝已同一单元、不再跨批强拆。没有重跑识别，69native全stopped，冷重开零新原件。仍有粗块，未重新人工试听/更新安装包；此实验冻结原10分钟计划，不含刚批准的30分钟默认或三轮锚点备用。见validation/astro-v5-semantic-tail-full-headless-20261025-01.json。

- **2026-10-25 V5整课命令行实跑与冷重开通过（不改此前65项范围）。** 固定d0086c96优化工具用Astro真实保存的154个Whisper块制作8/8批，696播放单元/696译文；全文覆盖、范围、原件哈希及冷进程零新增请求等30项自动检查通过，恢复运行758.578秒（包含旧首批原件复用，不作从零速度）。识别未重跑。已确认并修复V5存储父身份拒绝；存在粗块及旧任务CTC配方跨更新不匹配限制，不能宣称全句精界或人工听感通过。局部最小选窗与配方字节兼容修复另批验证，未改现课、已发布v1.0.1或安装包。见validation/astro-v5-full-headless-20261025-01.json。

- **2026-10-24 本期六阶段收口：65/65（100%，仅指用户确认的本期范围）。** 用户已逐项试听自然TXT四单元并确认首尾完整、不串句、不自行重播，最后合并两原句的粗块整段正常；窗口正常收尾、原件和基础表不变。用户随后明确“本期以句级收口，逐词留后续”，登记ADR-CODEX-14，关闭#33本期句级部分；精确词时间/逐词高亮未通过、仍关闭且留后续，不作无证100%能力承诺。a7d2c85f已在GitHub预发布，包代码及摘要不变，不重建、不覆盖安装；master仍f236f34f。实际验收限已测素材/设备与后端；Android开发证书、正常新包未覆盖正式资料、历史工具失败及依赖源码对应限制继续公开。见validation/natural-txt-human-listening-20261024-01.json和validation/geek-six-phase-completion-audit-20261024-01.json。

- **2026-10-24 用户授权的新候选已公开到GitHub预发布，仍64/65。** 发布geek-preview-20261024-a7d2c85f，固定构建源码a7d2c85f；Windows安装包/便携ZIP、Android APK及SHA256SUMS四文件均已上传，GitHub服务器SHA-256与本地已验包摘要一致。说明明确自然TXT人工试听待完成、逐词时间未核定，不以发布冒充验收通过。旧78c4d861预发布保留，master仍f236f34f，未合并或执行安装。见validation/github-prerelease-a7d2c85f-20261024-01.json及validation/releases/geek-preview-20261024-a7d2c85f.md；下载：https://github.com/vcorange-chan/linewise/releases/tag/geek-preview-20261024-a7d2c85f 。

- **2026-10-24 a7d2c85f正常两端候选已更新，自动工作收口，仍64/65（98.5%）。** 固定源码含09009aea播放错误分类修复及已通过的两端实际回归。Windows标准ZIP/setup构建210秒，实际68文件、15原生清单组件及FFI/AOT检查通过，FFI仍b8e、GPU worker仍e820、无用户Python依赖；Android标准双ABI APK增量64秒，签名/16KiB门通过，实际原生组件与b619逐字节不变，两ABI正常AOT均已更新。正常包没有安装或发布，master f236f34f及b619旧包不变，平板已恢复原78普通Main。无新增模型或供应商请求，最后人工试听私例仍未打开；句级/粗块试听留到用户方便时，未核定的词时间保持关闭，不冒充逐词通过。见validation/native-v2-client-packages-a7d2c85f-20261024-01.json；下一任务仅validation/tasks/HANDOFF-TXT-V2-LISTEN.md，不重跑模型/SDK/全量回归。

- **2026-10-24 播放误报修复及两端自动补检通过，仍64/65。** 固定09009aea：恢复性硬解日志仅作诊断，真实整文件退出仍失败，57项关联及真实缺失/损坏文件控制通过；Windows普通/扩展路径同源已归一。Android同MPEG4两条原生错误保留、软件回退后实际画面/声音时钟正常、onError为0、退出0，已保数据恢复原78普通Main。Windows四单元播放/EOF/第2句模式往返与冷重开两进程均0，暂停试听入口正常WM_CLOSE和完整native/workspace收尾0；全文/模型原件/基础表未变，无新增推理。旧隐藏窗口监督失败保留。正常两端候选将从本次收条提交后的固定源码更新，不改master或发布；自然TXT人工试听最后，词时间未核定。见validation/native-playback-failure-classification-20261024-01.json、validation/android-playback-failure-classification-20261024-01.json、validation/natural-txt-native-failure-regression-20261024-01.json及validation/natural-txt-listening-opening-close-20261024-01.json。

- **2026-10-24 本轮自动验收及b61994be正常两端候选已完成，仍64/65。** Windows ZIP/setup与Android双ABI APK标准构建、实际文件/组件摘要、正常主入口及签名/16KiB检查通过；Windows FFI同已通过自然TXT GUI的b8e、GPU worker未重编、不依赖用户Python。Android私例H264两进程实际退出0，课程/学习删除、不再共用raw/clean/视频副本消失、原文件和另一课保留、冷重开不复活，随后已保数据恢复原78普通main。原MPEG4合成样本两条解码错保留，H264对照通过不代表全部编码支持。新正常候选未安装/发布，master不变；剩余自然TXT人工试听按用户要求最后，词时间未核定。见validation/native-v2-client-packages-b61994be-20261024-01.json与validation/course-removal-android-native-20261024-01.json。

- **2026-10-24 自然TXT句级完整链自动验收通过，累计64/65=98.5%。** 真实CTC/Silero已保存的316字课堂稿，在实际Windows Shell/FFI/MediaKit中打开全文与四个播放单元（5原句、1合并粗块）；每个单元时钟推进、原生EOF及共享/原生暂停一致，第2句连续→暂停→逐句→直接播放无需换句，冷重开全文/覆盖不变。两个OS进程均实际退出0，SQLite完整性/业务基础计数/原始模型产物不变，无新增推理。关闭#21；#33的自然TXT人工试听仍按用户要求放最后，逐词时间未核定，不冒充逐词高亮通过。课程列表异步导航已修复，两入口稳定key和14项相关回归通过；旧工具时钟字符串相等误判及前轮失败保留。新正常两端包及Android管理实测仍在进行，不改已发布master。见validation/natural-txt-v2-gui-runtime-20261024-01.json与validation/course-library-context-navigation-20261024-01.json。

- **2026-10-24 e80f5295两端正常管理补丁包已构建并验包，仍63/65。** Windows ZIP/setup实际18组件与清单一致，FFI同b51真实删除验收，正常AOT区别开发工具、GPU worker复用；Android双ABI/16KiB/原生字节及既定开发证书签名通过。未安装/发布，不代签Android删除/真人/新TXT。Windows22相关回归与真实两进程清理证据保留，TXT V2仍在独立分支698fb75待真实运行。另落实用户周剩余<20%停止及模块卡交接规则。见validation/client-management-packages-e80f5295-20261024-01.json和validation/tasks/LOW_TOKEN_HANDOFF.md。

- **2026-10-24 Windows课程真删除实际原生复验通过，仍63/65。** 固定b51dd08私库/真实FFI与MediaKit：视频320×240、音频时钟推进；经课程列表删除后课程/学习消失，受管raw/clean/视频副本三文件均不存在，课程本地pending/completed为0；原文件及另一课不变。两OS进程均正常Shell收尾并退出0，冷重开无复活、0新增合成请求。此前残留书签的原始记录保留；本轮只用本机合成文字服务，不代签模型/试听/Android删除或正常main安装包。见validation/course-removal-windows-native-20261024-02.json。

> 2026-10-24 新增管理需求：任务真删除源码已完成（SQLite/Rust161、Flutter49）；独立课程列表11项相关验证通过；课程真删除core/SQLite119、App/Runtime30、Flutter20及对应严格检查通过，原文件/其他课程保留，旧删除重放保护重新导入的新课。尚未构建本批安装包或验实际播放器文件释放；这几项及句首尾自动修整不因固定63/65统计而视作完成。见 validation/course-removal-storage-20261024-01.json、validation/course-removal-app-runtime-20261024-01.json、validation/course-removal-client-20261024-01.json 与 Productmanager/docs/课程列表与删除边界-20261024.md。

> **2026-10-23 当前累计能力验收：63/65 = 96.9%。** GPU识别、旧课播放和真实待保存位置并行时，实际WM_CLOSE约1.28秒退出0；另一OS进程冷重开退出0、原11块/收条/派发不变、无自动推理，关闭#63。观察脚本旧阶段信号失败原样保留，独立业务/OS核验0；不把所有历史卡死归为同一原因。仍剩#21 TXT完整对齐、#33 TXT对齐播放。当前发布云基线59/65未改变，正常Windows候选0e998200已构建并核对实际组件，未安装/发布。见[关闭与重开收条](validation/windows-gpu-close-reopen-20261023-01.json)及[当前剩余两项](validation/releases/native-offline-current-20261022.md)。


> 2026-10-20 独立整合e888118：云v2/v3兼容与本机能力合并后的39项组合回归/相关strict均通过；首轮依赖编译失败与限定core开发缓存重编记录均保留，1282输入未变。未安装、无模型/真机验收，不增加56/65。见validation/native-integration-sync-20261020-03.json。

> 2026-10-20 独立下一版：原生token→word投影缺陷已受控复现并修复，16项host通过，正常/legacy成功输出字节不变；后续完整Android ARM64适配编译亦通过；无真实模型/设备运行，未安装、不修改当前发布包或替历史15词样本确定根因。见validation/native-token-word-projection-20261020-01.json，总56/65不变。

> 2026-10-20 豆包占位空格修复：新v3解析、旧v2请求/收条兼容及Unknown不重发，41项离线定向通过/strict0；真实原件adapter49词、共享17词，首cue缩合词不匹配仍安全降级。未构建/安装、不自动改旧课，总56/65不变，见validation/doubao-spacing-recipe-20261020-01.json。

以下表格和65项检查点已同步到当前累计验收。2026-10-20冻结时为**56/65 = 86.2%，人工试听5/5**，日期批次记录保留历史事实。 当前已发布云测试版以主仓库 `validation/releases/remaining-current.md` 的 **59/65 = 90.8%** 为准；本分支下一版GPU/CTC的代码、短课和候选包记录不自动增加该计数。 下表按已验收检查点统计，条形仅作近似显示；它不是耗时或代码量估计。延期工作保留未勾，不通过删目标抬高百分比。


> 2026-10-20 独立整合补验：实际native-ctc DLL与headless的新TXT缺模型阅读稿、删除外部输入后冷重开重放、同UUID改模型冲突1/0/0；两schema20私库原文摘要/缺模型原因一致且零native阶段/服务派发，Dart分析0。三份README修正旧Python当前指引；正式d98/schema19未动，不代签自然TXT/离线链，仍55/65。见validation/native-text-entry-reading-20261020-01.json。

2026-10-20 d4710b2e诊断补丁：两端标准构建实际0、组件与开发签名核验通过；Windows新DLL取消/恢复/默认启动及19拒20隔离4/0，Android双FFI更新、AOT/Whisper字节复用。包独立交付未安装，当前d98与用户资料未动；仅补固定内部失败阶段记录，不称旧卡死已修，不增加56/65。见[交付记录](validation/diagnostic-patch-d4710b2e-delivery-20261020-01.json)。

2026-10-20 Windows云主链完整GUI签收：真实云短课在普通键盘输入test→核对保存→错句复习→良好→正常关闭重开后今日新句仍1，SQLite2学习事件/2结果/1卡reps1/1日用量，原6派发/6原件与两任务不变。结合已签导入/设置/取消/麦克风及正式d98视频实测关闭阶段4最后一项；总56/65，试听5/5。整段自动填字工具限制保留，不修改产品绕过；本机/TXT/长任务及旧会话根因仍待验，见[本轮完整GUI签收](validation/windows-cloud-full-gui-signoff-20261020-01.json)。
2026-10-20真实云课补验：完整独立GUI的20.16秒音频及正式安装版9.3秒视频分别完成识别、翻译、自动媒体加载和关闭重开；视频旧任务先停6再停5，旧会话异常后重开可取消，根因仍未确定。真实两句云课新增FFI/RPC学习写入与审查分版：23响应及所有业务表一致、旧UUID重放不重复、原始派发未增加。见[真实云课GUI](validation/real-cloud-gui-course-20261020-01.json)、[正式视频实测](validation/windows-formal-cloud-video-20261020-01.json)、[学习写入多入口](validation/real-cloud-learning-multi-entry-20261020-01.json)。清洗候选拒绝后回原句，不冒称修改核对通过；未据此勾选包含下一版本机/TXT的复合项，总数仍55/65。

2026-10-20启动与桥接签收：d98正式Windows/Android六页实际均Ready，原课程学习/审查/复习及设置栏目可达；共享启动探针覆盖23个入口及版本拒绝，合并完整Material/处理命令/事件流/查询4入口，与Rust源码27个公开函数逐项同。Windows已装DLL本轮1+3项通过；Android同d98 ARM64 FFI专用Profile实际通过并恢复正式同摘要Release、run-as拒绝/正常启动/原视频课第1句暂停。媒体/本机参数拒绝只证明接线及原始错误，不冒称模型或完整业务端到端。关闭阶段1最后启动项，**55/65=84.6%**；见[两端GUI与桥接启动签收](validation/gui-bridge-startup-d98-20261020-01.json)。

2026-10-20 Android API3补验：实体SM-X520专用Profile中，完整Material/getter（34原始词、每种表示96处置信度、缺项null）、真实事件流/轮询6事件一致、空批/回放序号/取消接收/关库重开隔离通过；回环2次，无模型或真实厂商调用，原件与业务表未变。Profile与d98的ARM64 FFI字节一致，随后恢复原d98同摘要、Release run-as拒绝、默认Ready、七门旧课及原视频课第1句暂停可见。两次二进制stdin传输截断失败保留，改ADB push+私有cp后3文件大小/摘要同；旧define传递问题另修325f77c/4测试。见[Android桥接实机记录](validation/android-api3-bridge-device-20261020-01.json)。不外推全部桥接、完整业务GUI或云制课，54/65不变。

2026-10-20实际更新：d98两端保数据覆盖安装/默认启动通过；Windows原第2句和译文、四文字/两语音用途留存，播放自然停与新版正常关闭/桌面重开通过，真实阻塞提示及任务1错误归属已见；任务5/6未动。Android已装摘要同包、旧课程/路由保留，既有视频实际出画面并自然暂停；无新人工试听或厂商验收。见[两端实际更新](validation/d98-data-preserving-install-20261020-01.json)。Android完整桥接组合及长任务等仍未签，54/65不变。

2026-10-20补丁打包：d98队列提示修复已进入Windows安装器/ZIP与AndroidAPK，标准构建均0；Windows实际新DLL关键回归2项与默认启动1项通过、ZIP58文件摘要同，Android双ABI/16KiB/原生输入/同签名通过，双FFI/双界面产物已更新。见[补丁交付记录](validation/queue-patch-d98d7b57-delivery-20261020-01.json)。两端尚未覆盖安装，当前仍a709；无新云请求或用户任务处置，54/65不变。

2026-10-20队列提示修复：已装a709的旧任务5需处理阻塞任务6，底部WS超时属已停止任务1。共享Rust快照补阻塞来源，服务详情移回对应任务卡；源码定向Rust14项、Flutter32项和相关静态检查通过，首轮临时目录清理失败及复跑保留。见[队列提示与错误归属记录](validation/queue-blocker-error-association-20261020-01.json)。尚未构建新包，未取消/重发用户任务或新增厂商请求，54/65不变。

2026-10-20布局补检：已装a709实体SM-X520仅将OMP窗口缩为系统报告360dp/320dp，保持原字体1.15；320六页与两种宽度真实键盘控件可达通过，原窗口/显示/键盘已恢复，同PID。PSS采样最大484313KiB、稳定478008KiB，扩大视频窗的变化主要在Graphics；400MB仍优化目标，不签峰值/长任务。见[实体窄窗记录](validation/android-compact-a709-20261020-01.json)。布局部分已有证据，复合“布局和设备性能”仍未勾，54/65不变。

2026-10-20接续：a709两端均已保数据更新并默认启动；Android实际已装摘要一致、原课程/文字语音路由保留，既有视频画面可见并播放后自然暂停，见[安装记录](validation/android-a709-data-preserving-install-20261020-01.json)。最新已装Windows DLL与同业务源码headless的既有合同21/0/0，补语音实际FFI接线2/0/0；旧保存计数断言1/1失败保留，分阶段验证保存检查2次、录音4次共6连接，冷启动/功能页额外检查0。关闭阶段1多入口契约项，见[合同记录](validation/native-contract-a709-20261020-01.json)；不据此关闭完整GUI、真实厂商全链、阶段6完整业务多入口或全部端到端项。

2026-10-20视频专项签收：已装8d平板实际选择9.3秒MP4与配套VTT，任务21完成并打开两句课程，视频白板画面实际可见；用户确认“两句画面和声音都正常”，并确认连续→中途暂停→逐句→直接播放“全部正常”。结合Windows已有实际视频+外接clean轨长测，关闭两端视频/处理音轨项。最终只读收尾截图在第1句逐句暂停，不冒称自动追踪到用户反馈的第2句终态，也不作毫秒或native aid独立测量结论。见[Android视频签收](validation/android-video-device-20261020-01.json)。

当前交付更新（2026-10-20）：a709b0b1 Windows补丁已覆盖安装，旧课程/设置及正常关闭、桌面重开通过；Android同源APK随后已保数据安装、默认冷启动及既有视频冒烟通过，见上述接续记录。详见[本轮更新记录](validation/patch-a709-data-preserving-update-20261020-01.json)。安装本身不新增检查点；上述接续仅新增阶段1契约签收。原整窗卡死与真实豆包复测仍独立记录。

此前交付：8d220142两端现成补丁已保数据安装并正常启动，按用户裁定作为极客测试版边用边测；未完成验收和下一版本机能力不阻挡本次交付，不因此增加检查点。见[本批发版说明](validation/releases/geek-8d220142-20261019.md)和[安装记录](validation/patch-8d-data-preserving-install-20261019-01.json)。豆包实时听写保存检查缺少文字字段已列已知问题，文件识别及两个文字服务由用户截图确认检查通过。

最新进度页签收：8d220142私有完整Windows壳加载同发布包DLL，用户逐步操作确认HTTP400详情在继续原任务及正常关闭重开后均保留，错误任务请求数始终1；停止等待中的任务时显示正在停止、后项仍排队，服务返回后已停止、后项完成、排队归零。SQLite保留2份成功原件及1门课程，两个测试服务正常退出。结合b114已有Unknown不重发及打开结果实测，关闭Windows进度页项；不代签正式安装包升级或下一版本机chunk续推。见[本轮用户验收](validation/windows-visible-queue-8d220142-user-session-20261019-01.json)。

最新录音签收：用户确认Android录音进入后台3秒后返回，“停止正常，文字保留且可编辑”；结合此前波形/实时文字/60秒停止/编辑实机反馈，以及权限拒绝不打开服务的组件回归，Android语音输入功能项关闭。见[录音签收](validation/android-microphone-functional-signoff-20261019-01.json)，不外推所有OEM策略或全部厂商。十项待收尾的已验/剩余范围见[状态表](validation/releases/remaining-ten-20261019.md)。

最新人工签收：用户在b114平板已完成课程20中，分别试听05-synthetic-control第1/2/3句，明确答复“三句全部正常”（有声音、句首尾完整、自然停、不串句、不重播）。五份累计5/5；结合模式往返/循环临界暂停的直接用户反馈、固定b114入口合同及既有实际原生状态验证，ADR-CODEX-05功能验收项已关闭。见[功能签收](validation/playback-functional-v3-signoff-20261019-01.json)及[人工记录](validation/android-playback-user-acceptance-20261019-01.json)。原第五份失败及以下4/5记录保留为本次成功之前的历史，不用于否定或替代此次签收；不外推录音生命周期或整端完整流程。

最新更新：固定b114cdd两端包已交付并保数据安装，Windows普通桌面启动和Android默认启动均Ready，新媒体→可选字幕→确认导入首屏实际可见；详见[本批交付索引](validation/releases/geek-b114cdd5-20261019.md)。安装和首屏不代签完整制课、取消恢复或第五份听感，本批不增加总勾选。下文2c5首版及构建中记录保留原批次时间范围。

随后实际Windows私有完整壳进度页验收已完成取消握手/FIFO、打开结果、正常重开保留及Unknown继续/冷重开不重发，4个合成请求有独立服务计数和SQLite快照，见[可见进度页实测](validation/windows-visible-queue-b114cdd-20261019-01.json)。HTTP400首次展示正常、继续原任务后详情丢失已复现并另修，因此完整失败恢复仍未勾；本次不调用真实供应商。已有真实ASR材料入口合同另补通过1项，不新识别；第五份试听准备中，仍4/5。

2026-10-19用户引导式试听：平板既有三句课程的第2句连续→暂停→逐句→直接播放，句末自然停且尾词完整；本句循环后临近边界暂停、等待3秒不重启；第1/3句分别完整、不串句、不重播，均由用户明确确认。第一份素材签收，累计1/5。剩余01/03/04/05四组WAV/VTT经用户具体批准已传平板，8文件SHA一致，导入/试听另计。见`validation/android-playback-user-acceptance-20261019-01.json`；旧0/5记录保留历史，整项暂未勾。

随后用户明确确认01仅一句全部正常、03及04各句全部正常，累计4/5，剩05合成控制。导入界面确认不清、带字幕导入未自动使用所选媒体的实际缺口另修，不把“已选文件”等价为媒体就绪；文件选择器空目录经仅扫描已批准8文件恢复显示。最新用户记录如上，仍未签五素材整项。

2026-10-19本批收口：媒体→可选字幕→确认的新导入与共享媒体完成尾部已提交；最终生产源b114cdd完整Rust801通过/0失败/18忽略，严格workspace/all-features/all-targets Clippy0，508输入前后同，见`validation/final-client-rust-b114cdd-20261019-01.json`。新包安装、真实进度页按钮及第五份试听仍独立待验，本批不据模块和构建结果增加勾选。

**第一版两端包已经交付。** 固定源码为2c5e7a2e，Windows已安装、Android已保数据更新；安装包位置、真实平台证据、已知限制和醒后操作见[交付索引](validation/releases/geek-2c5e7a2e-20261019.md)及[引导验收单](validation/releases/geek-cloud-user-acceptance-20261019.md)。本机模型/离线制作仍在独立分支，不替换第一版；本轮不再追逐毫秒级指标或400MB门槛。

最新补检只补相应证据，不把窄窗口、静音播放、模块测试或隔离下一版结果代签为完整GUI、真实录音和人工试听。历史批次移到检查点之后，原数值与原结论保留其时间范围。

| 阶段 | 已验收 | 百分比 | 进度 |
|---|---:|---:|---|
| 1 契约与平台风险 | 11/11 | 100% | ██████████ |
| 2 真实制课链 | 12/12 | 100% | ██████████ |
| 3 媒体与播放 | 10/10 | 100% | ██████████ |
| 4 Windows 学习闭环 | 11/11 | 100% | ██████████ |
| 5 Android 产品化 | 11/11 | 100% | ██████████ |
| 6 稳定与发布 | 10/10 | 100% | ██████████ |

## 1 契约与平台风险

- [x] 产品、架构、变更边界和暂不实现项核对
- [x] UUID 请求重放与内容业务去重分层
- [x] app/bootstrap 共用装配路径
- [x] SQLite 只增迁移与版本拒绝
- [x] FFI/headless 共用命令及结果来源
- [x] 无配置启动零外部请求
- [x] Windows 实际 DLL 桥接与 Unicode 往返
- [x] Android 交叉编译、ABI/16 KiB 检查及失败码传播
- [x] 最新完整 GUI 与所有桥接接口在两端启动（d98两端默认六页Ready；Windows已装DLL/Android同字节ARM64 FFI的27入口注册、类型传输、流及原始错误逐项验；媒体/模型预期拒绝不等于成功推理，见validation/gui-bridge-startup-d98-20261020-01.json）
- [x] 最新版本多入口契约一致性完整验收
- [x] 第三方识别失败展示状态、业务错误码与原因，不做上传前提示或费用检查（新增；共享适配/持久化及21项错误展示widget验收通过，见validation/vendor-error-module-acceptance-20261018-01.json；最终两端安装流程另验）

## 2 真实制课链

- [x] 文字服务配置、凭据引用和四类文字用途集中路由的实际 HTTP 协议验证
- [x] 成功响应原件先保存再解包、错误按证据分类
- [x] Windows 实际本机 Whisper → 词戳 → app → SQLite
- [x] 字幕/ASR 复用无损分组、二切与持久化
- [x] 重写格式/规则锁/语义回退业务回归
- [x] 翻译与内容请求缓存、重放不再次派发
- [x] 真实进程断点恢复与有证据的用户重试
- [x] 配置真实外部服务后的全链调用验收（云ASR主链及Windows本地离线制课；Android本地能力不支持则移除选项）（本轮Windows原生GPU离线短课已验，见validation/windows-gpu-offline-gui-import-20261022-01.json；云基线保留。）
- [x] 取消、恢复及失败重试在实际界面形成闭环（本地30秒chunk前缀续推；云请求按实际证据恢复，不自动重发结果未知请求）（本轮75秒真实GPU前缀续推补验，见validation/windows-gpu-cancel-recovery-20261023-01.json。）
- [x] TXT 强制对齐完整链与降级阅读稿（自然课堂TXT真实CTC/Silero、全文保留、四单元GUI/原生播放及冷重开自动通过；人工试听4/4已签收；精确逐词按ADR-CODEX-14留后续，见validation/natural-txt-human-listening-20261024-01.json）
- [x] 文件ASR与实时听写独立配置、凭据保存与重启可用（新增；用户配置保存确认、711覆盖更新后两用途和实时模型仍保留，见validation/speech-config-persistence-acceptance-20261018-01.json；服务商新增适配与实际录音另验）
- [x] OpenAI／ElevenLabs／豆包文件ASR共用模块接入与API可用性：统一输出后复用Whisper制课流程，不逐家重跑全客户端或构建（新增，原建议62–64合并；模块11项合同+共享队列/SQLite及重放3项通过，API可用性由用户确认；不是OMP真实账号整课或最终包验收）

## 3 媒体与播放

- [x] Windows 实际音视频抽轨
- [x] Android 系统实际解码
- [x] 有据词戳→保护带静音计划与无据降级
- [x] PCM 流式渲染、同样本数、静音全零、文件校验
- [x] Windows/Android 同输入处理文件字节一致
- [x] 音轨偏移、间隙、尾部和编码 padding 时间轴验证
- [x] 两端实际播放器加载原视频和处理音轨（Windows实际视频+外接clean轨长测及Android已装8d真实视频课程/用户画面声音与模式往返验收；见validation/android-video-device-20261020-01.json，不代签逐词TXT或停止精度）
- [x] 句末暂停功能与状态一致性验收（ADR-CODEX-05 功能级：不截词不串句+状态无竞态+人工试听；五份用户试听5/5，模式往返/循环临界暂停及原生/入口状态检查见validation/playback-functional-v3-signoff-20261019-01.json；原 engine_boundary_v2 毫秒级口径仅基线，不作为本次证明）
- [x] 实际 AB 循环和速度切换验收
- [x] TXT 对齐后句级／粗块播放验收（原项“逐词／逐句”；用户2026-10-24以ADR-CODEX-14明确本期句级收口、精确逐词延期。自然课堂四单元人工4/4确认完整、不串句、不重播，正常关闭完成；见validation/natural-txt-human-listening-20261024-01.json。不冒称词级可靠。）

## 4 Windows 学习闭环

- [x] 真实本地课程查询和学习数据导出业务
- [x] 听写判分/IME 闸门/免责词/错词原子保存
- [x] 句级 FSRS 四档、到期查询、重放与重启
- [x] 导入页实际文件→制课（8509安装版真实GUI选择20.16秒WAV、识别/整理翻译任务完成、打开课程及用户确认音频可听；现有手动音频准备步骤仍需自动衔接，不据此勾选完整Windows流程。见validation/windows-8509-install-and-gui-20261019-01.json）
- [x] 进度页真实事件、取消与恢复（b114实际GUI的Unknown继续/重开不重发、打开结果及8d220142用户错误详情重放/冷重开/取消等待退出/FIFO实测通过；见validation/windows-visible-queue-8d220142-user-session-20261019-01.json。私有完整壳复用发布DLL；正式安装包更新另验）
- [x] 复查页 diff/还原/采纳流程
- [x] 学习页实际播放与键盘听写（不含新增麦克风识别）
- [x] 复习页实际四档动作与持久记录
- [x] 设置页文字／文件ASR／实时听写凭据与模型配置重启可用（7720 Windows实际GUI保存、正常退出及新进程冷启动，文字四用途/文件与实时用途/掩码密钥保留、设置文件hash一致；见validation/windows-settings-cold-start-20261019-01.json，不代替实际录音或整课）
- [x] Windows 完整流程人工/自动操作验收（本轮云主链：实际短音频/视频制课、翻译及自动媒体、设置重启、进度取消/错误恢复，结合本轮真实GUI键盘判分→错句→良好→正常冷重开/今日数保留；隔离壳产品lib与d98无差异、同已装DLL，正式版视频另验。见validation/windows-cloud-full-gui-signoff-20261020-01.json。本机/TXT下一版复合项仍开放；旧会话卡死根因未定，不冒称已修）
- [x] Windows麦克风听写：输入框、波形、录音／停止、60秒结束、文字可编辑；验证界面及共用服务模块接线，后续业务复用既有流程（用户更正Windows ElevenLabs Key后明确确认四项都通过；结合实际FFI凭据链2项/48输入同，见validation/windows-elevenlabs-user-auth-failure-20261019-01.json及elevenlabs-live-credential-replacement-20261019-01.json；不外推豆包解析、五素材试听或全部厂商）

## 5 Android 产品化

- [x] SDK/NDK/Rust 跨架构构建
- [x] ABI 一致、16 KiB 对齐与假成功打包守门
- [x] 系统 MediaExtractor/Codec、取消、源文件保护专项实测
- [x] 完整 APK 安装启动（固定调试包首帧、Rust 映射与 JNI 同进程；后续新增功能须另行重验）
- [x] SAF 文件导入与授权回收
- [x] 系统安全凭据存储实际读写（05f 实际 Android 插件读写、设置重启及普通文件不含密钥；模拟器，不外推所有设备）
- [x] Android 本机 ASR 实际运行（历史模拟器JNI：small和base-q5_1跑通15词；保留证据，不要求不支持的目标设备离线兼容）
- [x] Android 学习/键盘听写/复习/播放完整流程（03真机公开诊断路由；语义夹具、预置模型，未代替模型设置/范围试听或新增麦克风验收）
- [x] 生命周期、前后台与返回恢复
- [x] 小屏布局和设备性能验收（继承主仓库f236f34f的59/65云基线，不新增Android本机推理承诺。）
- [x] Android同等录音界面、权限/生命周期、60秒结束及共用服务模块接线；后续业务复用既有流程（用户确认四项录音交互及后台停止/返回文字保留可编辑，权限拒绝组件分支通过；见validation/android-microphone-functional-signoff-20261019-01.json，不要求三家分别全链验收）

## 6 稳定与发布

- [x] 最新 Rust workspace 全功能回归与严格 Clippy
- [x] 进程 kill、半事务、未知结果与安全重试恢复
- [x] 四小时 PCM 流式压力与样本验证
- [x] 旧 SQLite 升级、学习失败原子回滚和未来版本拒绝
- [x] 完整业务多入口结果一致性（继承59/65云版范围签收；本轮TXT对齐仍由#21/#33单列，见D:/Projects/Linewise/validation/cloud-client-current-scope-signoff-20261021-01.json。）
- [x] 最新 Flutter/原生桥/端到端回归（继承59/65云版范围签收；本轮FFI修改另经会话回归/strict及真实新DLL关闭重开，见validation/windows-gpu-close-reopen-20261023-01.json。）
- [x] 长媒体真实推理与设备内存性能（Windows本地及云主链；Android不支持本地则以云主链验收，不强求手机4h本地推理；400MB仅优化目标）（本轮真实4小时自然组合480块/播放并行/取消资源，见validation/windows-gpu-four-hour-and-cancel-20261023-01.json。）
- [x] 完整App取消、异常和重启验收；Windows本地离线可用、Android无可用本地能力时明确离线不可用（真实GPU取消/中断续推及本轮WM_CLOSE/冷重开通过，见validation/windows-gpu-close-reopen-20261023-01.json；不宣称所有旧卡死已根治。）
- [x] Windows 最终发布包及启动验证（同源2c5安装程序/ZIP、标准目录安装、Explorer可见启动与正常关闭后冷启动通过；本机交付包，人工试听/完整GUI另列，不声称商店公开发布。见validation/windows-2c5e7a2e-install-and-gui-20261019-01.json及新包接口/EOF收条）
- [x] Android 最终 APK 及安装验证（同源2c5实际构建、原生/签名守门、保数据更新、已装SHA和默认就绪/前后台返回通过；开发签名，实际录音/试听另列。见validation/android-final-integration-2c5e7a2e-20261019-01.json）

证据索引：`DEVELOPMENT.md`、`ANDROID_VALIDATION.md`、`validation/android-05f-summary.json`、`crates/linewise-media/README.md`、`crates/linewise-media/android/README.md`、`crates/linewise-bootstrap/tests/speech_pipeline.rs`。

2026-10-18 固定 ecd5bc5 Release APK 已在实体 Android 上完成生命周期复验，增加阶段 5 一项，总 **41/60=68.3%**（80/70/70/60/90/40%）。安装包哈希相符、不清数据；实际销毁旧 Activity 并创建新 Activity、PID 不变，原 UUID 的四个识别窗口连续。第二窗后 Home，下一窗实际后台开始；结束 25 秒后服务自动消失，普通 Launcher 返回保留原 Dart 进度页与任务，再次 SAF 选择返回私有副本成功。证据 `crates/linewise-media/android/validation/android-release-lifecycle-20261018-02.json`；前轮服务滞留失败记录不改。后段因未配置语义服务 NeedsManual，不算完整制课；长任务性能、用户 API 和人工试听仍未完成。

2026-10-18 用户休息期间继续自动项：d724b222 固定源已实际产出 Windows ZIP 和双 ABI Android Release APK（开发证书），后者已保留数据更新安装、安装 APK 哈希相符。新 ZIP 的四项实际原生回归、全量 Flutter 100 passed/4 个环境 skips、项目 analyze、六页有内容小屏回归通过；默认 Windows 隐藏启动仅证明 DLL/握手，未验可见 GUI 或正常关闭。自然课程 TXT 的置信不足阅读降级及移除测试外部文件后原 UUID 重放通过；不算自然对齐成功。证据见 `validation/releases/geek-candidate-d724b222.json`、`validation/windows-geek-candidate-01-summary.json`、`validation/current-client-regression-20261018-07.json`、`validation/natural-text-fallback-20261018-01.json`。默认 Android 短任务/真正 Activity 重建及四小时真实推理继续，API 填写与五段人工试听待用户醒后；本批不提前勾最终交付和整机项，总数仍 40/60。

2026-10-18 复核两端已归档的实际范围运行，补勾阶段 3 的 AB 循环与速度切换一项，总 **40/60=66.7%**（阶段 1–6：80/70/70/60/80/40%）。Windows 03 / Android 07 均在真实播放器上验证三个 EOF 回跳、已处理 Ended 丢回执后的原代重放、暂停保持、取消循环和 1.25 倍率；证据 `validation/windows-short-03-summary.json`、`crates/linewise-media/android/validation/android-native-ranges-20261017-07.json`。原视频显示、五段人工试听、最终默认包仍是独立未完成项，不将本次状态验收扩成听辨通过。顶部旧 38/60 汇总同时纠正，历史批次记录保留。

2026-10-18 默认 Android 07 的实际 SAF 导入/私有封存与授权回收后恢复增加阶段 5 一项，总 **39/60=65%**（阶段 1–6：80/70/60/60/80/40%）。95 秒 A/B 自然音频均实际选择并私有接收；B 杀进程后系统 URI grant 表未见本 App 授权，默认重启仍可沿原 UUID 使用封存输入续推。独立数据库、PCM、原件和数字 native 入口日志核对：取消保留 A 已完成 3 块；B 旧块 0 在 kill 前/冷启/续作后字节不变，新代仅执行块 1/2/3，四块最终 accepted/manifest 完整；Home 期间实际开始下一块，返回保持同 PID/原 UUID。证据 `crates/linewise-media/android/validation/android-default-cancel-kill-20261017-07.json`。B 后续分句因未配置语义服务 NeedsManual，不计整课 Completed；同 PID Activity 真正销毁重建、长任务内存与最终包仍另验，不据此勾选整个生命周期项。

2026-10-18 Android 03 增加阶段 5 学习闭环一项，总 38/60。完整实机包/实际 SAF/FGS/JNI/共享 Rust 队列已执行制课、queued 取消、03 原 Prepare UUID NotSent→同 UUID Resume→Completed、播放/暂停、听写、良好评级、SQLite 关闭重开；工具 errors=[]，独立数据库复核 gen1/rev3→gen2/rev7、同 task 的 attempt1 NotSent/attempt2 response，且 native stages 停止、App/服务退出。证据 `crates/linewise-media/android/validation/android-public-native-20261017-03.json`。逐词时间仍因原始无效区间降级，HTTP 语义为明确夹具；预置模型、公开诊断入口、未做授权回收/生命周期/范围试听/active ASR 取消或 kill，不一并勾选其他项。02 失败记录及其未完成原任务保留，不冒充已恢复。

2026-10-17 本批新增阶段 4 的复查流程一项，总 37/60。06j 固定 DLL `b7d2972b...87e320` 中实际 restore/adopt widget callback 均调用，可见 diff、旧课保留和新修订存在；原 SQLite 已保存响应及 sentence_choices 只读复核首句 restored=true、raw_text=clean_text，结果 SHA256 `3cd6bb2c...e7db15`，零业务重发。证据为 `validation/windows-06j-summary.json` 与 `validation/windows-06j-restored-response.json`。use-clean 按钮、系统另存选择器、Windows 全流程与 Android 全链未据此验收。

**当前/历史口径分界（ADR-CODEX-05，2026-10-18）**：CODEX-03 的 `engine_boundary_v2`（≤30ms、N≥30、冷热分列、环回诊断）已整块废除，句末暂停改为功能级 `functional_v3` 验收（不截词不串句、状态无竞态、5 段真机试听），见阶段 3 检查点。下文既有 50/80ms/30ms 各轮数值与失败结论均为历史记录，保留不回改，不作为现行门槛。环回探针代码保留 tool/ 供研究，不再继续投入。

05f 本次仅增加安全凭据存储一项，总 36/60。完整 APK 安装哈希与构建产物一致，实际安全存储 roundtrip、设置新 controller 重启及密钥与普通设置分离均通过；测试使用独立临时凭据引用并清理。该轮所有独立场景运行到 completed_at，但整轮仍失败：稳定 audio-pts 八次偏差 100ms、原 MPEG4 视频轨不可用、失效视图原生 pause=no。H.264 对照实际显示及审查采纳/导出分项通过，不能据此勾选原 MPEG4、完整 Android 流程或暂停精度。新播放代次与自然结束适配将另立新轮实测。

本批共享文件接收/持久重放已落地：源文件移除后的完成请求恢复、真实 kill 后未知派发不重发、旧任务身份保留均有回归，全 workspace/all-features 和严格 Clippy 通过。属于现有恢复检查点的补全，总进度保持 35/60。用户提供的单句 WAV 经验作为后续范围/自然 EOF 设计参考，旧项目样本不是 OMP 验收证据；切点、引擎音频时钟和实际声音输出分别计量。Windows 05e 稳定 audio-pts 最大偏差 90ms，尚未达到当前 80ms 门，不能用即时查询值或 P95 替代最大值。

内存推进安排（用户已明确同意）：400MB 保留为优化目标，暂不阻挡六阶段推进；优先完成两端业务闭环和正式包，暂停围绕该数值反复试模型/容量补丁。冻结 NFR 的 Android 中端机 400MB 未计为通过；x86 模拟器 profile 约 515MB 只报告该环境事实，不能当作 ARM 真机 release 结论。发布门须结合目标机长任务、播放并行、取消后释放和系统终止情况实测再定；本安排不豁免未完成的稳定性验收。

播放测量口径更正：Windows 02/03/04/05b 原生 runner 的既有暂停数值读取的是 MPV `time-pos`（视频时受帧更新影响），不能作为更高精度的 `audio-pts` 音频时钟证据。保留各轮原始数值与功能操作记录，阶段 3 的句末暂停/边界换源仍未验收；后续 runner 显式记录 clock_property 并重新测量，不将旧记录冒充新时钟结果。学习页播放、听写和四档持久化功能证据仍有效，总进度不增加。

本次增加阶段 5 的完整 APK 安装启动项，总 35/60。完整主包 build_id `20261017T091559Z-17d21ee0cc32`，SHA256 `2201e8c59c238a6e04df07d3131d6dfb510483233bd7121bc5d0826289c0ae9b`；安装后的 run `20261017T091922Z-acb7190857b3` 同时验证 Flutter 首帧、首选 ABI 的真实 Rust 库映射、JNI 15 词识别及取消。完整调试 App 峰值 607,576,064 bytes，未达到 400MB，不勾选设备性能；后续性能模式/正式包、真机、完整学习流程独立验收。不可变摘要已随 `0af2ef1` 提交，详见 `crates/linewise-media/android/ASR.md`。

历史第 02 轮增加 1 项：`target/windows-native-proof-02/native_validation.json` 与实际 Windows runner 记录证明原生 MPV / Rust DLL / SQLite 接通，8 次句末 `time-pos` 位置差为 23/11/22/20/11/21/19/9ms，最大 23ms；旧 runner 误标为 audio-clock，不能作为音频时钟或物理停止验收。真实听写判分和复习记录保存通过，六页已渲染截图，errors=[]。据此验收阶段 4 的“学习页实际播放与听写”。导入分组使用明确离线夹具，复习只操作 good；不据此勾选导入页真实制课、全四档、设置重启、Android 播放或完整产品流程。

短英文 TXT 已实际完成 CTC → 共用 App → SQLite → 重启（3 句、15 词），长媒体、中文、Android 对齐及播放仍待验证，阶段 2/3 对应项暂不勾选。

Windows 第三轮原生运行已建立真实视频纹理，`time-pos` 位置差最大 53ms（8 次中 1 次超过 50ms，均小于 80ms；这些数值不计音频时钟验收）；活动 Texture 的页面截图等待触发测试 watchdog，该轮不是完整通过。第二轮的黑色视频截图不能证明可见视频；原音频播放、听写证据仍有效。视频帧和页面截图将分开验证。

第四轮 `target/windows-native-proof-04/native_validation.json` errors=[]，真实 again/hard/good/easy 四档均写入并完成请求，当时增加阶段 4 一项，总 34/60。8 次 `time-pos` 位置差 15/51/47/50/54/13/50/46ms，最大 54ms（2 次超 50ms，均小于 80ms；不计音频时钟验收）。还验证无音频后该位置停止更新、练习后还原生成并存修订、新修订复用原始 PCM、TXT 真阅读稿及安全凭据/普通设置分离重开；完整模型配置和 diff/推测采纳仍待实际界面验收，不勾选其完整检查点。该轮原生帧来自黑色媒体夹具，页面截图明确遮罩 Texture；可辨彩色画面与两端原视频/音轨验收仍待后续测试。

Android 不可变证据：`target/media-android-proof/asr-runs/20261017T084257Z-e539bafff7b8/`，base-q5_1 模型 SHA256 `422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898`，15 词真值一致、8.835 秒、目标进程峰值 394,256,384 bytes。该测试未启动 FlutterEngine，不能代替完整 App 前台并发内存验收。small F16 和 Q4 均仍超过 400MB；旧 latest 别名会被后续运行更新，引用实测时使用不可变 run 目录。

## 历史批次记录（以下保留当时状态，不作为当前总进度）

2026-10-19 固定2c5交付二进制的自动媒体补检通过：全新合成非零PCM经实际headless/HTTP适配自动建raw/clean；合法有据Um清洗后私有媒体尾段受控失败，保正文/译文；新进程原UUID仅补媒体，再次冷重放ASR/分组/清洗/独立核对/翻译总调用仍5次。三进程均退出0，16000样本不变、静音区全零、保留区非零。首两轮fixture错误实际退出1保留；声明服务/PCM快速路径不代签真实厂商质量、GUI或FFmpeg执行。见`validation/windows-2c5e7a2e-audio-media-completion-20261019-01.json`，提交596e103；仍48/65、人工0/5。

2026-10-19 交付后Android静音实机补检：既有三句短课第2句逐句自然停、连续进入第3句；第2句连续暂停→逐句→不重选句直接播放，目标原生音频流确实启动，窄复测实际退出0。前轮短尾采样断言失败保留，系统历史证实播放已启动，不能记产品未启动；原音量4已恢复、设备留第2句暂停。见`validation/android-2c5-muted-playback-smoke-20261019.md`。仅补功能接线证据，不代签听感或数值位置连续性，仍48/65=73.8%、人工0/5。

2026-10-19 本轮最新：**48/65=73.8%，人工试听0/5。** 仅新增阶段6的“两端最终包及启动验证”两项：同源`2c5e7a2e` Windows安装程序/ZIP、Android APK已实际构建，1111输入各自前后不变；Windows标准目录安装、可见启动/正常关闭后冷启动留存通过，Android保数据更新、已装SHA与默认Ready/Home返回通过。交付集中在`C:/Users/1/Documents/OMP/releases/geek-20261019-2c5e7a2e/`，入口见`validation/releases/geek-2c5e7a2e-20261019.md`。新包接口组合10+默认加载1、真实Rust/mpv整课EOF控制1均通过；仍不代签实际麦克风、Android模式往返、五素材试听、完整GUI取消恢复或本机下一版能力。以下46/65等为历史时点，延期项保留未勾。

2026-10-19 清洗降级批次收口：**完整Rust778通过/0失败/18显式忽略、严格Clippy0；完整Flutter232通过/0失败/32环境跳过、分析0。** Rust502输入和客户端157输入各自前后不变，排除辅助子进程重复计数；旧沙箱与旧fixture失败不删除。对应 `validation/basic-cleanup-adoption-20261019-01.json`、`validation/basic-cleanup-full-client-20261019-01.json`。源码将连同a62fc15媒体自动衔接固定为同一版本，复用两端现有缓存整包；当前8509仍为上一候选，不把新源码验证冒充新安装包通过。固定检查点仍46/65=70.8%，人工0/5。

2026-10-19 后续实证：8509 Windows正常关闭/冷重启后，课程、翻译、句子游标和所有已配文字/语音用途继续保留；Android8509已保数据更新并默认启动、Home返回同进程，分别见 `validation/windows-8509-install-and-gui-20261019-01.json` 与 `validation/android-final-integration-8509ec3b-20261019-01.json`。自动音频衔接a62fc15已提交；新清洗权限/回退批核心6项、集成7项通过，完整客户端232通过/0失败/32环境跳过及分析0，完整Rust仍在运行。以上不新增固定检查点，仍46/65，人工0/5；新改动尚待固定同源两端包。

2026-10-19 最新固定检查点 **46/65=70.8%，人工试听0/5**。本批只增加“Windows导入页实际文件→制课”：固定8509 Windows ZIP与安装EXE实际构建/安装退出0，自动复用FFmpeg/FFprobe、正常启动及原设置读取通过；真实GUI短课任务2识别、任务3整理/翻译完成，用户补做现有音频准备后明确确认“有声音了”。不把单次出声算作模式往返/五素材试听通过。正式 `validation/windows-8509-install-and-gui-20261019-01.json`。旧超时任务1已停止且保留记录，新任务正常接续；ASR/Prepare与音频准备的自动衔接由providers代理修复。Android8509双ABI JNI重编及重新整包已实际退出0，正在保数据安装，不跳守门。独立本机开发已fork到`codex/native-offline-next`，首版发出前不合并，见 `validation/tasks/native-offline-next-isolation-20261019.md`。以下批次百分比保留其历史时点。

2026-10-19 最新发布裁定：**优先真实云制课、正常媒体播放和可投入使用的 Windows/Android 客户端；本机模型与离线制作延期到下一版，不再阻挡本轮发布。** TXT 本轮先按文字/阅读能力处理，不把文字模型输出冒充有音频证据的时间定位。历史65项清单保留，不把延期项勾成完成；当前已验收仍45/65，人工试听0/5。

当前客户端已提交00eb050：完整Flutter229通过/0失败/32环境跳过、全App分析0，132输入不变，见 `validation/native-runtime-full-client-20261019-01.json`。本轮共享Rust完整回归762通过/0失败/18显式忽略、全workspace严格Clippy0、499输入不变，见 `validation/native-runtime-workspace-20261019-01.json`；其后仅补真实原件的测试回放，媒体5通过/5忽略及strict0。已完成的原生代码保留为可选能力，Windows默认云包只准备安装助手和FFmpeg/FFprobe；两端固定构建与真实云制课正在推进，未把这些源码验证算成最终包/实机通过。

2026-10-19 当前仍 **45/65=69.2%，人工试听0/5**。新增用户裁定已融入原有制课/发布范围：客户端运行时不要求安装Python（`validation/tasks/native-runtime-without-python-20261019.md`），Windows安装时自动复用/补齐FFmpeg和FFprobe、极客与商业版本共用（`validation/tasks/windows-installation-dependencies-20261019.md`）。三个子代理分别写原生Whisper、原生CTC装配、薄Dart模型设置；root负责共用安装模块、整合和实际客户端验收。`unsafe`收敛仅按用户要求讨论方案，不修改现有系统调用或自动FFI边界。

本批已提交：文件上传多包停滞修复d39de97，普通/加密本地控制15项及strict通过；命名/终态列表移除UI337fb9b、共享Rust/SQL19 87b773b。后续完整Rust原72439为745通过/1测试库命名碰撞失败/20忽略、全strict0；只修共享测试fixture原子序号后9项及bootstrap strict通过，正式 `validation/queue-display-workspace-20261019-01.json`。客户端完整轮次223通过/2生命周期模拟失败/32环境skip、分析0，仅修关闭测试模拟后19项/分析0，225个不同case有通过证据，见 `validation/task-names-full-client-20261019-02.json`；不把组合证据冒称单次完整全绿。旧运行时整合源码仅准备未重建，待本轮原生配置冻结后统一构建。四小时历史480/480真实本地ASR已有完整原件/退出/内存收条，但当时未配语义服务、停在NeedsManual，不能当完整课程或当前App验收。

2026-10-19 后续：**45/65=69.2%不变，人工试听0/5。** 固定5948源码已通过完整Rust736项/0失败/20显式忽略及严格Clippy，完整Flutter216项/0失败/32环境skip及分析0，分别见 `validation/playback-workspace-20261019-02.json`、`validation/full-client-integration-20261019-01.json`；下文733/1是保留的前轮失败。Android5948 APK及Windows5948 ZIP均已实际构建成功，均复用原缓存、1062个固定源输入前后不变；Windows另对真实ZIP解包/PE/通知检查通过，见 `validation/windows-package-5948f218-20261019-01.json`，Android见 `validation/android-package-5948f218-20261019-01.json`。尚未据此勾选最新版设备/完整GUI/最终发布项。

当前Windows普通启动7720界面已保存用户填写的服务和FFmpeg/FFprobe，明确显示校验通过/已保存；进度页任务1保留WS15/45000081及“等待下一包音频超时”原文，用户确认出自文件制课，正在用本地多包/无中间回复夹具排查上传是否饥饿，不自动重发原任务、不归因Key或模型。两条待确认请求未点击重试。新建任务默认原文件名、可改名及终态从列表移除正在共享Rust/薄Dart并行实现，尚待本批测试，不包含在5948包。此前Sky与普通启动路径的0/4项差异已确认涉及MSIX路径投影，见 `validation/windows-gui-queue-cold-start-20261019-01.json`；不能据旧投影断言用户资料丢失。

2026-10-19 最新 **45/65=69.2%**。Windows 7720 实际GUI保存服务/工具后正常关闭旧PID40584，再启动同一EXE为PID17796；文字两模型及四用途、豆包文件/实时两用途、三张服务卡的非空掩码密钥均保留，设置文件1360字节及SHA256冷启动前后相同。依据 `validation/windows-settings-cold-start-20261019-01.json`，仅勾选Windows设置重启项；不代替真实录音、导入制课或完整GUI。进度页冷启动/刷新后显示0项，而旧只读快照曾有4项，正在核对，未断言资料丢失或重复发送旧任务。

播放最新裁定ADR-CODEX-10已同步文档并实现：两模式共用处理版音频/清洗文本，仅句末自动暂停不同，Mode保留位置/当前句/播放状态，不切轨重开。Rust313项定向通过（1既有忽略），Dart34项含4个真实mpv对照通过、分析0；详见 `validation/playback-single-stream-policy-20261019-01.json`、`validation/playback-same-stream-regression-20261019-01.json`。最新全量Rust733通过/1实时握手取消测试失败/20忽略，严格Clippy0，原失败收条 `validation/playback-workspace-20261019-01.json` 保留；不改记全量通过。现装7720未含新模式修复：选第2句自然停已由用户确认，连续/逐句往返后点播放仍停滞，人工仍0/5，见 `validation/android-listening-7720dcbc-20261019-01.json`。

7720 Android整合诊断包现已覆盖安装、正常启动并确认OMP前台窗口，见 `validation/android-integration-startup-7720dcbc-20261018-01.json`。新选轨/波形/豆包能力的实机流程不由启动推定；选句换模式人工复测仍待完成，0/5、44/65不变。Windows同源包复用原缓存构建；旧缓存清理按用户授权另行执行，保护当前构建及资料证据。

最新整合批：**44/65=67.7%不变**。723项完整Rust及严格Clippy通过；完整客户端209通过/31环境skip、分析0；小屏18场景通过但真机性能未代签。真实云短课37.4秒正常结算并重开原UUID重放无新请求，见 `validation/real-cloud-course-short-20261018-02.json`；其静音计划为空，文字/音频清洗降级如实保留。85eaef1已修复audio==source时漏选轨，三组真实播放器对照通过；平板归零尚需新包现场复测，人工0/5。Windows三项实际GUI由用户交GLM，任务书 `validation/tasks/glm53-windows-gui-closeout.md`。以上为新证据，不将组合检查点或模拟窗口推算为整项完成。

2026-10-18 当前 **44/65=67.7%**。按用户确认完成“文件ASR与实时听写独立配置、凭据保存与重启可用”；711播放修复APK已同签名保数据更新成功，正常重启后实际设置仍为 `scribe_v2_realtime`，实时用途仍选ElevenLabs，文件用途独立保持本地Whisper，未输出密钥。依据 `validation/speech-config-persistence-acceptance-20261018-01.json` 及既有安全凭据/配置回归。该配置项不要求先补齐所有服务商；新增豆包实时是独立适配工作，不据此宣称已实机录音通过。下面43/65及更早总数保留历史时点。**711用户复测仍失败：切连续及切回逐句后明确选第2句，实际均从第1句播放；人工仍0/5，不能把同代Clock修复当本缺陷已解决。** Android录音/停止、60秒结束、文字可编辑由用户确认，输入框下波形缺失、共用服务接线仍待验，整项尚不勾选。

2026-10-18 最新 **43/65=66.2%**。新增完成“第三方识别失败展示状态、业务错误码与原因”：按用户接受的厂商契约实现，Rust适配/持久化/重开及兼容回归已纳入2af全量718通过，错误展示21项widget/零skip及分析0；六个客户端输入hash再次核对一致。依据 `validation/vendor-error-module-acceptance-20261018-01.json`。这是模块检查点，不外推最终两端包/真机录音或新真实账号测试；下面42/65均保留其历史时点。播放模式切换问题仍未通过、人工0/5不变。

当前试听发现一个明确功能缺陷：Android a21fe3ef 中，用户确认3句自然暂停及循环后暂停正常，但连续播放暂停后切回逐句，界面选择第2句却实际从第1句重播。素材B未通过、0/5维持；播放子智能体优先定位选句/模式/原生播放范围之间的错位，不继续毫秒指标。详见 `validation/android-listening-a21fe3ef-20261018-01.json`。固定源码2af仍在缓存复用构建，本轮缺陷须独立修复后再判候选。

最新实测补充（2026-10-18）：固定源 `2af73ec` 完整 Rust **718通过/0失败/20忽略**、严格全workspace/all-features/all-targets Clippy实际0，记录 `validation/speech-services-workspace-20261018-05.json`；此前“不称最新全量通过”属于旧批次。Android `a21fe3ef` 候选已保留数据升级安装，用户批准停止旧任务9后，新字幕任务10完成为3句，匹配音频已准备。用户已确认第1句尾词完整、未串句、停后未重播，其余句与循环暂停待验，整段人工试听仍0/5。此包不含2af后续错误/身份修复，正复用缓存构建新候选；固定检查点仍 **42/65=64.6%**。

2026-10-18 当前 **42 / 65 = 64.6%（约 65%）**。用户要求每次关心进度均报告百分比。本次按用户明确的模块验收范围完成合并文件ASR项：三家适配/归一与复用业务的模块回归通过，API可用性引用用户已经确认的结果，不另加逐家客户端/构建门。原41/60及41/65保留历史，不改记整课或新包已通过。

最新进展：ASR受理身份写入job.command、执行按保存身份查找，原55381的30项身份/原生/恢复定向回归全过；完整03的失败原件保留，当前不称最新全量通过。播放专属subagent的原生3范围与Dart30项/分析0已提交546c59d，最终两端包及至少5段人工试听仍待验。F4明确未执行才Unavailable、F9发送时长加响应预算的定向验证已通过；F1已获用户同意，保持各家原片段，由共享Rust修拼接/切句，不在各适配器重复切句。本次仅完成合并文件ASR模块项，依据见validation/file-asr-module-acceptance-20261018-01.json；其他整项继续保留待验。

当前主线为语音服务共用模块、独立配置与麦克风接线的整合验证。源码已接、依赖锁定和桥生成已实际0；错误详情经队列保存及重开专项通过，成功制课控制发现的受理/完成身份遗漏已修，03全量失败原件保留，后续定向验证见上条。用户已确认三方API可用，后续只用短素材核对OMP真实接线；当前尚未运行新云识别/麦克风安装包，不据源码加验收点。319f设置修复包已实机确认保存反馈、预设入口和VTT可选择，但设备尚无已保存API配置，不能据此勾选带密钥冷重启。

### 最新范围裁定（2026-10-18，用户直接补充）

- 极客版客户端直接调用第三方，不建设OMP服务端；业务流程和服务商适配分离，Windows/Android复用共享Rust规则。
- Windows本地离线Whisper制课必须跑通；GPU支持依实际硬件/后端报告，不要求每台设备都具备GPU。Android若目标设备不能正常运行本地Whisper，则移除该设备离线选项，不为普遍离线兼容继续试模型；已有成功证据保留。400MB及旧毫秒级播放口径均不阻塞本轮。
- 文件ASR接OpenAI、ElevenLabs、豆包，三家合成一个模块接入目标：验证API请求/响应与统一输出，随后复用已有本机Whisper制课流程，不逐家重跑业务全链或重复构建。适配合同与真实API可用性分别记录，不能把一家成功写成其余账号已实测。
- 听写共用麦克风/文字输入框：点击麦克风录音并显示波形，按钮变停止方块，再按即停；最长60秒自动停止，识别文字可编辑。Windows/Android分别验证交互及客户端到共用服务配置模块的连接，后续业务功能沿用既有流程，不逐平台重跑同一业务。已有停止/会话隔离继续复用，新增实时连接仅核对是否正确接入；三家实时识别和额外切题验收不单列门槛，未实现能力不显示为可用。
- 上传前不增加发送对象说明、费用提示、费用检查或确认步骤；客户端不帮助用户计费、不查询余额。失败时显示第三方返回的HTTP状态/业务错误码和错误内容（有请求编号则带上），例如限流、额度不足、模型或服务不存在；只隐藏密钥等敏感内容，不能统一吞成“识别失败”。
- 新标准过严或目标设备不具备能力时，先报告影响与建议，再决定是否继续投入；不自行增加发布门槛。
- 未完成项仍按实际功能验收；本次新增5项合并到六阶段，不采用先前建议的8个分项，也不补“上传前提醒”。

新增真实恢复证据：用户授权的一次低内存实验已通过。原95s Whisper任务复用块0/1，仅补2/3，四块齐全、Completed/22句，父/模型实际退出；启动约2.40GiB空闲、实测最低约0.61GiB，约155秒完成。见 `validation/windows-shutdown-low-memory-continue-20261018-01.json`。这是原bea headless任务与本机语义夹具，不代替最新两端界面取消恢复、真实API或App内存，固定检查点仍41/60；默认3.5GiB不改。整合319f46f Android原73113正在构建，模型与构建保持串行。

当前主项为 **#39 设置重启留存**，并行 **#56 最新包与完整流程**。用户更正：切页似乎保留，但关闭重启后配置全空，保存时只看到输入处闪动、未见成功提示；撤回此前“真实 API 设置已确认持久化”的前置结论。保存按钮旁结果、即时提示与固定校验原因已补；新增七家服务的共用模型目录与选择。最新客户端完整 **165 passed / 27 环境 skip**、分析无问题，79个 lib/test/pub 输入前后不变；31项定向包括小屏反馈、模型异步隔离与实际本地文件新控制器冷读取，不代替手机重启。另确认旧无效密钥版本会阻挡修正保存，现仅加载当前配置引用，FFI lib20通过/1环境忽略、真实FFI传输3通过且无跳过；见 `validation/service-settings-and-models-regression-20261018-01.json`。接下来重建整合包。两条可复现拒绝路径均不能认定为用户这次的具体原因。同一份已生效配置在业务调用中没有重复整份 validate，也没有 API 试请求，不增加缓存。仍未进新包或真机通过，不加分。

a1 Windows 包、同源 headless、静态及实际接口均已 actual0，正式 `validation/windows-client-candidate-static-20261018-01.json`、`validation/windows-client-native-contract-20261018-01.json`；24+1 passed/0fail/0skip、22隔离DB，仅接口与默认加载而非可见GUI/真实服务/模型。Android SRT旁路入队9后等待继续，旧自有坏窗口任务8已正常停止；原VTT灰置仍须新包复验，详见 `validation/android-playback-functional-a1-20261018-01.json`。0fa Android 已构建及静态检查通过，但不含后续保存反馈/模型列表，尚未安装；等整合候选一次验证，不另建0fa Windows。保持单重型构建/测试窗口，模型另排。

MIME过滤源码已修，最终13项选择/模型导入控制+分析No issues，原42667实际0；首轮多余test import导致分析1保留，正式 `validation/android-picker-filter-fix-20261018-01.json`。新增独立Android Cargo缓存预热helper小文件控制通过，仍正常Cargo构建，不跳Native。播放代理独占平板，用同正文/同端点SRT派生样本已正常入队9，旧自有坏窗口测试8阻塞，正在正常UI停止后继续；六次只读内存基线另存，不是播放/长任务压力通过。a1 Windows完整包与同源headless已实际0，静态actual0，原生接口87770正在执行；仍41/60。

a1 Android新包已保数据更新、实际安装SHA匹配、默认冷启动可见“已就绪”及旧课程；但真实短VTT导入发现系统MIME为application/octet-stream时选择器灰置，尚未派发本次导入/API。失败原件见 `validation/android-client-device-smoke-20261018-01.json`，不把安装启动当整课通过。main正最小修Android MIME过滤，冻结a1未动；同源Windows原会话72051仍在构建，后续客户端回归与新APK复验串行，仍41/60。

a1ef613 Android 新包已实际构建并完成三项独立验包，原构建60052、检查12313均实际exit0；APK130,258,072B/SHA ac040af531fc2b9b883e0b7d3eb0bfc7d2ebe79a869dd8703a917b04b3697f5e。946源/3832旧文件不变，双ABI库、16KiB、默认加载来源、ORT官方成员/JNI及通知检查通过；直接保存四份既有结果，汇总 `validation/android-client-candidate-static-20261018-01.json`。此时尚未安装/真实API验收；随后保数据更新手机，再串行Windows包，仍41/60。

新a1ef613修复包已于06:25:13Z启动Android正式构建，原会话60052，请等待原进程，不重发。946固定源/3832旧文件核对、四JNI文件复用与原门检查通过；这只是构建准备，不是新APK/安装通过。Windows及新包真实制课随后串行执行，手机文字API和连接已就绪；仍41/60。

本批客户端最终完整144 passed/0fail/27环境skip、analyze No issues，原会话48954实际exit0；85输入前后及保存时相同，直接保存 `validation/overdefense-client-regression-20261018-03.json` 和输入表。Rust652项/严格检查已另过。接下来冻结新包→Android更新保留已存文字API→短素材真实制课，当前第39/56项仍待整体验收，不提前加分。后续模型启动空闲内存由用户明确改为3.5GiB；历史4GiB读数/失败不改。

共享评审修复本轮完整Rust652 passed/0fail/20ignored及严格Clippy通过，原会话23012实际exit0，见 `validation/overdefense-rust-regression-20261018-01.json`；旧checkpoint兼容及重启取消/FIFO边界均有实际控制。用户API已确认保存，客户端会话55567正在执行；最新包/真实API流程仍待验，不加检查点。

35a新候选24项接口+1项默认加载实际passed/0fail/0skip，原会话46185实际exit0；正式 `validation/windows-notices-native-contract-20261018-01.json`，测试包索引已切到35a。main评审修复另在完整Rust回归（原会话23012），不移记到已冻结的包；仍41/60。

35a Windows ZIP、同源headless与独立静态检查实际exit0，正式 `validation/windows-notices-candidate-static-20261018-01.json`；同源实际接口检查正在原会话46185执行，结果尚未计入。手机授权用户已处理、ADB在线，API保存与真实流程仍待验。main的评审精简和设置竞态修复另待回归，不能移记到35a；检查点仍41/60。

模型单次关闭优化对照与已有数组离线分析已归档：`validation/android-ctc-onnx-numeric-diagnostic-20261018-01.json`。关闭优化仍实际exit1/原数值门失败；默认ALL在9773元素中84超限、关闭优化92超限，两者337帧argmax及15词边界相同。仅证明本短例解码稳定，未确认生产bug或数值差异根因，不改生产优化设置/阈值，不增加检查点；后续模型实验继续保持用户确认的4GiB，当前Windows构建独占SDK。

用户已明确裁定短CPU对齐实验**保持4GiB，等资源充足**，此前3.5GiB提议不再待批，不执行降门。35a同源Windows构建于05:25:55Z启动（root会话43792），已进入Building Windows application；W映射新建前为空且核对归属，仅用于固定source01。模型06及单次关闭优化诊断均已实际退出，SDK期间不启动模型。Windows/headless/独立静态和接口仍待终态验收，不加检查点。

CTC真实模型已首次实际运行，05/06都保持失败记录，见 `validation/ctc-runtime-export-diagnostics-20261018-01.json`。05在模型加载、参考结果与ONNX生成后暴露工具将ModelProto误传GraphProto的错误；仅修graph.graph并通过5控制后，06的export子进程真实exit0，ORT实际完成推理但raw logits逐项数值门失败（maxabs0.003635764）。同一f64解码下15词/3句顺序与边界一致、置信度最大差2.1994e-5；不能据此把整体失败改为通过。原件/数值门/4GiB不改，后续仅单次独立关闭ORT图优化对照；Rust Session、长例及Android实际模型仍未验，仍41/60。

35a新Android APK已实际构建并通过独立baseline、ORT、媒体通知三项及合并检查：原构建会话3704与检查会话19154均实际exit0；929源码/2802既有文件不变。APK130,258,072B/SHA1fa194323e61645e8a1518fe9b12064ba835153c7f15b6c89521c0c3659492bd，18native/双ABI ELF与ZIP16KiB、四ORT官方成员、JNI导出、AOT/默认loader及26文件通知均核。正式 `validation/android-notices-candidate-static-20261018-01.json`；仍是开发签名、完整来源8缺口保留，不是安装/模型/手机通过。05:14:30Z相关SDK/模型actor为空、可用4,203,315,200B低于4GiB，尚未启动模型；Windows同源包待继续，不加检查点。

最新媒体通知补充已冻结为 `35a8c1b520c925e8b8e00c1d04c7904d714f3b1e`，使用 `target/geek-notices-source-01`。root 独立复核929个源码输入、2802个既有文件及双ABI Whisper六源身份后，于04:48:53Z启动Android正式构建；截至04:55Z原执行会话3704仍实际存续，日志到Rust ARM64原生库编译，尚无终态或新包通过结论。收条位于 `target/geek-notices-release-preparation-20261018-01/`。保持单构建、无模型并行；Windows及原生接口核验脚本只准备，等待Android实际成功和独立检查后再执行。当前用户测试候选仍6a9，不增加检查点。

媒体通知遗漏已补源码与打包入口：共用26文件目录/固定来源清单绑定当前Win与双ABI mpv字节，两端复用同一校验模块；SkipChecks也必须先验源、复制/打包后验通知并在结束重核。11新增+28既有发布控制、PS解析及真实库字节的隔离格式正控通过，40命名输入/旧6a9两包不变；首轮WinError206已保留，改短包内路径后第二轮exit0。正式 `validation/media-runtime-notices-20261018-01.json`。这不是新包构建/安装或完整对应源码交付通过；8项producer/静态依赖/补丁/ANGLE来源缺口仍明确保留，现有6a9候选仍不含新通知。待下一固定源重建，不加检查点。

6a9fda9 新ZIP实际接口24 passed与生产默认加载1 passed均零失败/零跳过，子命令及外层owner80183实际exit0；22新库完整性、896源/1795旧文件及原DB保全通过，正式 `validation/windows-ctc-native-contract-20261018-02.json`。测试副本经真实公开入口17→18升级，旧业务/raw/课程不变；首轮SDK沙箱写锁拒绝导致启动空转，定向停止后整体exit1原样保留，第二轮正常权限独立通过。已新增 `validation/releases/geek-candidate-6a9fda95.md` 并更新首次使用/人工清单指向新包；当前不再用旧bea测试后续TXT改动。真实模型、GUI及新APK安装仍未验，不加检查点。04:18:30Z无SDK/模型相关actor但空闲3,201,441,792B不足4GiB，未启动新模型尝试。

6a9fda9 同源 Windows ZIP 与 headless 已实际构建完成（原 owner 77271、18660 均 terminal0），独立静态检查及正式归档均 exit0。ZIP 37,742,183B/SHA6d52aaa8…e436ec，DLL 10,622,976B/SHA675bb228…e52acb，headless 9,998,848B/SHA4a478c35…695d4；25成员与实际 Release 一致，896源和1795旧文件保全，见 `validation/windows-ctc-candidate-static-20261018-02.json`。最新包的实际接口/default loader、GUI、模型与设备验收仍另验，不加检查点。接口前置复核发现旧schema17测试DB在正常升级18后会被旧整行hash断言误判，正仅为自有测试副本补正常公开入口预迁移及旧业务数据不变检查，不改原库或产品断言。

6a9fda9修复后的Android APK已实际构建及独立静态合并通过：130,149,739B/SHA4f4a8921…57b748，896源与1795旧文件保全不变；18native ELF/ZIP16KiB、四ORT官方原字节、两ABI各5真实JNI导出、两notice、正式ctc_runtime、AOT/loader/API3来源及原开发证书均核。旧474的strip失败保持失败且原件保留。见 `validation/android-ctc-candidate-static-20261018-02.json`。未安装/实际加载/JNI调用/模型/整课，不加检查点；同源Windows包已启动构建。

新v2.2模型工具仅将wheel暂存改为≤1MiB流式写及flush/fsync，旧数学/recipe/数值验收不变；第三个独立导出目录暂存成功后仍在4GiB模型前预检退出，children=[]。尝试把短CPU实验预检设3.5GiB被自动审批以“缺少具体批准、可能造成主机资源压力”拒绝，未创建进程或第四目录；审批问题已留用户醒后，现仍保留4GiB。该主机测试安排不是400MB产品目标或推理正确性通过证据，Windows构建照常推进。

新增CTC的474e924 Android包已实际构建成功（130,099,675B，SHA4400a391…6d64b5），895源及旧861保全检查通过；独立基础检查18个native的ELF/ZIP16KiB、AOT、loader和开发证书通过。但ORT独立检查exit1：AGP strip即使面对无debug/symtab的主库，仍重写.shstrtab，使APK字节与官方AAR/运行时固定SHA不同。未生成合并通过收条、未安装或推广该包。现仅对两个ORT库名保留原字节，并把四库SHA、实际resolver绑定与两notice检查设为正式打包复制/manifest前必经门（SkipChecks也不能跳过）。28项发布控制通过，真实官方成员ZIP夹具CLI exit0、原失败APK被新门真实拒收；不是新APK通过，修复仍待新冻结源码重建。正式证据 `validation/android-ctc-packaging-strip-20261018-01.json`，仍41/60。

模型验证本轮仍未启动：首次导出工具在解压wheel长路径时WinError206，原现场保留；窄修复后489字符路径及真实全部wheel暂存已过，但启动export子进程前空闲内存再次不足4GiB，result明确failed/children为空。原UUID ASR续作第三次也在预检退出，输出目录仍未创建；不把资源采样或准备文件当推理/恢复成功。继续推进不依赖模型窗的打包工作。

当前源码最终05回归已完成：schema18升级改为逐条读取旧command，避免启动同时持有全部历史正文；20项存储专项、完整Rust650 passed/20 ignored、两级严格Clippy均exit0。316编译输入及71处literal include前后相同，包含全部18份SQL，独立补齐04的SQL守门缺口而不改旧收条。见 `validation/native-text-streaming-upgrade-20261018-01.json`。客户端136/27skip+analyze、ARM64 cfg check及JVM7分别有独立收条；最新包、真实ORT、原UUID模型恢复和整机仍待验。模型恢复两次资源预检均未启动，不拿准备/组件控制增加检查点，仍41/60。

Android CTC原生适配批次：ARM64实际cargo check已exit0、268命名输入前后相同；注入JNI的纯JVM7项控制通过、5编译源前后不变，16适配源与冻结表相同。新模型检查/Align/取消退出注册及原件先保存链已补源码，见 `validation/android-ctc-jni-adapter-20261018-01.json`。cargo check不是最终链接/符号/APK/完整Kotlin或真实ORT Session通过；SQL未纳入该268表，完整编译输入另在05闭合。未手机操作，不加分，仍41/60。

Android对齐模型私有导入及TXT原队列接线的客户端批次已过完整Flutter136 passed/27环境skip、完整analyze NoIssues/exit0，84个Dart及pub输入前后一致并独立复核，见 `validation/android-ctc-client-20261018-01.json`。复制/检查失败保留旧模型、原UUID先查ACK再前台许可及完成重放不启动服务均有控制；模型字节和API为声明夹具，不等同真实ONNX/SAF/Android/整课验收。该客户端批次不覆盖Android专用Rust/JNI；后续编译检查见顶部原生收条，仍41/60。

Android TXT原生队列与只增schema18已补共享源码，完整Windows host Rust650 passed/20 ignored、全workspace严格Clippy通过。回归实测抓到TXT对齐后重复Segment事件倒退，现跳过该重复事件并保持单调闸门；真实SQLite冷重启控制证明媒体失败后原UUID可复用已存对齐/raw补全，原源/模型移除及JVM不可用均不重发。另保留未确认原生退出/存储错误为失败，不冒充阅读成功。见 `validation/android-native-text-queue-20261018-01.json`：290源前后相同，但迁移0018.sql仅有事后SHA，缺口明确保留。尚未真实ORT/JNI/Android完整运行；客户端与Android专用分支另验，仍41/60。

Android TXT对齐所需共享ORT/PCM组件已新增：可选动态ORT执行、受限窗口及独立Rust解码/重采样身份；31项组件控制通过、5项已有环境忽略、严格Clippy通过，83输入前后相同。首PCM控制错误及两轮lint失败均保留；未真实加载模型、未覆盖JNI/Android/完整制课，不加检查点。见 `validation/android-ctc-media-component-20261018-01.json`。客户端/队列/JNI配套仍待整体验证；上轮“ORT未接”是旧提交范围，不能据此把本轮组件控制写成整链通过。

新bea第二轮真实普通关闭已确认：95秒任务完成块0/1后关闭，父进程exit0、reader join及模型同HANDLE退出成立，已存前缀保留；核验工具随后因failure JSON BLOB不能序列化而exit1，尚未执行恢复。现仅修诊断字段解码并补原UUID显式续作驱动，17项离线控制通过；原失败/空after-close记录保留。首次显式续作被空闲内存不足4GiB的预检拒绝，未打开原数据库或模型；不算恢复通过。见 `validation/windows-shutdown-asr-serialization-20261018-01.json`，仍41/60。

TXT对齐后的媒体尾段完成/同UUID补全，以及raw/clean可靠词戳高亮，两处已补共享源码和控制；62ba该批当时仅新增纯CTC算法，后续ORT/JNI接线及验证见顶部新收条。初版全Rust621/20ignored通过后仅3输入优化/lint变动，当前定向核心6+CTC12+媒体4与最终严格Clippy通过，不能称当前同字节全621重跑；客户端131 passed/27环境skip、完整analyze通过。来源 `validation/txt-media-and-ctc-20261018-01.json`；旧bea候选不含此批，不加分，仍41/60。

新bea首次真实关闭恢复在2块原件保存后被核验工具的Windows长路径比较拒收，原模型/父进程均实际退出，首轮exit1保留。已确认普通/extended路径samefile、2原件与独立库副本一致；核验器补统一drive/UNC且保留真实junction逃逸拒收，11项控制通过，见 `validation/windows-shutdown-asr-recovery-verifier-fix-20261018-01.json`。尚未通过完整关闭/同UUID恢复，不增加检查点。

Windows 近四小时重复自然课素材的真实本地 ASR 已完成：14399.89975 秒、480/480 窗、230398396 帧，480 份原件/收条链、manifest、旧 Native key Stopped 及原 HANDLE 退出/reader join 已由终态独立副本审计通过，见 `validation/windows-4h-asr-final-20261018-01.json`。原任务随后因未配置语义服务停在 NeedsManual/segment，不是完整制课 Complete；旧424块工具故障记录保留，本轮独立 UUID 从零推理，未拼接旧原件。

完整内存日志2351次采样、Python2331次，最大采样间隔5.109秒；Python首末五分位 private 中位数约增加37.48MiB，10分钟分箱存在回落，不能用OLS正斜率或单调peakWS判泄漏，也不宣称无泄漏。只覆盖旧06f headless/Python，不是完整App、Android性能或新bea普通关闭模型恢复验收；不增加检查点，仍41/60。

含后端会话隔离及Windows系统关窗修复的bea00ce3两端包已实际构建。Windows独立静态核验通过（852源身份、25成员/23实际清单/core10/12个x64 PE），实际新ZIP DLL/同源headless接口24 passed/0 skip和生产默认launch 1 passed/0 skip，两命令exit0；首wrapper因RO自身空WAL/SHM变化exit1保留，独立22库副本复核通过，见 `validation/windows-session-exit-native-contract-20261018-01.json`。Android同源APK 88,448,905B、SHA ab716710…592d74，852源/双ABI ELF与ZIP16KiB/JNI/AOT/默认库名/原开发证书独立核验通过，见 `validation/android-session-exit-candidate-static-20261018-01.json`，未安装，发行身份未确认。同源媒体Profile已构建并独立静态核验、未部署；GUI/真实模型关闭恢复/手机验收不提前勾选，总数仍41/60。

本轮后端关闭隔离的27项定向测试、三crate严格Clippy及生成错误通道核对通过，见 `validation/session-close-scope-20261018-01.json`；系统关窗客户端另已通过19项控制、最终全客户端129 passed/27环境skips和完整分析，见 `validation/windows-ui-close-20261018-01.json`；未完成新二进制/实际界面验收，不增加检查点。

随后 `8d5fb5b` 后端完整Rust回归599 passed/20 ignored/0 failed、全workspace严格Clippy通过，424个物理输入不变，见 `validation/session-close-full-rust-20261018-01.json`；总数仍41/60。

本轮已修复默认原生库名错误，[96e59923 两端候选](validation/releases/geek-candidate-96e59923.md)已构建；Android 默认启动/旧资料读取、取消后94份原件保留、独立坏窗口原件先保存再拒收及服务自动退出均已实测。Windows 四条真实短音频入口已完成；Android 新版完整桥接和长课仍在验证。尚未满足的整体验收不提前勾选，总数不变；用户 API 配置和人工试听留待醒后。

口径：原六阶段各10项，本轮按用户确认范围新增5项，共65项，按检查点完成数统计，不再按阶段等权。该百分比不是耗时、代码量或可用性预测；部分检查点是模块验收，完整用户流程另列，不以模块测试代替整机验收。历史60项比例保留原文。调整清单说明原因，不能靠删除未完成项抬高比例。

含关闭恢复修复的55a73355 Windows ZIP已构建，833源身份/core10/真实manifest23/12PE静态检查通过，见 `validation/windows-shutdown-candidate-static-20261018-01.json`；随后实际ZIP DLL/同源headless24项接口及生产launch默认加载1项通过（均0 skip），见 `validation/windows-shutdown-native-contract-20261018-01.json`；GUI/最终发布仍待验。Android55 APK也已构建并独立静态核验通过，见 `validation/android-shutdown-candidate-static-20261018-01.json`；未安装，不将旧96实机结果移记。e515a7b另修未上机媒体诊断的回调/书签写链收尾，针对分析及peer通过，不算实机结果。总分仍41/60。

本轮自动项补充（仍41/60）：媒体诊断的共享FFI/协议定向回归6项通过、主机采集离线控制38项通过；新媒体Profile已构建并独立静态核验，见 `validation/android-media-memory-profile-build-20261018-01.json`，尚未部署；不能算真机播放或内存验收。首四小时在424/480时被测试工具状态发布故障中断，原件全部保全，原任务Cancelled不再Resume；工具已通过真实文件锁控制，另起独立UUID/数据库完整复验，现480终态审计通过，不拼接两轮结果。设备Play Protect本人选择、真实API和人工试听留待用户醒后；来源与启动身份见 `DEVELOPMENT.md` 当前快照。

源码修复2ff068c已区分普通关闭与用户取消，受控runtime/SQLite/native退出及前缀恢复50项回归、5target严格Clippy通过；固定55a73355新源随后完整workspace597 passed/20 ignored、全targets严格Clippy、客户端110 passed/27 skips和完整目录Dart analyze NoIssues通过，见 `validation/shutdown-full-regression-20261018-01.json`。旧96候选和运行中的旧四小时headless不含此修复；新Windows包已构建并静态核验，新包接口/默认加载已通过，两端新包整机验收仍待执行；本轮不增加检查点，不覆盖旧595项基线。ADR-CODEX-06的OTA范围文档遗漏及HTML裁定漂移另已修复并提交。
