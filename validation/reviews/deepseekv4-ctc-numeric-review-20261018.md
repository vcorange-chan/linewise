# DeepSeek V4：CTC 数值差异与验收依据独立评审

评审对象：`validation/ctc-runtime-export-diagnostics-20261018-01.json`、`validation/android-ctc-onnx-numeric-diagnostic-20261018-01.json`、三份已存 logit 数组、`crates/linewise-media/src/ctc_onnx.rs`、`ctc_alignment.py`、`export_parity_v2_4.py`、`ort_disable_all_diagnostic_06.py`、`analyze_saved_logits_06_02.py` 及 `Productmanager/docs` 现行规则。只读代码、已存小数组与证据，未启动任何模型/SDK/GUI/服务，未 import Torch/ORT。

## 结论

1. **未发现可证实的生产 bug。** PyTorch 与 ONNX 的 raw-logit 差异可定位为 FP32 跨后端累积，且集中在非决策标签：337 帧 argmax 全同，最小 top2 margin 0.02396 远大于最大 logit 误差 0.00364；84/92 个超限元素里 rank=0（会翻转 argmax）为 0 个，rank=1（次大标签）仅 2/1 个，其余 82/91 个是 rank≥2 的背景标签（新离线分析 `deepseekv4-ctc-rank-analysis-20261018.json`）。关闭图优化不消除差异（92 vs 84），排除图优化器缺陷。
2. **现有检查门 `atol=1e-4/rtol=1e-3` 是导出工具的自我实验预设，不是冻结产品/算法契约。** 产品契约（06 §3.6）只写「同音频×同模型，词级时间戳 ±40ms、文本逐字相等」，工具却要求词边界 0ms（更严）且另设 raw-logit 数值门——产品文档里不存在任何 raw-logit 数值门。生产 `ctc_onnx.rs` 不做 raw-logit 对照（只用哈希身份），故「失败」仅发生在验证工具内，不阻塞生产。
3. **根因未定位到单个算子**（未做逐层隔离，且本轮禁止推理）；但转换/归一化/数据类型/输入版本四项已逐一排除（见「问题 3」）。差异量级与分布模式强支持「FP32 非结合性累积」，非具体算子实现错误。

## 实际检查

- **既有统计复核**：复用 84/92 超限、maxabs、337 帧 argmax、15 词边界等结论时，用同一三份数组独立复算（`failing_elements=84/92`、`argmax_changed=0`、词边界 delta 0ms）全部一致，**未发现既有统计或推理错误**，未重复既有概率/置信统计。
- **输入一致性**：`ort_child` 加载 export 保存的 `waveform16k.npy` 并校验 `export-result.json` 内各文件摘要，与 PyTorch 参考严格同字节；无重采样/归一化/类型分叉。
- **归一化**：本地 torchaudio 2.7.0 源码 `models/wav2vec2/model.py` 的 `Wav2Vec2Model.forward` 无输入归一化步骤（直接 `feature_extractor(waveforms)` → conv），`components.py` 的 `FeatureExtractor.forward` 也只做 conv，无波形归一化。Rust `ctc_onnx.rs` 的 `logits_to_log_probabilities` 注释明确「不做波形 mean/variance 归一化」。两端一致——**无缺归一化 bug**，且归一化不在此模型内部。
- **数据类型/导出**：waveform 与 logits 均 float32；opset17、`dynamo=False`、`external_data=False`、`do_constant_folding=True`、`training=EVAL`；ORT 端 `CPUExecutionProvider`、`intra_op_num_threads=2` 与 PyTorch `torch.set_num_threads(2)` 对齐。
- **转换/标签映射**：`keep=[0]+range(4,32)`（29 标签 = blank + `|` + 26 字母 + `'`）为 torchaudio 官方 fairseq→torchaudio 的既定转换，export 内 `labels[1:] == set("|ABCDEFGHIJKLMNOPQRSTUVWXYZ'")` 断言通过；输出为 `aux` 线性层的未归一化 logits，recipe 标 `unnormalized_float32_logits`，一致。
- **离线 rank 分析（新）**：`validation/reviews/deepseekv4-ctc-rank-analysis.py` 以 Python312 + NumPy 1.26.4 只读三份 39220B 数组，输出 `deepseekv4-ctc-rank-analysis-20261018.json`（SHA `c14700ec…7b679e`）。结果：

| 运行 | 超限元素 | rank0(翻转argmax) | rank1(次大) | rank≥2 | argmax变化 | min top2 margin | max raw误差 |
|---|---|---|---|---|---|---|---|
| default_all | 84 | 0 | 2 | 82 | 0 | 0.02396 | 0.003636 |
| disabled | 92 | 0 | 1 | 91 | 0 | 0.02396 | 0.003074 |

  - default_all 最大误差元素：frame 88 / label 4，`|ref|=1.1688`，rank 4，概率 1.67e-5。
  - disabled 最大误差元素：frame 53 / label 23，`|ref|=6.454`，rank 24，概率 6.5e-10；最大幅值超限元素 frame 290 / label 7，`|ref|=0.577`，rank 5。
  - 即：两个运行的最大绝对误差元素都是低概率的非决策标签，误差的相对幅度（1.17→0.0036 ≈ 0.31%）与深层模型 FP32 累积包络一致。

## 问题 1：是否有可定位的实现错误

**无。** 依据：argmax 全同、rank0 翻转 0、min top2 margin(0.024) 是 max 误差(0.0036) 的约 6.6 倍；超限元素 83/84（default）与 92/92（disabled）的 `|ref|<1`，其中 44/43 个 `|ref|<0.1`，正是「相对误差门随参考幅值收缩、而绝对 FP32 误差近似常数」的典型特征——门测的是背景标签的绝对精度，而非决策正确性。关闭图优化后误差谱仅平移（84→92、max 0.003636→0.003074），说明不是图融合/常量折叠造成的单一算子异常。根因不能断言为「某算子 bug」；准确表述是「FP32 跨后端非结合性累积，未隔离到层」。

## 问题 2：现有检查门与产品要求之间的依据

- 工具门（`export_parity_v2_4.py` 内字面常量）：`LOGIT_ATOL=1e-4`、`LOGIT_RTOL=1e-3`、`MAX_BOUNDARY_DELTA_MS=0`、`MAX_CONFIDENCE_DELTA=1e-4`。这四项只出现在该工具，仓库与产品文档均无出处（全文 grep 无命中）。属**本轮导出实验的自我预设**，不是冻结契约。
- 产品契约（`06-技术架构.md` §3.6）：「AsrProvider……跨实现容差 golden 套件（同音频×同模型，词级时间戳 ±40ms、文本逐字相等）」。这是产品对跨实现差异的唯一定量口径；工具要求词边界 0ms，比产品 ±40ms 更严。
- 生产路径：`ctc_onnx.rs` 用 `alignment_identity`（哈希身份）区分新旧 recipe，`logits_to_log_probabilities` 只拒绝非有限值并做 log-softmax，**无任何对 Python 参考的数值对照**。因此「failed_parity」是验证工具状态，不改变生产代码的任何行为或门。
- 结论：把 raw-logit `allclose` 当作通过/失败门，是把「导出结构正确性验证」与「FP32 位级一致」混为一谈。FP32 跨框架不可能稳定满足该门（95M 参数、12 层 transformer），而它也没有产品依据。**若改口径，见「后续动作 1」；本轮不改任何阈值，原失败保留。**

## 问题 3：可证实的转换/算子/归一化/类型/输入版本问题

| 项 | 判定 | 依据 |
|---|---|---|
| 输入版本/字节 | 无问题 | 两端同读 `waveform16k.npy`，导出前校验摘要 |
| 数据类型 | 无问题 | 全链 float32；ORT 输入输出 shape `[1,N,29]` 校验通过 |
| 归一化 | 无问题 | torchaudio 模型内部无输入归一化，Rust 亦不归一化，一致 |
| 标签/aux 映射 | 无问题 | `[0]+range(4,32)` 官方转换，vocab 断言通过 |
| opset/外部权重 | 无问题 | opset17、拒外部 initializer，`onnx.checker` 通过 |
| 图优化 | 非根因 | 关闭后差异仍存（92 vs 84） |
| 具体算子定位 | **未定位** | 需逐层中间张量导出，本轮禁止推理 |

**未确认项（不得当作已证事实）**：fairseq 原始 checkpoint 的输入 `normalize` 标志未验证（需加载权重，本轮禁止）。torchaudio 端口加载该 checkpoint 时若 fairseq 原始 forward 含输入归一化，则 torchaudio 复现与 fairseq 原始推理存在系统性差异——但这只影响「模型本身是否忠实复现 fairseq」，**不影响** PyTorch↔ONNX 对照（两者同用 torchaudio 架构、同输入）。此项记为待验，不据以认定 bug。

## 最小后续动作（≤2，按收益排序；留给 Codex 在 SDK 结束且空闲内存 ≥4GiB 后串行执行；本轮不自行执行/调参/放宽）

### 动作 1（无推理，已保存结果，收益最高）：按产品契约重定验收口径并提请用户批准

- 内容：把「raw-logit `allclose` 通过」与「导出结构正确」分离。已存数组已经满足产品级口径——边界 delta 0ms（< 产品 ±40ms）、文本逐字相等、confidence delta 2.2e-5、argmax 翻转 0、min top2 margin 0.024。据此起草重定口径（例如：无非有限值 + argmax 全同 + 词边界 ≤ ±40ms + confidence delta 容差 + max-logit 误差松驰上界 0.05 作导出畸形探测），**提请用户/产品裁定**后才生效。
- 能捕获：所有实质导出错误——权重缺失/错位、dtype 错、量化、opset 不兼容、层丢失、缺归一化——都会产生 ≫0.05 的 logit 误差或非有限值或 argmax 翻转，仍会被拦截。
- 可能漏掉：本 6.76s TTS 夹具上 margin 足够大，无法保证更长/自然语音里不存在近并列帧（margin < 误差）导致 argmax 翻转。故该口径变更**只能以本夹具 + 产品 ±40ms 为依据**，不据以宣称自然语音/长窗质量。
- 保留原失败：`v2-20261018-06` 与 `ort-disable-all-…-01` 及其 result 不重写、不重标。

### 动作 2（真推理，单一变化量）：Rust ort-rc10 默认 ALL 在固定夹具的首跑 parity

- 唯一变化量：推理运行时——Python `onnxruntime 1.22.0` → Rust `ort 2.0.0-rc.10`（默认图优化 ALL/Level3，`intra_threads=2` 对齐；实际打包的 ONNX Runtime 版本在运行时记录）。其余（模型、输入、窗口、解码阈值）全部固定。
- 固定输入：已存 `waveform16k.npy`（108,160 样本/6.76s）+ 已存 `wav2vec2-ls960-fp32-opset17.onnx`（SHA `fae649a3…cc19573`）；参考 = 已存 `pytorch-logits.npy` / `pytorch-f64-ctc-evidence.json`。
- 可区分假设：H0＝Rust rc10 默认 ALL 输出与 PyTorch 参考在解码层等价（argmax 全同、词边界 delta 0ms、confidence delta < 1e-4）；H1＝rc10 与 onnxruntime 1.22.0 存在可观察差异或 argmax 翻转。
- 最小实现：复用现有 `OnnxCtcRuntime::open + infer`，对 6.76s 波形跑一次 `infer`，落盘 logits 与 `logits_to_log_probabilities`，再用与 `analyze_saved_logits_06_02.py` 相同的纯 NumPy 步骤对照 argmax/边界/confidence。不写新数值门，不改优化等级。
- 原件保存：新 run-id/新输出目录；先写 `started.json` 固化输入 SHA；不改 `v2-20261018-06` 与 `ort-disable-all-…-01` 任何文件。
- 停止条件：一次 `infer` 完成且对照计算完成即停；不调阈值、不关闭优化、不重复变体实验。

> 刻意不做「逐层中间张量定位」作为第二动作：即使定位到「conv/layernorm 或 attention 引入」，结论仍是「FP32 累积、非 bug」，不改变任何决策；其收益低于用真实生产运行时跑一次固定夹具。

## 交付物

- 评审报告：`validation/reviews/deepseekv4-ctc-numeric-review-20261018.md`（本文件）
- 离线分析脚本：`validation/reviews/deepseekv4-ctc-rank-analysis.py`
- 离线分析输出：`validation/reviews/deepseekv4-ctc-rank-analysis-20261018.json`（3684B，SHA `c14700ec88f5c52547aa2900fd1e778aa36de509089f6a8f2f1838f1bd7b679e`）
