# Android 原生阶段与共享处理队列实施方案

2026-10-17。**分阶段实施方案；完整 Android 接线尚未验收。** core/SQLite 第一批见 storage/NATIVE_STAGE.md；私有同步 JVM 传输见 ffi/NATIVE_JVM.md。本文依据当前代码及产品 06 §10.5、09 §7；不新增账号、云端、付费服务、启动模型下载或初始化推理。

## 1. 当前缺口和实施目标

`apps/linewise_app/lib/src/workspace/platform.dart` 的 Android `import_audio` 先调用 Kotlin decode/transcribe，最后才调用 Rust `import_local_transcript`。现有持久队列只串行最后一段，不能证明整条导入至多一个 active，也不能从原始输入恢复前面的原生步骤。

`MainActivity.kt` 的 `cancel` 只设置 AtomicBoolean 并立即返回；`onDestroy` 的 `shutdownNow()` 也不等待实际任务退出。这两者均不是 JNI 已停止的证据。当前 `LocalWhisper.kt` 在 JNI 已返回完整原始 JSON 后仍可因取消标记抛异常，丢弃这份完整响应，需随实施修正。

目标：Rust 先接收完整用户命令、封存原件并认领唯一 job，再决定是否解码、识别或继续分组。Dart 只传输命令；Kotlin/JNI 只执行已获许可的本机 IO。所有阶段属于同一 request_id、worker 任期和 job generation。原生步骤结束并交回可信停止证明前，Rust 不释放活动槽或 OS worker 锁。

## 2. 最小模块边界

- `core::native_stage`：纯 DTO、阶段状态和迁移校验；不做 JNI、线程或文件 IO，不扩充冻结的 `Stage` 八值。Decode/Transcribe 是本机阶段种类，和外层 TaskLifecycle 分开。
- `core::ports::NativeStageRepo`、SQLite 只增迁移：持久记录许可、认领、取消请求、原件引用及实际停止收条。它不修改旧 provider checkpoint 或给旧任务补造派发证明。
- `bootstrap::native_stage`：`NativeStagePort` 与共享 driver；由组合根注入 Android 实现，测试注入受控本机夹具。Dart/输入 payload 无权声明 LocalReadOnly。
- `bootstrap::processing_queue/processing_runtime`：新 Android 原源文件命令先入既有 FIFO；worker 内执行 NativeStagePort，不再由调用制课前的 Dart 链独自执行。独立 stage reader/control 不等待长 App 锁。
- Android `NativeStageBroker`：持有 Executor、实际 Future、取消标记和运行时实例，复用 `LocalMediaDecoder`/`LocalWhisper`。MainActivity 只转发，不再拥有处理任务生命周期。
- FFI 和 `platform.dart`：严格类型 JSON 的薄传输，不解释正文/词戳，不构建第二套队列，不选择下一工序。

建议内部端口：

```rust
// 设计签名；错误、证明及字段的最终 Rust 类型尚未落代码。
trait NativeStagePort: Send + Sync {
    async fn execute(&self, request: NativeStageRequest,
                     control: NativeStageControl)
        -> Result<NativeStageOutcome, NativeStageError>;
    async fn request_cancel(&self, key: &NativeStageKey)
        -> Result<(), NativeStageError>;
    async fn drain(&self, session: &NativeBrokerSession)
        -> Result<NativeStopProof, NativeStageError>;
}
```

`NativeStageKey` 至少绑定 request_id、worker owner/term、job generation、stage_id、stage attempt、stage request_hash、native broker session nonce。`stage_id` 由逻辑输入/模型/阶段身份形成；临时目录、代次不进入既有业务 processing fingerprint。attempt 只表示新的本机运行尝试，不替换用户 UUID。

`NativeStageRequest` 是 Decode/Transcribe 严格枚举：输入只能是 Rust 接收的自持文件；目标路径由 Rust 在当前 attempt 目录以 create_new 预留；包含已核验的源摘要、模型引用/摘要及语言。Native 不接受 Dart 自定目标覆盖原件或替换请求身份。

`NativeStageOutcome` 区分完整原件与无完整响应的真实停止。`NativeStopProof` 是可信 adapter 内部构造的证明类型，**不能通过公开 JSON 的 `stopped: true` 反序列化得到**。

## 3. 传输选择与可信回执

实现选择已改为**私有同步 JNI 直连**：Rust 唯一 worker 通过已注册的 JavaVM/GlobalRef 调用 Kotlin 单例，Kotlin 在同一调用栈执行解码或识别。不另建 Kotlin Executor，不用 Dart mailbox、FRB 反向回调或公开 `native_stage_complete`。这样关闭可直接等待整个本机调用栈及两侧取消 watcher 返回；初稿的 JSON mailbox 候选不实现。

JNI 仅传输 `{version:1,stage_key_json:<Rust生成的原串>,record:<完整许可>}`。同一原串用于取消、重复交付和释放；Kotlin 不复制身份生成规则。worker 与取消线程分别 attach 并管理局部引用，不能共享 JNIEnv；长调用期间不持注册 mutex。Activity 只负责 applicationContext/类注册，不拥有执行线程，也不在销毁时替换活动 bridge。

执行许可必须由 Rust 在阶段 intent 持久化后签发，并再次验证同一 active job/generation、未取消、未关闭。重复交付只连接同一 NativeJobRecord，不能再次运行 JNI。取消墓碑覆盖取消先于执行登记的窗口；只有调用返回、Rust 转发 watcher 也 join 后才允许清理该记录，避免永久保留所有任务或丢掉迟到取消。

**JNI 返回或异常本身不是停止证明。** 可信 Kotlin wrapper 必须在完整 raw 先保全、实际调用退出、decoder 资源释放及 LocalWhisper watcher join 成功后返回明确的清理收条。JavaException、线程 attach 失败或清理异常是未知，Rust 不打印异常正文，也不据此签 NativeStopProof；已有精确输出上的完整原件仍须核验保存。没有交出且已关闭派发门的许可，需要独立可信未执行/回收证明，不能假称实际运行后退出。

公开队列 JSON 只控制原处理任务，不具备制造停止证明的入口。前台服务的可见启动许可仍是独立平台条件，须在开始本机处理前确认；服务可能被拒绝或被系统终止，不承诺保活。当前同步传输的宿主 JVM 验证与 Android 交叉编译检查不能替代实际 Kotlin runner、前台服务或完整 APK 接线。

## 4. 同一 job 的执行链与原件纪律

1. 新 `AndroidAudioSource` 命令保存 UUID，封存原视频/压缩音频，绑定语义服务身份和本机模型引用；模型不重复复制，不做启动下载。显式请求期间核验模型摘要，实际使用前再次拒绝被替换的模型。
2. worker 认领唯一活动 job，申请 Decode 许可。Native decoder 只读取自持原件，输出本代次预留文件；Rust 重新检查 WAV、真实时长、摘要，持久记录派生产物后才允许 ASR。视频始终留在本机。
3. 用相同 source/PCM/model 身份构造现有 `ProcessAudioRequest`，复用 App `process_audio`、逻辑本机 path、分组/接缝/二切/SQLite 路径。Android `RawProvider` 的 identity 保持现有 `android-whisper-cpp-v1:{model_hash}`，其 send 通过 NativeStagePort 请求识别。
4. Native 收到完整 JSON 后，先写 attempt 私有 `.part`，flush+fsync、原子发布且不覆盖旧产物。即使取消已到，也应先保全这份**完整**原件；不在 Kotlin/Dart 解包。
5. Rust 核验路径归属、长度、SHA 和许可，持久保存不可变原件引用。RawProvider 返回相同 bytes，既有 executor 再将 raw/checkpoint 原子录制后，才调用 `parse_whisper_response`。取消只能阻止后续工序，不能丢弃已收到的完整响应。
6. 如果 JNI 因取消退出而没有完整响应，记录真实 StoppedNoResponse；不得把 `.part`、异常字符串或空 JSON 当作 ResponsePersisted。

原输入 manifest 一旦 sealed 就不可再增加新角色。PCM、识别 JSON 等运行期派生产物必须使用**独立的 native stage artifact 记录**，不能修改原 manifest 或重新接收成另一个 `import_local_transcript` envelope。

复用 `local_transcript` 的校验/RawProvider 解包实现时，应提取一个内部“已接收来源/已核验产物”的函数，或直接注入同等 Native ASR RawProvider。不要把新 Android 源命令再次套进公开 `LocalTranscriptRequest` 接收入口，否则同 UUID 的 envelope 会冲突。旧 LocalTranscript 完成结果/未知任务沿旧契约回放，不因新协议收费重做或重命名任务。

## 5. 取消与关闭握手

取消顺序：

1. Rust 先持久化原 job 的 cancel_requested，并封住新阶段许可。
2. stage controller 向原 broker session/同 stage key 发送取消；Kotlin 只设置该 NativeJobRecord 的标记并调用对应 JNI cancel。
3. `cancel requested` 可立即反馈 UI，但阶段仍在 Cancelling。`Future.cancel()`、`isCancelled`、设置 AtomicBoolean 或 `shutdownNow()` 都不足以证明实际退出。
4. 只有实际 runnable/native 调用返回，资源释放、watcher join 完成，可信 broker 才签发停止收条。Rust 可先保全完整 raw，再决定业务完成还是取消，并记录可证的本机 LocalCancelled。通道断开/读取失败是未知停止结果，不能按安全重试证明处理。

关闭顺序：

1. Runtime 进入 Draining（内部控制状态，不改冻结 TaskLifecycle），拒绝新接收/恢复/阶段许可，设置独立 shutdown signal。
2. 通知 broker 取消本机任务并等待真实 drain。期间保留独立 stage reader/回报通道，不能先清空其注册，否则 Native 无法交回停止证明。
3. 保留 JavaVM/GlobalRef 直到整个同步调用和取消转发线程 join。当前 FFI close 可保留防止新 open 的 session 互斥；JNI 执行与取消不得回头获取它，也不得持注册锁跨长调用。
4. 所有实际 Native Future 和本机资源退出、原件事实完成落盘后，worker 才返回并释放 OS 锁，最后销毁 broker/session。
5. UI/isolate 断开不等于停止。本机 drain 超时或回执丢失时，显示停止未确认并保留 worker 锁/后台协调器；不能按超时伪报成功并允许下一 job。必要的进程级终止属于操作系统真正杀进程，之后按崩溃恢复处理。

Android 09 §7 已要求前台服务与通知，因此 broker/处理所有者应移到服务生命周期，不能仍归 Activity。v1 保持 Rust worker、broker、JNI 在同一应用进程；Activity 重建不重建第二个执行器。前台服务超时/销毁回调不能在主线程等待长识别 join；回调记录取消并及时响应系统，后台 owner 仍等待真实退出，若系统终止则按 Interrupted 恢复。不能从前台 Activity 夹具推断后台保活完成。

## 6. 崩溃与恢复规则

- 新 owner 取得 OS 锁后，旧活动 job 成为 Interrupted；显式恢复仍沿原 UUID、原逻辑请求和原派发日志。
- 有完整 raw 且摘要/身份一致：只读复用，进入原 executor 回放，不再识别。旧代次 artifact 只能经恢复逻辑验证后读取，迟到旧 completion 不能直接推进新 generation。
- 只有 `.part` 或无可信完成收条：不声称已保存。不把重置 job id/target path 当作恢复。
- 本地 Decode/ASR 可在**实际停止或同进程已被系统杀死得到确认后**以新 attempt 运行，仍保留原 job/request，产物目录不覆盖。Activity 销毁、Dart 断线或获取了 Rust 锁本身，均不能在 Native 可能另活时替代停止证明。
- 后续 HTTP 分组/重写/核对/翻译若已发送且结果未知，继续沿原 task 查账/人工处理，不因本地阶段可重做而重新派发外部请求。
- 任意“raw 文件已经发布，但 Rust 确认消息丢失”的窗口，恢复先核验这份原件；停止和完成回执均必须可幂等重放。

## 7. 实施批次与验收

第一批：纯阶段 DTO/状态机、只增 stage 表和 CAS、受控 NativeStagePort 夹具，覆盖假停止、旧许可、重复交付、取消/完整原件、派生 manifest、关闭等待及 kill 窗口。尽量复用现有 processing_queue/worker/cancellation/独立 reader。

第二批：Android broker/私有证明通道、服务所有者和现有 decoder/whisper 适配；Dart 移除自编的 decode→transcribe→import 决策，改为转发。MainActivity 提供跳转/绑定，不再以 shutdownNow 声称停止。现有公开末段导入只保留已提交任务兼容。

第三批：完整 APK 与真实媒体验收：双导入只有一个 Native active；queued cancel 零调用；活 JNI 取消后确认退出才执行下一项；Activity 重建与 close/open 不双跑；原件完成前后 kill；识别完成后取消仍保全 JSON；旧代次回报被拒；源删除后恢复；后续 HTTP unknown 零重发。保留 RAM/耗时/真机/前台通知实际证据，不用 mock 宣称模型或后台能力已通过。

本方案没有新的必需产品问题：单 active、默认排队、重启恢复、前台服务、视频不上云及不捏造未知结果都已确定。传输/证明/阶段表是实现决策。此前队列容量阈值未定仍保持 None，不借本方案添加新默认数字。
