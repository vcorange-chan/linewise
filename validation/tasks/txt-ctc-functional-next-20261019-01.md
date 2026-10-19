# Windows TXT/CTC：下一次功能验收准备（尚未执行）

> 后续裁定覆盖：本机模型/原生强制对齐困难项留下一版，用户运行客户端不依赖Python。以下是历史准备参数，不是当前任务书；本轮不启动旧Python `.pth` 实验。已有阅读稿继续使用；原生Whisper/CTC在独立后续批次收尾，不阻塞云制课和播放。

本轮优先验证**当前产品的成功 TXT 导入链**，不迁移 ONNX、不重复 raw-logit 数值实验。现有三问边界继续适用：业务在 Rust App/共用 bootstrap；桌面、Android、headless 不各写一份规则；平台运行时可不同，不据此增加新的模型兼容或资源门。本文未修改产品裁定。

## 当前可直接复用的生产入口

`linewise-headless process_text_file` → `ProcessingCommand::TextFile` → `bootstrap::alignment::import_text` → 现有 Python `.pth` CTC provider → 原件先保存/共享解析 → `App::process_text_with_completion` → SQLite/课程音轨。

Windows 工厂原本就支持这条路径；无需为本次验收添加 ONNX 工厂。已有集成控制 `crates/linewise-bootstrap/tests/text_alignment.rs::actual_ctc_preserves_txt_in_shared_app_and_sqlite_then_replays_after_restart` 覆盖同一入口的 3 句/15 词、原文保留、真实 raw `aligned`、非阅读稿和重开重放，可作对照，**不要为同一短样本再重复运行一轮模型**。

## 已备文件及绝对参数

准备目录：`C:/Users/1/Documents/OMP/zhuju-step/target/txt-ctc-functional-20261019-01`。

- `preparation.json`：完整绝对 argv、输入/模型/旧探针 SHA、独立数据库路径。状态为 `prepared_not_executed`；实际 headless 对应当前源码的身份仍须确认。
- `initial.rpc.jsonl` 与 `reopen-same-uuid.rpc.jsonl`：同一个预先保存的 UUID v7 `01a14fba-14b8-7220-b09a-8b479c0aee1e`，官方方法 `process_text_file`。
- `input/original.txt`：` Hello. This is a local audio test. We keep every word on the same timeline.`，原样 3 句/15 词。
- `input/hello-copy.wav`：既有 `target/media-proof/hello.fixture.wav` 的自有副本，SHA `19aa120b27a7a9e99f404827913f70b65402a6fab3830c39fdd01ddc838200b0`；22,050 Hz/PCM16/mono/149,135 帧，约 6.763 秒。它是明确的合成短例，不冒充自然课。
- `semantic-replay.json`：仅一条固定切句响应；`semantic-empty.json`：重开时使用的空响应清单。它们仅隔离语义服务，**不是云模型/API 质量验收**。
- 本地执行器 `C:/Users/1/AppData/Local/Programs/Python/Python312/python.exe`；现有原 checkpoint `C:/Users/1/Documents/OMP/zhuju-step/target/alignment-models/wav2vec2_fairseq_base_ls960_asr_ls960.pth`，SHA `488fd4f16de84438ffc945334278c1b9fb9b7159a806c1080b16111a958c945d`。不下载、不换模型、不变更置信规则。

## 获 root 分配窗口后的最窄执行顺序

1. **先核对应二进制，再开模型。** 首选已证明与冻结源码相符的 headless；否则复用主 `target` 单任务离线编译 `cargo build -p linewise-headless --all-features --offline`，实际退出后再进入模型窗口。不要把旧探针/旧 host 当作当前产品版本。
2. 与重型 SDK/其他模型错峰，启动模型前实测空闲物理内存 **≥3.5 GiB**。旧 2.5 GiB 特批不适用于本轮。准备脚本没有启动任何模型，不能据此宣称资源验收通过。
3. 读取 `preparation.json` 的 `first_argv_after_root_authorization` 执行，保存真实进程退出码、stdout/stderr、二进制及输入前后 SHA。只用新建的 `app.sqlite`，不操作正式 AppData/GUI/密钥。
4. 成功后以返回的 `material_id` 调用同一官方入口 `get_material`，以及 `workspace_command` 的 `{"course":{"material_id":"<实际返回ID>"}}`。检查：原文逐字保留；3 句、15 词顺序完整；词/句范围合法单调且在音频时长内；SQLite 原件 `status=aligned`；课程 `reading_only=false`，不是阅读稿降级；自持音轨存在且可读。共享解析沿用现有 `0.5..=1.0` 已知词证据门，不设新的数值门。
5. 正常关闭后，用 `reopen_argv_after_first_success` 在**同一新 DB、同 UUID、同请求配置**重开，并用空语义 fixture。只可移走本次自建 `input` 副本以验证自持输入；不得改原 WAV、checkpoint 或 Python。核对返回结果不变、无新增原件/模型派发、课程仍可查。出现失败保存原件与失败终态，禁止另造 UUID 自动重跑。

成功仅证明这条短例的当前 TXT→真实本地对齐→共享 App/SQLite→重开完整链，不冒充 GUI、自然长课、真实云语义或在途取消验收。阅读稿降级/既有取消恢复继续引用已有独立回归，例如 `validation/natural-text-fallback-20261018-01.json`，不为本次重复全矩阵。

## ONNX 历史证据保持独立

`v2-20261018-06/result.json` 仍为 `failed`：export 子进程实际 0，Python ORT 数值阶段实际 1；模型 SHA `fae649a33277035258f469f06852353d2c2b9499c1e06b5c086e07eb5cc19573` 已只读核对，没有修改原 run/阈值。

旧 Rust probe SHA `fc8bee3d5fcf7175f7fb2e238b395659af64664c57b0e38dccddadf3398292ed` 仍未运行。85 个旧构建输入中当前 22 项不同；旧 owner 还要求 4 GiB、完整 parity 成功和旧输入全等。因此 DeepSeek 原计划的“唯一阻断是 parity 状态门”需补上来源漂移限制。若以后单独研究 Rust ONNX Session，保全旧 exe/结果后复用原缓存重编，再使用新独立输出与 3.5 GiB 既定门；它**不是本次 Windows TXT 完整业务验收的必做项**。

准备阶段实际只做文件核验、短例副本及 JSON 配置生成；没有 Cargo/Flutter/模型/Torch/ORT/真实 API/设备执行。
