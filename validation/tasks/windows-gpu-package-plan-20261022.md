# Windows GPU 离线固定包构建方案（2026-10-22）

已只读核对并修正 CUDA toolkit 路径的 slash 形式；本任务没有启动 CMake、CUDA、Flutter GUI 构建、模型或安装。先由 root 提交本批文件，工作树干净后再执行下面命令。

## 固定输入与最小命令

在 `D:/Projects/Linewise-integration-20261020` 执行；`-SkipChecks` 复用已完成的定向检查，默认 loader、许可源、PE/Debug CRT、归档和安装包检查仍会执行。此入口同时产出便携 ZIP 和安装 EXE，只构建，不安装。

```powershell
& ./scripts/build-geek-release.ps1 -Target Windows -Offline -SkipChecks -IncludeLocalModels `
  -Flutter D:/flutter/bin/flutter.bat `
  -Python C:/Users/1/AppData/Local/Programs/Python/Python312/python.exe `
  -WhisperSourceDir D:/Projects/Linewise-integration-20261020/target/vendor/whisper.cpp `
  -NativeBuildDir D:/Projects/Linewise-integration-20261020/target/native-cuda-worker-20261022-01 `
  -CudaToolkitRoot 'C:/Program Files/NVIDIA GPU Computing Toolkit/CUDA/v13.4' -CudaArchitectures 89 `
  -OnnxRuntime D:/Projects/Linewise-integration-20261020/target/offline-assets-20261022-01/runtime/onnxruntime.dll `
  -FFmpeg D:/Projects/Linewise-integration-20261020/target/ctc-natural-diagnostic-20261022-01/tools/ffmpeg.exe `
  -FFprobe D:/Projects/Linewise-integration-20261020/target/ctc-natural-diagnostic-20261022-01/tools/ffprobe.exe `
  -VCRuntimeDirectory 'C:/Program Files/Microsoft Visual Studio/2022/Community/VC/Redist/MSVC/14.44.35112/x64/Microsoft.VC143.CRT' `
  -InnoCompiler D:/Projects/Linewise/target/installer-compiler-20261020-01/compiler/ISCC.exe `
  -CMake 'C:/Program Files/CMake/bin/cmake.exe'
```

这些输入均已确认存在；ORT 已用 `resolve-windows-onnx-runtime.ps1` 核对锁定 SHA256 `013017fa3ce78faf9d7144b35fe5369668eacd39420f228dcdb1aae6195f47d0`。输出为此 worktree 的 `target/geek-release/OMP-geek-windows-x64-<commit8>.zip` 和对应 `-setup.exe`；同名旧包存在会拒绝覆盖。

## CUDA 缓存条件

- 现有脚本没有 prebuilt-worker 参数；`-NativeBuildDir` 使 CMake 做增量检查，不能声称完全不调用构建工具。不要换目录、删除缓存或调用 clean。
- 当前缓存固定 VS 2022/x64、MSVC 14.44、CUDA 13.4、arch89、`GGML_CUDA_FA=OFF`、`GGML_STATIC=ON`、`CMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded`、`CMAKE_CUDA_FLAGS=--threads=1`；MSBuild `/m:1`。
- 六个编译输入与 `validation/native-cuda-worker-build-20261022-01.json` 保持相同 SHA；worker 为 `1cf5a6829334dd9e23815c6289b04eb10d1c4dccc2866dcf718b7ddbfbf85014`。仅此次 PowerShell slash 修正不会改变 C++/CUDA 输入。
- 修正后实际生成的 toolset 字符串与 cache 完全一致：`cuda=C:/Program Files/NVIDIA GPU Computing Toolkit/CUDA/v13.4`。重新 configure 不传 CUDA_FLAGS 会保留现存 `--threads=1` 缓存。
- 以上条件成立，应复用已完成的 CUDA 对象；尚未实际运行增量构建，不把静态核对写成“已验证零重编”。

## Flutter / Rust 与独立 vendor 缓存

此 worktree 尚无 `apps/linewise_app/build/windows/x64` GUI 缓存。旧主线 cache 的 `CMAKE_HOME_DIRECTORY` 绑定 `D:/Projects/Linewise/apps/linewise_app/windows`，不可复制整棵 CMake build。只复制以下独立归档到新 worktree 同名 `build/windows/x64/`，逐个确认目标不存在、源/目标 MD5 相同：

| 归档 | 旧主线源目录 | 已核对 MD5 |
| --- | --- | --- |
| `ANGLE.7z` | `D:/Projects/Linewise/apps/linewise_app/build/windows/x64/` | `e866f13e8d552348058afaafe869b1ed` |
| `mpv-dev-x86_64-20230924-git-652a1dd.7z` | 同上 | `a832ef24b3a6ff97cd2560b5b9d04cd8` |

仅提出复制计划，本任务没有复制。插件会从归档解压；`-Offline` 约束 Pub/Cargo，不会拦截这些插件的 CMake 下载，缺归档时仍会尝试网络，因此应先缓存。

`linewise_ffi` 的 Cargo 依赖已固定启用 `factory-media` 和 `factory-native-ctc`，Windows 无需再传 FFI feature。Cargokit 显式使用 GUI `plugins/linewise_ffi/cargokit_build` 作为 Rust target-dir，不能靠全局 `D:/Rustlang/rust-target` 的 debug 缓存直接替代；此处可能重新编译 Rust，和 51 分钟 CUDA 编译是两条路径。`omp-setup` 也会按脚本以 release/x64/静态 CRT、单 job、offline 构建。

## 包内发现、模型与验收边界

包根应有 `linewise-whisper-worker.exe`、两项相邻 `cublas64_13.dll`/`cublasLt64_13.dll`、`onnxruntime.dll` 和四个 Release CRT DLL；`tools/ffmpeg.exe`/`ffprobe.exe` 自动发现。CUDA EULA、Whisper MIT、ORT LICENSE/ThirdPartyNotices、已有媒体许可目录由脚本一起复制。未发现新增原生运行时缺口；最终 PE/许可归档门禁仍需实际包通过。

`-IncludeLocalModels` 实际包含本地运行组件，不捆绑 Whisper/CTC 权重。用户在设置的文件制课识别选择“本地 GPU 英文离线”，勾选确认；在“本地模型与运行组件”选择 `target/offline-assets-20261022-01/ggml-base-q5_1.bin`，文件复制到该工作区 models 后保存，再回导入页确认制课。此版本不要求导入 CTC 模型，不承诺所有词戳；无 GPU 由 Rust probe 报告，无隐式 CPU 回退。

便携 ZIP 不等于数据也便携。默认 GUI 的 `createLocalWorkspace()` 使用 `getApplicationSupportDirectory()/workspace`，直接双击可能打开正式库。root 的实际 GUI 新建/播放验收必须使用已有隔离入口或明确私有数据根，并记录其与默认入口的区别；构建本身不会打开数据库或启动应用。