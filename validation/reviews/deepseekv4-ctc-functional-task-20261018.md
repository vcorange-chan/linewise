# DeepSeek：TXT/CTC 真实功能验收接续

目的：让下一次真实模型窗口直接验证 TXT 对齐功能，缩短接续时间。此任务不是重复浮点数值差异归因，也不执行新模型实验。

## 已有事实

- 原数值失败及两次配置诊断保留：`validation/ctc-runtime-export-diagnostics-20261018-01.json`、`validation/android-ctc-onnx-numeric-diagnostic-20261018-01.json`。
- 你此前的 `deepseekv4-ctc-numeric-review-20261018.md` 已被读取；同短例解码稳定不能代替真实 Rust Session/Android 对齐，也不能证明数值差异根因。
- Rust 短例探针已编译但尚未运行；准备目录为 `target/android-ctc-runtime-preparation-20261018-01`，探针产物为 `target/ctc-session-probe-artifacts-01/debug/linewise-ctc-session-probe.exe`。以目录内现有文件核对实际参数及引用，勿凭历史命令猜测。
- 用户最新批准模型启动空闲内存底线 **3.5 GiB**；单模型运行，与重型构建错峰。400 MB 是优化目标。播放 `functional_v3` 不再设毫秒门；不要把播放口径误套到模型数值或识别准确度。

## 本次交付

输出一页以内 `validation/reviews/deepseekv4-ctc-functional-plan-20261018.md`：

1. 指出现有探针下一次真实执行的准确命令、音频/文本/模型来源与预期输出字段，区分 raw logits 和 log-softmax、音频预处理与推理运行时。
2. 列出能证明 TXT 功能的最小证据：真实 Session 加载、原文/词序、有效且单调的词/句范围、课程落盘、阅读稿降级、取消/重开。标清哪些已有、哪些缺失，复用已有回归而不重测全部。
3. 如现有工具因原数值失败而拒绝后续诊断，给出最小接续建议：保持原失败，不改阈值，不把诊断升级成模型通过；说明怎样单独取得真实功能证据。只报告词/句偏差，不自定新过线阈值。

不要修改生产代码、旧 as-run 工具、模型或验证阈值；不要下载/载入模型、运行 SDK/推理、操作平板、提交 Git。不要另建 Python 脚本或验收框架。确有阻塞代码时，在报告中指出最小修改位置，由 Codex 统一实施与运行。
