<img src="brand/png/app-icon-rounded-1024.png" width="96" height="96" alt="Linewise">

# Linewise

Linewise 是一个帮助外语学习者逐句精听、听写和复习的 Windows / Android 应用。极客版由用户自行配置语音、文字服务，客户端直接连接所选供应商，无需 Linewise 服务端或账号。

## 下载 v1.0.2-rc.13

当前修复预发布的 Windows 与 Android 内部版本均为1.0.2+17，包含文字处理局部回退、跨批播放范围及可选声音校正修复。Android 已在 SM-X520 验证启动、已有课程与译文读取、视频播放和冷重开；具体范围见版本说明。仓库保持私有，下载需要相应仓库权限。

| 平台 | 安装包 |
| --- | --- |
| Windows 64 位安装版 | [Linewise-1.0.2-rc.13-windows-x64-setup.exe](https://github.com/vcorange-chan/linewise/releases/download/v1.0.2-rc.13/Linewise-1.0.2-rc.13-windows-x64-setup.exe) |
| Windows 64 位便携版 | [Linewise-1.0.2-rc.13-windows-x64.zip](https://github.com/vcorange-chan/linewise/releases/download/v1.0.2-rc.13/Linewise-1.0.2-rc.13-windows-x64.zip) |
| Android通用包 | [Linewise-1.0.2-rc.13-android-universal.apk](https://github.com/vcorange-chan/linewise/releases/download/v1.0.2-rc.13/Linewise-1.0.2-rc.13-android-universal.apk) |

[版本说明](https://github.com/vcorange-chan/linewise/releases/tag/v1.0.2-rc.13) · [SHA-256校验文件](https://github.com/vcorange-chan/linewise/releases/download/v1.0.2-rc.13/SHA256SUMS.txt) · [配置教程](docs/geek-configuration-guide.md)

Windows可自选安装位置，安装器准备或复用FFmpeg/FFprobe；便携版需完整解压。Android支持arm64-v8a、x86_64，最低Android 7.0，沿用现有测试签名。更新不需要清除应用数据；当前库结构为27，退回旧客户端前请保留更新前资料备份。

## 可以做什么

- 导入音视频，可选附带字幕或文稿，制作同一份学习课程。
- 文件识别与麦克风听写独立配置；豆包录音文件极速接口用于制课，实时接口用于语音输入。
- 新任务按约20分钟业务批次处理，已有任务保留原计划；已完成内容逐批追加到同一课程，Android本机Whisper路径仍先识别再处理文字。
- 划句、清洗和可选翻译共用批量文字请求；流式显示实际返回状态与句数，整批完成后核对、对齐和保存。导入时按需选择译文语言，无默认语言。
- 逐句播放和连续播放共用处理版音轨，区别是句末是否自动停下；支持本句循环、倍速、时间条定位和句子联动。
- Windows 左右键切句，Space 播放/暂停；文本输入框及输入法选字不触发播放快捷键。
- 听写输入可编辑，麦克风最长一分钟；课程、学习记录与任务保存在本机。
- 风险句在审查页定位，审查可选，不阻挡已有成果学习；课程可独立管理和删除。

## 首次使用

1. 安装并打开应用，在设置中添加文字服务和语音服务。模型列表可按当前服务获取，也可以手填模型 ID。
2. 分别选择文件制课识别和听写语音输入，为文字用途选择服务；保存后逐项查看可用性结果。功能页面直接使用配置，不重复预检。
3. 导入音视频，按需附带字幕、选择译文语言，然后确认开始制课。在进度页观察处理，已保存课程可直接从课程列表打开。

推荐先使用云服务。Windows 英文本机 GPU Whisper 和原文/TXT 对齐能力也已随包提供原生执行组件，权重模型需自行配置；纯离线原文原声路线不要求翻译。Ollama 与第三方文字 API 可按配置搭配，各组合的实际验证范围见[配置教程](docs/geek-configuration-guide.md)及[开发记录](DEVELOPMENT.md)。普通云用户不需要安装 Python、PyTorch 或本机模型。

## 版本边界

本版以句子为学习单位；精确逐词高亮、YouTube 链接制课留后续。新分批流水的真实长课体验和新处理音轨听感仍需使用反馈；自动验收不代表所有素材、设备、服务商组合均已验证。Android 当前使用既有开发测试证书，尚不是应用商店分发版本。

## 开发与文档

共用业务规则在 Rust，Flutter、headless 等入口复用同一 app/bootstrap；SQLite、媒体和第三方服务由对应适配模块负责。

- [客户端结构及验证入口](apps/linewise_app/README.md)
- [产品与架构](Productmanager/docs)
- [当前开发记录](DEVELOPMENT.md) · [进度与验收](PROGRESS.md)
- [Headless JSON-RPC](crates/linewise-headless/README.md)
- [更新日志](CHANGELOG.md)

## 许可

Linewise 自有源码采用 [Apache-2.0](LICENSE-APACHE) 或 [MIT](LICENSE-MIT) 双许可，任选其一。第三方运行库及模型适用各自许可，见[媒体声明](crates/linewise-media/notices/omp-media/NOTICE.md)和[Android 运行库许可](crates/linewise-media/android/licenses)。

