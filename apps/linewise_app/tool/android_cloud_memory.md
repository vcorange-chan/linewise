# Android 云上传、播放与取消资源观察

本工具是独立 applicationId 的 **Profile** 完整 App 诊断；不是新产品页面，不替换正式 App。只运行同机 loopback 服务，不读正式资料、真实凭据，不加载 Whisper/CTC，不修改系统音量。

## 构建与隔离

协调者固定源码后只需构建一次 ARM64 Profile。不要从本 host 自动构建或安装：

```text
flutter build apk --profile --no-pub --target-platform android-arm64 --target=tool/android_cloud_memory.dart --dart-define=LINEWISE_CLOUD_MEMORY_SOURCE_SHA=<入口源SHA256> --android-project-arg=linewiseCloudMemoryPackage=dev.linewise.linewise_app.cloudmemory
```

本机 Flutter SDK 已确认该选项映射为真实 Gradle `-P` 参数。Gradle 属性只接受上述固定 ID，且顶层任务只能为 `assembleProfile`；普通/Release 的 applicationId、签名及默认入口不变。Kotlin namespace 仍为 `dev.linewise.linewise_app`。

安装前须核验 APK 实际 package 为 `dev.linewise.linewise_app.cloudmemory`、Profile 可 run-as、Activity/Service 完整类名仍为 `dev.linewise.linewise_app.MainActivity` / `dev.linewise.linewise_app.NativeMediaService`、默认 FFI loader、ARM64 原生组件、16KiB 和开发签名。独立 ID 的实际安装/启动尚待实测，不能从静态检查写成通过。host 用完整 Activity 类名启动，不使用随 applicationId 改变的 `.MainActivity` 简写。

构建收条需包含实际退出码及实际命令参数，至少：

```json
{
  "actual_exit": 0,
  "build_mode": "profile",
  "application_id": "dev.linewise.linewise_app.cloudmemory",
  "apk_sha256": "<实际APK SHA256>",
  "dart_entrypoint": {
    "path": "tool/android_cloud_memory.dart",
    "sha256": "<编译时传入的同一入口源SHA256>"
  }
}
```

## 输入与准备责任

协调者通过 ADB sync 上传，随后在**独立包**的全新 `files/android-cloud-memory/<run_id>/` 内预置且只预置：

- `four-hours.wav`：4小时、230400000帧、16kHz/mono/PCM16、460800044字节，非稀疏重复880Hz音调，SHA256 `30c3adb61636da11cb317b7f4708f4212f6b40b6e5d522ca65c03ff59d3f8a19`。本机源为仓库 `target/cloud-client-memory-20261020-01/four-hours-tone-pcm16.wav`。
- `video.mp4`：61.00887秒 H264160×90/AAC，1658770字节，SHA256 `ecc98b08b940ddb78832c332e29f600d868f051495560a5af84bd4ed3757eb19`。本机源为同目录 `video-clock-h264-repeated-61s.mp4`。

不要用 Windows ADB stdin 传二进制，不读取正式包数据库。host 验证输入与已装 APK 摘要、全新目录后才启动。Dart 再核独立包路径、入口编译摘要、输入摘要，并拒绝旧数据库/started/报告。

## 实际执行

1. 复用 `DeclaredMediaSpec`、`prepareDeclaredMedia`、`attachDeclaredMedia`，通过共享 Rust 保存61秒课程与真实处理轨。声明词戳不是模型识别；视频 AAC 与独立 PCM **不声称同样本来源**。
2. 完整 `ShellPage` 使用普通 `MediaKitDevice(initialMuted:true)`，保留生产初始化、原生范围和20ms观察链。media_kit 1.2.6 将本播放器 volume 设为0，必须读取原生 volume 确认为0，不能要求 mute=yes；系统音量不动。
3. 暖机/暂停基线后，`c.importAudio` 实际走 Android PCM 解码、封存、真实 ElevenLabs 文件适配器。仅 endpoint 指向127.0.0.1，模型标识是合法 `scribe_v2`，凭据是明确测试字符串。选择此适配器是其3GB文件上限可容纳输入，不用25MB上限的OpenAI路径。
4. 同进程服务以现有锁定crypto开发依赖逐块消费/计算SHA256，不缓存全课，也不另起校验子进程。16MiB处暂停消费，采 `upload_playing`；继续消费完整 multipart 后暂不回复，采 `waiting_playing`。两处使用实际播放/暂停/倍率控件，核原生时钟推进、原生暂停、共享 playing、音量0与真实视频轨。
5. 排入无音频 TXT 阅读稿后，实际 Progress Stop 按钮取消原 UUID。必须先 `Cancelling` 且后继仍排队；采集完成后才让服务返回一次合成终态，验证原件保存、原任务 Cancelled、后继 Completed。不会伪称取消标志可以中止阻塞的 reqwest；底层返回前不能释放槽。
6. 采 `idle_0`、`idle_10`、`idle_30`，核 FGS 自动消失和同 PID/启动 token 存续。最后再次验证播放，正常 `controller.close()` / Rust `closeSession` 成功才记录 worker 退出；Cancel/FGS/host ACK 均不是 worker 线程退出证明。播放器延迟析构的完成不作保证。

host 沿用已有 milestone ACK 格式；ACK 仅证明取样完成。只复制关闭后的小 SQLite/WAL，不复制数百MB媒体；在独立目录内单独核解码产物 SHA。DB审计验证原 UUID/命令哈希、一次派发和精确保存的 ASR raw、仅 decode 阶段及其退出收条、零本地 ASR plan、后继完成。

```text
python tool/android_cloud_memory_host.py --serial <设备> --apk <独立Profile.apk> --build-proof <收条.json> --entry-source tool/android_cloud_memory.dart --source <four-hours-tone-pcm16.wav> --source-sha 30c3adb61636da11cb317b7f4708f4212f6b40b6e5d522ca65c03ff59d3f8a19 --video <video-clock-h264-repeated-61s.mp4> --video-sha ecc98b08b940ddb78832c332e29f600d868f051495560a5af84bd4ed3757eb19 --run-id <全新ID> --output <全新ignored目录>
```

host 不构建、不安装、不自动强停、不清空资料、不调整屏幕或音量。期限/测量失败保留失败，不补退出证明。Python仅为开发端观察器，App运行不依赖用户安装Python。

## 完成口径与离线检查

`baseline → upload_playing → waiting_playing → cancelling → idle_0 → idle_10 → idle_30 → session_closed` 八处均需原绑定；记录 PSS/RSS 差值和实际下降/留存，不补0，不追400MB，也不要求回到基线。本轮只是 Profile 资源和流量证据，不能当成默认 Release 峰值、自然4小时转录质量或人工试听。

```text
dart analyze tool/android_cloud_memory.dart lib/src/workspace/platform.dart
python -m unittest discover -s tool -p test_android_cloud_memory_host.py -v
```

本批源码与离线工具通过，不等于已构建、已安装或实机通过。设备运行由协调者固定源后单独执行。
