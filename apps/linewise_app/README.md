# linewise_app · 极客壳骨架（v0）

Flutter 壳工程。壳零业务（06 §4.1）：只渲染与转发——判分、工序状态机、
文本润色等业务规则一律在 Rust 核心；本包页面为静态骨架 + 演示 mock 数据。

## 结构

- `lib/src/shell/` — 左轨六页导航（导入/进度/审查/学习/复习/设置），
  栈深 ≤ 2（跨页跳转至多一层，Android 返回键 / Esc 同效一次回上级）、
  命令面板（Ctrl+K / ⌘K，纯导航）、深色高密度主题（中性色，品牌色后续接入）。
- `lib/src/bridge/` — FFI 对接层（三通道）：
  - 命令：`CommandGateway`（探针 `ping` 已接线，业务命令占位待接）；
  - 事件：`BridgeController.publish` 折叠（FFI 回声事件 + 演示驱动的
    `TaskStageChanged`）；
  - 握手：`init(api_version)` 各报各号；失败降级为「仅浏览」横幅，
    不阻塞界面（无配置可进应用浏览导入）。
- `lib/src/pages/` — 六页占位骨架（语义文案，无技术术语）。
- `lib/src/mock/demo_data.dart` — 演示数据（正式数据经查询通道下发）。

## 冒烟

```
flutter build windows --debug
flutter test
cargo test   # workspace 根，FFI 侧不因壳改动回退
```

运行日志以 `SMOKE|` 前缀输出握手 / 事件 / 探针结果。
