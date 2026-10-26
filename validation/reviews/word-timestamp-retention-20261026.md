# 词时间保留与句内目标补位

范围：共享 Rust 制课。模型/供应商已经启用词时间；本变更不新增 HF、WhisperX、Python、请求队列或毫秒验收门槛。

## 第一批：已知句界也补清洗目标的词时间

- 新受理并具备 CTC 的任务冻结 `anchored_three_rounds_and_word_targets_v2`。旧任务的缺省策略、`anchored_three_rounds_v1` 和相应身份字节保持原样，不在恢复时升级。
- 新路径按原始 cue 的完整词证据保留独立的源字符范围锚点。一个 cue 缺词，不再撤掉来自其他 cue 的可靠锚点；部分锚点不冒充完整逐词对齐。
- 清洗目标缺词时间时，即使句首句尾已知，仍进入已有 `align_semantic_window_v5` 原生端口。窗口使用包含目标的原始 cue 和精确 PCM 帧范围，最多沿用现有 60 秒窗口预算；相同窗口不重复派发。
- 逐词结果需通过原文完整映射、词序/时间单调、PCM/窗口/句子/报告身份检查。已有 ASR 锚点优先，CTC 只增加不冲突的可靠锚点；不能按字数或音节补造时间。
- 每项 Delete 单独绑定：有完整目标覆盖才设置 `grounded=true` 和真实词数组范围；缺失目标保持两字段未知，保留原声并记录具体操作的源字符范围。不因一项音频增强失败撤掉其他可用操作、已校验正文或同版译文。

## 持久化与媒体入口

`SentenceAnalysis.word_timing_policy` 缺省为 `None`，且 `None` 不序列化。V2 值保存正文摘要及每个 `Sentence.words` 项对应的精确源字节范围。索引只引用同一持久词数组，不能以缺失词前后的项目凑数。

原 `core::mute::plan_mute` 的完整词语义不变。新 `plan_mute_with_policy` 只有显式 V2 才采用部分词映射，且每项必须已绑定真实时间；范围、摘要、词序或时间轴不符时仅该静默不产生。下列共享入口均读取同一持久策略：

1. 联合处理候选的权限/声音检查；
2. 发布前 `PreparedCourseCandidate` 的处理音轨计划；
3. 保存重开后的 `App::audio_plan`。

策略属于新任务处理身份，映射属于逐句分析 JSON；不新增 SQL 表或迁移，不重写历史原件。旧数据可由新客户端读取；含新字段的课程不宣称可由拒绝未知字段的旧客户端降级读取。

## 验证边界

已加入定向回归：已有句界仍补目标、局部原件重放不再调用模型、其他 cue 缺词不撤已有锚点、重复词歧义不猜测、两项删除仅一项静默、正文/同版译文保留、SQLite 保存重开后声音计划一致、源文/索引/时间轴错误拒绝静默，以及旧 V1 不升级。

这些是离线夹具与真实 SQLite 路径检查，不代表已完成真实 CTC 模型、两端安装包或人工试听。

第一批验证结果（2026-10-26）：

- core 新部分词/持久策略 5 项、身份与旧 golden 9 项、旧静默计划 7 项通过；
- app 新目标词/保存重开 4 项、既有语义划句 20 项、既有边界夹逼 7 项通过；
- bootstrap 冻结策略/旧任务恢复 8 项通过；
- core/app `--all-targets` 严格 Clippy，以及 bootstrap `factory-native-ctc,factory-http,factory-sqlite --lib` 严格 Clippy 通过。

本批未运行 API、真实识别模型或 SDK 安装包构建。最初严格检查发现两处新增测试的 `Vec<Range>` 单元素写法警告，已改为明确的单元素迭代器构造，复检通过。

## 第二批：供应商及 Windows 原生逐词保留

- OpenAI、ElevenLabs、豆包文件/旧文件流式适配共用 `reliable_word_evidence_within_cue`。不合法词仅失去自身时间，邻词原时间与完整原文保留；不为零时长词造时间。ElevenLabs 的粗范围仍保留可用邻词。
- 新云响应身份追加 `:source-mapped-partial-words-v1`，请求协议、上传及服务参数不变。旧身份注册历史解码器，继续执行原先的整片检查，不以新解析结果替换已受理旧任务的结果。真实 SQLite/executor 夹具同时检查已保存原件可重放、结果未知仍不新派发。
- 部分词进入 V2 句内定位前，以单调词序和原文位置进行唯一性映射。重复词存在多个可行位置时不猜；该处留待局部 CTC，不把缩短后的数组下标当成原文词号。
- Windows GPU Whisper 编译分支按词标记可用性：坏词不再清空其左右可靠词。Android 本地分支保留原输出规则；两端云识别使用上述共用 Rust 修复。

### 交付必须完成的原生边界

需在最终整合树重建 `crates/linewise-media/native-whisper/CMakeLists.txt` 的 `linewise-whisper-worker` 目标，保存新 worker SHA 并打包；不能沿用旧 worker 二进制。该 SHA 自然进入既有 Windows 运行身份。

Android ASR recipe 按原算法摘要七份实际源码。共享头文件变化使本树摘要变为 `5a48b2b96a63b3bd3e142cf843bc0bd8fc4042e0ff9b009414141c12925c8a69`；未硬编码旧摘要掩盖变更。Android 本地输出规则保持旧分支，不等于旧未完成 JNI 会话可跨 recipe 直接续推；身份不符只提示，不自动识别。已保存原件和课程继续读取。

### 原生无模型夹具

`D:/Projects/Linewise-artifacts/validation/word-timestamp-native-host-20261026/20261026T043225Z-5472a3ff2187/summary.json`：生产头文件 host oracle 通过，current/Android 各执行 20 项；含 4 组单坏词左右邻词保留。Android 旧分支与基线输出字节一致，旧有效输出字节一致。实际测试数由程序输出读取，不以零项或硬编码计数冒充通过。

该测试仅用开发期 Python 驱动宿主 C++ 夹具，不运行 Python 产品链、不加载 Whisper/CTC 模型、不生成 APK/JNI、不替代真机或人工验收。修正了旧 fixture 对“完整诊断原件返回后可进入下一块”的过期断言，未修改该生产恢复行为。

第二批定向回归：供应商 HTTP 契约 28 项通过、1 项因需私人已保存 wire 明确跳过；App 目标词 6 项、历史服务上下文 2 项通过。后者含四种文件适配 × 已保存/结果未知八个子场景，复用真实 SQLite/executor，确认保存的原件字节不变、未知请求不自动派发。新增时间轴用例确认局部 CTC 100–250ms 映射回原课程 5100–5250ms，既有句首尾不改变。

第二批 core/app/providers（providers 启用 HTTP）`--all-targets -D warnings` 严格 Clippy 通过。跨工作树共享缓存切换前只刷新 core 单包，日志确认三模块实际从本工作树重新编译；不以旧二进制或零项测试认定通过。新增历史重放夹具曾用错 `Ambiguous` 的测试字段名，改为真实 `task_ref` 后再执行上述检查通过。

Android recipe 的 Rust golden 已按实际七文件 SHA 更新，尚待最终整合树执行 FFI 测试/两端原生构建；本分支没有重新编译完整 FFI 或生成安装包。当前真实模型与试听仍由整合任务后续完成。
