# 共用 ASR 分块原件校验与游标推进

`ChunkCoordinator` 只操作已登记的本机计划和 SQLite 原件。平台模型会话、文件原子发布、实际退出、进程死亡及队列调度由各端口负责；它不启动推理，也不把有效前缀当作发送下一块的权限。

恢复逐块核对已接纳的连续摘要链、原件和语义，内存只持有一块；游标之后若已有 raw，`accept_pending` 先从原件解析并接纳，禁止调用方重复推理。`preserve_and_accept` 先保存 exact raw，再验证完整性、计划/窗口、语言、词戳和原 PCM 帧范围，最后才 CAS 推进。解析失败保留原件，不前移、不覆盖。取消后允许保存已经完成的块，下一次模型调用仍必须检查取消与执行权限。

Whisper 证据验证复用 `linewise-media::speech::parse_whisper_response`，不是另写字幕规则。响应时间为块内相对秒，先核对精确原帧长度，再加一次来源帧偏移；不裁掉越界证据，不把整任务 partial 当作完成块。静音块允许空 segments。cue ID 按 chunk/index 唯一编码，完整课程消费仍须复用统一组句和存储链。

模型 session 的协议采用单文件 v2 envelope：version、plan_id、完整 execution 原许可 key、原帧 window、complete、response_sha256 和内嵌 exact response JSON。SHA 直接作用于 response 原 UTF-8 JSON 字节，不重排对象、不重编码后伪称原件；空白与重复字段亦保留供原解析器核验。共享层的早期 v1 夹具格式不作为模型协议。旧整体 Whisper 协议及已保存任务不迁移、不改身份。

原子发布的唯一 final 路径是原 attempt 中的 `chunk-000000.json` 等；完整身份和响应摘要都在这同一个文件中，不再需要第二份 sidecar 才能确认发布。`collect_stopped_final` 只在仓库确认旧执行 Stopped 且存在原执行域绑定之后，读取固定路径、验证 canonical 归属/有界长度/完整 metadata/hash；`.part` 被忽略，错误 final 保留并阻断，不能据此再推理“修复”。原件文件本身不能证明退出。新 owner 接纳旧 final 时，SQLite 收条的 execution 仍是旧来源 key。

本批 8 项实际 SQLite/文件回归通过，覆盖 44.1kHz 多声道原帧/尾块、小 manifest、原件已存而游标未推进的真正关闭重开、已发布 final 尚未入 DB 的恢复、旧执行未停止拒绝收集、原执行来源保留、partial 忽略、取消保全、静音、重复字段、exact JSON 摘要与错误语言/范围/完整性/计划/key/未知字段及不可覆盖坏原件。严格 Clippy 通过。不据此宣称真实 session、任意块 kill 后模型续推、Android FGS 或 4h 内存趋势已通过。
