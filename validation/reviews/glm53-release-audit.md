# OMP 极客版 Windows / Android 发布交付缺口审计

- 审计日期：2026-10-18；审计方：GLM-5.3（静态只读，不构建、不启动运行时、不读取密钥正文）
- 基线：HEAD `9af0cfb`（含 62 个未提交工作区文件——发布脚本要求打包前工作区干净，本身即当前不可出正式包的一个事实）
- 口径：句末暂停 functional_v3（ADR-CODEX-05），Android 400MB 为优化目标不阻塞。
- 分类：**[已确认]**（有代码/文档直接证据）、**[尚缺验证]**（需实际运行才能定论）、**[建议]**（可选改进）。

## 一、阻止「干净电脑安装→启动→制课」的缺口（Windows）

### W1. [已确认] 发布 ZIP 不是自包含的本地 ASR 交付
干净机解压后，无字幕音视频的本地 Whisper 制课链无法工作。三个外部前置条件均不随包、不自动下载：
- 独立 `ffmpeg`/`ffprobe`：非 WAV 输入必须 ffprobe，转写前仍检查独立 ffmpeg 文件——`crates/linewise-bootstrap/src/speech.rs:128-135,183-196,497-502`、`crates/linewise-media/src/runtime.rs:30-44`。随包的 `libmpv-2.dll` 不能替代。
- Python + OpenAI Whisper CLI（默认链）：`crates/linewise-media/src/speech.rs:27-33,51-76`；新分块链还钉死 torch/numpy 版本——`crates/linewise-media/src/whisper_chunk_worker.py:108-139`、`WHISPER_SESSION.md:18-22`。
- 模型 `.pt`：默认链要求 `${model_dir}/${model}.pt` 已存在且禁用 Whisper 自带下载——`crates/linewise-media/src/speech.rs:51-53,67-76`、`UI_HANDOFF.md:52`。
- 首启体验：首次偏好为空，UI 把空串传给 bootstrap，bootstrap 拒绝并报 `install and configure the local speech runtime and model`——`apps/linewise_app/lib/src/workspace/controller.dart:79,375-386`、`crates/linewise-bootstrap/src/speech.rs:370-381,497-506`。设置页文案已如实说明「仅在处理时使用已安装的工具；启动不会下载或加载模型」（`settings_page.dart:261`），所以这是**交付契约未收口**，不是隐藏缺陷；但按「极客版用户」定位，需在发布说明/安装引导中显式化。
- 英文 TXT 对齐（可选能力）同样不自包含：外部 Python + TorchAudio 2.7 + 本地 CTC 权重——`crates/linewise-media/src/alignment.rs:57-61`、`ctc_alignment.py:201-219`、`controller.dart:333-347`。

### W2. [已确认] Windows 内容门禁远少于实际 DLL 集合
`build-geek-release.ps1:57-65` 只检查 4 项（exe / linewise_ffi.dll / flutter_windows.dll / data）。实际 Release 输出还包含 `libmpv-2.dll`、media_kit 双插件 DLL、`flutter_secure_storage_windows_plugin.dll`、ANGLE 全套（d3dcompiler_47/libEGL/libGLESv2/vk_swiftshader/vulkan-1/zlib1.dll）、`icudtl.dat`——`apps/linewise_app/windows/flutter/generated_plugins.cmake:16-28`、`windows/CMakeLists.txt:84-94`、`install_manifest.txt:2-19`。这些由 Flutter bundled-library 机制**会**进 ZIP（不能断言漏包），但脚本不逐一验证：某个插件静默丢文件时打包仍绿。
- libmpv 来自构建机缓存命中的 `mpv-dev-x86_64-20230924-git-652a1dd.7z`（构建时下载，非用户首启下载）——`TERMINAL_AUDIO_OBSERVABILITY.md:56`。该来源未在发布脚本中钉住/校验，换机器重建可能带入不同 mpv 构建。

### W3. [尚缺验证] 干净机启动未验证
脚本不解压 ZIP 启动、不查 PE 导入与 VC/UCRT 系统运行库；PROGRESS.md L85「Windows 最终发布包及启动验证」未勾。静态审计不能断言必败，也不能宣称通过。

## 二、阻止合法分发/可信安装的问题

### L1. [已确认] mpv/FFmpeg 许可交付缺口（Windows 合规证据）
ZIP 携带 `libmpv-2.dll`（实证 mpv `652a1dd`、FFmpeg n6.0、构建参数 `-Dgpl=false`——`validation/windows-boundary-v2-01-summary.json:33-35`），但许可门只复制并逐字节校验 whisper.cpp MIT 一份——`release_support.py:17-20,58-62,85-118`。mpv（LGPL/GPL 看构建）与 FFmpeg（LGPL/GPL 看配置）的许可文本、源码提供信息无任何校验。Flutter 的 `data/flutter_assets/NOTICES.Z` 存在但发布检查不读取——`install_manifest.txt:19`。**这是分发合规证据缺口**；具体许可义务的法律判断留给法务/实现方，`-Dgpl=false` 构建是否免除某类义务也需按实际配置核对。

### L2. [已确认] Android release 构建仍用 debug 签名
`apps/linewise_app/android/app/build.gradle.kts:60-65`（注释 `TODO: Add your own signing config`）。缓解设计良好：`check-apk-signature` 只读公开证书（`release_support.py:117-134`），检出 `CN=Android Debug` 时 manifest 记 `distribution_identity_confirmed=false`；**但脚本不传 `--expected-certificate-sha256` 时不阻塞**（`build-geek-release.ps1:87-91`）——debug 签名 APK 可走完整个发布流程产出制品。正式分发前必须配置 release keystore 并把预期证书 SHA256 作为硬性参数。

## 三、Android APK 交付路径

### A1. [已确认] 用户侧模型获取路径为空
- APK 不打包模型、构造/启动不下载——`crates/linewise-media/android/ASR.md:5`、`LocalWhisper.kt:8`。
- 设计承诺的 OTA 模型下载器（base~140MB/small~460MB、断点续传、SHA 校验、失败回退云端）**零实现**：crates 下无任何 OTA 代码；`09-NFR.md:67-68`、`16-LLD5-OTA管理器.md:50-54` 是纯设计。签名验签机制文档本身也未定稿（`21-质疑清单.md:73`）。
- 现状唯一上设备路径是工程工具 `verify_asr.py:47-51` adb push（非用户路径）。云端 ASR 回退同样未实现。
- 用户若拿到 APK：无模型即无法本地制课，且无引导下载。**这是设计已声明但未实现的功能缺口**，对「安装后实际制课」是阻断项。

### A2. [已确认] ABI/16KB/JNI 守门链完整且严格（正面结论）
双 ABI（arm64-v8a+x86_64）构建与配对过滤（`build.gradle.kts:32-47`）；ELF 程序头实际字节级校验 PT_LOAD ≥16KiB、机器码匹配（`verify-android-apk.ps1:42-64`）；JNI 库 pin whisper.cpp v1.9.5 `d1be6fde` + 源 SHA 快照 + 打包前后身份二次比对（`release_support.py:27-51,66-74`、`build-geek-release.ps1:81-85`）；APK 内 .so 与本地构建逐字节比对（`release_support.py:97-102`）。whisper.cpp MIT 许可随 assets 并被唯一性+哈希校验（`release_support.py:18-19,89-93`）。

### A3. [尚缺验证] 真机链未闭合
ARM 真机 ASR run `20261017T133557Z` 词戳验收失败（words 清空，`ASR.md` 末段）；完整 release APK 尚未实际构建过（`ASR.md` 发行准备节）；Android 完整学习流/生命周期/真机性能检查点未勾（`PROGRESS.md:69-74`）。

### A4. [建议] `verify-android-apk.ps1 -RequireWhisper` 只验存在性
liblinewise_whisper.so 不做 ELF 头/16KiB 断言（`verify-android-apk.ps1:29-31`，ELF 校验仅对 liblinewise_ffi.so）。低风险（发布链另有源身份比对），但单独跑该脚本通过≠whisper 库合法。Flutter/Dart/Rust 全量 OSS 许可清单（如 flutter_oss_licenses）无配置——若 Android 引入 libmpv/FFmpeg 将重演 L1。

## 四、发布脚本与当前设计不符/假成功面

| # | 问题 | 证据 | 分类 |
|---|---|---|---|
| S1 | 不传预期证书参数时 debug 签名不阻塞（见 L2） | build-geek-release.ps1:87-91 | 已确认 |
| S2 | Windows 内容门 4 项 vs 实际 ~13 个原生文件（见 W2） | build-geek-release.ps1:57-65 | 已确认 |
| S3 | `-SkipChecks` 可跳过全部 cargo/flutter 检查且 manifest 只记 `checks_skipped=true`，不降级制品命名 | build-geek-release.ps1:8,40-49,106 | 建议 |
| S4 | mpv 构建来源（20230924 7z）未钉哈希，可复现性缺口 | TERMINAL_AUDIO_OBSERVABILITY.md:56 | 已确认 |
| S5 | verify-android-apk.ps1 默认只查 arm64；whisper .so 仅存在性 | verify-android-apk.ps1:3,29-31 | 建议 |
| S6 | 打包要求工作区干净，当前 62 个未提交文件（含产品文档 ADR-CODEX-05 批次）——发布前需先落盘提交 | git status | 事实 |

正面：打包前后 HEAD/工作区二次核对（:97-101）、制品已存在拒绝覆盖（:63,93）、manifest 含 SHA256（:113）设计扎实，无发现恶意假成功路径。

## 五、最短补救顺序

1. **L2 签名**：建 release keystore（密钥不入库），`build.gradle.kts` 接 signingConfig；发布命令把 `--expected-certificate-sha256` 变为必传。→ 验证：`check-apk-signature` 输出 `distribution_identity_confirmed=true`。
2. **L1+W2 许可与内容门**：licenses/ 增加 mpv/FFmpeg notice（按 `-Dgpl=false` 实际配置确认义务），`release_support.py` 扩展为多 notice 清单校验；Windows 内容门按 `install_manifest.txt` 全量核对（至少 libmpv-2.dll、icudtl.dat、两个 media_kit 插件、secure_storage 插件、ANGLE 全套）；钉住 mpv 7z 的 SHA256。→ 验证：删一个 DLL/改一字节 notice 后打包必须失败。
3. **A1 模型路径**（决策项，不是纯代码）：极客版最小闭环 = 发布说明+设置页引导用户手动放置模型文件（现状代码已支持显式路径，只缺引导 UI/文档）；完整方案 = 实现 OTA 下载器（含 SHA256 校验与进度），或先接云端 ASR 回退。→ 验证：无开发环境的设备从安装到完成一句真实音频制课。
4. **W1 交付契约显式化**：Windows 发布说明列明三件自装项（FFmpeg、Python Whisper、模型）+ 首启设置页空配置时的引导文案与下载链接占位。→ 验证：干净 VM 按发布说明操作走通「无字幕音频→本地制课」。
5. **W3/A3 收尾验证**：干净 VM 解压 ZIP 启动一次（PE 运行库冒烟）；ARM 真机重跑 ASR 词戳验收；完整 release 构建一轮产出真实 manifest。

## 报告边界
- 未构建、未启动任何运行时/模拟器/真机；所有结论来自静态读码与仓库内既有验证记录。
- 未读取密钥正文；L1 不构成法律结论。
- scout 详细底稿：会话内 WinRelease/AndroidRelease transcripts。

## Codex 后续源码复核（2026-10-18）

保留以上 GLM 原始结论；当前复核对 A1 作一项纠正：`platform.dart` 已有 `pickPrivateModel`，通过系统文件选择器选择 `.bin` 并流式复制到 App 私有 `models/`；`settings_page.dart` 的 Android 模型文件夹按钮已调用该入口，保存设置保留该路径。因此“仅能填路径、缺用户模型导入 UI”并不成立，应改为“现有模型文件选择/保存/重启流程尚待最新真机验收”。完整 OTA 下载、断点续传和自动更新回滚未实现的结论仍保留；不能由此推断必须先建设 OTA 才能验证现有极客版本地模型流程。

W2/A4 的脚本修正及独立复跑见 `glm53-release-check-fixes.md`；其余依赖通知、实际正式包、签名身份和干净环境验收仍分别跟踪，不从静态检查推断通过。

### L1 后续通知补充（2026-10-18，尚未关闭全部来源缺口）

已新增共用 `crates/linewise-media/notices/omp-media/`，包含26个文件及固定版本来源索引，绑定当前Windows与Android双ABI的实际mpv字节。打包脚本已接两端源预检、复制/资产配置、最终包校验和manifest记录，`SkipChecks`不会跳过。11项新控制、28项既有发布控制、PowerShell解析与真实播放库字节的格式控制通过；第一次实际复制的Windows长路径失败保留，缩短资源目录后独立重验通过。见 [本轮运行记录](../media-runtime-notices-20261018-01.json)。

该批尚未构建新APK/ZIP；6a9fda95候选保持原字节，仍不含此新bundle。已补确定的版权/许可文本与来源指针，未证明原producer完整配置、实际依赖checkout/dirty补丁、对应源码/重链接材料或ANGLE通知映射。清单的 `source_correspondence_confirmed=false` 和8项未解决信息继续随源码及后续包记录；不将L1整体改为通过。
