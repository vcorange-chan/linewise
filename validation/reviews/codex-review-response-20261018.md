# Codex 对外部审查的处理意见（2026-10-18）

依据父目录 `gpt-overdefense-review-ark.md`、`gpt-overdefense-review-doubao.md`、`gpt-overdefense-merge-codex.md`，以及本目录 GLM 取消恢复审计、DeepSeek CTC 数值报告和 rank 分析。外部报告原文、原统计和历史失败保留；“可安全删除”的评价仍须由实际调用和恢复路径核对，不能直接推定任务身份与验收证据完全不变。

**最终验证：共享Rust及客户端回归均通过，尚待新包与设备验收。** 会话23012实际exit0，全workspace652 passed/0 failed/20 ignored及严格Clippy通过，见 `../overdefense-rust-regression-20261018-01.json`，共享代码已提交503c7a2。最终客户端会话48954实际exit0，完整144pass/0fail/27skip及analyze No issues通过；直接保存原结果为 `../overdefense-client-regression-20261018-03.json`，85输入清单为 `../overdefense-client-inputs-20261018-03.json`，前后及提交前逐项相同。未执行的新Python归档器已删除，复用既有输出。此前55567因测试FakeAsync互等停止已核归属的夹具子进程后actual1；16658/41938测试时钟与帧同步失败、52846测试144通过但分析一处多余非空断言告警actual1均保留，不重标通过。移除该多余标记后才取得最终03通过。组件结果不能移记新包/真机验收。

## 1. 过度防御评审：本批采纳与明确保留

| 项目 | 处理及边界 |
|---|---|
| 重复解析、重复 plan guard、仅测试字段 | 本批复用首次 `LocalAsrRequest` 解析结果；移除同一次执行已判定的 `plan_matches` match guard；移除无生产消费者的 `ChunkStagePort.last_failure/failure()` 和 `App.reset_cancellation()` 包装，并调整对应测试。不删除实际 plan/input/recipe 绑定和取消令牌作用域。 |
| executor 的 `Parsed/StateAdvanced` 写入 | 采纳停止新写：解析可由已存 raw 重放，executor 尚未提交业务状态，不能预先记作 StateAdvanced。旧枚举、旧 checkpoint 读取与恢复保持兼容；新增旧步骤恢复控制。不是删除历史状态，也不是重新请求供应商。 |
| poison 处理 | 保留。取消 probe 锁中毒不能被当作“已正常装配、取消已清除”；新增控制钉住 fail-closed 行为。不能为减少分支恢复未知执行的派发权限。 |
| Flutter 冗余与展示 | 本批移除重复 action 字符串白名单及导入页材料哈希副标题。权限继续取 Rust `allowed_actions`，不在 UI 另写状态机。初始化通知不能机械删除：设置尚在恢复时，ready、进度和 Stop 必须先可用。 |
| 模型/PCM 哈希 | 未采纳“整条链一律删除”。当前 plan 的模型哈希、driver 使用点校验和原生消费者校验仍在。PCM 哈希参与 source 身份。相邻重复可进一步合并，但 Kotlin load 与早期 permit 校验不是同一个时点；C++ 按路径打开文件不会替它核 SHA。不得仅凭同 PID 就假定之后文件字节必不变。 |
| 存储链、fresh 派发、退出证明 | 保留 record/receipt hash、跨列与链一致性、新鲜派发 proof、已发布 chunk 读回、真实 native stop/death 收条和必要 ownership 检查。重复字段检查可合并实现，不能删掉它们证明的事实。`serial`、逐块取消/所有权检查本批不按“外层也有锁”直接删除。 |

Android 的其余建议尚未在本批实施，结论如下：

- **可做窄清理**：`NativeChunkBroker.begin/cancel` 丢弃的 `JSONObject(key)` 解析；仅测试调用的 `LocalSpeechCall.run` 包装可迁到测试。计数器溢出检查现实上没有验收收益，可收窄；不能同时删掉 generation、旧回调隔离或 watcher join。
- **B1 可去重**：`publish` 已哈希 partial，再原子发布并 fsync；同栈 `verifyArtifact` 又全读 final，确属重复 I/O。后续可去掉第二次内容哈希，保留输出路径/元数据约束、发布失败保全和 Rust 独立核验；本批未实施。
- **B3 不是业务门，但有现存工具消费者**：`WordEvidenceDiagnostics` 的计数、AllocationCapture 和运行时 overlay 字段不被 Rust `WhisperResponse` 消费；受控 session verifier 仍断言 word 拒因，ASR 实验参数仍可要求 allocation/overlay。退休它们须同步工具，不能冒充旧验收无需变化。尤其词诊断的 `reject` 同时设置 `evidence=false`，删除计数不能误删可靠词戳的拒收逻辑；去掉 allocation capture 也不能恢复输出原始路径/正文的默认日志。
- **区分诊断与身份**：运行时 `decoder_init_overlay` 文本不等于构建 metadata 的 overlay 拒收门；真正 CTC `decoder_identity` 有生产 recipe 消费者，不能删。CPP 六源参与 ASR recipe，`LocalSpeechCall.kt`、`NativeStageRunner.kt` 参与 CTC recipe；即使只删死代码，也会改变新任务身份，不能用新 recipe 追认旧前缀。
- **C6 当前不是全前缀恢复故障**：共享 `recover_prefix` 后无 next window 即返回，不调用 prepare/load；已有全前缀零加载控制。Windows prepare 允许 resume==total，Android 的实际推理会话拒绝 EOF 起点，不必因此放开 EOF 模型加载。薄层重复范围检查可收敛，但 JNI signed→unsigned、实际 WAV 与声明参数一致性、连续窗口和失败后只能 close 的检查仍有独立责任。
- **旧 30ms 工具**：ADR-CODEX-05/functional_v3 已在现行文档退役毫秒发布门；旧 `pause_boundary_validation.dart` 仍按 engine_boundary_v2 计算 30ms 和退出码，但不在当前发布入口调用链。应明确其历史研究范围，不重写旧失败或恢复毫秒专项。功能验收仍是有界播放、状态一致和不少于五段真机人工试听。

最低回归围绕实际改动：旧 checkpoint 只用已存 raw 恢复、poison 不清取消、去重后错误输入仍拒绝、发布失败与晚取消仍保全 raw、cleanup unknown 不释放、全前缀不加载模型。Android 若后续清理影响源码身份，合并一次新 JNI/包与身份验证即可，不要求每处死代码分别运行真实模型。

## 2. GLM 取消恢复审计：采纳两个具体故障

来源：[取消与恢复审计](glm53-cancel-recovery-audit-20261018.md)，审计对象是固定 35a 源，不能直接当作当前 main 的结果。

1. **取消意图在重启后被动作投影藏住**：采纳。原路径 Cancelling→Interrupted 保留 `cancel_requested`，却不再提供 Cancel，用户必须按“继续”才能收尾并释放 FIFO。当前 main 改为：执行域已停止的 Interrupted 可明确取消；原 native 仍忙时不授权释放，Active/Restoring/Cancelling 已受理取消时仍不重复投影。补充 core/storage 控制覆盖取消意图、原件保留和后继 FIFO；不是自动 Resume，也不复活 Cancelled。
2. **暂停确认失败永久锁死后续操作**：采纳。当前 main 按 epoch 记录失败；只有更晚代次的显式暂停，在未完成的原生 IO 真正结束后，重新得到 pause=yes 才清门。单纯 invalidate 不等于已停止；不能因超时就丢掉 native Future 或释放播放器。14项暂停相关控制及完整客户端回归已实际通过。

GLM 同时确认的成功优先、按 key/revision 取消、晚到 raw 保全、实际 stop 才释放以及外部 Ambiguous 不重发等边界继续保留。测试中的取消/暂停恢复不等于已完成新候选真实 GUI/真机验证。

另补本批设置竞态修复：服务配置与学习设置分别在真实读取后初始化；文件/安全存储失败允许重试；迟到密钥只回填未编辑且仍存在的 profile，用户输入后清空不被覆盖。设置未确认时限制新派发和 Resume，ready、查询及 Stop 不等待配置完成。新增初始化、retry、编辑保留5控制及完整客户端回归已实际通过；静态peer与真实结果分列。

## 3. DeepSeek 数值报告：保留观察，不接受越界归因

来源：[数值评审](deepseekv4-ctc-numeric-review-20261018.md)、[rank 数据](deepseekv4-ctc-rank-analysis-20261018.json)。原报告、脚本和统计保持原样，本节是独立回应。

**可采纳的观察**：既存短例 raw-logit 原门下，默认 ALL 有 84 个超限元素，disable 有 92 个；337 帧 argmax 相同，15 词/3句顺序和 f64 词边界相同，置信差异在原实验界内。rank 统计补充了超限元素位置。两个真实模型运行仍未通过原始 allclose；关闭优化不是已实现的产品修复。

**不采纳的结论与修正**：

- 未逐算子定位，不能将“FP32 非结合性累积”写成已证根因，也不能说已排除优化器缺陷。disable 仍有差异，只说明现象并非必须启用优化才出现。
- rank0 元素超限不等于 argmax 翻转；CTC 强制对齐使用指定目标路径，非 argmax 标签也可影响结果。“背景标签非决策”不能用来证明强制对齐质量或长素材稳定。
- 产品 AsrProvider 的 ±40ms 套件不能直接替代 CTC 模型导出的实验约定；raw-logit 门确实是工具预设，不是现有生产比较逻辑，但改门须明确新依据。反对未经论证的 0.05 上界及“可捕获所有实质导出错误”的保证，不回改06或disable失败。
- 实际 normalized 输入为 **108216** 样本，非108160。生产 `infer` 是私有方法，返回的已是 log-softmax，不能按报告建议直接调用公开 open+infer 导出 raw logits。现短探针从原22050Hz PCM走 Rust 重采样，再用 Rust 解码器，不是只替换运行时而完全不改变数值路径。
- 本例同一保存波形排除了两端输入字节不同的解释；没有外置波形 mean/variance 操作不等于模型内部没有 GroupNorm/LayerNorm。尚未核验的 fairseq normalize 信息不应被写成转换问题已全部排除。

当前准确结论是：**未发现已证实的生产实现 bug；短例数值差异来源未说明，原实验门仍失败。** 已存数组的离线分析不是模型质量、Rust Session、长窗、取消/Resume、Android 或完整课程通过。后续真实执行需根代理另行安排单模型窗口，不由本回应授权，也不降低既定资源门。

