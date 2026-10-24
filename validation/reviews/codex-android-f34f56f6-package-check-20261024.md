# Android f34f56f6 独立验包

2026-10-24。结论：**构建产物、架构、对齐、签名连续性、标准组件检查及指定平板保留数据更新启动通过**。没有重新构建、清除应用数据、更改服务配置或推理模型。

## 固定身份

- 源码及独立构建工作树 HEAD：`f34f56f668c8d73103a2859f1bfd82f07781bdbe`。
- 标准构建 `execution.json`：实际退出 0，814.61 秒。`manifest-f34f56f6-Android.json` 指向同一提交。
- 产物：`Linewise-geek-android-f34f56f6.apk`，139,434,032 字节，SHA-256 `a647c4437a5185047aeb94d9b6d6feedef36ea3e6998e00104e3dda5d6c94fcd`。独立重算与清单相等。

## 独立检查

| 项目 | 实际结果 |
| --- | --- |
| `verify-android-apk.ps1` | arm64-v8a、x86_64 的 Rust 桥与 Whisper JNI 均为正确 ELF64 架构，LOAD 对齐 ≥16 KiB |
| 全部 APK 原生库逐项解析 | 仅这两个 ABI，共 18 个 `.so`，每项 machine 正确，全部 LOAD 最低对齐 16,384 字节；两 ABI 都有 Flutter、App、Rust、Whisper、ORT、ORT JNI |
| `zipalign -c -P 16 -v 4` | Verification successful |
| 标准 `verify-apk-media` | 通过；包内原生输入配方与固定构建清单完全一致 |
| 标准 `verify-apk-ctc` | 通过；精确 ORT 组件身份与许可检查 |
| 标准 `media_notice_bundle.py verify-apk` | 通过；实际 APK 许可/运行组件检查 |
| `apksigner verify --verbose --print-certs` | 有效 APK v2 签名，1 个签名者 |
| 上一 `76f9f3ab` APK 签名比较 | 证书 SHA-256 一致：`90672631504565476d74bae8f51b0a2d791a8aedefa7b71c80c8e0653dfe212c` |
| 标准签名门槛 | 指定上述预期证书重新执行 `check-apk-signature`，通过 |

签名是现有 **Android Debug** 证书；本结论证明测试包更新身份连续，不是商业商店分发身份认证。

`aapt dump badging`：包名 `dev.linewise.linewise_app`，versionCode `1`、versionName `1.0.0`，minSDK `24`、targetSDK `36`。原生架构恰为 `arm64-v8a` 和 `x86_64`。实际应用标签仍为 `linewise_app`，作为现状记录；本批没有因命名修改固定产品源码。

## 证据与边界

私有构建工作树的 `target/android-package-verify-f34f56f6/` 保留：

- `independent-elf-inventory.json`：18 项库的字节数、架构、最小 LOAD 对齐及哈希。
- `verify-apk-media.json`、`verify-apk-ctc.json`、`runtime-notices.json`、`signature.json`：标准检查原始收条。
- `zipalign.txt`：完整 ZIP 对齐输出。

本公共摘要不复制整机绝对路径、原始服务响应或用户数据。本轮追加验证了指定平板保留数据更新和标准入口冷启动；没有验证真实录音、设备视频播放或人工试听，也没有据此重新签署这些功能通过。
## 指定平板保留数据更新与启动

设备：SM-X520（已授权序列号仅保存在私有设备收条）。重新确认 ADB 状态为 `device` 后，仅执行这份已验 APK 的 `adb install -r`，返回 `Success`。没有卸载、清数据、授新权限、点任务恢复或调用真实服务。

- 更新前后 `firstInstallTime` 均为 `2026-10-17 23:19:02`，`lastUpdateTime` 更新到本次安装；这证明覆盖更新保留原有安装身份，不等于逐条核验所有历史课程数据。
- 首次普通 `am start -W` 返回 `Status: ok`，但当前焦点是旧 DocumentsUI 文件选择器，应用 PID 不存在，因此**没有将其计为应用启动通过**。
- 仅停止 Linewise 的旧任务栈后，用标准 `MAIN` / `LAUNCHER` 主 Activity 冷启动：`Status: ok`、`LaunchState: COLD`、Activity 为 `dev.linewise.linewise_app/.MainActivity`；TotalTime 628 ms、WaitTime 652 ms。
- 应用 PID 存在，焦点确为该主 Activity；后续复查 PID 未变化，当前进程启动日志没有 `FATAL EXCEPTION` / `Fatal signal` / `Unhandled Exception` / panic / SIGABRT / SIGSEGV 标记。
- 实际截图已通过 `view_image` 查看：正常导入页面显示“已就绪”，没有错误页或启动遮罩。没有进行任务恢复、播放或试听操作。

同一私有证据目录追加 `device-install.txt`、更新前后包信息、首次及冷启动输出、当前焦点、PID 启动日志、`device-first-frame.png` 与 `device-startup-summary.json`。截图不提交到仓库，不复制用户资料。