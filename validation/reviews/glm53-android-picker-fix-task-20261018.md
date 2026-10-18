# GLM 5.3：Android 字幕选择修复独立复核

目的：快速独立核对刚发现的真实导入阻塞，不占 Codex 构建或平板操作窗口。用户已要求多 AI 并行。

## 当前事实

- 已装 a1ef6130 APK 的默认界面正常启动。真实 VTT 在系统 MediaStore 中是 `application/octet-stream`，DocumentsUI 显示文件但 `enabled=false`。
- 实机失败证据：`validation/android-client-device-smoke-20261018-01.json`；截图和 XML 在该记录引用目录。
- main 的待提交修复仅涉及 `apps/linewise_app/lib/src/workspace/platform.dart`、`apps/linewise_app/test/private_file_picker_test.dart`。Android 字幕及模型选择不依赖窄 MIME，选后先检查扩展名；模型内容校验保持。13 项选择器/模型导入控制实际已通过，代码分析仍以 Codex 原会话结果为准。

## 任务与边界

只读这两份改动、本地 `file_picker` 插件实现和相应旧模型导入函数，回答：真实 VTT 灰置能否消除；大小写、取消、错误扩展名、文件读取失败是否仍正确；Whisper/ONNX 内容校验及 Windows 行为是否受到意外影响。尤其核对 `defaultTargetPlatform` 与插件接口语义。

输出 `validation/reviews/glm53-android-picker-fix-review-20261018.md`：先给认可/需修结论，发现问题须提供具体触发和代码位置。只报真实遗漏，不扩展未来功能，不重复全项目审计。无问题也可直接结束。

不要编辑生产代码、安装/操作平板、运行 Flutter/Gradle/Cargo/模型或提交 Git。Codex 在做这些工作的统一调度；如需改动，先在报告中给最小建议。不要读取密钥、安全存储或改变既有失败记录。
