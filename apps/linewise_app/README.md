# linewise_app · OMP 极客客户端

Flutter Windows/Android 客户端。页面读取共享 Rust app/SQLite 的实际资料、
课程、学习记录与持久任务；判分、工序状态机、文本清洗和播放边界规则只在 Rust。
当前平台验收与未完成项分别见 `UI_HANDOFF.md` 和仓库根 `PROGRESS.md`，
代码已接线、受控测试通过与实际设备验收不能互相替代。

使用候选包前先读 [极客版安装与首次制课](../../GEEK_QUICKSTART.md)：Windows安装器准备FFmpeg/FFprobe、两端服务配置及取消恢复步骤集中在该文档；启动不会下载或加载模型，本机能力按发布范围另验。

## 结构

- `lib/src/shell/` — 左轨六页导航（导入/进度/审查/学习/复习/设置），
  栈深 ≤ 2（跨页跳转至多一层，Android 返回键 / Esc 同效一次回上级）、
  命令面板（Ctrl+K / ⌘K，纯导航）、深色高密度主题（中性色，品牌色后续接入）。
- `lib/src/workspace/` — 共享状态、持久 outbox、原生传输与媒体执行薄层；
  所有页面共用一个 controller，不自行推断切句、ASR 游标、播放轨道或 FSRS 间隔。
  业务事件用 typed Stream 订阅共享 Rust EventLog，断流按原 seq 增量补拉并重连；
  空连接批次不算事件。任务取消/退出仍读取各自持久投影，不从会话级事件猜终态。
- `lib/src/bridge/` — 引擎健康和生命周期：
  - `CommandGateway` 保留 `ping` 健康探针；业务通过 workspace 转发；
  - `BridgeController` 接收 FFI 回声事件；真实处理工序从 Rust 每个任务的持久投影读取；
  - 握手：`init(api_version)` 各报各号；当前为 API 3，`get_material` 返回共享完整 Material；失败降级为「仅浏览」横幅，
    不阻塞界面（无配置可进应用浏览导入）。
- `lib/src/pages/` — 导入、进度、审查、学习、复习和设置；主路径不再使用演示课程。
- `lib/src/rust/` — 生成的桥接代码，由共享接口生成，不在客户端重复业务实现。

Windows 本地音视频识别、字幕/TXT 导入和整理文稿走持久队列：命令发送前保存 UUID，
受理后释放页面；处理完成后由用户打开结果。确认丢失时先查询原编号，不能换编号重派。
Android 新音视频入口通过 `prepareNativeRuntime` 在可见界面取得前台服务许可，再把
`native_audio_source` 交给同一 Rust 队列；Dart 不先执行一遍解码或识别。
普通查询和打开资料库不启动前台服务。旧待确认命令保留其原语义，不批量改写收条。

## 队列运行时诊断（源码接线；安装包状态见交接）

共享Rust的`queue_snapshot`在既有`runtime_notice`旁新增可空`runtime_failure`：
`{"code":"processing.queue_settlement_failed","message":"无法保存任务结算状态，原任务与已保存结果保留。"}`。
代码和说明由Rust的固定失败类型产生，不含SQL原文、服务响应、路径或panic载荷；FFI/headless共用同一公开快照。
Dart仅显示消息与诊断码，不解析英文异常、不据此推断动作权限；旧运行时缺字段与正常null均兼容。
进度读取失败保留最近成功快照的诊断；关闭和重试失败沿现有提示显示它，不为关闭新增查询或派发。
只覆盖关闭前已观察到的诊断，未观察的关闭故障仍显示通用提示；诊断不写数据库，不能追溯已经丢失的历史现场。
本轮定向测试不等于新安装包或实机验收；旧整窗卡死根因仍未知。

## 冒烟

```
flutter build windows --debug
flutter test
cargo test   # workspace 根，FFI 侧不因壳改动回退
```

运行日志以 `SMOKE|` 前缀输出握手 / 事件 / 探针结果。

## 原生与实际流程验证

真实业务会话绑定在 `src/rust/api/session.dart`，两个本地入口共用 bootstrap 装配。
设备文件选择、安全凭据、播放器、Android 前台服务仍须实际平台验证。
句末暂停现按 ADR-CODEX-05 / `functional_v3`：不截词不串句、状态一致、至少五段
真机试听；旧毫秒报告保留历史，不能自动改记通过。原生范围路径已在 Windows 03 与
Android 07 的完整功能运行中验证三轮 EOF 回跳、已处理结束回执丢失后的恢复、暂停保持
及取消循环/倍率，默认客户端现启用原生范围。五份素材人工试听已在2026-10-19签收，详见仓库进度及`validation/playback-functional-v3-signoff-20261019-01.json`；新改动仍须按影响范围复测，不能把自动运行冒充新的听感证据。

原生桥接测试使用本机调试 DLL 和 headless 构建产物：

```powershell
cargo build -p linewise-headless # 在 workspace 根执行
flutter build windows --debug --no-pub
$env:LINEWISE_FFI_LIBRARY = (Resolve-Path 'build/windows/x64/runner/Debug/linewise_ffi.dll').Path
$env:LINEWISE_HEADLESS_EXE = (Resolve-Path '../../target/debug/linewise-headless.exe').Path
flutter test test/native_bridge_test.dart --no-pub
```

该测试实际加载 DLL，验证 Unicode/RTL 与 endEstimated 往返，以及 headless 写入的真实 SQLite 材料通过 FFI 查询/命令重放。没有设置环境变量时明确跳过原生测试，普通组件测试仍运行；跳过不能记作原生通过。

默认加载还需独立验证：显式 `LINEWISE_FFI_LIBRARY` 会绕过生成的库名，不能证明产品启动正常。
在 Windows 将下面的目录指向真实候选包解压目录，再运行生产 `launch()` 测试；仅指定目录，
不覆盖库名或 Rust 初始化函数。测试执行默认加载、API 握手及独立 SQLite 查询，不代替可见 GUI 验收。

```powershell
$env:LINEWISE_DEFAULT_LOADER_NATIVE = '1'
$env:FRB_DART_LOAD_EXTERNAL_LIBRARY_NATIVE_LIB_DIR = (Resolve-Path '../../target/geek-windows-unpacked-e503f615-01').Path
flutter test test/native_default_startup_test.dart --no-pub --reporter expanded
```

生成桥接后应运行仓库的 `scripts/release_support.py verify-default-loader --repo <仓库绝对路径>`。
代码生成器的成功退出并不保证默认库名有效：依赖元数据失败可能写入 `UNKNOWN`；发布构建会
将生成库名与 Cargo 实际 cdylib 名核对，含 `SkipChecks` 的构建也不能跳过此检查。

`tool/windows_short_flow.dart` 是独立实际短语音验证入口，运行时需要全新 proof 目录、
已有 Whisper 程序/模型和真实口语 WAV；它使用明确标注的本机 HTTP 语义夹具，
不证明外部语义服务质量或文件选择器操作。首次实际运行及退出缺陷原件见
`validation/windows-short-01-summary.json`（仓库根），不把工具的流程完成字段当整包通过。
