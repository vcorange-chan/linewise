# 自动句级边界 v2：纯规则批次

首批范围：Core 纯规划与相关测试。后续 App/SQLite 批次见文末；生产装配、GUI、模型与安装包分别验收，不能据此宣称自然课堂已通过。

## 共享输入与输出

入口 `sentence_boundary_v2::plan(sentences, words, vad_frames, reliable_coarse, duration_ms, policy)`。

- 原文映射与词事实复用 `ReviewSentence` / `ReviewWord`；调用者须先核 `CompleteAlignmentEvaluation`、原文 TextPlan、PCM 和处理身份。Core 不重复 tokenizer、不加载文件。
- `SentenceBoundaryPolicyV2` 显式保存静音最短长度、VAD阈值及偏好余量；新 recipe 为 `sentence-first-observed-quiet-neighbours-v2`。
- 输出按原句连续区间形成 units，分别保留原CTC包络、最终播放范围（可为空）、每端依据、低分词索引、未解决内部句界和问题点。
- `word_timing_verified` 恒 false。句级可用不代表原低分词已验证。
- `ReliableCoarseRange` 不实现反序列化：只有可信适配器核原件、完整文本归属和原时间轴后才能提供；Core仅核结构、哈希形态和邻界约束，不能靠一个哈希字符串自证真实粗范围。

## 判定边界

1. 原句首尾及相邻边界词均达到既有0.5时，无静音也保留原CTC句界，类型 `ReliableCtc`；连续讲话不新增强制静音门槛。
2. 所有原词时间和分数原样保留；内部低词仅诊断。弱首尾/邻词允许由包络外、实际观察且覆盖连续的静音补足播放边界。
3. 余量按真实静音选择，100ms只是默认偏好；不固定扩200ms，不将缺失VAD帧当静音。相向切点在短静音内交叉时使用同一个真实切点，不发明两个钳制位置。
4. 一处弱句界没有安全证据时，仅连接相邻的最小连续块；可靠的外端可界定粗块。不扩大到无关好句，不用全课粗范围把局部失败改成全部成功。
5. 外端也不可靠时，仅精确覆盖该块且不侵入邻句/截掉强词的已核粗范围可用；否则 `Unresolved`、`playback=None`。原文字、CTC包络和问题点仍保留。
6. 非正词区间、词序/覆盖错误、非有限分数、VAD越界/重叠、坏粗范围等硬结构错误不产生规划；可信但与强词/邻句冲突的粗范围仅使该块未解决。
7. 无标点尾段保留 `UnpunctuatedTail` 诊断，不冒称完整句。原文及尾段语义仍由既有英文划句模块表达。

## 旧行为与后续接线

- 不改 `sentence_timing_review-v1`、原词级0.5门槛、旧人工确认或旧收条。
- 仅提取原 `acoustic_boundary` 的观察静音合并、quiet_cut、covered为 crate 内共用函数，v1仍执行等价逻辑。
- 后续 Media 可以复用同一 TextPlan 映射与单次VAD推理，然后调用本入口；必须新增显式原生策略/报告封套及App外层recipe，绑定原报告/PCM/原文/VAD模型与运行时，不能给旧UUID静默换策略。
- 原始CTC包络与播放范围分存。当前 `AcousticBoundaries` v1验证要求播放范围包含原包络且扩张≤其policy最大值；v2的可变范围/外部粗块不可直接冒充该旧格式，需要显式版本化接线。
- VAD原16k帧末端使用向上取整，而报告源PCM时长有既有舍入策略；后续适配器需统一原时间轴定义，不把容器时长或任意1ms容差当样本证据。

## 本批仍未解决

- 本规划不会向内移动错误的弱词CTC边缘；没有包络外安全证据时会明确未解决或局部粗块。要解决该类错误需实际声学与邻词证据，不能只删一个if门槛。
- VAD静音不是低能量辅音完整性的独立证明；CTC/VAD语义错误也不是纯结构测试能排除。
- 真实自然课堂CTC+Silero、代表性弱读/尾辅音/连续讲话试听、原生取消/保存、两端播放器/包验收均未完成。
- 无需每句人工签字；后续是对策略及代表性素材验收，不伪造人工确认。

验证状态：本模块10项、原acoustic 6项、Core all-target严格检查首轮全部通过；16项唯一语义案例。3个Core源码测试前后哈希一致，详见同目录sentence-boundary-v2-core-20261024-01.json；未加载模型或验证生产接线。


## 2026-10-24 App 与 SQLite 自动发布基础

- 已确认的变化点：今后语言、对齐模型会增加；本批只支持 Windows 英文原文原声。GUI/headless 等入口共用 App 请求身份、规则与同一事务，平台不另写发布流程。翻译、自由文本清洗、商业账号/付费能力不在本批实现。
- 新 `OfflineTextPolicy::EnglishSentenceBoundariesV2 { policy }` 使用独立 recipe、输入 fingerprint 和处理身份；V1 字节及原词级 `TextAlignmentResponse` 验证不放宽。新 typed V2 响应由原生装配从已保存、已核对身份的报告投影，用户入口不能直接提交 plan。旧 UUID 不升级、新策略不得冒用旧收条。
- 自动证据与人工试听是不同授权入口。两者共用 `timing_course::original_content` 纯内容构造及 Storage 不可覆盖的内容保存基础；旧人工确认/CAS 继续只在人工发布入口执行，自动路径不制造 `Accept` 或 `listened`。
- 有至少一个可靠播放 unit 时，完整 `ReadingDraft` 与不同 ID 的派生课程并存；只让未决内容不可逐句播放，可靠内容照常使用。0 个可播放 unit 才只发布全文阅读稿。每个播放 unit 保留精确原文切片，所有 `words=[]`、`word_timing_verified=false`；合并多句的粗块显示为粗块，不冒称精确单句或词级定位。
- schema23 只增 `course_provenance` 可选表（课程 FK 删除自身 metadata，原稿关联不做级联）。按源句数计算 N/M，另外保留播放 unit 数、粗块数、完整覆盖标记、原稿 ID、报告/PCM/全文身份及所有未决区间。它随课程长期保存，不依赖可删除的任务或诊断收条。
- App 的 `source_coverage` 可选视图字段与 `reading_notice` 已实际投影 N/M、粗块、未决数和逐词未核定说明；旧课程没有该字段。完整原稿可经既有 `openCourse(source_reading_id)` 打开，Flutter 展示与交互由后续定向批次验证。
- 新原子端口消费已经受理的 V2 pending/context，一次提交全文、不可覆盖派生成品、分析、原声媒体、覆盖 metadata，并完成原 idempotency / file / processing 结果。不会在旧 `complete` / `finish` 中再次提交。错误回滚、取消、错属报告和未知执行不会被改成成功；明确已完成的失败响应可以保留全文阅读稿。
- 原稿和派生课程删除独立；不级联删除另一课程，不删除外部用户原视频/音频。源文件实际首尾作为边界的 Core 策略另批接入，本批不伪造源外声音或把来源范围当词级发音证明。

本批验证：50 个唯一受控语义案例通过（App 新4、Storage 新5及旧22、旧 App 离线10/词级文本5/人工构造4）；App/Storage all-target 严格检查退出0。使用真实私有 SQLite、受控模型响应与故障 trigger，无真实模型/SDK/供应商请求/用户资料或真人试听。首轮 Storage 无 serde 直接依赖、次轮测试 StoreBundle 不支持 Clone 的编译失败分别保留，修复不增加运行依赖；最终收条见 `native-sentence-course-app-storage-20261024-01.json`。