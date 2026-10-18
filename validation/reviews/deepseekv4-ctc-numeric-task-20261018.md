# DeepSeek V4：CTC数值差异与验收依据的独立评审

项目根目录：`C:/Users/1/Documents/OMP/zhuju-step`。先读AGENTS.md、DEVELOPMENT.md、PROGRESS.md及相关设计，核对现行规则。Codex当前独占SDK进行35a固定源Windows构建；本任务只读代码、已有小数组和证据，不启动新的模型实验。

需要回答：当前PyTorch与ONNX的数值差异是否有可定位的实现错误；现有检查门与产品要求之间的依据是什么；下一步怎样用最少实验取得有效结论。交付可核对的判断及最小下一步，不凭“浮点误差正常”或“词边界相同”直接宣告通过。

已完成且不可回改的事实：

- 模型是同一个固定wav2vec2 LS960 checkpoint，CPU推理、自包含FP32/opset17导出；不是量化或换模型实验。只有一段约6.76秒TTS、3句15词，不是自然整课。
- 05真实加载模型后，导出工具把ModelProto传给GraphProto遍历而失败。06仅修正`graph.graph`，export子进程实际exit0，ORT子进程实际exit1；两个模型严格串行，原件与失败记录保留。
- 默认ORT_ENABLE_ALL下9773个logit元素中84个超过既定`atol=1e-4, rtol=1e-3`，maxabs约0.003636；关闭图优化的一次独立对照仍失败，92个超限、maxabs约0.003074。
- 两次ORT相对PyTorch的337帧argmax、同一f64解码的词序及词边界均相同，词置信度最大差约2.20e-5/2.81e-5。概率差已另报诊断，不构成新的通过门。
- Rust生产适配当前使用pinned ort rc10默认ALL，尚未执行真实Rust Session或Android JNI模型链。关闭优化不等于生产修复。

1. 先读正式证据 `validation/ctc-runtime-export-diagnostics-20261018-01.json` 与 `validation/android-ctc-onnx-numeric-diagnostic-20261018-01.json`。复用已有84/92元素及概率分析，不重复同一统计；若发现统计或推理错误，指出具体反例。
2. 对照 `crates/linewise-media/src/ctc_onnx.rs`、`ctc_alignment.py`及既有导出工具，查明哪些条件来自冻结产品/算法契约，哪些只是本轮实验预设。用户放宽播放毫秒指标的决定不能自动套用到模型正确性。若建议改变检验口径，须说明能捕获哪些实质错误、可能漏掉什么，并保留原失败。
3. 查找可证实的转换/算子/归一化/数据类型/输入版本问题。仅在有证据时认定生产bug；否则明确根因未知。必要时引用该固定版本的本地上游源码或官方文档，区分事实、推断和建议。不要仅凭一段稳定TTS推断自然语音或长窗质量。
4. 给出最多两个后续动作，按收益排序。优先利用已保存结果；如必须真实推理，描述唯一变化量、固定输入、可区分的假设、原件保存方式与停止条件，留给Codex在SDK结束和实际空闲内存>=4GiB后串行执行。不要自行执行、调参或放宽阈值。

小型输入：`target/android-ctc-runtime-preparation-20261018-01/runs/v2-20261018-06/` 的`pytorch-logits.npy`、`ort-logits.npy`及CTC证据；`ort-disable-all-v2-20261018-06-01/` 的`ort-logits.npy`、`ort-diagnostic-result.json`；同prep的`saved-logits-analysis-v2-20261018-06-02.json`及真实exit收条。三个logit数组各约39KB。原ONNX与checkpoint只按收条核身份，本轮不把整个权重加载进内存。

工具源码：同prep的`export_parity_v2_4.py`、`ort_disable_all_diagnostic_06.py`、`analyze_saved_logits_06_02.py`。允许复用已经使用的Python312/NumPy1.26.4做小数组只读计算，记录实际版本；不安装或升级依赖，不import Torch/ORT，不下载、不启动模型/SDK/GUI/设备/服务，不读凭据，不改生产设置或任何旧证据。

交付 `validation/reviews/deepseekv4-ctc-numeric-review-20261018.md`；可另新增报告明确引用的小型离线分析文件。列出实际检查、未确认项及建议的最小执行步骤，由Codex核对后及时定向Git提交。没有发现可证实的生产bug也是有效结论。
