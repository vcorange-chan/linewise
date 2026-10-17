# Android 实际取消 / kill 后原 UUID 分块续推：最短验证路线

2026-10-18，只读核对现有实现；本文件不是设备验收。未运行 Cargo、ADB、模型。05 范围播放包是另一项验证，不能追认为此项通过。

## 已有能力与边界

- 公开 `queue_get/cancel/resume` 已共享 CAS revision、FIFO、allowed_actions（`bootstrap/src/processing_api.rs`）；UI/诊断不得自己决定可重试。`Cancelled` 是终态，没有 Resume：**取消保全前缀**与**kill 后原 UUID Resume**分两份新工作区测试，不能强行复活取消行。
- `core/src/asr_chunks.rs` 固定原 PCM 的 30 秒整数帧窗口、模型/配方/语言/输入/原 UUID 身份。`storage/migrations/0017.sql` 保存不可替换 raw+receipt，accepted 后 cursor 连续推进。final 出现不等于 accepted。
- `bootstrap/src/asr_chunk_stage.rs` 每块先保全、校验/ACK，再调用下一块；close 后再收一次晚到 final。旧 Stopped 执行域的自描述 final 可恢复，receipt 保留旧 key。`tests/asr_chunk_stage.rs` 已有第二块取消保第一块、close 晚产物、final/DB gap 从下一帧续推等受控回归，未替代真机。
- Android Kotlin/C++ 与 Rust 同 App 进程；`ffi/src/android_audio_platform.rs::prove_old_exit` 校验 boot ID、旧 PID/start token，无法证明时不签死亡证明。`bootstrap/src/processing_queue.rs::set_native_platform` 在持新 worker 锁后记真实死亡，再允许原任务恢复；OS 锁单独不证明停止。
- `NativeChunkBroker.kt` / `LocalWhisperSession.kt` 已接受原 resume_start_frame，next 只接 Rust 许可的窗口。未知外部 Sent 无本机 plan 仍走原 Ambiguous，无整任务/云端重发例外。

## 当前诊断缺口（未补，不能直接拿短流程充数）

1. `tool/android_short_flow.dart` 现用不足 30 秒的短素材、只等阶段 `asr`，取消的是第二个 **Queued** 任务。`queue_get` 只有任务阶段，没有 accepted cursor；私有 final 文件也不能证明 cursor 已提交。因此它现在不能准确触发“第 1 块 accepted、第 2 块正在推理”。
2. 现 `/short-flow` 拒绝已有 DB，启动会创建新 UUID/新 SAF/新 fixture 端口。缺少**重开同工作区、保留原 UUID、原配置/服务身份与原端口**的显式诊断恢复分支。不能删 DB、新建任务或重跑导入冒充恢复。
3. 现平台没有可归档的逐次真实 `nextNative` 进入记录。只看最终 cursor 或两个 final 不足以独立证明“旧块没有再次推理”。需一个显式诊断观察点，记录 key/plan/window 的纯元数据，不记录正文/密钥，不作恢复授权。

最小补法：沿现 short-flow/host 增两种显式场景与同 run_id reopen；增加只读 chunk 元数据投影（App/共享查询装配，按原 request_id 定位父 task，再用 `journal_for_task(task_id)`，返回 plan/task ID、cursor、accepted 原件哈希、Native key/state，不返回 raw），而不是新队列/新 checkpoint。实际 Native next 观察点应在校验窗口之后、调用推理之前，事件含同 key 和整数 start/end；Dart/host 只能观测，不推进 cursor。若只读投影暂不实现，就只能做终态保全检查，不能声称命中了要求的活动窗口。

## 两份工作区、同一条公开业务链

输入用用户显式选定并核 hash 的至少 65–90 秒素材（至少三块），本机现成模型、固定配方/语言；不下载。复用公开 SAF → queue_audio → NativeAudioSource。提交前 UUID 已由 outbox 保存；fixture 语义 HTTP 是明确夹具，服务配置/端口与凭据引用持久记录用于原样重开。全程不修改 plan、SQL 状态或已封存输入。

### A. 活动取消，保全前缀

1. 新工作区保存原 UUID、plan、第一块 raw/hash/旧执行 key。等只读投影 `cursor.next_index >= 1`，再等真实 next 观察记录第 N 块已经进入（N>=2），此时用当前 revision 调公开 `queue_cancel`。
2. 等原任务从 Cancelling 收口；确认 native stage 全部 Stopped、有实际 stop receipt，foreground/native 资源已退出，后继任务不会在停止确认前启动。
3. 正常关闭后完整取证 DB+WAL（设备进程退出后再归档；不把运行中分别复制 DB/WAL 当一致快照）。核第一块 raw/receipt/accepted/cursor 未丢，N 之后无新 next。第 N 块如在取消竞态中完整晚发布，允许按原 key 保全；不强断言一定没有它，也不丢弃合法晚原件。
4. `Cancelled` 不出现 Resume；这条结果证明活动取消与前缀保留，不证明取消后继续。

### B. 实际进程 kill，原 UUID 续推

1. 独立新工作区，保存原 UUID 和原模型/服务/输入身份。等第一块 accepted、第二块真实 next 已进入；host 记录该观察点后对**本次 App**执行进程终止（可 `am force-stop`，明确这是整进程终止，不是取消 API），确认旧 PID 不存活。不能调用正常 close 来替代 kill。
2. 归档停机快照与已完整发布的 v2 finals，记录最大已完成 prefix。kill 与采样有竞态，允许 cursor 已前进或存在 final/ACK gap；以实际恢复校验后的 prefix 为准，不强写“恰好一块”。
3. 用显式 reopen 场景打开同 DB。恢复固定服务身份、注册实际 JNI/平台并核旧执行域死亡收条；未知存活核验必须保持阻断，不能删 native stage 或单凭新 worker 放行。队列应显示原 UUID Interrupted，随后仅在 allowed_actions 有 resume 时，用**最新 revision** 调公开 `queue_resume`。
4. 原 request_id/parent task/plan/source/model/recipe/语言不变；worker term、job generation、outer native attempt 更新，旧 chunk receipts 仍保留旧 provenance。新会话 load 的 resume_start_frame 与首个真实 next 的 start_frame 必须等于旧完整 prefix 的末帧（含合法 final/ACK gap 的补录）。新 attempt 不再调用 prefix 内任一窗口；有剩余块仍须重新加载模型，不重推 prefix 不代表免去模型常驻内存。
5. 等原 UUID Completed，核连续 cursor 到 total_frames、hash chain 与旧原件完全一致、旧 accepted raw 未替换、最终课程时轴/正文来自保存的 raw；关闭重开原 UUID再次回放，零新 Native next。

## 必留证据 / 安全负例

- 元数据事件：原 UUID、task/plan ID、job revision/generation、worker term、旧/新完整 Native key、process binding/死亡 receipt、逐次实际 next 窗口、prefix raw/receipt/chain hashes、resume ACK、终态及设备/源码/包 hash。原 raw 留私有归档，不在报告打印全文。
- 原 UUID 改输入或服务配置必须 Conflict，不能产生新 plan/next；恢复后不允许借新 UUID替代原任务。
- 外部未知请求负例继续复用既有 `processing_runtime.rs::ambiguous_is_manual_and_restart_resume_never_redispatches_the_unknown_task`，真机需另在明确 HTTP 夹具记录 request count：已发送无响应 → 原 UUID Resume 后仍同 task、零第二次发送。ASR 的 LocalReadOnly plan 续推不授权云端重试。
- 此路线覆盖短多块取消与 kill 恢复，不等于 4 小时内存趋势、模型峰值优化、真实语义质量或人工试听验收；这些单独报告。
