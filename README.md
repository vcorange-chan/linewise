# 逐句 · OMP

产品与架构位于 `Productmanager/docs`；当前进度、已确认边界和下一步见 [DEVELOPMENT.md](DEVELOPMENT.md)。

Windows/Android 极客测试版已交付，当前以第三方云识别制课为主，共用 Rust app、SQLite、学习记录与持久任务队列。完整流程仍按 [PROGRESS.md](PROGRESS.md) 分项验收，不能由接线或模块回归推断全部完成。客户端结构与平台验证入口见 [客户端说明](apps/linewise_app/README.md)。

本目录为 schema20 原生能力独立整合树，尚未安装为客户端；已发布测试版与用户资料保留。本机 Whisper／CTC 属下一版独立验收，源码同步不代表自然模型、整包或设备验收通过，见 [整合记录](validation/tasks/native-integration-20261020.md)。

## 极客版首次配置

极客版由用户配置第三方服务，无账号。应用启动不下载模型、不加载推理模型、不发外部探测请求。

- 在“设置”添加文字服务地址、模型和凭据，再为“整理句子 / 文稿整理 / 独立核对 / 翻译”选择服务；独立核对使用不同的实际模型。文件识别与听写答题语音输入分别选择服务，凭据由系统安全存储保存。
- 保存设置后逐项显示服务检查结果；检查失败仍保存，功能页直接使用生效配置，不重复预检。
- Windows 安装器发现可用 FFmpeg、FFprobe 就复用，否则准备缺少的工具；Android 使用系统解码。云制课无需安装 Python、PyTorch 或本机模型。具体操作见 [极客版使用说明](GEEK_QUICKSTART.md)。
- 下一版本机路线为 whisper.cpp GGML `.bin`、Rust CTC／ONNX Runtime 与可选 Silero ONNX。模型需显式导入，不自动下载；当前自然素材证据仍有缺口，不作为本轮云制课前提。

新原生 TXT 对齐使用 headless `process_native_text_file`，或共用 `workspace_command → queue_submit.native_text_file`；Flutter 新对齐任务使用同一队列命令。旧 `process_text_file`／FFI `processText` 保留原身份、历史结果重放与阅读稿导入，`config=null` 合法；旧 Python 对齐配置不再启动 Python，也不偷偷改用新模型。协议及示例见 [headless说明](crates/linewise-headless/README.md)。

导入文件后在“进度”查看真实工序，完成后打开结果。取消受理后，如底层仍在退出，页面保持停止中；恢复沿原请求编号和已保存原件继续。字幕导入支持 SRT/VTT/ASS/LRC/TXT；TXT 无可靠对齐证据时保留阅读稿，不猜时间轴。已有 VTT 任务保留原处理版本，解析升级不自动重发旧未知请求。

```powershell
cargo test --workspace
cargo test -p linewise-headless --test rpc
cargo test -p linewise-app --test recovery_process
cargo run -p linewise-headless -- --db <database.sqlite> --script <operations.jsonl> --replay <responses.json>
```

headless 使用 JSON-RPC 2.0，每行一个请求，支持 `process_subtitle`、`get_material`、`events_since`；请求 DTO 在 `linewise-app/src/contract.rs`，可运行示例与独立预期在 `linewise-headless/tests/rpc.rs`。`--replay` 明确为离线夹具；未配置真实 provider 时，实际处理操作才报告缺配置，启动不联网预检。

本地入口均经 `linewise-bootstrap::assemble`。默认 feature 不编 SQLite/媒体/模型，`factory-sqlite` 工厂只在需要时启用。SQLite 首迁移不可修改，后续仅追加迁移。
