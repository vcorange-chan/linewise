# 真实客户端接线交接

> 2026-10-18 现行口径：ADR-CODEX-05 / `functional_v3`，以不截词不串句、播放状态一致和至少五段真机试听验收；下文 80/50/30ms、冷热统计与环回均为历史记录，不再作为发布门。不继续测量专项。后续按 Windows 短素材闭环、取消恢复、Android 真机流程接线；未完成项不因口径调整自动通过。

## 当前客户端交接（2026-10-18）

- **最终整合源码批（人工仍0/5、总44/65）：** 85eaef1修复目标audio==source漏选URI，30定向含WAV同源/WAV外轨/MP4三个真实native对照通过；完整Flutter209/0/31skip、完整分析0。波形已全宽44高/真实PCM固定dBFS，小屏320/360/390×640/800的18有内容场景通过。下一Android诊断候选启OMP_PLAYBACK_TRACE=true，仅白名单数值日志；不等于Android归零已解决。新host1fc4470真实云课3句/37.4秒结算与重放通过，但实际词confidence空、部分整理回退/Delete无grounded/ts，音轨raw=clean，暂不宣称静音效果。Windows三个实际GUI任务已交GLM任务书；等待固定包，勿验旧a1为最新功能。安装须同签名覆盖保留课程和设置。

- **最新实机反馈：711选句问题仍在。** 连续模式从句1重来；回逐句并明确选句2也从句1播放，不能以711已安装或Clock专项绿代替修复。人工仍0/5，暂停要求用户重复试听，先查实际media_kit定位/播放序列。Android录音/停止、60秒结束、可编辑由用户确认；波形缺失由Android代理补显示，真实服务接线未知，麦克风整项未通过。

- **最新44/65=67.7%。** 文件/实时独立配置项由用户确认，711实际保数据升级后公开UI保留实时scribe_v2_realtime与Eleven用途、文件LocalWhisper；见validation/speech-config-persistence-acceptance-20261018-01.json。711安装99028实际0/冷启PID28302、旧两门课程仍在；播放新包原路径用户复测仍失败，不能把已装当人工通过。4c56076新语音用途标签/本地中文未配置提示11定向与分析0，尚未打包；新增豆包实时在共享Rust实现并行验证，不因通用配置已验收而宣称新mic全通。

- **当前总数43/65=66.2%。** 仅新增错误展示模块检查点：`validation/vendor-error-module-acceptance-20261018-01.json`，Rust全量含持久错误链、21项语音/进度widget与分析通过，六客户端输入身份一致。不包含最终包/真机录音，旧42/65记录为其时点。人工B因选句2实际回句1仍未通过；同代Clock在native EOF后误发play的adapter回归已红→绿，最终完整Flutter在排队执行，不把代码修复当用户复测通过。

- **最新人工缺陷（优先于下条准备记录）：** a21 Android连续播放暂停→切回逐句→选句2时，实际从句1重播；用户明确报告，事后UI仍句2/逐句/播放。三句自然停止与循环暂停通过的分项保留，整段B未通过，人工0/5。播放代理正在查选句/模式/残留范围，暂不让用户继续重复试听。证据 `validation/android-listening-a21fe3ef-20261018-01.json`。

- **最新 Android 实际试听已开始，未代签整项。** a21fe3ef 覆盖安装保留数据成功；用户明确批准停止旧任务9，任务10字幕导入完成3句，正常SAF选择同名短WAV→为当前课程准备音频→学习→逐句精听。用户已确认3句尾词完整、不串句、自然停后不自行重播；正在引导循环/暂停。整段0/5暂不变，见validation/android-listening-a21fe3ef-20261018-01.json。此包早于2af错误/身份修复；固定2af完整Rust718通过/20忽略/0失败及严格Clippy0后，复用缓存构建两端整合候选，进度仍42/65。

- 最新以PROGRESS的42/65=64.6%为准，下列旧41/60记录保留其时点。播放专属批546c59d：原生3范围EOF/pause确认、Dart传输/状态组合30 passed、分析No issues/0；范围与旧回复隔离不等于人耳听感通过，最新两端包及≥5段人工试听仍待验，清单见validation/playback-functional-v3-manual-20261018-01.md。云ASR身份/原生恢复30项、适配及Unavailable定向44项已过；共享空白拼接按用户同意方案修复，19项core及1项App集成已通过，仍不逐家重复构建。319f设置反馈真机部分证据保留，新云ASR/录音尚未整合打包，真实凭据冷启动不凭源码勾选。

- **优先 #39：用户冷重启后服务配置全空，且保存时未见成功提示。** 切页保留编辑不等于磁盘发布；之前“用户确认保存”现已被更正。保存失败顶部notice不可见的问题正在main修复：按钮旁持久结果+Snackbar，校验失败显示共享Rust公开码对应文案，成功必须在文件发布后。实际业务没有重复整份校验或API试请求。尚未验证/打包，不能声称已修复设备留存；不读取密钥，不要求用户反复重填。

- a1 Android已安装默认启动，SRT任务9到Segment/AwaitingRetry，原VTT仍系统MIME灰置；旧自有测试8已正常取消。a1 Windows build72051/headless70725/static/native87770均actual0，正式两JSON已保存，24+1/0fail/0skip、22新DB；不移记可见GUI或真实播放。0fa源的新Android原72742构建中，不含上条保存反馈修复。总进度41/60=68.3%。

- a1ef613 Android新包已实际构建并通过独立baseline/ORT/notice/merge，原会话60052与12313均实际0；汇总 `validation/android-client-candidate-static-20261018-01.json`。APK SHA `ac040af531fc2b9b883e0b7d3eb0bfc7d2ebe79a869dd8703a917b04b3697f5e`，尚未安装；下一步保留手机资料更新，再按人工清单用VTT导入后“准备对应音视频”绑定短WAV，最后“整理文稿并翻译”并打开新结果。此包包括本批设置/暂停/取消修复；Windows尚待同源包，不移记旧35a结果，仍41/60。

- 最新已提交修复a1ef613正在canonical C目录 `target/geek-client-source-01` 构建Android正式包，原会话60052/Python9580，06:25:13Z开始，尚未终态；946源/3832旧文件冻结与四Whisper JNI复用纯文件核对已过。prep `target/geek-client-release-preparation-20261018-01`。不得静默重启或把准备写成安装；复用静态检查脚本仅身份适配已就绪，等原build实际0再执行。用户本人已处理手机安全、保持连接、保存文字模型chat/completions API；新包验后正常覆盖安装保留数据，再做短素材默认界面与真实API流程。仍41/60。

- main客户端评审修复最终已过完整144/0/27skip及analyze No issues（原会话48954 actual0），85输入前后及保存时一致；正式 `validation/overdefense-client-regression-20261018-03.json` 与输入表。本批包括分别等真实服务/学习设置、旧密钥不覆盖编辑/清空、失败重试，以及更晚代显式pause确认后解除失败门；Stop不等待配置。用户确认已保存文字chat/completions API，设备在线；旧96显示全部桌面路径，main/35a已过滤，另补Android无需找FFmpeg/FFprobe/Python说明。下一新候选再验设备，当前35a/96不移记这些改动，仍41/60。

- 35a Windows实际24+1接口已passed/零失败/零跳过，root46185实际exit0，正式 `validation/windows-notices-native-contract-20261018-01.json`；当前候选索引已切到35a。该包不含main正在验证的设置/暂停/取消修复；手机旧96安装结果不移记35a。main完整Rust回归原会话23012正在执行，随后串行Flutter验证；仍41/60。

- 35a两端包已实际构建，Windows同源headless及独立静态检查已通过（`validation/windows-notices-candidate-static-20261018-01.json`）；实际接口原会话46185仍运行。用户已处理手机安全/USB授权，ADB在线；后续安装/真实流程不能用静态验包代替。main另在修设置页面过早回填、晚密钥覆盖编辑与评审发现的问题，尚未验证/进35a。API保存待用户确认，不读取密钥；仍41/60。

总进度 **41/60=68.3%**，分阶段 80/70/70/60/90/40%。用户休息期间继续自动项，API 填写和五段人工试听留待醒后。完整当前快照见根目录 `DEVELOPMENT.md`，固定计分以 `PROGRESS.md` 为准。

新bea00ce3 Windows ZIP已实际构建并通过独立静态核验：852源输入前后相同、25成员、实际清单23/core10/12个x64 PE；实际包内DLL SHA `41654f13ec96671e6922e1ef664fa5ece7d9b7b884c660604b8c55e4a5be80dc`，见 `validation/windows-session-exit-candidate-static-20261018-01.json`。随后实际新ZIP DLL/同源headless接口24 passed/0 skip、默认生产launch 1 passed/0 skip，两命令0；原wrapper因RO自身空WAL/SHM创建exit1保留，独立22库副本/显式close/quickcheck及计数复核通过，见 `validation/windows-session-exit-native-contract-20261018-01.json`。可见窗口及真实模型普通关闭/原UUID恢复仍待验，不复用旧55结论。W:已确认并解除，Android同源包已从canonical C单job构建并通过独立静态核验，未安装。真实关闭恢复驱动已改绑本新headless且8离线控制通过，准备02不算实际ASR；新候选索引 `validation/releases/geek-candidate-bea00ce3.md`，下文55与96均保留历史来源。

上述bea Android构建现已完成、原86123真实exit0：88,448,905B APK / SHA `ab716710a984cdf4794dd8bd9c7e827664d0943008398a03a423c91393592d74`。独立852源/双ABI ELF和ZIP16KiB/JNI六源/默认库名API3源/AOT/原公开开发签名检查通过，见 `validation/android-session-exit-candidate-static-20261018-01.json`；非debuggable/testOnly，但仍非已确认发行身份、未安装。最新同源媒体Profile已构建并独立静态核验通过，52,061,109B / SHA e1691660b70143a3cc04db4b1d4bbc6465551ba94c66e02452426ad2d0aa091d，bea852源/entryc68/实际8个arm64库和ZIP16KiB/原公开证书，见 validation/android-session-exit-media-profile-build-20261018-01.json。旧6eProfile依赖不同不移记，二者均未部署，不算默认App或性能通过。

后端现补 direct App 调用受理/关闭隔离、OS文件占用延后释放及旧legacy同会话捕获；close错误经重新生成的桥接返回。27项定向回归和三crate严格Clippy通过，见 `validation/session-close-scope-20261018-01.json`。Windows系统×入口的客户端19项控制、最终全客户端129 passed/27环境skips和完整分析另已通过，见 `validation/windows-ui-close-20261018-01.json`，仍不能从控制消息推断新安装包实际WM_CLOSE/GUI通过；55候选和当前旧四小时binary均不含本批后端改动。

新增55a73355 Windows ZIP已实际构建并含2ff关闭恢复修复，833源身份、core10/实际manifest23/12PE静态通过，详见 `validation/windows-shutdown-candidate-static-20261018-01.json`；旧空顶层native_assets清单差异已独立说明。随后实际新ZIP DLL/同源headless24项接口和生产launch默认加载1项均通过、0 skip，见 `validation/windows-shutdown-native-contract-20261018-01.json`；GUI仍待验，Android55新APK已构建并独立静态通过、尚未部署（833源、双ABI/16KiB/JNI/原开发证书，见 `validation/android-shutdown-candidate-static-20261018-01.json`），下文96/e503均为旧包。e515a7b另补未上机媒体诊断已进入事件回调与书签写排空；针对分析及peer通过，不将旧回归或设备结果移记到修改后的诊断。

**源码新增普通关闭恢复修复2ff068c，现有96/e503包尚未包含。** 通用shutdown停止原native尝试，不再写用户取消意图；重开后未完成任务按原UUID继续，已保存块不重推。明确Stop仍为Cancelled终态。50项受控native/runtime/SQLite回归、对应5target严格Clippy及只读peer通过，见 `validation/native-runtime-shutdown-recovery-20261018-01.json`。固定55a73355新源随后全量Rust597 passed/20 ignored、严格Clippy、客户端110 passed/27 skips、完整目录Dart analyze NoIssues通过，见 `validation/shutdown-full-regression-20261018-01.json`；Flutter analyze初始化无结果已结束，未当作通过。新Windows包已构建并静态核验，已通过新包接口和默认加载，真实模型/GUI/实机关闭恢复仍待验收，不把旧headless四小时结果移记到新修复；用户资料/旧Cancelled行保持原样。

**默认加载修复已通过 Windows 生产 launch() 实测；两端96新包已重打，Android默认启动及旧资料读取已实际通过。** 2cf Android APK 已实际保数据更新，94 段旧原件/游标完整，但默认加载器尝试 `libUNKNOWN.so` 导致只读降级，见 `crates/linewise-media/android/validation/android-failed-projection-startup-20261018-01.json`。此前显式 DLL 测试绕过了默认库名，不能覆盖此缺陷。FRB 在完整 Cargo 元数据失败时静默生成 UNKNOWN；补依赖缓存后重新生成 `linewise_ffi`，Rust/API3 内容哈希未变。实际默认启动反例先红后绿、共享打包守门及后续客户端回归见 `validation/default-loader-startup-fix-20261018-01.json` 和 `validation/default-loader-release-gate-20261018-01.json`；早轮报告不含 Android 启动；本轮新包的默认启动/旧资料读取已有独立真机证据，可见 Windows GUI 仍待验。两端包与哈希见 `validation/releases/geek-candidate-96e59923.md`。

Windows AudioSource/AudioPcm × FFI/RPC 四次真实短音频识别已完成，独立数据库、两块原件/收条、完整 Material、重放无新模型派发均通过，见 `validation/windows-audio-success-contract-e503f615-20261018-01.json`。语义是明确夹具，不能替代真实兼容 API。首四小时在424/480时因诊断状态文件替换失败中断，raw/收条完整、原任务正常关闭后Cancelled，不能Resume；修复仅限工具状态发布，后续新UUID/独立数据库完整重跑，不拼接或算全程通过，见 `validation/windows-4h-observer-status-failure-20261018-01.json`。e503 新包显式 DLL/同源 headless 的一次命令 23 passed/0 skip、39 个独立数据库事实保留；非空词 getter 96 个 f32 confidence 位核对另有独立报告，不加算同一命令。

96候选复用字节身份一致的2cf两ABI新JNI。实际默认UI取消旧任务后94原件/游标/链均完整，未Resume旧recipe；随后独立30秒坏窗口仅执行一次index0，原始4段和非空零宽段保全为1299B原件，DB/文件SHA一致，严格NeedsManual、accepted0/cursor0/noManifest。两个native stage均Stopped，前台服务在取证前自动退出；这是坏投影证据保全，不是整课成功。真机报告见 `crates/linewise-media/android/validation/android-failed-projection-default-20261018-02.json`。Android API3诊断仍未通过；两次失败未进入业务，已修正显式构建参数并取得未部署的Profile。96 Release已恢复，但标准测试包安装遇到Play Protect本人选择，界面未重新验收；所有设备部署暂停，用户醒后处理，见 `validation/android-api3-bridge-profile-20261018-01.json`。

旧播放档案raw/clean字节相同的覆盖缺口已单列。新夹具通过真实共享FFI/渲染器预检，短/长音轨raw/clean不同、同帧数、静音及fade外样本核对通过，5 passed/0 skip；见 `validation/android-media-fixture-host-preflight-20261018-01.json`。声明词戳不算真实模型质量，手机实际视频、处理轨、真实推理中播放/取消及资源释放尚待设备执行；不增加41/60。

新诊断入口6项定向实际FFI/协议回归和analyze通过，主机38项离线控制通过；最新分别见 `validation/android-media-memory-entry-controls-20261018-02.json`、`validation/android-media-memory-host-controls-20261018-02.json`，新Profile已实际构建并独立静态核验通过（6e固定源、840输入、arm64 AOT/16KiB、原开发证书），见 `validation/android-media-memory-profile-build-20261018-01.json`；未部署且不含后续系统关窗新接线，不能算默认App或内存验收。四个准备任务的UUID/类型已按实际共享队列纠正绑定，不能再沿用旧“只会有1个任务”的前提。新的独立四小时复验目录为 `target/windows-4h-asr-20261018/20261017T213802Z`，UUID `01a14bcc-ea2b-7d07-b284-c8b7b1ff1885`，新任务从零执行全部480窗口，不是旧Cancelled任务恢复；未完整结束前不计通过。

最近完整 Rust 基线 595 passed/20 ignored、严格 Clippy；原默认 Flutter 105 passed/25 环境 skips见 `validation/current-regression-20261018-07.json`；新默认加载修复后完整 Flutter105 passed/26环境skips、analyze NoIssues，默认加载独立1 passed/0 skip，见startup-fix记录。开发签名、媒体对应源/通知交付、真实语义、人工试听、完整 GUI/干净机与长课仍各自待收口，不据模块通过提前加分。

下文是各历史批次记录，旧“最新/当前/待验”只对应当时。接续以本节、根目录 `DEVELOPMENT.md` 的当前快照及 `PROGRESS.md` 为准。

## 2026-10-18 范围与默认 Android 恢复批次

最新 **41/60=68.3%**（80/70/70/60/90/40%），增加 Android 生命周期检查点。ecd5bc5 Release 实体设备实际销毁/重建 Activity 后保留同一进程、原 UUID 和连续四个识别窗口；Home 后继续识别，终态 25 秒后服务自动退出，普通 Launcher 返回原 Dart 进度页，再次 SAF 选择正常。证据 `crates/linewise-media/android/validation/android-release-lifecycle-20261018-02.json`；前轮服务滞留失败不改。未配置语义服务仍是 NeedsManual，不算整课完成，长期内存与人工试听仍另验。以下进度及“待复验”均保留对应历史批次。

当前 **40/60=66.7%**，两端已归档的 AB 循环与倍率实测补勾一项（分阶段 80/70/70/60/80/40%，见 PROGRESS）。Android SAF 私有封存/授权回收后恢复也已计入：实际默认界面的 A 识别中取消保留三块；B 杀进程后按原 UUID 继续，新任期只识别尚未完成的块 1/2/3，原块 0 字节不变，最终四块 accepted/manifest 完整；系统已无本 App URI grant，Home 期间仍识别、返回同 PID/原任务。见 `crates/linewise-media/android/validation/android-default-cancel-kill-20261017-07.json`。B 后段因空语义配置停在 NeedsManual，用户后来填新 API 会改变已绑定服务身份，不能承诺原任务直接切服务继续；完整 API 验收将明确新建任务。

Windows 03 与 Android 07 的完整范围状态流程均 exit0，Windows 证据 `validation/windows-short-03-summary.json`：同一诊断验证三次真实 EOF 回跳、Rust 已处理 Ended 丢 ACK 后恢复、暂停整句不复播、取消循环/倍率、后续听写复习与正常退出。默认客户端现启用 native ranges，五段人工试听和最终默认包仍待验，未新增毫秒门。下文默认关闭的描述保留其批次时点，不代表当前配置。

fd49344 补齐重建界面时配置尚未返回的队列展示/轮询/取消，配置未确认或设置发布回滚失败时禁止新制课和 Resume，Cancel 保持可用；30 项定向回归通过。同 PID Activity 真正销毁/重建后的平台服务清理责任仍待专项实测。最新全量 Flutter 98 passed/4 原生环境 skips，四个原生专项分别已在真实 Windows Release DLL/headless 通过，analyze 无问题；不将环境跳过写成默认命令通过。

## 2026-10-18 最新实测与待复验

Windows short-flow 02 已完整运行并正常退出，`errors=[]`：small 本机模型保存完整 15 词原件和 accepted chunk，实际 queued 取消、Prepare 原 UUID 已知 NotSent→Resume→Completed、播放暂停、听写和良好评级、关闭重开均通过。独立只读 SQLite 核验原件/收条/manifest SHA、连续游标、3 任务、15 错词及 1 句卡；固定源码 305 个输入前后不变。证据 `validation/windows-short-02-summary.json`。本轮证明退出修复有效，不回改 01 的 exit1；controller 导入不是 Windows 系统文件选择器，语义服务仍为明确夹具，范围关闭、可见视频和人工试听仍待验收。

Android 默认产品入口的模型导入已在 05 真机验证：真实 SAF 选择、基础校验、私有复制、保存及 force-stop/默认重启回填；取消选择和坏格式文件都保留旧设置和模型，没有遗留部分文件。证据 `crates/linewise-media/android/validation/android-default-model-20261017-05.json`。首次完整权重加载的兼容性仍由实际识别验证。

Android 06 显式范围诊断已整轮通过，包括三轮真实 EOF 回跳、已处理 Ended 丢回执后恢复、暂停整句不复播、取消循环/倍率及后续听写复习。独立观察发现学习页挂接音轨再次启动的 legacy 服务没有自动停止，证据分项记失败，不能以 finally 的显式 stop 代替。158a3e4 为旧 attach/import_audio 补清理归属并保护完整操作，15 项定向回归/analyze 通过；07 新包自动清理待验，默认范围开关仍关闭，五段人工试听仍未完成。总进度保持 38/60。

## 2026-10-18 本地模型基础校验与 Android 03 闭环

本地模型导入复用既有 SAF，新增带背压的临时文件复制、已知文件长度与 Whisper GGML 文件头检查，全部完成后才发布私有版本路径；失败不更换输入路径和已保存设置，删除本次部分文件。48 字节文件头校验不代表全部权重兼容，完整验证仍由首次 native 加载执行。15 项模型/设置回归及定向 analyze 通过，下一包继续验证真实模型选择、保存、取消选择和重启。

03 已完成 Android 真实短素材学习闭环并独立核对数据库与原件，详见 `crates/linewise-media/android/validation/android-public-native-20261017-03.json`。本轮原 Prepare UUID 的 NotSent→Resume→Completed 已有同 task 两次派发尝试证据；工具 errors=[]，退出后 App/服务释放。当前进度38/60。模型为预置、语义明确夹具、词戳仍降级，02 原任务未恢复；不据此通过默认设置模型导入、生命周期、active ASR 取消/kill 或范围播放验收。

## 2026-10-18 Android 第二包与短流程验证工具修正

第二包 `20261017T155836Z-da98d5442cdf` 实际更新安装后，公开诊断路由的工作区打开、系统文件选择/私有复制、FGS/JNI、本机 ASR 原件和 Rust 制课 Completed 通过，入队确认 89ms，另一 queued 任务经实际按钮取消。正文 15 词正确；一个非正词区间使整段 `words=[]`，保留句级时间和全文，逐词对齐尚未通过。

本轮后半仍失败，证据保留在 `target/android-short-ui/20261017-02`：工具点击 Resume 后未等异步 ACK，直接将旧 `AwaitingRetry/rev3` 当成终态并退出。数据库显示同一 Prepare UUID 实际已进入 `Active/rev4/gen2`；尚无新响应，未完成本轮播放/听写。Windows/Android 两 short-flow 现共用 `waitProcessingAction`，等实际队列动作回执后再读最新 Rust 状态；延迟回执回归及既有 queue/widget 共 12 项通过。修复不改生产队列，不将本轮失败改记通过，下一轮新流程与本轮保留任务分别编号。

## 2026-10-18 Android 持久音频入口（接线，设备待验）

Android 新音视频命令经 outbox 原 UUID 保存受理确认，再交 `queue_submit.native_audio_source`：request 仅含 idempotency_key/source_path/language，config 复用现有设置的 model_path 与自持 job_root。Dart 不先运行解码/识别，阶段许可、分块原件、游标、取消和恢复均由 Rust 决定。旧 pending 的 import_audio 仍保留原含义，不把业务完成收条改成队列确认。

NativeWorkspaceApi 先查询原 ACK；只有不存在时才通过 MethodChannel.prepareNativeRuntime 等待可见前台服务和 JNI 注册，然后 submit。实际 Resume 前读取 Rust job/allowed_actions，再准备服务，原 UUID 与 expected_revision 不变；普通 query/open 不启动服务。前台许可失败不派发，原 outbox 请求保留。5 项新边界测试与现有 queue/workspace 合计 21 项通过；Android 完整包、Activity 重建、后台及真实分块取消仍待设备验收。

## 2026-10-18 Windows 本地识别入队与工序展示

Windows `importAudio` 通过既有 `queue_submit(audio_source)` 保存受理确认，发送前 outbox 保存 UUID，确认丢失先按原 UUID 查询任务，原输入不因恢复确认而重新读取。受理后立即释放页面，当前课程不切走；完成后由实际“打开结果”按钮选择课程。Android 仍保留原生识别串接路径，不能把本批 Windows 入队等同 Android 全流程持久队列。

进度页在队列模式下只读取每个 job 的持久 `stage`，无工序则显示“尚无工序记录”；不再拼入其他任务的全局事件百分比。工序文本仅为展示标签，许可动作仍读取 Rust `allowed_actions`，客户端不新增调度、ASR 或恢复规则。

本批 11 项 queue/widget 测试、既有 workspace 5 项回归通过，五文件定向 analyze 无问题。首次新增测试错误地赋值只读 events 集合，编译失败后改为 addAll 并全批重跑通过。真实本地模型/完整短素材流程另用 `tool/windows_short_flow.dart` 独立运行，当前工具待原生构建实测；不据这些受控测试计入平台闭环。原生范围开关仍默认关闭，不新增毫秒测量、不宣称 functional_v3 试听验收通过。

首轮实际短流程现已固定：build/windows-short-build-01，HEAD0019ed1 加诊断耗时字段，461 编译输入前后 SHA 不变；完整 Windows debug 构建 170.4s，实际 run 155.6s，exit1 保留。small 本机模型产生完整 15 词/一块真实原件；ACK416ms，预检12349ms；观察到 ASR 工序至首个分组 HTTP 请求约131.7s，该区间含预检、模型、落盘和观察，不是隔离的推理基准。实际工序页、queued 停止、Prepare 已知 NotSent 原 UUID 继续、打开结果、播放时钟推进、实际听写输入/保存、良好评级和 Native 重开均执行；HTTP 分组/重写/译文明确夹具，各收到一次。SQLite 只读确认3任务、1 ASR块、2练习事件、1句卡。

exit1 的错误保留在 `validation/windows-short-01-summary.json`：诊断工具先手动 dispose 设备、随后 controller.dispose 又调用一次，造成第二次 pause 命令失败和 disposed-player 异常；不能据此先判产品暂停失败，也不能把整包标为通过。后续诊断 wrapper 改为共享同一个退出 Future，由 controller 发起后显式等候；真实 controller 生命周期定向回归验证底层仅释放一次、等待实际退出，不重跑已完成 ASR。该修正仍需实际原生清理复验。只计 queued 取消及已知 NotSent 恢复，不扩称 active ASR 取消或 kill 后恢复已验收；无文件选择器、外部语义质量、可见视频或五段人工试听证据。

2026-10-17：六页主路径已移除静态演示素材和模拟进度，读取同一 Rust app/SQLite。账号、支付和云同步未进入客户端。

## 模块边界

- `lib/src/workspace/controller.dart`：单一展示状态与命令转发；全部页面经 `WorkspaceScope` 消费。切句、编辑脚本、词级判分、句卡调度、播放模式和音轨选择仍在 Rust。
- `workspace/platform.dart`：FFI 传输、安全密钥存储、SAF/桌面文件选择后流式复制到私有目录、Android 系统解码/Whisper JNI 转发、MediaKit 实际播放器。Android ASR 原件写盘后交 Rust，Dart 不解析识别词戳、不生成字幕。
- `workspace/outbox.dart`：每个写命令单独的 UUID v7、原始输入和创建时间；先写 `.tmp` 并 flush，再原子发布 `.json`，之后才发送。失败保留，显式重试或相同待处理输入复用 UUID/时间。成功后移除待发文件；密钥不进入该日志。
- `bridge/`：只保留原生健康握手、心跳和生命周期保护。工序状态读取 app 的独立事件日志，没有演示定时器或客户端合成整体百分比。
- `pages/`：导入、进度、审查、学习、复习和设置；保留单层返回、系统返回/Esc、命令面板空结果保护。输入文本时禁用单数字导航，避免听写数字变成跳页。

## 已接入口

字幕及本地语音导入、英文 TXT 本地 CTC 对齐或阅读稿降级、整理/独立核对/翻译、审查 diff 与还原/采纳、音频准备/复用已有 PCM 重建、学习/打字听写、到期句卡自评、课程 JSON 导出、多服务配置和独立模型路由。阅读稿明确显示 Rust 的原因，不展示播放、听写或复习自评，也不从字数推断时间。密钥由 `flutter_secure_storage` 保存；普通设置只含 `credential_ref`。无配置启动只打开本机资料；没有余额/价格查询或启动模型推理。

每次实际写入均在 outbox 落盘后 `beginOperation` 一次；取消同时通知 Rust 和活动 Android 原生 job，串接下一工序前再次检查客户端取消标志。原始视频自持路径和 `audio_path` 均来自 Rust，客户端不提供 raw/clean 选择器。MediaKit 每 20ms 读取 mpv 音频时钟送 Rust 判断句界；仅位置变化不重建整页。

## 当前验证

- Flutter 组件/真实磁盘日志回归：13 项通过。包含真实 launch 加载失败、延迟握手后销毁、系统返回/命令面板、无配置六页、IME 组词、数字输入不导航、Rust 投影展示、UUID/时间重启复用和输入改变另起请求、reading 投影不触发音频/听写写入，以及 320px 窄屏/横屏六页无溢出。
- 最新 Windows DLL 原生专项另设实际 DLL/Headless 路径执行，Unicode/整数精度、SQLite 重放与关闭释放 1 项通过。
- `flutter analyze --no-pub` 无问题。完整 Windows debug runner 构建通过；真实插件加载、视频原件与独立音轨、本地 FFmpeg 准备、Rust 听写保存/复习入队/自评、安全存储实际写读删除均通过。`target/windows-native-proof-02/native_validation.json` errors 为空，8 次句末暂停在实际 mpv 暂停后、seek 前读取 time-pos 媒体位置（随视频帧更新，不能证明真实音频时钟），媒体位置差值为 23/11/22/20/11/21/19/9 ms，最大 23ms；这组值不作音频 NFR 判门。六页 PNG 已逐张查看；学习页随后限制视频高度，避免控制和正文被挤出首屏。
- runner 分组输入明确采用离线 replay 夹具，只证明真实客户端/共享学习/媒体接线，不能充作真实服务商、完整素材、全部复习档位或发行包验收。Android 本地解码/JNI 专项证据另见仓库 `ANDROID_VALIDATION.md` 及媒体模块记录，不能代替全应用验收。

## 复现

补充生命周期回归已通过：长任务占用 `busy` 时系统进入后台仍直接转发 Rust 暂停，绕过普通用户动作的串行门；不会因为正在整理课程而继续后台播音。组件/日志回归合计增至 14 项，原生桥专项另计 1 项。

```powershell
flutter test --no-pub
flutter analyze --no-pub
flutter build windows --debug --no-pub
# 原生专项需要设置 LINEWISE_FFI_LIBRARY、LINEWISE_HEADLESS_EXE 后再运行测试。
flutter run -d windows -t tool/native_validation.dart --no-pub --dart-define=LINEWISE_SMOKE_ROOT=<仓库绝对路径>/target/windows-native-proof-新编号 --dart-define=LINEWISE_REPO=<仓库绝对路径>
```

runner 使用全新验证目录，不覆盖已有学习库；仅建立独立的安全存储临时键，验证后删除。失败写入 `native_validation.json`；不能以 Flutter 工具的退出码或“Lost connection”单独认定通过。学习稿修订可能返回新 material_id，界面直接使用返回课程，并刷新列表，旧课程/练习由 Rust 保留。

第三轮 `target/windows-native-proof-03`：实际视频纹理已从 0x0 变为 32x32，8 次 time-pos 媒体位置差值 23/15/12/53/38/16/15/38ms，最大 53ms；这组值不作音频 NFR 判门。Rust 听写/复习继续通过，但 Flutter 在学习页对活跃原生 Texture 执行 `RepaintBoundary.toImage` 的 Future 没有返回，3 分钟验收 watchdog 退出；这轮不能记为全通过，也不属于业务进程自行崩溃。第二轮的黑色视频截图也不能证明可见视频。验收工具改为分别读取实际 mpv 解码帧，并在整页截图中明确遮蔽 Texture，后续仍需实际运行验证这一截图路径。

工具/模型路径由用户设置；不自动下载模型。Android `target/media-android-jniLibs` 的本地 Whisper 库由媒体模块构建脚本生成，不把模型放进安装包。正式签名和发行验收以发布阶段结果为准。

第四轮 `target/windows-native-proof-04/native_validation.json`：完整 runner 构建 121.6s，`errors=[]`。独立 mpv 解码帧 PNG 32x32，六页截图明确标注 Texture 遮罩，另有阅读稿截图；均已查看。黑帧本身不能证明肉眼可辨的视频内容正确。四档 again/hard/good/easy、设置保存后新 controller 重开与密钥分离、空音轨实际暂停（180ms 后 time-pos 媒体位置增量 0ms）、已练习还原生成新 id 且旧课程保留、按新 id 复用已有 raw 音频，以及真实 TXT 阅读降级均通过。原课程 `045c5ae5…`、修订 `b2326409…`。8 次 time-pos 媒体位置差值 15/51/47/50/54/13/50/46ms，最大 54ms；不能判断音频终态，也不能只报告早先 23ms 最好轮次。

## 保持率、每日安排与播放位置接线

设置页使用共享 learning_settings/set_learning_settings/set_study_limits，百分比仅做单位换算并 round 显示；留空日安排传 null。复习页展示 review_queue_summary 的完成、剩余及延后数量，rate 和队列查询携带当前系统 UTC 分钟偏移；Dart 不计日、不算配额或间隔。系统课程保存调用 file_picker.saveFile 并保留返回 URI，不把 Android content URI 当本地路径。

progress_dirty 是 Rust 的单次保存提示；设备 apply 后异步串行写 outbox，不阻塞 Tick。保存 payload 捕获返回 view 的 material_id/sentence_id/position/mode/pending_mode/rate，切课不会写错归属。后台 save_playback 不调用 beginOperation、不清理取消标志；失败保留原 UUID，可从进度页重试。对应真实磁盘及受阻 API 测试已通过：书签尚在保存时下一 Tick 仍返回，原课程及原请求保持不变。设置、nullable 日安排、时区输入、IME/阅读稿和两种小屏六页等本批 9 项组件检查通过。

原生 runner 已移除 Windows headless.exe 依赖，用应用内 loopback HTTP 的明确分组夹具经真实 Native importSubtitle 导入。新增 tool/fixtures/video-clock.mp4 为彩色 testsrc2，旧黑色解码夹具保持原样。第五轮将验证实际倍速/AB音频时钟/句末外部音轨、数据库关闭重开书签、彩色解码帧、保持率与每日安排重开；运行前不得将这些新增项记为通过。系统保存对话框的实际点击仍不由此 runner 证明。

### 时钟证据更正（重要）

第二至第五 b 轮旧实现读取的是 mpv `time-pos`，视频时只随帧更新；因此旧 23/54/17ms 和旧字段 audio_clock_delta 等，只能称媒体位置/暂停证据，不能称真实音频驱动时钟精度通过。按 [mpv 官方手册](https://mpv.io/manual/stable/#property-list)，后续改读更高频且包含音频驱动延迟的 `audio-pts`，短暂负值或无值不提交到 unsigned 时间轴，不用墙钟猜测。新报告必须带 clock_property=audio-pts，并独立通过 50ms 目标/80ms 硬门，旧报告保留原样。第五 b 轮另已验证实际 1.25x 和 AB 时钟回跳，但在切轨原生异步命令尚未完成时提前取 property，仍未记为完整通过；工具现增加设备命令队列 barrier 和有界轨道稳定等待，下一轮复测。

## 第五轮：彩色视频、真实音频位置与有界暂停证据

`target/windows-native-proof-05e/native_validation.json`（Windows debug 全量构建47.9s）已运行至 completed_at。分组为应用内 loopback HTTP 明确夹具，经真实 FFI/原始响应保存链导入；不等同外部服务商验收。实际 mpv 1.25x、AB 两次回跳（最大205ms，B=200ms）、句边界 continuous→intensive 后真实 external audio track 为 clean.wav、数据库关闭重开书签始终暂停均通过。原视频字节未变；独立160x90彩条帧有1896种采样颜色，六页 Texture 遮罩截图已逐张查看。保持率93%、日安排0/0及普通设置在新 controller 重开后保留；密钥安全存储写读删除、四档自评、零配额仍允许显式练习、已练习还原产生新修订且保留旧课、原PCM复用重建、TXT阅读稿均通过。

**暂停精度未通过。** 此轮 `clock_property=audio-pts`，验收 hook 只在工具内注入：真正 pause 后先记录即时位置，再等待300ms，最后才允许后续 seek，避免 seek 把输出尾部位置藏掉。即时误差为15/11/5/9/18/17/16/18ms；等待后的最终位置误差70/70/70/80/90/80/80/90ms，两次超过80ms硬门，50ms目标均未达。报告 errors 保留该失败，不能称本轮全部通过，也不能将即时值当最终停止位置。原生属性是软件时钟证据；实际扬声器停止仍需音频环回等进一步测量。

空音轨失效单独验证 native pause=yes，即刻audio-pts=7ms，300ms及480ms均为70ms；排空后增量0，旧媒体不持续播放。第五c轮原先用即时读数与180ms后读数要求差<=1，57→130ms触发失败；现明确记录设备尾部排空，保留旧报告不覆写。第五b轮 raw.wav 误报已通过等待设备命令队列和有界原生属性稳定修正，未改变业务换源规则。

未把 mpv testing-only audio-buffer 或独占设备模式直接加到产品。后续需研究由 core 给定句终点、adapter 执行播放器原生范围边界的能力，并复测音频环回/平台延迟；不提前修改句边界或猜测固定延迟。系统保存对话框的实际点击、Android完整学习流和正式发行包仍待验收。

本批客户端相关回归17项通过（16项组件/边界/日志测试，加1项加载05e真实DLL的本地HTTP字幕导入与共享课程JSON实际写盘校验）。JSON包含真实material_id、两句及raw_text；此文件写盘验证仍不替代系统保存对话框的实际点击。

静态检查本轮完整扫描166.2s，仅workspace_test.dart旧单行if缺大括号1项info；纯格式修复后定向analyze该文件9.5s无问题。未把首次静默或有info的退出当作全量成功。

## 原生范围终点探针（功能通过，精度未证明）

`scripts/probe-mpv-range.py` 直接加载现有 Windows libmpv，不改业务句界、缓冲值或独占模式。`target/mpv-range-proof/20261017T100526Z-2cdfcefe545f/probe.json`：真实 WASAPI、彩色视频和外部 raw.wav，运行时依次设置 end=0.4/0.8/0.4 并精确 seek=0/0.4/0，每次都得到 eof-reached=yes、pause=yes，errors为空。300ms后time-pos为0.400000/0.799979/0.400000；EOF后audio-pts不可用，final_error_ms为null，**不能以这三个time-pos值宣称音频暂停NFR通过**。首个探针因精简libmpv未编译ytdl可选开关被拒，已独立保留失败记录，后续移除该无关开关。

按 [官方mpv手册](https://mpv.io/manual/stable/#playback-control)，end为停止终点，keep-open使EOF暂停；运行时写options是否对动态换句生效必须实测，本探针只确认这个能力。若后续采用，唯一边界仍由Rust投影，adapter只执行明确stop_at_ms；EOF后的目标反馈不能由Dart自行按mode/loop推断。物理停止精度仍需要音频环回或进一步输出样本验证。

### 范围探针追加：切点/decodedDuration 与物理停止分开

以下均用本仓库原件，full video/raw.wav前后SHA相同；没有读取或复制旧项目源码。独立PCM输出是探针产物，不改产品全长raw/clean轨。`hr-seek=yes, hr-seek-framedrop=no`与现media_kit寻址设置保持一致：

| 探针场景 | 实际/目标帧数（16kHz） | 结论与证据run后缀 |
|---|---|---|
| 视频+外轨，0→0.4s | 6400/6400 | decodedDuration差0ms，0d099ba5ad05 |
| 视频+外轨，0.4→0.8s | 6134/6400 | 短16.625ms，未过2ms，f0ed8ec9e97e |
| 同范围仅在探针关闭initial-audio-sync | 6656/6400 | 长16ms，未过2ms，a00100220303 |
| 音频单player，0.4→0.8s | 6400/6400 | decodedDuration差0ms，da3175bcad7f |
| 视频+外轨，0→1ms（探针关闭initial sync） | 16/16 | 采样数正确，非WASAPI物理停止，b5d379c8a715 |

官方 `initial-audio-sync` 文档明确会在开始/seek时补静音或裁首样本；这些对照提示音视频同步/seek会影响实际输出起点，不能把责任归给core切点，也不能仅凭首片通过概括所有位置。上述decodedDuration阈值≤2ms仅校验输出样本范围，绝不等同扬声器停止精度。

WASAPI 1ms探针在play前即出现eof-reached=yes、pause=yes、time-pos=0（视频和audio-only均复现，89a304af219b、1bb092bd2928），新代必须先观察EOF清除的严格arming策略因此拒收。这轮5/20ms后续case尚未执行；不能宣称超短流程全部验证。后续应在任何open/play前订阅完成通知，保留启动期间的完成，携Rust generation+play_until_ms回报；旧代/重复不能推进当前播放。自然单句文件EOF、真实设备/loopback、视频内置音频是否泄漏下一句仍需独立证据，当前external-track元数据不证明声音不泄漏。最大误差门不能由P95或旧项目39句数据替代。

Android05c实际截图已取得（归档目录见ANDROID_VALIDATION），视频区仍黑，不能把平台截图握手当可见视频通过；后续工具补原生renderer/codec属性。新增prepare夹具在设置测试刻意清空profiles后未重新配置，故晚期导入失败；已显式恢复隔离fixture再导入，并记录导入/prepare notice及raw_text校验，尚待05d实跑。05c四档/设置重启/密钥/日安排/修订保留等分项通过，完整新增链未通过。

05d完整构建/安装已运行（cff513b，归档 `20261017T103950Z-ef70bddd3bbc`）：模拟器专用mediacodec_embed确已选中，vid=no且原MPEG-4视频仍黑；未记渲染修复。八次终态音频误差均100ms；空音轨时pause=no虽然时钟稳定，状态隔离仍失败。工具在这个门中止，后半prepare/diff/采纳未执行。05e将保留错误并显式共享pause后继续后半链，新增debug/track-list及同源H.264独立对照；不把新编码成功覆盖旧编码失败。共享generation/Clock/Ended尚未接线，旧Tick竞态另批解决。

05e完整构建55.7s，固定5c9ac0c，实际安装SHA565beea6…cce951（137,735,417字节）。mpv debug确认MPEG-4 MediaCodec不支持该profile，软件yuv420p又不兼容mediacodec_embed，因此video chain失败；原黑屏证据保留。新prepare真实导入/翻译成功，但三词删一词超过共享20%改动率，正确回退无diff，工具拒收。已将下一轮夹具改成八词删一词，不修改生产规则；采纳/导出/H.264尚未执行。原始响应、SQLite/outbox、日志与图在 `target/android-workspace-proof/20261017T105038Z-e629ff30a911`。当前controller已由root原子settings批交回，Clock/Ended接线待本链收证后独立实现。

05f已到completed_at（完整27.3s，APK90ce9784…a32bb2，归档 `20261017T105441Z-4cd216ef9e09`）。H.264独立真实ADB图已查看清晰彩条，vid1/h264/mediacodec/embed；原MPEG-4继续黑屏。真实prepare包含2rewrite/1独立verify/2translate，实际采纳按钮保留raw、clean只删um；共享JSON写盘核对、TXT及既有学习/设置项通过。报告仍仅3个已知errors：八次100ms、MPEG-4轨禁用、空音轨pause=no/543稳定；不得写成全通过。新增两个scenario独立try，原始失败门保留。下一批Clock/Ended接线后需真实最新DLL/Android包复测，不能从Rust回归直接推断平台竞态已修。

## Clock/Ended 接线批（原生验证尚未收口）

设备事件携固定material_id/generation；读取audio-pts前捕获本地apply epoch，返回后检查。controller对用户动作递增epoch，await后核对当前课/代，晚返回的旧Clock、Play及跨课响应不覆盖新投影。5个Completer控制先后顺序的竞态回归与既有workspace5项，共10项通过；相关Dart静态检查无问题。空audio_path关闭设备旧代，晚旧投影不能重新打开；还需实际平台结果。

原生只执行Rust的play_until_ms，先订阅completed再open，keep-open/end不含Dart句界判断；EOF核对当前代、原生end与seeking状态后回报Ended。回报范围不是实际扬声器时钟。1/5/20ms启动完成独立场景已加，运行结果另列，不提前认通过。

Windows06首次完整构建因并行storage新模块尚未落文件失败（日志保留）；模块check稳定后06b完整构建79.1s成功，固定实际DLL运行。`target/windows-native-proof-06b/native_validation.json`收到8个正确400ms代际Ended进入共享暂停，但终态audio-pts不可读，明确NFR未证。AB收到4个新代200ms Ended，真实时钟却0次回跳/最大0ms，严格失败；未跑到后半/超短场景。日志已有pause=false，不能只归因漏play。薄层追加新代/显式seek先pause、seeking=no屏障再显式play，下一轮06c尚待实测；不改Core句界或测试专用buffer。

06c完整构建81.1s，DLL SHA-256 `469c53b1fa6eea4873b9f2a0d0976d75407e172a5c3e1b4733ad5af014bccea1`；`target/windows-native-proof-06c`保留真实报告。400/200ms各次arm时eof=no，AB仍0次回跳/最大0ms，不能怪旧EOF即刻推进。真实边界clean换轨、书签/听写/四档/设置执行后，隐藏Texture时seeking强等待超时，未完成null/超短。该强等待已移除，不能作为产品依赖。

经根代理确认，**nativeRanges当前为显式实验且默认关闭**，生产保留正常AB路径与始终启用的Clock代际/响应epoch保护。工具仅`--dart-define=LINEWISE_NATIVE_RANGES=true`开启范围实验，默认报告超短场景跳过原因，不伪称已跑。Core/Ended协议保留，范围方案与物理精度均未解决。设备null投影还立即通知controller使所有在途响应epoch失效；新6个竞态（含Rust已推进代仍不能重开）+既有workspace5项，共11项终态通过。当前生产配置的真实06d尚待运行，Android新Clock包亦未验证。

共享队列后续接线建议（尚非冻结协议）：Android decode/Whisper发生在Rust导入前，必须新增明确AudioNative整条任务。outbox落盘后先enqueue并取得同持久job/generation的native阶段许可，Kotlin jobId绑定该身份；单worker须保留独占权直到原子PCM/raw JSON回交或取消结束，不能仅排Rust末段就声称全流程单任务。回交核验job/generation/worker许可，late结果拒绝；取消先持久化queue标志再Native cancel，后续阶段不重置同任务cancel。桌面Whisper可执行入口不能伪装AndroidJNI。当前不改队列UI，等共享协议定稿。

### 应用原生命令 broker 收批

`native_commands.dart`提供可注入PausePort与单一应用命令队列。open/audio-add/seek/rate/play/pause统一进入队列，发出前后检查epoch；旧play已发后即便返回失败，也先追加pause并读原生pause=yes，才允许下一代命令。失效观察（含EOF）不推进当前课。缓存只在确认当前代的命令响应后更新；异常/旧响应清除source/audio/rate缓存，避免拿未知原生状态当已装载。

暂停命令本身等待media_kit冷初始化有5s上限，命令响应后pause=yes确认窗400ms，两者分别计时。超时即明确NativePauseUnconfirmed并拒绝后续play，页面保留“已阻止继续播放，请重新启动应用”提示，不被泛化服务错误覆盖。超时不会取消底层Future；dispose会等仍在途pause/read真实settle后才释放native handle，可能保留至进程重启，不能声称已排空。**pause=yes只证明mpv状态，应用命令队列settle不证明声卡音频缓冲排空。**

11个broker受控轨迹测试覆盖晚play补暂停、暂停确认前阻后play、未发切轨丢弃、在途audio-add禁止后续旧seek/play、跨课open、旧EOF、晚失败、确认拒绝、冷初始化/命令不响应及超时后不能提前释放handle；另7个controller竞态/用户提示+5个workspace回归，合计23项。最新原生整包尚待06e，不能从这些受控测试认物理停止/全平台通过。

scope仅为应用适配层发出的命令；media_kit_video自身Surface回调内部的vo/vid/seek仍由依赖管理，本批没有fork其内部实现，不能说全播放器所有命令已经纳入本队列。nativeRanges继续默认关闭，AB规则只在Core，未新增clip缓存或模型。

06d完整构建59.4s成功，但原合并400ms窗口内未确认pause，被阻止后续播放；原报告 `target/windows-native-proof-06d`保留。media_kit源码证实pause先等待视频控制器初始化，日志仍在初始GL/Surface，冷初始化是当前判断；旧报告未保留首次phase，不能确证发生在command还是confirmation。该轮没有pause=no实际证据，也未进入正常学习链，不能称平台停不住。上述命令/确认分时与23项回归为后续修正，实际06e仍待运行。

暂停失败诊断另保留首次phase（command/confirmation）与总耗时；后续被阻的play复用同一失败对象，不用“已锁住”遮蔽最初原因。耗时仅为应用命令/确认诊断，非音频停止精度。对应command超时/confirmation拒绝/同一原因复用回归已加，超时和执行控制流未改变。

下一Android队列接线批待处理：NativeWorkspaceApi.cancel目前若Rust cancelCurrent在已关闭session抛错，会跳过Kotlin job取消；须确保两端都尝试取消并保留真实错误，不能因Rust先失败漏停JNI。本broker批未改该入口，不能称此风险已修。

启动恢复接缝：FFI组合根先suspended打开持久worker，controller.start在无settings.json时明确configure空profiles/routes与空secrets（不读取无引用密钥）；有文件仅configure其原值。JSON/配置加载失败不以默认值覆盖，保持本地浏览并阻新制课/旧请求重试，待设置成功修复后activate。新工作区/保存配置/坏JSON三场景启动回归通过；实际最新FFI/runtime联调仍待06e。

### Windows06e：正常AB与失效暂停通过，复查响应待定位

完整Windows debug构建67.7s，未跳过原生构建；DLL SHA256为`526112bcb7a59331984fd2748fd1647ac12d793a6cdcf0df1c4a5b3f27faba9d`，归档`target/windows-native-proof-06e`。本轮默认关闭nativeRanges，冷启动broker未报暂停确认失败；实际1.25x、AB两次回跳/最大205ms、句边界外部clean音轨、书签重启、听写/四档及安全存储/设置重启已执行。失效空音轨原生pause=yes，audio-pts在300ms和480ms均60ms，后段增量0；此为软件状态/时钟证据，不是扬声器已静默的物理证明。

句末最终audio-pts误差`90/80/80/80/80/80/80/80ms`，其中90ms超过80ms硬门，50ms目标未达。即时误差`21/7/7/9/11/7/4/8ms`不代替终态。300→480ms位置差均0。报告保留精度失败，不能称整轮通过。

随后“练习后还原产生修订”的客户端断言失败，completed_at未写，后续文稿采纳/导出/阅读稿场景未跑。只读核查SQLite发现原UUID`01a149ad-ae3c-7445-be59-f7dbc89a86f1`的730字节CourseView响应及新修订`018d920cbe239c26e93290f0fa482f45d532df0805c769038d43b93c7e658741`已经保存，旧课程7条练习仍在；客户端仍停旧id且该请求留在outbox。**不能将此断言等同后端未提交，也不能把fixtureCalls=0当未派发证明。** 原工作区/UUID/结果均保留，没有自动重试或清journal。

工具单独增加api_write与outbox_finish的started/returned/error/stack观测及复查后notice/pending IDs，仅记合成夹具请求的route/UUID，不保存凭据或原始请求正文；不修改业务处理或重试行为。定向Flutter analyze终态无问题，下一全新工作区运行才可定位真实异常层。原06e证据不覆盖。

队列界面下一批顺序已由根代理确认：先完成06f定位，再同步接Windows字幕/TXT/Prepare的持久入队ACK与完成分离、快照/查询、按原request_id与expected_revision取消/明确恢复。持久ACK只表示已接收，不表示课程完成；新出站队列意图与旧“等待业务结果”的日志必须区分，旧记录保留原语义，不能统一在ACK时finish。页面展示Rust任务投影，不从错误文本猜重试许可，不把晚完成结果自动覆盖当前所选课程。Android JNI仍按当前路径运行并明确待NativeStage整链许可，不能把最后import入队当全流程单active完成；本诊断批没有实现上述队列UI。

### Windows06f定位与完成收条修复

06f完整Windowsdebug构建72.1s，DLL SHA256=`cc7aaca5f520d895528c15fc8d37a3a1915eb4265cc3f636191c9dc4f4bfa5f3`。新工作区`target/windows-native-proof-06f`保留api_write/outbox_finish观测：复查UUID`01a149ba-3170-7faf-9f02-9c26796b11e3`已由API成功返回新修订`5c20e91c47aef321ddb9167607c7d472acad7b2d2d1947b7b9d1afe8eaad49b8`，随后RequestOutbox.finish删除原JSON遇Windows PathAccessException errno32（文件被占用），cleanup异常挡住controller赋值。占用者未确认；不能凭此断定一定是本应用扫描，也不是Rust取消/响应丢失。原UUID/日志/结果未改或重派。终态音频误差80/90/80/70/80/80/70/70ms，最大90ms仍失败，后半场景未运行。

修复使同一目录的多个RequestOutbox实例共享IO串行门；完成响应先保存独立`.ack`收条（原request身份与结果、临时写flush后原子发布），再尝试删除intent。cleanup失败独立保留为“已完成、记录待整理”，controller照常采用已确认结果；过期retry先读同UUID收条，不再调用业务API。重启读取已发布收条时将其与未知intent区分，进度页提供只整理文件的动作。收条发布自身失败则明确标记本进程已知结果、持久化未确认，提示保持应用打开；不能声称此时重启安全。未知intent不删除，原日志语义不变，不复制Rust业务幂等或把完成收条当新的业务去重规则。

成功cleanup后立即释放完整result；已不在pending/未清理收条中的旧界面动作只刷新，不重派。目录共享门通过WeakReference关联仍存活的outbox，不静态永久保留每次CourseView或播放保存响应；没有添加产品容量阈值。复查先应用已确认CourseView，再刷新列表；后续读取失败独立提示“文稿已保存”，不回滚课程或重派。

新增6项故障回归终态通过，含实际Windows FileShare.Read拒删除锁、独立Dart isolate从真实目录重读收条、两个实例并发扫描/finish、收条发布失败、controller采用新修订及旧retry零API、确认成功后刷新失败。与旧outbox1项/workspace5项合跑12项通过。后续全新原生整包仍须验证修复，不能用组件回归代替。

06g完整Windowsdebug构建103.1s，DLL SHA256=`17e317cc8ff1abb8c7ccdb3f1ecc01150cbf598d2239e7f600766d9b6ec1e7b1`，归档`target/windows-native-proof-06g`。实际1.25x与AB两次回跳/最大216ms通过；终态音频80/80/80/80/70/70/70/90ms仍超硬门。之后在复查前的模式场景被“pending_mode瞬时不是intensive”断言中止，未存命令前后PTS/投影，不能据此判断是产品未延后还是请求已跨边界；本轮没有跑到收条修复的原生验证，保持未完成。

工具下一轮增加Core Mode原始返回投影、命令前后audio-pts/完整投影/generation及句内可测前提；不可读时钟、已出第一句或不在播放中明确不可计量，不算通过。原pending_mode严格断言保留。独立模式场景失败先记errors，再经共享pause及原生pause=yes确认后继续书签/听写/复查，书签若另设已暂停精听状态会单独标明，不把该设置当边界换轨通过。06g报告不修改。

06h完整36.2s构建后实际到completed_at，脱敏摘要固定于`validation/windows-06h-summary.json`。DLL与06g相同（Android-only未使用jni依赖不改变Windows二进制），dirty Cargo依赖SHA另在摘要保存。复查UUID`01a149cc-fc56-74d9-9d73-073cb96b5d9b`的API与finish均returned，controller采用新修订`8ca9a6a9…fd28`；旧课保留、attach(null)重建后有效音轨断言通过。复查后瞬时另一个pending是后台save_playback，随后API/finish也returned，最终outbox目录0文件。本轮真实采纳widget callback、可见diff、raw保留/clean删um、2rewrite+1独立verify+2translate、共享JSON写盘及TXT阅读稿均完成；还原是同一controller handler直接调用，未触发实际还原widget按钮，不能把该范围扩写为三个UI按钮全部实点。六页、diff/阅读稿与独立160x90彩色原生帧已亲读。

本轮可测模式请求PTS8ms、第一句playing=true，原始Mode响应generation43/pending=intensive，后续clean真外轨及精听暂停通过；不覆盖06g未定位瞬时失败。AB两回跳/最大209ms、书签重启/听写/四档/设置/安全存储及null轨pause=yes均通过。**唯一errors仍是终态audio-pts 80/110/90/80/80/80/80/80ms，最大110ms硬门失败；不能称Windows整体验收或物理音频精度通过。** 原生范围实验仍关闭，超短测试明确跳过。随后开始Windows字幕/TXT/Prepare共享队列接线，Android整链NativeStage另批。

## Windows任务队列UI接线（原生验收待跑）

生产Windows组合根启用queueProcessing，字幕/TXT/Prepare使用新queue_import/queue_prepare出站route及receipt_kind=queueAdmission；原无字段日志默认businessResult，旧请求不迁义。入队确认清发送intent仅表示命令已持久接收，不开课程、不等待业务完成、不自动切走当前课程。未知ACK先按原UUID查询queue_get，已有记录不再读取可能删除的源或重新接收；无记录才传输同UUID/时间/原payload的共享ProcessingCommand。原生取消重置不参与队列提交，任务取消/恢复归Rust队列所有。

进度页展示queue_snapshot，按Rust allowed_actions数组显示停止/继续原任务，只传原request_id+expected_revision；冲突后刷新，不推断安全重发，也不在Dart复刻FIFO/生命周期许可表。控制旁路不受另一App读取的busy门阻塞。结果由用户明确打开，才查询队列保存的material_id和共享课程；快照晚返回有epoch保护，普通无变化轮询不反复重建页面。启动先展示ready/队列并开始旁路轮询，本地资料列表可在后台等待长任务App锁，读取失败不捏造列表或阻进度。

新8项queue回归覆盖两次ACK/旧课程保留、源删除后的原UUID只读恢复、字幕实际字节/TXT配置/Prepare传输、旧日志业务结果语义、受阻App读期间CAS取消/无冲突重试、恢复启动、乱序快照及真实widget按allowed_actions触发；与既有完成日志/启动/学习回归合跑23项终态通过，相关9文件analyze无问题。尚未把受控测试视为真实队列整包通过。下一Windows工具独立验证首任务HTTP夹具被闸住时第二ACK、排队项实际停止按钮零第二派发、完成后实际打开结果与Prepare/TXT，并真正调用绑定原第一句的还原widget按钮；实际resume/跨进程恢复与Android NativeStage/前台服务仍另验。

06i完整116.1s构建（HEAD020e018，tracked source干净，root未挂native_stage草稿不参与）后实际run到completed_at，但仍失败，归档`target/windows-native-proof-06i`。真实还原widget key绑定原第一句并执行，修订`24c82de7…2707d`/旧课保留/音轨重建、真实采纳callback/diff/导出均到；8次终态80/90/90/80/80/80/80/70ms仍未达音频硬门。

新queue场景错误地在旧FFI session未close时请求打开另一DB；FFI正确拒绝，controller ready=false，工具未先校验ready仍继续调用，因此不能称fresh queue workspace通过。该旧session下确有first ACK20ms、首Active/第二Queued、真实取消按钮、首完成后第二仍Cancelled且HTTP分组总1、显式打开结果；后续prepare按钮因ready=false被禁用，工具严格拒收。另有widget树替换时deactivated ancestor错误，旧记录保留。下一工具修正先销毁旧树并显式close旧session，再开独立DB并断言ready/DB实际存在；FlutterError保留完整stack/context，不只异常文字。此修正尚待06j，不用它将06i改为通过，进度仍由根代理按固定检查点评估。

### Windows06j：新工作区队列与真实复查按钮

会话隔离工具修正cb50074后完整构建101.4s，DLL SHA256=`b7d2972bf6a158a7224bcc2a5a214b431ef92d1255dff294ec57d8fbc087e320`；归档`target/windows-native-proof-06j`，脱敏不可变摘要`validation/windows-06j-summary.json`。root已挂载但未提交的bootstrap native_stage.rs/lib.rs按实际SHA记录在源快照；freeze内产品编译源未变，仅未编译测试草稿有后续修改。实际run到completed_at，无FlutterError，唯一errors为终态audio-pts `70/90/80/80/70/90/90/80ms`，最大90ms仍超过80ms，不计整体验收或扬声器证明。

独立queue工作区ready=true且SQLite文件实际存在，任务序号从1开始。首字幕27ms收到入队确认，HTTP分组响应被闸住时第二字幕仍可入队；实际停止按钮取消第二项，首任务完成后第二项仍Cancelled，分组总调用保持1。ACK不打开课程，完成后实际“打开结果”按钮才打开2句课程；实际Prepare按钮触发独立任务，保存2条明确夹具译文，完成后再打开；TXT任务保存阅读稿，接收时不覆盖所选课程。两工作区最终outbox均0文件。实际resume/跨进程队列界面恢复仍未验证，Android NativeStage全链未接，不能据Windows队列通过推断。

实际还原widget回调在已有练习的原第一句执行，新修订`fe855375…855ab`返回，旧课仍在且library同时列出两版，attach(null)按新id复用raw媒体。独立真实采纳widget回调、可见diff、原文/无据标记保留、共享JSON写盘和TXT阅读稿均完成；use_clean按钮未调用，导出未经过系统另存选择器。queue/review-diff截图已亲读，页面Texture仍遮蔽并另存真实原生彩色视频帧。旧06i/06g失败证据保留。

截图另发现Rust queue_depth只计排队项，旧“项待完成”在Active且无Queued时易误导。本批仅将标签改为“项排队中”，不在Dart另算业务计数；该文字调整不属于06j固定二进制，后续构建再显示。

06j还原的补充只读证据位于`validation/windows-06j-restored-response.json`：使用SQLite只读连接取原UUID已保存的idempotency_keys.result，没有发送或重放业务命令。新修订首句restored=true，raw_text与clean_text均为hello world；sentence_choices同句restored=true。此为持久响应/选择的独立核验，不补改旧原生报告。

### 下一Windows恢复与NFR口径

用户新裁定已由ADR-CODEX-03与09落实：`engine_boundary_v2`为原生pause确认后立即audio-pts快照绝对偏差≤30ms，原生范围路径、N≥30取最大值且冷热分列；物理输出/drain一次环回仅诊断。旧06j及以前的80ms报告/结论保持不可变。新业务runner继续存8次旧终态样本并显式标记`legacy_terminal_audio_pts_v1`诊断，不再以已被替代的80ms门使新业务run失败；同时明确新30ms指标not_measured，不据此称播放NFR通过。独立冷热各30的原生范围probe后续执行，EOF空时钟不可填0或用time-pos替代。

工具追加两项真实恢复场景（尚待整包运行）：同一已关闭loopback端口配置下由真实HTTP adapter产生provider_not_sent/AwaitingRetry，之后只启动同端口服务、不改任务配置，实际继续按钮仍用原UUID，响应闸住时截图Active，再完成并实际打开结果，要求仅1次已到达业务请求。第二项真实收到HTTP503后保留Ambiguous/NeedsManual，服务改成功响应也不构成重派授权；实际继续原任务仍须由共享audit拒绝重派，原UUID/失败/状态保留且HTTP到达计数不增加。各场景独立catch留证，截图将目标任务滚入可视区；既有Prepare/TXT/取消场景保留。本批不声称持久job stage进度、跨进程UI恢复或Android整链已通过。

06k完整Windows构建105.6s，DLL SHA256=`994db1df77414494fa3225d41c2efb62a49f2587ab16cf5ca191d499e91fbaf5`，归档`target/windows-native-proof-06k`/不可变脱敏摘要`validation/windows-06k-summary.json`。真实NotSent正例通过：原UUID`01a149fc-401b-7823-bb96-120010fefb7e`由连接拒绝进入AwaitingRetry（failure.kind=retryable/code=provider_not_sent），同端口服务启动后实际继续按钮使generation1→2、revision2→3 Active→4 Completed，仅1次真正收到HTTP业务请求；实际打开结果得到已保存的2句课程。失败/运行/完成3张真实页面截图已亲读。

唯一errors为Ambiguous负例未达到预期NeedsManual：UUID`01a149fc-5032-746c-b340-49f17484b641`的真实503产生failure.kind=ambiguous/code=dispatch_ambiguous，却停在AwaitingRetry。工具等待超时，**尚未执行负例继续按钮，不能称原UUID零重派已通过**。root核实storage.fail把除Manual外包括Ambiguous都归RetryableFailure，归类修复交共享Rust owner；不在Dart绕开或修改旧06k工作区。后续工具按真实failure.kind与共享停态留证，修正后仍实际测试同UUID继续及HTTP计数；UI将明确呈现“结果未知，需核对原任务”，动作许可仍只认Rust allowed_actions。media实体ARM构建冻结期间不修改其参与的Flutter源。

本轮既有字幕/Prepare/TXT/排队取消仍通过，无FlutterError；新引擎指标engine_boundary_v2明确not_measured。8次旧终态audio-pts诊断仅随报告保存，不再作已替代80ms门，旧06j及以前的失败记录仍保持。不能据NotSent恢复单项增加整项进度页stage验收，也不能据新业务运行未触发旧门宣称播放精度通过。

独立`tool/pause_boundary_validation.dart`已准备，产品main不引入；定向analyze终态无问题（6.5s），尚未完整构建或运行。现有onPause观察点先确认broker已停、未seek，工具重新读一次原生pause=yes后立即读audio-pts，确认来源/UTC/单调时刻/取样延迟与耗时/原始属性/同代Rust目标分别记；旧hook预读值不用于v2。原生范围启用，fresh handle冷路径与同handle热路径各30次，空值/无同代证据/超时保留不可计量，后300/480ms仅诊断。执行与一次环回捕获的待办见`PAUSE_VALIDATION.md`；数字loopback tap与实际物理输出严格分开，未完成环回不能把旧70–90ms解释写成已验证drain。本工具不修改产品默认buffer/AB/范围开关。

06l准备批：Rust owner已用1a7e4f3修正Ambiguous→NeedsManual。工具现在先按failure.kind和共享停态取得原失败事实，再明确断言NeedsManual；不会只等名字超时而丢掉失败对象，也不放宽成错误AwaitingRetry可通过。HTTP接收事件在响应前立即写入proof（序号/时刻/操作/夹具响应状态），即使后续断言失败仍可看到实际503到达。进度页对ambiguous单独呈现“结果未知，需核对原任务”，实际按钮继续只按allowed_actions与原UUID/CAS处理，没有在Dart增加派发许可。工具/该文案/独立probe合计3目标analyze终态无问题（5.8s），06l实际负例尚待最新完整包，不能由共享回归推断界面零重发通过。

独立WASAPI/QPC loopback工具已写入tool，未挂产品：原生采样器MSVC `/W4`编译链接exit0（7.42s，无警告），Python编排语法通过，4项离线frame/time oracle通过（0.336s）。记录同endpoint数字捕获点、原始包/样本、暂停确认QPC与实际引擎停止不确定区间，使用已知合成信号/实测静音基线及明确阈值敏感性，负值不截0。尚未运行采样器/播放器，不声称环回或扬声器实证完成；执行与限制见PAUSE_VALIDATION。当前只完成代码与离线验证，等06l→v2→loopback独占运行窗口。


### Windows06l：原UUID真实继续正负例均通过

完整Windows debug构建102.7s，源快照HEAD679b620，参与编译的bootstrap chunk注册/源码dirty SHA逐项保存在target/windows-native-source-06l.json；media Android-only改动不属于Windows执行范围。DLL SHA256=`b2327edf7b38a643f9d1ef93986e573f5fd41b186e15ecc8c0aba9c4517cb0c8`。实际运行exit0并写completed_at（2026-10-17T13:40:59.375350Z），errors与FlutterError为空；不可变脱敏摘要validation/windows-06l-summary.json，原报告target/windows-native-proof-06l/native_validation.json。

正例UUID`01a14a18-11cf-7465-8a1c-0aa63afd6ae7`经真实连接拒绝得到provider_not_sent/AwaitingRetry，启动同端口服务且未更改入队配置，实际“继续原任务”widget callback使generation1→2、revision2→3 Active→4 Completed，再真实打开2句结果；收到业务HTTP总数严格1。负例UUID`01a14a18-2113-7d9c-855b-e5afad55693c`的真实HTTP503产生Ambiguous/NeedsManual；实际继续后仍NeedsManual、result=null、task_id不变、generation2/revision4，原任务收到HTTP总数仍严格1。两个场景收条总数2，先于响应落证；界面明确“结果未知，需核对原任务”，5张失败/运行/完成/未知保留截图均亲读。恢复许可及防重派仍由共享Rust审计/allowed_actions控制，Dart没有新增派发规则。

既有排队项真实停止、首任务完成后零第二派发、显式打开结果、Prepare/TXT均通过。此轮仍没有持久每job stage投影（stage=null），不能把单项Resume通过扩写为整个进度页事件/取消恢复检查点。8次旧终态audio-pts为90/80/80/90/80/70/80/80ms，仅legacy_terminal_audio_pts_v1诊断；engine_boundary_v2新30ms明确not_measured。旧06k分类失败和06j旧80ms失败均不改。

随后独立v2采用06l固定EXE/DLL/engine复制件+另编diagnostic Dart assets，原06l目录/资产不改，组合SHA另存runtime-manifest；此组合不计新完整包或发布验收。首assets assemble因PowerShell未quoted dotted TargetFile截断而失败，未启动运行/创建DB；quoted第二次exit0，失败日志保留。v2结果与一次数字环回均待单独收证，不从本业务run推断精度或物理drain已过。


### 新暂停口径首轮：EOF后不可计量；环回仅暂停确认代理

独立v2使用06l固定原生复制件+单独diagnostic Dart资源，实际FRB握手成功、原06l包不改，范围实验打开。cold30/hot30完整运行后exit1：全部同代Ended目标400ms及pause=yes，但即时audio-pts原始空，300/480ms仍空，两条路径均0条可计量，最大误差=null。不可变逐次摘要validation/windows-boundary-v2-01-summary.json，不能把它写成0ms通过或旧90ms失败。实际mpv v0.36.0-403-g652a1dd907，DLL d5f0694b…3a5fc；同commit官方audio-pts实现在EOF直接UNAVAILABLE，与观察吻合，后续需要终态可观测能力而非换time-pos/last-valid。

串行一次WASAPI捕获run20261017T134911Z-4901a8be1a8c，8/8数字样本/暂停确认代理分析成功、errors=[]，原件及包QPC/原始样本SHA见validation/windows-loopback-01-summary.json。未取得actual_engine_stop_QPC，精确drain定义仍未验收；数字tap未知硬件或enginecopy，也不是扬声器。factor1代理(last_nonzero−pause_confirmation)108.527–267.1823ms，阈值factor0.5/1/2中位数240.0421/196.5708/134.4925ms，敏感性大，不据单值推断固定物理排空或解释旧70–90ms全部原因。pause调用确认往返0.1066–0.2247ms不保证实际render-stop界限。未改audio-buffer或产品默认行为。

原始schema1 report的engine_stop_uncertainty_interval_ms命名过强，摘要单独纠正其仅为pause调用窗口，原件不回写；measurement_completed仅指捕获/代理分析8次成功。未来工具schema2改调用窗口字段、显式actual_engine_stop=false，并记录mpv configuration；4离线oracle复跑通过0.244s，无音频重跑。实际原报告/旧NFR报告全部不变，PROGRESS由根统一，不因上述诊断增加性能验收。


### 原生终态可观测性：固定源与受控原型

未改产品、未重编完整mpv。新tool/mpv_terminal_spike.py从实际652a1dd907固定SHA源提取函数，MSVC受控AO/时钟harness编译运行exit0，保留上游未使用prop参数C4100 warning；5反例说明短尾块playing=false时仍可有AO延迟，EOF公开属性不可用，reset清delay后helper可从0.32变0.4而真正驱动Stop还未执行，不能直接删guard伪装达标。该0.32是受控状态值，不是硬件实测。

stock DLL合法hook探针实际2场景通过（ao=null，不开设备音频）：范围keep-open EOF以及自然卸载的audio-pts和on_unload/on_after_end_file均null；事件接收QPC不等于native transition。诊断patch仅before-reset实际公式/QPC与WASAPI Stop后Reset前IAudioClock/QPC两点日志，对原字节git apply --check通过，仍未完整编译/硬件运行；AO指针尚未绑定课程代次，不是可消费终态收条。

原型与最小扩展/构建路径见TERMINAL_AUDIO_OBSERVABILITY.md，不可变摘要validation/windows-terminal-observability-01-summary.json。后续能力需要原生Stop完成+冻结设备位置/真实AO提交frame→PTS映射+同nonce原子收条；不回填边界、不用last-valid/time-pos，不改变Rust AB/选句规则。此前网页解析器压缩行号，PAUSE文档固定源锚点已纠正到command.c L798–807，旧摘要不回写。5反例/stock API原型不能计入30ms NFR或真实drain验收。
