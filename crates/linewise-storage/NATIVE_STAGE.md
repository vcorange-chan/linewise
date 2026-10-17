# NativeStage 存储边界

2026-10-17。实施方案见 [bootstrap/NATIVE_STAGE_PLAN.md](../linewise-bootstrap/NATIVE_STAGE_PLAN.md)。本批仅实现 core DTO/状态机、`NativeStageRepo` 与 SQLite 0016；**未接 Android broker、JNI 私有停止通道、前台服务、FFI 或界面，不代表完整 Android 导入已排队或模型验收通过**。

- 原许可绑定 request UUID、worker owner/term、job generation、stage_id、attempt、request_hash 与 broker_session。同许可重复交付只回原记录；变更输入、旧代次或会话不能推进现任务。阶段哈希不改已有业务 fingerprint 或 provider task bytes。
- Decode/Transcribe 是独立类型，不增加冻结的外层 `Stage` 值。`NativeStageRequest` 使用 typed operation，拒绝未知字段。语言业务范围留给后续共用 bootstrap 校验；此处只校验非空、长度和控制字符。
- output_path 属于单 attempt，不进入 stage request_hash。后续 adapter 必须使用受控目录、canonical 路径校验、create_new 与不可覆盖原子发布；**storage 中的字符串相等/唯一检查不是文件系统安全证明**，不能防路径别名、硬链接或 symlink。可信 adapter 还须核验文件格式、大小、SHA 和真实模型。
- 派生 PCM/ASR 原件记录独立于 sealed 输入 manifest。Transcribe 完整 raw BLOB、SHA、不可变产物和 ArtifactPersisted 同一 SQLite 事务；语义解析发生在其后。Decode 不把 PCM 全文件放入 BLOB，只接受可信 adapter 已核验的自持文件描述。
- ArtifactPersisted 仍可能有活的 native Future。取消先提交外层 queue cancel，再调用阶段 cancel；已返回完整 raw 必须先保全，不能因取消丢弃。只有真实退出并完成资源/watcher join 后，可信内部 adapter 才可调用 `NativeStopProof::after_actual_exit`。
- `NativeStopProof` 私有字段且没有 Serialize/Deserialize；公开 JSON 不能产生 finish/stopped 权限。可反序列化的 `NativeStopReceipt` 仅用于读存档，不被 mutation API 接收。它表示已静止（quiescent），不表示每一阶段都实际运行过：真实退出、未派发回收、0017 追加的整个执行进程域死亡是三个独立证明入口。Rust 内部构造器是明确的可信断言，数据库无法替代 JNI 实际退出检查或平台进程存活核验。
- 0016 的全局未停止 native 唯一槽及 queue 触发器，阻止有许可但未确认退出时 complete/fail/cancel 收口或新代次 claim。尚未实际交付的许可也可能已经送达，所以不能凭“未收到 start”释放。可信 broker 必须撤销并真正回收该许可后再确认。
- 新 worker recover 只能标记 Interrupted，**获取 Rust OS 锁不证明 Native 已停止**。0016 基线没有死亡证明，旧无执行域绑定的 Interrupted 仍持槽明确阻断。0017 新增独立进程死亡证明及精确跨旧 owner 收口，见下节；没有平台确证时仍不自动重跑。同代次有真实 stop 且无完整产物时可用新 attempt/新 output_path；已有完整产物必须只读复用。
- get/list/raw 属于冷恢复边界，当前会核验完整 raw BLOB。未来 UI 高频状态应增加仅小元数据摘要，不能轮询这些方法读取长响应。

回归覆盖真实 SQLite 多连接 CAS、许可重放与身份冲突、受控本机线程未退出时持槽、取消保全 raw、完成业务事实不能跳过 stop、旧 owner/代次拒绝、重启 Interrupted 不重发、无响应真实停止后新 attempt、事务失败回滚、篡改拒绝、旧版本升级及严格 DTO 反序列化。测试使用受控线程，不以此宣称 JNI、模型、后台存活或手机性能完成。

## 未派发许可的可信回收

`NativePermitReclaimProof::after_dispatch_gate_closed_before_delivery(key)` 仅由可信 adapter 在同一派发门下确认“此许可从未交给 native/Future，且所有迟到派发也已被封住”后构造。它与 `NativeStopProof::after_actual_exit` 不可互换，二者均不能反序列化。取消标记、未收到 start ACK、JNI 不可用或异常都不是回收证明。

`NativeStageRepo::reclaim_unstarted(key,expected_revision,&proof)` 只接受当前 owner/term/job generation 的同一完整 key、精确 revision、Permitted 且无 artifact/raw/stop 的记录。Permitted 收到 cancel 时仍保留 Permitted，持久记录 cancel_requested，之后 mark_running 拒绝；可信关门证明可将其回收为既有 Stopped，并保留取消意图。Running、Cancelling、ArtifactPersisted、Interrupted、已 Stopped 全部拒绝回收；不将旧退出收条追认为未派发。

回收写入成功但 ACK 丢失时，通过 get 读取已 Stopped 的存档即可确认静止，无需重写证明来源。未派发回收不添加 schema 或更改旧 receipt JSON，也不改业务指纹。mark_running 成功后 adapter 必须进入同步 execute；其后无法确认交付/清理时保留槽并 drain，不能再使用 reclaim。

新增回归使用同一 Mutex 派发门与受控延迟发送线程，验证 cancel→mark_running 拒绝→关门回收后迟到执行数为0；另测回收/start 双连接 CAS 仅一路提交、错 key/旧代次/旧 attempt 拒绝、已有 raw 不丢失，以及两种证明的编译隔离。

## 0017 本机 ASR 检查点与执行域死亡

详见 [ASR_CHUNKS.md](ASR_CHUNKS.md)。`bind_execution_process` 在推理前绑定真实协调/runner 进程的 boot/PID/启动标记，原件出现后不能追认；Windows 仅 idle child handshake 可在 Running 绑定，不能用父进程冒充未知子进程。`NativeProcessDeathProof` 不可 JSON 反序列化或由退出证明转换，只由可信平台在核验整个原执行域确已死亡后构造。

`reconcile_process_death` 是唯一跨旧 owner 的停止收口：当前任期、旧完整 key/revision、Interrupted 的同 job generation、原绑定都必须匹配，死亡审计与 Stopped 同事务提交。故障保留全局槽，旧无绑定记录不能凭新 owner 补认。受控子进程实际 kill/wait、精确旧域/代次拒绝与注入事务故障回归通过；平台 OS 探针、Windows JobObject/Python worker 和 Android 真机块恢复尚须组合根实现和另行验收。
