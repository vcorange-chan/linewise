# 共用 ASR 分块原件校验与游标推进

`ChunkCoordinator` 只操作已登记的本机计划和 SQLite 原件。平台模型会话、文件原子发布、实际退出、进程死亡及队列调度由各端口负责；它不启动推理，也不把有效前缀当作发送下一块的权限。

恢复逐块核对已接纳的连续摘要链、原件和语义，内存只持有一块；游标之后若已有 raw，`accept_pending` 先从原件解析并接纳，禁止调用方重复推理。`preserve_and_accept` 先保存 exact raw，再验证完整性、计划/窗口、语言、词戳和原 PCM 帧范围，最后才 CAS 推进。解析失败保留原件，不前移、不覆盖。取消后允许保存已经完成的块，下一次模型调用仍必须检查取消与执行权限。

Whisper 证据验证复用 `linewise-media::speech::parse_whisper_response`，不是另写字幕规则。响应时间为块内相对秒，先核对精确原帧长度，再加一次来源帧偏移；不裁掉越界证据，不把整任务 partial 当作完成块。静音块允许空 segments。cue ID 按 chunk/index 唯一编码，完整课程消费仍须复用统一组句和存储链。

当前 v1 envelope 仅用于共享层夹具，尚无模型 adapter 发布它；真实 session 接线前将以带原执行 key 与 response 摘要的单文件 v2 格式固化，避免双文件发布窗口。旧整体 Whisper 协议及已保存任务不迁移、不改身份。

本批 5 项实际 SQLite 回归通过，覆盖 44.1kHz 多声道原帧/尾块、小 manifest、原件已存而游标未推进的真正关闭重开、取消保全、静音、重复字段、错误语言/范围/完整性/计划/未知字段及不可覆盖坏原件。严格 Clippy 通过。不据此宣称真实 session、任意块 kill 后模型续推、Android FGS 或 4h 内存趋势已通过。
