# Windows 英文离线 CTC：句级验收方案评估（2026-10-22）

> 2026-10-23补充：ADR13下已另行实现“已知CTC失败后退回可靠Whisper原范围”，只生成明确的粗块，不采用低分CTC词时间；38项定向检查通过，见`../offline-whisper-coarse-fallback-20261023-01.json`。这不等于本文拟议的低分句级采纳方案已获批准，也不关闭纯TXT精确对齐验收。

- 状态：用户选择“评估句级验收方案”；尚未批准修改 0.5、生产策略、数据结构或历史失败结论。
- 基线：0e27205 候选；本文是设计评估，不代表新能力实现、人工试听或自然课程验收。
- 范围：Windows GPU 英文离线、原文原声、按需 CTC；复用共享 Rust/App，Flutter/headless 只收集意图。
- 变化点已明确：今后可有不同对齐器/质量策略，多入口共用一次判定；本批不扩语言、云、VAD模型或清洗权限。

## 1. 这轮证据能说明什么

- 旧 20.160 秒样本从 VTT 31.389 秒开始；Anyways 为 0.2222486433947779、2–222ms，严格门槛失败。
- 同一已存概率的 Rust/TorchAudio 首词结果一致；原 Torch 与 ONNX 前 1000 帧 argmax 差异 0，实际 Whisper 42 词也首词失败。
- 新开发对照追加 26.600–31.389 秒真实前文；旧后缀 322560 个 PCM 样本逐字节保持，目标增加前 11 词。
- Anyways 变为 0.7957768619060517；CTC 估计起点 4722+26600=31322ms，比旧裁点早 67ms。
- 67ms 来自 CTC 推定，未经独立人工听辨；不能写成已证实断音，分数改善也不能归结为单一原因。
- 同后缀 left 0.5029→0.3295、with 0.5594→0.4012、cylinder 0.7166→0.4954、a 0.5680→0.3971。
- 同 48 词后缀低分数 6→9；完整 59 词有 14 个低分，native strict 首拒 Definitely≈0.1166，整段没有通过。
- 这些是给定模型、窗口上下文和目标约束下的路径分数，不是“词正确概率”，句均值也不能证明边界正确。
- direct-context.wav 独立扩展解码与旧 PCM 有 308638/322560 个样本不同，最大 int16 差 1934。
- 因此实际对照使用“真实前文 PCM + 原 PCM”开发拼接；并非一次连续解码，拼接边界影响尚未排除。
- 原历史 WAV 已缺，新 WAV 与历史 SHA 不同；本对照不等于旧样本复现，也不能算真实自然输入验收。

## 2. 现有能力与缺口

| 位置 | 可直接复用 | 当前限制 |
| --- | --- | --- |
| media/ctc.rs | 同一 DP 路径、WordEvidence、精确原文/顺序/帧时间、严格拒绝谓词 | 首个低分即返回，不能产出完整“低分但结构合法”的生产候选 |
| media/ctc_onnx.rs | 分窗/有界工作集、AlignmentAttempt、可选开发概率捕获、模型 recipe | 失败 raw 无 subtitle；detailed 只保首个 EvidenceRejection，开发捕获不是常规持久契约 |
| bootstrap/native_alignment.rs | 惰性模型绑定、PCM/模型/recipe 校验、Align stage、recorded_raw、退出证明 | 没有句级评估策略；旧失败 raw 常仅 75B，不能凭空恢复完整词证据 |
| app/offline_audio.rs | Ready/NeedsAlignment、完整原文句候选、可靠 Whisper cue 不调用 CTC | aligned_sentence_plan 只接受 Aligned 且完整匹配的词戳，不能直接吃诊断候选 |
| core WordSpan / Sentence | confidence 原值或未知、完整 words、句起止、SplitFidelity | 无“人工已验词”字段；Degraded 按ADR13也可表示缺可靠内部句界的原范围粗块；不表示低置信词已经通过逐词验收 |
| core Material / review | raw/linear/sentences/fingerprint；幂等命令与修订基础 | 无通用质量审核字段；SentenceChoice 只有 restored/adopted_ungrounded，不能冒充时间确认 |
| core acoustic_boundary | 既有 quiet/邻句约束、BoundaryIssue、证据与播放范围分离 | 无 VAD 时不能造静音；本轮 offline_alignment 未配置 acoustic，且现有附件校验不能原封接此派生链 |

- SentenceAnalysis.fallback_reason / SentenceView.fallback_reason 显示清洗、翻译或粗块降级原因，不是独立的时间验收收条。
- playback_text 目前检查完整匹配、区间和分数合法性，不按 0.5 筛低分；mute 也不能靠“写入低分 words”获得安全隔离。
- Material 无现成“质量通过”布尔值；必须诚实增加最小证据载体与投影，不能声称只换一个 if 就完成。

## 3. 建议分开三个判断，严格结果保持原义

1. 结构可用：全文/词序覆盖、路径、时间、身份、模型输入合法；任一失败不得生成可采纳候选。
2. 句界候选可审：给每句首尾词及切点两侧邻词列明帧、时间、原分数、来源 cue、上下文和疑点。
3. 用户验收可播放：在明确展示未通过逐词严格验收后，用户逐句确认原声完整、切点不吞字且不串句。

- 逐词 strict 的 0.5 不变，Failed 仍为 Failed；拟议句级采纳是另一个明确版本的业务判定，不改写模型结果。
- 首批建议仅让首尾及内部切点相邻锚词满足现有 0.5、全文结构合法的句子进入“保留内部低词”的试听采纳。
- 这只是候选资格，不等于边界已真；高分也需听实际范围，不能以句平均值/低词比例/多数投票覆盖弱边界。
- 首尾锚词低分、贴录音边缘、相邻词挤压或边界来源不明：维持 NeedsManual，不自动补字、平移或均分时间。
- 若要允许弱首尾在人工定位后使用，必须增加“人工核定起止+原媒体核对”的独立记录；是否做属于下一裁定。
- 仅点通用“继续/采用清洗版”不足以成立；人工确认不提高 confidence，不更改 grounded，也不等于词级验收。
- 原课有任一句未获可靠边界或明确确认，先保完整原件和评估，不丢句、不只发布通过片段冒充完整课。

## 4. 必须硬拒绝、不能用试听确认绕过

- PCM/源哈希、模型/recipe/任务绑定不一致，已存 raw/退出证明损坏或来源不明；未知 native 结果不得自动重发。
- 缺文件在实际需要 CTC 时 NotSent；未用到 CTC 的可靠 Whisper 句界课程继续沿现成 Ready 路径。
- 非有限或范围外分数、非正区间、超出音频、时间逆序/重叠、整数溢出、非法 tensor/vocabulary。
- 目标字符不可表示、强制路径/全文覆盖不完整、词序/原文不一致、遗漏/重复/跨句错挂、不可证的内部切点。
- 用字数插值、把未知分数补 1、删掉低词后声称完整对齐、借 VTT cue 戳或 VAD 静音冒充词声学证据。
- 无可靠词时间仍做删除/静音、自动采纳无据改写、缺媒体就写完成收条；句级确认不扩大这些权限。

## 5. 最小实施顺序（需用户再批准）

1. core/media 新增版本化评估入口：复用同一 DP/回溯与分窗，分开硬合法性和分数分类，收齐实际词证据。
   旧 align_section/assemble_subtitle 及 strict JSON/recipe 保持；不重写算法、不修改模型 min_word_confidence。
2. Align raw 可选附加评估报告（旧请求省略，旧字节不变）：完整候选、所有低词、边界疑点、报告版本及输入身份。
   strict status/reason 原样保留；硬失败报告不能进入可采纳分支，不因 reason 叫 below_threshold 就假定仅低分。
3. App 增加显式句级评估策略与纯验证器：把新报告映射到逐句可试听候选；旧入口仍只认旧严格契约。
   策略进入外层处理指纹与 Align recipe/派生身份；Whisper 请求/身份不变，旧 UUID 不静默升级策略。
4. 使用现有 NeedsManual/Resume、幂等命令与原件存储；只扩展时间确认命令和最小持久证据，无第二任务状态机。
   确认记录至少绑定 request UUID、报告 SHA、PCM/原文/策略身份、句定位、核定范围、同意/拒绝及时间。
   记录一旦换报告/范围/文本即失效；不能复用 SentenceChoice.adopted_ungrounded，存储和跨入口投影是需开发项。
5. 确认后 Resume 只读同一 native artifact/report 和确认记录，不重复 Whisper/CTC；先保存媒体，最后写完成收条。
   新流程在首次 Align 保存足量证据；旧 75B 失败没有这些证据，不能宣称“仅解析旧 raw 就能重新评估”。
   如需评估旧失败，须显式授权新对齐尝试并引用已存 Whisper raw/PCM；身份和派发仍按既有规则，不自动推理。
6. 产物保留原 ASR raw 与原声；只在已核定句界构造完整 linear。任何词尚未达严格标准，首批该句 words 置空。
   完整候选词/低分标记保留在报告而非可信 words；句级播放可用，原文文本完整，关闭该句词高亮与声音清洗。
7. 增加最小质量投影：明确“句界人工核对／含低置信词／词高亮不可用”，复用课程/句视图，不把阅读稿设为成功。
   新字段缺省兼容旧材料；评估/确认记录属于证据，不再建立 Pending/Approved 等并行生命周期。

## 6. 句级如何可测，词级何时能用

- 每句记录：原文词数、完整覆盖、首尾/邻词分数、全部低词及比例、句界来源、范围、边缘/邻句疑点、用户结论。
- 每个切点听“原片前后上下文”和“实际逐句范围”；人工核对首词完整、尾词完整、下一句首词不串入。
- 记录可重复复核的原媒体时间范围及不确定原因；不从 CTC 自己的时间生成“人工真值”，不新增拍脑袋毫秒门槛。
- 按 ADR-CODEX-05 与验收文档 07 §1 的功能口径验实际句末暂停、连续/逐句切换、冷重开与原声，不以引擎时间等同听感。
- 首批仅完整严格词证据句保留 words；含任一低词的句子全部禁词高亮，避免稀疏 words 破坏全文匹配不变量。
- 将来局部高亮需新增按词证据资格的共享投影并逐项验证；人工句界确认不能授权局部高亮或静音。
- 无据清洗继续原句原声；听写文字判分不因此获得或需要伪造词时间，采纳不改变声音证据。

## 7. 建议的有限真实样本与回归

本节是评估策略的建议样本集，尚不是新增冻结 NFR 或发布数量门槛。句级确认通过不等于 #33 的逐词播放验收通过；该项仍需真实完整严格词证据成品及实际播放。

| 集合 | 预先选定内容 | 必须观察 |
| --- | --- | --- |
| N1 自然完整英文，约 10–30s、至少 3 句 | 独立连续解码，确有 Whisper 粗 cue 内切点，不能只走 Ready 绕过 CTC | 每个句首尾试听、低词全披露、原文原声完整、媒体后完成 |
| N2 自然犹豫/缩读/重复词，约 10–30s | 包含内部低词但较强边界候选；若不存在即如实失败，不多试到绿 | 严格词失败与句级可用分别报告；无词高亮/静音，听句界再决定 |
| N3 自然紧邻无停顿/录音边缘，至少跨一个推理窗口 | 容易吞尾/串句或弱首尾；使用正常媒体链而非拼接 | 高分也不能免试听；不可靠句维持人工状态，不能自动“全部通过” |
| D 开发对照（不计自然通过） | 已有 20.160s 与前文拼接样本，固定概率重放 | 上下文分数升降、拼接限制、历史失败均保留 |

- 每个自然样本在推理前固定素材/PCM/文本/模型/recipe/策略 SHA；逐句列出全部结果与失败，不只挑能过的句子。
- 人工确认由用户实际试听后记录；文档、模型输出、控件点击或 AI 推断均不能代签。
- 定向回归四组：①旧策略/序列化不变，新报告保留 strict Failed；②低内部词可审、弱边界及所有硬坏证据拒绝。
- ③同 UUID 重开/确认冲突/报告被改/未知无 raw 不重发，确认后 ASR/Align 推理计数不增加；④媒体尾失败保全部证据，完成顺序与词高亮/静音禁用。
- 若自然输入未产生“内部低词、可信句界且实际听感完整”的样本，只能判方案未获正例，不能调阈值去制造成功。

## 8. 待用户下一裁定与当前发布边界

- 建议批准下一批的范围：完整评估证据 + 强边界/低内部词的人工句级采纳 + 不可信句禁词高亮；0.5 与旧 strict 不变。
- 需决定：是否允许人工重新核定弱首尾，以及是否接受“可逐句播放、暂无词高亮”的明确功能等级。
- 未批准前不做生产改动；0e27205 保持现状。可靠 Whisper 句界课的既有通过有效，需 CTC 的自然样本仍有限制。
- 该限制不撤销固定候选已有包/GUI证据；若宣称“普通英文课自动离线均可用”，当前证据不足。
- 下一批至少完成上述自然样本、恢复/媒体回归及新包实际播放；不以本评估解除发布限制。

## 9. 核对来源

- 当前代码：[ctc.rs](../../crates/linewise-media/src/ctc.rs)、[ctc_onnx.rs](../../crates/linewise-media/src/ctc_onnx.rs)、[native_alignment.rs](../../crates/linewise-bootstrap/src/native_alignment.rs)、[offline_audio.rs](../../crates/linewise-app/src/offline_audio.rs)。
- 字段/消费：[timing.rs](../../crates/linewise-core/src/timing.rs)、[segmentation.rs](../../crates/linewise-core/src/segmentation.rs)、[execution.rs](../../crates/linewise-core/src/execution.rs)、[playback_text.rs](../../crates/linewise-core/src/playback_text.rs)、[mute.rs](../../crates/linewise-core/src/mute.rs)。
- 产品依据：[02 ADR-CODEX-11](../../Productmanager/docs/02-用户决策记录.md)、[03 PRD](../../Productmanager/docs/03-PRD.md)、[07 §1](../../Productmanager/docs/07-验收标准与矩阵.md)、[ADR-CODEX-10](../../Productmanager/docs/ADR-CODEX-10-统一播放流与模式切换.md)；核心规则共享、零文本损失、无据不造时间及安全回退继续适用。
- 历史证据：[CTC 归因](../ctc-natural-attribution-20261022-01.json)、[原 Torch 对照](../ctc-original-forward-attribution-20261022-01.json)。
- 本轮对照：[前文对照正式收条](../ctc-context-attribution-20261022-01.json)；target/ctc-context-diagnostic-20261022-01 的 preparation.json、capture-01/diagnosis.json、replay-reference.json 为开发输入/概率，不计课程验收。
- 本文仅静态读代码/文档/已存结果；未执行模型、FFmpeg、Cargo、SDK 或 Git，未修改生产代码及测试。