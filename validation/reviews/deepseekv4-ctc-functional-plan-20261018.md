# DeepSeek V4：TXT/CTC 真实功能接续计划（只读，≤1 页）

结论：短探针二进制已编译未运行；唯一阻断是 `prepare_rust_probe.py::exported()` 的 parity 状态门拒绝为 run06 生成配置。最小接续＝仅放宽该门到「export 子进程 exit0＋模型/输入哈希」，不动数值门、不回改原失败；运行一次短探针＋compare oracle 即独立取得 Rust 真实 Session／原文词序／单调范围的证据。课程落盘、阅读稿降级、取消重开复用既有 App 层回归，不重测。

## 1. 探针下一次真实执行的准确命令与参数（从目录/源码实际读出）

- 二进制 `target/ctc-session-probe-artifacts-01/debug/linewise-ctc-session-probe.exe`，SHA `fc8bee3d5fcf7175f7fb2e238b395659af64664c57b0e38dccddadf3398292ed`；由 `rust-session-probe/src/main.rs` 编译（`.d` 依赖文件确认），Cargo package `linewise-ctc-session-probe`，`features=["ctc-onnx"]`，依赖 `linewise-media`（`../../../crates/linewise-media`）。**未运行**：全仓无 `rust-probe-config.json`／`rust-oracle.json`／`rust-alignment.raw.json`。
- 命令（模型 lane 授权、空闲内存 ≥3.5 GiB、与重型构建错峰）：
  `linewise-ctc-session-probe.exe --execute <config.json>`
  `main()` 要求恰好 `--execute <config>` 两参数；`config.output` 必须是尚不存在的绝对目录（probe 自行 `create_dir`）。
- config（8 字段，`deny_unknown_fields`；值已从 `export-result.json`＋实测 DLL 读出）：
  - `runtime_library` = `...\runs\v2-20261018-06\isolated-wheel-content\onnxruntime\capi\onnxruntime.dll`，`runtime_sha256` = `013017fa3ce78faf9d7144b35fe5369668eacd39420f228dcdb1aae6195f47d0`（实测＝pinned wheel 成员）
  - `model_path` = `...\runs\v2-20261018-06\wav2vec2-ls960-fp32-opset17.onnx`，`model_sha256` = `fae649a33277035258f469f06852353d2c2b9499c1e06b5c086e07eb5cc19573`
  - `pcm_path` = `target\media-proof\hello.fixture.wav`（22.05kHz 16bit mono，149135 帧＝6763ms），`pcm_sha256` = `19aa120b27a7a9e99f404827913f70b65402a6fab3830c39fdd01ddc838200b0`
  - `sentences` = 3 句（` Hello.`／` This is a local audio test.`／` We keep every word on the same timeline.`），`expected_words` = 15
  - `output` = run06 下新绝对目录
- 预期输出字段（probe `main` 写）：`result.json`（status、pid、runtime/model/pcm_sha256、normalized_frames、normalized_waveform_sha256、decoder_identity、resampler_recipe、open_elapsed_ms、runtime_recipe_identity、alignment_elapsed_ms、raw_sha256、raw_bytes、session_consumed_before_raw_return、sentence_count=3、word_count=15、shared_parser_accepted_original_text_and_confidence、model_input_sha256_after）、`inspected-model.json`、`rust-waveform16k.f32le`、`rust-alignment.raw.json`（`AlignmentResponse.subtitle.cues[].words[]{text,start_ms,end_ms,confidence}`）、`raw-returned.json`；`compare` 模式再写 `rust-oracle.json`。
- raw logits vs log-softmax：探针**两者都不落盘**。`OnnxCtcRuntime::infer` 取未归一化 logits 后立即 `logits_to_log_probabilities`（log-softmax，拒非有限值）再进 CTC 解码；`align_segments_raw` 只返回解码字幕 JSON（词＋时间戳＋置信度后验）。raw logits（`unnormalized_float32_logits`，337×29）只存在于 Python parity 的 `pytorch-logits.npy`／`ort-logits.npy`，是 atol=1e-4/rtol=1e-3 门的作用对象，与 Rust 探针无关。
- 音频预处理 vs 推理运行时：预处理 = `Pcm16kReader`（`ctc_pcm.rs`，`RESAMPLER_RECIPE_ID=ctc-pcm16-mono16k-sinc-hann-width6-rolloff099-f64kernel-f32-v1`）读 22.05kHz PCM16 → mono16k f32，无 mean/variance 归一化，产出 `rust-waveform16k.f32le`；推理 = `OnnxCtcRuntime::open`（inspect_model＋`ort::init_from(...).commit()`＋`Session::builder().with_intra_threads(2).with_inter_threads(1)`，默认图优化 ALL）＋`align_segments_raw`（20s core＋1s context 窗；短路径单段/长路径两遍）。

## 2. TXT 功能最小证据集（已有 vs 缺失）

| 证据项 | 已有 | 缺失（探针可补） |
|---|---|---|
| 真实 Session 加载 | 无（仅 Python onnxruntime 1.22 子进程跑过） | Rust ORT `Session`：`open_elapsed_ms`/`runtime_recipe_identity` 证明 |
| 原文/词序 | Python f64 路径 `f64_original_word_order_equal=true`、15 词；App/SQLite 原文逐字保留（natural-text-fallback） | Rust Session 路径：`shared_parser_accepted_original_text_and_confidence`＋compare 逐词序断言 |
| 有效且单调词/句范围 | Python `boundary_delta_ms=0` | Rust：compare oracle `previous_end≤start<end≤duration_ms`＋parse 句不重叠 |
| 课程落盘 | App `process_text`→共享课程 JSON/SQLite（android-public-native-20261017-03 queued→Resume→Completed、natural-text-fallback） | 经 Rust ORT 的课程落盘（App 层接线另验，非探针范围） |
| 阅读稿降级 | natural-text-fallback-20261018-01（六段全文降级、时间戳 null）、Android 无音频 TXT、android-public-native-20261017-04 部分词降级 | 无（App 层，与数值门无关） |
| 取消/重开 | App 层 queued 取消、Resume CAS、关闭重开（Android 03、windows 4h 恢复） | Rust in-flight `CtcCancellation`（探针只 `new` 不 `cancel`）、Rust ORT 关闭重开（Session 返回即被消费） |

复用：短探针单次运行覆盖前三项 Rust 缺口并产出 `rust-oracle.json`；后三项复用既有 App 回归。长素材探针（`rust-long-session-probe`）依赖短探针先通过（其 prepare.py 校验 short result/oracle），仅在需两遍长路径证据时再接续，非本轮最小集。

## 3. 最小接续建议（工具因原数值失败拒绝后续诊断）

- 阻断确认：run06 `result.json` status=`failed`（ORT 子进程 exit1，raw-logit 门），而 `prepare_rust_probe.py::exported()`（L39–43）要求 `status=='passed_windows_cpu_export_parity_only'` 且全部 children exit0 → `prepare`/`compare` 均拒绝。但 export 子进程实际 exit0、`export-result.json`=`exported_self_contained`，模型/checkpoint/PCM/files/runtime DLL 哈希全部与期望一致。
- 最小修改（Codex 统一实施；不动生产代码/阈值/原失败）：`prepare_rust_probe.py` 的 `exported(folder)` 增加 `require_parity=True`；`require_parity=False` 时仅要求 phase=='export' 子进程 exit0 且 `exported_self_contained`，其余 SHA/身份校验保留；`prepare` 与 `compare` 传 False。**不改** `export_parity_v2_4.py`、atol/rtol/边界门、v2-20261018-06／ort-disable-all 任何文件，不把诊断升级为模型通过。
- 单独取得真实功能证据：探针通过/失败只由词/句事实判定——原文逐字（3 句）、词数 15、词序一致、词/句范围单调且 ∈[0,duration_ms]、每词 confidence∈[0.5,1.0]、parse 状态 `Aligned`。这是词/句偏差口径，不含任何 raw-logit 阈值，不自定新过线阈值。独立输出目录；`compare` 的 resampler 差异仅报告 max/rms（`bit_exact_claimed=false`，不是门）。
