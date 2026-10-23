# 自动句级边界 v2：纯规则批次

范围：只实现 Core 纯规划与相关测试，尚未接入 Media/ONNX、App、GUI 或安装包。不能据此宣称自然课堂已通过。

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

