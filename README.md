# 逐句 · OMP

产品与架构位于 `Productmanager/docs`；当前进度、已确认边界和下一步见 [DEVELOPMENT.md](DEVELOPMENT.md)。

当前可运行的是离线字幕处理链：解析 → 保留重叠正文 → 分组响应回放 → 无损切句与二切 → SQLite → 查询。Flutter 六页仍是演示壳，真实 ASR/LLM、媒体播放与完整制课尚未接通。

```powershell
cargo test --workspace
cargo test -p linewise-headless --test rpc
cargo test -p linewise-app --test recovery_process
cargo run -p linewise-headless -- --db <database.sqlite> --script <operations.jsonl> --replay <responses.json>
```

headless 使用 JSON-RPC 2.0，每行一个请求，支持 `process_subtitle`、`get_material`、`events_since`；请求 DTO 在 `linewise-app/src/contract.rs`，可运行示例与独立预期在 `linewise-headless/tests/rpc.rs`。`--replay` 明确为离线夹具；未配置真实 provider 时，实际处理操作才报告缺配置，启动不联网预检。

本地入口均经 `linewise-bootstrap::assemble`。默认 feature 不编 SQLite/媒体/模型，`factory-sqlite` 工厂只在需要时启用。SQLite 首迁移不可修改，后续仅追加迁移。
