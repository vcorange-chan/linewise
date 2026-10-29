# OMP 开发交接记录

- **2026-10-30 Android +17同功能源码已构建、平板保资料更新，九课经USB同步，私有rc.13补齐APK。** 构建4b05364仅比Windows固定01575e48多文档，功能源码逐项一致；标准双ABI构建919.3秒，默认库名、原生输入、16KiB LOAD、ORT字节/许可文件及同证书检查通过，未重跑全工作区检查。SM-X520由code12保数据到17，安装APK与GitHub同SHA；启动570ms、冷重开646ms，九课列表、1022视频及中文、播放/暂停、选句3→4、模式切换保位置和第4句1:13自然停住通过。冷开1:13暂停、游标第5句（前句结束点），不代签真实听感。USB一次性维护事务迁入9课4997单元/4357译文、22个去重媒体约2.60GiB，平板原课程库为空，服务设置摘要未变；1006本来无译文，保原样。维护组件和外部暂存已移除，不把迁移脚本冒充产品课程导入功能。0新识别/API/模型执行；课程/密钥不上传。rc.13现四附件，Android与校验文件服务器摘要相同、Windows附件未变、仓库PRIVATE。见[交付收条](validation/android17-tablet-usb-release-20261030.json)。

- **2026-10-30 +17 Windows包已上传私有GitHub Release，旧Release/19份本地旧包已清理。** v1.0.2-rc.13固定01575e48、内部1.0.2+17，安装器/ZIP/摘要三个附件的GitHub digest与字节均同本地；仓库仍PRIVATE。删除旧rc.9 Release及三个附件，当前仅rc.13；Git标签/分支/历史保留。19份核验旧安装器/ZIP/APK已删除，观测D盘释放5.18 GiB、C盘0.52 GiB，最新包、当前安装、源码/模型/课程/密钥及旧构建日志保留。另发现12份旧测试APK；自动审批以可能仍用于回归、超出已核定19项为由拒绝删除，全部保留待用户明确授权，未绕过。见[发布及清理收条](validation/release17-github-and-cleanup-20261030.json)。

- **2026-10-30 Windows +17已保资料安装，基本流程与冷重开通过。** 固定01575e48、1.0.2+17，标准构建900秒，GPU worker复用；4主要组件与ZIP一致，安装前后8份C盘配置/凭据及当前D盘库/设置摘要不变。实际客户端4课保留，0922共473单元可重开，视频画面推进、播放/暂停响应，正常关闭2321ms，冷重开仍第440句/1:39:59暂停；两次新会话无暂停确认错误。任务4、原件145、native阶段81、发布19和全部4课materials JSON在基本检查前后不变；未运行制课、ASR/API/CTC。修复可选声学几何失败、跨批播放缓存及手动范围绑定；0922首批额外语言元数据与核对局部回退造成整窗粗块的代码已修，保存原件在内存App重放140单元/首段0–14680ms。按不重跑制课要求，用户库历史20分钟粗块未自动改写。旧首次开课暂停问题根因未证实，仅补阶段/耗时日志，本次未复现；不宣称所有设备解决。旧Release及Android保留。见[交付收条](validation/windows-business-flow-patch-20261030.json)及[定向记录](validation/reviews/business-flow-audit-20261029.md)。

- **2026-10-26 V8正文协议与有限来源重同步已接通，真实R3仍运行，未确认发布。** 新任务使用endpoint_processed_text_v8/schema2，模型只返回整句正文/对应译文及布尔尾部；程序单调证明来源与允许删除，坏候选至多向后8项寻找唯一exact原文锚点，未证明间隙保原文原声粗块，复核坏段保主处理完整句及同版译文。V7提示/严格终点解码/旧UUID冻结，ASR身份和原件不变；译文须绑定最终正文hash及来源。e2a3083/a74dc39/66760a0各阶段定向回归与相关strict通过，详情见[协议设计](docs/endpoint-text-and-local-recovery.md)。固定66760a0的真实R3复用17份ASR原件，已收到Kimi两批159/265候选及DeepSeek首批159核对；本次快照仅到首批对齐/清洗157句、既有FinalTextBounded补齐2处译文后157/157，尚未确认publication，不记整课、两端包或人工试听通过。后续实测由主代理补记，接手先读[本轮短卡](validation/tasks/HANDOFF-V8-R3-20261026.md)，不要另启一轮模型请求。

- **2026-10-26 新第三课实测暴露两处故障，已修补待+9包复测。** ElevenLabs第6块尾词599968..599968触发旧整段拒绝，原件已存但独立生产者提前退出，进度仍显示50分钟；Kimi Prompt低档默认思考不受控，首批550.651秒、32769个SSE事件、finish_reason=length、正文0字符。共享provider可信块长投影及V7 App接线保1871好词/全文和3处粗范围，不改ASR任务身份或重发已存6块；旧直接decoder/V6不升级。新增显式kimi_k26低档通过原生thinking.disabled，中档enabled，旧Prompt合同不变；ASR失败即时反馈而不取消正在处理的可用文字。13个provider/原件、19个App、11个生产者、12个推理协议、20个Flutter设置检查及相关strict/analyze通过；原实验正常关闭、已保存1批粗原稿，绝不记为整课成功。候选1.0.2+9将继续同源制课并核对全流程。见validation/course3-edge-asr-and-kimi-fixes-20261026.json。

- **2026-10-26 模型复用与V7局部回退两端候选已构建装机。** 固定0fd418ff、1.0.2+8：Windows标准包18分07秒，安装组件与ZIP一致，六项既有设置/库/凭据文件安装前后摘要一致，正式Main启动、导入/课程/设置导航、正常关闭和冷重开通过；默认库原本为0课，不声称旧课重开。Android标准包32分53秒，双ABI/16KiB/签名守门通过，同签名保数据升级SM-X520至code8，实际安装APK摘要一致、首次安装时间不变、正式Main已就绪及课程导航通过。现有rc.3发布包保留。本记录不代替新第三课、播放听感或全课程验收；接下来用户已授权新跑ElevenLabs＋Kimi＋DeepSeek并启用CTC/Silero。见validation/native-reuse-rc4-packages-20261026.json。
- **2026-10-26 本轮V7与Windows任务内模型复用源码收尾，准备1.0.2+8两端候选。** CTC/Silero显式mut API、job(owner/generation/lease)单模型组缓存、独立取消、watcher退出后释放及数字分项计时接好；局部无效派生词保其余好词/source-map/正文/MT，精确已知NotSent可选缺失降级，身份/PCM/存储/取消/Unknown仍严格。真实两短窗媒体A/B字节+完整证据相同：CTC加载16.2–16.7s/推理解码0.21–0.29s，Silero加载0.50s/观测0.009s；实际Windows端口2CTC+2VAD仅各加载1次，取消再新调用可用、释放后两模型不驻留。不是整课倍率。相关模块与严格检查通过；bootstrap整组178过/1初次失败/3忽略，失败为测试抢读后续进度提交，原测试独立跑过，修测试等待双事实后同组12通过，未改业务掩盖。模型/词时路径已有缺失补齐、同窗多句与已验证目标去重，本轮不新造合窗引擎。已回收旧测试PDB9.53GiB，包/模型/原件保留；当前rc.3/安装+7未变。两端候选构建、安装基本检查及用户新指定第三视频ElevenLabs+Kimi+DeepSeek完整流程待做，人工试听不代签。详见[整合收条](validation/native-model-job-reuse-integration-20261026.json)。
- **2026-10-26 V7连续终点、空白归属及局部来源回退已提交并完成定向回归，安装版未更新。** 新音频受理endpoint_processed_text_v7/schema2，模型只声明source_end，core推导连续起点；V6旧wire/UUID/全局provider身份保留、字幕V4不扩大。局部范围冲突拒绝相邻component，原文粗块保全；仅清洗非法不撤可靠句界，review坏段保primary正文/同版MT，good邻段可采用。26核心+1保存原件回归、providers14执行(13不同)、App/storage/bootstrap23项及实际features严格检查通过，drift24对通过。真实第二/三响应对持久课程原文离线采纳分别保208/261完全不变候选、原文覆盖完整；第一份原文含5168单元而模型末端5167，未重建历史完整wire身份，不能扩写成原任务自动升级或整课已完成。发布rc.3/安装f81不动。用户另批准CTC/Silero复用和可选声学降级，正在开发；完成本轮候选后以ElevenLabs+Kimi+DeepSeek重跑第三视频实景。见[脱敏收条](validation/local-source-recovery-20261026.json)、[新协议边界](docs/endpoint-text-and-local-recovery.md)。
- **2026-10-26 rc.3八项修正补丁已交付，两端已安装。** 固定源码f81ec577、内部1.0.2+7；144项相关定向检查、五业务包及FFI严格检查、Dart静态检查通过（另2项native/headless fixture明确未跑）。Windows标准构建18分42秒，保数据安装D:/Apps/Linewise，4主要组件同包、5份资料文件在首次启动前后安装对照全同；正常就绪、页面切换、关闭及私有Astro447单元重开/视频推进/暂停/关闭通过。Android先真实增量重建双ABI适配38秒、8静态库未重编，再构建29分18秒；SM-X520同签名install-r为code7，首次安装时间保留、读回APK同SHA、正式就绪及导入/课程页通过。四附件服务器SHA一致后发布rc.3预发布，rc.2逐项未变、源码继续PRIVATE。第三份真实实验保持取消，未重跑模型或代签本候选听感；不将本批收条扩写成所有真实服务组合通过。见[交付收条](validation/github-prerelease-v1.0.2-rc.3-20261026-01.json)及[下载说明](validation/releases/linewise-v1.0.2-rc.3.md)。
- **2026-10-26 本轮八项修正已整合，候选两端包待构建安装。** 云ASR独立生产不等文字；取消/消费错误/panic等待真实退出；Windows与云响应保留好词、局部CTC补目标、逐项静默降级；V2连续合法前缀保留并续接整个未认领尾段；最终正文译文按实际采纳角色有界补齐；文字Low/Medium显式配置，语音不加思考字段。模块回归已分别通过，最终整合检查进行中；三处冲突参数重复已修。UI进度36项及思考设置2项通过、workspace静态分析通过（初次命令中误用不存在的测试/分析路径已保留记录）。源码1.0.2+7，新GPU worker仅host重编7.62秒、CUDA探测可用，不作模型验收。第三份实验已取消，禁止续跑；当前发布rc.2保留。八项表见validation/eight-fixes-20261026.md；最终构建/安装证据补齐后再写交付完成。
- **2026-10-26 集成候选四类现场阻断已修，首课已发布294句，完整三课仍0/3。** 3005aec补V6核对JSON约束并绑定新提示身份；6319593统一CTC/Silero父身份，7143e79限定本地原件UUID+file-envelope范围；c6c47b3安全说明真实未结占用，0b393bb仅释放已取消、已退出且无发布结果的旧指纹占用，保留旧UUID/ASR/Unknown守门。对应定向回归及严格检查见[集成候选记录](validation/integrated-candidate-20261026.md)。第三UUID正常resume至gen2，复用原120块ASR及合法首批review；parent仍Active，2/3批125+169句不等于全课完成。Windows+6标准包后又更新现场DLL，含全部修复的最终两端包未完成；当前Release保留、主源码私有，不改PROGRESS勾选。整课耗时与后两课由root补证。

- **2026-10-26 V6加工稿、前后批并发与人工分合句源码整合通过，未更新安装包。** 协议3dcb519/局部容错7570e2e、人工修订582f8385已提交；联合接线在同一提交封存。新任务V6原稿引用+加工稿/删除范围/译文同对象，旧V5及UUID冻结；review n与primary n+1最多重叠一批、顺序保存、半句续接，真实SQLite/生成PCM/受控供应商6项、受理14及预算1通过。根App117项、core411及本地HTTP流式7/V6协议3通过，完整App/Bootstrap原生features all-targets严格Clippy通过。真实已存课程私有副本26→27原41表全同、343句/14复查/165信息，第二进程同；这只是迁移重开证明，非新制课。正式库/API/ASR/模型/发布未动。带mute句结构变更仍需现有重准备音频，非流式已发请求取消仍等响应或超时；模型自动下载仅登记需求，V6新真实整课/试听/两端包待验。见validation/referenced-text-and-manual-editing-integration-20261026-01.json、docs/review-handoff-and-manual-editing.md。



- **2026-10-26 核对阶段漏报与成功替代全批红标已修，未打包。** 实际0910的3主处理/3核对原件离线复核：一三批共用解包/DTO/覆盖均过；第二批唯一原文差异为句号→问号，主候选被拒、DeepSeek救回后165句被重复标红。V5核对现报告独立阶段，共用HTTP观察显示实际非流式核对模型，等待不伪装思考；累计请求计时持续显示。成功救回仅作折叠处理记录，真实粗块/缺译文等仍复查。干净整合工作树27项Rust、42项相关Flutter（分次）及严格Clippy/Dart通过；只读SQLite备份上的真实App查询得到343单元、14需复查、165信息，原始用户库及API未动。首次UI断言旧展开方式失败已改为显式展开，新测试未用导入已清。并发下一批、新加工稿协议、手动分合句仍后续，已写清用户选择及多入口边界。见validation/review-handoff-and-rescue-projection-20261026-01.json及docs/review-handoff-and-manual-editing.md。


- **2026-10-26 v1.0.2-rc.2两端包已发GitHub、电脑和平板已安装，旧发布/分支清理完成。** 固定8d76d927、1.0.2+4，Windows构建801.9秒/Android1400.7秒，4附件服务器SHA全匹配。Windows卸旧装新到D:/Apps/Linewise，10份用户库/设置/凭据安装前后同字节，正式可见就绪/既有两课/正常关闭/冷重开通过；平板同签名保数据更新、实际APK与发布一致、首次安装时间保留、正式就绪及课程页可打开，2测试组件卸载。Android课页当前为空，升级前课程数未取，不宣称旧课程内容逐项保全验收。用户最后裁定旧版全部删：旧1.0.1/rc.1 Release、1.0.0/1.0.1/rc.1标签及3过时远程分支已清；本地旧原件及完整Git bundle保留。仓库PRIVATE，主分支仅补新下载链接及能力说明，源码未合并；未混入10项旧WIP。新20分钟整课/试听仍待，不重跑ASR/API；界面已用时间是请求累计，非纯思考时长。见validation/github-prerelease-v1.0.2-rc.2-20261026-01.json及validation/releases/linewise-v1.0.2-rc.2.md。


- **2026-10-26 流式候选Windows已构建、卸旧装新并验证，Android构建中。** 固定8d76d927（58485ec功能基线）、1.0.2+4；ZIP87文件/15原生组件/正式DLL与AOT一致，默认加载器真实临时库启动通过。用户授权后备份10份数据库/设置/安全存储文件，旧Linewise卸载及新安装均exit0，安装前后这些文件全同；正式可见就绪、两门既有课程、正常关闭进程0及冷重开通过，留窗可用。OMP Desktop不属于本App，未动。两份Windows附件已上传私有GitHub rc.2草稿且服务器摘要一致，Android待完成后统一发布。用户随后要求清旧Release/分支、保留v1.0.0；当前v1.0.0仅标签，尚未删除旧发布。见validation/streaming-client-windows-update-20261026-01.json。

- **2026-10-26 新20分钟主文本流式、逐句私有保存与整批核对接线已过196项定向检查；尚未新包/整批真机。** 主处理SSE共用适配Kimi/Claude/DeepSeek/GLM/Mistral/Solar/方舟/OpenAI兼容地址，正常一窗口一次联合划句清洗及可选翻译；完整句对象/原始流片段先归当前任务私有日志，收齐后沿用全文校验、一次可选批次核对、声音对齐与同课保存，未回到逐句请求。App实际recorded派发绑定观察器及异步前批次，真实本地HTTP→App→SQLite联通通过；新流式以配置120秒作首包/空闲等待、至少15分钟总界限；取消中保全证据、实际退出后收尾。SQLite26只增表，正式purge清理流记录，旧None/30分钟不升级。两端共享组件显示模型、真实思考/正文事件、耗时与句数，阶段完成不留过期错误。真实Kimi短文稿43.436秒/10句/2.707秒首思考/40.630秒首正文、Claude合成1.316秒/1句，均全文覆盖通过；不是20分钟整课性能证据。严格Clippy及Dart静态通过。首轮夹具旧版本/30分钟假定、直接SQL删任务、误期Parsed等测试失败已修，不改生产守门。尚未构建新Windows/Android包，当前安装版未热更；见validation/twenty-minute-text-stream-20261026-01.json及docs/streaming-text-batches.md。

- **2026-10-26 Kimi实际首30分钟文稿单次测时完成：HTTP200但思考耗尽输出预算，正文为空。** 用户批准后复用当前555ASR片段/31698字符及V5提示词，kimi-k2.6非流式，未添加max_tokens/thinking参数；诊断单次最长900秒、禁止重试，实际335.906秒/首网络字节334.733秒，finish_reason=length，completion32768中reasoning32767，content为空，未得到可制课JSON。端到端97.551token/s包含等待/思考，不是纯正文速度；证明只延长App120秒不足，不能归因于客户端JSON解析。诊断parent哈希重建、key与App vault未比对，不宣称wire完全一致或所有Kimi均如此。不改App设置、不新识别；原响应只留D私有验证目录，仓库仅脱敏收条validation/kimi-app-batch-latency-20261026-01.json。

- **2026-10-26 Claude兼容请求格式修复已过79项定向检查，未打包或代签账号可用。** 用户实测HTTP400要求response_format.type=json_schema，原共用json_object在类型校验阶段被拒绝。新增显式prompt_json选项，省略该可选wire字段，仍用共用JSON提示词/原件保存/返回解包与业务校验；Rust目录提供Claude预设参数，GUI仅显式保存时采用，旧None和任务身份不升级、不自动重发。11服务检查+39HTTP+13目录+16设置页通过，providers lib严格Clippy通过；初次类型/测试宏编译失败已修，Dart空值风格提示修正后三条Claude设置路径复测通过、定向analyze无问题。不改语音接口、不新增Python运行依赖；尚未真实Claude账号请求/新两端包。见validation/claude-prompt-json-20261026-01.json。

- **2026-10-26 C盘历史项目占用补查及去重迁移完成。** 上轮仅迁最新两批，仍留早期归档；原清单确认80份历史debug PDB从D临时归到C、共8.049GiB，现无构建/调试使用，逐项核路径/大小后清除并保清单。C交付目录、历史release及1.0.0发布工作区共6.398GiB/115文件已全SHA核对迁D；26份与D已有同字节安装包共用存储，实际仅新增D1.319GiB，C旧路径以目录连接兼容，所有发布/当前包保留。当前C约392.6GiB/D约16.7GiB可用；C还留约1.75GiB其它实验、6.42GiB在用用户工作区、1.96GiB旧Python Whisper权重，另有共享Gradle5.18/PyTorch5.51，不能全归为本项目新增。未搬活跃用户库/全局Python环境、不改系统设置，避免D低于15GiB。见validation/c-drive-project-footprint-20261026-01.json及D:/Projects/Linewise-artifacts/maintenance/c-drive-audit-20261025-01。

- **2026-10-25 按用户要求两端已保数据安装最新候选，项目新增产物迁D并清理缓存。** Windows安装器exit0到D:/Apps/Linewise，实际5组件与发布包一致，408份用户文件安装前后全同；正式Main已就绪/课程页导航/正常关闭进程归0/冷重开已就绪，现留窗可用。平板install-r成功、1.0.2/code3，实际base APK SHA等于GitHub附件、首次安装时间保留，MainActivity与可见就绪屏通过。人工试听仍待，不扩大为整课新验收。已核无活跃构建及链接，清debug增量/deps实际回收22.637GiB；C仅删未发布95过渡副本与旧Cargo release缓存，三目录共12327文件迁至D:/Projects/Linewise-artifacts/working，逐文件SHA与大小匹配后删原副本，以C目录连接兼容历史引用。发布包/原件/模型/任务结果/用户资料保留；当前C约379.45/D约18.01GiB。D盘存储原则已入AGENTS；详细收条validation/client-install-and-disk-migration-20261025-01.json，实际资料D:/Projects/Linewise-artifacts/maintenance/install-cleanup-20261025-01。

- **2026-10-25 用户授权后代码与v1.0.2-rc.1预发布已同步GitHub。** 开发分支及固定4b2c0de8打包分支均已推送；候选标签指向实际构建源码4b2，程序内部1.0.2+3。Windows setup/便携ZIP、Android universal APK及SHA256SUMS共4附件已上传，GitHub服务器SHA256与本地逐项一致后才由草稿转预发布。v1.0.1仍为稳定最新版，master和PRIVATE可见性保持，不含10项旧未提交WIP。发布说明明确最终可见GUI/基本操作复测和新531单元人工试听待完成，不把预发布当作验收签收。见validation/github-prerelease-v1.0.2-rc.1-20261025-01.json及validation/releases/linewise-v1.0.2-rc.1.md；下载：https://github.com/vcorange-chan/linewise/releases/tag/v1.0.2-rc.1 。

- **2026-10-25 4b2c0de8两端最终候选已生成并验包，最终可见GUI/人工试听待继续。** 正式main、1.0.2+3：Windows标准构建605.823秒，安装器/ZIP实际摘要与清单一致，解压后15原生组件逐一比对，默认loader及Unicode/持久命令重放2项通过；GPU worker复用、无新识别/API。Android标准双ABI包及新JNI/16KiB/签名通过，已保数据安装并完成22词CTC真机组件；详见其独立收条。窗口控制收到physical Esc后停止，没有改用其他桌面操控；因此最终版本可见启动/基本UI与新531单元人工试听仍待。C盘已备独立试听客户端及私库，不重跑模型、不改正式资料。所有包来自干净独立candidate，已发布v1.0.1未改、未push/release。见validation/thirty-minute-client-packages-4b2c0de8-20261025-01.json。

- **2026-10-25 Android可选CTC与共享锚点备用接线、正式APK和真机组件通过。** 固定4b2c0de8双ABI正式候选1.0.2+3已保数据升级SM-X520，首次安装时间不变；Dart/Bootstrap/Storage/JNI复用共用V5规则，CTC配置不改变ASR身份，旧None不升级。6558ms真实StageRunner→JNI→ORT返回22完整词/strict aligned/实际退出，同Windows既有row45所有词起止毫秒一致，模型/PCM未改，无新ASR/API。首个Kotlin测试受release压缩影响在推理前失败，已用独立Java组件工具修复，未改正式APK或压缩设置。仅为组件证据，正式Android队列整课和本候选GUI/人工试听不代签；本机Whisper仍先识别再文字批处理。Windows最终包正在独立构建，已发布v1.0.1保留。见validation/android-complete-words-release-java-device-20261025-01.json及ADR-CODEX-24。

- **2026-10-25 30分钟业务批次＋有界锚点备用的Astro真实整课和冷重开通过。** 固定50dbd3aa新release headless复用154块Whisper原件，DeepSeek思考模式真实3次联合请求、3/3同课发布、531单元/531译文、无补译或输出截断；754.344秒包含新文字和55次局部CTC，不含新识别，不作受控提速结论。7条真实备用链追加8次；其中一条发生第二轮文本/声音双收窄，2条最终保留句界，其余5条合在3个粗块中继续；全课37个粗块留标记。原文/译文版本/范围/原件/SQLite等30项、实际媒体3项通过，视频和原声PCM摘要/73722800样本不变，56native全stopped；真实冷重开课程可学、零新原件或识别。新EXE旧完成UUID9项重放和空缓存拒绝亦通过。仅证明共享Windows命令行实际运行，未重建GUI/两端包、未试听、未更新v1.0.1。见validation/astro-v5-thirty-minute-full-headless-20261025-01.json及validation/astro-v5-anchored-fallback-real-20261025-01.json。
- **2026-10-25 30分钟业务/大文字预算消费接线已过69项定向检查，真实目标验收待跑。** 新V5 AudioSource/Pcm/Native受理冻结business_batch_window_recipe=thirty_minutes_v1与source_text_budget_recipe=thirty_minute_joint_v1，历史None不升级；Core按旧CTC→tail→fallback→business→budget统一派生，Storage同序严格核计划30分钟。App由显式预算选48k字符及大MT采用，主处理/review同window；云安全子请求完整cue汇入SourceBuffer到30分钟，再同课发布，ASR路径只由封存PCM/ASR身份/帧范围确定。原生仍30秒checkpoint，旧None回读/旧窗口保持。c34f00f预算、ac532d4身份分别已提交，消费批见validation/thirty-minute-batch-consumer-and-budget-20261025-01.json；不要把旧8dbc整课或受控90分钟当作新真实组合已验收。下一步固定源码，使用C盘新构建输出/既有编译缓存，ASR-only seed＋replay guard跑Astro真实3批并冷重开，检查实际锚点备用；旧发布包不动。

- **2026-10-25 V5共用音频装配及仅重放识别保护已过28项相关检查，真实整课待跑。** root将冻结CTC从AudioSource/Pcm接到唯一primary batch，复用整源PCM/原ASR哈希与帧契约；新CTC选择同时进入提前业务缓存和课程plan，ASR身份不变。新音频仅对显式支持source协议的adapter默认V5，旧adapter/Prepare/V1–4/旧None保持；取消与恢复包装透传能力。`LINEWISE_ASR_REPLAY_ONLY=1`在本地factory构造时冻结，新推理在模型/GPU前拒绝，完整cache可读。3媒体/身份、12受理、9旧native流、3App身份及1guard全部过，Bootstrap实际功能组合lib strict0；没有新模型/API/GUI/包结论。App基础+native适配2bebd2f、邻域锚b09e983、source核对合同46ad68b各自已有收条；对齐前可选核对App接线仍另批。真实Astro已准备C盘隔离快照/媒体与154块闭包，不拿旧完成课当新结果、不重跑ASR。见validation/semantic-v5-audio-wiring-20261025-01.json。

- **2026-10-25 手动首尾真实GUI保存/定位/播放通过，独立试听入口仍待复测；语义后对齐已立ADR23。** 固定0ac00d8新FFIe247/AOTb37a，QA04旧完成课第31句原185200..189920ms，真实点击首提前300/尾延后300后保存184900..190220，重新选句实际到184900，播放并按新190220停，原句证据时间不变；重开编辑框保值，测试后已按相反按钮保存恢复原数值，SQLite ok。11条GUI播放投影与两个UUID收条保留，无独立扬声器测量/人工试听/本轮进程冷重开；并行V4文字父仍运行，未为此重启。独立试听按钮失败由开发tool漏传试听设备工厂造成，正式组合根已有，单文件8de08a5补线待下一GUI实测，不冒称试听通过。d6ea792进度投影32检查过，旧运行程序尚未热更。CTC02已一窗54词证实可从已有原文补Now时间，具体证据803af6e；用户新裁定语义句先行、缺界局部对齐，ADR23及V5分工已冻结，不升级当前V4父/不重跑ASR。见validation/manual-boundary-real-gui-20261025-01.json。

- **2026-10-25 用户手调句首/句尾±300ms共享业务与界面已定向通过，尚未装入实机包。** 四个Workspace命令读取草稿/方向步进/整轨原声临时试听/UUID保存；overlay存现SentenceChoice可选字段，None旧字节不变、不改ASR词戳或grounded、不新schema。事务核source/sentence/choice/media，原件/译文/已学SRS保留，单调范围不fork；旧UUID不倒退新范围、删课清choice和结果。course_bounds/AB/书签/滑条实际采用，当前选句/位置/模式保留，旧Clock/EOF隔离；重叠提示不强阻。媒体0/真实末尾可钳住，跨另一端完整300ms则禁用/拒绝，不缩成1ms。7新App+1Core、29原播放回归、3库与新增test严格、Bootstrap fullfeatures check通过；配套UI71f3572的22项/静态0独立见收条。初次试听关闭测试误把Pause一次性dirty与Snapshot比较，改为前后Snapshot后通过，不改生产门。无真实库/模型/API/SDK/新包或人工试听；见validation/manual-sentence-playback-bounds-20261025-01.json与ADR-CODEX-22。

- **2026-10-25 V3实际GUI复用Astro ASR完成8/8批，两个语义错分仍开放。** 固定90fe501新FFI08c3/AOTa93c，原Whisper e820不变，正常GUI新父01a17077-eaf3-78b9-93af-7fdfec4949ec；首批33.93秒、GUI收条完成215.94秒，679单元/679译文/69质量或降级记录，71joint+7MT共78新DeepSeek快速原件、0reasoning模式。154块原件摘要86c5595a不变，全文/线性覆盖/译文源hash/媒体和SQLite全过；clean与原声同hash，未采用实质清洗。旧9+10及11..14仍碎，实际原件row126直接返回相同独立中间组，非程序二拆或carry；90/120秒接缝与旧24+25已同组，但尚未签声学听感。V3功能完成不等于句界质量通过，正在新规则身份下补通用语义正反例；原任务不升级、不重跑识别。手调UI71f3572已22tests/analyze0，Rust仍单独验证，不冒充整包。见validation/astro-joint-v3-real-course-20261025-01.json。

- **2026-10-25 句界V2与可选字段隔离V3已提交，70项定向检查通过，真实V3整课待验。** 23ef01e/588955c在有据词时间处形成输入单元，保留模型语义组，不再机械标点二拆；f8fbcdd只移除成功日志红标，未知句界仍复查。1ef350f协议45项与90fe501业务25项通过，各自strict0；V3先严格分组归属，再逐句拒绝非法清洗/关联译文并有界补译，保其他合法句和原件。V1/V2提示词/身份不升级，未知不重发。真实同输入DeepSeek快4.68秒坏script、思考59.25秒结构合法仅一窗对照；不是整课质量结论。固定90fe501验收GUI正构建，将用已有154块ASR继续，禁止重跑识别；新±300ms手动句界需求独立并行，尚未进入该GUI。见validation/batched-text-v3-core-provider-20261025-01.json、validation/batched-text-partial-v3-20261025-01.json和validation/astro-v2-thinking-comparison-20261025-01.json。

- **2026-10-25 联合批真实整课功能完成，但句界与红标质量修复仍在进行。** 固定caf513d普通GUI：新空库Astro GPU识别154块、首文字响应观测时仅28块，证明实际并行；因Kimi核对慢且返回Markdown JSON，正常停止该实验，保原件后GUI关闭可选核对，新父复用完整ASR、33.15秒首批可见、254.17秒8/8批完成。1093单元/1063译文/30缺译/109个新DeepSeek原件，原文全覆盖、所有块摘要、译文版本、原/clean同轨及SQLite检查通过；未采用实质清洗，不冒充纯全新ASR总耗时、全译文或整句质量通过。用户实听3/10/11/12音频可接受，但指出10..13续句拆碎及红标过多；当前V2有据原子+语义保组及共享红标分级并行修，旧V1/发布版不动。Kimi原件已在新27f8/956df仅离线解包成功，0新HTTP；不等于修改采纳或caf已具此修复。见validation/astro-joint-throughput-caf513d-20261025-01.json。

- **2026-10-25 v1.0.1已替换旧下载，提速改进保持独立。** 功能基线2e3f0d3，发布源a661835（仅版本/说明差异），Windows ZIP/setup及Android universal三包与SHA256SUMS已实际构建验包，远端四附件摘要逐项匹配；GitHub最新且仅余v1.0.1 Release，旧v1.0.0 Release/附件移除，但旧源码标签/本机bundle/资料备份保留，仓库仍私有。README当前下载同步，详见validation/github-release-v1.0.1-20261025-01.json。新批量文字分支903979e已过32项相关受控检查/Core协议5项，不在v1.0.1中，尚无真实服务提速或新包结论。旧Kimi换位实验C已于21:51:47Z正常取消收尾，耗时50分46.8秒、无新发布批次；下方历史“仍在运行”只代表当时状态，不可再启动旧父。154块ASR及89原件保留，见validation/astro-kimi-trial-cancelled-20261025-01.json。

- **2026-10-25 修复后Kimi/DeepSeek换位实验已由正常GUI重新受理，仍在运行，勿当作完成。** 固定162a074构建559秒，FFI7e629/AOT63af54更新，Whisper e820不变。正常设置页将Kimi同时请求数保存1并通过显式服务检查；同库正常选原Astro＋中文目标，新父01a16fb7-8725-7475-be92-54f269645a05于21:01:01.093Z受理，ASR154块摘要ee1e8a52…前后不变、无新Whisper worker，实际命中缓存。旧cancelled父/106单元0译文课保留且不计新成果。前三划句请求无原件记Ambiguous，沿已有窗口原版降级继续；已进入清洗，第一条Kimi有效Keep响应4406 completion中4363 reasoning，未公布整轮速度结论。21:09:40Z仍第一批，清洗1/104、翻译0/104，未新发布；GUI需保持运行。见validation/astro-kimi-repaired-run-start-20261025-01.json，后续只读同库gui-receipts.jsonl记录最终各阶段耗时，不重发未知请求或重跑ASR。

- **2026-10-25 换位实验两处缺陷定向修复已提交，尚待固定GUI实测。** bd7db4f核对按句隔离候选，11项/strict0；2c018da共用HTTP账号并发与429冷却、生产排队可取消，40项/strict0，新模拟服务Windows非阻塞继承导致的双panic已定位并修夹具，失败证据保留。设置页加载/保存max_concurrency，旧缺字段不补写、新服务默认1可调1–4；15项模型设置UI回归/定向分析0，架构md/html与drift23对标记通过。取消B保留154块，读证据确认文字Some1改变父/课程身份但不改变ASR缓存身份，可在同库正常新建任务复用，不改Cancelled为Active；尚未实际受理新轮，不声称已命中。D仅清无活跃构建的141旧incremental，11.854→16.034GiB，模型/发布包/近一小时缓存保留。见validation/text-account-concurrency-ui-20261025-01.json及对应模块收条。

- **2026-10-25 Kimi主处理/DeepSeek批核对真实换位实验B已中止，不能作为完成耗时比较。** 固定2e3f0d3空库正常GUI导入Astro，20:05:00.470Z受理，约2分03秒ASR完成；第91/154块时已有文字请求，证明实际识别/文字重叠。约14分33秒首批发布106单元但0译文：保存诊断确认212个HTTP429、账号并发1和Retry-After1秒；不同任务未共享账号额度/冷却。4个核对窗106候选含105非空译文，因各窗局部受保护脚本违规被整窗退回；不放宽保护，正改按可归属句隔离。正常UI停止后约20分20秒实际收尾，154块/19原件/首批课程保留、库quick_check ok；没有强杀/改库/重跑识别。见validation/astro-model-role-timing-b-interrupted-20261025-01.json；下一步修共享调度和句级采纳，再先核对ASR缓存正常复用途径。

- **2026-10-25 新整句策略/可选批核对固定2e3f0d3已构建，并实际修复Astro冷加载回0。** 新规则57Rust+62Dart、对应严格检查通过；普通文件ASR与GPU混合的新queue_audio冻结sentence_first_v1，原ASR wire不变，旧None/纯英文离线保留；字幕/一般TXT/文稿新policy未迁移。固定Windows隔离GUI构建492秒、FFI/AOT更新且GPU worker不变；两次实际冷启动分别从末句起点和已结束句末直接Play，正确停4607440/4607675，画面非首帧、不回0、不残留playing。717单元/716译文与媒体哈希不变，1466原件/154块/派发计数不增，integrity ok；旧4646失败证据保留，新收条validation/native-cold-position-gui-2e3f0d3-20261025-01.json。此为共享业务实际GUI复测，非新安装包或人工听感通过；下一步独立空库运行Kimi主处理+DeepSeek批核对并记录阶段耗时。

- **2026-10-25 AstroTutorial真实整课已完成，保留局部降级；冷重播定位另有开放缺陷。** 普通GUI从空库导入76:47原MP4，GPU Whisper154块/1372原始cue，原件与全文校验通过；同一父任务经实际错误修复/明确恢复后发布8/8批、717学习单元、716译文，1句JSON截断保原文且未重发，199单元有局部质量标记。601脚本仅Keep，未采用删词音轨；旧逐句核对未触发Kimi，不冒充新批核对。首/中/末视频可播，中段连续暂停→逐句直接续播并句末停通过自动状态观察；人工听感未代签。正常关闭/冷重开课程、分析、媒体哈希不变，1466原件/154ASR块及派发计数不增，integrity ok；但直接重播已保存末句时进度回0且选句仍717，已暂停并专项排查，不记该项通过。固定4646bb5隔离GUI，非安装包/新发布验收。见validation/astro-whisper-full-course-gui-20261025-01.json。

- **2026-10-24 v1.0.0首个正式编号极客版已上传发布，仓库按用户新决定仍私有。** GitHub Release v1.0.0为非草稿/非预发布/latest，含规范Windows安装/便携、Android universal及SHA256SUMS共4附件，远端digest逐项与本地带Logo0a8包一致，未重建；应用内部1.0.0+1，标签e87f0a0产品文件与0a8构建源码相同。最新全部代码已快进推至master，当前本地工作也回到master。用户明确要求清理后，已删2旧测试Release/8附件、6已合入远程分支及2测试标签；远端仅master/v1.0.0，提交历史不改写，本地旧包/refs及完整source bundle保留。README/配置教程/CHANGELOG与下载名已更新；真实长课/新音轨听感未代签。见validation/github-release-v1.0.0-20261024-01.json；下载https://github.com/vcorange-chan/linewise/releases/tag/v1.0.0 。

- **2026-10-24 品牌图标版0a8fbd36两端安装包已更新并验包。** Windows标准应用编译49秒、ZIP/setup全程223秒，实际EXE/安装器7尺寸图标逐资源字节匹配brand ICO；SetupIconFile对Setup/Uninstall共用，应用/卸载快捷方式及卸载列表明确引用应用图标。Android标准双ABI包125秒，实际五密度PNG/三层adaptive像素匹配、编译v26/v33资源绑定正确、显示名Linewise、签名连续及zipalign16KiB通过；两包Flutter壳Logo已在实际archive内。24项既有UI/小屏及定向分析通过，Windows FFI和Android16份非UI原生库与f34逐字节不变，不重跑业务/模型。已生成独立SHA256SUMS；新包未安装/卸载或发布到GitHub，旧包/包ID/AppId/资料路径保留。见validation/brand-icons-packages-20261024-01.json；文件Linewise-geek-*-0a8fbd36，原f34为业务验收基线。

- **2026-10-24 用户品牌图标接入：源码与24项界面/小屏检查通过，准备固定源码更新两端包。** 用户OMP/brand已完整纳入仓库brand统一来源；Windows runner、安装/卸载与快捷方式共用同一ICO；Android五密度legacy、自适应及单色主题图层；共用壳品牌标记和可见名称Linewise同步。包名/AppId/内部文件名/资料目录/签名保持，以保覆盖更新。12项资源同步检查、PowerShell安装脚本语法及格式/diff通过，安装器和实际包资源尚待构建核对，不以源码图标代替成品证明。见validation/brand-icons-source-20261024-01.json。

- **2026-10-24 本轮f34f56f6候选交付收尾完成：代码/定向自动验收、两端正常包及实际启动通过。** Windows setup/ZIP实际69文件/15原生组件与固定源码正常Release一致，包内FFI及同源码Headless制课、阶段末态、正文/静音WAV/译文和同UUID/冷重开零新增调用通过。实际Windows正式主入口由Explorer准确候选路径打开，备份真实库检查ok，两课/设置可读，旧活动任务转中断不重发，默认直接学习，滑条句中定位与选句联动、非编辑Space启动、编辑/中文IME空格豁免、正常关闭已观察；Codex环境启动失败及启动器误选旧安装路径不计通过，记录保留。Android双ABI/16KiB/组件/既定Debug证书验包、指定平板保数据覆盖更新与标准冷启动首帧通过。终态try_lock丢写已由f34修复并9项定向回归；c131983仅新增实际包协议测试，无需重打包。保持发布版/旧63候选、用户资料；本批0真厂商/模型请求、未新发GitHub Release。人工真实长课首批追加/停止关闭/新音轨听感另列，不冒签。见validation/client-candidate-f34f56f6-20261024-01.json、validation/tasks/CURRENT-GOAL-20261024.md及两份新review收条。交付目录target/geek-release，含本版本独立SHA256SUMS；下一步是用户实际使用确认，非继续扩功能。

- **2026-10-24 自动制课最终更新已接通并通过针对性整合，进入固定候选构建，Goal仍待交付/启动。** d5620d0/2ccf28e候选隔离live正文，旧Awaiting永久护栏已删；0c56da5同一事务发布正文/处理音轨，保父任务/用户修改/学习与同时间轴，47相关检查过；787f696客户端按实际媒体完成同步新投影，154相关检查过。Root媒体复用封存raw，只生成新clean，所有显式选择目标语的AudioSource/Pcm/Native入口走同父任务最终处理。真实worker在原版播放时采用处理版仍保当前句/750ms/playing/mode/rate，旧Clock无效且Snapshot仅一次seek；非分批一次任务完整rewrite/verify/MT/WAV+冷重开0调用也过；media5+batch5、生产组合全target严格及FFI/headless检查均0。未运行新模型/真厂商/正式资料，尚未构建新包，不把受控通过当实机。见validation/automatic-course-media-adoption-20261024-01.json及启动卡；下一步只固定源码→两端候选→实际组件/启动验证，不再扩功能。

- **2026-10-24 新自动前缀准备中间批已提交，Goal未完成、未换包。** 958bf5b导入目标语可选无默认；85ae03a冻结共用recipe和课程身份；174e818父任务/前缀/逐句CAS保用户修改；809b3e8复用有界整理/翻译内核、候选只录制不提前改原文原声；42df210实际601秒WAV两批首批译文先于下批ASR、追加只补邻句、播放位置/代次保留、冷重开0新调用，5项整合与全目标strict通过。ac157ed译文测量自动刷新，86003b2可选审查，默认直接学习且可主动审查当前句。App36、storage/cache25、Flutter各批98/92/130数字有重叠不相加；核心3+受理3新测试通过。剩余：所有音频父任务最终处理接线、活跃原版到处理版的一致更新、准确终态及新固定包/启动；AwaitingMediaAdoption不算完成。旧63c4f6b0候选/已发布版/用户资料不动，0真供应商/模型。D低于15GiB后仅删87个无占用旧共享PDB，释放5.930GiB至20.020；当前整合缓存/包/模型完整。见validation/inline-batch-preparation-20261024-01.json及validation/tasks/CURRENT-GOAL-20261024.md。

- **2026-10-24 新录音文件ASR分批执行已接共用队列，90项定向通过；尚未新包/长课真请求或试听。** 新Payload冻结TenMinuteOriginalV1，旧None/旧UUID不升级；Windows与Android均在既有封存PCM出口进入同课追加。下一批ASR最多1个，与当前共享整句grouping重叠；前批发布时不等下一ASR，原文原声全轨不改，cue/句ID按全局前缀稳定延伸。英文沿用既有缩写规则，尽量留末cue在下一读窗口续接，无法确认仅将对应末句标粗范围，不伪造完整句或词戳。ASR识别完成在原件保存、解码校验之后报告，上传/识别按全源音频时间，文本按已收到cue数，发布按已提交批数。真实601秒WAV+SQLite/worker、受控服务证明并发、首批可读、取消退出、原UUID跨重开未知不重发、完成课新UUID复用0识别，以及删仅测试源后冷重放；不是自然声/真供应商长课验收。清洗/翻译仍显式Prepare，本批不引入隐式目标语或额外调用；占位analysis空target需后续Prepare正常清洗的整合已单列回归。见validation/course-batch-pipeline-20261024-01.json；原发布保留。

- **2026-10-24 分批课程共享基础与独立执行上下文完成，尚非分批流水线完成。** schema25原子追加同课新句/分析/游标，保旧学习、媒体和播放状态，原件/父任务generation/全局workerterm/删除围栏验证通过；11新增存储、3播放缓存、66迁移关联与19runtime、1App隔离共100项通过。worker在短锁内冻结服务端口后释放UI App锁，长供应商等待不挡学习；取消/关闭仍传入私有执行token并等待实际退出，旧未知请求不重发。三库及生产Bootstrap严格检查通过，磁盘满/夹具旧同步假设失败已分别记录。TenMinuteOriginalV1为可信能力声明，受理冻结和实际批次调度仍待下一批，不宣称已安装或API长课通过。见validation/course-batch-append-storage-20261024-01.json及validation/processing-execution-context-20261024-01.json。

- **2026-10-24 发布后用户报告：豆包长文件停止/关闭等待，源码修复已过50项定向与严格检查，尚未进新包。** App的取消闸门原先只在派发前检查，未把任务共享信号传到豆包文件线程；现共用协作式Provider入口，上传/hash/重采样读取同一信号，接收完的终态原件优先保留，实际网络调用返回后才释放队列。真实本机TLS多包/取消/晚取消、队列停止后继、关闭join均通过；其他HTTP适配仍为原有等待语义，不冒称全厂商实时取消。用户76分47秒素材的实时节奏上传慢是另一个问题，极速文件API按用户要求先实测再接入。已通过桌面真实路径副本确认正式库schema23/integrity ok，工具重定向副本不得用于恢复；用户许可结束旧进程时该PID已不在。原发布/65项历史验收不回改，本轮回归缺陷及新批次流水另记。见 validation/doubao-file-cancellation-20261024-01.json。

- **2026-10-24 本期六阶段收口：65/65（100%，仅指用户确认的本期范围）。** 用户已逐项试听自然TXT四单元并确认首尾完整、不串句、不自行重播，最后合并两原句的粗块整段正常；窗口正常收尾、原件和基础表不变。用户随后明确“本期以句级收口，逐词留后续”，登记ADR-CODEX-14，关闭#33本期句级部分；精确词时间/逐词高亮未通过、仍关闭且留后续，不作无证100%能力承诺。a7d2c85f已在GitHub预发布，包代码及摘要不变，不重建、不覆盖安装；master仍f236f34f。实际验收限已测素材/设备与后端；Android开发证书、正常新包未覆盖正式资料、历史工具失败及依赖源码对应限制继续公开。见validation/natural-txt-human-listening-20261024-01.json和validation/geek-six-phase-completion-audit-20261024-01.json。

- **2026-10-24 用户授权的新候选已公开到GitHub预发布，仍64/65。** 发布geek-preview-20261024-a7d2c85f，固定构建源码a7d2c85f；Windows安装包/便携ZIP、Android APK及SHA256SUMS四文件均已上传，GitHub服务器SHA-256与本地已验包摘要一致。说明明确自然TXT人工试听待完成、逐词时间未核定，不以发布冒充验收通过。旧78c4d861预发布保留，master仍f236f34f，未合并或执行安装。见validation/github-prerelease-a7d2c85f-20261024-01.json及validation/releases/geek-preview-20261024-a7d2c85f.md；下载：https://github.com/vcorange-chan/linewise/releases/tag/geek-preview-20261024-a7d2c85f 。

- **2026-10-24 a7d2c85f正常两端候选已更新，自动工作收口，仍64/65（98.5%）。** 固定源码含09009aea播放错误分类修复及已通过的两端实际回归。Windows标准ZIP/setup构建210秒，实际68文件、15原生清单组件及FFI/AOT检查通过，FFI仍b8e、GPU worker仍e820、无用户Python依赖；Android标准双ABI APK增量64秒，签名/16KiB门通过，实际原生组件与b619逐字节不变，两ABI正常AOT均已更新。正常包没有安装或发布，master f236f34f及b619旧包不变，平板已恢复原78普通Main。无新增模型或供应商请求，最后人工试听私例仍未打开；句级/粗块试听留到用户方便时，未核定的词时间保持关闭，不冒充逐词通过。见validation/native-v2-client-packages-a7d2c85f-20261024-01.json；下一任务仅validation/tasks/HANDOFF-TXT-V2-LISTEN.md，不重跑模型/SDK/全量回归。

- **2026-10-24 播放误报修复及两端自动补检通过，仍64/65。** 固定09009aea：恢复性硬解日志仅作诊断，真实整文件退出仍失败，57项关联及真实缺失/损坏文件控制通过；Windows普通/扩展路径同源已归一。Android同MPEG4两条原生错误保留、软件回退后实际画面/声音时钟正常、onError为0、退出0，已保数据恢复原78普通Main。Windows四单元播放/EOF/第2句模式往返与冷重开两进程均0，暂停试听入口正常WM_CLOSE和完整native/workspace收尾0；全文/模型原件/基础表未变，无新增推理。旧隐藏窗口监督失败保留。正常两端候选将从本次收条提交后的固定源码更新，不改master或发布；自然TXT人工试听最后，词时间未核定。见validation/native-playback-failure-classification-20261024-01.json、validation/android-playback-failure-classification-20261024-01.json、validation/natural-txt-native-failure-regression-20261024-01.json及validation/natural-txt-listening-opening-close-20261024-01.json。

- **2026-10-24 本轮自动验收及b61994be正常两端候选已完成，仍64/65。** Windows ZIP/setup与Android双ABI APK标准构建、实际文件/组件摘要、正常主入口及签名/16KiB检查通过；Windows FFI同已通过自然TXT GUI的b8e、GPU worker未重编、不依赖用户Python。Android私例H264两进程实际退出0，课程/学习删除、不再共用raw/clean/视频副本消失、原文件和另一课保留、冷重开不复活，随后已保数据恢复原78普通main。原MPEG4合成样本两条解码错保留，H264对照通过不代表全部编码支持。新正常候选未安装/发布，master不变；剩余自然TXT人工试听按用户要求最后，词时间未核定。见validation/native-v2-client-packages-b61994be-20261024-01.json与validation/course-removal-android-native-20261024-01.json。

- **2026-10-24 自然TXT句级完整链自动验收通过，累计64/65=98.5%。** 真实CTC/Silero已保存的316字课堂稿，在实际Windows Shell/FFI/MediaKit中打开全文与四个播放单元（5原句、1合并粗块）；每个单元时钟推进、原生EOF及共享/原生暂停一致，第2句连续→暂停→逐句→直接播放无需换句，冷重开全文/覆盖不变。两个OS进程均实际退出0，SQLite完整性/业务基础计数/原始模型产物不变，无新增推理。关闭#21；#33的自然TXT人工试听仍按用户要求放最后，逐词时间未核定，不冒充逐词高亮通过。课程列表异步导航已修复，两入口稳定key和14项相关回归通过；旧工具时钟字符串相等误判及前轮失败保留。新正常两端包及Android管理实测仍在进行，不改已发布master。见validation/natural-txt-v2-gui-runtime-20261024-01.json与validation/course-library-context-navigation-20261024-01.json。

- **2026-10-24 真实课堂TXT V2及冷重开通过，仍63/65。** 固定698fb752源码、25秒连续课堂PCM+316字符原稿，真实CTC59词及Silero780帧完成，5原句→4播放单元（1个合并两句粗块）；原strict仍因首词低分失败，未伪造词级可靠。全文阅读稿与课程拼接逐字等于原文，原文原声无翻译；43秒、采样工作集峰值约1.00GiB。另一OS进程在私例ORT移开后同UUID重放，响应字节相同、全表计数/两份原件摘要不变，SQLite完整性通过。模型成功不等于GUI/MediaKit或人工听感，独立整合/新包待验；见validation/natural-txt-v2-runtime-20261024-01.json。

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

- **2026-10-24 已确认句子的共享成品生成命令通过，仍63/65。** queue_create_alignment_course复用core plan/App构造/SQLite原子发布；只读永久收条先于现文件与确认检查，首次按原Completed结果读取真实阅读稿，核报告/原PCM，再生成独立课程。原稿/任务/原件不改，无文字服务/推理；受控内部低词夹具经显式测试确认可生成、按句播放投影自然停，删外部源/模型/PCM后冷重放仍同收条且0新增执行。App4/SQLite新增lookup1/Bootstrap9共14项与四包严格检查通过，无首败。GUI生成入口在接，无真人/实际MediaKit/新模型/包/安装；真实删除仍待实现。见validation/confirmed-course-publication-20261024-01.json。

- **2026-10-23 默认重名任务跨入口完成，97项及严格检查通过。** 自动文件名以default_display_name传入，custom仍display_name，互斥且均不进业务身份；Android原picker名/outbox原UUID和旧JSON保持。Rust受理事务内分配file/file1/file2，重试/重开不改名；任务metadata优先，多个已完成任务关联同课或重命名课程也不再覆盖任务名。core5/storage29/bootstrap37/Flutter28通过；保留旧覆盖语义断言首败及最小特征encode警告，实际生产native-CTC特征strict通过，不改报告生产。无schema/新模型/API/SDK包/安装；删除仍是hidden，真实删除按用户新范围另行修复。见validation/default-job-names-20261023-01.json。

- **2026-10-23 已确认句子的派生课程基础通过32项，仍63/65。** Core9项负责当前确认/独立派生身份/明确节选覆盖；App4项保原文原范围、清空未核定词戳且无翻译清洗；SQLite19项验证课程/句子/分析/音轨与现有永久收条同事务、所选最新确认CAS、冷重放/TTL/跨操作/学过数据不覆写和注入回滚。三包all-target strict最终0，core旧测试样式首败与App文字投影测试预期首败保留。无新schema/队列/模型/API/包/真人；尚未接共享发布命令和GUI采用。用户句子优先、弱首尾结合邻词及声音停顿，已另记评估顶部；不固定扩200ms、不修改原词戳。见validation/confirmed-sentence-course-foundation-20261023-01.json。

- **2026-10-23 任务界面按名称定位。** 卡片副标题、队头阻塞与服务错误标题不再显示任务序号；内部UUID/顺序及厂商错误原件保留。24进度+2相关队列案例及3文件分析通过；未打包。重复默认文件名的共享受理分配仍在接线，不据UI改动宣告完整命名功能通过。见validation/task-name-labels-20261023-01.json。

- **2026-10-23 候选原声试听与人工确认记录接通，仍63/65。** 临时多句会话复用Rust播放状态机与既有MediaKitDevice；只开会话时核原PCM，换句不重哈希。原课原生暂停屏障、代次隔离、EOF暂停、后台/主播放/关闭排空均有受控回归；不写试听书签。用户明确勾已试听后可接受合格候选，拒绝可未试听；确认outbox固定UUID/时间，重开可查且原阅读稿/原件不变，词级verified仍false。本批99唯一案例（App6、Bootstrap41、Flutter52）及三包/7Dart文件严格检查通过；首轮旧JSON预期2败与6条Dart lint保留。无新模型/API/新包/真人试听，确认后派生课程尚未实现，#21/#33仍开放。见validation/sentence-timing-audition-confirmation-20261023-01.json。

- **2026-10-23 人工句界确认core/SQLite基础已验，尚未上层验收。** 独立记录精确报告/PCM/原句数组/策略/范围与用户接受或拒绝；Accept须明确listened且候选可审，词级verified恒false。只增schema21确认表，按存储序追加历史；永久UUID原收条重放，改输入/跨操作/过期后抢用均拒，确认和全局结果同事务，注入失败无半记录。core8/storage54与storage all-target strict通过；首次core样式warning保留并等价修正，无重跑已过模型。上层共享命令、试听会话与GUI仍在接线，不计功能/人审/课程采纳通过；无正式库/安装/新模型。63/65不变，见validation/sentence-timing-confirmation-storage-20261023-01.json。


- **2026-10-23 只读CTC句界候选已接双传输和GUI，仍63/65。** media复用TextPlan把完整真实词映射到core本地句范围；core纯规则保首末实际时间、内部低词与边界疑点，0.5不变，所有已采纳/已试听标志固定false。queue_alignment_review直接读独立NativeStageRepo，不等App业务锁；FFI/headless共用同一schema。Windows原生TXT进度卡可主动查看，320px长列表/失败重读不写outbox、不改课程播放；新显式offline选择同时保存CompleteWordsV1，旧pending/default不升级。86唯一案例与core/media/bootstrap/headless严格检查通过，实际headless空库只读及坏请求返回0；删源/模型/输出后同报告/原件/收条/派发不变。缩写fixture首败和Flutter假异步工具中断保留。未新模型/包/人审；尚无候选音频试听、确认持久化或派生课。见validation/sentence-timing-review-query-20261023-01.json。


- **2026-10-23 显式Windows英文TXT离线入口已接通，累计仍63/65。** App复用core本地原文范围、整句保存和既有原生对齐；新OfflineNativeTextFile使用单一本地recipe贯穿受理/文件封存/执行/收条，不受文字registry切换影响。Flutter配套素材与仅文稿入口各自显式选择，不翻译、不清洗；默认payload/旧收条字节不改。缺音频/模型及已保存已知失败保全文阅读稿，未知/取消/存储错误不伪造成功；不同指纹旧阅读稿不覆盖。135唯一案例与App/bootstrap/headless严格检查通过；实际无服务配置headless首次/冷重开0，删除外部原文后同UUID友好与共用queue入口复用同稿，原生运行提示正确。PowerShell输出收集首败、picker测试helper首败/风格问题保留。未模型/API/新包/人工签收；#21/#33仍开放。见validation/offline-english-txt-entry-20261023-01.json。


- **2026-10-23 完整原生CTC报告可显式保存/只读重开，尚非句界采纳。** CompleteWordsV1明确持久进command配置、model binding及Align请求，缺字段None保旧JSON/strict，改策略同UUID冲突。Media同分窗/单次DP收全词；报告与strict同artifact整体raw/SHA保存，App只接原strict；坏可选报告不阻断基础结果。共用查询只读SQLite原件，删模型/输入/输出缓存仍同报告/收条、0新增推理；受控strict失败仍阅读稿无媒体。Media56/默认无ORT读写5/最终strict0，core与SQLite/bootstrap定向及all-target strict0；首轮诊断f64逐位比较和次轮type_complexity失败保留。无模型/API/新包/人审/schema；63/65不增。完全离线TXT路由、候选试听确认/显式派生课程与词级播放仍待接。见validation/ctc-native-evaluation-persistence-20261023-01.json。

- **2026-10-23 完整原生CTC词证据评估已验证，未接生产采纳。** 显式evaluate_section复用同一DP/回溯，保留全部合法词与低分拒绝；旧strict首拒/成功结果、0.5不改。21项定向（新增6）/全目标strict/格式0，真实模型长测1项忽略。既存概率重放natural48词/6低、context59词/14低；词/帧/低词分类同reference，natural旧默认报告逐字节相同。原全字段比较exit1保留：context两处end_ms相差1，已证明来自Python浮点半值舍入，生产时间不改。无模型/API/打包/人工签收；63/65不增，下一批完整报告绑定原件。见validation/ctc-complete-native-evidence-20261023-01.json。

- **2026-10-23 正常Windows候选0e998200已构建并验包，未安装/发布。** 标准main界面约16秒、更新过的安装helper约63秒，Inno约83秒；Whisper e820显式复用，未跑CMake/CUDA重编。实际ZIP中FFI f354同06真实GPU关窗版本、原生清单逐件摘要同，AOT区别于开发入口，ZIP/setup摘要匹配manifest，无私有设置/库/日志。只继承已验运行证据，不称本轮安装/真实服务/新试听；累计63/65，仅TXT两项待验。并修正PROGRESS继承云基线的文档引用为主目录实际绝对路径。见validation/windows-native-package-0e998200-20261023-01.json。

- **2026-10-23 GPU真实关窗/冷重开独立核验通过，累计63/65。** facdf8c新DLL f354在实际推理/旧课播放/待保存位置中，WM_CLOSE一次后约1.28秒GUI退出0，原生/Workspace收尾完成；另一PID冷重开退出0，无自动ASR，11完整块/原件/收条/attempt/dispatch不变。启动前outbox原字节保留，播放后原保存UUID/payload完成，其他意图保留；库健康、无残留/清理。原supervisor因旧阶段signal exit1保持，独立业务与OS检查均0，不为工具重跑模型。PROGRESS正文与阶段表同步63/65，仅#21/#33待验；新正常包尚待构建，已发布版本/正式资料不动。见validation/windows-gpu-close-reopen-20261023-01.json。

- **2026-10-23 GPU中真实关窗暴露FFI阻塞等待，最小修复与受控回归通过。** 05工具Stage变量冲突在发WM_CLOSE前失败；05b真实关窗进入closeRequested，native已Stopped而待保存位置未回，30秒后GUI仍在，原失败/清理均保留。FFI保持同一Session guard和原退出证明/错误语义，只把同步shutdown/join/排空移到现有FRB后台池，不增依赖或schema。单执行器真实App待锁调用与close并发回归含在会话Suite1 passed中；该包all-target strict/格式均0。新DLL和真实关窗尚待验，不勾#63，累计62/65。见validation/windows-ffi-async-close-20261023-01.json。

- **2026-10-23 Windows打包可显式复用已验证GPU worker。** 发布入口与原生装配需同时传worker路径/SHA，只跳Whisper CMake编译，安装助手、固定源码、CUDA/ORT/CRT/许可、PE及最终包检查保留。81项受控检查exit0；首轮测试类型断言失败日志保留，尚非实际打包。见validation/windows-prepared-worker-20261023-01.json，累计62/65不变。

- **2026-10-23 GPU中直接关窗/冷重开开发验收入口完成。** long-close用真实outbox意图和未完成保存调用证明待保存位置，armed后只等待外部WM_CLOSE；分别记录原生退出、workspace收尾与OS退出，不用内部关闭冒充点击关闭。冷入口禁止受理/恢复/重试推理并核原件不变。27 tests、7项analyze及格式检查均0；首轮5条风格问题日志保留。尚未实际模型/WM_CLOSE/客户端构建，#63不勾、累计62/65不变。见validation/windows-gpu-wm-close-tool-20261023-01.json。

- **2026-10-23 真实4小时CUDA/播放并行/取消资源签收，累计62/65。** 固定0fb新DLL/e820 worker，75秒准确复现旧第94块零宽原响应，保0–12秒粗块且后两块/课程完成；4h两份不同自然课堂前缀不重复组合480块、课程/正常退出通过约316.5秒，播放持续并行。另一长源取消保6块，四时点0/5/15/30秒无worker、GUI私有约371.9→378.4MiB；4h工作集合计峰值约891MiB/私有提交1.87GiB，400MB不阻塞。原取消工具因certutil空decode.lock收尾失败保留，独立journal/终态/资源/库完整性通过；仅开发哈希改Dart流式，23 tests/analyze0，不重跑模型。正式资料/安装/发布不动，#21/#33/#63仍开放，CTC用户稍后试听。见long/cancel及dev-file-hash两份validation。

- **2026-10-23 ASR局部零时长段/无CTC粗块/完整缓存共享批次通过90项与两包strict。** 完整raw先保存，UTF8合法且可归属邻接可靠范围的零宽文字保留成最小粗块；正常成功JSON字节不变。App只降级受影响句并清空依赖词戳，缺可选CTC也可保存可靠原范围；具体原始原因持久，投影码可重建，界面仍通用粗块说明。新外层noCTC v2/CTC v3/配置文字v2，ASR请求身份不改；完整缓存核验同源模型引擎/原收条/退出后可供新outer复用，partial绝不跨UUID。01测试构造触发不可变保护及02单条lint初败均保留；90唯一案例通过，App/Bootstrap strict最终0。尚未新模型/打包/安装，不增61/65。证据validation/asr-local-segment-continuity-20261023-01.json。

- **2026-10-23 长课真实第94块零时长文字段已定位，局部连续性修复在途。** 同UUID恢复已保留94完整块/47分钟，原11块原件与收条不变；pending94已保存完整native结果但段1时间7→7秒，未出完整manifest/课程。观察器误拒合法pending导致外层清理，五项离线观察器回归已修，旧失败保留。原生28项受控测试通过，只增量编译worker.cpp约7.48秒/GPU probe通过，0模型；新worker独立版本路径、旧1cf5与任务不动。共享Rust/App尚待本批验证；不新增61/65、不装包、不动正式库。用户同意CTC句级候选先试听确认，低分词不用于逐词/精确清洗；尚未签听感。经验仅留项目文档，不写个人错题本。见两份projection相关validation及精简handoff。

- **2026-10-23 长测02保留11块，先修工具诊断并准备同UUID续推。** 真实59:58视频已生产解码，GPU保存11块/330秒，原课播放、暂停、1.25倍速实际重叠；全课未完成。AB换轮的合法原生短暂停顿可能被旧工具两端pause=no断言误判，catch未即时落盘，随后正常close的LocalCancelled又触发外层抢杀；因原始catch丢失，本次原因仍待证，不把BLANK_AUDIO词证据归罪（该块已accepted）。仅修工具暂态记录/真正推进校验、异常先落盘、观察器错误正常收尾及long-resume；19项测试通过，花括号info单独修后严格分析0。下一批封存02私库/proof后按原UUID从11块前缀续推，不重新queue_audio。见validation/windows-gpu-long-driver-20261023-03.json；61/65不变，未改生产/安装/正式库。

- **2026-10-23 长课驱动首轮在模型启动前失败并修正。** 开发壳把三句整课设成AB循环，被既有“限当前句”合法约束拒绝；实际新任务受理0、GPU推理0，GUI仍完成生产正常关闭，seed库/proof不变。仅按snapshot当前句取AB起止修工具，7项定向及fatal-infos分析0；保留原失败，不调产品规则。下一批用新02目录重新固定开发AOT，不覆盖01；见validation/windows-gpu-long-driver-20261023-02.json。61/65不变。

- **2026-10-23 长课GPU与播放并行开发驱动已补齐，尚未运行长模型。** 新long-complete/long-cancel只使用独立schema20数据库，复用只读已完成三句课媒体；原MP4走生产解码及GPU队列。完整ASR按实际PCM全帧manifest判断，课程结果另记；容器时长仅诊断，不设毫秒等值。取消后GUI保持开放，外层真实进程内存采样0/5/15/30秒逐次ACK；缺采样不记通过。定向测试及最终fatal-infos分析通过，首轮info和后续受影响补检分开留存；不把工具检查冒称长模型/四小时或资源验收。见validation/windows-gpu-long-driver-20261023-01.json。总61/65不变，未安装/发布。

- **2026-10-23 CTC句级评估复用完整旧词证据，无需新模型。** 新开发例程调用core英文划句/TextPlan，读取原概率reference完整48/59词，得到3/5候选、低词6/14、结构映射问题0；原严格失败/0.5和不同音频身份保留。按旧建议的首尾及相邻切点筛选，只有前文对照第2/3句为候选，尚未试听/采纳；自然第3句自身首尾较强但左邻弱，不自动用。3单测/2份只读生成/strict均0，原Word来源TorchAudio，未冒签完整Rust词列表一致性。未运行模型/API或改生产，句级试听采纳等待用户选择；61/65不加，见validation/ctc-saved-sentence-evaluation-20261023-01.json。

- **2026-10-23 真实GPU分块取消/崩溃冷恢复完整通过，关闭#20，累计61/65=93.8%。** 固定7aca包实际FFI/worker、7a1私有完整GUI AOT、75秒自然音频：已提交1块后取消保留2块，正常重开仍Cancelled且无Resume；另组prefix1时实际进程树中断，重开Interrupted后原UUID显式Resume，仅新增后缀[1,2]、原块/输入/计划/收条字节不变，最终manifest与课程完成。四阶段实际0/0/预期-1/0，比较器三项全过且无native残留；均高于3.5GiB，未用低内存例外。工具扩展路径/日期转写/监控退出竞态的前三次失败保留，不改产品恢复规则。历史云HTTP未知不重发与错误详情验收共同补齐#20，不代签CTC/逐词/长课/旧卡死，#21/#33/#62/#63仍开放；0199源码未入本包。见validation/windows-gpu-cancel-recovery-20261023-01.json。

- **2026-10-23 已知CTC失败只回退相关Whisper粗块，38项定向/strict通过，未打包。** 可信已保存Failed/Unsupported且无候选/声学边界时，只合并缺可靠内部切点的最小连通范围，Degraded且派生words清空；可靠其他句、ASR原文原词与原声保留。取消/未知/解析/存储/身份/无可靠估计外端仍严格。外层CTC策略v2，Whisper/Align请求不变；旧v1UUID冲突且0新调用，新v2重放不再推理。offline24/configured4/context9/bootstrap身份1与App全target严格0；首轮类型注解及次轮本地取消测试预期失败保留。不扩纯TXT或无CTC配置，7aca包未含本批，60/65不增。见validation/offline-whisper-coarse-fallback-20261023-01.json。

- **2026-10-23 真实75秒GPU取消及冷重开已观察，完整崩溃恢复仍未通过。** 固定7aca包DLL/worker与7a1测试AOT，真实GUI在已提交cursor1后取消，退出后cursor2保留、native stopped，冷重开同UUID仍Cancelled且不露Resume；原命令/计划/块原件及收条校验通过。首轮工具把Windows扩展路径误判；后轮完整比较器又因PS改写时间戳字面值拒绝，原失败均保留。崩溃实验杀晚，终止时3块已完成并进入resegment，重开NeedsManual不能证明Interrupted续推；04工具已准备修复精确日期及关键窗口遥测耗时。不勾#20/#63，60/65不变；无云/CTC/正式资料或安装。见validation/windows-gpu-cancel-recovery-partial-20261023-01.json。

- **2026-10-23 固定7acaac6f整合包已构建并核对实际组件，未安装/发布。** 包含ADR13接缝保粗块、处理音轨失败原文原声同事务回退和完成提示，前批共用词时间/翻译降级保留。标准构建0，CUDA worker复用字节；包内实际新DLL对健康快照复制件读写及连接重开1/0、8写入/8重放、integrity ok/FK0，原快照不变；ZIP无私有设置/密钥/数据库/日志。Windows产物在target/geek-release；无GPU推理/新API/正式库迁移/安装/Android新包，整课原任务续跑与GUI试听仍未验，60/65不增加。见validation/windows-course-continuity-package-20261023-02.json。

- **2026-10-23 可选音轨失败同步保原版、完成任务提示局部故障，72项定向检查通过。** 验证自持原始PCM后，原文/原声音轨引用以同一snapshot+media CAS事务回退，原文对应译文保留，修改版译文不误展示；完成回调后重读课程再写原UUID收条。完成提示仅投影当前课程受影响片段数，不改旧身份/业务结果，单项Get不受其他任务坏failure牵连，列表一次聚合。媒体27/Rust队列与API44/Flutter1、三包all-target严格和两文件分析均过；首轮待接方法E0599及API夹具状态误判失败原样保留。加已提交接缝28，本轮100项检查通过。未运行模型/API或正式资料；固定5a0354a7包未含此批，提交后统一构建，60/65不增。见validation/course-continuity-fallback-notice-20261023-01.json。

- **2026-10-23 接缝故障局部保粗块，28项定向/strict通过。** 接缝格式/insufficient/服务/未知/上下文超预算仅合并邻接合法组，持久Degraded并清空该块派生词证据，不细切；原始raw/linear词证据和其他句保留，现有fallback_reason重开可见。TXT不确定接缝保存全文阅读稿，不发后续对齐。grouping11/seams10/bounded3/text4与App全target严格检查0，取消/存储/身份/原件错误不吞、未知不重发。无模型/API/正式资料，未进新包；固定5a0354a7候选保持，待另两条同批整合后再构建，60/65不增加。见validation/seam-degradation-20261023-01.json。

- **2026-10-23 固定5a0354a7 Windows候选已构建并验证包内数据库组件，未安装/发布。** 标准构建exit0，复用CUDAworker字节；ZIP/setup与manifest在target/geek-release。含共用词时间降级和逐句翻译失败保原版。新包实际FFI DLL只打开健康用户快照复制件：2课程/3句/11任务/20原件/62checkpoint保留、8写入与8重放/正常连接重开通过，SQLite写版本3.51.3、integrity ok/FK0，原快照字节不变；ZIP无用户设置/数据库/密钥/日志。无新模型/API、正式库迁移、安装或Android新包；原任务完整续跑/GUI试听未验。ADR13剩余汇总提示/接缝/音轨同步回退与原5项离线验收保持开放，60/65不加。见validation/windows-course-continuity-package-20261023-01.json。

- **2026-10-23 单句翻译失败不再阻断原文课程，源码/定向检查通过。** 服务失败/未知/格式/空或过大译文按句保存“翻译未完成”原因并保原版，继续其他句；不写成功缓存/sourcehash，不重发未知请求，旧清洗原因保留。SQLite新连接重开/原UUID重放无新增调用；明确新请求与新文字服务可只补缺译，成功后仅移除旧翻译提示。复查页显示实际保存原因。Rust16/strict0、Flutter显示1/最终analyze0；首轮新测试unused_import已删除，失败日志保留。无schema/队列状态/桥变更、真实服务/模型/用户资料操作，未进新包，60/65不增加。队列汇总“部分未完成”、不确定划句接缝、可选音轨渲染文声同步回退仍开放，勿冒签全面容错。见validation/translation-fallback-20261023-01.json。

- **2026-10-23 跨供应商词时间降级已落地、未进新包。** core纯函数统一可靠cue内词证据，OpenAI/豆包/本机Whisper归一化复用；ElevenLabs零词用左右可靠词形成粗cue，不造时间。核心7/媒体9（4既有资源忽略）/云25（1既有私夹具忽略）与三包strict通过。首轮3个新豆包测试误用panic resolver已修空内存resolver，失败保留。第11项2,761,696B保存原件重放0，无发送/密钥/模型，14,943词转14,933cue（4粗cue）、78,711字符全文不变；同en参数归一SHAc8e251…与前次相同。新包/原UUID整任务续跑/整课完成未验；非法整句与无外锚首尾零词仍显式失败，不冒签全面容错。见validation/shared-asr-word-evidence-20261023-01.json；逐句翻译降级另批验证，60/65不增加。

- **2026-10-23 用户裁定ADR-CODEX-13：局部故障不阻断可用课程。** 先保存并交付可用成果，坏词时间/单句清洗/翻译只影响依赖能力，标明工序与影响范围；保留原文原声，不伪造定位，不自动重发未知云请求。决策02、PRD03、NFR09及专门ADR已记，现有HTML同步；23对标题/ADR漂移与新链接检查0。清洗已有按句回退；跨供应商词证据共用化、逐句翻译失败降级正在实现，接缝/可选音轨渲染阻断点已识别待单批处理。原则文档不代替代码/新包验收，60/65不增加；GPU继续后置。见validation/course-continuity-principle-20261023-01.json。

- **2026-10-23 新包DLL对真实用户库复制件读写/重开通过。** 固定3f5a8396包内DLL，健康schema19快照仅复制至私有target后迁移20；2课程/3句、11保留任务（仅1可见）、20原件/62checkpoint不变。8次独立UUID写入、正常关闭/新连接重开、8次原UUID重放均过；包内SQLite写版本3.51.3，后验integrity_check=ok/FK0，原快照字节不变。首轮误把隐藏任务计入可见列表的测试断言已修，失败证据保留；不是正式库迁移、OS/GUI冷启动或新制课验收，60/65不增加。见validation/windows-database-package-snapshot-20261023-01.json。第11项真实云响应中零时长词导致整课拒绝的修复，按用户要求扩展为跨供应商共用时间证据处理；尚未进新包，GPU继续后置。

- **2026-10-23 重要更正：真实用户数据库当前完整，旧缺页归因作废。** 经现有Explorer桌面FindWindowSW代理读取，实际Roaming主库5,091,328B/1243页/schema19，SHAf02b6487…011c8；稳定封存后副本integrity_check=ok/FK0，2课程/3句/11任务/20原件仍在。此前工具79页main解析到Codex MSIX LocalCache，不能当用户实际主库，旧WAL来源未证，勿清库/恢复残缺candidate/自动重发。普通ShellExecute与提权不足，必须核实际resolved路径和Explorer来源。源码范围未发现显式清/覆主库；安装包也不含用户设置。3f5a8396新Windows包已构建0但未安装；用户要求数据库优先，GPU测试后置。下一步新包DLL只对真实快照复制件验读写/重开，另查第11项云ASR已存证据。见windows-database-origin-correction-20261023-01.json。此前“正式库缺页/课程未恢复”段落作为当时错误归因记录保留，已被本条更正。

- **2026-10-22 已发布日志/空听写提示/worker诊断同步独立树。** 定向移植569771b、b4b5597、91c238b，保留schema20、GPU与云身份、真实工序条、坏库专用提示及模型设置红字。日志仅补坏库及七CUDA精确码；Rust31与两包严格检查0。首轮Flutter154过/1测试目录清理竞态/2跳过，补该测试关闭等待后队列42过；全app分析及格式0，失败证据保留。未构建/安装、无模型/外部API或旧库修改，60/65不加。见validation/integration-published-capabilities-20261022-01.json。下一步从固定提交出Windows包，再跑新私库与75秒GPU取消/崩溃续推。

- **2026-10-22 SQLite已升修复版，设置引导/红字与开发路径修复完成，仍未出新整包。** 精确rusqlite0.39/sys0.37/SQLite3.51.3，fallible_uint保留旧转换，144定向/三包strict过；另真实双连接checkpoint+私子进程中断/40原件核对及链接版本通过。Ark移除过期模型表、Claude兼容预设/分页、自由modelID、失败未验红字；provider13/UI24与strict/analyze过。75秒旧工具真受理后因slash字符串断言退出2，无推理/取消/恢复证明，修canonical后开发6项过，需新AOT/新根实跑；旧证据保留，#20/#63不勾。见本轮sqlite-runtime-upgrade、settings-provider-guidance、gpu-recovery-path-driver收条，60/65不加。

- **2026-10-22 用户要求卸载当前Windows已完成，未清资料。** 自带uninstaller0，后读主程序/登记/卸载器及本轮旧shortcut均移除，无重启；DB/settings哈希同，源码/模型/Ollama未动。卸载预检时正式App已退出且原WAL/SHM已不存在；早前封存完整三件仍保留。官方CLI私副本recover0得到2任务但无课程、8FK缺父、49孤立，不能替换正式库或授权重发；缺页原因未知。见windows-user-uninstall-and-recovery-20261022-01.json。下一包前须同步已发布日志/友好空听写及worker诊断，当前独立树尚缺这两项主线生产批次，不能回归掉已交付能力。
- **2026-10-22 本地坏库诊断已修源码，数据尚未恢复。** SQLite原生DatabaseCorrupt/NotADatabase→固定标记→队列storage.database_corrupt，界面明确本地资料无法读取；不再把已知坏页归为服务配置。真实坏库4+耐久3+投影5、两crate严格检查及22界面场景/分析均过，未改schema/依赖或安装，不宣告缺页修复。见validation/windows-sqlite-corruption-diagnostics-20261022-01.json。安装器自选目录/卸载入口已用原78c固定payload编译1.0.0.2，58文件SHA不变；仅新shell，不含本次新代码、未安装/发布。当前旧安装另补开始菜单正常卸载快捷方式，未执行卸载；见对应installer收条。
- **2026-10-22 安装版制课失败：已只读确认正式库缺页，尚未修复。** 用户日志的旧45000081不是新上传证明；今晚任务9未知结果后停止，任务10在stage为空时失败。原库schema19与稳定私副本均quick_check损坏，main79页/WAL宣称930页，必需旧页缺失；main-only几乎空不可作为恢复。保留main/WAL/SHM，不重发、不清库、不更新安装。SQLite3.46.0落在官方旧WAL-reset风险范围，但无本机因果证据，不归因；依赖评估和私副本恢复另行推进。见validation/windows-installed-failure-triage-20261022-01.md。此现场故障未因以往60/65而关闭。

- **2026-10-22 GPU语音与文字服务独立搭配、真实任务工序显示已过定向检查。** 新whisper_cpp_cuda_v1复用共享App/身份与文字路由，旧原文路径保留；App31、Bootstrap13及两crate严格检查过。生产进度卡片按每任务stage显示正在识别/划句/清洗等与不定条，失败/中断保留最后工序，无全局百分比串台。Flutter组合69过/1动画等待旧测试失败，修等待后唯一定向1过，七文件分析0；新增21进度场景均过。缺工序完成/保存事实不猜测，未新构建/安装、无真实Ollama验收，60/65不加。见对应两份validation收条。
- **2026-10-22 自由搭配教程与分块比较器已补齐。** 用户允许Ollama/本地文字并与ASR独立搭配；范围见validation/tasks/local-text-composition-20261022.md，README接入docs/geek-configuration-guide.md（7段PowerShell静态解析、本地链接全有效，官方控制台表）。GPU与文字服务独立选择的生产接线在途，尚无整包/实课签收；旧原文路径保留。恢复只读比较器23项过，真实开发GUI构建0后因可用3505623040B低于3.5GiB停在预检，0模型/0phase，比较器如实pending/3；见两个对应validation收条，60/65不增加。

- **2026-10-22 发布安装附件统一Linewise命名。** 用户要求的现78c4d861预发布3个exe/zip/apk附件已原ID直接改名Linewise-geek，三个内容SHA和大小不变；Release说明与SHA256SUMS同步并API回读确认，无重编/安装。独立分支后续Windows/Android输出及安装器默认显示名改Linewise；升级AppId/目录与内部helper保留兼容，历史收条/固定候选名不批量改。见validation/linewise-release-asset-rename-20261022-01.json；未合主线未发布下一版，60/65不变。

- **2026-10-22 GUI分块恢复开发工具完成定向验证，待真实GPU。** cancel-first/cancel-reopen与crash-first/crash-resume复用真实Settings/导入/原UUID按钮/FFI，仅测试target；原2项与新4项检查全过，format0、修单条花括号info后分析0。取消终态与Interrupted续推分开，崩溃保WAL、等外层精确进程树中断；ASR协议与课程质量分别记录，不把NeedsManual冒签完整课。见validation/windows-gpu-offline-recovery-tool-20261022-01.json；0e生产包/正式资料不动、60/65不加。

- **2026-10-22 多块恢复观察器已验证，真实GUI取消/崩溃待跑。** 开发脚本只读mode=ro/WAL，要求accepted收条与游标同事务提交、当前transcribe进程绑定，再向外层提供观察证据；2项实际SQLite/WAL/坏收条回归和既有已关闭GPU私库读取通过。首轮沙箱临时SQLite权限失败保留；后续0。脚本不进客户端、不取消/杀进程、不改生产协议，60/65不增加。见validation/windows-asr-recovery-observer-20261022-01.json。

- **2026-10-22 新包真实GUI离线新建/冷重开通过，累计60/65。** 固定0e27205e包DLL、6d6223d工具：空schema20私库经实际Settings模型导入/GPU确认/保存、普通确认媒体→真正GPU三句制课→播放/暂停/模式往返→正常退出，第二OS进程保留同课/媒体/三ASR产物且无新识别，两阶段退出0。只关闭#19，与既有云链组合；主目录/已发布59/65和安装不动，#20/21/33/62/63仍开放，历史试听5/5不加。文件选择器为真字节注入、非系统Dialog/人工试听/CTC/长课证明。证据validation/windows-gpu-offline-gui-import-20261022-01.json；先读validation/releases/native-offline-current-20261022.md。

- **2026-10-22 空私库GUI新建/冷重开开发工具已备，尚待实跑。** 新target仅运行时显式first/reopen，真实Settings/模型文件流/确认导入/共享队列/播放器/退出，无ASR/课程夹具；2项真实路径行为测试通过，首轮两lint已修，最终定向analyze0。工具不进默认客户端，0e27205e生产候选不变；待包内DLL实际模型/两进程收条，不据工具编译勾#19。见validation/windows-gpu-offline-import-tool-20261022-01.json。

- **2026-10-22 用户要求的CTC句级验收评估已交付，未改生产门槛。** 方案建议复用严格失败/原件/队列，只为硬合法且强句界、内部低词保留评估并逐句试听确认；低词句禁词高亮及声音清洗，不把句级确认冒充逐词验收。Material/fidelity/清洗采纳不可混用，候选/确认/质量投影属于待开发；原75B失败不能补造候选。建议样本数非新增冻结NFR，#33不因此关闭。文档validation/tasks/offline-ctc-sentence-evaluation-20261022.md；当前0e27205e包、59/65与历史失败不动。

- **2026-10-22 CTC前文受控对照改变归因，严格对齐仍失败。** 单次24.949s原生CTC/31.40s，保留旧后缀全部PCM；Anyways0.222→0.796、估计起音比旧裁点早67ms，但这不是独立听觉测量。原48词低分6→9，整59词低14，不能称整段修好；连续解码PCM不同已记录，使用真实前文+旧后缀开发拼接。0.5不改；用户选择先评估句级验收，GUI新建工具并行，不重跑Whisper/Torch模型，不增59/65。证据validation/ctc-context-attribution-20261022-01.json。

- **2026-10-22 按需CTC新固定Windows候选与包内GUI通过。** 源0e27205e，标准构建0/458.52s，复用CUDAworker缓存；ZIP/setup与manifest在target/geek-release，旧369保留。实际新包DLL隔离打开原三句离线课、音频时钟推进、pause=yes、暂停模式往返保持第2句/位置、正常关闭0，原库不变且无新推理/请求。App35/Bootstrap38/Flutter37及严格检查已过；自然CTC低词证据仍未过，不以GUI重开代签。正式版/用户资料不动、不安装，59/65不加。证据validation/windows-gpu-offline-package-gui-20261022-02.json；下一AI先读精简handoff。

- **2026-10-22 Windows按需CTC装配与设置接线通过。** Bootstrap30项队列/原生恢复+8项GPU身份、全targets严格Clippy0，Flutter队列37项及定向analyze0；可选模型仅英文GPU离线发送，ASR身份不变，缺模型NotSent可冷续，失败原件/已停artifact重放不重跑，未知无raw不重发。Windows FFI平台注入/配置刷新只读复核完整。模型导入使用不可覆盖版本路径，升级改路径，不支持覆写已绑定文件。自然样本CTC质量仍失败，不冒签成功；源待新固定构建、369候选和正式版不动。证据validation/windows-offline-ctc-wiring-20261022-01.json。

- **2026-10-22 App按需原生CTC业务批次通过。** 共享句界返回Ready/NeedsAlignment，可靠Whisper边界不触发CTC；缺内部时间复用原件先保存的local Align，ASR身份/请求不变，CTC只入外层处理身份。35项定向回归、App全target严格Clippy0；冷重开/失败原件重放/媒体尾失败均不重复识别、不提前发布。Bootstrap及Flutter装配另批待验，不冒称模型或新整包通过；0.5门槛、正式资料和固定369e11c4候选不动。见validation/windows-offline-ctc-app-20261022-01.json。

- **2026-10-22 GPU离线固定候选包与隔离GUI真实通过。** 369e11c4标准Windows构建0/732.19s，ZIP与setup及manifest在target/geek-release；CUDA增量复用worker同SHA。ZIP实际FFI DLL打开三句原文原声私库，真实时钟4922→5144ms，pause=yes，暂停连续/逐句保留第2句及5508ms，关闭0、原库SHA不变，无新请求/模型/正式资料或安装。GUI不代签人工听感、视频、长GPU或自动CTC，59/65不加。证据validation/windows-gpu-offline-package-gui-20261022-01.json；先读精简handoff。当前build/Release为开发验证target，生产交付只取固定ZIP/setup。

- **2026-10-22 Windows英文GPU离线共享链真实短课通过，尚未签整包。** 独立分支74b2382在新schema20私库实际受理→CUDA Whisper→本地整句→原声媒体保存→冷重开/同UUID重放；20.16s素材5cue合3句，队列15.56s、0云/无翻译、原/处理WAV均原输入SHA，重放无新增派发。28项App、51项界面、15项队列/3项GPU错误投影及相关strict通过；CTC c719d0a完成精确归因：新自然样本首词0.222<0.5且时间合法，同一概率Rust/TorchAudio完全同，6低证据词，门槛不变，不称CTC质量通过。可靠Whisper句界可复用，缺内部边界仍显式需CTC，自动补齐尚未完成。先复用现成CUDA编译缓存构建固定独立候选，再验新GUI；不改主线/安装/正式库/brand，59/65与历史人工5/5不加。先读validation/tasks/windows-offline-next-handoff.md即可接手。

- **2026-10-22 用户恢复独立Windows英文离线开发。** 范围为GPU Whisper、本地整句划分、必要CTC、无翻译且保原文原声；无GPU不静默CPU回退。先定位自然CTC失败，再接生产划句，subagent并行准备。主线/已发布78c4d861/正式用户库/brand不动；用户最新指示取消额度停工线，继续推进并保留精简交接。后续AI只需先读validation/tasks/windows-offline-next-handoff.md。本条为用户裁定及工作计划，不代表模型、整包或GUI验收；原59/65、人工5/5不变。

- **2026-10-21 共享验收/NFR范围文档续同步（仅6份产品文档）。** 本树旧Git内容与主线固定 `a8cbf90` 的6文件全部一致，仅应用 `a8cbf90→acb9075` 的07 MD/HTML、09 MD/HTML、10 MD、11 MD增量；未合主线代码、PROGRESS或诊断工具。当前云测试版与未来完整产品指标、第三方/自营隐私责任及无据清洗保原句原声的边界同步；本树下一版原生Whisper/CTC/VAD设计及schema20隔离保留，不表示本整合包已构建、安装或自然模型验收通过。既有模型失败与证据不足保持，不调阈值、不重跑模型/SDK、不打开正式用户库，也不反合master或改当前安装。

- **2026-10-21 19→20真实云学习样本升级/备份恢复边界已补验，未构建本整合包。** 主线c617394新增定向测试及收条：D:/Projects/Linewise/validation/native-schema-upgrade-restore-20261021-01.json。只复制已闭私库，冻结a3d811a的20公开headless与冻结19入口完成19基线0→20升级0→19拒20为1且原库不变→复制原19备份再开0；三个成功run各8完整响应同，33业务表、6raw和4媒体引用SHA不变、无新派发。1/0/0及format/analyze0，独立复核同。本树storage/core/contract/workspace迁移实现与a3d逐Git内容同，故原升级/回退缺口仅就该样本/公开入口补齐；不代签本树最新GUI、自然Whisper/CTC、长模型或正式资料全量升级，仍schema20隔离、不反合master、不安装、不加59/65。

- **2026-10-21 自然CTC失败只读归因完成，不新增模型尝试。** 历史8a40f999与本树1014a52的ctc/ctc_onnx/windows_ctc_platform三文件Git内容一致。首轮夹具丢句间空格已修；第二轮真实模型仅留75B统一ctc_evidence_below_threshold，非正区间、非有限或范围外置信度共用此码，不能据此归因模型质量或放宽阈值。未发现可由已有输入证明的新接线缺陷；缺失败词/帧/置信度/实际拒绝条件，离线复现还缺原窗口概率。见validation/native-ctc-evidence-triage-20261021-01.json。仅记录，不改源码/旧原件、不跑模型或SDK、不合master；当前云包及59/65不变。

- **2026-10-21 产品范围文档最小同步（仅8份共享产品文档）。** 本树8份原始Git内容均与主线固定 `8b8ca36` 父提交逐字节一致，故只应用该提交的8文件增量，不合入主线DEV/validation、源码或诊断工具。ADR-CODEX-11明确当前已发布云测试版与下一版原生Whisper／Rust CTC/ONNX、无据清洗保原句原声的边界；这些范围说明不撤销本独立分支的下一版实现，也不表示本树schema20已交付、安装或完成自然模型验收。正式schema19资料仍不可在本树打开，原生有效词戳不足／自然CTC阅读稿降级及升级回退缺口保留；未运行SDK/模型、不改用户安装、不反合master。文档23对漂移与本次改动段MD/HTML核验通过。

- **2026-10-21 最小接续：同步主线 Windows 退出顺序修复，尚未构建本整合包。** 仅同步主线固定 `afb09ebfb78cf918c806ad4d3d0d52a42e6804af` 的 `windows/runner/main.cpp` 四行：消息循环结束后先 `window.Destroy()`，再 `CoUninitialize()`；未合入主线诊断工具或其他改动。Runner 与该主线已验证文件去 CR 后逐字节一致，diff-check 通过。复用主线 none/audio/video/video_detach 四模式、完整云 GUI 冷重开、挂起 HTTP 正常关闭及重开均实际 OS 退出0的证据，见主目录 `D:/Projects/Linewise/validation/windows-programmatic-exit-20261021-01.json` 与 `windows-close-pending-http-20261021-01.json`；这些是主线证据，不冒称本 schema20 整合包本轮已构建或实机通过。本机模型仍延期，Whisper 有效词戳不足、自然 CTC 阅读稿降级及 schema20 升级/回退缺口不变；未运行模型/SDK/单元测试、不反合 master、不改用户安装。

> 独立整合目录：D:/Projects/Linewise-integration-20261020；分支codex/native-integration-20261020。本目录schema20原生能力尚未安装；当前发布及进度沿用master，不能打开正式schema19用户库。整合记录见validation/tasks/native-integration-20261020.md。

## 当前接续快照（2026-10-20，主仓库已迁至D:/Projects/Linewise）

- **独立整合e888118组合补验39/0、相关strict0，未安装。** 固定主线fe097aa云解析兼容与本树原生能力合并后，指定native_alignment8/processing_runtime18/两队列12/App上下文1通过。首轮四条命令依赖编译101、零用例执行；metadata及源码均指本树，限定仅core的dev缓存清理后明确从本树重编，原错误消失。1282 tracked输入测试前后同，保留全部首轮/重跑证据，不泛化Cargo根因；未改生产或跑模型/SDK/厂商/正式库。见validation/native-integration-sync-20261020-03.json。正式主线c0e312d已交付fe云包但未安装，本schema20分支继续隔离，不代签自然模型/最终包或增加56/65。

- **独立原生分支修复token聚合掩盖坏时间，未安装。** 修复前7个受控token案例中4项失败，修复后16个host案例全过（含7个token案例）；旧正常及legacy成功JSON逐字节不变。有实义的负时间/零宽token在聚合前拒绝；明确的零宽ASCII标点保留文字但不覆盖有效发音锚点。固定whisper.cpp源依赖已恢复，未下载模型；后续已补完整Android ARM64适配编译；未跑神经推理或真机，不声称历史15词无词戳根因已证实。原生源身份变化，旧JNI/安装包不冒用新验证。见validation/native-token-word-projection-20261020-01.json；正式主线及已装d98均不变，总56/65。

- **独立整合实际新TXT入口缺模型降级及重放已验，未安装。** 固定a3d811a实际构建原生FFI/headless（51.83秒/exit0），两份schema20私库以相同空服务配置：缺ONNX时完整Unicode原文/阅读提示/无假词戳；删除外部TXT/WAV后关闭重开重放一致，改模型同UUID均冲突。真实入口1/0/0、Dart分析0；SQL确认reading摘要/缺模型原因相同，native阶段/派发/raw/定时材料均0。首轮驱动漏configure初始化已保留并修正，不是产品修复。三份README撤销当前Python引导、补新入口并保留旧身份/阅读兼容，15链接/6JSON通过。见validation/native-text-entry-reading-20261020-01.json；不代表自然模型或最终包通过，55/65及正式d98均不变。

- **独立整合合并后Rust组合补验26/0、相关strict Clippy0。** 固定37e7a0a上实际运行native_alignment 8项（声明式平台结果、真实队列/SQLite/媒体IO，无ORT/JNI）和processing_runtime18项；factory-http/media/sqlite，无模型、SDK或App打包。与62/0定向Flutter一起更新validation/native-integration-sync-20261020-02.json；不把这些检查算成自然对齐/离线或两端包成功，不改55/65。

- **独立原生整合已同步固定主线060f41d，尚非安装版。** 本树合并提交b1c5eb3仅PROGRESS顶部冲突，保留主线55/65与历史；settings/controller/队列测试自动合并。package_config实际解析本integration目录，四个host文件定向62/0/0、相关8项Dart分析0、11输入前后同，原会话5275实际0。正式validation/native-integration-sync-20261020-02.json。未构建App/SDK、未跑模型/外部服务、未读取正式用户库或改主目录；两端已装仍d98，schema20仅独立下一版，进度不加。自然CTC失败阅读稿及Whisper零有效词戳的历史边界保留，不能以源码合并代签模型成功。

- **豆包文件词戳空白占位修复及旧任务兼容已审，尚未打包/安装。** 新任务v3仅跳过纯空白且双-1占位，旧v2按相同完整配置继续旧解析；旧UUID、文件envelope、业务收条、已存语义请求均保持原身份，Unknown不重发，真正换服务仍冲突。41项定向通过及相关strict均0，独立静态审查未发现具体缺陷。私有真实原件旧0→adapter49词；共享仅保留17，首cue缩合词拆分不匹配仍安全降级，原误预期49的探索失败保留。未改正文/共享覆盖校验、schema或Flutter，不自动重处理已完成课；见validation/doubao-spacing-recipe-20261020-01.json。当前56/65、已装d98保留。

- **同源d4710b2e诊断补丁两端已构建/核验/独立交付，未覆盖安装。** 标准Both原会话16561实际0；Windows ZIP58文件逐个同Release，新DLL4/0/0（取消/FIFO重开、Unknown不重发、默认loader、实际19拒20后正常19会话与冷重开），新测试分析0。Android双ABI/16KiB/JNI/CTC/许可/默认loader/同开发签名通过；两FFI确已更新，Whisper与两AOT字节复用。仅060f41d内部失败阶段诊断，13固定Err来源独立复核无正文/响应/密钥/完整路径；不称旧卡死根因修复。交付C:/Users/1/Documents/OMP/releases/geek-20261020-d4710b2e，已装两端仍d98、Windows旧DLL摘要核同；无模型/新厂商/真机新包验收。见validation/diagnostic-patch-d4710b2e-delivery-20261020-01.json；56/65不加。

- **Windows云主链完整GUI签收，当前56/65=86.2%，试听5/5。** 隔离完整壳prod lib对d98 diff空/同已装DLL，实际按键test→核对保存→错句→良好→正常关闭重开/新句数1，SQLite2事件/2结果/1卡reps1/1日用量；原6原件/6派发/两制课任务不变。与已签设置/进度取消恢复/麦克风及正式短视频制课自动媒体重开合并关闭阶段4最后项。见validation/windows-cloud-full-gui-signoff-20261020-01.json。整段type_text工具未输入及审计文件名/BLOB初错保留；不代签本机/TXT、长任务或旧会话卡死根因。另修根README旧Python当前安装引导，云用户无此前提，下一版独立schema20未装。

- **已装测试版与独立下一版继续隔离。** 当前产品仍d98，正式Windows保留新视频课第1句逐句暂停（window34279546）；已完成测试的独立GUI28920正常退出，窗口实际已消失。主线固定060f41d已合进独立整合分支b1c5eb3，后续62项host与26项Rust/相关strict均0，整合记录提交a3d811a（D:/Projects/Linewise-integration-20261020），不反合master、不碰正式schema19或安装包；该分支schema20自然模型仍有明确降级缺口。主线文档23对标题/ADR漂移检查0，不声称全文同。用户已休息，人工听感/键盘新反馈待醒后，不能代签。

- **d98客户端299通过/0失败/2项本机相关延期；后台诊断小修另验待打包。** Flutter整批294/0/7，补已有素材后真实mpv四模式（静音sink、不代签听感）及已存34词API3读取5/0，Dart全项目analyze0；真实云课写入和首次/重开23响应在此批也实际通过。剩真实模型首推及缺原始模型配套路径的历史raw导入两项未强行补假。正式validation/current-client-regression-20261020-01.json。另修worker把固定内部失败位置丢掉的问题，保留wait/close中不含正文/密钥/路径的阶段信息、用户runtime_notice原文不变；18真实队列回归、strict Clippy0、FFI退出/重开1/0，见validation/runtime-failure-site-20261020-01.json。仅源码小修，已装仍d98，不称旧会话根因已解决，55/65不变。

- **真实云课学习写入/审查分版/冷重开跨入口已通过，55/65不变。** 已装d98 typed FFI与独立当前headless在两份私库运行真实两句云课：错词判分、Good、已学句Restore分版、23响应含重放及3类UUID改输入冲突全相同。逐表业务行摘要一致；2学习事件/2收条、1卡且reps1、1修订/2课/2媒体引用，旧学习归属不迁移，新版媒体除material_id外逐字段同。6识别语义原件和派发、处理命令/任务、checkpoint/翻译缓存均未新增或改变。新增1原生测试实际0，format/analyze0；无厂商或正式用户库操作。见validation/real-cloud-learning-multi-entry-20261020-01.json；尚不签下一版本机/TXT成功路径或人工GUI输入。

- **现场取消顺序已补独立SQLite/真实worker回归，两种装配各1/0，旧会话根因仍未定。** NeedsManual头+Queued后项，先停后项再头，两者Cancelled、原失败证据保留、0排队；同会话第三任务实际到达受控provider、runtime_notice空，正常退出/重开不重发旧Unknown。分别factory-media/sqlite及加factory-http通过，无正式用户库/外部请求或产品代码改动。初始fmt全仓检查只报告历史排版差异，去掉本轮新增段之外的格式变化。见validation/cancel-manual-head-runtime-20261020-01.json；55/65不变，不以未复现宣称真实故障已修。

- **正式d98短视频云制课及冷重开完成，旧5/6已停止，55/65不变。** 用户明确批准后先停Queued6，后停NeedsManual5；旧会话首次5停止后出现引擎停止提示、首次关闭拒绝/重试尾段未响应，最终自行退出未强杀，根因未定。桌面Explorer重开原课/记录保留，5再次停止立即成功，两项终态停止/0排队。9.3秒MP4无字幕实际导入→7识别完成→8整理翻译完成→正文/中文译文、自动视频白板+音轨直接播放/自然暂停，无手动重新准备音轨；ASR本轮聚合1句，不冒称两句。清洗原文保留，不签修改或Ark调用通过。再次正常关闭/桌面重开，新旧两课和译文/白板保留，最终window34279546/新视频课第1句逐句暂停。未shell读正式库/重发未知旧请求。正式validation/windows-formal-cloud-video-20261020-01.json；旧会话故障仍开放，不能因重开成功冒称已修。CLI启动曾显示空白独立资料、未操作任务设置后关闭；桌面启动原资料完整，保留此工具环境差异，不称用户资料丢失。

- **真实20.16秒云课已在完整独立GUI跑通并冷重开，55/65不变。** 同已装d98 DLL，普通导入确认→豆包ASR→DeepSeek整理/翻译→2句及2译文，自动音轨直接播放/自然暂停，正常退出实际0、冷重开第2句/译文/直接播放保留；6原件哈希有效。两句修改候选违规均拒绝、原句原声回退，Ark0，不冒称清洗/独立核对通过。已完成真实课程在typed FFI与独立当前headless的材料/课程/导出及缺失null相同，Flutter1/0；两份私库查询后所有业务表不变，原件及派发各6。222短任务后续样本全部响应，非长课/并行峰值证据；自动键盘文字未出现，无评分提交，不代签键盘。正式validation/real-cloud-gui-course-20261020-01.json。正式短视频及旧任务5/6处置另批记录，当前发布d98未替换。

- **d98两端GUI与公开桥接启动签收，55/65=84.6%。** 正式Windows六页浏览Ready/原2句课第2句正文译文/审查复习可达，任务及配置未动。共用启动探针23公开入口加错误版本，合并材料/处理命令/事件/查询4入口，与Rust27入口逐项同；已装DLL本轮1+3项通过。Android专用Profile154.3s构建0，FFI/Whisper与正式d98逐字节同、签名和16KiB通过；实际27入口/完整get/typed流0失败、回环元数据1+业务2，恢复原Release8f08…ea33/run-as拒绝/默认六页Ready/原视频课句1暂停（PID18795）。正式validation/gui-bridge-startup-d98-20261020-01.json。只关闭阶段1启动项，不外推成功本机/真实云/全业务E2E。测试编译await-void初错、签名wrapper返回元组收条错误和Windows过期UI索引保留为开发工具问题；源/正式资料未改。

- **Android API3材料读取/事件实机缺口已补，正式d98恢复，仍54/65。** 实体SM-X520专用Profile用同d98 ARM64 FFI，完整材料字段及f32位置信度/缺失null、实时流与轮询/空批/回放/关闭重开隔离通过；回环2次，无新模型/厂商/正式库shell读取。源测试库及原件不变。早两轮stdin二进制复制失败保留（第二次344064B→929B，恰在首个Ctrl-Z），改ADB push同步+run-as cp，3输入大小/SHA同后实际跑通。恢复APK8f08…ea33/安装0、run-as拒绝/正常Ready/七课保留，原视频课程第1句暂停，PID17102。正式validation/android-api3-bridge-device-20261020-01.json；全部接口/GUI总项需逐项追溯，不以本诊断代签。开发夹具必须经ADB sync传二进制，不再经Windows adb文件stdin；不需重建产品。

- **d98两端补丁已实际保数据安装，54/65不变。** Windows正常关闭旧版后安装器0，已装EXE/FFI/AOT摘要同包；普通Explorer启动原课程/第2句/正文译文保留，单次播放后自然暂停，四文字与两项豆包语音用途保留。实际进度页已显示任务5阻塞、旧WS15/45000081回到任务1卡；任务5仍需处理/6仍排队，未取消或继续。新版再正常关闭/桌面重开Ready、旧课程仍在，最终PID28940/window40374282导入页。Android install-r/COLD启动0/778ms，已装APK8f08…ea33同包；七份旧课程/四文字/豆包文件+ElevenLabs实时用途留存，旧视频白板实际画面、播放→自然暂停通过，最终PID12594/第1句逐句暂停。单样本PSS453837KiB及本PID空错误流不代签长课性能；无设置保存、服务检查、新任务、录音或人工试听。正式validation/d98-data-preserving-install-20261020-01.json；Windows两次坐标缺失/一条过大截图元数据输出及Android空日志收条问题保留为工具问题，不冒充产品故障。

- **d98队列提示补丁两端包已生成并核验，尚未覆盖安装。** 固定产品源d98d7b57708daf784ae58bbd8259bd81ea9485f7，标准Windows/Android构建实际0；Windows主构建232.1s、Android649.2s，原会话未重启。Windows ZIP58文件与产物逐个SHA同，新DLL取消/Unknown继续2项及默认loader+私库启动1项通过；Android双ABI/16KiB/JNI配方/CTC/许可/同开发证书通过，双FFI与双AOT确已更新、Whisper字节复用。新目录C:/Users/1/Documents/OMP/releases/geek-20261020-d98d7b57保留旧a709发布包；已装两端仍a709，用户任务/设置未动、无真实厂商请求，不签完整GUI。正式validation/queue-patch-d98d7b57-delivery-20261020-01.json；54/65不变。构建后另修开发验收工具旧zhuju-step路径依赖，按同仓库target与项目标记验证，跨仓库/越界仍拒绝，5项真实文件路径回归及3文件analyze0；没有新可见GUI验收，不进入lib/main.dart，不要求重建产品。

- **进度页FIFO阻塞提示及错误归属已修，尚未打包。** 已装a709只读确认旧任务5在整理句子需处理，任务6仍排队无工序；WS15/45000081属已停止任务1，不能视为新视频上传失败。共享Rust快照新增blocked_by显示信息，壳仅渲染；错误详情移入原任务卡，不改变调度、操作权限、身份或数据库。Rust队列8/0、真实SQLite接口6/0、Flutter最终32/0、4文件analyze0、相关严格Clippy0。首轮Flutter31/1仅临时目录清理errno145，单项及整文件复跑通过，失败保留。正式validation/queue-blocker-error-association-20261020-01.json。未重发/取消用户任务、修改设置或新调用厂商，已安装仍a709，54/65不变；短视频新上传及任务5/6处置仍待用户明确选择。用户“暂不记录”构建教训继续遵守。

- **a709实体平板窄窗口布局已验，设备性能仍部分，54/65不变。** 同PID820/Task1166仅调整OMP窗口，系统实际报告360dp及320dp（原字体1.15）；360学习+键盘、320六页和键盘中答题/麦克风/核对按钮均可滚动到可见区，已目视七图。未输入/评分/保存/录音/提交任务。精确原窗口0,53,2304,1328与物理显示1440x2304/280dpi已恢复，当前第1句逐句暂停、键盘关闭。六个PSS样本最大484313KiB，恢复大视频窗的增加主要来自Graphics，稳定样本478008KiB；不签峰值/无泄漏/400MB或长任务。初次诊断重复Task摘要导致无修改退出已保留，无产品代码变化或重建。正式validation/android-compact-a709-20261020-01.json；仍缺长任务/播放并行/取消释放，不将平板限宽称真手机性能。

- **a709两端补丁均已保数据安装，当前54/65=83.1%。** Android install-r/默认COLD实际0、已装SHA57d68898…46e067与交付同；旧课程和四文字/两语音用途保留，原视频实际画面/播放→自然暂停通过，未新人工听验或调用厂商。Windows同已装DLL+增量headless合同21/0/0，语音接线2/0/0；初次密钥回归遗漏两次保存检查的1/1失败保留，仅补分阶段请求计数，冷启动/功能不重复预检已证明，单文件analyze0。关闭阶段1最新多入口契约项，其余完整业务/设备/外部服务项不代签。正式validation/{android-a709-data-preserving-install,native-contract-a709}-20261020-01.json。快速使用指南已按实际安装器、云服务、导入确认顺序重写，旧Python/手填工具/语音未交付说明不再指导新任务；独立原生分支未合main。用户明确“暂不记录”本次构建教训，不写个人错题本。

- **a709补丁Windows已保数据安装并验，Android已打包待安装。** Windows安装器实际0，EXE/FFI/AOT与固定源包摘要一致；普通桌面启动打开原2句课程、正文/译文/第2句保留，文字四用途及两项语音用途和掩码凭据保留，正常关闭、桌面重开通过。Android固定a709源码恢复FLUTTER_ROOT后Gradle实际0（459项/429缓存），双ABI/16KiB/原生配方/CTC/许可/默认loader/同证书通过，APK57d68898…46e067已复制交付，未安装或重测厂商。首个缺桥APK已拒、SDK37签名输出格式失败保留；仅开发签名解析兼容及4回归另修，不需重建产品。正式validation/patch-a709-data-preserving-update-20261020-01.json；原整窗卡死仍未复现，仍53/65，独立原生分支未混入。

- **Windows退出/配置提示补丁已定向通过，待固定源构建。** 静态确定的历史worker故障永久拒绝关闭已修：真实退出排空后不再保留故障Session，首次仍报告错误，重试关闭/同库重开通过；关闭中/失败全局面板+可取消重试，队列引擎停止给明确原因，保存检查补未配置文字用途提示。Rust36/0/1、FFI1/0、相关strict0，Flutter58/0、7文件analyze0；初次测试绑定/非阻塞回环fixture及格式info失败均保留，详见validation/windows-runtime-settings-fixes-20261020-01.json。用户最初整窗卡死根因仍未知，不代签已解决；含6f豆包源码的补丁尚未打包，已装8d/原资料未动，仍53/65。

- **Windows用户纠正：垃圾桶无反应为整窗临时无响应，非已证删除按钮故障。** 用户当时连标题栏关闭也无效，任务管理器结束后重开确认导航、删除和关闭均恢复。cf5ab16两条删除回归通过但未复现卡死，根因未明；静态发现关闭失败会保留已停用输入的窗口，仅作为关闭后现象线索，不解释最初卡死。任务6仍排队、旧WS超时属任务1；未新增API/安装/改配置。详见validation/windows-service-removal-video-report-20261020.md。

- **Android视频专项用户签收，53/65=81.5%。** 设备重新连接后，已装APK仍8d/D109…504df。视频/VTT各传一次SHA同；SAF首次空目录经两文件MediaScanner刷新恢复，正常选择媒体+字幕→任务21完成→打开两句结果/媒体就绪/学习白板画面。用户确认两句画面声音正常，以及第2句Mode往返直接播放全部正常；最后只读UI在第1句逐句暂停，照实记录，不伪称自动证明第2句终态。结合Windows既有实际视频+clean轨90分钟证据关闭两端视频项，正式`validation/android-video-device-20261020-01.json`。没有新APK、ASR或设置修改；字幕既有文字流程调用未独立计数，四条历史待确认请求未动。6f57dc9豆包源码补漏仍未进已装包。

- 用户确认新主仓库路径；接续前HEAD为9d19046且干净，旧C:/Users/1/Documents/OMP仍保外层资料/发布包。Rust/Flutter/Android环境分别在D:/Rustlang、D:/flutter、D:/Android/sdk；全局Cargo target为D:/Rustlang/rust-target。不要再从旧zhuju-step运行，不改历史证据里的旧路径。
- 豆包无文字结果补漏已定向验证，尚未打包/真实厂商复测。官方协议text可选；中途仅有元数据继续等待，终态仍无text报asr.no_transcript保留草稿，保存检查显示Unverified；格式错误仍拒绝。先红4通过/3失败（含一个新错误文案断言），后两个协议集18+8通过、相关Clippy0，4输入前后同、无真实API/新包，正式`validation/doubao-no-transcript-20261020-01.json`。不能只凭旧截图宣称真实原因已唯一定位或现场已通过；已装8d测试版仍不变，总52/65。
- Android视频验证已准备9.3秒640x360真实课程片段和两句原字幕，偏移仅-9500ms/未造词戳，文件与probe记录`validation/android-video-fixture-20261020-01.json`。当前adb无设备，尚未传输/导入/试听；下次连接从此夹具继续，不重复五份WAV验收。

## 当前接续快照（2026-10-19）

- **8d现成两端补丁已安装并作为极客测试版交付，仍52/65。** 用户明确要求额度优先、更新后边用边测，剩余验收不阻挡本次。Windows64413实际0/安装器0，已装EXE/FFI/AOT与包同，普通桌面可见Ready/已有服务路由；Android47963实际0/install-r/默认COLD启动0，已装APK SHA一致、Ready/原课程列表保留。根未重建或发API。正式`validation/patch-8d-data-preserving-install-20261019-01.json`。用户刚保存检查：两文字和豆包file通过，豆包实时bigmodel缺少text（request20261019145605D5877F7DEE88317C3B47），已记开放问题`validation/doubao-realtime-save-check-user-failure-20261019-01.json`，不误判Key、不宣称只限探针；先沿用此前通过的ElevenLabs实时型号。Android视频/小屏长课性能后续使用反馈，本机/TXT原生仍下一版。

- **用户进度页验收完成，52/65=80%。** 私有完整Windows壳固定8d220142/已发布DLL，用户确认继续原任务及正常关闭重开后HTTP400/业务码/原因均保留，独立服务计数仍1；用户停止手动错误任务后继承队列，停止在途任务显示正在停止/后项保持排队，底层返回后停止完成/后继完成/排队0。真实SQLite3任务、2份成功原件、1课程，两个peer实际退出0；新窗口未冒充正式包已安装。正式`validation/windows-visible-queue-8d220142-user-session-20261019-01.json`，结合b114已有Unknown与打开结果实测关闭Windows进度页项。下一步现成8d两端保数据更新及受影响启动/接口、Android视频+处理轨、小屏性能；本机/原生TXT仍延期，不重建包或重跑全套。

- **Android录音后台实测签收，51/65=78.5%。** 用户确认录音说话/出现实时文字→Home3秒→返回后“停止正常，文字保留且可编辑”；结合此前四项交互和已有权限拒绝组件回归关闭Android语音输入功能项，正式`validation/android-microphone-functional-signoff-20261019-01.json`。不外推所有OEM权限策略。8d两端driver实际构建均0，1194输入/旧产物不变；Windows57文件匹配、PE0，Android18ELF/双ABI/AOT/16KiB和签名独立核对0。两代理额度中断后根接管原进程并读取最终driver收条，无重启构建；新包尚待安装/受影响GUI复测。十项已验/剩余见`validation/releases/remaining-ten-20261019.md`；TXT旧Python任务书已标历史，不重新执行本机延期项。

- **五份试听5/5，句末暂停功能项签收；当前50/65=76.9%。** 用户在b114平板已完成课程20逐句试听05的三句，直接确认“三句全部正常”。原第5份无声失败保留为历史；新用户复测、前三句课的Mode往返/临界循环暂停，以及固定b114入口/既有实际原生状态证据合并，按ADR-CODEX-05关闭功能项，不引用毫秒门槛。正式`validation/playback-functional-v3-signoff-20261019-01.json`及更新后的人工记录。android代理仅复用已存在完成20并定位第1句，无新制课/API；旧18未找到，未谎称停止，四条待确认未动。当前补丁8d两端缓存构建继续，用户操作设备期间不安装。

- **拒绝详情重放修复8d22014已验证，下一补丁两端构建中。** 共享永久拒绝审计增加可选公开错误详情，终态继续只复用同任务收条，不重发；旧code-only拒绝不补造详情、不做schema迁移。真实loopback400→关闭重开→同UUID两次继续/请求数仍1，以及旧JSON兼容/旧大字幕旁路/HTTP重试合计14/0、相关严格检查0、224输入同，正式`validation/terminal-provider-details-replay-20261019-01.json`。该固定源含27021c1中性ACK，复用既有Windows W:/Android原C:缓存各构建一次；不在Android制课中途安装。实际b114窗口发现的问题及原失败证据保留，下面“另修”是发现阶段记录。

- **Windows可见进度验收已实际执行，发现一处拒绝详情重放缺口。** 固定b114私有完整壳+同包DLL+真实SQLite，Computer Use实际操作：取消先显示正在停止/后项仍排队，底层响应结束后首项已停止/后项完成，可打开课程；正常重开不新增请求。HTTP400首次显示完整状态/业务码/原因，继续同UUID不重发但详情消失，已交共享Rust修复，未代签完整失败恢复。完整收包后断线的Unknown继续和冷重开均不重发；4HTTP、2成功原件、1课程、八张业务表快照不变，4peer实际退出0/私有GUI正常关闭。正式`validation/windows-visible-queue-b114cdd-20261019-01.json`。全局取消ACK源码27021c1已改中性文案并定向1/0、分析0，未入已装b114；材料证据合同用已有真实ASR成果补1/0，d5fa583，无模型/新云请求。仍49/65、试听4/5；用户已批准停止Android旧18并准备第5份WAV+VTT，android代理独占设备执行，四条旧待确认不动。

- **b114两端整合包已交付并实际更新；新导入已显示。** 最新交付目录 `C:/Users/1/Documents/OMP/releases/geek-20261019-b114cdd5/`，固定生产源b114cdd，五份包/manifest与源产物SHA一致。Android保数据install-r/默认COLD启动各0、已装APK一致、Ready、新导入首屏及禁用确认按钮已见，正式`validation/android-b114-data-preserving-upgrade-20261019-01.json`。Windows安装日志成功、独立EXE/FFI/AOT核对0，普通Explorer启动Ready、原有两句课程与已观察文字配置保留，新三步导入可见，正式`validation/windows-b114-install-and-import-ui-20261019-01.json`。Windows原wrapper因核对DLL误名退出1，保留原件未重装；直接工具启动的空资料环境不用于保留证明。当前仍49/65、试听4/5，真实完整制课/取消恢复与第五份听感另验。以下旧“构建中/尚未安装”均为对应批次历史快照。

- **最终Rust回归完成：801/0/18，严格检查0。** 原71886正常host实际退出0，workspace/all-features测试及all-targets Clippy通过，508输入前后相同，主生产源码b114cdd（后续只增开发工具/测试/证据）。正式`validation/final-client-rust-b114cdd-20261019-01.json`。Windows b114最终构建已实际0并正核验，Android b114最终包仍在原2981构建；已结束的5e两端中间包保留、不安装。完整Flutter原31482是251通过/36环境skip/1旧文案断言失败，生产不改，定向修旧test及分析另证，不冒称全套重新全绿。当前仍49/65、试听4/5。

- **导入最后恢复顺序补丁已先红后绿，5e276674仅中间包。** 新增“同任务媒体连续失败两次”检查发现，复用字幕的内部begin_import先写完成再调用媒体尾部。现把同一完成回调传入复用分支，在finish前执行；媒体缺失时完成收条保持空，修好本地目标后只补媒体、不再调用模型。原83149实际101保留，原20915实际0：字幕3、原队列6、四crate严格Clippy0、两源码摘要不变，见`validation/subtitle-media-completion-20261019-02.json`。此修正晚于正在构建的5e固定树；不修改或中断在写目录，等原构建退出后复用缓存更新最终版本，不安装中间包。

- **用户引导式试听当前49/65、人工4/5。** 既有三句课程及01/03/04均明确通过；05用户报告无声、仅导入字幕，音频准备显示“需要处理”，暂未通过。8文件传输SHA一致；05本身是非静音22.05kHz PCM，不能据此代签已附到正确课程或已听到。只读列表另有05课程、四条待处理音频准备及ASR任务18需要处理，不盲目重派。见`validation/android-playback-user-acceptance-20261019-01.json`。用户已改为要求媒体→可选字幕→确认，旧导入界面的反复操作暂停。

- **媒体优先导入和学习控件已提交源码，尚未进入已装包。** fae538d主流程按媒体、可选字幕、集中确认排序，纯文稿折叠独立；14项定向及分析0。21caca4已接新队列消息；Rust共享字幕+媒体完成尾部通过3项（含22.05kHz、失败恢复、冷重开重放及LRC真实时长）与原队列6项，严格四crate检查0。7994eae/4d3b7ef提供仅句号选择、真实循环亮灭、左右选句和独立译文展示。fd216875两端包均已构建成功，但不含上述后续改动，不安装中间包冒充已修复；下一次从统一固定版本增量整合。

- **保存时联网检查已按用户新裁定实现，尚待整合包。** 先原子保存、再逐项检查；联网失败仍保存，正常启动/configure/业务页面不探测。Dart fd82f3d定向30/0、六文件分析0；providers 8b3b002首批48/0与strict0；bootstrap/FFI/headless f7c7073实际4+7通过、三crate严格Clippy0、10关键输入不变。各批来源不同且均是本地夹具，不冒充真实账号或新包已验。检查共用providers/两入口bootstrap、仅合成内容与当前凭据，不写业务队列；微小合成Hello检查资产增量另行验证。

- **Windows豆包/布局固定补丁已可交付，未安装覆盖用户。** 固定2b5765f7实际构建0、7分47秒，1150输入同、57解包文件SHA同、16x64PE/DebugCRT0；交付`C:/Users/1/Documents/OMP/releases/geek-windows-patch-20261019-2b5765f7/`，见`validation/releases/windows-dictation-patch-2b5765f7-20261019.md`（89efbb5）。该包不含保存联网检查；没有ElevenLabs auth修复，原错Key已由用户解决。第一版2c5及用户配置均保留，当前平板人工操作期间不打断安装。

- **用户确认Windows真实录音四项通过，当前49/65=75.4%，人工试听仍0/5。** ElevenLabs Key更正后用户明确答复“波形、实时文字、60秒自动停止、编辑四项都通过”。正式报告已追加成功复测，Windows麦克风检查点由未完成改已完成，阶段4为9/11；不代签豆包、五素材听感或Android录音期间生命周期。Android所列四项也已用户通过，完整权限/后台收口仍未勾。首版交付索引同步为16项未整签，旧48/65历史快照保留。2b5765f Windows豆包/布局补丁构建继续，不重复ElevenLabs实测。

- **ElevenLabs现场原因用户已确认：Windows填错Key，停止客户端鉴权追查。** 用户直接纠正此前“同一个Key”的说法：“破案了，我填错了elvenlab key。”已追加到`validation/windows-elevenlabs-user-auth-failure-20261019-01.json`，旧截图/断言保留为历史，不宣称由它证明Windows鉴权缺陷。没有针对ElevenLabs修改生产逻辑；ded2f10本地凭据链通过证据保留。正确Key后的Windows录音成功尚待用户明确反馈，不自动勾选。豆包空结果解析仍是独立已复现缺陷，2b5765f Windows补丁继续构建，用户填写期间不做UI输入。

- **Windows ElevenLabs另有真实auth_error，不能和豆包空结果混成同一修复。** 用户截图为WS `auth_error: You must be authenticated to use this endpoint.`，确认两端同一个Key且Windows保存后再录音；Android这四项通过仍有效。只读UI确认当前两个ElevenLabs卡片（实时/file）、默认地址、保存提示、遮罩凭据，未改Key/保存/录音，检测到用户输入即停UI。已知标准/重定向路径的终端读取仍是旧豆包配置，不认作活动窗口真相、不恢复/覆盖文件。ded2f10合成真实SettingsStore→FFI头链2/0、分析0、48输入同，四次头严格old/old/new/new，包含失败回滚与session重开；没有据此修改生产。Windows真实安全插件/运行时凭据仍待核，正式`validation/windows-elevenlabs-user-auth-failure-20261019-01.json`。新Windows补丁固定2b5765f（含276721c与f61ce51）正在缓存构建，只宣称已证豆包解析和小屏文字换行修复，不签ElevenLabs认证已解决。

- **用户新实测：Android ElevenLabs录音四项通过，Windows豆包读包失败，优先修Windows。** 用户明确波形、实时文字、60秒停止和编辑在Android通过；未报告录音期间前后台/拒绝权限，不据此代签完整Android录音检查点。Windows显示`asr.invalid_response`与“无法读取的消息”，服务request_id为20261019122259BD4768E5D47463603B2；两端不同厂商，不能当同厂商跨平台对照。正式`validation/user-realtime-dictation-feedback-20261019-01.json`。主线先补豆包非终态空结果的先红后绿回归及静态结构原因，尚不能唯一归因现场；原完整GUI队列验收入口已静态通过，私有构建暂停，不重发真实云/重填Key。并行小屏检查另发现320宽大字下录音提示Row溢出，做纯布局最小修复；新增改名/隐藏三入口差分等待主树SDK窗口。

- **最后Windows窗口实际可读，勿追查未经证实的退出。** 交接终端Get-Process未见17464，CIM/Application日志读被拒；根agent起初据此推断退出，随后用既有电脑控制只读list/get原3607084窗口成功，实际Ready、第2句连续暂停，没有重启/重装/点击。原110分钟owner0结论不变；当前终端不可见性不证明崩溃，也不推断新PID。正式`validation/windows-2c5e7a2e-final-window-readback-20261019-01.json`，交接索引已记清，避免下一AI为诊断器差异改产品。

- **睡眠窗口最终交接复核完成，首版保持2c5。** 原62626 actual0：UTC20:34:43→22:24:44，只读110分钟/23样本同已装Windows PID17464及出生时间、每次响应，无GUI/API/录音/任务或配置操作；不与此前60分钟观察的空档合并、不作性能结论。隔离预览及长测结束后，三个交付包/两个manifest大小SHA全同，标签准确指向2c5。正式`validation/windows-2c5e7a2e-handoff-liveness-20261019-01.json`。所有本轮构建/模型/播放器/采样任务已收尾，Windows保留运行；Android最后句2逐句暂停、volume4/键盘收起。仍48/65、人工0/5；17未签项按当前/下一版边界在交付索引列明，醒后从`C:/Users/1/Documents/OMP/releases/geek-20261019-2c5e7a2e/开始验收.md`打开，不需重装或重填Key。

- **Windows 90分钟原生范围长测完成，首版不重建。** 3677abb，原11179 actual0、1/0/0、280输入不变；真实5400.874秒、1474次native结束→Rust决定AB、89次Mode往返/17次Pause恢复，open/track各1。最后Pause后旧EOF/Clock等3秒不重启，native/transport错误0；采样器0、93样本，处置后宿主private198070272→161366016B/handles281→247。仅withPlayer无20ms自动tick的实际范围EOF路径、null输出和测试宿主资源，不代签GUI/人听/无泄漏或400门。正式`validation/windows-2c5e7a2e-native-range-soak-20261019-01.json`；收条wrapper误用LASTEXITCODE的错误另存、未重跑原测试。SDK/播放器/采样均退出，仍48/65、人工0/5。

- **Android已装2c5长观察及退出重开收尾，仍48/65、人工0/5。** 4e5b8df：原31847 actual0，3603秒/13样本，同PID，四次模式暂停往返与一次Home可直接恢复音频；PSS首末397087→402097KiB、Native后段上升，未签无泄漏/400门。随后仅OMP force-stop及普通启动命令0，默认回课程入口；点原课程2卡片即恢复句2逐句暂停，两语音用途指纹及非空掩码留存。原诊断错误期待自动开课的owner34033 actual1保留，补读42494 actual0；IME三次脚本诊断actual1、只证键盘打开/聚焦，滚动补检partial，未改成全绿。最终新PID7871/token93243860，键盘收起、volume4/route原值、无音频/服务，设备停止操作。三份正式JSON已列入首版交付索引；新包未重建，未再发API。

- **下一版Windows隔离预览已完成，第一版不动。** `codex/native-release-preview`包源码6899074、交接67b3fe4，原54614实际0；1130固定输入不变，Flutter234/0/32及analyze0，打包/安装器/解包65成员摘要/PE门均0。只在`OMP/working/native-release-preview/target/geek-release`，未安装、未启动App/模型、未碰用户库或合main；schema20隔离说明随包。803全量与后续测试alias/strict组合证据仍分别记源快照。正式收条在独立树`validation/native-release-preview-windows-20261019-01.json`；分支表见`validation/tasks/native-offline-next-isolation-20261019.md`。SDK并行路径实际可用；Cargokit canonical manifest差异仍造成一次项目Rust重编，已保留两DLL摘要，没有伪称全缓存命中。

- **固定首版新增窄窗口与资源观察。** 已安装Windows在594/430像素宽检查导入、进度、设置和学习页，滚动/换行/答题框/保存动作可达；已恢复原1268×714窗口与第2句连续暂停。另原8239进程观察实际退出0：60分钟61次采样均响应，同PID/出生时间，最后约7分钟有上述布局操作，不写成纯空闲或长任务内存结论。正式收条`validation/windows-2c5e7a2e-installed-{compact-layout,resource-observation}-20261019-01.json`，提交c9c6db9/d3decee。清洗回原文时um仍可能计漏写，不能宣称所有语气词已全局免责（20b9345）。PROGRESS已前置当前48/65和六阶段条形，65个勾选/历史段落原样保留。

- **并行调度更正：Flutter启动锁不等于整段测试独占SDK。** 直接核对本机SDK：`flutter_command_runner.dart`获取cache锁，`flutter_command.dart`约1979在缓存更新/pub后的finally释放，再执行命令。两树/target隔离、锁定同版本且offline时，正常启动互斥后可并行；不得设置FLUTTER_ALREADY_LOCKED、删锁或绕锁，也不能把此结论扩大为共用项目输出/升级SDK仍可并发。据此已撤销等90分钟长测结束的安排，6899074预览在独立树执行正常pub/analyze/test/pack；首版不重建、不安装、不合并。此教训属于agent调度经验，个人错题本待用户醒后询问再决定，不在睡眠时弹问。

- **2c5实际二进制自动媒体/原UUID恢复补检通过。** 固定headless经loopback OpenAI multipart/chat＋私有SQLite，自动raw/clean、合法Um清洗后媒体失败保正文/译文、新PID同UUID只补音轨及第三PID重放无新增请求（总5）均通过；3actor正常退出/reader收尾，5输入不变。原01/02分别为fixture时间戳粒度断言/缺finish_reason的失败，原件保留，仅修fixture未改产品。标准PCM快速路径未执行FFmpeg，不代签GUI/厂商质量。提交596e103，正式`validation/windows-2c5e7a2e-audio-media-completion-20261019-01.json`；仍48/65、人工0/5。

- **2c5 Android模式往返静音实测补齐。** 既有三句短课第2句逐句自然停、切连续可进第3句；从第2句连续播放尽早暂停后切逐句，未重选句即观测目标音频启动，原59405 actual0。前轮97659 actual1与未触达01均保留，02系统历史已证明当时短尾也播放约2.4秒；不把采样延迟说产品故障。提交9c9c22b及`validation/android-2c5-muted-playback-smoke-20261019.md`，最终第2句暂停、原音量4已恢复，无录音/云/模型/素材传输。仍48/65、人工0/5；主线包不重建。

- **交付后的必要补检，不加检查点。** 固定2c5 DLL＋真实SQLite＋现有进度widget两项通过，原63857 actual0、定向分析0、92输入同，正式`validation/windows-2c5e7a2e-queue-widget-contract-20261019-01.json`（3c7868d）。覆盖停止后后继任务、正常session重开不堵FIFO、必需分组Unknown后界面继续仍不重发；不是已安装GUI或kill/Interrupted窄窗。原安装助手另以子进程独立空搜索环境跑缺工具安装及再次复用，两次actual0、manifest同，见`validation/windows-2c5e7a2e-missing-dependencies-20261019-01.json`；首轮只因测试器未归一化Windows扩展路径失败，原件保留，约499MB测试工具副本核后清掉，真实安装/包未动。只读后续接入报告已归档`validation/tasks/native-offline-next-integration-plan-20261019.md`，明确清洗重渲染丢声学边界的整合缺口，不merge。

- **当前同源交付2c5，48/65=73.8%，人工0/5。** Windows安装程序115668927B/SHA2a954406…、ZIP135786740B/ba1b21e5…、Android133436956B/a9d9910c…已统一在`C:/Users/1/Documents/OMP/releases/geek-20261019-2c5e7a2e/`保留硬链接及manifest，原产物不删。Windows原71278、headless97342、Android34661均actual0，各1111固定输入不变；主线随后只增测试/证据文档，不重包。Windows标准目录安装/Explorer启动35124→正常关闭→冷启动17464，课程/任务4/三张掩码凭据及全部路由留存；Android10540保数据安装、实际包SHA、默认Ready、Home返回同PID/出生token通过。正式入口`validation/releases/geek-2c5e7a2e-20261019.md`及配套引导单。只新增两端包/启动2检查点，未把端到端人工、取消恢复或下一版本机能力代签。
- **最新实际接口与整课EOF。** 原native首前置CRLF差异未启动测试，随后9/1为Windows原生端口装配变化的旧fixture预期；仅精确修测试，保留实际Stopped证明/零派发及重放断言。组合4+6合同和默认加载1通过、单文件分析0，正式`validation/windows-2c5e7a2e-native-contract-20261019-01.json`。actualRust FFI→mpv `ao=null`，两次真实整课EOF、最后一句两种模式往返Play/句中暂停/旧Clock-Ended隔离通过，原35275 actual0、1/0/0、276输入不变，正式`validation/windows-2c5e7a2e-final-eof-controls-20261019-01.json`；不是GUI controller/Android或听感证据，无需再重复拓宽矩阵。
- **睡眠窗口边界。** 用户UTC17:29起要求持续5小时，不打断日常推进。自动审批分别拒绝五素材到平板的传输、再次点击已有课程整理翻译的潜在重复外发；两步均未执行、不绕过、不在睡眠时弹问，保留醒后确认。不因此重发旧请求或重配已有密钥。原生下一版分支仍隔离，不merge/cherry-pick；SDK已完成，后续模型需空闲>=3.5GiB串行，不让其挡主线交付。unsafe方案已单独提交fcf2fc6，本轮不改生产边界。

- **清洗降级批次已完成整体验证，待同源新包。** 正常主机完整Rust778通过/0失败/18显式忽略、107个父测试目标、严格Clippy0，502输入前后不变；计数排除测试辅助进程重复输出。完整Flutter232/0/32、整App分析0，157输入不变；其后只更新原环境skip的native合同旧Strip期望并单文件分析0，真实DLL/headless合同待新包。正式 `validation/basic-cleanup-adoption-20261019-01.json` 与 `validation/basic-cleanup-full-client-20261019-01.json`；首轮沙箱权限失败、第二轮过时fixture失败原件保留。规则见 `validation/tasks/basic-cleanup-adoption-20261019.md`。本机分支不合并，人工0/5、总检查点46/65不变。

- **a62fc15 自动媒体衔接已提交，清洗降级批次回归中。** 音频导入/Prepare复用已有媒体完成尾部，保存媒体后才写完成收条；失败保留识别/翻译，重试不新增模型调用。定向Rust10项、Dart32项和相应strict/analyze已通过，见 `validation/audio-media-completion-20261019-01.json`。root当前进一步收窄新清洗候选权限，核心6项和preparation集成7项通过；完整Rust运行中，完整Flutter232/0/32与分析0已实际结束。未把未完成构建写为通过。
- **8509安装版正常冷启动已补实证。** 窗口×关闭29304实际退出0，Explorer重开同一安装EXE为29620；课程两句、译文、第2句游标、文字两模型/四用途、豆包文件与听写两用途及三张遮罩凭据均留存。第2句可播放后自然暂停，切连续保留第2句与暂停状态并可直接播放；完整往返/听感仍未代签。见 `validation/windows-8509-install-and-gui-20261019-01.json`。Android8509构建、保数据安装、默认启动及Home返回已通过并提交d2cd3a7；下方‘整包中’属于此前时点。

- **当前检查点46/65=70.8%，人工0/5。** 根据8509真实GUI导入/识别/整理翻译完成以及用户确认出声，仅新增Windows导入制课项；未据此代签完整GUI、模式往返、录音或五素材试听。下方45/65等为历史快照。用户在UTC2026-10-18 17:29左右再次要求接下来5小时持续工作，当前优先自动媒体衔接、两端实包与清洗权限/降级缺口；无需等待人工操作的检查正常推进。

- **8509实包与GUI、后续媒体交接。** Windows构建原79331及真实安装原20686均退出0；安装自动复用现有FFmpeg/FFprobe。已从Explorer启动安装目录EXE，真实GUI任务2语音识别、任务3整理翻译完成，用户在现有音频准备后确认出声；不能把此结果当完整模式/人工试听通过。细节见`validation/windows-8509-install-and-gui-20261019-01.json`；已安装库真实mpv同流单项1/0/0见6d58c8c。providers代理正复用既有TXT completion/attach模式补音频导入及Prepare媒体交接；不重发已完成ASR/chat、不改清洗协议，不再深挖没有证据的冷启动/broker问题。Android实际双ABI JNI重编成功、固定8509 attempt02整包中，attempt01身份检查失败保留。
- **本机下一版隔离分支。** 用户直接要求fork当前源码；`C:/Users/1/Documents/OMP/working/native-offline-next`与`codex/native-offline-next`独立开发，起点8509，首版发出前严禁merge/cherry-pick。主线不再为本机Whisper/CTC/Silero模型试验等候；独立代理当前只做源码/格式检查，编译与真模型不提前宣称通过。详见`validation/tasks/native-offline-next-isolation-20261019.md`。用户最新清洗建议按现有协议收窄权限、非法候选拒绝后回原句、合法修改发布前核对、基础内容/时间证据仍严格；不新增第二处理链或状态机。

- **最新范围覆盖旧本机必达要求。** 用户明确本轮先上线云制课、媒体播放、Windows/Android可用；本机模型/离线制作延期下一版，Whisper不再重复试验，不为模型阻挡发布。Windows脚本默认不带/不编Whisper与ORT，显式IncludeLocalModels才准备；安装助手及FFmpeg/FFprobe仍是当前范围。Android保留已有装配及真实ABI/原生输入守门，不为缩范围跳过已打包内容校验。TXT文字阅读与音频对齐分清，不用文字模型伪造时间戳。用户授权其离开后持续工作5小时，已授权事项直接推进，人工听感仍留待本人。

- **当前验证与提交。** 客户端00eb050已提交，完整Flutter229/0/32、analyze0、132输入不变。全Rust762/0/18+strict0、499输入不变；随后只补真实Whisper原件的测试oracle，媒体5/0/5+strict0，不再跑模型。Whisper短样本正确保留正文、原件与退出证据，但候选词戳有非正区间，诚实降级words为空；旧强制非空测试首轮101保留，不宣称词戳能力通过。TXT第二轮得到3句阅读稿，尚未证实可播放对齐；模型工作按最新裁定停止，证据保留。真实云短课采用已授权20.16秒文件与豆包/DeepSeek/方舟；旧未知请求不自动重发。

- **最新裁定与当前分工。** 用户确认本轮运行时零手装Python；模型推理/对齐走已有Rust端口后的原生Whisper和ORT，Dart不写算法，不新增OMP服务端，详见任务书6cd7a8f。Windows安装时自动发现/复用FFmpeg/FFprobe、缺少补齐并保存路径，极客/未来商业版共用，另见 `validation/tasks/windows-installation-dependencies-20261019.md`。course代理实现原生worker+既有Windows30s会话，playback代理实现Windows原生CTC/portable inspect/两入口装配，providers实现模型导入/去程序手填/薄壳接线；root实现environment/runtime_paths与安装模块/整合验收。用户针对unsafe要求“先不改先想方案”，现有Windows-process与生成FFI禁止为消除关键字而改动。全局仍45/65，0/5。

- **上批真终态已归档，不重复测试来改写历史。** d39de97文件ASR普通及Rustls多包回归15项/strict0。命名后端87b773b及UI337fb9b已提交；完整Rust745/1/20（唯一失败为共用fixture同PID时间戳重名撞表），原子序号夹具修fd1b8a7定向9/0+strict0；491输入/75字面include覆盖。完整Flutter223/2/32、分析0，新增TextField使两个旧生命周期模拟暴露SDK合法性问题；633c15c仅修测试后关闭19/0、整App分析0，225不同case有组合通过证据。正式分别 `validation/queue-display-workspace-20261019-01.json`、`validation/task-names-full-client-20261019-02.json`。不得称最新单次全workspace/全Flutter零失败。当前87/8f固定clone只做过本地同步，没有启动SDK；原生化完成后重新固定同源两端，不覆盖旧5948/7720包。

- **四小时证据不是待跑模型。** 只读复核现有 `validation/windows-4h-asr-final-20261018-01.json`，480/480连续chunk、原件哈希链、双进程真实退出和完整2351次内存采样均与旧正式收条一致；无需重推四小时。最终NeedsManual/segment的原因为未配置语义服务，不能称完整制课，也不是当前GUI/Android内存或新原生worker的证据。新复核摘要在 `target/windows-4h-evidence-recheck-20261019-01/summary.json`，未重复Git同一验收。

- **最新固定5948两端包已构建；Windows文件制课45000081正在复现。** 两端均复用旧缓存，1062源输入前后不变；Windows原93141实际0（6分17秒），真实ZIP解包/PE/通知三检查0，正式 `validation/windows-package-5948f218-20261019-01.json`；Android正式 `validation/android-package-5948f218-20261019-01.json`，尚未安装新包/代签人工。5948全Rust736pass/0fail/20ignore及strict0，全Flutter216pass/0fail/32envskip及analyze0；前轮733/1失败原件保留。当前实际Windows仍7720，正常启动支路设置保存明确成功，FFmpeg/FFprobe已由用户正确填写，无须重填；用户报告文件ASR超时，root只读确认任务1保存WS15/45000081及完整厂商原文，未重试或发送其他素材。providers文件通道每包后读响应而现有夹具仅单包，playback代理优先补本地多包/无中间回复控制，不先断言clone超时传播就是现场根因，不做真实API质量探测。45/65及人工0/5不变。

- **名称与列表整理本批另行收尾，不混入5948。** 任务书 `validation/tasks/queue-names-and-dismissal-20261019.md` 已提交。共享Rust元数据迁移19、queue_submit外层display_name、queue_rename、终态且原生退出后queue_delete隐藏、课程重命名由course代理准备；薄Dart保留原始文件名、名称编辑/重放身份、基于后台allowed_actions操作由providers代理准备。原文件/raw/已完成课程和请求收条不删，活跃任务不隐去；两侧尚待本批实际测试/各自提交。SDK通道刚释放先给文件ASR窄复现，随后按批验证。

- **纠正旧路径判断。** `validation/windows-gui-queue-cold-start-20261019-01.json` 已记录MSIX进程对Roaming主库路径的投影，旧0/4项对照不是独立物理库的完整证据，不能认定资料丢失。root通过既有Explorer正常启动同一7720 EXE后由用户重新填入服务，当前窗口1510344；未复制/合并/恢复SQLite、加密凭据或配置。普通启动这次成功保存尚未再次冷重启，旧设置冷启动收条只证明其原运行上下文。

- **45/65=69.2%，Windows设置冷启动项已实际通过。** 用户亲自保存模型服务，root通过系统文件选择器补入既有FFmpeg/FFprobe并点击保存，正常关闭PID40584、重启同一7720 EXE为PID17796。文字两模型/四用途、豆包文件和实时两用途及三卡非空掩码密钥保留，设置1360B/SHA256前后相同，正式 `validation/windows-settings-cold-start-20261019-01.json`。仅增加Windows设置检查点，不代替麦克风、完整制课或最终包。GLM已被用户停止，root接手GUI；每次点击前告知具体按钮。冷启动进度页及刷新均显示0项，与旧4项只读快照不一致，专属只读核对中，不宣称资料丢失、不重发旧请求。

- **模式产品定义已由用户重新明确，ADR-CODEX-10落地待新包。** 两模式同处理音频/清洗文本，唯一差别为句末自动暂停；Mode保留位置/句子/playing或paused，不换轨/重开/自动发新Play。文档批eaca5c8，Rust0168700定向313pass/1既有ignore及相关strict0；Dart de3fcf6定向34pass含4个真实mpv对照、分析0。全workspace32685实际test101（733pass/1实时握手取消fixture失败/20ignore），严格Clippy0，485源前后不变，正式 `validation/playback-workspace-20261019-01.json`；原失败保留，providers只读定位后准备受控同步验证，不用延长等待掩盖。course代理正在窄修缺少解码工具的受理错误及公开提示，Android全Flutter等待其源码冻结及root放行。

- **7720人工反馈与静音修复证据分开保存。** 用户确认显式选第2句从第2句开始并自然停；连续/逐句往返点播放仍无声/不动，要换句再换回，故人工0/5，见 `validation/android-listening-7720dcbc-20261019-01.json`。现装两端7720尚未含新Mode及a691静音修复。新a691 headless对已有真实云结果只做本地attach重渲染，18390..18510ms的1920帧全零、总322560帧不变，无新API/模型；原任务9原件/9派发/18审计及原文件均保留，详见 `validation/shared-mute-cloud-rerender-20261019-01.json`。不把离线字节验收代签人工试听。

## 当前接续快照（2026-10-18）

- **7720 Android整合诊断包已保数据升级并正常启动。** 构建原97724实际0，1041输入不变，双ABI/16KiB/默认loader/通知检查通过；APK SHA256 `31f482d693df2420466ccc19d7b68c538f36a1f0b710c61b0a46e9c185a1f513`。root安装12599实际0，正常am start后PID3796、前台窗口为正式OMP，详见 `validation/android-integration-startup-7720dcbc-20261018-01.json`。仅本诊断包开启默认关闭的数值播放trace；开发签名、不作为发行身份确认。未自动播放/录音，选句及换模式实听仍待用户复测，人工0/5、44/65不变。Windows使用既有geek-client-source-01/W缓存从同一7720构建；用户另授权清理旧编译缓存，当前两端缓存、主target/debug和GLM可能使用的主app build/.dart_tool明确保护，源/模型/课程/原件/DB/包/验证证据不删。

- **整合前最终批已验证：仍44/65。** Rust `1fc4470` 全workspace723通过/20显式忽略，严格Clippy0；完整Flutter209通过/31环境skip、完整分析0，88输入前后不变。详见 `validation/speech-services-workspace-20261018-07.json`、`validation/speech-client-final-regression-20261018-01.json`。波形7控件与小屏18场景通过；模拟窗口不等于真机性能。选轨缺陷已实际复现并窄修（85eaef1）：目标audio==source也执行既有URI选轨，之后seek共享绝对时间；WAV同源/WAV外轨/MP4三真实播放器对照通过。该缺陷不是已证实的Android归零根因，下一包开启默认关闭的OMP_PLAYBACK_TRACE诊断，人工仍0/5。不重写Rust模式算法，不引入单句偏移/双书签。

- **真实云短课结算已通过，清洗降级单列。** 新同源host1fc4470、原64795实际0，37.365秒、3句、9份原响应全部attempt1，导入和Prepare均Completed；重开同UUID无新dispatch，业务digest与导出不变，两个actor正常退出且reader join。正式 `validation/real-cloud-course-short-20261018-02.json`。Eleven词戳存在但confidence为空，句3实际Delete又无grounded/ts，故静音计划为空，raw=clean；不能把这轮降级归因为‘无词戳’，也不能宣称静音/全面um过滤已通过。原01结算失败和02初始化失败均保留。下一步构建两端固定整合包；Windows导入/进度取消恢复/设置重启三GUI项由用户明确交GLM，任务书 `validation/tasks/glm53-windows-gui-closeout.md`，不重复逐供应商整课或未经协调派发新云课。

- **711实机播放复测仍失败，优先定位。** 用户分别确认“切连续从第1句”和“切回逐句明确选第2句仍从第1句”；711修复的是旧Clock误发Play路径，不能据此宣称现场选句问题已解决。播放代理正使用实际libmpv及media_kit无窗口链路隔离定位，原三句自然停和循环暂停分项保留，人工0/5。用户另确认Android录音/停止、60秒结束、文字可编辑；缺输入框下波形，Android代理补控件显示，实际服务模块接线尚待验收。

- **当前44/65=67.7%，通用语音配置完成。** 用户确认选ElevenLabs v2 realtime后实时用途出现并保存，且明确认可配置项完成；根711同签名升级安装99028实际0，重启PID28302后公开UI仍scribe_v2_realtime/实时Eleven/文件LocalWhisper，课程保留。正式 `validation/speech-config-persistence-acceptance-20261018-01.json`，不读取密钥、不扩大到新Doubao wire或实际mic。711播放修复已装，用户复测‘第2句回第1句’仍失败，详见上条；新通用型号标签/中文指引4c56076已11target/分析0，未进711。豆包实时共享codec+目录/装配定向在独立providers代理执行，不改旧bigmodel身份。um判分现象因本试听课仅导入+attach、尚无prepare/delete，现有core判分未证实删除后漏免责；cue无词戳时声音保留是明确降级，须给用户说明，不能加全局um黑名单或伪造删除。

- **用户明确追加豆包2.0实时听写，复用原语音模块。** 现文件WS本来发送 `volc.seedasr.sauc.duration`（2.0），但目录标签“本地文件流式识别”是传输描述，不是控制台模型名；当前麦克风只实现ElevenLabs，不能把文件能力宣称实时已通。新增由providers负责豆包二进制协议/资源版本/APIKey与事件归一，bootstrap仍只装配，两端60秒录音/草稿/停止/编辑/提交复用既有流程，不新增OMP服务端。供应商目录增加可选model_labels，界面仅显示共享目录提供的名称，持久化模型标识bigmodel及旧任务身份不改；同一profile/凭据可分别选入文件和实时两用途。OpenAI实时/三家分别业务质量回归/上传费用提示均不新增。本轮仅查官方实时接线参数，不重新审核用户接受的厂商错误契约。当前711播放补丁候选独立构建，新豆包能力未完成，不预先加进度。

- **固定清单更新43/65=66.2%，仅增加错误展示模块项。** `validation/vendor-error-module-acceptance-20261018-01.json`：厂商契约采用用户已认可底稿；2af完整Rust718通过含错误提取/公开详情/持久化重开/旧JSON兼容，客户端错误展示21通过/0skip和分析0，六输入当前hash与原回归一致。HTTP/WS与原业务码/原因/可选请求ID分别展示；不添上传提示/费用检查，不自动重发未知请求。最新两端整包、设置冷启、实际录音和人工播放仍未通过，不将此模块范围扩大。Android原41292固定2af双ABI构建进行中；播放同代Clock误触发play已定向红→绿，正在最终客户端回归，之后新固定提交仅Dart补丁增量打包。

- **人工试听发现选句与播放起点不一致，待修复。** Android a21fe3ef，用户先确认3句自然pause不截词不串句/不自重播、句1循环后pause保持停止；随后连续从句1播入句2→pause→逐句→选句2播放，实际听到从句1开始。只读UI仍显示逐句/句2/播放按钮，不能以UI停态代替实际听感。播放代理暂停补素材，优先按此单一路径查旧AB/范围及选句命令映射；不臆定原因、不让用户重复整轮。正式validation记录已写，素材B未通过，人工仍0/5、进度42/65。

- **最新固定源2af73ec全量验证完成，开始缓存复用构建。** Rust原45150实际0，104父target去重统计718通过/0失败/20忽略；严格Clippy原16905实际0。正式 `validation/speech-services-workspace-20261018-05.json`，含任务身份分操作、纯文字不受speech切换影响、持久云身份及厂商错误回归。Android旧候选a21已保留数据安装并正常GUI准备首份试听课：用户明确批准停止任务9，任务10完成3句，SAF选择配套WAV并准备；用户确认第1句尾词完整、不串句、不自行重播。详见 `validation/android-listening-a21fe3ef-20261018-01.json`，整段尚未通过，0/5不变。Android复用原geek-speech-source-01缓存构建2af，Windows先核旧geek-client-source-01/W缓存，单重编译窗口；不把旧包当最终修复包。进度42/65。

- **录音/设置与新host接线验证已保存，待两端整合包。** `validation/voice-settings-native-20261018-01.json`：首批25项存储/冷启动通过，4项录音夹具缺异步取消收条及1项Dropdown getter不兼容已修，原断言保留；第二批4录音+3设置+1真实新DLL到本机WS接线均通过，4800字节及草稿/最终文本已核。完整Flutter原1441为193 passed/13 skips/1旧设置标题断言失败；仅更新实际“文字服务配置”后原72897定向4/4通过，六变动文件分析No issues/0，原完整分析5条info已修。不是新跑的完整零失败全套，也不是实际麦克风/Android权限/最终包冷重启。原3796同源debug DLL+headless构建0。记录后提交客户端小批，再从固定提交构建两端，不带入其他AI未提交产品文档；进度仍42/65。

- **合并文件ASR模块项已按用户范围完成：42/65=64.6%。** OpenAI/ElevenLabs文件multipart、豆包本地文件WS回退共用providers归一，11项文件协议合同及3项共享队列/SQLite/重放控制通过；供应商API可用性采用用户已明确确认的结果，不再逐家重跑客户端或构建。验收依据单列`validation/file-asr-module-acceptance-20261018-01.json`，不声称OMP新增真实账号调用、整课或最终包已通过。录音/设置首轮25项存储/冷启动通过，4项录音测试收尾与1项Dropdown夹具编译问题已修，第二轮4录音+3语音设置+真实新DLL到本机WS的1接线全部通过；全客户端第一次193 passed/13 skips/1旧设置标题断言失败，现按实际“文字服务配置”修断言，定向复验及5条info清理后分析进行中。新host DLL/headless已真实构建0，尚非新Release包。

- **本轮审计修复与播放并行验收。** 受理时保存云/显式本地ASR身份到任务payload，云身份含provider id+model，执行按保存身份查找；缺少云选择及本地配置时明确拒绝，服务发布仍同步重建Ingress。原55381定向30项全部通过，含指定两条身份回归及原生取消/恢复/重放。普通POST 5xx仍为未知结果，只有尚未发音频的WS握手5xx标Unavailable；持久退避后仅显式重试。豆包期限改为实际发送时长加响应预算，HTTP超时不变；38项providers、2项core及4项App重试控制已过；共享拼接19项加App1项通过，全workspace/all-targets/all-features严格Clippy通过，合计94项定向。03全量失败原件保留，未称最新全workspace通过。播放专属subagent已完成Windows原生3范围及Dart30项/分析0，提交546c59d；最新两端包和≥5段人工试听仍待验，不勾选检查点。F1用户已采纳“适配器统一字段、共享Rust拼接切句”，只修共同空白边界，原词级cue/raw/请求身份保留，已完成材料不迁移；该窄修及其集成控制现已通过。仍41/65，不凭源码加进度。

- **语音服务整合批准备保存WIP，尚非验收通过包。** 共用providers新增三家文件ASR、ElevenLabs实时、统一公开错误详情；bootstrap装配、队列、FFI/headless、设置保存与两端录音界面已接。实际pub get0、FRB生成0；初轮工具PATH缺失已修，原日志/进程记录保留。Rust01暴露旧429断言和时间戳测试库撞名，已按错误分类+详情断言及独立序号修测试；02进一步暴露PCM受理仍用Whisper身份，现Ingress随生效配置捕获实际ASR身份；专项错误详情持久化已过，成功制课控制又揭示业务完成仍记纯文字服务身份，已与任务的复合身份统一，原61559正跑03全workspace/all-features/no-fail-fast。未称当前全量通过。用户已确认API可用并提供父目录api-keys.env；仅核配置变量名，密钥不输出、不入Git，不重复可用性探测。319f设置修复包实机部分结果已直接保存validation/android-services-{candidate-static,device}-20261018-01.json；新云ASR/录音尚未打包。Windows可恢复分块当前仍CPU，本机RTX4060约8GB与CUDA版Torch仅只读确认，尚未实际CUDA推理，不冒充GPU已接。

- **用户进一步明确最少验收范围。** 原建议62/63/64合为一项服务商模块/API可用性，归一输出后直接复用本机Whisper制课链，不逐家重复业务全链/构建。原65/66分别验证交互与客户端→共用服务配置模块连接，后续判分/保存等既有业务不重复验；原67不单列三家实时/额外切题门，复用停止和会话机制，新增实时连接只检查正确接入。原68上传前说明/费用提示/费用检查/计费全部取消，极客版仍无OMP服务端。当前65项结构已合并，不新增或凭推断勾选；API真实可用、受控适配测试、UI接线证据各如实记。

- **用户要求查验新文档：方向正确但尚有七类范围/契约遗漏。** 只读核对当前Productmanager正文和图表，`scripts/check-drift.py`实际0/23对，仅标题与ADR标记，不是全文一致性。清单见`validation/reviews/document-scope-review-20261018.md`：ADR07首发仍本地主导、三家逐家WER门、上传同意拦截、Android无条件离线回退、60秒录音及错误展示缺项、实际BYOK适配接线遗漏、数据流图请求键仍误写内容哈希。未覆盖/提交他人修改；当前代码继续依据用户最新直接裁定。319f46f Android原73113已actual0，独立检查90687四步均actual0，包SHA2134d4b9624257225023f688d3407a119a76b5d4ade3c48d386969cd54021278；尚未安装，不含新云ASR/实时麦克风，进度不加点。

- **用户确认服务商处理模块可独立交给子智能体。** 复用现有`linewise-providers`作为共享Rust适配边界，不另建重复层：负责供应商目录/能力、地址/认证/模型/参数、响应归一与公开错误；`bootstrap`只装配生效配置，`app`只管制课/听写等业务，Flutter只收输入并展示。增删已支持服务商通常只改目录/配置；新增协议只改适配器，新增业务能力才调整界面/业务契约，不能承诺任意第三方都仅换Key。极客版调用链为客户端→共享业务→服务商适配器→第三方，无OMP服务端。未来托管端复用此边界，但当前不实现托管代理。模块可由独占子代理开发，主代理整合共用接口和一条真实闭环；不逐家重跑完整客户端验收。

- **最新用户范围修正已落实到进度清单，优先于旧文档中冲突门槛。** 共65项、41项已验收（63.1%），旧41/60留历史。Windows本地离线制课保留；Android目标设备若本地Whisper不可用则移除离线选项，不再反复试模型。三家文件ASR共用流程，以一家真实闭环+其余协议差异验证，不逐家重复客户端全量；实时听写先接一家，三家实时和额外切题验收不作本轮要求。麦克风交互为输入框/波形/录音与停止按钮，最长60秒。上传前无发送对象提示、费用提示/检查/确认；失败显示供应商状态、错误码和原因，密钥脱敏。客户端直接供应商，OMP服务端不在极客版范围。进度新增配置、文件ASR、两端麦克风、错误展示五项；不采用此前8项建议。其他AI正编辑Productmanager文档，本批不覆盖其改动，后续核对本条裁定一致性。当前providers错误详情与UI贯通尚待代码完成，不能写成已实现。

- **用户单次低内存实验已真实通过，默认规则未降低。** 用户先同意约3.35GiB尝试；实际预检期间余量降至约2.35GiB，模型未启，失败原件保留。随后用户明确允许“这一次低内存实测”，工具仅在显式flag下改为观察模式，默认3.5GiB仍保留；17项既有离线控制通过。原95s任务UUID `01a14cae-6a97-7e00-b837-66062e1f0fb4` 用原bea00ce3 headless/相同模型和端点CAS Resume：原块0/1原件不变，新一代仅块2/3，四块manifest核验、任务Completed/22句；父33184实际exit0+reader join、模型14840同HANDLE退出，外层42196 actual0。08:48:38Z→08:51:14Z（155.25s），启动空闲2,581,815,296B，31次采样最低658,739,200B；两次进程采样见到历史峰值≥2,386,976KiB，不是完整峰值测量或Android App PSS。正式 `validation/windows-shutdown-low-memory-continue-20261018-01.json`；一例成功不能证明所有模型都可低内存运行，不设新全局底线、不作真实语义服务或最新GUI恢复通过，仍41/60。工具as-run副本和此前sandbox临时目录失败均保留。新319f46f整合Android在模型全退出后由原73113启动，source980/prior5863，单SDK窗口；Windows随后。

- **七家模型选择和设置修复已完成源码回归，待整合新包。** 最终正式 `validation/service-settings-and-models-regression-20261018-01.json`：31项设置专项通过，完整Flutter165 passed/27环境skip、analyze No issues/实际0，79个lib/test/pub输入不变；生成桥后完整Rust660 passed/20 ignored及全workspace严格Clippy0。随后仅FFI私有bootstrap helper改变：按当前profile引用加载密钥，共享引用一次，保留安全存储历史；未引用的旧空/控制字符密钥不再阻挡修正保存，当前引用无效仍拒绝、缺失仍使用时NotSent，`HttpRegistry::new`仍唯一配置校验。此后整个FFI lib20 passed/1 ignored（含4新控制）、严格FFI Clippy及新host DLL/headless构建均0，318输入不变。新DLL真实transport3 passed/零失败跳过，含模型metadata回环GET及真实入口的无效密钥拒绝→有效新密钥+无效孤儿成功→实际制课夹具，不是用户真实服务。此前客户端01/02失败与03受控停止原件保留；03混合FakeAsync/文件IO的测试重写为纯UI控制，实际本地文件保存→新controller读取另用普通async回归。真实手机保存问题原因尚未定，不能将上述两种拒绝路径认定为用户现场；须新包保存成功再冷重启核对。用户已同意的新客户端教训记入指定错题本“历史密钥与当前配置引用”条目。下一步以本批验证源码Git冻结，Android/Windows串行构建，避免再安装旧0fa。当前仍41/60。

- **用户明确新增七家服务模型选择，共用后端已通过32项定向回归。** OpenAI、DeepSeek、火山方舟、GLM、Kimi、Mistral、Upstage Solar；Kimi国内/国际分开，共8个预设。共用 `providers::catalog` 提供离线目录和显式metadata GET，标准chat端点派生同源models，自定义仍可手填；HTTP不重定向/不隐式重试、只返回公开错误。按官方已确认能力：OpenAI/DeepSeek/Kimi/Mistral取服务列表，Ark/GLM/Solar提供明确标注的官方参考模型，不能把兼容OpenAI当作支持所有端点。服务商及URL判断仅Rust一处，Dart只收输入/选ID/展示来源；headless同共用模块，元数据不派发制课任务、不替换生效服务。当前32 passed/0fail/0ignored，含7目录/受控TCP合同及headless RPC，见 `validation/service-model-backend-regression-20261018-01.json`。两份官方核对在 `validation/reviews/service-models-{ark-glm,kimi-mistral-solar}-20261018.md`，没有用户密钥或真实账号调用。源码及生成桥已接，Flutter全量02为163通过/1新增小屏滚动测试失败/27环境skip，正针对实际滚动修复测试；未安装，不加41/60检查点。未来服务变化仍走这同一目录/适配边界，本轮不做自动模型选择、价格推荐、账号计费或制课前探测。

- **0fa字幕选择修复APK实际构建与静态检查完成。** 原72742 actual0、07:30:06Z→07:52:37Z，962源/4885既有文件保持；APK130258072B/SHA9a12e190762e4a8ddcb3e5e46a7cdfc27b9429f7dcbd83579afcc57fb41e0c78。独立27941的baseline/ORT/notice/merge均actual0，汇总 `validation/android-picker-candidate-static-20261018-01.json` SHAa153ba0ab2d8c09806b04e12db07d09bb0f85b3998433fed9cf28cef4d42dab6；未安装，不含后补保存反馈/模型列表。避免让用户再填一次旧界面，待本批整合候选再实机验证。0fa Windows不再单独重建，后续统一以整合源构建。不是原VTT已实机可选，不移记完整制课或持久化通过。

- **保存反馈修复源码已备，当前仅格式/静态审查通过，功能回归待构建窗口。** UI按钮改“保存服务与工具设置”，保存中禁用服务/密钥/工具字段，按钮旁保留上次结果且Snackbar即时反馈；文件发布后才报“服务配置校验通过，设置已保存在这台设备”。原Rust规则只改为9种公开固定失败码，现有FFI签名不变；Dart仅剥离已知FRB backtrace后缀并精确白名单翻译，未知错误不展示原文。SettingsStore将公开原因带到controller；失败仍保旧文件/旧凭据引用。另去掉MemorySecrets.resolve对insert已验证字符串的重复扫描，保留缺失/锁错误、EnvSecrets外部输入校验。新增回归覆盖按钮处失败可见、修正再保存、新controller读取、保存中禁止编辑、已生效配置后两次业务调用不再configure，以及FRB已知/未知错误。四Rust rustfmt与全diff检查0、Dart format完成；尚未Flutter/Cargo测试、未安装，不作通过。下一步先等72742实际终态再以单worker验证，避免低内存并发。

- **用户提出模型名未知的体验缺口，尚属待落地建议。** 当前保存校验不联网验证密钥/模型存在性；非空但错误的模型名会在真实请求失败，不能当成本次保存失败已确认原因。已核官方OpenAI/DeepSeek均有GET /models（`https://developers.openai.com/api/reference/resources/models/methods/list`、`https://api-docs.deepseek.com/api/list-models/`）。建议设置中主动获取列表、选真实id、保留兼容网关手填；只在设置触发，不在制课时反复获取。不把列表成功写成推理/JSON能力已验证；未实施此新能力，不增加发布门或检查点。

- **最新用户更正与优先修复：#39 设置冷重启尚未通过。** 用户未见保存成功、只见输入区域闪动，重启后服务卡全空；此前“已保存”答复不再可作真实服务测试前置。配置先纯本地校验再发布，拒绝后保留页面编辑，而 notice 在页顶、按钮在页底，存在明确反馈缺陷。同 endpoint/model 的文稿整理与独立核对在共享 Rust 被拒绝是可复现路径，未认定为用户的具体原因。main 正补保存按钮旁结果与 Snackbar，只有配置通过且文件发布成功才提示成功；共享 Rust 输出固定公开校验码、Dart 只翻译展示，不复制业务规则，不显示原始异常/地址/密钥。业务导入/整理/翻译/重试已直接复用生效配置，没有重复整份 validate 或 API 探测；不添加缓存、试请求、账号或支付。修改尚待回归和新包。0fa Android 原72742继续，固定源不混入本批；低内存时不再并发测试/模型。

- **a1 Windows 完成、真实播放尝试的边界已核实。** build72051/headless70725/static/native87770实际0；两正式JSON `validation/windows-client-candidate-static-20261018-01.json`、`validation/windows-client-native-contract-20261018-01.json`，24+1 passed/零失败跳过、22新DB，不是可见GUI/模型/用户试听。a1自有坏窗口任务8已正常停止并保留失败原件，真实SRT任务9到Segment/AwaitingRetry，四用途尚未生效；未重试或完成，也未播放。详见 `validation/android-playback-functional-{a1,handoff}-20261018-01.*`；原octet-stream VTT仍待新0fa包实机。当前41/60不变。

- **Android MIME选择修复通过定向回归，下一候选待实机复验。** main共用 `_pickSupportedFile` 在Android字幕/bin/onnx入口以any选择、再按扩展名检查，保留Windows/custom、音视频选择及模型实际内容校验。7新增+6既有模型导入共13项最终实际passed，changed-source分析No issues，原会话42667 actual0；首轮61316 tests13通过但多余test import使analyze actual1，原记录保留，仅清理导入后通过。正式 `validation/android-picker-filter-fix-20261018-01.json`（SHA76e2658be63d0524979f7d115aceba2aad5acd48760334f6f9e8e08ff5c8497a）。测试不替代原octet-stream VTT在新APK实际可选。永久PowerShell `scripts/seed-android-cargo-cache.ps1` 仅向新独立目录普通复制已退出Android Cargo缓存并保mtime，仍正常Cargo判断；小文件复制/source不变/已有目的拒绝/build_tool排除控制通过，`validation/android-cargo-cache-seed-controls-20261018-01.json`，未实际热启或承诺零重编。此共用积木供多候选构建入口复用；暂不实现共享可写缓存、二进制直装或跳过编译。

- **新增播放与只读性能并行，平板UI只有播放代理操作。** 6次/79.3秒完整App基线同PID/starttoken、前后OS退出记录字节不变，PSS362273..481243kB、末368354kB；真实阶段为picker及新SRT入队被旧任务8阻塞，非播放/识别压力或取消释放验收。直接保存 `validation/android-client-idle-memory-20261018-01.json`，400MB仍仅优化目标。播放代理的独立SRT派生fixture正文与12端点相同，已正常可选并入队9；原VTT灰置失败保持。root查到旧8正是 `android-failed-projection-default-20261018-02.json` 中自有bad-window测试UUID01a14ba6-881c-7791-8cd1-08906d4a625b，旧ui-new-terminal.xml SHA4259d8e3bacc9dfeab4d78392f13a08d2fa12ff8a12a37d2302a2d9d616a822f与当前任务编号/状态匹配；已让播放代理正常UI停止该旧测试，保原件让9继续，执行结果仍待回执。≥5人工听感仍用户确认，不用自动状态代替；仍41/60。

- **a1已实机更新/正常默认启动，发现真实字幕选择器问题。** 原安装11906 actual0/Success，不卸载不清数据；手机公开base.apk SHA等于已验包的ac040af...，普通MainActivity COLD启动actual0、界面可见已就绪及旧en单句阅读稿。只验证可见旧课，未读取安全存储/密钥，也不声称全部资料已核。专用Download目录通过媒体扫描后显示两素材，但 `OMP-course-short.vtt` 在系统MediaStore为application/octet-stream，DocumentsUI节点enabled=false，custom窄MIME不能选；本次VTT导入未派发。正式 `validation/android-client-device-smoke-20261018-01.json` 记录部分成功/失败及截图/XML原件，不当真实API通过。android子代理仅在main platform.dart共用picker helper调整Android字幕/bin/onnx选择，并补7针对controls，尚未SDK验证；原冻结a1保持。Windows同源短W映射原为空→归属核对后实际建立，root原会话72051正在构建。待其完成后客户端定向回归，再出修复APK复验；仍41/60。

- **a1ef613 Android 正式包和独立静态检查已实际成功。** 原构建会话60052实际exit0，build子命令06:25:13Z→06:52:33Z实际0；946源/3832旧文件保持、工作区clean。APK130,258,072B/SHA `ac040af531fc2b9b883e0b7d3eb0bfc7d2ebe79a869dd8703a917b04b3697f5e`。原检查owner12313实际exit0，baseline/ORT/notice/merge四个实际子进程均0，18库/双ABI/ELF与ZIP16KiB/官方ORT原字节/JNI/默认加载/AOT与公开开发证书、26通知文件核验。直接保存四份原结果：`validation/android-client-{candidate,baseline,ort,notice}-static-20261018-01.json`，汇总SHA7189f25c929eb9621f1c4bc35477f07fcca08cf23e2e118a20f09a44a5f21544。未安装、未真实API/模型/手机性能；开发签名与来源8缺口保留。下一步保数据更新用户已授权设备，默认短VTT→绑定WAV→整理翻译；Windows随后串行，不加检查点，仍41/60。

- **手机短素材说明已纠正一个操作遗漏。** VTT 导入的请求本身不携带先选中的音频；须打开本次字幕结果，在“文稿审查”用“准备对应音视频”绑定同一短 WAV，再点“整理文稿并翻译”，最后打开新完成任务的结果。人工清单已列出实际按钮与导出课程 JSON 的业务证据边界；未改冻结 a1 源码、未调用真实 API，不算功能通过。Android 原会话60052继续双ABI编译，模型启动底线按已批准的3.5GiB执行，构建期间不启动模型。

- **后续真机素材与3.5GiB实际启动检查已就绪，未新增制课通过。** 新自然20.16s WAV/六完整cue VTT在 `target/android-real-api-short-media-20261018-01`；root独立核原VTT indices7..12正文不变、十二端点统一减31389ms，WAV原样复制且与原归档配对，未重新解码或试听。两文件已ADB复制到手机新目录 `/sdcard/Download/OMP-test-a1ef613` 并核device SHA，未覆盖文件/安装/启动App/读取凭据/调用API。正式 `validation/android-real-api-short-media-20261018-01.json`、`validation/android-real-api-device-staging-20261018-01.json`；须等a1新包验后安装，用默认导入页选音频再选VTT，再按“整理文稿并翻译”验证真实文字API，不能把导入/回环夹具当真实服务通过。main现有 `validation/tools/windows_shutdown_asr_recovery.py` 已按批准改启动阈值/提示为3.5GiB，原17纯stdlib恢复控制actual0，收条 `validation/windows-shutdown-memory-floor-20261018-01.json`；未启动真实模型/恢复，旧冻结/as-run字节不改，a1 App构建不受此验证工具变更影响。原Android会话60052仍运行，仍41/60。

- **a1ef613客户端修复包正在实际构建，接续等待原会话60052。** main共享修复503c7a2、客户端a1ef613已提交；新干净工作区 `target/geek-client-source-01` 固定 `a1ef6130af1133e3d07b65122228e9559abb3347`，946源码、3832旧文件前后核对一致，六份Whisper源码=Gitblob=旧35a metadata后仅复用两SO/两JSON。prep `target/geek-client-release-preparation-20261018-01` 的freeze原会话14317实际0，既有JNI/source notice CLI实际0；root逐字核对模板仅四处身份替换、五份固定表hash及clean后，于06:25:13Z启动Android，原owner60052/Python9580，实际进程树收条 `android-live-processes-01.json`。日志已进入assembleRelease/固定media-kit依赖下载，尚未终态，不静默重启。旧W映射经归属/全build与native实际0/无consumer后核销，旧notices prep/windows-mapping-release-02.json保留。Windows、headless和两端独立检查均须等对应实际终态；复用已有检查脚本的身份适配已准备，未执行、无新归档器/模型/手机部署。用户手机API与连接已就绪；新包验后再安装，不移记35a/96，仍41/60。

- **客户端最终回归已通过，进入新候选构建。** 原会话48954实际exit0：完整144 passed/0 failed/27环境skip、analyze No issues；85个Dart/pub输入前后及保存时逐项核对相同。直接保存既有结果 `validation/overdefense-client-regression-20261018-03.json` 与 `validation/overdefense-client-inputs-20261018-03.json`，不运行额外归档器。设置真实来源初始化、晚密钥不覆写、失败可重试、暂停门显式确认恢复、非空小屏布局均包含；旧55567/16658/41938/52846失败原件保留，详见审查回应。用户已确认文字API保存、手机保持连接；下一候选须包含本批后再更新，不移记35a/96。当前模型资源底线已获用户明确改为3.5GiB；仍41/60。

- **用户最新资源裁定：后续模型验证空闲内存底线改为3.5GiB。** 本次明确答复替代此前保持4GiB的安排；单模型、与重型SDK构建错开不变，旧脚本/失败/读数不回改，新运行沿参数入口或新版本应用。与Android400MB优化目标分开。用户已确认保存的是文字模型chat/completions API；手机旧96才显示全部桌面路径，main/35a已有平台过滤，另补Android无需FFmpeg/FFprobe/Python的说明。客户端完整测试144/0/27已过，但52846最终因一处多余非空断言告警exit1；仅移除该标记后，原会话48954正在最终验证。未执行的新Python归档器已删除，后续直接保存既有测试输出；仍41/60。

- **共享评审修复已完整回归，客户端另在执行。** 原会话23012实际exit0：全workspace/all-features测试652 passed/0 failed/20 ignored、严格Clippy通过；316输入及71处literal include前后与归档时一致，正式 `validation/overdefense-rust-regression-20261018-01.json`。本批复用ASR首次解析、去掉重复plan guard/测试字段；executor不再新写Parsed/StateAdvanced，旧记录仍只读raw恢复；保留poison取消保护；修复重启后已受理取消的Interrupted任务被隐藏Cancel，未Stopped native仍不释放。两对状态图补实现说明，check-drift23对通过（仅标题/ADR守门）。用户API已保存并确认保留；Flutter原会话55567正在执行，尚无终态；新包须等本批完成后另冻结，35a不含此批，仍41/60。

- **35a新包实际接口也已闭合，当前测试索引切到35a。** 原root会话46185实际exit0；24接口+1默认加载实际passed/0failed/0skip，22新测试库、旧库自有副本正常升级及929源/2802旧文件保全成立。正式 `validation/windows-notices-native-contract-20261018-01.json` 55,738B/SHAa6954c07d4ee00341502b2b6489b739281c66f4454bcce09fa7480ac3bde9e77；索引 `validation/releases/geek-candidate-35a8c1b5.md`。不是可见GUI、模型或手机验收。main评审修复完整Rust回归已启动，原会话23012，期间冻结Rust输入，不并行模型或其他SDK；仍41/60。

- **35a Windows 与同源 headless 已完成，独立静态检查已归档，实际接口检查正在运行。** Windows 原构建会话43792、headless93338、静态62448均实际exit0。Windows ZIP 37,852,461B/SHA84ed3bf4e7aa987860daf9f7287ea179203fed9df26b665b44a73ec2f10604bf；正式 `validation/windows-notices-candidate-static-20261018-01.json` 25,384B/SHA8d05c5b4ea16a65e036ae9b198f54d0a350fcf7bba4d93c0912989f03a706ae9。929冻结源与2802旧文件保全、实际通知绑定通过；不是GUI/模型/手机通过。root会话46185现独占SDK运行同源接口，W映射仍归此轮，结束前不得核销。用户已本人完成手机安全/USB授权，ADB识别在线；等待其在App保存API，不读取密钥。main另有过度防御精简与设置读取竞态修复待回归，35a不含这些修改；仍41/60。

- **数值差异的单次对照及离线观察已归档，未发现可确认的生产修复。** 正式 `validation/android-ctc-onnx-numeric-diagnostic-20261018-01.json` 28,260B/SHAf2514896fc6c82d5f877808037f55cb8423ab87fbe6c37db285f58a4c819586b，root纯归档actual0；06/default及独立disable-all实际失败不改，全部被引原件/输入当前hash重核。关闭优化原始logits门仍false；仅NumPy读取三份小数组的offline02 actual0，9773元素ALL84/disable92超原allclose，337帧argmax及同f64的15词边界全部不变，最大概率差0.000372727/0.000132201只作诊断。多数超限项参考幅度小于1，但并非全部接近0，不能把差异完全归因于近零分母或图优化。首分析01错误要求NumPy位于隔离wheel目录而失败，保留script/log/actual1；实际七轮隔离wheel本就无NumPy，02沿用实际模型运行的全局NumPy1.26.4并记录真实module身份，未重新跑模型。生产ctc_onnx.rs无优化等级覆盖，pinned ort rc10默认ALL；未改它或数值门，未确认模型质量/完整TXT链。Windows43792仍进行，所有子代理模型/SDK执行禁令保持，仍41/60。

- **用户已裁定保持4GiB；35a Windows正在实际构建。** 用户对短CPU对齐实验3.5提议明确回复“保持4GiB，等资源充足”，旧审批问题已解决为不降门，不再作为待用户批准的可执行方案。此为本机模型测试资源安排，与Android400MB优化目标分开。root模型06及独立disable-all诊断均已actual1且子进程实际退出；后者raw allclose仍false/maxabs0.003074169，15词/边界0/conf差2.8133e-5不改变失败。生产Rust仍默认ALL，不改优化等级或数值门；只做保存数组的离线分析。SDK已独占：空W经检查后映射新source01且samefile/归属收条 `target/geek-notices-release-preparation-20261018-01/windows-mapping-owned-01.json` 保存；wrapper同目录 `build_candidate_template.py --phase windows --execute-fixed-build`，原root会话43792，phase start05:25:55Z，日志Building Windows application。该会话须实际终态后再headless/独立static/native，不因静默重启；W待所有本轮使用结束后按归属核销。当前无模型并行，不做GUI/手机操作；仍41/60。

- **CTC真实模型已执行，当前停在数值对照失败，不能拿旧内存预检解释05/06。** SDK和静态检查实际终态后，05:16:18Z单独观察available4,464,996,352B>=4GiB；05实际owner48681终态1，export child24040真实加载一次、生成参考及ONNX，但工具将ModelProto误传tensors(GraphProto)而AttributeError。原v2_3/05所有文件只读保留；v2_4唯一替换graph.graph，5项无模型控制actual0，旧错误复现与嵌套外部权重拒收成立。新06 root32293 actual1，export child43448 actual0、ORT child43368 actual1，严格前者退出后才后者，两个启动前仍>=4GiB。06导出377,822,046B/SHAfae649a33277035258f469f06852353d2c2b9499c1e06b5c086e07eb5cc19573；ORT实际CPU推理完成且未import Torch，15词/3句、原序与边界delta0、confidence delta2.199411392211914e-5成立，但logits np.allclose(atol1e-4/rtol1e-3)为false/maxabs0.0036357641220092773，因此整体保持failed_parity。正式 `validation/ctc-runtime-export-diagnostics-20261018-01.json` 6,670B/SHAe9a26c67b1bdd461c64fa17b99b3bee1595b4a3a32b715b72437117e4a0256a5；两个actual owner、child退出、所有顶层原件及各13保护输入当前重hash一致，root归档actual0。未运行Rust Session/长例/JNI/App；06严格成功前置owner只准备，不能绕过失败。下一步仅独立新目录、同06模型/reference、关闭ORT图优化作单次诊断，不重导出/换模型/改数值门/覆盖06；SDK仍空闲。Windows新35a尚未启动，当前用户候选仍6a9，仍41/60。

- **35a Android新通知包已构建并完成独立静态归档，Windows尚未启动。** 原root会话3704实际exit0，phase ended05:12:09Z；929源/2802旧文件与固定源clean成立。APK `target/geek-notices-source-01/target/geek-release/OMP-geek-android-35a8c1b5.apk` 130,258,072B/SHA1fa194323e61645e8a1518fe9b12064ba835153c7f15b6c89521c0c3659492bd，manifest22,408B/SHA0fc2991fe8c00f8e498a08c2f9f520f204a526e2d1896cc8231c6e856e489120。root新 `run_android_static_owner.py` 4,898B/SHA57f242b3515b2730d4fe6d95e41575f4fe3739c3c989c1bcee5c6404e9de6202 经peer只读核对后执行，会话19154 actual0；baseline、ORT、26通知、merge每一步实际wait/exit0/log/result均单独保留。正式 `validation/android-notices-candidate-static-20261018-01.json` 10,177B/SHAe095f60b36a3a02db8187e97f87839b06bbc66336dde5814bebec3d6f4ddadc6，root归档另actual0。18native/双ABI ELF和STORED ZIP16KiB、实际strip输出、四官方ORT字节、两ABI各5JNI、两ORT notice、AOT/loader/API3、原开发证书与26通知/catalog/Android mpv绑定均核；Windows mpv只属catalog声明。完整来源false/8 unresolved和distribution false保留，不是安装/JNI调用/真实Session/手机/完整App验收。05:14:30Z资源观察相关SDK/model actors=[]、available4,203,315,200B低于4GiB，未启动模型。短export05实际owner、免重编译短probe、独立148.8秒生产长窗probe入口、35a Windows检查及四路短ASR只准备；不得将准备或静态验包移记真实链。当前用户候选索引仍6a9，待新Windows包及实际接口闭合再整体切换，仍41/60。

- **35a通知补充的Android正式构建实际运行中，接续勿重启。** 冻结源 `target/geek-notices-source-01` HEAD `35a8c1b520c925e8b8e00c1d04c7904d714f3b1e`；root 独立复核929源、2802既有文件、两ABI Whisper六源。准备目录 `target/geek-notices-release-preparation-20261018-01` 中 `root-independent-review-01.json` passed；`build_candidate_template.py` 13,161B/SHA696d3756ec998666361e2b17b07158dd899ce5e83d9a25c9548f7b2338f1c890，`fixed-source.json` SHA7dd5bdb5182a39443eeb94ae68b95147765d9e4f09ca99901ef4b00194120f41。root session3704/Python28356于04:48:51Z启动，phase start04:48:53Z；04:55Z仍live，日志到Building linewise_ffi for aarch64-linux-android。此记录只证明构建启动与该时点存续，不证明终态成功。使用正常SDK权限、workers1/heap2GiB/cargo1；无模型、手机、GUI、安装或发布身份验收。旧W映射已核销，Android仅canonical C。独立baseline/ORT/new-notices/merge四脚本准备完，须原owner实际exit0后依次记录actual exit/log/result再合并；Windows仅在新Android静态门通过后创建本轮自有W映射。所有旧6a9脚本、失败记录、包及原库保留；当前用户测试候选仍6a9，仍41/60。

- **已补媒体运行库共用通知包与强制打包门，尚待下一候选重建。** `crates/linewise-media/notices/omp-media/` 共26文件（25内容+catalog），catalog23,607B/SHA753dc5718f38d3a663ab056dd2642eff3caa632762d0b84eced2b52e10725eab。绑定现有Win mpv d5f069…a5fc/ARM adf83f…75e1/x64 f030e9…aec5，不升级运行库；两端变化集中catalog及同一 `scripts/media_notice_bundle.py`，入口仅选择复制/资产根和验包，不各写一套规则。Windows通知来源实际官方652a完整提交，Android声明版本独立；FFmpeg LICENSE.md所引用LGPLv2.1/GPLv2另从固定ea3提交取原字节，与已有v3文本一起随包。producer完整配方/实际checkout、dirty、链接清单及ANGLE映射仍未闭合，catalog保false/8 unresolved，不冒充完整源码/分发批准。PS在heavybuild前、SkipChecks外verify-source，Win copy/ZIP verify、APK复制前verify、末尾源proof比对与manifest两字段已接；Gradle新增共用asset根。11新增+28既有控制/0skip、PS AST、真实source和Win/Android实际库字节格式夹具通过，原owner16273 actual0；40命名输入及原6a9包不变，formal `validation/media-runtime-notices-20261018-01.json` 15,112B/SHA7d21480168266d291ba063ce23111e4df38664c255d0a6cdeea128e09a4d359b。首01真实copy因producer深层40SHA目录WinError206/exit1保留，改短路径并保原commit元数据后02独立通过，最长相对58字符。正控只是MPV+通知格式ZIP，非完整/可安装App；本批未SDK/模型/手机/新打包，6a9仍作功能测试候选、不移记通知。下一固定源正式重建另验，仍41/60。

- **新6a9 Windows实际接口及默认加载已完成，当前测试包索引已更新。** 正式 `validation/windows-ctc-native-contract-20261018-02.json` 39,921B/SHA50978481a7c37b5a53c48c1d461f6c2b291bed9e2619be95c2e0fd7698ab9af4，root归档实际exit0；新ZIP DLL+同源headless实测24+1 passed/0failed/0skip，两个Flutter命令及原owner80183均actual0，22个新DB、896源/1795旧文件与原输入保全。OWN副本通过公开get_material+stdin EOF正常17→18，实际headless wait/readers join后冻结baseline，全部旧业务列/raw/Material相同，原库从未SQLite-open。首轮owner79467实际1/result58b84eaa…c573a保留：默认AppContainer无SDKcache锁FILE_WRITE_DATA权限，RM锁持有者为空、无Dart子进程，shared.bat吞拒绝后循环。root核PID44236/birth/parent42612/完整命令且无非conhost子进程后仅停止该自有cmd，stop收条保留；不删锁/不改SDK ACL。新的run_native_contracts_02.py只重定向输出native-attempt-02，reviewed断言和命令不变，require_escalated正常权限实际运行取得通过；旧wrapper/owner/原static archiver不改。当前包见 `validation/releases/geek-candidate-6a9fda95.md`；GEEK_QUICKSTART/人工单已同步新包并区分设备旧96安装记录。04:18:30Z heavyactors=[]、available3,201,441,792B，仍未到4GiB，故无模型导出/原UUID续推/四路ASR新运行，3.5未获用户批准。W:仍归本轮，等相关后续使用完核销。GUI/Android新安装/真实API/五段试听及媒体来源通知缺口仍在；不宣称公开分发准备完成或加检查点，仍41/60。

- **6a9fda9 Windows及同源headless已完成构建与独立静态核验。** 原owner77271/18660实际terminal0，结束分别04:02:05Z/04:06:28Z；源896/旧1795保全且source02 clean。ZIP `target/geek-ctc-source-02/target/geek-release/OMP-geek-windows-x64-6a9fda95.zip` 37,742,183B/SHA6d52aaa89afa2f43cd9ef62a6a159039f411ec0fefa7561693902f9f37e436ec，实际提取DLL10,622,976B/SHA675bb2284a61477d5dd7fb8d240fbaf5afc06cc6ca1b71c26c50a16cbbe52acb；同源headless9,998,848B/SHA4a478c3550a72f56874dde9dd5eddbd50dd608e9153b3f620277c3e54b5695d4。providers独立static实际exit0，root归档另exit0，正式 `validation/windows-ctc-candidate-static-20261018-02.json` SHA7889eafd1b3f80651c8b484043ba0b82f441046a06e7a6b1fd8f10b3702857c9，25成员/Release/core/PE/default-loader源身份均核；静态不是实际加载。native wrapper仅准备，peer提前识别旧schema17 DB迁移18后SELECT* oracle假失败，现仅给OWN副本补正常公开入口迁移，原main/WAL/SHM和immutable不得改、正式Dart断言不变。W:仍归本轮、后续接口使用完再核销。04:06:55Z无相关heavy actor、available3,978,240,000B低于4GiB，故未启动模型。v2.3资源等待保默认4GiB及原初检，仅子进程前最多等120秒；模型数值/recipe不变，两位peer已只读核对，尚未执行。仍41/60。

- **6a9fda9实际Android重建及两个独立检查已完成，Windows同源构建正运行。** root原owner58974实际terminal0，896tracked/1795prior unchanged、source02 clean；APK `target/geek-ctc-source-02/target/geek-release/OMP-geek-android-6a9fda95.apk` 130,149,739B/SHA4f4a89211b7b41a76c9277d715c51ea3ae7036be15ca66228881ce27c357b748。baseline实际0、ORT实际0、merge实际0（合并SHA4761012b…25ed4b2），18native/ELF/ZIP16KiB/STORED、四ORT=AAR原字节、两ABI各5defined JNI、notice/窄keep/manifest.ctc_runtime/resolver、AOT/defaultloader/API3来源/原devcert均过；旧474错误与库不改。正式 `validation/android-ctc-candidate-static-20261018-02.json`，不是新安装/运行/模型/手机验收。source02 W:映射经samefile核实，Windows owner77271由prep02 wrapper明确启动，仅构建不GUI/模型；不能观察超时就重启。Windows成功后还须同源headless、独立静态与真实native/默认加载接口，W:需等这些使用完再按本次归属核销。仍41/60。

- **模型03仍未启动；3.5GiB操作被自动审批拒绝，不能变相绕过。** v2.2只以1MiB stream+flush/fsync替换stage_wheels整成员读取；489字符路径、字节/CRC、fsync控制通过，其余函数AST不变。7wheel总解压67,731,833B/最大18,099,256B，不能断言此前失败全因缓存。构建自身actor自然退出后曾采样4,628,918,272B；fresh v2-20261018-03完整暂存后export前闸门1，parent44104实际terminal1/result failed/children=[]。root拟以现有CLI --min-free-gib 3.5跑短CPU实验，被自动审批因既定4GiB、缺少具体用户批准及主机资源压力拒绝，exec未创建进程，v2-20261018-04不存在。已发异步明确审批问题（保持4或批准短样本3.5），答复前仍保持4，不间接调用/改检测绕过。Windows lane不受影响；原UUID ASR续作仍未开DB/启动，原断点保全。当前无真实ORT Session/导出/Rust短或长对齐新结果，不能让工具准备冒充通过。

- **474新Android包构建成功但ORT成员身份失败，源码修复与正式门已补，必须重建后再放行。** 原owner11658实际exit0，895源/旧861不变，APK130,099,675B/SHA4400a391…6d64b5。独立baseline18个native ELF/ZIP16KiB、AOT/loader/API3来源、flags及原开发证书过；ORT独立exit1，未merge/安装/推广。官方AAR=实际Gradle缓存=merged，stripped=APK；主库无debug/symtab仍被AGP改写.shstrtab，ALLOC/LOAD/导出不变也不能通过当前完整文件SHA，不能塞strip后SHA绕过。Gradle仅对libonnxruntime.so及libonnxruntime4j_jni.so两个文件名keepDebugSymbols；正式打包在复制/manifest前必经verify-apk-ctc，四个官方成员/实际resolver pins/两notice均核，独立ctc_runtime字段、不改变Whisper六源recipe或既有verify-apk-media。28控制/0skip、PS parser0；真实官方成员ZIP夹具CLI0（无Manifest/dex，不是App）、原失败APK CLI1及原证据不变。正式 `validation/android-ctc-packaging-strip-20261018-01.json`；该修复尚未实际新包验收，准备新source-02，旧source-01及失败包保全。仍41/60。

- **模型窗保持独占，当前无新增真实推理结果。** Android构建所有已记录自身actor自然退出，曾采样空闲4,903,165,952B；导出v2-01在wheel暂存长路径WinError206终态1，未spawn模型，原started及部分暂存保留。新target-only export_parity_v2_1.py仅将FS destination改Windows扩展绝对路径（489字符实测、其余函数AST不变），首次自身预检1未创建v2-02；下一次实际暂存完所有wheel后，在export前内存闸门1，v2-02/result为failed/children=[]。4,379,095,040B只是该轮暂存前读数，不冒充失败闸门值。原UUID续作第三次仍在require_available_memory预检1，continue-01目录缺席、原数据库未打开。没有重试并发/降低资源门/终止用户应用。后续只在明确新资源窗显式重试新导出run-id或原UUID续作，不把已失败v2-02改为成功，不并行SDK/模型。手机安全选择、真实API及人工试听仍留用户醒后。

- **当前源码最后一处schema18升级内存遗漏已修并完整回归。** sqlite.rs从收集全部command BLOB改为同事务逐row解析/更新requires_native_runtime，原命令、查询条件、key、版本和原子提交不变。正式 `validation/native-text-streaming-upgrade-20261018-01.json`：05/89086实际exit0，存储定向20、包级strict、完整workspace650/0fail/20ignored及全strict均0；316输入/71处literal include前后相同，root逐文件复核，含18SQL/AppChannel/Gradle/编译JSON。04收条与缺口历史保留，不将定向20再加成670或称测过App内存。实际ARM64 cfg6057也已覆盖当前sqlite字节；客户端84输入/136通过、27skip与完整analyze独立通过。原UUID续作第二次在4GiB资源预检exit1，未创建输出/开原DB/加载模型；后采样可用3,734,560,768B，本轮客户端进程及项目测试器已全部退出，无遗留进程可清理，未动用户应用。两次预检在 `target/windows-shutdown-asr-serialization-20261018-01/continuation-preflight-0{1,2}.json`；4GiB是本机独占模型测试资源安排，不是产品性能门槛。后续锁此提交新固定源打包；最新APK/Windows包、真实ORT/原任务模型恢复、API/人工试听/设备仍另验，仍41/60。

- **Android CTC JNI适配已过实际ARM64编译检查，尚未包/模型验证。** Kotlin Align复用既有LocalSpeechCall取消观察/同步返回/排空协议；Rust job tombstone支持提前取消，release须确认原调用返回，异常/超时不能代替退出。Runner先发布完整raw，再应用16MiB消费限制；runtime仅实际Align时由应用ClassLoader路径/固定官方ORT ABI成员SHA绑定，不因ASR注册就加载Session。私有模型导入检查只读容器，不构造推理Session。来源 `validation/android-ctc-jni-adapter-20261018-01.json`：root6057/ARM64 cargo check真实exit0，268命名输入前后相同；旧JVM实际compile0/test0/7cases、5源同SHA；当前16适配文件全等冻结表，12在cfg表、4属JVM编译自有源，2verifier/2license仅静态/current refs。268表不含SQL，不能宣称全部include闭合；05将完整316输入另验。新JNI5入口仅类型编译检查，未最终链接/ELF导出、完整Android Kotlin/Gradle、APK成员SHA/STORED、ClassLoader实际dlopen或真机Session/FGS；ORT两通知文本不是完整媒体许可交付结论。旧bea包不含本批；仍41/60。

- **Android对齐客户端接线已完成当前完整回归。** 新本地ONNX模型共用流式私有.part复制，基础容器检查成功后发布不可覆盖版本；失败清理本次partial并保留旧模型，页面销毁后不写controller。设置区分Whisper/OMP格式对齐模型与平台工具，保存仍保留隐藏平台偏好；TXT仅在Android+音频+已配模型时发送新native_text_file，原ACK查询先于前台许可，Resume读取共享requires_native_runtime，完成重放不启动服务。来源 `validation/android-ctc-client-20261018-01.json`：136 passed/0fail/27skip、完整analyze NoIssues（151.1秒）/exit0，84物理输入前后相同，root逐项复核。模型复制使用声明字节、传输使用受控API，不是ONNX Session/SAF/手机重启配置或实际FGS验收。该客户端批不覆盖Android cfg；后续实际编译见原生收条，不将客户端结果移记整机；旧bea包不含此批，仍41/60。

- **原生TXT队列已补共享装配，先提交650/strict通过边界。** 新NativeTextFile/Align复用Rust文本规则、封存输入、raw先保存、退出证明及媒体完成尾段；schema18保存不可覆盖的模型/recipe身份与小型requires_native_runtime投影，旧TextFile JSON/身份不变。未知退出或存储故障保留失败，只有已保存结构化unsupported/failed结果允许阅读降级。回归抓到共享TXT在Refill后复用store_grouped重复发Segment，最小内部store_aligned入口修复；字幕事件及阶段单调规则未放宽。实际新runtime重开同SQLite、原TXT/音频/模型移除且平台不可用，原UUID补媒体完成、raw/Stopped记录逐字节不变，decode/align/整理各仍只1次。正式 `validation/android-native-text-queue-20261018-01.json`：04完整650/0fail/20ignored、strict0，290路径前后同SHA；23自有源中0018.sql未在原before表，明确只记当前事后SHA。01编译私有lease、02阶段倒退、03旧迁移expected17三轮失败均保留，后者仅测试期望升18，未来19拒绝仍在。Windows host不覆盖Android cfg/JNI/ORT；FFI/Kotlin/客户端配套仍独立验证，旧bea包不含本批。该批随后发现迁移收集全部旧command BLOB的内存问题，已另以05逐行改造及完整输入表验证收口，不与04成功收条混记。仍41/60。

- **Android原生TXT共享推理组件已补，先提交已验证模块。** `linewise-media/ctc-onnx`可选特性以动态ORT（crate2.0.0-rc.10）加载自含FP32 ls960模型，默认无下载/模型载入；20秒core+1秒context、短课/长课共享CTC、受限PCM重采样及取消绑定均在Rust。新Viterbi/重采样身份与旧Python分开，不迁移旧缓存或宣称位等价。来源 `validation/android-ctc-media-component-20261018-01.json`：当前31 passed/5 ignored、strict0，83输入前后一致，7组件路径与as-run相同。首次PCM5/1源于常量增益控制假设不符有限Hann核，仅改测试为独立dense oracle；随后两轮lint失败/修正均保留。尚无真实ORT Session/模型、JNI或Android包执行；其他共享队列/存储/FFI/Kotlin/客户端配套是下一验证批，不计全链通过。进度仍41/60。

- **Windows原UUID关闭恢复：关闭实测成立，恢复尚待执行；工具修复单独归档。** 新bea第二轮UUID `01a14cae-6a97-7e00-b837-66062e1f0fb4` 完成0/1块后，父16580/filetime01dd5ea23267dea0实际exit0+reader join，模型44512/filetime01dd5ea2343318b3同HANDLE退出。核验器在after-close输出遇failure JSON BLOB序列化错误，原exit1和0字节文件不改写。仅公开诊断投影解码该字段，raw/receipt不转码；显式续作冻结原证据、固定原UUID/端点/二进制/输入/模型，CAS Resume而非新Submit，要求原前缀不变、新增仅2/3、四块manifest及新进程真实退出。17项离线控制和语法/help通过；首sandbox权限失败保留。首显式实际续作调用在4GiB空闲内存预检exit1，输出目录未创建、原数据库及模型未打开。正式来源 `validation/windows-shutdown-asr-serialization-20261018-01.json`；下次仍用原任务，不从头重推，模型与大型编译串行。总进度仍41/60。

- **TXT媒体完成尾段与可靠词戳高亮两处源码遗漏已补齐，尚未进入旧bea包。** 共享TXT对齐在raw/clean媒体就绪后才完成业务收条；本地媒体失败后原UUID可沿封存输入/已存对齐原件补尾段，完成重放不再调模型。raw/clean字幕共用Rust词证据投影、缓存Clock及界面高亮，无可靠证据不造时间。62ba该批当时仅新增可供Android复用的纯CTC算法；后续ORT/JNI接线与编译检查见顶部收条，仍不能算真机对齐通过。正式证据 `validation/txt-media-and-ctc-20261018-01.json`：初版01完整Rust621 passed/20 ignored但Clippy3style失败；仅3个输入路径后续优化/lint变动，02定向核心6+CTC12+媒体4通过、Clippy余1testclone失败，03当前CTC12+完整workspace/alltargets严格Clippy通过。当前不是同字节重跑全621。客户端84输入前后不变，131 passed/27环境skip、完整analyze NoIssues；包含双轨媒体/恢复/缓存高亮受控断言，无真实CTC模型/物理播放/新GUI验收，仍41/60。

- 新bea首次真实关闭恢复在2块原件保存后被核验工具的Windows长路径比较拒收，原模型/父进程均实际退出，首轮exit1保留。已确认普通/extended路径samefile、2原件与独立库副本一致；核验器补统一drive/UNC且保留真实junction逃逸拒收，11项控制通过，见 `validation/windows-shutdown-asr-recovery-verifier-fix-20261018-01.json`。尚未通过完整关闭/同UUID恢复，不增加检查点。

- **bea00ce3两端候选已构建，Android独立静态通过。** Android原构建86123真实exit0，APK 88,448,905B / SHA `ab716710a984cdf4794dd8bd9c7e827664d0943008398a03a423c91393592d74`，852源前后不变，原Windows产物也保持原SHA。独立核验双ABI四FFI/whisper ELF及ZIP16KiB、JNI六源metadata、默认库名/API3源身份、AOT/无kernel、非debuggable/testOnly和原公开开发证书通过；根另核全部文件引用及4个APK原生成员SHA，见 `validation/android-session-exit-candidate-static-20261018-01.json`。实际Gradle单worker/2GB进程argv已保存并关联，不把env配置当实测。未连接/安装手机，发行身份仍未确认。最新媒体Profile已从同一clean bea852源构建并独立静态核验通过（52,061,109B / SHA e1691660b70143a3cc04db4b1d4bbc6465551ba94c66e02452426ad2d0aa091d，实际8个arm64 ELF和ZIP16KiB、显式entry/define绑定c68、原开发证书），见 validation/android-session-exit-media-profile-build-20261018-01.json。根另核21个文件引用和8个APK成员SHA；本轮Release/旧6eProfile/props/JNI均保全。未部署，非默认App或性能通过。总分仍41/60。
- bea Windows实际新ZIP DLL配同源新headless（SHA `6b4c8b6f41a357a98a18dca1ff6a7d125129dc218c830633857e27f7015f8911`）原命令24 passed/0 skip与默认生产launch 1 passed/0 skip，两命令真实exit0。核验包装器39176整体exit1保留：两个主库SHA未变，读取时无WAL/SHM→空WAL/32KiB SHM被严格比较拒收。独立02复核只复制22个测试库、显式关闭副本连接，重现只读辅助文件创建、quick_check/count逐库一致，全部原库及sidecar在复制复核前后不变；不是重跑SDK或将原wrapper改为0。证据 `validation/windows-session-exit-native-contract-20261018-01.json`，根复核22个引用实际SHA。Windows SDK阶段结束后，W:确认指向本轮源并解除，后续Android均用canonical C路径；GUI/真实模型关闭恢复另验。

- 固定检查点 **41/60=68.3%**，分阶段 **80/70/70/60/90/40%**，以 `PROGRESS.md` 为唯一计分清单。用户休息期间继续自动项；真实兼容 API 填写、独立语义模型、至少五段人工试听及需用户操作的测试留待醒后。400MB 为优化目标，播放按 ADR-CODEX-05 / `functional_v3`，不恢复毫秒专项。
- **Windows近四小时真实本地ASR完成，正式终态审计通过。** 原owner32220于00:55:02Z实际exit0，480/480窗、230398396帧/14399.89975秒重复自然课全部新推理完成；根仅复制原main+非空WAL后打开独立副本生成WAL-free快照，原main/sidecars前后SHA不变。专用审计器实际一次exit0，480原件/收条连续链、manifest、outer原字节、Stopped旧Native key/进程域及原HANDLE退出/reader join通过。正式收条 `validation/windows-4h-asr-final-20261018-01.json` 另独立核全部引用SHA与完整日志统计；未重跑模型/SQL/审计CLI。job因语义服务未配置停为NeedsManual/segment，不是完整课程Complete；旧424块Cancelled失败与阶段性360采样、各次准备控制原样保留。
- 完整日志2351次采样（Python2331次），无>10秒断档，40个actor×10分钟分箱及完整分布独立复算相符。Python首末五分位private中位数3,234,971,648→3,274,268,672B（+37.48MiB/约1.21%），OLS+11.45MiB/小时仅描述，不设零斜率验收门；分箱有回落、不见持续单调逐块增长，但不能宣称无泄漏。Python采样private最大4,565,037,056B，采样WS最大2,487,369,728B，OS lifetime peakWS 3,615,952,896B三者分开。仅旧06f headless/绑定Python，非完整GUI/Android/400MB目标或新bea普通关闭真实模型验收；总分仍41/60。
- 关窗完整修复已提交为 `bea00ce`（后端 `8d5fb5b`，完整Rust收条 `377d90d`）。新候选源固定 `target/session-exit-release-source-01` / clean bea00ce / 852个物理输入，两ABI旧JNI在6源完全相同后已排他复制、原检查通过。Windows原构建97325已真实exit0，ZIP 37,631,714B / SHA `a89ea3bb7d8ccb3edb5d4a70b012b4ee6b321f172474eba6f822c4666ff6ef5b`；独立静态核验852源、25成员、实际清单23/core10/12个x64 PE及默认库名通过，见 `validation/windows-session-exit-candidate-static-20261018-01.json`。新DLL SHA `41654f13ec96671e6922e1ef664fa5ece7d9b7b884c660604b8c55e4a5be80dc`，区别旧55；根另复核9个收条文件引用SHA相同。同源headless及新接口/默认launch现已另验，首wrapper观测失败与独立复核见上条；Android也已构建及独立静态通过。候选索引 `validation/releases/geek-candidate-bea00ce3.md`；准备记录保留，不把自动核验扩成GUI/模型/手机通过，旧55/96和运行中四小时源码均保留，总分仍41/60。
- Windows 系统关窗现由 Shell 等待共用 close：同步封住新入口并显示关闭提示，先通知 native 停止，再等旧操作/播放器/已返回成功的完成收条；失败明确回复 cancel 保留窗口，再次关窗可重试。未派发的播放书签只落本地 Pending，不冒充已提交SQLite；磁盘失败保留各课最新位置，后续关窗仅补存、不重发模型业务。Native打开失败不取得关闭其他会话的权限；晚到factory、重复关窗、前置清理失败、已开始的settings/成功响应都有控制。Android Home/paused继续进程任务，只有播放器暂停，不套用Windows退出策略。19项关闭控制、最终全Flutter129 passed/27环境skips、完整Dart分析NoIssues通过；首编译遗漏、fake-zone测试接线失败及4条格式info均保留，见 `validation/windows-ui-close-20261018-01.json`。这是源码/框架消息验收，不是可见Windows窗口或新APK真机通过；后续新包独立重建验收。
- `8d5fb5b` 后端关闭隔离随后已完成全 workspace/all-features/offline 单job回归：**599 passed /20 ignored /0 failed（99 summaries）**，全 workspace/all-targets 严格 Clippy 通过，424个Rust/Cargo物理输入前后相同，见 `validation/session-close-full-rust-20261018-01.json`。客户端关窗新增19项控制及全量129项测试另已通过，见 `validation/windows-ui-close-20261018-01.json`；后续新包需独立绑定实际源码/库身份，不把本命令当GUI、模型或设备验收。
- 后端关闭隔离已补齐：direct App 调用在同一 runtime 登记，等锁者随 stop 拒绝，已授予的同步写结束前保留 OS worker 文件占用；FFI/headless 共用入口。FFI 的短 reader capture 将旧 handle/legacy cancel token 绑定同一会话，close 成功/错误均等旧受理登记归零，新资料库不继承旧取消；关闭错误通过实际重新生成的 Rust/Dart 错误通道返回。27 项定向测试及三 crate 严格 Clippy 通过，首受限 headless 回环失败和正常权限同源5项通过分别保留，见 `validation/session-close-scope-20261018-01.json`。此批不含真实 GUI/模型关闭；系统关窗客户端新增19项控制、全客户端129 passed/27环境skips及最终完整分析通过，见 `validation/windows-ui-close-20261018-01.json`；55包和当前四小时旧 binary 均不含此批后端/客户端改动。
- Windows真实识别未完成时普通关闭/同UUID继续驱动已从旧55准备改绑实际新bea00ce3 headless，见 `validation/windows-shutdown-asr-recovery-preparation-20261018-02.json`，旧01收条原样保留。固定真实新binary/成功build/852输入/log SHA，8项离线控制及两文件语法检查通过；根另实核19个文件引用SHA。不是实际ASR或GUI通过。驱动只在当前四小时任务及原绑定进程真实退出且资源门通过后运行，不启动并行模型；已落盘但未accepted的raw同样保留旧字节和旧代次。真实关闭恢复首轮核验路径误判已保留，修复与复验状态见本页顶部，不以准备替代实测。
- **55a73355 Windows新候选已实际构建，24项实际接口回归及1项默认launch通过。** ZIP `target/shutdown-release-source-01/target/geek-release/OMP-geek-windows-x64-55a73355.zip`，SHA `e7ca2ba0641327ece81411c09c68ef8bd4530d711803f5fbc974af03c999bfd2`，37,615,255B，包含2ff关闭恢复修复。833编译输入前后相同、core10/实际manifest23/12PE无DebugCRT静态通过，见 `validation/windows-shutdown-candidate-static-20261018-01.json`。旧manifest24条的空顶层native_assets.json未再生成，资产内空映射及Flutter引擎DLL与旧包字节相同；首轮误继承24计数的失败保留。包装调用SkipChecks如实为true，完整自动回归另有下述独立收条；运行证据见 `validation/windows-shutdown-native-contract-20261018-01.json`：实际ZIP DLL/同源新headless、24 passed/0 skip、另生产launch默认加载1 passed/0 skip，833源及输入/库SHA前后相同。该默认launch只提供包目录，不是可见EXE/GUI或真实模型验收。Android55新包也已实际构建及独立静态核验通过，见 `validation/android-shutdown-candidate-static-20261018-01.json`：833源身份、双ABI/16KiB、JNI六源及公开签名一致，非debuggable/testOnly；仍为原开发证书、发行身份未确认。APK尚未安装，不移动旧96实机结论；旧96/e503不含关闭修复。
- 未上机的媒体诊断另由e515a7b补齐已进入播放回调及书签写链排空，随后才close/归档；仅显式诊断源变化，生产规则未改，针对Dart analyze和独立peer通过，见 `validation/android-media-memory-cleanup-source-20261018-01.json`。不回改旧6项诊断回归的源身份；包含e515收尾修正的媒体Profile已另在clean6e220e4源准备（840 tracked、424个Rust/Cargo输入与55字节相同），以显式-Pdart-defines绑定c68afa3d入口SHA，已完成单任务构建，独立静态核验通过（APK 52,061,109B、SHA f5786b037d10485bc351b0318b3bef3ae29f9a396b3f1aa1b3b92523e236eb2e，840源身份、AOT、8个arm64 ELF/ZIP 16KiB及原开发证书），见 `validation/android-media-memory-profile-build-20261018-01.json`。两次准备失败保留；仅独立Profile诊断构建，不含后续系统关窗新接线，不是默认App/内存或设备通过；设备执行仍须用户自行安全选择。
- **普通关闭的可恢复性已在源码修复，现有96/e503包未包含。** `2ff068c` 移除NativeStage取消转发器把通用停止信号写成用户queue.cancel的行为；普通close_session/EOF仍停止原key底层尝试、等待实际退出、保存原件，未完成任务可在重开后按原UUID显式继续。用户Stop仍保存取消意图并保持Cancelled不可Resume，不迁移旧终态。真实runtime/SQLite加受控native IO的50项回归、5个target严格Clippy和只读peer通过，见 `validation/native-runtime-shutdown-recovery-20261018-01.json`。随后固定55a73355源完整workspace **597 passed/20 ignored**、全targets严格Clippy通过，客户端 **110 passed/27 skips**、同SDK的完整目录Dart analyze NoIssues；424个Rust输入和110个客户端输入前后未变，见 `validation/shutdown-full-regression-20261018-01.json`。Flutter analyze一次初始化无结果由操作者结束，不改记通过；随后直接Dart检查通过。新Windows包已构建并静态核验，新包接口及默认加载已通过，模型/GUI/实机关闭恢复尚待验收；旧595基线保留原时点。
- ADR-CODEX-06的文档尾部遗漏已补齐：02的HTML缺第78条，07验收及13测试仍把OTA自动回退当本轮必做，若干图未标后续设计。`ac32458`同步26份文档，漂移工具补精确CODEX标记检查，5项控制及23对检查通过，证据 `validation/adr6-document-drift-20261018-01.json`；没有新增产品决定或自动下载实现。
- **默认启动修复已在新 Android 普通入口通过，两端 96e59923 自用候选已重打。** 文件及 SHA 见 `validation/releases/geek-candidate-96e59923.md`，两端独立构建证据分别为同目录的 Android/Windows build JSON。新 APK 保数据更新后实际 Launcher 显示已就绪，已有资料库/原阅读稿可读。Windows 新 ZIP 的 DLL 与 e503 实测库逐字节相同，137 个 Windows 生产输入/19 项嵌入输入相同，明确引用原 23 项结果，不伪称新跑或可见 GUI 通过。旧 2cf 默认 `libUNKNOWN.so` 失败见 `crates/linewise-media/android/validation/android-failed-projection-startup-20261018-01.json`，不回改失败。
- 根因是 FRB 2.13 生成器在完整 Cargo 元数据查询失败时静默写 `UNKNOWN`。本机缺 Windows 目标依赖缓存已补齐并重新生成，唯一桥接语义差异为默认库名恢复 `linewise_ffi`，Rust 接口/内容哈希不变。新增生产 `launch()` 默认加载测试实际先失败、修复后通过，未显式替换库名或初始化；该轮报告只证明 Windows 默认原生加载/握手/独立数据库，不证明可见 GUI；后续 Android 新包启动另有真机记录。详见 `validation/default-loader-startup-fix-20261018-01.json`。
- `9dcaa24` 已在两平台发布及诊断构建共用入口核对 Cargo 实际 cdylib 名与生成库名，`SkipChecks` 不能绕过。旧候选实际拒收，9 项新检查及原 18+6 项守门通过，证据 `validation/default-loader-release-gate-20261018-01.json`。此前显式 DLL 测试绕过默认库名，是本轮发现的覆盖缺口；原 23 项结果仍真实，但不能扩成默认启动通过。
- Windows 四条真实短音频首调已完整通过：AudioSource/AudioPcm × FFI/RPC，四个独立数据库和任务，实际 small 推理及两块原件/收条/完整 Material 核验，同入口跨传输业务结果精确一致，重放不新增模型派发。`validation/windows-audio-success-contract-e503f615-20261018-01.json` 明确自然语音与分组夹具的边界，不将夹具算真实语义服务、不将工作进程内存算完整 GUI 峰值。首四小时任务在424/480窗口时被诊断进度文件发布故障中断；424份raw/收条全部保全，runtime正常关闭使原任务成为Cancelled终态，不能再Resume。仅修诊断工具的状态发布容错，4项控制含2项真实Windows文件锁通过；详见 `validation/windows-4h-observer-status-failure-20261018-01.json`。后续采用明确新UUID/独立数据库完整重跑，不改Cancelled契约、不拼接余56窗口、不计四小时通过。
- `2cf8eb6` 两 ABI 新 JNI 构建证据见 `crates/linewise-media/android/validation/jni-failed-projection-build-20261018-01.json`，96 候选六源及库字节身份核对相同后复用。新默认包已真实点击取消旧 Task7，旧 UUID 为 Cancelled，94 份原件/游标/chain 不变；未迁移或 Resume 旧 recipe。随后独立 30 秒任务仅执行 index0，真实重现非空零宽句段：1299B `failed_projection` 原件在 DB 和发布文件保全，原4段及第1段700→700 tick/10正文原字节保留；严格拒收为 NeedsManual，accepted0/cursor0/noManifest。decode/ASR 均 Stopped，Instrumentation 前已确认前台服务自动退出。这证明坏投影证据保全，不是整课成功。真机报告见 `crates/linewise-media/android/validation/android-failed-projection-default-20261018-02.json`。每次标准只读检查自身 DB/WAL 不变；不将其写成取消前后业务库不变。
- 自动回归基线 `validation/current-regression-20261018-07.json`：Rust **595 passed/20 ignored（99 suites）**，严格 Clippy，当时默认 Flutter **105 passed/25 环境 skips**，完整 analyze NoIssues，漂移检查 23 对。新默认启动修复后的完整客户端回归 **105 passed/26 环境 skips**、analyze NoIssues，默认加载独立实测1 passed/0 skip，单独记在上述 startup-fix 证据，不回改旧批次数字。API 3 e503 包的显式库 23 项/39 独立数据库见 `validation/windows-native-contract-e503f615-20261018-01.json`；完整非空词 getter 的 96 个 confidence f32 位核对另见 `validation/windows-material-evidence-contract-api3-dev-20261018-01.json`。
- Android API 3 完整 getter/业务事件诊断尚未通过。两次尝试分别遇到不兼容的启动参数和构建变量未传入，均未进入业务；已用显式 Gradle 参数重建 Profile，尚未部署。固定96 Release已恢复安装并核对字节；随后同字节标准测试包安装触发 Play Protect 的本人安全选择，当前界面未重新验收。设备操作暂停，等用户醒后自行选择；不代选、不关闭保护、不将安装等待超时当作底层退出。失败、修正构建和设备状态见 `validation/android-api3-bridge-profile-20261018-01.json`，不增生产诊断入口。
- 播放证据复核发现旧 Windows/Android raw/clean 文件实际相同，旧记录只能证明外接音轨路由。新增声明词戳夹具已通过真实共享 FFI/护栏/渲染器预检：短、长音轨帧数不变，raw/clean确实不同，指定静音区为零，fade之外样本相同，5 passed/0 skip；见 `validation/android-media-fixture-host-preflight-20261018-01.json`。后续诊断入口与实际FFI协议回归6 passed/0 skip、定向analyze无问题，主机采集38项离线控制通过，见 `validation/android-media-memory-entry-controls-20261018-02.json` 与 `validation/android-media-memory-host-controls-20261018-02.json`。实际FFI证明准备阶段会创建4个队列任务，已纠正旧总数为1的错误前提，精确绑定4个准备UUID和1个真实ASR任务；旧报告保留。此诊断Profile已构建并静态核验，尚未部署，不是模型质量或手机播放通过；部署等本人安全选择。覆盖边界见 `validation/reviews/device-playback-performance-followup.md`。
- 新完整四小时复验已单次启动：独立UUID `01a14bcc-ea2b-7d07-b284-c8b7b1ff1885`、目录 `target/windows-4h-asr-20261018/20261017T213802Z`、工具源固定a890ad0，明确 `--no-kill-probe`。沿用原输入/模型/recipe，不导入旧424块；首5块已独立核验真实新模型进程、原件/收条，启动证据 `validation/windows-4h-asr-fresh-start-20261018-01.json`，不能用早期Active/asr预检状态代替推理证明。该启动时点之后现已完成独立480终态审计，见顶部正式收条；脚本退出码本身仍不是通过依据。原测试424块/Cancelled终态及故障证据完整保留。本轮固定旧headless，不是2ff/bea关闭修复版的模型/实机验证。
- 旧 ecd5 真机生命周期/后台收尾/SAF/阅读稿事实仍保留，不能直接移记新包。Windows 已确认官方 VC v14 x64 运行库前置、精确排除已知 ANGLE 辅助 Debug CRT 并通过实际离屏像素；完整可见 GUI/干净机仍待验。媒体交付已有实际包内库、归档、NOTICES 和编译字符串事实清单，见 `validation/reviews/media-delivery/e503f615-findings-20261018-01.md`；对应源/通知交付未收口，非许可通过结论。
- 两端候选仍属开发证书/自用候选，正式签名、真实语义、人工试听、长课及完整安装流程分别验收。操作指南 `GEEK_QUICKSTART.md`，醒后清单 `validation/MANUAL_GEEK_ACCEPTANCE.md`。未知 `executor_diff.txt` 不纳入本批。

以下保留各批次当时的判断、进度和待验项目，供追溯；其中“当前”“待复验”等字样仅表示该批次时点，不能覆盖上面的接续快照。失败报告和旧数值不回改。

## 2026-10-18 开发批次记录

待统一 SDK 回归的收尾实现：直接采用父目录 `vendor-errors-merged.md` 契约，补响应头/正文错误提取、业务 429 分类、HTTP/WS 事实区分及进度/听写错误展示，保留既有 Ambiguous、不增加上传提示或费用检查。另修真实云短课发现的 Prepare 身份错位：队列与完成收条都使用文字服务身份，文件识别仍保原组合身份，外部请求与缓存算法不改。各代理已完成格式检查和新增控制源码，尚未运行本批 Cargo/Flutter，不计验收通过。真实短课已保存识别、整理、核对及三句译文，但原 Prepare 队列未收口；原失败测试、已保存收条与响应保留，不冒充整链完成。固定 a21fe3e Android 构建继续，后续复用同一构建目录缓存。

固定客户端提交 a21fe3e 的全 workspace/all-features 离线回归终态通过：705 passed / 20 ignored / 0 failed，含 doctest，详见 `validation/speech-services-workspace-20261018-04.json`。客户端定向界面、存储及真实宿主语音桥验证已在 a21fe3e 提交；该版本的干净独立 checkout 正构建 Android，两端最终安装/启动及人工试听仍待实测。按用户提供的厂商错误契约直接补代码接线，不再核验厂商 AI 结论；并行修改不触碰固定构建源，验证后统一提交，再冻结两端整合版本并复用编译缓存。试听短素材准备和只读文档冲突核对已保存，未据此勾选人工验收；当前固定进度仍为 42/65。

现行 14e011d 生产源完整回归通过：Rust 全功能 590 passed/20 ignored/0 failed，严格全功能全目标 Clippy、Flutter 100 passed/8 个原生环境 skips、全项目 analyze 均通过，记录 `validation/current-regression-20261018-05.json`。9d6c5a1 仅过滤空正文/空词/原始零宽的 Whisper 标记，所有原始 segment 仍先校验精确帧界，可见句 id 与旧成功请求投影不变。原 Windows UUID 已从保存的第 9 块原件继续；Android ecd5 原生实现已有空正文过滤，其独立四小时实机流程也已开始，二者尚无全程完成结论。ecd5 新 DLL/headless 的 8 项实际回归另见 `validation/windows-entry-expanded-ecd5-20261018-01.json`；最新 14e Windows 候选仍在独立构建/验证，不提前勾最新多入口或最终包。

设置页英文 CTC 配置文案校正为“模型文件”，文件选择提示同步为“选择模型文件”；实际运行接口只接收单个本地权重文件，旧“目录”标签会误导配置。仅文案改动，Dart format 与定向 analyze 通过。人工清单同步已通过的 Android 生命周期事实，API/试听仍等待用户醒后。默认 Android Release 另有实际 TXT 无音频导入、原文逐字保留、阅读模式无播放/听写与无服务残留验证，见 `crates/linewise-media/android/validation/android-release-reading-20261018-02.json`；不把阅读稿当 CTC 对齐成功。

现行固定检查点 **41/60=68.3%**（80/70/70/60/90/40%）。ecd5bc5 新 Release 真机复验已通过同进程 Activity 销毁/重建、原 UUID 连续四窗、Home 后后台推进、终态 25 秒后服务自动退出、普通 Launcher 返回保留原 Dart 进度页及新 SAF 插件重绑；安装 APK SHA 与构建相符、不清用户数据。增加生命周期一项，证据 `crates/linewise-media/android/validation/android-release-lifecycle-20261018-02.json`，前轮服务滞留失败保留。未配置语义服务使后段 NeedsManual，不算整课完成；缓存引擎整机长任务内存仍待实测。下文“待复验”描述保留原批次时点。

Windows 真实四小时素材的同 UUID kill/恢复已保存独立记录 `validation/windows-4h-asr-recovery-20261018.json`：旧模型进程实际退出，新代从已保存原件接受前两块，仅对之后窗口重新推理。连续推进到第 9 块时遇 Whisper 空正文/空词/零宽标记，原 raw 保存后停为 NeedsManual；该兼容修复正在单独核对，不能将已完成恢复测试当成四小时全程通过。用户休息期间继续自动项，需要用户的 API 配置和五段人工试听留待醒后。

ecd5bc5 修复真实四小时 Windows 测试在第二块停止的缺口：原始句子范围有效，但两个零宽词导致旧解析拒整块。现在仅不可靠句子的完整词列表降级，原句和原件不变；旧成功列表的毫秒投影/序列化保持一致，避免改变包含 words 的已有分组请求。exact chunk 的原始 segment 帧界仍严格，超出帧界的词不能借舍入保留。首轮失败及 1 accepted/2 raw、安全退出证据见 `validation/windows-4h-asr-20261018.json`，同 UUID 恢复正在继续；新代码已用原 raw 接受第二块，不重推前两块。完整全功能 Rust 588 passed/20 ignored、严格全功能全目标 Clippy、Flutter 100 passed/8 个原生环境 skips、项目 analyze 均通过，证据 `validation/current-regression-20261018-04.json`。Android 新候选已从固定 ecd5 源构建，Kotlin 修复实际重建/收尾仍待真机；不提前增加 40/60。

默认 Release 真机确认 Activity 同 PID 真销毁/重建能续完原 95 秒任务，但新 Dart 生命周期失去 FGS 清理责任，结束 25 秒后服务仍在；失败证据 `validation/android-release-lifecycle-20261018-01.json` 保留，四小时 Android 推理尚未开始。现改用进程级单个 FlutterEngine，Activity 只是可替换视图，保留原 controller/admission hold/清理责任；通道只捕获 appContext 与弱引用的当前可见 host，旧 host 的迟到回调不能清新 host。原生新任务仍需前台许可，进程死亡仍走原 SQLite 恢复，未新增 Rust 生命周期协议或第二个业务执行器。真实 Android 源码编译及 59 项 JVM 协调回归通过，记 `validation/android-process-engine-20261018-01.json`；尚待修复包实际重建/收尾和新 SAF 验证，不计生命周期通过。单引擎 Dart heap 进程常驻的内存成本交由后续整机测试报告。

自用候选固定源 d724b222：Windows ZIP（37,680,753B，SHA `dbed163c…fcba0`）与 Android Release APK（88,383,369B，SHA `4a2e41b7…bed72`）已生成。Windows 使用短路径完成，原 Both 命令在 Android 跨盘 Kotlin 缓存失败；Android 改同一 worktree 的原盘路径单端构建成功，不将原 Both 改记成功。完整来源、失败保留、双 ABI/16 KiB/新 JNI、开发签名与检查复用边界见 `validation/releases/geek-candidate-d724b222.json`。Android 已实际更新安装并比对安装 APK；后续默认任务及生命周期实测仍在进行，不能用安装代替实际推理。

新 ZIP 解包的 DLL 已独立通过四项原生/两入口回归，203 项 Rust/Cargo 源与已固定 headless 对照、独立 SQLite 业务事实和测试后文件哈希均通过：`validation/windows-geek-candidate-01-summary.json`。默认主入口的一次隐藏启动加载新 DLL/播放器并完成 Rust 握手，但无可见窗口句柄，CloseMainWindow=false，仅结束本轮 PID；`validation/windows-candidate-default-startup-20261018-01.json` 如实记为部分启动证明，不是 GUI/正常关闭验收。mpv 原档案 MD5 符合插件现有 pin，直接解压库与随包库字节一致，见 `validation/windows-candidate-mpv-source-01.json`；许可证交付仍待独立收口。

自然课程 20.16 秒/六条原 VTT 派生 TXT 已实际走本地 CTC/共享 App/SQLite：模型置信不足，原始失败响应保存，六段原文完整降级阅读稿、时间戳均缺失。移走测试自建外部 TXT/PCM 后，新进程用原 UUID、空语义夹具重放同结果，11 张业务表计数/行摘要不变，零新原件/任务/审计派发；原课程文件未改。见 `validation/natural-text-fallback-20261018-01.json`。这是自然输入的真实降级/恢复验证，不是自然对齐成功，不降低置信门，也不增加固定检查点。

小屏有内容回归发现设置页四个服务选择框在长模型名称下横向溢出。选择框改为受父宽度约束，单行省略显示；完整名称仍在上方模型输入框中。新增六页有课程/任务/复习/服务数据的 320×700、844×320、1.3 倍文字及整页滚动回归，首轮实际失败日志保留，修复后相关 18 项通过、定向 analyze 无问题。证据 `validation/populated-viewport-20261018-01.json`。这是布局验证，不代替 Android 真机性能或完整小屏验收，总数保持 40/60。用户休息期间继续自动验证，真实 API 配置、五段人工试听及需用户操作的项目留待醒后。

061495e 后全量 Flutter 100 passed/4 个原生环境 skips，项目 analyze 无问题；记录 `validation/current-client-regression-20261018-07.json`，不将另轮真实 DLL 通过回写成该命令零跳过。干净 LF checkout 的许可证精确哈希门修复为 d724b22，16 项发布守门和 11 项原生身份回归通过；旧 CRLF 失败与 MAX_PATH 失败日志保留。候选源固定 d724b22，在独立 worktree 用短路径重新构建，仍须等最终 ZIP/APK 实测，不据此增加进度。

现行进度 **40/60=66.7%**（补勾两端已实测 AB/倍率；详见 PROGRESS）。默认 Android 07 的真实 SAF 接收/私有封存，以及进程终止后系统无本 App URI 授权时继续原任务，补齐阶段 5 对应检查点；A 实际 active ASR 取消保留三块，B kill 前块 0 与冷启/续作后完全一致，新 worker 仅执行块 1/2/3。Home 期间继续真实识别，返回同 PID/原 UUID，所有 native stage 最终停止、服务自动退出。B ASR 已完成，但默认空语义配置使分句停在 NeedsManual；配置服务身份永久绑定原任务，后来填写新 API 不能直接继续 B，后续完整制课采用明确新测试任务，不换 UUID 冒充恢复、不承诺免费复用。见 `android-default-cancel-kill-20261017-07.json`。

Windows short-flow 03 已完整 exit0：本机 small ASR、已知失败原 UUID 继续、三轮真实 EOF 回跳、已处理 Ended 丢一次回执后重放恢复、整句暂停保持、取消循环/1.25 倍率及听写复习/关闭重开均通过；独立 SQLite/原件/manifest/游标及四次 Ended/三次真实回跳核验通过。证据 `validation/windows-short-03-summary.json`。两端现共用诊断，默认客户端启用原生范围路径供完整包/人工试听；未把原生时钟或自动状态断言当作五段试听，不增加阶段 3 检查点。

fd49344 使队列模式在等待配置前先读取持久队列、启动独立轮询；已有长任务占用 App 锁时仍能显示/取消。配置未确认或发布/回滚失败时，新制课与 Resume 均被阻止，Cancel 保持可用；真实配置仍完整等待，不跳过设置/凭据验证。30 项相关回归及 analyze 通过。同 PID Activity 真正销毁重建后的服务清理责任仍须专项验证，Home/进程死亡不替代该场景。

用户已确认以后在 App 中填写其现有兼容 API，真实外部模型全链验收在填写后进行；不将本机单模型或 HTTP 夹具充作独立模型交叉核对。三条本轮教训经用户批准已记入指定软件开发错题本：解析版本/旧请求身份、部分启动失败后的清理、取消捕获原任务。自用候选包继续明确开发签名与媒体许可未收口边界。

异常分支补修：平台可能已启动服务再在 JNI 注册时报错，`NativeRuntimeLifetime.prepare` 因此在调用前记录清理责任；异常仍阻止业务派发，后续完整空闲投影通过真实停止回执清理，不把失败当成“什么都没发生”。9 项生命周期回归与定向 analyze 通过，提交 d8d5b57。旧直接媒体取消也在任何 await 前捕获原 native job，旧回执晚到后不读取后来任务的编号；共享队列取消仍使用其原 UUID/CAS 协议。

06 真机短流程已完整通过：真实 EOF 三次回跳、Rust 已处理 Ended 后丢一次回执并按原代恢复、暂停整句不复播、取消循环/倍率、听写复习和关闭重开均通过；人工试听仍未验收。独立观察同时发现默认清理缺口：制课完成、App/播放器仍活着时，NativeMediaService 仍在前台，不能用诊断 finally 的显式 stop 改记自动收尾成功。证据 `crates/linewise-media/android/validation/android-native-ranges-20261017-06.json` 分列两项结论。

本批补齐旧媒体入口的服务归属：默认学习流程的 `attach` 仍调用直接解码，原先可在队列服务停止后重新启动未登记清理责任的服务。`attach/import_audio` 现在保护完整本地操作，仅实际 decode/transcribe 前取得并登记平台服务，缓存复用不多启动；解码返回到 Rust 挂接完成之间不允许空闲队列清理，结束后旧空闲快照失效，下次完整空闲观察再收尾。15 项生命周期/Android 传输定向回归和 analyze 通过；首轮受限环境无法打开 Flutter SDK lockfile，正常权限复跑通过。此修复尚待 07 新包自动收尾验证，不将 06 失败回改。

Windows 默认 Release 03 的固定 DLL 与同源 fresh headless 已实际完成桥接和字幕导入两项原生专项（`validation/windows-release-03-native-summary.json`）；此前 Flutter 全量的两个环境 skip 现在有独立实测记录，不回写原命令的跳过数。默认窗口/文件选择器/完整 Windows GUI 验收仍未通过；新 short-flow 02 正在复验退出修复，使用隔离资料库和明确本机语义夹具。当前总进度保持 38/60。

默认队列的FGS生命周期接线已实现，尚待06新包：`NativeRuntimeLifetime`只串行平台start/stop，不串行整个业务请求；原ACK查询到提交/Resume ACK全过程保护pending，并在开始和结束使旧空闲快照失效。每次可见admission都真实核系统许可，owned只记清理责任，不缓存FGS有效性。只有Rust完整空闲投影、无旧legacy活动以及本机gate不busy时请求清理；stop失败不覆盖成功查询/业务结果，保留清理责任供下次空闲观察。原生stopNativeRuntime改等对应service.onDestroy实际完成（超时仍拒新start），未将该生命周期回执混成JNI资源退出证明；不在decode→ASR间隙停止。最新全Flutter93 passed/2原生环境skip、全项目analyze无问题；Kotlin实际Activity/Service源码编译及原40+服务收条13项通过，后续Native next观察联合回归同样通过。旧非queue legacy入口不据此宣称生命周期统一验收。

05实际模型设置已通过：默认product route系统选择59,707,625B模型、基础校验后私有复制、实际保存、force-stop/默认重启回填同路径/hash；取消选择和坏magic文件均不改旧设置/模型，0残留part。证据 `crates/linewise-media/android/validation/android-default-model-20261017-05.json`，未导出凭据；仅证明基础格式/复制与设置，不假称整权重加载。05范围分支的三轮真实EOF重启、已处理Ended丢ACK后同代重放、暂停整句不复播、取消循环/倍率已取得分项证据，但最后暂停因诊断按钮Element跨await失效导致整轮失败，保留 `android-native-ranges-20261017-05.json`。`invokeActualButton` 已改等待后按Key重新查找当前控件，替换/禁用两项widget反例及analyze通过；不回改05整轮结论。

默认FGS收尾审查发现：目前资源gate在真实close后释放，但停止前台服务仅在诊断finally调用，不能证明默认App自动收尾。正在接短平台transition队列和实际onDestroy回执；必须等共享队列空闲、无在途admission且原生gate不busy才能停止，不能在decode→ASR的临时间隙自动停。新的start需等旧service实际停止，不能把stopService返回或取消受理当退出。

最新全量守门固定在2dfb192：Rust workspace/all-features/offline 582 passed/0 failed/20 ignored（98个suite摘要），全workspace/all-features/all-targets严格Clippy通过；Flutter默认全量82 passed/2 skipped，两个skip分别缺真实FFI/Headless环境，未记为通过。日志摘要/哈希见 `validation/current-regression-20261018-03.json`。资源专项与真机03/04证据另列，不用全量命令覆盖人工试听、真实语义质量及最终发行验收。后续实际安装包仍需核对其固定源及运行结果。

范围播放接线补正（默认开关仍关闭，等待新包功能验收）：原生范围末边界只交 EOF，Clock 只报界内进度，避免 Clock(B)/Ended 乱序丢 AB 回跳。tick 与 completed 共享 `NativeRangeEventGate`；结束回执成功后才消费，失败保留同范围，旧回执不能清新代。若 Rust 已执行 AB 但回执丢失，重读取得的新投影可能没有 seek；播放器在修改 end 前保存真实 EOF，按共享 position 显式定位后再播，不猜时钟/补提前量。范围门、代次和命令队列共24项回归及定向 analyze通过；新增真机诊断将明确注入一次已处理 Ended 的回执丢失、验证循环/暂停/取消循环/倍速，不开展毫秒统计，也不代替五段人工试听。

自然课程04已沿03同包通过33.8秒完整流程，独立核对16000Hz/540800原帧、两块[0,480000)/[480000,540800)、两份精确原件与SQLite accepted/cursor/manifest，第二块时间只加一次30秒，九句覆盖原时轴。部分词戳仍降级，真实语义及人工识别质量未验；该批补充跨块证据，不再次增加检查点。见 `crates/linewise-media/android/validation/android-public-native-20261017-04.json`。

Android 03 新包 `20261017T160942Z-54088f5d4633`（237 编译输入无变化）已将修复后的短流程完整跑通：实际 SAF、本机识别/队列制课、queued 取消、03 原 Prepare UUID NotSent→Resume→Completed、播放/听写/复习/关闭重开，errors=[]。独立 SQLite 证明同 Prepare 行 gen1/rev3→gen2/rev7、同 task attempt1 NotSent/attempt2 response；native stages 已停止，App/服务退出。只增加 Android 学习闭环一项，当前38/60=63.3%。词戳降级、真实语义服务、模型设置、授权回收、生命周期、范围/人工试听及 active ASR 取消/kill 仍各自待验；02 原任务未恢复，不回改失败事实。

本地模型导入补足基础校验：SAF 流保持背压，先写私有 `.part`，核对已知选中文件长度、Whisper GGML magic/48B hparams 后才发布独立版本路径；复制中断/错误文件清理本次临时文件，旧模型和已保存设置不变。设置页明确失败提示和模型入口文案。此为基础格式/复制完整性检查，不能证明全量权重兼容，实际 native 加载仍是运行时验证；15 项模型导入/设置发布回归及定向 analyze 通过，真实模型 SAF 保存/重启待下一包验证。

长课实证：下载目录两份原 VTT（742/1,286 cue）已分别通过真实 ProcessingRuntime/SQLite 全轨导入，Material/线性稿/Course 的正文与时轴逐条一致；关闭重开后原 UUID 重放零新增派发，改输入冲突。实际请求上限 64 cue/2,480 字符/4,179B；语义回复为明确本机夹具，不代表外部模型质量。测试及严格 Clippy 通过，见 `crates/linewise-bootstrap/validation/downloaded-vtt-queue-20261018.json`。

Android 第二新包 `20261017T155836Z-da98d5442cdf` 完整构建和更新安装后，公开诊断路由实际工作区打开、SAF 私有复制、FGS/JNI、本机 ASR 单块原件及 Rust 制课 Completed、queued 取消通过；15 词正文保留，但一个非正词区间触发整段词戳降级，不能宣称逐词对齐通过。后半 Prepare NotSent → 同 UUID Resume 的 CAS 已落库 Active/rev4/gen2，诊断工具却在异步动作 ACK 前读到旧 AwaitingRetry/rev3 并退出，未完成播放/听写；原目录及任务保留。两端 short-flow 工具现共用动作 ACK 等待，延迟回执回归随 queue/widget 共 12 项通过，修正后完整包仍须复验。此批不改生产队列裁决、不以新任务冒充旧任务恢复。

Android 首新包 `20261017T153937Z-bef97c58d2a9` 完整构建/安装校验通过，但公开界面开工作区失败、尚未调用 JNI 注册/模型。SQLite 17 迁移已齐、worker 未登记；APK ELF `.comment` 确认 Rust 1.95.0 / 59807616e，与该精确官方 std 源码相核，Android 的 `File::try_lock` 路径为 Unsupported（新版 dev-doc 已支持，不能混作当前工具链）。修复仅在 Android 使用固定 fs2 0.4.3 的非阻塞 flock，worker 与 decode-cache 两入口共用函数；File 生命周期和进程退出释放规则保留，其他平台仍 std 锁。不将取消当退出，不删除锁文件伪造释放。宿主实际句柄独占/关闭后释放测试、bootstrap 严格 Clippy、Android target 的 factory-media 交叉检查通过；修复包启动/实际识别仍待真机复验。独立 Java 入口另由 d44c1ee 在 FGS 许可后显式加载已打包 Rust 库再注册，先前包没到该步，不能追认为已实测 JNI 异常。

VTT 可见正文升级以 processing_version=2 纳入新任务身份；旧 UUID 仅在 v2 存储冲突后尝试相同输入/服务的原 v1 指纹，沿精确 legacy 解析重建原 payload/task。旧未知 Intent 不会改成新付费任务；旧 raw 与完成结果继续原样重放，v2 重试保持新解析。四项真实 SQLite 升级回归及 core/app/test 严格 Clippy 通过。原件 source hash 不变，已完成旧课程不静默改正文；新 UUID 遇旧处理版本按既有规则要求显式重建。

用户 ADR-CODEX-06 已登记 02/06/09/16 正文与相应 HTML：当前极客版先完成本地模型文件导入/必要校验/私有保存/重启，完整 OTA 留到后续。现有 `pickPrivateModel` 与设置页文件夹入口已实现，下一步是最新真机验证，不重复建设。下载目录一小时与两小时课程的只读清单及自然 33.8 秒派生音频身份见 `validation/course-test-materials-20261018.json`；原视频/MP3/VTT 未修改、个人课件不入 Git。上述源码/夹具工作不提高 37/60，真机流程和正式包仍分别验收。

恢复补录批：`NativeStageDriver` 对已经证明停止且已绑定执行进程的旧代，只核对该代固定 final 文件并将原件登记回 SQLite；旧 key/stop 不变，未绑定、坏文件或拒绝收条不会借此重发。Android source 装配改为惰性 decode/ASR：原 decode 文件与已保存 chunk manifest/raw 可在模型移除、JNI 未注册时继续后续制课；只有新派发或缺块续推才访问模型和平台。新增真实 SQLite 回归覆盖识别后分组失败→删模型并禁用桥→同 UUID Resume，decode/load 均维持一次。19 项 bootstrap 定向回归与 bootstrap/FFI all-targets 严格 Clippy 通过；Windows 硬链接发布回归需正常本机权限，受限环境失败的首轮未记为通过。平台 JNI recipe 同时绑定已冻结六个 adapter/build 输入及完整 upstream pin；此批不改 JNI 二进制。

追加真实 Windows 子进程断点：子进程持有实际 worker 文件锁，写完并同步原件，通过不可覆盖 final 发布后、尚未保存原件收条时，被父进程 kill 并 wait。新 worker 重新取得锁，按已保存进程出生身份确认死亡、登记旧代停止，再同 UUID/新 generation 接回原 final；原件字节一致且 Native 入口设为 panic、未被再次调用。该进程回归及其定向严格 Clippy 通过。它证明发布/登记间隙恢复，不宣称真实模型任意 chunk kill 或 Android 生命周期已经通过。

用户确认 ADR-CODEX-05 / `functional_v3`：句末暂停以不截尾词、不串下一句、暂停/播放/AB/换源状态一致及不少于五段真机试听验收。以下历史批次的 80/50/30ms 门槛和失败证据保留，但不作为现行发布门；停止继续投入冷热统计、环回校准、引擎终态锚点或声学测量。既有探针仅供研究，不通过修改历史报告来宣称功能验收通过。

本轮顺序为：统一现行产品正文、图表和 HTML → Windows 短真实素材完成导入、制课、复查、播放、听写、复习 → 实际取消与同 UUID 恢复 → Android 真机同流程、后台及重建恢复。多平台和多入口继续共用 Rust 业务与持久任务，平台只实现文件/模型/播放器/生命周期；账号、支付、云同步仍不提前实现。Android 400MB 为优化目标，不阻塞上述工作。

用户授权 subagent 并行，每批验证后即时 Git；文件写入按模块独占，Git 索引使用精确路径串行提交。提交前复核暂存差异与文档裁定来源，禁止将共享目录中新出现但未经核对的改动一起带入。进度仍以 PROGRESS 的 60 项固定检查点计，当前 37/60，不能因放宽旧门槛自动增加。

本批共享接线：`ChunkStagePort` 一场会话只加载一次，完整块原件保存并确认连续游标后才请求下一块，真实 close 后收集晚到原件并发布小 manifest。`ChunkedAsrProvider` 通过原 App executor 保存 manifest 再解包，旧整体 Whisper JSON 和原 provider identity 保留；未知 Sent 无计划不能自动创建新推理。Windows 队列 AudioSource/AudioPcm 已切懒装配 chunk factory，首次本机环境预检在发送意图前，缺环境可修好后继续原 UUID；历史 raw 不触探测。预检只读 PCM 头，不再重复扫描整段音频；模型摘要属于执行计划身份，预检耗时独立记录，不写入 recipe identity。

真实任务阶段由 App 的作用域写入该 job/worker/generation 的 SQLite 行，落盘失败即阻止下一次业务派发；新任期清空旧阶段，页面不拼接全局事件。新增 `native_audio_source` 与可注入同步平台，源文件封存后才由同一 worker 执行 decode/分块识别/共用制课；Android 私有 JNI 方法在注册时检查签名，close 的同步返回及真实进程观察分别用于正常退出与重启恢复，不把异常或取消回执当退出。Android Dart 默认路由及新 APK 实际流程尚待接入验收。

验证：全 workspace/all-features 离线回归、all-targets 严格 Clippy 终态通过；定向共享分块 18 项、provider/executor 4 项、持久阶段 3 项及 native source 全运行时 1 项通过。新增本机预检反例随 App 本机派发 8 项和物理路径封装 7 项通过。实际宿主 JVM 在 -Xcheck:jni 下验证完整静态签名、取消不能提前结束 close、未知 key 无退出收条及异常清除。上述受控传输不等于 Android 真机或任意块边界 kill 续推；真实 Windows 短流程、新包 Android 流程、4h 推理和发行包仍未验收。组件 small 模型实测与平台批次分别见 bd02180/7905d16，不据此提高 37/60。

2026-10-17：Codex 接替 GLM 5.3 编码。依据产品文档 02/03/04/05/06、Q4/Q9 定稿及本次遗漏评审。

## 已确认边界

- 扩展点：多服务商、多语种、Windows/Android；核心算法单源 Rust，provider 经端口注入。
- 多入口：Flutter、headless、未来 MCP 共用 app 业务及 bootstrap 装配；商业云 driver 只共享 core。
- 暂不实现：账号、支付、云同步、后置需求登记项；本轮不因预留接口提前建设。
- 用户批准：命令发送前持久化 UUID，重试复用；材料内容哈希/draft_id 独立作业务去重键。替代 02-R1 / 06 §10.8 将它们直接作为请求重放键的表述，后续接线同步正文。
- 用户要求：每批完成后立即 Git 提交，附验证结果和待办，便于 AI 衔接。旧任务书的“不提交”指令已被覆盖。
- 原 ADR-U0-04 规范排序保持不变；跨设备 FSRS 时间/因果重放需另定政策，不能直接使用按设备排序的 fold。

## 进度

1. 合并正确性：同 event_id 校验课程/句子归属；同内容修订的 conflict_flag 单调 OR。永久回归测试 `merge_regressions` 验证归属冲突及合并三定律。
2. 已修复评审 1–13：重叠正文合并保留、词戳合法性显式拒绝、完整 token 保护、采纳选择与证据分离、逐字符无损切分、脚本版本 999 变异、不可变 FSRS 校验参数、LRC 终点估计标记及真实媒体终点覆写、命令面板空结果、桥生命周期、系统返回和 Esc 共用动作。FFI 原生布局新增 end_estimated，api_version 升为 2，Rust/Dart 绑定已重新生成。
   - `cargo test --workspace --quiet` 全通过（core 单元 216、边界回归 5、合并回归 2，golden/变异及其他 crate 全过）。
   - `cargo clippy --workspace --all-targets -- -D warnings` 通过；沙箱文件系统有 incremental hard-link 环境警告，无代码 lint。
   - Flutter 8 个测试通过，`flutter analyze --no-pub` 无问题。新增延迟握手成功/失败、根页/跳转页系统返回、空搜索恢复及真实 launch 加载器失败回归。
   - 未验证：Android 实机、真实音频渲染、发布产物；不能把组件测试当作实机验收。
3. 已按路线同批创建 app + bootstrap + headless，FFI 根与 headless 根共用 `assemble(WiringSpec)`。真实 SQLite：WAL+FULL、只增迁移、三端口（MaterialRepo / CheckpointRepo 派发子协议 / IdempotencyStore）。Q4 全 13 端口尚未全部实现；当前不引入未消费的空实现。
4. 已打通：UTF 字幕解析→重叠簇保正文→原始响应录制/分组回放→无损切句/二切→SQLite 材料和句子保存→JSON-RPC 查询。相同 UUID 重放不重做；异 UUID 同内容命中业务去重；同 UUID 改输入报冲突；处理参数不同必须显式重建，不能静默复用旧结果。
5. 恢复实证：`recovery_process` 启动真实子进程，七个断点由父进程 kill（含响应/检查点写了一半、事务未提交的窗口）。无响应时保持 Ambiguous，不重发；有真实响应时从 SQLite BLOB 原件与 SHA-256 校验继续解析。`durability` 覆盖检查点写失败使响应同事务回滚、存档篡改被拒、24h 键过期不删除 task_dispatch、拒绝未来版本数据库。`replay_parse` 证明解析失败保留原件，重复解析及离线重解释不再次派发。旧 core S4 仅保留顺序说明，不再算恢复实证。
6. FFI 新增类型化会话入口 open/close/process/get；DTO 单源在 app，绑定已生成。会话失败可重试、重复 init 不双开、close 释放文件句柄有测试。GUI 六页仍使用 mock 数据，尚未接这些新业务入口及完整 ViewState/事件；不能宣布三壳 diff=0 已通过。
7. 本批验证：workspace 全测通过（含 core 217、app 事件严格负例、进程恢复、bootstrap 2、headless 独立预期 JSON-RPC 1、SQLite 3、FFI 3）；最后新增的七断点/重解析/跨设备反例分别重跑通过，Clippy 严格检查通过。bootstrap 最小 feature 的普通依赖树不含 SQLite/媒体/模型运行库。
8. Windows `flutter build windows --debug --no-pub` 成功；**实际加载本轮 DLL** 的 `native_bridge_test` 通过：Unicode/RTL/emoji/组合字符字节无损、endEstimated 往返、headless SQLite 写入→FFI 查询/重放、重复会话与释放。开启原生环境变量后 Flutter 全套 **9 项通过、0 跳过**，analyze 无问题。此为 Windows 桥接实证，不代表媒体播放/Android 已验收。

## 附件评审收口表

| 评审项 | 本轮状态 | 永久证据/剩余门 |
|---|---|---|
| 1–5 数据正确性 | 修复 | linearize 单测、boundary_regressions、merge_regressions |
| 6–9 切分/词戳/FSRS/脚本版本 | 修复 | boundary_regressions、execution_contracts、schema_version=999 变异 |
| 10–13 Flutter 边界与 LRC 精度 | 修复 | boundary_test/widget_test/native_bridge_test、LRC 媒体终点回归 |
| 请求恢复 | 新执行器及真实 SQLite/进程测试落地 | 真实服务商、流式逐包录制和完整业务状态机仍须接入验证 |
| 超时重试 | 按发送阶段的分类函数与测试落地 | 六态真实 adapter 映射、已知失败审计与自动重试未完成；未知结果无自动重发 |
| 幂等冲突 | 用户批准分层，代码和文档已落实 | Flutter 实际写入口发送前 UUID 持久化须在接线时完成 |
| 跨设备复习序 | 保留冻结规范序，补早/午/晚交错反例和明确禁用说明 | 未把 fold 接入 FSRS；因果/时间重放政策待真正接同步时确定 |
| P3 四项守卫/证据 | 修复 | 显式穷尽 match、目录/零配对负例、类图区间校验纠正、真实 launch 失败测试 |

## 下一步与接线门

最新批：共享复查增加逐句还原/恢复清洗/明确采纳推测修改，选择与 grounded 原件分开保存；已有练习的基准不能静默覆盖。译文落地五元组本地私域缓存，源文本选择改变时不展示旧译文；再次 prepare 复用已验证脚本与缓存。处理音轨计划改变后旧 clean 轨不能播放，attach_audio 的 source_path=null 可用自持 PCM 重建而无需重选长视频。20ms 播放时钟查询已缓存课程/边界/音轨，prepare/登记/复查显式失效缓存。SQLite 只增 0006，也作为 LocalCancelled 新审计载荷的读取版本门。bootstrap 回归与严格 Clippy 通过；完整窗口交互仍在验收。

原生入口已补独立 begin_operation/cancel_current；同次 Android Native→Rust 流水线不清除取消。Android raw 响应由文件传入，Rust 核对 PCM/原件/模型哈希，先持久化再解析词戳；Flutter不拼字幕。`66d45df` 已收取消/原件保留/可信本地停止后重试回归。`4e28267` 已收 Android JNI ASR 与真实停止证明，small 实测原件证据按不可变 run_id 保存；超内存门继续量化，不计手机性能通过。进度单独以 `PROGRESS.md` 的 60 项检查点为准（当前32/60）。

六阶段已获用户授权启动，执行与分工见 `SIX_PHASE_PLAN.md`。本批新增共享课程查询/JSON 导出、听写（英文/中文、IME 闸门）、错句自动入复习、四档 FSRS 与到期队列。学习动作的事件/结果/卡片/错词同一 SQLite 事务提交，事件 UUID 冲突拒绝、重放不双计、卡片 CAS 防覆盖。只增迁移 0002，保留初版迁移。`cargo test -p linewise-bootstrap --offline` 4 项通过，含真实关闭重开、旧库升级、触发器故障证明四表全部回滚。这是共享业务验证；GUI 接线和实际听写交互仍待完成。

制课追加：已接受限重写→格式/规则锁→独立模型语义核对→翻译，未通过规则/语义时保留原句；句分析迁移 0003，听写基准从脚本派生、已练习后禁止静默换基准。真实 wire 原件持久化后才拆聊天响应，FFI/headless 共用课程/学习命令和服务注册工厂。preparation 回归覆盖语义通过/不通过与重复命令不再次派发；mute_planning 覆盖保护带、错接相同词序/无词戳/无据操作降级。服务子代理提交 `1223ea9`：通用兼容 HTTP 四类集中路由、凭据引用与脱敏、15 项协议回环/单测通过。尚未使用真实付费凭据调用外部服务；本批协议回环不算外部服务验收。

后续已提交：`135af64` 持久派发尝试审计与安全用户重试（明确 NotSent/429 才解锁；未知、取消及缺证据不重发）；`b8de49e`/`3a0fc9b` Windows 实际 FFmpeg/Whisper 和流式 PCM 渲染/SHA256；`a9380a3` Android 系统解码→端内同 Rust 渲染，48,128 帧不变、19,200 静音帧全零，与 Windows 完整文件字节一致。`f207260` 修复 Cargokit 掩盖失败码并增加 APK 架构/16 KiB 验证；`1b52746` 平台薄桥。Android 专项测试不启动 Flutter/FFI，不能代替最新完整 App 的启动/播放验收。

`7b09c79` 的实际内容还包含本地 ASR 共用链（当时两个代理共用 Git 索引使该批与发布脚本同提交，代码未丢）：真实 small 模型→词戳→app→SQLite→重启重放不再推理已跑通过，分组使用明确夹具。后续所有 Git add/commit 串行申请窗口，文件开发仍并行。

本批共用音频登记、原视频自持复制、UUID 媒体命令重放、模式边界换源/句末暂停/速度/AB、独立事件读取已接 FFI；媒体清洗计划和判分免责均来自 core。SQLite 只增迁移至 0005。`cargo test --workspace --all-features --offline` 全通过（真实 HTTP 回环、进程 kill、原生会话、学习/媒体登记等；5 个显式重资源测试在该全量命令中 ignored，真实运行结果分别记媒体/ASR文档）。窗口界面正在接实际状态，最新主 App 安装/播放与最终发布包待后续验收。

- 下一批优先：真实 provider/adapters 注册配置与 RawProvider 接线（保留现有 LlmProvider 方法，只增不删，补 group/rewrite/verify/cancel 等欠缺面）；目前无配置 provider 在实际调用时才报错，不在启动时验证。
- 当前 RawProvider 是**整段原始响应**边界，尚非流式逐包录制；真实适配器须按协议补逐包保存、发送阶段证据、明确拒绝/安全可重试映射。当前执行器对任何无响应的既有派发保守停为 Ambiguous；已知 NotSent/RateLimited 的自动重试与审计证明尚未装配，不能宣称恢复/重试全部商业验收完成，也不假设服务商有单笔查询能力。
- Flutter R2–R5 仍在门上：canonical stage/percent、稳定语义锚点、Rust ViewState 换源、统一注入。引入真实 UI 命令时在客户端发送前保存 UUID，再复用本批同一 app 实现。
- 补媒体 trait 与真实抽轨/对齐/渲染/播放，完成四个原架构 spike 的平台实测。TXT 当前显式返回需音频对齐；真实 ASR、重写/交叉校验、静音、翻译尚未进入本批最小链。
- 首迁移已含句级 SRS、练习事件、错词与长期派发/账本承载；学习写入口、其余 Q4 端口、迁移升级夹具、跨设备 FSRS 时钟/迟到政策、商业 quota/账号/支付/同步仍待对应批次，不能用空表认定功能验收。
- 原 03-PRD 后置登记项（ElevenLabs/Supadata/MCP/录音等）不在本批扩展；无旧产品，不做迁移适配层。

验收口径：设计、实现、模拟验证、真实平台验证分别记录；尚未实机验证的四个架构 spike 不因已有演示被视为通过。

## 2026-10-17 接线补充：TXT 阅读稿和独立播放时钟

TXT 现在走同一 `App::process_text`：原文逐字保留，缺音频或不能可靠对齐时保存独立阅读稿，SQLite 0007 只增迁移。课程投影的 `reading_only` / `reading_notice` 显式说明状态；阅读稿时间为 null，不能播放、提交听写或生成复习卡。旧 `process_subtitle(Txt)` 也转该入口，不另写一份业务。FFI `processText` 转发文件导入及可选本地对齐配置，已重新生成 Rust/Dart 桥；headless 的文本命令复用 App。

实际英文 CTC 已完成短音频 3 句 / 15 词对齐、原文一致和 SQLite 重启验收，语义切句使用明确夹具；这不等同配置真实外部服务后的全链验收。目前本地对齐运行时的长音频窗口、中文和 Android 对齐仍待补齐，不能将短样本通过视为四小时 TXT 目标完成。

播放状态新增共享 `PlaybackReader`，热路径只访问缓存，复用唯一状态转换实现；长制课持有 FFI 会话时，已有播放器的 Tick/Pause/Rate 不再等待制课结束。复查/处理使缓存失效后，时钟仍能返回暂停状态，新快照和显式播放重新装载课程。回归已覆盖持有会话锁仍可读取播放控制、真实 WAV 句末暂停、失效即停及挂接音频后更新快照。实际设备暂停误差仍由客户端验收记录，不能用这些回归替代。

每个客户端写动作须先保存 UUID，再调用 `beginOperation` 一次；已移除 FFI 各处理阶段内部的取消重置。回归覆盖取消后进入字幕/TXT 阶段仍停止，只有新的显式动作才能清除取消。六阶段进度继续以 `PROGRESS.md` 固定 60 项检查点计算。

## 2026-10-17 文稿复查：已练习课程的修订并存

逐句还原/恢复清洗/采纳推测修改不再因已有练习而只报“请创建新版本”。共享 App 在目标句已有答题或复习卡且选择改变时，原子创建并切到新课程修订；旧课程、练习事件、错词和 FSRS 卡片保留，新修订的学习记录独立建立。未练习的句子仍可直接修改选择，同一选择不制造修订。Flutter/headless 均调用同一业务，返回 CourseView 的 material_id 可改变，客户端已支持刷新课程列表。

SQLite 只增迁移 0008，记录修订父子关系。材料、句子、清洗证据、审查选择、媒体引用、修订关系和命令响应在同一事务提交；同 UUID 重放直接返回已提交响应。基准快照冲突时拒绝覆盖后来的选择。grounded 原件始终不变，旧音频文件不覆写；新选择与旧静音计划不一致时仍禁止播放旧 clean 轨，用户可从自持原始 PCM 重建。

回归覆盖：事务末尾强制失败全部回滚；同请求重试只有一个修订；旧卡片不变、新句身份不同、推测仍无声音证据；SQLite 重启后重放相同响应；过期审查快照不能覆盖新选择；实际 WAV 媒体引用在两版本间保留可用。完整复查界面验收仍待原生 runner，不凭业务回归提前勾选进度。

## 2026-10-17 学习设置与真实调度

PRD §7 的目标记忆保持率已接入实际 `rate`，不再固定使用默认参数。共享 `learning_settings` 查询返回 desired_retention 和每日学习安排 study_limits；`set_learning_settings{request_id,desired_retention,now_ms}` 验证 UUID 和参数后，将偏好与重放响应原子保存至 SQLite 0009。新设置作用于后续自评，不批量改写旧卡片；自评事件原件携带当时完整 FSRS 参数，避免设置变更后无法解释历史间隔。Flutter/headless 共用工作区命令，不在界面复制公式。

真实 SQLite 回归已验证提高保持率使相同新卡自评的间隔缩短、旧卡片不变；设置重放不覆盖后来偏好；事务失败回滚；重启后参数保留、旧评分请求返回原间隔；非法/未知字段拒绝。设置页的实际操作验收由客户端后续补齐，总进度不因该模块回归自动增加。

## 2026-10-17 本地播放进度

SQLite 0010 保存每门课程的句身份、位置、模式/待切模式和速度。`save_playback` 写命令先存 UUID，Rust 按已验证句边界规范位置、拒绝无时间的阅读稿，并在同一事务提交书签与重放响应。进度使用现有 core LWW 合并，晚到的旧时间戳和旧 UUID 重放都不覆盖新的落点；重启首次快照从该书签恢复，始终暂停，不自动播放。

PlaybackView 的 `progress_dirty` 是本次动作的单次保存提示：显式控制、句边界或播放转暂停时为 true，普通 20ms Tick 和 Snapshot 为 false。客户端先执行设备指令，再异步串行保存，不让 SQLite 等待拖慢播放器；自动保存不调用 beginOperation，不清除长任务取消状态。各入口复用该规则，不在 Flutter 推断边界。业务回归已覆盖重启恢复、旧请求/旧时间不回退、事务失败回滚、归属校验、非法速度及真实 WAV 句末保存提示；实际客户端保存和恢复另行验收。

文档守门已补：缺预期目录、任一目录零配对均失败；成功只声明标题/ADR/指定作废表述/孤儿检查。`scripts/test_check_drift.py` 2 项通过，实际 21 对通过。02/06 md+现有 html 同步请求重放键批准项；类图纠正区间合法性与样本归零校验的区别。核心版号拒绝无迁移猜测；尚未实现旧版迁移器。

## 2026-10-17 每日学习安排

共享设置新增 `study_limits{new_per_day,review_per_day}`，两项默认 null（不限量），旧设置可直接读取；保持率和每日安排各自修改时保留另一项。`set_study_limits` 使用发送前持久化的 UUID，设置与重放响应原子保存。每日安排只控制自动复习队列，用户明确打开课程继续练习仍可保存，不把个人学习计划当商业配额拦截。

`review_queue_summary{now_ms,utc_offset_minutes}` 返回当天完成数、剩余安排、推迟数与到期句子；core 按当地日历日计算，优先复习再放入新句。自评请求可携带当地 UTC 偏移，缺省为 UTC，零偏移序列化省略，保持旧评分请求指纹；时区范围为 -840..840 分钟。学习计数按同一天、同一句第一次自评的角色只记一次，反复四档操作和 UUID 重放不重复扣减。只增迁移 0011，计数与练习事件、卡片及结果在同一事务提交；旧历史不猜测补记每日角色。

真实 SQLite 与 headless 回归覆盖当地午夜、重复请求、手动超出计划后剩余归零、次日重置、复习/新句分配、事务失败全部回滚、重启及旧评分序列化兼容。该批是共享学习规则接线，不据此增加完整客户端验收检查点。

## 2026-10-17 公式与链接规则锁

确认生产规则锁只按词面和数字范围保护时，URL 的斜线/查询符号、公式的运算符或括号仍可能被局部改动。core 现增加按原文 Unicode 标量区间计算的结构保护，覆盖带协议/`www.` 的链接、常见邮箱、成对 TeX 数学定界符、显式二元运算和常用函数/根号表示。符号、定界符及操作数一并不可改；不会解析出另一个“等价公式”替换原文。无公式和链接的普通填充词清洗仍遵守既有规则。

公开规则边界回归逐字符攻击这些字面量（含前置 emoji/组合字符）；实际共用 App 制课回归证明局部符号替换整句回退，随后只翻译原句，不派发语义核对；同 UUID 不重复调用。此项不等于专名识别已完成：生产准备流程目前仍注入 `NoProperNouns`，人名/专有名词的实际词典或 NER 接线及质量验收尚缺，不能据本批宣称三层护栏全面达标。未给任意无语法标记的自然语言内容猜测“公式”身份。

独立代理审查补出裸不等号、一元负号、NFD 变量漏锁及货币美元误当 TeX 的反例，已收进公开回归并修复。配对和左右操作数预计算后常数时间查询，重复未闭合 TeX/函数标记不反复扫描尾串；两个 20,000 开头标记的实际回归与其余边界测试合计 0.14 秒。原始字符不归一化，grapheme 仅用于确定组合字符所属操作数。

## 2026-10-17 headless 媒体组合根接线

headless 新增文件 TXT、显式本地 ASR、原件导入及媒体登记命令，复用 Flutter 所调用的 bootstrap 工厂与业务，未在另一入口重写解码/对齐/静音/指纹规则。原有字节 `process_text` 和字幕协议保留。仅显式操作才读取文件或模型，初始化仍零外部请求；配置与请求从严解析。独立进程回归已验证 Unicode TXT 阅读稿、真实 PCM 自持复制、外部原音频移除后 SQLite 重启重放以及非法配置拒绝。真实模型推理与三壳完整事件 diff=0 尚未以此批代替验收，详见 `crates/linewise-headless/README.md`。

独立审查确认共享 bootstrap 的 TXT/ASR/原件导入仍会先读取文件，再进入业务 UUID 重放，删除外部原件后的完成结果恢复尚缺输入快照/接收协议；`attach_audio` 现有前置重放不受此缺口影响。已先修 TXT/ASR 非法 UUID 在 IO 前拒绝，下一批须在共同组合根补持久文件接收与恢复，而非单独给 headless 绕开 fingerprint。当前文件移除回归只覆盖媒体登记，不声称覆盖其它入口。

## 2026-10-17 文件接收与持久重放（替代上段待修状态）

TXT、源音视频、本地 PCM、已落盘 ASR 原件入口现共用 bootstrap 文件接收协议：先存 UUID 和请求/配置/实际处理服务身份摘要，再在工作线程流式复制至 `<数据库文件名>.inputs/<UUID>`；源与副本 SHA256 一致才登记，角色只增且不可替换，全部登记后封存。成功响应与业务幂等结果同一事务提交（只增 SQLite 0012）。完成请求在读取源文件或模型前返回原响应，超出短幂等 TTL 仍可重放；未完成重试验证自持副本，不重开已接收原路径。未知提交可能保留孤儿副本，宁可后续清理，不能删除可能已被事务引用的文件。工作区备份必须包含自持输入目录。

本地 ASR/CTC 的执行路径和任务身份已分开：新任务的审计请求使用内容寻址逻辑路径，实际运行/解码时才映射自持路径；相同内容换 UUID 或路径不另造模型任务。已有旧实际路径检查点保留其原请求字节和 task ID，有原件即复用，无响应仍停为 Ambiguous。其它 UUID 不能绕过同业务的未完成请求，pending 不因 24h TTL 被删除。旧版无接收协议的完成请求，需恢复输入验证旧业务指纹后才能绑定结果；旧版未完成任务拒绝根据新副本猜测原执行身份。

验证：全 workspace/all-features 离线回归和 all-targets 严格 Clippy 通过。新增实际子进程派发后 kill、删除外部输入再开库，确认到达 Ambiguous 且不二次调用；完成 TXT/PCM/原件导入在删除输入与模型文件后重启仍返回原响应。存储回归覆盖清单 CAS/封存、篡改拒绝、响应事务故障回滚、超 TTL 重放与 legacy 证明；本地 provider 6 项覆盖新逻辑路径和旧实际路径的未知/已录原件两类恢复。使用明确模型/分组夹具的回归不计真实模型或外部服务质量验收。前端无需另写恢复规则，FFI/headless 均调用共同入口。

## 2026-10-17 句末播放参考与测量边界

用户提供另一项目的独立单句 WAV/自然 EOF 经验，只参考思路，不复制旧源码、旧精度结果或改动完整 raw/clean 主轨的不变式。OMP 先验证现有 libmpv 原生 `end` 范围播放；如仍不满足，再评估以源哈希、轨道、整数采样区间和派生版本寻址的单句缓存。切点准确性、播放器位置/音频时钟停止、实际声音输出停止须分开报告，当前冻结 NFR 的 libmpv 音频时钟口径不静默改为扬声器口径。P95 不是最大值；文件帧数或 2ms 解码时长一致性也不是物理暂停误差。

原生范围可行性已有 Windows WASAPI 探针，EOF 时 audio-pts 为空，不据 time-pos 宣称音频时钟或物理误差达标。后续必须检查 seek 后 EOF 重置、超短范围在启动完成前结束、循环/换模式/换轨的范围重设，以及视频原音轨不会泄露；长视频附带短音轨时，片段音频 EOF 与整个媒体 EOF 也须区分。Windows 05e 当前稳定 audio-pts 最大偏差 90ms，阶段 3 暂停项仍未验收，真实输出测量另立证据。

共享播放契约已补 `PlaybackView.generation/play_until_ms`：Rust 决定原生范围终点（AB 终点优先；精听/待切模式取当前句末；普通连续播放取全课末），平台只按投影执行。新设备时钟用 `Clock{generation,position_ms}`，自然范围结束用 `Ended{generation,play_until_ms}`，后者是范围完成证据而非实测音频时间；旧显式 `Tick` 命令保留。每次显式控制、换轨、循环重定位、有效 EOF 或失效均换代，过期/重复 EOF 和时钟不会改当前状态。继续连续播放时明确 seek 以重新装填原生 EOF，不跳过字幕间隙。缓存仍不等长任务锁。

新真实 SQLite/WAV 回归覆盖：无末次时钟即可在 EOF 提交待切模式并暂停、重复/旧代/错误范围拒绝、AB 每轮换代、1ms 超短范围的共享状态机、失效重载不复用旧代，以及连续播放完全没有中途 Tick 时一次 EOF 就停在全课末。补修 core 在最后一跳跨过多句时多等一次 Tick 才停的问题。此批只验证共享契约，平台适配器和实际超短原生范围仍待接线与实测，不据此增加进度；文件时长/帧数与物理声音误差继续分开。

正式包工具补接媒体许可与身份检查：`scripts/build-geek-release.ps1` 显式接收 Python/AndroidSdk/JavaHome，可选预期公开证书 SHA256；Android 构建前核对两 ABI 默认 JNI 及固定上游来源，APK 检查要求 Whisper/FFI/16KiB/许可原件和公开签名。Windows 压包前复制许可，压包后核对唯一 ZIP 条目及完整原件字节。manifest 记录 JNI、许可与公开签名证明，开发签名不会标作已确认发行身份；工具不读私钥或自行更换签名。打包前要求已提交源码，打包末再次核对提交和工作区，期间变动则保留产物但不发布验证 manifest。脚本语法与共用检查工具的正负例已验证，完整最终 release 构建/启动仍须实际执行，不能据脚本存在勾选阶段 6。

## 2026-10-17 服务身份与设置发布

`cff513b` 在 App 制课入口共用 SQLite 0013 的永久服务身份绑定，原 UUID 在配置切换后不能另造派发任务；完成结果与业务/文件接收结果同事务保存，旧完成仅 NULL 上下文只读回放，旧未知请求不能补认当前服务。独立审查补修旧文件完成两条路径的身份追认反例。App/storage/bootstrap、FFI/headless 相关回归及严格检查通过；随后根再次运行全 workspace/all-features 离线回归全部通过。测试临时库路径已加入进程内计数，避免 Windows 同一时钟值使并行测试误用一个数据库，未通过忽略锁或串行全套掩盖问题。细节见 `crates/linewise-app/PROCESSING_CONTEXT.md`。

客户端设置改用共用 `SettingsStore`：修改密钥生成独立版本引用；未改密钥复用现引用，旧表单引用不改变实际服务身份。只在系统安全存储保存新密钥，保留旧引用已有值；旧引用原本缺失时也不能填入新密钥。先保留安全凭据并本地验证/装配新配置，再将同卷临时设置文件 flush/rename 原子发布；失败恢复旧运行配置，未知 rename 结果核对精确新/旧原字节。无法确认磁盘指针或运行回滚失败时，控制器停止新的制课与原请求重试，保存成功后才解除，本地浏览和学习不受此守卫影响。平台只保管配置/凭据，不复制 Rust 的任务恢复规则。

新增设置故障回归 12 项，加已有工作区 5 项共 17 项通过，定向 Dart analyze 无问题，独立代理复审无新增阻断。覆盖安全存储失败、运行配置半失败、rename 未提交/已提交但回执丢失、回滚失败、旧密钥缺失后保存失败并重启、引用生成碰撞和异步输入被修改；密钥未进入普通设置或异常文本。当前仅保留被配置引用的新密钥版本；旧安全存储版本继续保留供恢复，未实现主动清理历史凭据。平台安全存储及实际界面重启还须随下一原生安装包验证，不凭上述回归认定正式包完成。

## 2026-10-17 持久任务队列与取消收口

core/storage 队列基础已提交 e90fbdb：SQLite 0014 保存用户处理任务，独立于 provider task_dispatch；FIFO、单活动槽、worker 任期和代次 CAS、持久取消意图、已完成事实优先均有 16 项回归。文件接收抽离提交 7e216dd，bootstrap 可在长 App 锁前封存原输入，canonical envelope v1 未改变。

共享 bootstrap QueueIngress/ProcessingWorker 已实现六类类型化命令、文件封存后入队、绑定仓库真实数据库的 OS 独占锁、同步消费、显式恢复及原服务身份校验。6 项集成场景含真实 child kill：活 worker 锁不可抢、原 UUID 恢复到 Interrupted、未知结果不重发、后续任务不越过；2 项定向取消竞态覆盖 watcher 尚未启动的同步取消和前置失败与取消相撞的收口。设置更换 provider 后须刷新 ingress；尚未把 FFI/headless/Flutter 旧入口全部切换进来，不据此提高进度。

独立复审发现并修正两处取消缺口：只依赖异步轮询时，持久取消已返回但 token 尚未更新；前置失败或业务失败与取消并发时，旧 revision 的 fail 会留下 Cancelling。现 App token 有作用域同步探针，语义 provider、ASR 和 alignment 的实际 send 入口统一检查，身份和原件解码不变；监视线程仅负责中断在途本机 IO。收尾使用同任期/代次的当前事实，CAS 遇并发取消再读取并 settle_cancel。旧守卫、旧探针晚回不能取消新任务；已发出的外部调用无法撤回，收到原件仍先保存。App 18 项相关回归、完整 workspace/all-features 离线测试、all-targets 严格 Clippy 与 21 对文档漂移检查均终态通过。首轮受限环境两项 HTTP 回环测试失败，允许本机回环后定向 2/2 和完整回归通过，未修改业务规则绕过；需要已安装模型的显式重资源测试仍按其 ignore 条件另行验收。

用户提供逐句方案后确认的播放方向：边界执行、界面状态、音频输出测量分开；AB 回跳只保留一个执行者，异步代次检查与原生命令串行同时实现。最新 Clock 适配提交 4ef5b53，Windows 06b/c 原生范围 AB 实验仍失败，终态 audio-pts 为空不算 0ms；nativeRanges 默认关闭。下一批先补每次 await 的命令屏障和有界 pause=yes 确认，再小样本比较范围/独立单句 PCM。暂停确认和应用命令队列排空不等于声卡缓冲已静默。clean 主轨保持采样数，未来单句派生需记录课程起点偏移，不覆写整课原件。

## 2026-10-17 队列运行时与两组合根入口

共享 `ProcessingRuntime/ProcessingHandle` 已补线程所有权、启动设置门、无丢唤醒异步结果等待、独立队列控制与关闭 join；headless 已在 07c58a4 接入，FFI 本批接入同一运行时和 `queue_*` JSON schema。最新 all-features 全 workspace 离线回归、严格 all-targets Clippy、21 对文档守门通过；运行时 13 项、JSON API 3 项、FFI 3 项通过。FFI 实际持有 App/等待 provider 时仍能接收、查询、读取事件及取消另一个排队请求；取消按原 UUID，不误停活动任务。文件接收取消、同 UUID 并发 begin 和 close/open 旧回调擦除新入口均已补回归。

实际 06e DLL（SHA256 526112bcb7a59331984fd2748fd1647ac12d793a6cdcf0df1c4a5b3f27faba9d）与 fresh headless 通过 Dart 原生桥接测试，Unicode/精度往返及同配置重放均成功，HTTP 夹具总调用一次。首轮新夹具漏 `finish_reason=stop`，生产解包器正确拒绝，补全协议后通过；未绕过服务身份校验。该包早于最新 FFI 接收控制修补，后者不冒充已装包验证。

当前未完成：Flutter ACK/业务完成分离与第二提交、持久队列阶段投影、Android decode/JNI 先取同一队列许可、媒体挂接任务化、跨进程客户端及正式包。NativeStage 实施设计另见 bootstrap/NATIVE_STAGE_PLAN.md。Windows 06e 原生失效暂停已确认 pause=yes、暂停后音频时钟稳定，AB 分项通过；最大音频时钟偏差仍 90ms，完整轮在已练习课程还原的客户端结果收尾失败。数据库证明原 UUID 已成功创建修订，禁止凭 UI 失败新派发请求；正在补精确响应/出站 journal 收尾观测。六阶段仍为 36/60。

## 2026-10-17 原件保全、客户端收尾与原生阶段基础

Windows 06f 真实错误已定位：Rust review 已返回新 material_id，随后 RequestOutbox.finish 删除原请求 JSON 遇 Windows sharing violation（errno32），使成功被清理异常覆盖。修补 39d3790 在采用业务结果时独立持久化完成收条，清理失败仅整理本地记录，旧重试不重派；多个控制器共用目录 IO 顺序，成功清理即释放完整结果缓存。12 项相关回归含真实 Windows 禁止删除句柄、新执行环境读取收条、并发目录扫描及刷新失败；根完整 Flutter 回归 55 项通过，2 项原生专项按环境显式跳过，不能据此宣称最新安装包通过。06g 将另用新工作区实测，06f 原件不删除或重派。

Android 修补 f81e7c0 保留 JNI 已返回的完整 raw bytes，晚取消不再丢弃；同步调用返回后 watcher 必须 join，中断 join 仍保留结果并恢复中断位。实际 Kotlin 编译及 5 项协调回归通过，没有运行模型/新 APK，不代替设备生命周期验收。独立单句文件实验 843da6f 的两轮 Python oracle 均验证 42/42 切片完整 payload 与整数帧精确、原轨不变；尚未接默认播放器，不能当作声音停止精度。

NativeStage 第一批实现 core typed Decode/Transcribe、严格 DTO、只增 SQLite 0016 与 CAS/原件记录：完整 ASR raw 和摘要同事务保全；未取得可信实际退出收条时禁止释放处理槽，恢复只能标 Interrupted，不凭取消通知、JSON stopped 或 Rust 锁取得认定停止。新增 10 项真实 SQLite/受控线程回归通过，core/storage 相关全套及严格检查通过，根 workspace/all-features 整合也终态通过。可信停止证明不可反序列化有编译失败测试。仍未接 Android broker、JNI 私有通道、前台服务或界面，且未知原生存续的恢复尚无进程死亡证明，继续按未完成处理；边界见 storage/NATIVE_STAGE.md。六阶段保持 36/60。

## 2026-10-17 私有同步 JVM 传输

Android 阶段通道选择 Rust worker 同步调用 Kotlin，不再增设 Dart mailbox 或 Kotlin Executor。FFI 新增固定 jni 0.21.1、JavaVM/类 GlobalRef 注册、每线程 scoped attach/local frame、同原始 stage key 的 execute/cancel/release；不跨线程保存 JNIEnv，不持 Activity 或跨长调用持注册锁。Java 异常清除但不记录正文，异常、取消通知和 release 均不构造停止证明。业务阶段 driver、前台服务及新 Android 路由另批接入。

真实宿主 JVM 在 -Xcheck:jni 下验证同步调用所有权、取消后仍未退出、提前 release 拒绝、真正返回后释放、重复注册和异常后 Unicode 调用，显式测试通过；普通测试保留显式 ignore，不以跳过当通过。Android x86_64 与 aarch64 NDK 交叉检查、FFI all-targets 严格 Clippy、FFI 与 headless 入口回归均终态通过。NDK 初次工具路径与受限临时目录失败已保留诊断，允许正常编译目录后通过；以上不是新 APK、JNI 模型、前台生命周期或进程死亡恢复验收。详见 ffi/NATIVE_JVM.md，进度仍 36/60。

## 2026-10-17 共享原生驱动与新用户裁定

bootstrap 同步 NativeStageDriver 已落：独占目录预留、原 job/worker/generation 检查、取消转发与 join、完整原件先保存、真实退出后再收集晚到文件、同 UUID 复用、未派发许可独立回收。原件/停止/许可回收的临时本地数据库错误保留原 owner 和证明，仅重试同一本地幂等写，不重跑 JNI。超限/无效产物保存完整 owned 文件及版本化拒绝收条，确认真实退出后收口，不冒称已解析或已将超限 body 存入 SQLite；失败 FIFO 头仍需用户正常处理，不偷跳队列。12 项真实 SQLite/受控线程/OS 锁专项及 bootstrap 严格检查通过；整合 workspace/all-features 已终态通过，最后补的许可读取/回收故障另有定向回归。受限环境硬链接探针明确 Access Denied，测试保留失败/中断事实，允许正常本机文件权限后所有专项通过；不降低 no-replace 规则绕过。driver 尚未装配到完整 Android 导入、服务或进程死亡恢复。

06j 的实际复查按钮与旧 SQLite 已保存结果现已独立只读核验，复查 diff/还原/采纳计入新检查点，总 37/60。新 NFR 裁定 ADR-CODEX-03 已提交 1fcd931，当前 engine_boundary_v2 为确认 pause 后即时 audio-pts 最大绝对偏差 ≤30ms、原生范围 N≥30 冷热分列，旧80ms报告保留原失败结论。一次环回分布只作诊断；当前未用旧8样本冒充新门通过。

用户另新增 A 类 ASR 30 秒 chunk 持久检查点和 4h 流式内存趋势验收，计划见 NATIVE_STAGE_PLAN §8；此前 task 级恢复、C++ 前缀保全和新双 ABI .so 不等于 chunk 续推已实现。实体 SM-X520 已经 ADB 授权，只读识别 Android16/API36、arm64-v8a、4KiB 实际页、MemTotal 7,839,888kB；新库/新 APK/真机执行分别验证，模拟器结果不得移记实体。400MB 仍按用户决定仅作优化目标。

2026-10-20 原生投影后续补检：固定dc4e8e7，完整Android ARM64适配编译及16项host均实际0，输入摘要未变；无模型/设备、未发布JNI或安装。正式记录native-token-word-projection-20261020-01.json的android_compile_followup；此前host-only边界仍属原批次。


## 2026-10-24 豆包录音文件接口与实时听写分离

先完成真实9.3秒录音极速HTTP验证（见既有live收条），再接入 `doubao_file`。新文件制课服务以Base64 HTTP上传，沿现有RawProvider/检查点先保存原件再解码，不按音频时长逐包等待。录音响应不要求流式definite字段，空白词占位不冒充有效时间。上传/等待响应均响应任务取消并关闭实际连接，已收完整原件优先保留；在途结果未知不自动重发。

麦克风仍使用原实时服务；旧文件流式任务保留原身份及读取/恢复路径，不静默改接口。设置目录将其归入历史文件能力，并提示新制课选择录音文件服务。100MB/2h为厂商单文件限制，长课通过后续约10分钟批次接线解决，本批不能据此宣称长课流水或安装包验收完成。验证范围及初次目录断言修正见 `validation/doubao-recording-file-adapter-20261024-01.json`。


## 2026-10-24 下一版YouTube范围登记

用户确认YouTube链接制课下一版推进：原文原声、划句/翻译/学习、官方嵌入播放；逐句暂停和循环单独实测。本轮只登记ADR-CODEX-16和下一版清单，未加依赖、未调用字幕供应商、未实现YouTube入口。Supadata仍为候选。已确认逐词能力后移与未排期OTA/P1/商业规划分列，防止历史“下一版”标签导致重复开发。当前豆包、分批制课、风险审查、进度条与Windows Space是本轮授权开发，不因此暂停。




