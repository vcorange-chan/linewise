# 本机 A 类 ASR 块日志与进程死亡边界

本批是 core/storage 检查点基础，不是 Windows/Android 模型或 4 小时验收。
平台的 session、JobObject、存活核验与实体设备链另由组合根接入。云 ASR
和任何外部付费请求的未知结果均不因本日志获得重发权限。

## 原件、游标与身份

`AsrChunkPlan` 绑定原 UUID、原 provider task/request hash、PCM 内容、模型、
引擎/重采样/解码配方、语言、原采样率/声道数与整段帧数。固定 30 秒的
原 PCM 半开帧范围，不累加四舍五入后的毫秒。最后一块只覆盖剩余帧。
上下文配方 v1 明确 Independent；跨块 token carry 将来必须保存真实状态，
不能从显示字幕推测。不同内容、模型或配方不得沿原 UUID 覆盖计划。

可信 Executor 仅在 `previous.is_none()` 且第一次 Sent 和 attempt-1 Intent
均已持久化时构造 `FreshLocalDispatchProof`。证明不能反序列化，也不能由
旧 Sent 日志追补。`begin_plan` 在同事务中核验这些事实、原 key 和当前
Permitted 许可后创建计划；它本身不创建 checkpoint、Intent 或模型发送证据。
崩溃在 Intent 与计划之间时仍保守 Ambiguous。既有同计划只读回放不授予
新执行权限，旧无计划任务继续原执行器规则，已保存完整响应仍按原契约回放。

每块 `preserve_raw` 同事务保存完整 raw、SHA 和不可变原件收条，然后才能
解析、构造 `ValidatedChunkProof` 并 CAS 推进连续游标。未解析原件、缺块、
错误代次或篡改收条不能推进。ACK 丢失时读取原件后重解析，不重跑推理。
取消后允许保存并接纳已经返回的完整块；前缀可查，但不伪装完整课程，且
不能由接纳原件推断可以启动下一块。

`journal_for_task` 直接查原任务的已保存配方，不依赖升级后的二进制重算旧配方
哈希。若完整 final 文件已发布而 SQLite ACK 尚未提交，组合根先
确认原 outer 已 Stopped，再核验旧 attempt 固定 canonical 路径、v2 单文件内的
完整原 key、plan/window/complete、长度和 exact response 摘要，调用
`preserve_recovered_raw(current_key,source_key,...)`。身份和摘要内嵌同一原子 final，
不依赖第二个 sidecar 的发布窗口。仓库要求
旧源同 UUID/输入/模型/语言、原进程域绑定和 Stopped；新 owner 仅授权接纳，
收条的 execution 仍为旧 key。Running/Interrupted 源不允许收，`.part` 或
缺少完整内嵌 metadata 的文件只保全不认可。数据库已有 raw 时直接读取，不换来源。

摘要链每次只哈希当前原件及固定头，不重新拼接或重写全部前缀。完成时逐块
读取验证一次，内存上界为一块，生成仅含 plan/count/frame/head 的小 manifest。
manifest 不是退出证明，也不自动创建父任务 ResponsePersisted；组合根须在
同一原任务下完成既有 raw-first 保存，不可直接把 manifest 当旧 Whisper JSON。
普通游标/摘要读取不读全部 raw；恢复和最终消费必须验证原件，错误时保留
证据并停止，不回滚游标再推理“修复”坏块。

## 原生执行域与死亡证明

`NativeExecutionProcesses` 单独绑定协调进程与实际模型 runner 的 boot identity、
PID 和启动标记。Android 同进程实现二者必须完全一致；Windows runner 必须
是实际 Python 子进程，不得以 Rust 父进程代替。平台采集和核验才是可信边界，
storage 只检查精确绑定和摘要，不访问系统或声称数据库可判断存活。

绑定可在 Permitted，或真实 idle worker 已建立但尚未 load/infer 的 Running
阶段完成；要求精确 revision、无本 attempt 原件或块日志、无既有不同绑定。未绑定
就崩溃无法证明整个执行域，须保守阻断。首次完整块之前必须已绑定执行域。

恢复先得到真实 OS worker 锁并 recover 为 Interrupted。新 owner 与旧 owner
不同、获得锁、取消通知、超时、Activity 重建、JSON stopped 均不是死亡证明。
平台必须确认记录中的整个执行域已死：核验 boot 变化、旧 PID 确实不存在、
PID 被不同启动标记复用，或对同一 Windows 子进程实际终止并 wait 完成。
拒绝访问或无法查询均保持未知，不能按“不存在”处理。父进程死亡不能代替
Python 子进程死亡；Windows 仍需 JobObject kill-on-close 与实际退出核验。

`NativeProcessDeathProof` 与实际调用退出 `NativeStopProof`、未派发回收
`NativePermitReclaimProof` 为三个互不转换、不可反序列化的可信证明。
唯一跨旧 owner 的 `reconcile_process_death` 检查当前 worker 任期、旧精确
key/revision、队列 Interrupted 的同 generation、整个原绑定与证明完全相符，
同事务写独立死亡审计及 Stopped 收条。保留全部原件和取消意图，不改旧 task
hash，不把死亡写成 NotSent。没有证明时沿 0016 的全局活动槽继续阻断；
证明后仍需原 UUID 的正常恢复流程，不能绕过 FIFO 或擅自认领后项。

## 验收范围

仓库回归覆盖持久化窗口、连续游标、不可变收条、摘要链、取消保全和代次
隔离；可信证明的 compile-fail 防止 JSON 直接制造权限。受控本机进程测试
只验证该测试的实际 kill/wait，不等于 Android 平台存活探针或 Python session
已装配。真实模型需另测任意块边界 kill、块 N 取消、前缀推理次数不增加，
以及 4h 完整应用/子进程 RSS 趋势。模型常驻内存与本日志分块不混为一谈。
