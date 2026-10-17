# 逐句 · OMP

产品与架构位于 `Productmanager/docs`；当前进度、已确认边界和下一步见 [DEVELOPMENT.md](DEVELOPMENT.md)。

Windows/Android Flutter 六页已连接共享 Rust app、SQLite、实际学习记录与持久任务队列。Windows 已有真实本机 ASR 短素材证据；最新 Android 真机流程、完整学习闭环与发行包仍按 [PROGRESS.md](PROGRESS.md) 分项验收，不能由接线或模块回归推断全部完成。客户端结构与平台验证入口见 [客户端说明](apps/linewise_app/README.md)。

## 极客版首次配置

极客版由用户配置服务和本机工具，无账号。应用启动不下载模型、不加载推理模型、不发外部探测请求。

- 先在“设置”添加实际服务的完整请求地址、模型和凭据，再为“整理句子 / 文稿整理 / 独立核对 / 翻译”选择服务。地址包含实际请求路径；独立核对使用与文稿整理不同的模型。凭据由系统安全存储保存。
- Windows 本地识别需要已安装的独立 FFmpeg、FFprobe、Python Whisper 和 `.pt` 模型。在设置中分别选择程序与模型目录/名称；Whisper 程序对应的 Python 应在该程序目录或上一级，供现有执行器定位。模型必须已经在本地，处理时不隐式下载。
- Android 使用 APK 内的识别执行库；在“Android Whisper 模型文件”旁的文件夹按钮选择兼容的 whisper.cpp `.bin` 模型，再保存设置。现有入口将文件流式复制到 App 私有目录，不依赖原选择授权长期有效。Android `.bin` 与 Windows `.pt` 不是同一种文件格式；最新真机导入/保存/重启验收仍见进度记录。
- 按 ADR-CODEX-06，本轮先完成本地模型导入、必要校验、私有保存与重启可用；完整 OTA 自动下载/断点续传/更新回滚留到后续。未配置的能力会给出错误原因，不能假定存在云端回退。

导入文件后在“进度”查看真实工序，完成后打开结果。取消受理后，如底层仍在退出，页面保持停止中；恢复沿原请求编号和已保存原件继续。字幕导入支持 SRT/VTT/ASS/LRC/TXT；TXT 无可靠对齐证据时保留阅读稿，不猜时间轴。已有 VTT 任务保留原处理版本，解析升级不自动重发旧未知请求。

```powershell
cargo test --workspace
cargo test -p linewise-headless --test rpc
cargo test -p linewise-app --test recovery_process
cargo run -p linewise-headless -- --db <database.sqlite> --script <operations.jsonl> --replay <responses.json>
```

headless 使用 JSON-RPC 2.0，每行一个请求，支持 `process_subtitle`、`get_material`、`events_since`；请求 DTO 在 `linewise-app/src/contract.rs`，可运行示例与独立预期在 `linewise-headless/tests/rpc.rs`。`--replay` 明确为离线夹具；未配置真实 provider 时，实际处理操作才报告缺配置，启动不联网预检。

本地入口均经 `linewise-bootstrap::assemble`。默认 feature 不编 SQLite/媒体/模型，`factory-sqlite` 工厂只在需要时启用。SQLite 首迁移不可修改，后续仅追加迁移。
