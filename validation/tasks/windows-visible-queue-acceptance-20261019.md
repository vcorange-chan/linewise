# Windows 可见完整壳队列验收

状态：验收入口已格式化、三文件静态分析通过；尚未构建或操作可见窗口。用户新报豆包实时听写读包失败，先修该故障，再继续本任务。不以入口就绪代签“进度页真实事件、取消与恢复”。

更新：已准备 `scripts/prepare-visible-queue-shell.ps1`，固定从 `b114cdd52e13d59549f02359253509fbe4e1d8ee` 的 Git 对象提取 app-only 快照。默认只准备；不启动 SDK、peer 或 GUI。新私有树默认 `OMP/working/queue-gui-b114cdd`，旧 `queue-gui-acceptance-01` 及其私有 CMake 原样保留。传入最终已验 DLL 路径和 SHA256 后，私有 CMake 仅 bundle 该 DLL，构建时再次核 SHA，不调用 Cargo。生产 tool、CMake、main 均未修改。

最短执行步骤（在仓库 PowerShell；最终 DLL 路径与 SHA 从 b114 固定包收条填写）：

```powershell
$fixture = Join-Path $PWD 'target/windows-visible-queue-20261019-01'
New-Item -ItemType Directory -Path $fixture -ErrorAction Stop
"1`n00:00:00,000 --> 00:00:02,000`nfirst lesson has enough ordinary words for the real shared grouping operation today.`n" | Set-Content "$fixture/first.srt" -Encoding utf8
"1`n00:00:00,000 --> 00:00:02,000`nsecond lesson has enough ordinary words for the real shared grouping operation today.`n" | Set-Content "$fixture/second.srt" -Encoding utf8
# $finalDll 和 $finalDllSha 必须来自最终 b114 包的实际收条；不要填旧 2c5 DLL。
./scripts/prepare-visible-queue-shell.ps1 -FixtureRoot $fixture -Inputs @("$fixture/first.srt", "$fixture/second.srt") -VerifiedDll $finalDll -VerifiedDllSha256 $finalDllSha
```

准备后，正常 host 单独执行壳构建（不绕 SDK 启动锁）：

```powershell
$app = 'C:/Users/1/Documents/OMP/working/queue-gui-b114cdd/apps/linewise_app'
Push-Location $app
& C:/Users/1/flutter-sdk/bin/flutter.bat pub get --offline
# 上一步实际 exit 0 后继续。
& C:/Users/1/flutter-sdk/bin/flutter.bat build windows --release --no-pub -t tool/queue_gui_acceptance.dart "--dart-define-from-file=$fixture/dart-defines.json"
Pop-Location
```

也可在**第一次准备**时显式加 `-Build`，脚本会串行 pub/build、检查两个实际 exit，并核对产出 DLL 的 SHA。已存在的私有目录一律不覆盖；准备后手工构建不再重跑准备脚本。只编 Dart 和 Windows 插件壳，仍有 Flutter/native 插件编译时间，不能承诺全缓存命中。产物是 `$app/build/windows/x64/runner/Release/linewise_app.exe`，这是私有验收壳，不是正式发布包验收。

之后 root 在独立带 stdin 的进程执行：

```powershell
& C:/Users/1/flutter-sdk/bin/cache/dart-sdk/bin/dart.exe "$app/tool/queue_acceptance_peer.dart" $fixture 18761 hold-first
```

等待 `peer-ready.json` 后，由 Computer Use 启动上述私有 EXE、操作实际进度页。peer stdin 输入 `stop` 正常退出；后续在同端口换 `reject-400`、`drop-after-body` 或 `success`，通过真实导入页另选本 fixture root 内的新 SRT。`gui-receipts.jsonl`、`peer-receipts.jsonl`、`seed-*.json` 和私有 SQLite 供 root 核对同 UUID/重开计数；不自动代做点击、不清空资料、不重发 Unknown。当前只完成脚本静态准备，构建与可见验收未执行。

复用现有 `ShellPage.workspaceFactory`、`WorkspaceController`、`NativeWorkspaceApi`、SQLite 和队列，不新增生产开关、队列或业务状态机。`lib/main.dart` 不引用这些工具文件。

- `apps/linewise_app/tool/queue_gui_acceptance.dart`：完整六页壳，默认进度页；显式私有 root、固定已验 DLL、合成凭据、loopback 端口和 SRT 输入。独立 seed 收条防重开盲目受理。
- `apps/linewise_app/tool/queue_acceptance_peer.dart`：独立 Dart 本地 HTTP 进程，支持首请求等待、完整请求后断线、HTTP400和正常响应；跨 App 重开保留请求计数，stdin `stop` 正常释放等待及收尾。
- `apps/linewise_app/tool/queue_acceptance_paths.dart`：只接受当前仓库 `target/windows-visible-queue-*` 已存在目录，不退回用户资料目录。

GUI 编译参数均为 `--dart-define`：`LINEWISE_QUEUE_ACCEPTANCE_ROOT`、`LINEWISE_QUEUE_ACCEPTANCE_DLL`、`LINEWISE_QUEUE_ACCEPTANCE_PORT`、`LINEWISE_QUEUE_ACCEPTANCE_INPUTS`（绝对 SRT 路径 JSON 数组）。Peer 用 Dart 直接运行：`tool/queue_acceptance_peer.dart ROOT PORT MODE`。

准备的独立构建目录为 `OMP/working/queue-gui-acceptance-01`，原始 Dart 来自2c5e7a2e。其私有 CMake 仅打包指定已验2c5 DLL，以验证 Dart 壳实际接线，避免重编未改动的 Rust；不是生产构建脚本，也不代表最终原包 GUI 已通过。准备收条在 `target/queue-visible-acceptance-20261019-01/prepare.json`。第一轮 pub 启动器未进入 Dart：默认沙箱无法写 SDK 启动锁，原39429以-1收尾；只结束核验了 PID/出生时间/命令的自有启动器，不删 SDK 锁。随后构建暂缓，没有重启假进度。

执行时使用完整可见窗口，观察取消首任务后第二任务启动、明确失败展示、Unknown 继续不重发、正常关闭/重开和资料留存；原件与请求计数以独立 SQLite/peer 收条核对。Windows 输入只由 Computer Use 工具执行，不在脚本中模拟系统输入。原已安装版、用户 API、课程、资料与首版包都不修改。

结果边界：此为真实壳/FFI/SQLite配本地可控 HTTP 的界面验收，不证明供应商质量、真实录音、人的听感或本机模型。实际窗口未跑前总检查点不增加。
