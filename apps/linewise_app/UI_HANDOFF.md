# 真实客户端接线交接

2026-10-17：六页主路径已移除静态演示素材和模拟进度，读取同一 Rust app/SQLite。账号、支付和云同步未进入客户端。

## 模块边界

- `lib/src/workspace/controller.dart`：单一展示状态与命令转发；全部页面经 `WorkspaceScope` 消费。切句、编辑脚本、词级判分、句卡调度、播放模式和音轨选择仍在 Rust。
- `workspace/platform.dart`：FFI 传输、安全密钥存储、SAF/桌面文件选择后流式复制到私有目录、Android 系统解码/Whisper JNI 转发、MediaKit 实际播放器。Android ASR 原件写盘后交 Rust，Dart 不解析识别词戳、不生成字幕。
- `workspace/outbox.dart`：每个写命令单独的 UUID v7、原始输入和创建时间；先写 `.tmp` 并 flush，再原子发布 `.json`，之后才发送。失败保留，显式重试或相同待处理输入复用 UUID/时间。成功后移除待发文件；密钥不进入该日志。
- `bridge/`：只保留原生健康握手、心跳和生命周期保护。工序状态读取 app 的独立事件日志，没有演示定时器或客户端合成整体百分比。
- `pages/`：导入、进度、审查、学习、复习和设置；保留单层返回、系统返回/Esc、命令面板空结果保护。输入文本时禁用单数字导航，避免听写数字变成跳页。

## 已接入口

字幕及本地语音导入、整理/独立核对/翻译、审查 diff 与还原/采纳、音频准备/复用已有 PCM 重建、学习/打字听写、到期句卡自评、课程 JSON 导出、多服务配置和独立模型路由。密钥由 `flutter_secure_storage` 保存；普通设置只含 `credential_ref`。无配置启动只打开本机资料；没有余额/价格查询或启动模型推理。

每次实际写入均在 outbox 落盘后 `beginOperation` 一次；取消同时通知 Rust 和活动 Android 原生 job，串接下一工序前再次检查客户端取消标志。原始视频自持路径和 `audio_path` 均来自 Rust，客户端不提供 raw/clean 选择器。MediaKit 每 20ms 读取 mpv 音频时钟送 Rust 判断句界；仅位置变化不重建整页。

## 当前验证

- Flutter 组件/真实磁盘日志回归：12 项通过。包含真实 launch 加载失败、延迟握手后销毁、系统返回/命令面板、无配置六页、IME 组词、数字输入不导航、Rust 投影展示、UUID/时间重启复用和输入改变另起请求，以及 320px 窄屏/横屏六页无溢出。
- 原生桥专项当前因未设置最新版 DLL/Headless 路径而跳过 1 项；不能算 Windows 新版 FFI 或播放器通过。
- `flutter analyze --no-pub` 无问题。Windows 新插件原生构建、最新版 DLL 加载、整页截图及实际媒体句末误差仍待本批接线后收口。Android 本地解码/JNI 专项证据另见仓库 `ANDROID_VALIDATION.md` 及媒体模块记录，不能代替全应用验收。

## 复现

```powershell
flutter test --no-pub
flutter analyze --no-pub
flutter build windows --debug --no-pub
# 原生专项需要设置 LINEWISE_FFI_LIBRARY、LINEWISE_HEADLESS_EXE 后再运行测试。
```

工具/模型路径由用户设置；不自动下载模型。Android `target/media-android-jniLibs` 的本地 Whisper 库由媒体模块构建脚本生成，不把模型放进安装包。正式签名和发行验收以发布阶段结果为准。
