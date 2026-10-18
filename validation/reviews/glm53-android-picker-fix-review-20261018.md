# Android 字幕选择修复独立复核（GLM-5.3，2026-10-18）

结论先行：**认可，无需修改**。修复定位准确、层级正确、边界处理完整、Windows 行为未受影响。以下为证据链。

## 复核对象

- 未提交 diff：`apps/linewise_app/lib/src/workspace/platform.dart`（`_pickSupportedFile` 新增 + 三个入口改接）
- 新测试：`apps/linewise_app/test/private_file_picker_test.dart`（224 行，未跟踪）
- 对照实现：`file_picker-13.1.0`（静态 `FilePicker.pickFile` → `FilePickerPlatform.instance`）、`android_file_picker-2.0.1`（Android 端实现）、`file_picker_platform_interface-4.0.0`（`PlatformFile.extension` 语义）

## 1. 真实 VTT 灰置能否消除——能，根源与修法对位

**根源（原生层实证）**：`android_file_picker-2.0.1` `FileUtils.kt:546-570` `getMimeTypes()` 把 custom 扩展名经 `MimeTypeMap.getMimeTypeFromExtension()` 映射成 MIME 塞进 `Intent.EXTRA_MIME_TYPES`（`:207`）。设备 MediaStore 记录该 VTT 为 `application/octet-stream`，与过滤器不匹配 → DocumentsUI `enabled=false`。`bin`/`onnx` 在多数设备上无已知 MIME，直接被 `continue` 丢弃（`:557-563` 警告日志自证）。

**修法**：Android 走 `FileType.any`（无 EXTRA_MIME_TYPES，原生回落 `*/*`），选择后由 Dart 端 `extensions.contains(selected.extension?.toLowerCase())` 把关（`platform.dart:580-597`）。SAF 可选中任意文件 → 灰置消除；格式纪律从「系统过滤器」移到「读取前 Dart 检查」，**校验时机早于任何 IO**（先于 `readAsByteStream`/`_copyPicked`）。

## 2. 边界行为逐项确认

| 场景 | 行为 | 证据 |
|---|---|---|
| 大小写 `.VTT`/`.BIN` | `PlatformFile.extension` 基于 `path.extension(name)`（platform_interface `platform_file.dart:21-28`），修复侧 `toLowerCase()` 后比对——测试用 `valid.BIN` 走完整 Whisper 头导入路径实证 | test `:154-159`；diff `:593` |
| 取消（selected==null） | 直接 `return null`，零文件产生 | test `:130-134`（三入口齐测） |
| 错误扩展名 | 选后先抛 `FormatException`，**reads=0、目录为空**（不读不拷） | test `:115-127`、`:163-178`（含 whisper/onnx 交叉错选） |
| 无扩展名/点文件 | `extension` 返回 null → 拒绝（`p.extension` 对 dotfile 返回空）——合理，仅理论边角 | platform_interface `:21-28` |
| 文件读取失败 | `_copyPicked` 本轮未改动（`platform.dart:600-618`），行为与修复前一致，不在本 diff 影响面 | diff 范围外 |
| UI 承接新异常 | 三个调用点均包在 `showActionError` 内（`import_page.dart:49-61,69-77`、`review_page.dart:65`、`settings_page.dart:393`），`FormatException`（含中文格式提示文案）呈现为错误通知而非崩溃 | 各页调用点 |

## 3. Whisper/ONNX 内容校验与 Windows——未受影响

- `pickPrivateModel`/`pickPrivateAlignmentModel` 仍分别接入 `importLocalWhisperModel`/`importLocalAlignmentModel`（diff 只改选择层，导入链未动；`local_model_import.dart` 不在 diff 内）。测试实证：错误 header 的 `wrong.bin` 被拒且**已发布的旧模型不被覆盖**（test `:137-152`）；ONNX 仍等待完整内容原生检查（test `:181`）。
- Windows：`any = androidAny && defaultTargetPlatform == TargetPlatform.android`（diff `:586`）→ Windows 恒为 `FileType.custom + allowedExtensions`，与旧代码逐字等价；`pickExecutable()`（`:619-622`）未动。
- `defaultTargetPlatform` 语义：每调用求值、测试可用 `debugDefaultTargetPlatformOverride` 驱动（新测试正是按平台分支断言 `requestedType`），真机上 Android 判定成立。媒体选择器（`subtitle:false`）在 Android 保持 custom 过滤——mp4/m4a 等有标准 MIME，不受 octet-stream 问题影响，改动面收敛正确。

## 遗留观察（不阻塞，非本次范围）

1. `FormatException` 文案含扩展名列表（"请选择 srt、vtt…"）——业务信息非实现细节，不踩红线③。
2. iOS/桌面同源问题（UTI 过滤）不在极客版双端范围，无需处理。
3. 13 项选择器/模型导入控制以 Codex 原会话运行为准，本复核仅静态读码 + 测试断言核对。

## 实际执行过的检查

只读：上述 diff/测试全文；`file_picker-13.1.0`/`android_file_picker-2.0.1`/`file_picker_platform_interface-4.0.0` 的 pub 缓存源码（`pickFile` 静态链、`FileUtils.getMimeTypes`、`PlatformFile.extension`）；四个 UI 调用点错误承接。未运行 Flutter/构建，未操作设备，未改任何文件（本报告除外）。

## 新增文件

- 本报告 `validation/reviews/glm53-android-picker-fix-review-20261018.md`（无其他）。
