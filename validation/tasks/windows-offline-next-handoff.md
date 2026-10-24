# Windows 原生离线接续 — 2026-10-23

2026-10-24最新收口：用户自然TXT四单元人工试听4/4通过，并明确“本期以句级收口，逐词留后续”（ADR-CODEX-14、第87条）。当前65/65仅指该明确范围，词级可靠性未提升。本文件下文为旧批次历史，旧“未试听／仅句级不能关闭原逐词项”不再作为本期排期要求；勿重跑。见validation/natural-txt-human-listening-20261024-01.json与validation/geek-six-phase-completion-audit-20261024-01.json。

- **2026-10-24 e80f5295两端正常管理补丁包已构建并验包，仍63/65。** Windows ZIP/setup实际18组件与清单一致，FFI同b51真实删除验收，正常AOT区别开发工具、GPU worker复用；Android双ABI/16KiB/原生字节及既定开发证书签名通过。未安装/发布，不代签Android删除/真人/新TXT。Windows22相关回归与真实两进程清理证据保留，TXT V2仍在独立分支698fb75待真实运行。另落实用户周剩余<20%停止及模块卡交接规则。见validation/client-management-packages-e80f5295-20261024-01.json和validation/tasks/LOW_TOKEN_HANDOFF.md。

- **2026-10-24 Windows课程真删除实际原生复验通过，仍63/65。** 固定b51dd08私库/真实FFI与MediaKit：视频320×240、音频时钟推进；经课程列表删除后课程/学习消失，受管raw/clean/视频副本三文件均不存在，课程本地pending/completed为0；原文件及另一课不变。两OS进程均正常Shell收尾并退出0，冷重开无复活、0新增合成请求。此前残留书签的原始记录保留；本轮只用本机合成文字服务，不代签模型/试听/Android删除或正常main安装包。见validation/course-removal-windows-native-20261024-02.json。

- **2026-10-24 实际课程删除后补播放位置异步收尾，仍63/65。** 私有真实FFI/MediaKit两进程已证明课程/学习删除、raw/clean/视频副本消失、原文件/另一课保留、冷重开0请求；但工具原检查未拦一条本地save_playback残留，保留原始pass及缺口事实，不算最终通过。现修复删除前排空末次书签、确认未重导后精确清未发送本地意图、迟到设备回执按代次隔离；13删除+9播放事件共22唯一案例及3文件严格分析0。加强原生工具后待重编/实测，无正式数据/模型/安装。见validation/course-removal-bookmark-fence-20261024-01.json。

- **2026-10-24 固定fd850965两端候选已构建并验包，仍63/65。** Windows ZIP/setup实际组件与摘要通过，GPU worker原字节复用；Android双ABI JNI补齐后标准APK、16KiB/原生字节/签名检查通过（开发证书）。首轮Android缺JNI的预检失败保留。两包尚未安装/发布，且不含随后已整合5c7665b的受管媒体清理及b197f26的ONNX匿名维度导入修复；不是课程删除最终验收包。新实际管理工具格式/严格分析均0，真实播放器释放与重开正在补验。见validation/client-management-packages-fd850965-20261024-01.json与validation/course-management-native-tool-20261024-01.json。

- **2026-10-24 课程删除客户端接通，仍63/65。** 独立课程列表确认删除，先落请求再暂停/串行卸载原生媒体；共享收条成功后清本地相关任务记录与诊断，清理失败单列不覆成功。旧删除retry保护主动重导的新课程；明确再次删除用新UUID，已修复completed按material绑定导致新课删不掉的问题。20唯一Flutter案例及4文件strict/format均0，既有案例按影响复用未重复跑；raw03描述label复用错误在final明确更正。课程删除端到端源码齐备，实际MediaKit文件释放/新包/安装尚待，不算真人或设备通过。见validation/course-removal-client-20261024-01.json。

- **2026-10-24 课程删除App/Runtime接线通过30项，仍63/65。** Workspace与processing共用App删除规则；永久旧收条重放保护同ID重导课程和新播放代次，事务失败不动播放。Runtime不等长App锁，短受理锁在文件清理前释放；typed Prepare关联任务须先终态。新3/既有API8/runtime18/Windows锁文件清理1共30唯一案例及App/生产Bootstrap/Headless三组strict首轮0；不新增schema，正式库不动。GUI新删除与旧重试区分另批补验，未实际MediaKit/包/安装/模型/API。见validation/course-removal-app-runtime-20261024-01.json。

- **2026-10-24 课程删除core/SQLite基础通过119项，仍63/65。复用既有永久收条/UUID registry/精确清理清单，无schema升级；事务删除目标课程、同ID阅读稿、句子/译文分析/学习复习错词书签及关系边，保独立派生课程/共享缓存。相关任务须终态CAS和退出证明，旧制课/学习/播放/pub UUID精确退休；删除请求重放先读旧收条，不能删除新请求重导的课程，退休名单同收条返回。外部或归属不明媒体明确保留计数。core2/完整storage117及两包strict首轮全0；App/Runtime/GUI接线和包验收尚待，不宣告完整功能完成。见validation/course-removal-storage-20261024-01.json。**

- **2026-10-24 独立课程入口完成，固定基线仍63/65。新增课程一级页，复用原library/open/rename，课程与阅读稿分组，任务删除后仍能直接打开课程；导入页复用同组件。新键7、旧1–6及编辑保护不变，320px长名通过；并修命令面板同帧输入/回车或箭头使用旧matches而跳错页的真实时序缺陷。11唯一案例/7文件严格分析和格式通过；滚动焦点/箭头宿主等夹具首败及真实palette修复分别留痕。课程真正删除开始后端接线，未加未实现按钮；未SDK包/安装/商业账号或训练。见validation/course-library-ui-20261024-01.json。**

- **2026-10-24 任务删除客户端收尾完成，固定基线仍63/65。收到后端deleted=true才清源UUID及明确绑定的试听确认/派生请求，最小.deleted防迟到回执复活；任务卡/阻塞/旧快照同步失效。日志按request_id精确清理，保其他任务/供应商编号和用户导出；文件/日志失败只待清，冷启动复用既有marker后台续清且不挡启动。49唯一Flutter案例及严格分析/格式通过，首轮类型/测试样式问题保留。课程、学习和原文件保留；新课程删除仍未实现，新课程列表另批在接。未构建/安装或操作正式资料。见validation/task-record-deletion-client-20261024-01.json。**

- **2026-10-24 任务真删除后端完成，固定基线仍63/65。schema22使队列记录独立于共享原生/ASR证据，终态CAS及已退出证明后原子DELETE任务正文/名称/错误/自身收条，最小UUID防旧请求复活；原件共享缓存及课程/学习保留。清理持久到精确文件，补受管native输出并保护课程PCM；Windows真实独占文件失败不覆删除，冷启动续清理通过。SQLite全111及Bootstrap50共161唯一案例通过，Core/Storage/Bootstrap/Headless严格检查通过；各轮首败及修复保留。当前源码schema22，正式schema19不动；客户端日志/outbox收尾另验，未构建/安装或代签GUI。见validation/task-record-deletion-backend-20261024-01.json。**

- **2026-10-24 已确认句子的GUI生成入口通过35项，仍63/65。显示N/M和节选，确认UUID来自最新收条，失败保留原outbox身份；生成前排空试听，成功后才复用原课程打开/导航，重启重试也可打开。旧29和新6定向通过，严格分析/格式0；首轮FakeAsync实磁盘夹具、次轮懒列表查找与测试样式问题保留，修复仅测试夹具。不据此宣告真人/实际MediaKit/新模型/安装包完成。见validation/alignment-course-publication-gui-20261024-01.json。**

## 当前状态

**2026-10-24 已确认句子的共享成品生成命令通过，仍63/65。** queue_create_alignment_course复用core plan/App构造/SQLite原子发布；只读永久收条先于现文件与确认检查，首次按原Completed结果读取真实阅读稿，核报告/原PCM，再生成独立课程。原稿/任务/原件不改，无文字服务/推理；受控内部低词夹具经显式测试确认可生成、按句播放投影自然停，删外部源/模型/PCM后冷重放仍同收条且0新增执行。App4/SQLite新增lookup1/Bootstrap9共14项与四包严格检查通过，无首败。GUI生成入口在接，无真人/实际MediaKit/新模型/包/安装；真实删除仍待实现。见validation/confirmed-course-publication-20261024-01.json。

- **2026-10-23 默认重名任务跨入口完成，97项及严格检查通过。** 自动文件名以default_display_name传入，custom仍display_name，互斥且均不进业务身份；Android原picker名/outbox原UUID和旧JSON保持。Rust受理事务内分配file/file1/file2，重试/重开不改名；任务metadata优先，多个已完成任务关联同课或重命名课程也不再覆盖任务名。core5/storage29/bootstrap37/Flutter28通过；保留旧覆盖语义断言首败及最小特征encode警告，实际生产native-CTC特征strict通过，不改报告生产。无schema/新模型/API/SDK包/安装；删除仍是hidden，真实删除按用户新范围另行修复。见validation/default-job-names-20261023-01.json。

- 新增用户要求：删除任务应真实清除任务记录、诊断和无用临时文件，保留课程/学习记录及在用音频；现queue_delete仅hidden=1，尚未修复。固定65项基线之外，该缺口不得因63/65统计遗漏。句子为核心，弱首尾使用邻词/声音停顿的自动范围分支仍待接；现VAD只在strict有subtitle时执行，真实Silero资产路径已失效，尚无新声学验证。

**2026-10-23 已确认句子的派生课程基础通过32项，仍63/65。** Core9项负责当前确认/独立派生身份/明确节选覆盖；App4项保原文原范围、清空未核定词戳且无翻译清洗；SQLite19项验证课程/句子/分析/音轨与现有永久收条同事务、所选最新确认CAS、冷重放/TTL/跨操作/学过数据不覆写和注入回滚。三包all-target strict最终0，core旧测试样式首败与App文字投影测试预期首败保留。无新schema/队列/模型/API/包/真人；尚未接共享发布命令和GUI采用。用户句子优先、弱首尾结合邻词及声音停顿，已另记评估顶部；不固定扩200ms、不修改原词戳。见validation/confirmed-sentence-course-foundation-20261023-01.json。

- 最新上层批次：**2026-10-23 候选原声试听与人工确认记录接通，仍63/65。** 临时多句会话复用Rust播放状态机与既有MediaKitDevice；只开会话时核原PCM，换句不重哈希。原课原生暂停屏障、代次隔离、EOF暂停、后台/主播放/关闭排空均有受控回归；不写试听书签。用户明确勾已试听后可接受合格候选，拒绝可未试听；确认outbox固定UUID/时间，重开可查且原阅读稿/原件不变，词级verified仍false。本批99唯一案例（App6、Bootstrap41、Flutter52）及三包/7Dart文件严格检查通过；首轮旧JSON预期2败与6条Dart lint保留。无新模型/API/新包/真人试听，确认后派生课程尚未实现，#21/#33仍开放。见validation/sentence-timing-audition-confirmation-20261023-01.json。

- 最新确认基础：core8/SQLite54与strict通过；schema21只增独立确认表，永久UUID/追加顺序/原子收条已验。App/试听/GUI上层仍在开发，未代签人审；当前源码schema21，旧schema20运行证据保持原版本，正式schema19不动。见validation/sentence-timing-confirmation-storage-20261023-01.json。

- 最新报告查看批次：core纯句界候选＋共享queue_alignment_review＋GUI主动查看已接，86案例/四包strict和实际headless只读返回通过；查询不等App锁且不重推。新offline选择保存CompleteWordsV1，旧任务不升级。无试听/确认存储/派生课/新包，63/65不增。见validation/sentence-timing-review-query-20261023-01.json。

- 最新TXT入口批次：显式OfflineNativeTextFile与GUI本地英文选择已接，单一本地recipe不读文字provider；135定向案例/三包strict通过，实际headless无配置首次和删输入后冷重开0。默认旧命令/阅读稿不覆盖规则保留；无新模型/包/人审，仍63/65。见validation/offline-english-txt-entry-20261023-01.json。

- 最新第二批：显式`CompleteWordsV1`进入配置/模型绑定/Align请求；新原生报告同artifact保存，查看只读SQLite原件，删输入/模型/缓存仍可读且不重推。旧None strict/字节和收条不变；无模型/新包/人审/迁移。见`validation/ctc-native-evaluation-persistence-20261023-01.json`。
- 最新CTC批次：`evaluate_section/SectionEvaluation`与显式开发重放已验证，21 tests/strict0，无新模型。两份完整Rust词/帧/低分类同reference；context两处1ms来自旧Python浮点舍入，原比较exit1保留。本条为当时阶段记录；完整报告保存见上一条，句界采纳仍未接线，不据此关闭#21/#33。见`validation/ctc-complete-native-evidence-20261023-01.json`。
- 独立工作区：`D:/Projects/Linewise-integration-20261020`，分支`codex/native-integration-20261020`；主仓库`D:/Projects/Linewise`和已发布版本未被本批改动。
- 累计 **63/65 = 96.9%**；本轮新增关闭#63，#19/#20/#62此前已通过。发布云基线59/65未由本批改变。当前细目看`validation/releases/native-offline-current-20261022.md`。
- 最新生产修复`0fb8b4a`与原生`b6409eb`：局部零时长文字保粗块、无CTC可靠原范围继续、完整缓存严格复用，90项/两包strict0；真实75秒已复现旧7秒零宽段并完成后续/保存。新DLL e82b6e63与worker e820已用于4小时实测；仍非安装包，0.5未降低。
- 最新正常Windows候选`0e998200`：ZIP/setup与manifest在`target/geek-release`；标准main入口、新FFI f354与06真实GPU关窗版本相同、worker e820未重编，实际ZIP清单匹配，不含开发AOT或私有设置/库/日志。未安装/发布；见validation/windows-native-package-0e998200-20261023-01.json。

## 先读这些，不必重读历史快照

1. `validation/windows-gpu-cancel-recovery-20261023-01.json`：真实75秒GPU取消、进程中断、同UUID冷恢复及完整比较器通过，关闭#20。
2. `validation/offline-whisper-coarse-fallback-20261023-01.json`：0199源码及38项检查；旧v1 UUID不静默升级新v2，ASR/Align请求身份未改。
3. `validation/windows-course-continuity-package-20261023-02.json`：固定7aca包的实际组件/复制件证据。
4. `validation/windows-database-origin-correction-20261023-01.json`：真实用户数据库健康，旧缺页归因作废。
5. `validation/tasks/offline-ctc-sentence-evaluation-20261022.md`：以顶部最新裁定及两批验证为准；具体候选试听仍未确认，低词不作为可靠词位置。

## 已有成果及证据边界

- #19此前真实新GUI从空库完成GPU英文短课、保存、播放、普通退出及另OS进程重开；`validation/windows-gpu-offline-gui-import-20261022-01.json`。没有用户运行Python/PyTorch依赖。
- #20固定7aca包+已编译7a1测试壳，在75秒/3块自然素材上：取消保留2完整块，冷重开仍Cancelled、不出现Resume；另一组prefix1时杀自有进程树，Interrupted后显式Resume，只产出后缀[1,2]，原块/输入/计划/收条不变，manifest及课程完成。
- 真实恢复收条：`target/windows-gpu-offline-recovery-run-20261023-05/{execution.json,verification-final.json}`，比较器3项全通过；4个OS阶段0/0/预期-1/0，无残留原生进程。不是新人工试听、CTC成功或长任务验收。
- 已编译测试AOT来源在`target/windows-gpu-offline-recovery-run-20261022-02/developer-build.json`；后续05复用它，没有重编。当前build/Release是开发target，交付只取固定ZIP/setup。
- 前三次工具失败02/03/04保留：Windows扩展路径写法、PS自动转换时间字符串、退出后空路径竞态。05已修；不要为观察失败重启仍活的进程，不把旧失败改成成功。
- ASR局部词时间、逐句翻译、接缝保粗块、处理音轨失败原文原声同事务回退及完成提示已在7aca。见ADR-CODEX-13及对应validation；真实job11保存ASR重放全文78,711字符保留，**完整原任务续跑尚未验**。

- #62已关闭：真实4小时自然组合480块/完整课程+播放并行，另组取消保6块和四时点无worker；见`validation/windows-gpu-four-hour-and-cancel-20261023-01.json`。约891MiB工作集/1.87GiB私有提交峰值，400MB仍优化目标。

## 剩余两项，保持原范围

- #21：自然TXT真实CTC完整链；现严格对齐仍有低分拒绝，阅读稿不等于精确课程。
- #33：真实TXT对齐成品逐词/逐句播放；粗块或句级可用不能冒签词级。

## 已封存运行与当前下一步

- 最新修复facdf8c：FFI同步关闭等待移到现有后台池；真实06首次关窗及冷重开均OS退出0，无清理。观察脚本旧signal失败保留，独立核验0；原11块/派发不变，先不用再跑GPU。正常客户端0e998200已按固定源码构建并验实际组件；后续只从固定ZIP/setup取交付，build/Release不得作为版本事实来源。

- 长测03已实际运行但失败，不能重跑旧03或记为通过：原UUID `01a16834-2fe6-7fb9-8fbb-f96181df34db` 已accepted 94块/47分钟，pending94原件完整。原11块raw/receipt逐字节未变；第94块的第1个文字段时间为7.00→7.00秒，完整课/manifest未完成。见`validation/windows-gpu-long-projection-failure-20261023-01.json`。
- 观察器另有工具错误：将pending原件误当游标不一致，外层清理杀GUI，原catch未保存。C目录observer04已用真实保存现场完成5项model-free检查；下一runner须允许一个cursor处pending，先正常关闭留证，再精确清理自有进程。旧01/02/03及私库封存保留。
- 原生修复已验证并增量构建：28项NDK/平板受控测试通过（假Whisper ABI、0模型），只重编worker.cpp并链接旧库7.48秒，新worker `target/native-cuda-worker-20261023-01/Release/linewise-whisper-worker.exe` SHA `e820a19da842e272b59d3e2d9869c7933d40421510fcbb7f7ef33b5e6eee7fb7`，GPU probe通过。旧1cf5程序未覆盖。见`validation/native-session-projection-continuation-20261023-01.json`；还不是模型推理通过。
- 共享Rust与App局部投影/粗块保存/完整缓存身份修复已90项/两包strict通过，见`validation/asr-local-segment-continuity-20261023-01.json`；0fb新DLL/e820已完成真实75秒与4小时实测。新worker只给新任务；旧94块partial不得跨UUID或换引擎迁移。完成后的同源ASR缓存可在完整原件/收条/退出证据核验后复用，不许可重发未知结果。
- 用户已同意“先做CTC句级试听确认”：可靠句界候选先人工试听，确认后句级可用；内部低分词保留标记并禁逐词高亮/精确声音清洗。不可靠句界不自动采用；未获任何人工听感签收。
- 固定0fb新DLL/AOT与e820 worker已实测：target/windows-gpu-offline-long-run-20261023-04/runtime；Short与FourHour GUI/observer均0。Cancel原工具exit1/GUI主动2，唯一错误是certutil拒合法空decode.lock；取消本身/30秒资源/原生正常退出独立核验通过，原失败不改。Dart流式哈希另23项检查已修，未为工具重跑模型。勿重跑01/02/03/04旧目录。后续#63已以facdf8c新DLL/f354真实关窗与冷重开0关闭，见windows-gpu-close-reopen-20261023-01.json；CTC候选用户明确稍后试听，保持未确认。

## CTC事实：不要盲目重复旧模型实验

- 自然20.160秒首词Anyways分数0.222<0.5；同一概率的Rust/TorchAudio第一词结果一致。原Torch与ONNX前1000帧argmax差0、最大logprob差0.00216675，未发现该样本导出差异。
- 加真实前文的24.949秒对照中首词升0.796，但同后缀低词6→9；没有整体通过。原后缀PCM逐字节保留。结论与诊断入口见`validation/ctc-{natural,original-forward,context}-attribution-20261022-01.json`。
- 已存reference报告其实有完整word_evidence：natural48词/6低词，context59词/14低词；当时把整段作为1句。优先按core本地划句重映射，不新跑推理。
- 0.5仍是历史严格门槛；用户已批准先句级试听确认，但具体候选仍待用户试听；不造时间/补置信度/把句级试听当完整词级。

## 数据与运行纪律

- 正式Windows App曾按用户要求卸载，资料保留。真实桌面库schema19、5,091,328B/1243页，SHA`f02b6487426090acbb0a3afca64a4502f96eeadc6df74850a5f3fa03f8a011c8`，稳定封存复制件integrity ok/FK0，2课程/3句/11任务/20原件/62checkpoint。
- Codex MSIX可把Roaming映射到LocalCache；普通提权/ShellExecute不保证真实桌面路径。确需查正式路径时复用既有Explorer FindWindowSW桌面代理并验证resolved来源。旧79页副本/WAL来源不代表用户数据丢失；不要清库、恢复残缺candidate、删WAL或自动重发未知任务。
- 本树schema21（旧运行收条仍各标原schema20）；只用私有复制件/空库，不能静默迁移正式schema19或覆盖安装。设置保留是本地用户资料，不是安装包内置key。
- 模型实验默认空闲3.5GiB、单模型串行；本轮75秒结束且所有阶段均高于门槛。后续不据此前短样本授权降低长课门槛。
- 不同模型服务身份固定进任务；功能页不重复验证服务，保存设置才检查且失败仍保存并逐项红字。产品不做上传前费用提示/检查。

## 复用构建资产

- 当前CUDA worker：`target/native-cuda-worker-20261023-01/Release/linewise-whisper-worker.exe`，SHA`e820a19da842e272b59d3e2d9869c7933d40421510fcbb7f7ef33b5e6eee7fb7`，固定whisper.cpp d1be6fde/sm89；新打包入口显式传PreparedWhisperWorker/ExpectedWorkerSha256，不再冷编。旧20261022-01的1cf5程序仅留历史，不用于新任务。
- Whisper模型：`target/offline-assets-20261022-01/ggml-base-q5_1.bin`；CTC：`target/ctc-export-20261022-01/english-ls960.onnx`；ORT：`target/offline-assets-20261022-01/runtime/onnxruntime.dll`，1.22.0。
- `CARGO_HOME=D:/Rustlang/cargo`、`RUSTUP_HOME=D:/Rustlang/rustup`、`CARGO_TARGET_DIR=D:/Rustlang/rust-target`，Cargo `--offline --locked -j1`；Flutter/Pub在D:/flutter，`PUB_CACHE=D:/flutter/pub-cache`。
- C:/Users/1/Documents/OMP/working内Python/PS是开发验收辅助，不是客户端运行依赖。品牌素材`C:/Users/1/Documents/OMP/brand`不动。

## 下一批最短接线，不重读历史快照

1. TXT完全离线路由已完成：`OfflineNativeTextFile`仍使用原队列TextFile操作，本地英文recipe贯穿受理/封存/执行/App收条。默认旧接口、payload及收条字节保留。GUI显式选择和headless新方法均已接；无文字API配置可用，仍保留全局设置发布ready门，不能声称绕过所有设置发布故障。
2. App已复用`core::offline_sentences`原文范围及`SentenceStoragePolicy::PreserveEnglishSentencesV1`，长句不再二切，不翻译。未知/取消/存储错误不降级成成功；缺能力/已知失败存阅读稿，不同指纹旧稿不覆盖。下一步聚焦真实报告的候选预览/确认与派生成果，不重写本批路线。
3. 报告查看已接共享queue_alignment_review与GUI进度卡，media重映射/core纯判定只出未采纳候选。下一步接基于同一PCM的实际试听，再持久化最小人工确认及显式派生课程；不能借用清洗采纳标志。完成的ReadingDraft/粗块不能Resume改成另一成果；确认必须绑定报告SHA/PCM/原文/策略/确切句范围与UUID。
4. 用户已批准先句级试听确认，尚未确认当前开发候选。仅句级确认不能关闭#33逐词部分。旧75B失败原件无完整词，查看时绝不能补推；旧无artifact且recipe已变继续现有拒绝/降级，不硬贴旧hash。
