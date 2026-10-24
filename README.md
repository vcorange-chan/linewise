# Linewise

2026-10-24：[a7d2c85f极客预发布](https://github.com/vcorange-chan/linewise/releases/tag/geek-preview-20261024-a7d2c85f)已提供Windows安装包／便携ZIP与Android APK。当前用户确认范围六阶段65/65完成，自然TXT句级／粗块人工试听4/4；精确逐词高亮按ADR-CODEX-14留后续，未核定能力仍关闭。配置教学见[使用指南](docs/geek-configuration-guide.md)，实际范围与保留限制见[收口审计](validation/geek-six-phase-completion-audit-20261024-01.json)。

产品与架构位于 `Productmanager/docs`；当前进度、已确认边界和下一步见 [DEVELOPMENT.md](DEVELOPMENT.md)。

Windows/Android 极客测试版 78c4d861 已发布，安装附件统一使用 Linewise 名称；当前以用户配置的第三方云识别制课为主，共用 Rust app、SQLite、学习记录与持久任务队列。下载见 [GitHub Releases](https://github.com/vcorange-chan/linewise/releases)。完整流程仍按 [PROGRESS.md](PROGRESS.md) 分项验收，不能由接线或模块回归推断全部完成。客户端结构与平台验证入口见 [客户端说明](apps/linewise_app/README.md)。

本目录为 schema21 原生能力独立整合树，尚未安装为客户端；已发布测试版与用户资料保留。新入口的缺模型阅读稿及重放已验，自然模型成功、整包与设备验收仍有缺口，见[整合记录](validation/tasks/native-integration-20261020.md)。

## 极客版首次配置

从零安装、检查 Whisper/Ollama、配置服务商与模型，以及云/本机混搭，见 [Linewise 极客版配置教程](docs/geek-configuration-guide.md)。语音与文字服务独立选择；当前正式云版与下一版GPU/文字混搭的状态分别列明。

极客版由客户端直接连接用户配置的第三方服务，无账号、无需 OMP 服务端。应用启动不下载模型、不加载推理模型、不发外部探测请求。

- 在“设置”添加文字服务地址、模型和凭据，为“整理句子 / 文稿整理 / 独立核对 / 翻译”选择服务；独立核对使用不同的实际模型。文件制课识别和听写答题语音输入分别配置，凭据由系统安全存储保存。
- 点击“保存服务与模型设置”后，先保存配置，再逐项显示服务检查结果；检查失败仍保留配置，并显示错误原因。启动、打开设置和功能页不会重复发起可用性预检。
- Windows 安装器发现可用 FFmpeg、FFprobe 就复用，否则从安装包准备缺少的工具，无需进入 App 后手填路径。Android 使用系统媒体解码，不需要查找这两个程序。
- 当前云制课不要求安装 Python、PyTorch 或本机模型。安装、配置及首次制课步骤见 [极客版使用说明](GEEK_QUICKSTART.md)。

本机 whisper.cpp、Rust CTC／ONNX 和原生 TXT 对齐属于下一版独立整合工作，尚未安装为当前客户端；独立树使用 schema20，不能据源码合并外推模型、整包或设备验收通过。历史 Windows Python Whisper／`.pt`、Android 本机识别及模型导入证据继续保留在进度与验证记录中，不作为当前云用户的安装前提，也不等于新原生路线已经通过。接续边界见 [开发记录](DEVELOPMENT.md)。

Windows英文TXT可显式选本地划句、不翻译：headless `process_offline_native_text_file` 或共用 `queue_submit.offline_native_text_file`；原有 `process_native_text_file`／`native_text_file` 继续使用已配置文字服务。GUI新的本地选择同时保存完整报告策略，可在进度卡主动查看候选；共用 `queue_alignment_review` 只读原件、不重推，不代表已试听或采纳。旧 `process_text_file`／FFI `processText` 保留原身份、历史结果重放与阅读稿导入，`config=null` 合法；旧 Python 配置不再启动推理。协议及示例见 [headless说明](crates/linewise-headless/README.md)。

导入文件后在“进度”查看真实工序，完成后打开结果。取消受理后，如底层仍在退出，页面保持停止中；恢复沿原请求编号和已保存原件继续。字幕导入支持 SRT/VTT/ASS/LRC/TXT；TXT 无可靠对齐证据时保留阅读稿，不猜时间轴。已有 VTT 任务保留原处理版本，解析升级不自动重发旧未知请求。

```powershell
cargo test --workspace
cargo test -p linewise-headless --test rpc
cargo test -p linewise-app --test recovery_process
cargo run -p linewise-headless -- --db <database.sqlite> --script <operations.jsonl> --replay <responses.json>
```

headless 使用 JSON-RPC 2.0，每行一个请求，支持 `process_subtitle`、`get_material`、`events_since`；请求 DTO 在 `linewise-app/src/contract.rs`，可运行示例与独立预期在 `linewise-headless/tests/rpc.rs`。`--replay` 明确为离线夹具；未配置真实 provider 时，实际处理操作才报告缺配置，启动不联网预检。

本地入口均经 `linewise-bootstrap::assemble`。默认 feature 不编 SQLite/媒体/模型，`factory-sqlite` 工厂只在需要时启用。SQLite 首迁移不可修改，后续仅追加迁移。

## 许可

Linewise 自有源码沿用 Cargo.toml 已声明的双许可：[Apache-2.0](LICENSE-APACHE) 或 [MIT](LICENSE-MIT)，任选其一。第三方代码、媒体运行库及模型继续适用各自许可；原始声明和已知来源边界见[媒体声明](crates/linewise-media/notices/omp-media/NOTICE.md)及[Android 运行库许可](crates/linewise-media/android/licenses)。
