# 独立媒体、并发播放与资源观察

本入口仅在 Android **Profile** 显式 `/media-memory` 路由运行；普通路由仍委托 `product.launch()`。不改默认业务、用户数据库或 JNI。当前完成的是源码/离线控制与 Windows 真实 FFI 渲染预检，尚未部署或在手机执行；Play Protect 选择留给用户。

## 夹具与真正业务路径

`fixtures/media-memory-declared-v1.json` 明确声明六个词的词戳与本机 HTTP 语义答复，不是模型识别。Dart 只生成 16kHz/mono/PCM16、880Hz 的 **source** WAV；已知 PCM 通过现有 `importLocalTranscript → prepareCourse → attachAudio`，由共享 core 的护栏/`plan_mute` 和媒体 renderer 实际生成 clean。身份文件名含 `NOT-A-MODEL`，只被导入接口哈希，不交给真实 JNI。

短样本为 1 秒，长样本为 61 秒。真实 FFI 预检已得到 `[50,250)` ms 静音区间、3200 个零样本及 30ms fade 外逐样本一致；raw/clean 的长度相同、哈希不同。证据是 `validation/android-media-fixture-host-preflight-20261018-01.json`，不是手机结果。

这些旧式直接 FFI 调用仍委托同一个后台队列并等待：short/long 各有一次 `local_transcript` 和一次 `prepare`，共四个已完成 seed job。helper 在每次发送前捕获 UUID，报告 `seed_request_ids:{short:{local_transcript,prepare},long:{local_transcript,prepare}}`；host 精确绑定这四个 UUID 和单独的真实 ASR UUID。不能错误假设“direct FFI 不入队”，也不宽放任意额外任务。

两份原 1 秒 MPEG4/H264 彩条与另行准备的至少 61 秒 H264 文件，分别作为 `source_media_path` 原字节封存。声明的 WAV 与视频时间零点/时长对应，但 **不声称 WAV 是 AAC 的解码样本**。本轮不重验 decoder 的抽轨正确性。视频实际加载、可见合成画面和外部处理轨选择仍须手机实测。

## 构建和输入身份

显式入口为 `tool/android_media_memory.dart`。必须把该源文件 SHA256 通过 Gradle 的实际参数传入：

`-Pdart-defines=<base64(UTF8("LINEWISE_MEDIA_MEMORY_SOURCE_SHA=<entry SHA256>"))>`

只设 `ORG_GRADLE_PROJECT_dart-defines` 的环境变量曾未进入 Flutter，不可用它代替实际 argv 证据。不能删编译期常量守门。构建收条须记录真实 argv、入口源 SHA 与 APK SHA；不为本诊断放宽默认 loader/JNI/签名门。

host 预建 `files/android-media-memory/<fresh run_id>` 并放输入，Dart 仅拒绝旧数据库、started/report/milestone 文件，不能因为目录已存在而拒绝。route 显式传入六个路径（source/video/mpeg4/long_video/fixture/model）以及七个 SHA：entry/source/video/mpeg4/long_video/fixture/model。真实 ASR 只用既有模型 `422f1ae4…1a8898` 和已冻结的自然 95 秒素材；不下载或换模型。

## 观察顺序与收条

1. `baseline → assets_ready`：隔离 workspace 与共享 renderer 的实际差异。
2. `raw_video_mpeg4 → clean_video_mpeg4 → raw_video_h264 → clean_video_h264`：真实 production Study 页面；记录播放器 vid/codec/track-list/external path、可用的原生 frame PNG 和视频矩形；host 用 ADB 截实际合成画面，不能以 Texture 遮罩或整屏颜色数证明视频可见。
3. `layout`：实际文本输入及 Android IME；物理平板尺寸/字体单独记录，显式 viewport override 仅算受限逻辑视口，不算真实窄屏手机。
4. 先缓存并播放 61 秒课程，再提交独立真实 ASR。`asr_next_observed` 由 host 只读保存原 UUID 的现有 `LinewiseNativeChunk next_start`，不是任务完成/退出许可。随后原任务仍 Active/asr 才操作实际暂停、播放、倍率控件，检查原生音频时钟推进，采 `asr_active_playing`。
5. 原 UUID 的实际 Progress Stop 按钮，`stop_requested → native_idle_before_cleanup → post_cancel_idle → terminal_before_cleanup`。如果任务已结束、没赶上真实 Stop，记录失败/未覆盖，不重跑模型求通过。

请求是 `.part` flush 后原子发布的 JSON，同时保留每次 immutable request。ACK 绑定 run/run_nonce、连续 seq、nonce、七个身份和 **实际请求字节 SHA**。半写入 ACK 可以短暂重读；绑定不符立即拒绝。ACK 只表示 host 完成采集，绝不签发 native 停止证明。

`native_idle_before_cleanup` 等三处 idle 采集都在显式 finally 之前。共享队列 Cancelled 后触发 production runtime 的正常空闲清理；host 独立核 FGS/PID，最终关闭归档再只读核 native stage/stop key、plan、raw/receipt/file SHA。零块取消只算空前缀，不算非空前缀保全。

finally 先 dispose controller 阻止新事件，等待同一个缓存的播放 dispose Future，再等待已进入的播放事件回调及 `flushPlaybackProgress()`，随后关闭 Rust 会话；`closeSession()` 成功后才标 `session_closed=true`，全部 cleanup 回执返回后才发布 `terminal=true`。事件回调只跟踪实际 Future，不改变业务执行顺序。关闭或排空失败保留 errors，不能把档案当成正常关闭快照。显式 finally 停服务不能补成“自动退出通过”。

8 分钟 watchdog 是后续循环可检查的过期标记，不能中断一个永不返回的原生或 IO Future；主机期限也不是取消或退出证明。若挂起，保留失败/未关闭状态，不用并发清理或超时返回冒充底层已退出。

Profile 的少量 PSS/RSS 采样不是 Release 峰值，也不把未知数值补零。没有扬声器停音精度或真实 ASR 语义质量结论。现有 MPEG4 模拟器 backend 失败档案保留，不据此声称 Android 通用不支持该 codec。
