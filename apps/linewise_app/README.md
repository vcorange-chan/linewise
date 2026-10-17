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

## 2026-10-17 接续状态

核心已增加 app/bootstrap/headless 与 SQLite；本壳已修复空搜索、延迟握手销毁、系统返回和启动降级。真实业务会话绑定在 `src/rust/api/session.dart`（DTO 单源 app）；六页 mock 和 R2–R5 尚未切到真实 ViewState/事件，不能将骨架视为可用的完整制课软件。

原生桥接测试使用本机调试 DLL 和 headless 构建产物：

```powershell
cargo build -p linewise-headless # 在 workspace 根执行
flutter build windows --debug --no-pub
$env:LINEWISE_FFI_LIBRARY = (Resolve-Path 'build/windows/x64/runner/Debug/linewise_ffi.dll').Path
$env:LINEWISE_HEADLESS_EXE = (Resolve-Path '../../target/debug/linewise-headless.exe').Path
flutter test test/native_bridge_test.dart --no-pub
```

该测试实际加载 DLL，验证 Unicode/RTL 与 endEstimated 往返，以及 headless 写入的真实 SQLite 材料通过 FFI 查询/命令重放。没有设置环境变量时明确跳过原生测试，普通组件测试仍运行；跳过不能记作原生通过。
