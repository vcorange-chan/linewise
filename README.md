# Linewise

Linewise 是产品名称，OMP 为历史工程代号。项目仓库：[vcorange-chan/linewise](https://github.com/vcorange-chan/linewise)。

产品与架构位于 `Productmanager/docs`；当前进度、已确认边界和下一步见 [DEVELOPMENT.md](DEVELOPMENT.md)。

当前两端均已保留资料更新到 78c4d861。Windows 日志查看/导出、正常关闭重开通过；Android 冷启动、旧课程和日志查看通过，SAF 日志导出与返回流程本轮未签收。当前以用户配置的第三方云识别制课为主，共用 Rust app、SQLite、学习记录与持久任务队列。完整流程仍按 [PROGRESS.md](PROGRESS.md) 分项验收，不能由接线或模块回归推断全部完成。客户端结构与平台验证入口见 [客户端说明](apps/linewise_app/README.md)。

## 极客版首次配置

极客版由客户端直接连接用户配置的第三方服务，无账号、无需 OMP 服务端。应用启动不下载模型、不加载推理模型、不发外部探测请求。

- 在“设置”添加文字服务地址、模型和凭据，为“整理句子 / 文稿整理 / 独立核对 / 翻译”选择服务；独立核对使用不同的实际模型。文件制课识别和听写答题语音输入分别配置，凭据由系统安全存储保存。
- 点击“保存服务与模型设置”后，先保存配置，再逐项显示服务检查结果；检查失败仍保留配置，并显示错误原因。启动、打开设置和功能页不会重复发起可用性预检。
- Windows 安装器发现可用 FFmpeg、FFprobe 就复用，否则从安装包准备缺少的工具，无需进入 App 后手填路径。Android 使用系统媒体解码，不需要查找这两个程序。
- 当前云制课不要求安装 Python、PyTorch 或本机模型。安装、配置及首次制课步骤见 [极客版使用说明](GEEK_QUICKSTART.md)。

本机 whisper.cpp、Rust CTC／ONNX 和原生 TXT 对齐属于下一版独立整合工作，尚未安装为当前客户端；独立树使用 schema20，不能据源码合并外推模型、整包或设备验收通过。历史 Windows Python Whisper／`.pt`、Android 本机识别及模型导入证据继续保留在进度与验证记录中，不作为当前云用户的安装前提，也不等于新原生路线已经通过。接续边界见 [开发记录](DEVELOPMENT.md)。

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

[Linewise 极客测试版 78c4d861 预发布](https://github.com/vcorange-chan/linewise/releases/tag/geek-preview-20261021-78c4d861)已发布，附 Windows 安装器、便携包、Android APK 和 SHA-256 校验清单。仓库当前为私有，需有仓库访问权限才能下载。[发布说明](validation/releases/linewise-geek-78c4d861-prerelease.md)保留已验证范围和已知问题；本批发布后继续暂停开发，接续状态见 DEVELOPMENT.md。
