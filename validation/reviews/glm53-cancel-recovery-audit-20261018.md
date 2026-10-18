# 取消与恢复的跨层独立核对（GLM-5.3，2026-10-18）

- 固定源：`target/geek-notices-source-01` = commit `35a8c1b520c925e8b8e00c1d04c7904d714f3b1e`（git cat-file 核对）。只读；未改业务代码/依赖/旧证据；未运行 Cargo/Flutter/Gradle/模型/GUI/ADB；未读凭据。
- 方法：沿 Flutter 取消入口 → Rust 队列/阶段 → Windows worker / Android broker-JNI → 收尾，对照 storage/core/bootstrap 三层与测试；先看测试再定性。

## 实际读取文件与 SHA256（前 16 位，固定源内）

```
8476e46631bbe4da  crates/linewise-bootstrap/src/processing_queue.rs
5e7cbef713cc6d2a  crates/linewise-storage/src/processing_queue.rs
5ed6da4ff0ea26b0  crates/linewise-core/src/processing_queue.rs
e65af31ff9a3b127  crates/linewise-bootstrap/src/native_stage.rs
bbcd3e8766f7f1e5  crates/linewise-bootstrap/src/asr_chunk_stage.rs
132400e30505e479  crates/linewise-storage/src/asr_chunks.rs
233df7ef610845a4  crates/linewise-bootstrap/src/processing_api.rs
27258f8f2bf60e78  crates/linewise-bootstrap/src/processing_runtime.rs
3ba03183b584ed65  crates/linewise-bootstrap/src/windows_chunk_session.rs
81d4453b5fb23fbe  crates/linewise-windows-process/src/windows.rs
98e007b5e253b350  apps/linewise_app/lib/src/workspace/controller.dart
05c0a768b6c8022a  apps/linewise_app/lib/src/workspace/outbox.dart
951148cf3a5d2692  apps/linewise_app/lib/src/workspace/native_commands.dart
fc022013aa6a323d  crates/linewise-media/android/.../LocalSpeechCall.kt
1e772dd799769a92  crates/linewise-media/android/.../LocalWhisperSession.kt
3cd0be7762e5a3cc  crates/linewise-storage/tests/processing_queue.rs
```

---

## 确认问题 1（新发现，建议整改）：崩溃前已受理的取消，重启后既不能取消也不能自动收尾，且阻塞 FIFO 队列头

**位置**：`crates/linewise-core/src/processing_queue.rs:187-191`（动作投影）＋ `crates/linewise-storage/src/processing_queue.rs:246-248`（claim）、`:157`（first_unfinished）、`:520-546`（启动 Recover）＋ `crates/linewise-bootstrap/src/processing_api.rs:121-122`（UUID 重提拒绝）。

**最短事件顺序**：
1. 用户对 Active 任务点取消 → storage `cancel()` 置 `Cancelling`、`cancel_requested=true`（`processing_queue.rs(storage):667-697`，无业务结果时不终态化）；
2. worker 尚未 `settle_cancel` 时进程被 kill；
3. 重启 `recover()`：`Cancelling --Recover--> Interrupted`，`cancel_requested` 保留（storage `:540-546`）；
4. **冻结点**：`queue_allowed_actions` 因 `!facts.cancel_requested` 先行条件（core `:187`），**Cancel 永不投影**；唯一出口是 Resume（须 FIFO 头且 native 空闲，core `:193-198`）；
5. 若用户不点「继续」：`claim_next` 只认 `Queued`（storage `:551-566`），`first_unfinished` 把该任务钉在队头（`:157`，state NOT IN completed/cancelled），**其后所有排队任务永久不被认领**；同 UUID 重新提交被 `processing_api.rs:121` 拒绝；
6. 若用户点「继续」：claim 中 `if next.cancel_requested { state = Cancelling }`（storage `:246-248`）→ worker 执行即被 `can_start` 拦（`asr_chunk_stage.rs:163-170`）→ `settle_cancel` → Cancelled。绕一圈才落地用户早已表达的取消。

**预期/实际**：用户已明确取消的任务，重启后应可终态化（或系统自动收尾）；实际是必须对一个「我已取消」的任务手动按「继续」，否则队列无限期停摆。

**测试覆盖缺口**：`processing_queue.rs(tests):80-140` 的动作投影测试仅覆盖 `cancel_requested=false` 的 Interrupted（此时 Cancel 会投影）；`cancel_requested=true + Interrupted` 的组合无任何断言。`paused_head_blocks_fifo...`（:349）未覆盖此组合。

**建议（不代裁）**：两个方向二选一——① Interrupted+cancel_requested 时投影 Cancel（转移表已合法：`Interrupted+RequestCancel→Cancelled`，core `:242-244`），把 `!cancel_requested` 门槛改为「Active/Restoring/Cancelling 时不再重复投影」；② 启动 recover 时对 `cancel_requested=true` 且无存活 worker 的 Interrupted 任务自动走 `RequestCancel` 收尾。补测试：`cancel_requested=true` Interrupted 的 allowed_actions、FIFO 解阻塞。

---

## 确认问题 2（已知未修项在固定源仍在，非本轮新发现，但与实际取消体验直接相关）

**位置**：`apps/linewise_app/lib/src/workspace/native_commands.dart:36,54,127,131,133`。

一次 400ms 暂停确认超时（或确认窗内异常）后 `_pauseFailure ??=` 永久锁存，此后**所有** `run()` 在 `:54` 直接 throw——播放暂停/停止命令全线失效直到重启 App；`invalidate()` 只增 epoch 不清锁存。这是 Wave 4 的 W4-1，已列 GPT 整改清单（cpp L255 已修，此项未修），本轮固定源实证仍在。建议随取消主线的客户端收尾批次一并处理；缺回归测试（无任何针对「超时后后续命令仍可用」的断言）。

---

## 已有充分控制的场景（静态可证，防误报）

| 场景 | 控制点 | 证据 |
|---|---|---|
| 晚到完成 vs 取消 | storage `cancel`/`settle_cancel` 先查 `business_result`，有业务结果→Completed（取消不覆盖成功） | storage `processing_queue.rs:680-685,700-705` |
| 取消不串新任务 | 取消按 key+revision CAS；执行期 worker+generation 匹配；`accept_chunk` 只 CAS `asr_plans.revision`，**不**碰 job revision——长任务期间用户取消不会被 chunk 推进顶掉 | storage `:667-697,275-277`；`asr_chunks.rs:328-379` |
| 回执≠退出证明 | `NativeStageDriver::wait_for_exit` 只认实际退出；Windows `close()`=会话关闭+joined reader；取消/超时/传输失败**不**释放槽，同步 owner 持有到真退出 | `native_stage.rs:47-56,103`；`asr_chunk_stage.rs:355-358`；`windows_chunk_session.rs:223-247` |
| chunk 已发布未确认游标的间隙 | 退出后排空段补 `in_flight` 窗口的 `read_final→preserve_and_accept`；下轮 run 循环首查 `read_final`，已落盘 chunk 不重推 | `asr_chunk_stage.rs:277-285,366-380` |
| 旧执行域死亡 | 启动 Recover 拒绝回收当前活 term 的工作；permit 无投递证明要求 exact still-Permitted 行 | storage `:533-538`；`native_stage.rs:290-292` |
| 模型/输入变化 | `plan_matches` 绑 pcm.sha256+model.sha256+language；不符→InvalidEvidence，不沿用旧计划 | `asr_chunk_stage.rs:176-181` |
| 外部 Ambiguous 不借本机续推 | `FreshLocalDispatchProof` 无 Deserialize、只由受信 adapter 构造；云任务不获 chunk 恢复权限 | `native_stage.rs:36-40`；`asr_chunks.rs:178-231` |
| 客户端收尾：成功不被清理失败覆盖 | `finish()` 先 `_known` 记忆→收据落盘（失败抛 `OutboxReceiptNotSaved` 不丢响应）→清理（失败抛 `OutboxCleanupPending`，响应仍已完成态，不变成重试邀约） | `outbox.dart:194-243` |
| 关闭/切工作区后旧响应写新状态 | outbox 全程按 `request.id` + `_same` 身份校验，异 id/异内容显式 FormatException；controller `_disposed||closing` 门 | `outbox.dart:171-179`；`controller.dart:314-317` |
| Android 晚取消保留 + watcher join | `runValueWithLifecycle`：完整 native 返回 `body().also(onValue)` 先保全；finally 必 join watcher，中断不丢响应；`NativeServiceStopReceiptsTest`/`LocalSpeechCallTest` 回归在 | `LocalSpeechCall.kt:26-61`；tests 目录实证 |

## 静态可证 vs 缺实际运行证据

- **静态可证**：上表全部＋确认问题 1/2 的代码路径与测试缺口。
- **仍需真机/GUI 确认**（本轮未运行）：①GUI 上取消→Cancelling→实际停止→重启→Interrupted 的可见按钮与文案（问题 1 的用户可见面）；②Windows 真实 Python worker 挂死时 `wait_for_exit` 的实际阻塞时长（设计上无超时，取消生效上限≈单个 30s chunk 的推理时长，需实测确认 UI 提示足够）；③Android Activity 重建后 outbox 收据目录在真实存储上的重扫行为。`validation/windows-shutdown-asr-serialization-20261018-01.json` 只覆盖其声明的关机序列化范围，不覆盖上述①③。

## 新增文件

- 本报告 `validation/reviews/glm53-cancel-recovery-audit-20261018.md`（无其他新增）。

## 实际执行过的检查

固定源内只读：grep/sed 定位＋精读上述 16 文件相关段；`git cat-file -t/log` 核对固定源 commit；`sha256sum` 记录读取文件指纹；对照 `crates/linewise-storage/tests/processing_queue.rs` 与 `crates/linewise-media/android/tests/` 的既有回归。未做任何写操作（除本报告）。

## 建议 Codex 后续（不代执行）

1. 问题 1 的最小修：core `queue_allowed_actions` 的取消门槛分状态化＋storage/core 各补一测（静态可写，无需 SDK）。
2. W4-1 锁存清除策略（`invalidate()` 时清 `_pauseFailure` 或按 epoch 隔离）＋回归。
3. 真机清单①③排入既有 GUI/Android 验收轮次。
