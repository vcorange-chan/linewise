# 本地 JSON-RPC 入口

`linewise-headless --db <SQLite路径> --script <JSONL路径>` 按行读取 JSON-RPC 2.0 并按行返回结果；省略 `--script` 时从标准输入读取。业务命令使用共享 app/bootstrap 后台队列，启动不加载模型、不下载、不探测外部服务。每个数据库由一个持有操作系统文件锁的 worker 顺序处理；第二个处理进程不能抢占活跃 worker。

服务配置可用 `--config <配置JSON>`；其中仅存凭据引用，凭据由进程环境解析。开发测试可显式用 `--replay <响应数组JSON>`，与真实配置互斥；离线响应不计为真实服务验收。

| method | params | 共用实现 |
|---|---|---|
| `process_subtitle` | `ProcessSubtitleRequest` | app 字幕解析、分组与持久化 |
| `process_text` | `ProcessTextRequest`，字节正文 | 队列 `text_memory`；保持原字节和音频身份，无对齐器时保存真实阅读稿 |
| `process_text_file` | `{request: TextFileRequest, config: CtcAlignmentConfig或null}` | bootstrap 本地文件/音频准备和 CTC 注入 |
| `process_audio` | `{request: AudioFileRequest, config: WhisperConfig}` | bootstrap 抽轨、本地 ASR、原件录制及分组 |
| `import_local_transcript` | `LocalTranscriptRequest` | bootstrap 验证已落盘原件、音频和模型身份后导入 |
| `attach_audio` | `AttachAudioRequest` | bootstrap 自持媒体复制、静音渲染和校验 |
| `prepare_course` | `PrepareCourseRequest` | app 重写、规则锁、独立核对和翻译 |
| `get_material` | `{material_id}` | app 材料查询 |
| `events_since` | `{seq}` | 独立事件读取端；无须等待活跃任务释放 App |
| `workspace_command` | 类型化 WorkspaceCommand 或下列 `queue_*` JSON | 课程/学习/复习/进度/播放及后台队列共享命令 |

原有 `process_subtitle`、`process_text`、`process_text_file`、`process_audio`、`import_local_transcript`、`prepare_course` 均先进入同一持久队列，再等待结果；成功时仍直接返回原业务 JSON，现有脚本无需改成任务状态解析。内存 `process_text` 保留原请求的字节正文、音频路径/哈希/时长身份；旧入口没有对齐器时仍保存阅读稿，不读取音频或制造词戳，不转换为文件导入。

交互调用可用 `workspace_command` 的队列命令：

| 命令 | 参数 | 返回 |
|---|---|---|
| `queue_submit` | `{command: ProcessingCommand, now_ms}` | 持久接收回执，立即返回，不等待识别/服务响应 |
| `queue_snapshot` | `{}` | 无正文/结果的任务状态摘要及排队数 |
| `queue_get` | `{request_id}` | 单任务状态与完成结果；不存在为 null |
| `queue_cancel` | `{request_id, expected_revision}` | 取消收条；活跃任务先等待实际工序停止 |
| `queue_resume` | `{request_id, expected_revision}` | 显式恢复原任务；未知派发仍由原有审计决定是否可重试 |

例如提交内存文本阅读稿后，继续在同一标准输入流查询状态：

```json
{"jsonrpc":"2.0","id":10,"method":"workspace_command","params":{"queue_submit":{"command":{"text":{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000000090","source":[72,101,108,108,111,46],"language":"en","audio_path":null,"audio_hash":null,"audio_duration_ms":null}}},"now_ms":1792195200000}}}
{"jsonrpc":"2.0","id":11,"method":"workspace_command","params":{"queue_snapshot":{}}}
{"jsonrpc":"2.0","id":12,"method":"workspace_command","params":{"queue_get":{"request_id":"019a0000-0000-7000-8000-000000000090"}}}
```

`queue_submit` 在所需文件已复制、校验并封存后才确认接收；回执不表示业务已经完成。标准输入关闭会停止并加入 worker，未开始的队列仍保存在数据库中，不承诺自动排空；重启后中断任务须显式恢复。要按顺序等待全部完成的批处理继续使用原有方法。队列命令的未知字段和未知 `queue_*` 名称会报错，不回落到另一套 App 实现。设置服务变更和旧 UUID 的派发权限仍由共用身份及执行审计约束。

文件 TXT 示例（不提供音频时降级阅读稿，不生成时间戳）：

```json
{"jsonrpc":"2.0","id":1,"method":"process_text_file","params":{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000000070","source_path":"course.txt","language":"en","audio_path":null},"config":null}}
```

写请求必须在发送前保存 UUID v7，重试沿用原 UUID；内容哈希与原件任务另作业务去重。配置和请求均从严解析，未知字段拒绝。原件未知结果不能由入口自动重发。文件路径只用于显式业务动作，本入口不执行传入的任意 shell 文本；本地运行时路径和模型由使用者明确配置。

验收用例：`cargo test -p linewise-headless --offline` 实际启动独立进程、写 SQLite、读取 Unicode TXT、处理有样本的 PCM WAV，删除外部原音频后重启重放，验证自持文件和响应仍相同；另覆盖未知配置与非法请求不加载模型。`queue_stdin` 用仅本机的延迟 HTTP 夹具，在保持服务响应未返回时验证提交回执、事件读取、队列状态和后续任务取消均可返回，并核对旧方法重放原结果；`text_memory` 核对内存 TXT 音频身份及阅读稿原文。该回归没有运行真实 Whisper/CTC 模型，也不证明 Android JNI 受本入口队列控制；模型完整链与跨三个壳事件一致性仍分别验收。

文件恢复：共享 bootstrap 现先持久接收请求，再分块复制输入至数据库旁的自持目录，核对 SHA256 后封存输入清单；未完成重试使用同一快照，完成 UUID 在读取源文件或模型前返回原响应。TXT、本地 ASR、PCM 和已落盘原件导入共用该协议，`attach_audio` 保留原有前置重放。独立进程回归同时删除 TXT 和外部音频后重启重放；bootstrap 另有真实 kill 后删除源文件、未知派发不重发的回归。业务去重与请求 UUID 仍为两层。旧版无接收记录的已完成请求须先恢复原输入证明业务指纹；旧版未完成派发不能靠新路径猜测恢复。非法 UUID 在 IO 前拒绝；自持输入目录属于工作区恢复数据，不能仅复制 SQLite 而丢弃该目录。
