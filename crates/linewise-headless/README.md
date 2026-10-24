# 本地 JSON-RPC 入口

`linewise-headless --db <SQLite路径> --script <JSONL路径>` 按行读取 JSON-RPC 2.0 并按行返回结果；省略 `--script` 时从标准输入读取。业务命令使用共享 app/bootstrap 后台队列，启动不加载模型、不下载、不探测外部服务。每个数据库由一个持有操作系统文件锁的 worker 顺序处理；第二个处理进程不能抢占活跃 worker。

服务配置可用 `--config <配置JSON>`；其中仅存凭据引用，凭据由进程环境解析。开发测试可显式用 `--replay <响应数组JSON>`，与真实配置互斥；离线响应不计为真实服务验收。

当前已发布客户端以云制课为主；本 schema20 独立整合树尚未安装，本机原生能力仍属下一版独立验收，见 [整合记录](../../validation/tasks/native-integration-20261020.md)。用户运行不需要 Python；下列原生入口存在不等于自然模型或最终安装包已通过。

| method | params | 共用实现 |
|---|---|---|
| `process_subtitle` | `ProcessSubtitleRequest` | app 字幕解析、分组与持久化 |
| `process_text` | `ProcessTextRequest`，字节正文 | 队列 `text_memory`；保持原字节和音频身份，无对齐器时保存真实阅读稿 |
| `process_native_text_file` | `{request: TextFileRequest, config: NativeCtcConfig}` | 原生 TXT 对齐，使用已配置文字服务划句 |
| `process_offline_native_text_file` | `{request: TextFileRequest, config: NativeCtcConfig}` | Windows 英文原文原声、本地划句，不调用文字服务或翻译；共用原生对齐及阅读稿降级 |
| `process_text_file` | `{request: TextFileRequest, config: CtcAlignmentConfig或null}` | 兼容旧身份／原件重放及阅读稿导入；旧 Python 配置不再执行推理 |
| `process_audio` | `{request: AudioFileRequest, config: WhisperConfig}` | bootstrap 抽轨、本地 ASR、原件录制及分组 |
| `import_local_transcript` | `LocalTranscriptRequest` | bootstrap 验证已落盘原件、音频和模型身份后导入 |
| `attach_audio` | `AttachAudioRequest` | bootstrap 自持媒体复制、静音渲染和校验 |
| `prepare_course` | `PrepareCourseRequest` | app 重写、规则锁、独立核对和翻译 |
| `get_material` | `{material_id}` | app 材料查询 |
| `events_since` | `{seq}` | 独立事件读取端；无须等待活跃任务释放 App |
| `workspace_command` | 类型化 WorkspaceCommand 或下列 `queue_*` JSON | 课程/学习/复习/进度/播放及后台队列共享命令 |

上述处理方法（含 `process_native_text_file` 与兼容方法）均先进入同一持久队列，再等待结果；成功时仍直接返回原业务 JSON，现有脚本无需改成任务状态解析。内存 `process_text` 保留原请求的字节正文、音频路径/哈希/时长身份；旧入口没有对齐器时仍保存阅读稿，不读取音频或制造词戳，不转换为文件导入。

交互调用可用 `workspace_command` 的队列命令：

| 命令 | 参数 | 返回 |
|---|---|---|
| `queue_submit` | `{command: ProcessingCommand, now_ms, display_name?, default_display_name?}` | 持久接收回执，立即返回，不等待识别/服务响应 |
| `queue_snapshot` | `{}` | 无正文/结果的任务状态摘要及排队数 |
| `queue_get` | `{request_id}` | 单任务状态与完成结果；不存在为 null |
| `queue_alignment_review` | `{request_id}` | 只读已保存的完整词报告及句界候选，不等 App 处理锁，不发新任务 |
| `queue_cancel` | `{request_id, expected_revision}` | 取消收条；活跃任务先等待实际工序停止 |
| `queue_resume` | `{request_id, expected_revision}` | 显式恢复原任务；未知派发仍由原有审计决定是否可重试 |

例如提交内存文本阅读稿后，继续在同一标准输入流查询状态：

```json
{"jsonrpc":"2.0","id":10,"method":"workspace_command","params":{"queue_submit":{"command":{"text":{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000000090","source":[72,101,108,108,111,46],"language":"en","audio_path":null,"audio_hash":null,"audio_duration_ms":null}}},"now_ms":1792195200000}}}
{"jsonrpc":"2.0","id":11,"method":"workspace_command","params":{"queue_snapshot":{}}}
{"jsonrpc":"2.0","id":12,"method":"workspace_command","params":{"queue_get":{"request_id":"019a0000-0000-7000-8000-000000000090"}}}
```

默认文件名可用 `default_display_name` 展示元数据传入；用户自定义名称用 `display_name`，二者互斥，不属于 `command` 或其业务身份。共享Rust在受理事务中分配 `Lecture.mp4`、`Lecture1.mp4`、`Lecture2.mp4`；同UUID重放保原分配名。任务已有名称优先于课程名称，无任务名称的历史记录才回退课程名。

`queue_submit` 在所需文件已复制、校验并封存后才确认接收；回执不表示业务已经完成。标准输入关闭会停止并加入 worker，未开始的队列仍保存在数据库中，不承诺自动排空；重启后中断任务须显式恢复。要按顺序等待全部完成的批处理继续使用原有方法。队列命令的未知字段和未知 `queue_*` 名称会报错，不回落到另一套 App 实现。设置服务变更和旧 UUID 的派发权限仍由共用身份及执行审计约束。

英文 TXT 完全离线使用显式新方法，或对应的 `queue_submit.command.offline_native_text_file`。本地规则保留完整原文，不翻译、不清洗。可在新任务配置中加 `evaluation: "complete_words_v1"`，使同一次原生对齐附带完整词证据；省略仍保持原严格响应模式，旧任务不会自动升级策略。GUI新的本地英文选择会设置这一报告选项。

```json
{"jsonrpc":"2.0","id":30,"method":"process_offline_native_text_file","params":{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000000073","source_path":"course.txt","language":"en","audio_path":"course.wav"},"config":{"model_path":"models/ctc.onnx","job_root":"alignment-jobs","evaluation":"complete_words_v1"}}}
{"jsonrpc":"2.0","id":31,"method":"workspace_command","params":{"queue_alignment_review":{"request_id":"019a0000-0000-7000-8000-000000000073"}}}
```

查看返回 `status=available` 或 `not_available`，以及原报告/PCM/原文身份与候选投影；不存在完整报告不会重新执行模型。候选保留低分词及边界原因，`production_accepted` 和 `human_listening_performed` 均为 false，不是可采纳课程或试听证明。未知字段、非法UUID和坏原件均返回错误，不进行修补。缺音频或已知无模型时保留全文阅读稿，不发文字API。新试听与人工确认命令见下文；候选原投影的两个标记不因此改变。新增共享派生课程命令见下表；GUI入口及真实播放仍单独验收。

### 已保存候选的试听与确认（独立源码版）

以下命令仍通过同一 `workspace_command`。`binding` 必须逐字复用报告身份：`source_request_id`、`report_sha256`、`pcm_sha256`、`sentences_sha256`、`review_recipe`；原句数组摘要不是TXT文件摘要，PCM摘要是保存的原WAV文件摘要。

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| `queue_alignment_audition_open` | `{binding, sentence_index}` | `{binding,candidate,view}`；暂停定位的新临时会话，首次核原PCM |
| `queue_alignment_audition_select` | `{audition_id,sentence_index}` | 同一会话的新 `PlaybackView`，不重复读取全PCM |
| `queue_alignment_audition_intent` | `{audition_id,intent}` | 只允许既有 Snapshot/Play/Pause/Clock/Ended 投影 |
| `queue_alignment_audition_close` | `{audition_id}` | 幂等关闭内存会话，迟到回调不能重建 |
| `queue_confirm_alignment_timing` | `{request}` | 不可覆盖的 `SentenceTimingConfirmation` 收条 |
| `queue_create_alignment_course` | `{request}` | 原子保存的独立课程及 `TimingCoursePublicationReceipt` |

确认 `request` 包含新 UUIDv7 `request_id`、原 `binding`、`sentence_index`、候选精确 `start_ms/end_ms`、`decision: accept或reject`、`listened`、`now_ms`。Accept必须由用户明确已试听且候选可确认；Reject允许未试听。重试复用完整请求，改变决定须新UUID。它只记录决定，不创建课程，不提高词证据；当前同身份各句最新记录由 `queue_alignment_review.confirmations` 返回，按保存顺序而非用户时间选取。

生成请求为 `{request_id,binding,confirmation_request_ids,now_ms}`，使用新的UUIDv7并在失败后复用完整请求。共享Rust仅选当前明确接受的精确候选，结果含 `material_id`、完整 `request` 和 `plan`；`plan.source_sentence_count`、`complete_source_coverage` 区分节选与全文。该操作保留原阅读稿和原任务，原声直接复用已核PCM，禁用未核定词时间，不调用识别或文字服务。已成功请求重放不依赖当前模型/源文件或后来修改的确认；首次生成须原音频仍可用。

headless只返回共享播放投影，调用者仍需执行原生播放器命令；会话关闭本身不代替设备停止。缺原PCM时不能试听，但保存报告/确认和原阅读稿仍可读取。该批只有受控检查，未代签真实试听；派生课程的共享保存/重放已受控验证，未代签GUI或真实播放。

原有文字服务＋原生 TXT 对齐示例（已有原文、PCM WAV 和显式导入的 OMP ONNX 模型）：

```json
{"jsonrpc":"2.0","id":20,"method":"process_native_text_file","params":{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000000071","source_path":"course.txt","language":"en","audio_path":"course.wav"},"config":{"model_path":"models/ctc.onnx","job_root":"alignment-jobs"}}}
```

需要立即取得排队回执时，Flutter／FFI 与 headless 共用以下命令；它与上例是两种调用方式，勿为同一次任务重复提交或更换命令类型：

```json
{"jsonrpc":"2.0","id":21,"method":"workspace_command","params":{"queue_submit":{"command":{"native_text_file":{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000000072","source_path":"course.txt","language":"en","audio_path":"course.wav"},"config":{"model_path":"models/ctc.onnx","job_root":"alignment-jobs"}}},"now_ms":1792500000000}}}
```

`NativeCtcConfig` 可选 `acoustic`（`model_path` 指向 Silero ONNX）及 `decode`。缺模型或无可靠时间证据时按实际原因保存阅读稿，不造词戳；未知执行结果仍保留为待处理，不能当作成功降级。新原生任务不接受 `python_executable`，也不继承旧模型身份。

旧 `process_text_file`／FFI `processText` 保持原命令、配置及 UUID 身份用于历史兼容，不自动转成 `native_text_file`。旧对齐 provider 只解码已保存原件，新推理返回 `NotSent`，不会启动 Python；兼容读取仍须通过原始输入与身份核验。`config=null` 的纯文本阅读稿导入仍合法，例如：

```json
{"jsonrpc":"2.0","id":1,"method":"process_text_file","params":{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000000070","source_path":"course.txt","language":"en","audio_path":null},"config":null}}
```

写请求必须在发送前保存 UUID v7，重试沿用原 UUID；内容哈希与原件任务另作业务去重。配置和请求均从严解析，未知字段拒绝。原件未知结果不能由入口自动重发。文件路径只用于显式业务动作，本入口不执行传入的任意 shell 文本；本地运行时路径和模型由使用者明确配置。

验收用例：`cargo test -p linewise-headless --offline` 实际启动独立进程、写 SQLite、读取 Unicode TXT、处理有样本的 PCM WAV，删除外部原音频后重启重放，验证自持文件和响应仍相同；另覆盖未知配置与非法请求不加载模型。`queue_stdin` 用仅本机的延迟 HTTP 夹具，在保持服务响应未返回时验证提交回执、事件读取、队列状态和后续任务取消均可返回，并核对旧方法重放原结果；`text_memory` 核对内存 TXT 音频身份及阅读稿原文。该回归没有运行真实 Whisper/CTC 模型，也不证明 Android JNI 受本入口队列控制；模型完整链与跨三个壳事件一致性仍分别验收。

文件恢复：共享 bootstrap 现先持久接收请求，再分块复制输入至数据库旁的自持目录，核对 SHA256 后封存输入清单；未完成重试使用同一快照，完成 UUID 在读取源文件或模型前返回原响应。TXT、本地 ASR、PCM 和已落盘原件导入共用该协议，`attach_audio` 保留原有前置重放。独立进程回归同时删除 TXT 和外部音频后重启重放；bootstrap 另有真实 kill 后删除源文件、未知派发不重发的回归。业务去重与请求 UUID 仍为两层。旧版无接收记录的已完成请求须先恢复原输入证明业务指纹；旧版未完成派发不能靠新路径猜测恢复。非法 UUID 在 IO 前拒绝；自持输入目录属于工作区恢复数据，不能仅复制 SQLite 而丢弃该目录。
