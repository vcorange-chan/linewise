# 本地 JSON-RPC 入口

`linewise-headless --db <SQLite路径> --script <JSONL路径>` 按行读取 JSON-RPC 2.0 并按行返回结果；省略 `--script` 时从标准输入读取。业务命令使用与 Flutter 相同的 app/bootstrap，启动不加载模型、不下载、不探测外部服务。

服务配置可用 `--config <配置JSON>`；其中仅存凭据引用，凭据由进程环境解析。开发测试可显式用 `--replay <响应数组JSON>`，与真实配置互斥；离线响应不计为真实服务验收。

| method | params | 共用实现 |
|---|---|---|
| `process_subtitle` | `ProcessSubtitleRequest` | app 字幕解析、分组与持久化 |
| `process_text` | `ProcessTextRequest`，字节正文 | app；无对齐器时保存真实阅读稿 |
| `process_text_file` | `{request: TextFileRequest, config: CtcAlignmentConfig或null}` | bootstrap 本地文件/音频准备和 CTC 注入 |
| `process_audio` | `{request: AudioFileRequest, config: WhisperConfig}` | bootstrap 抽轨、本地 ASR、原件录制及分组 |
| `import_local_transcript` | `LocalTranscriptRequest` | bootstrap 验证已落盘原件、音频和模型身份后导入 |
| `attach_audio` | `AttachAudioRequest` | bootstrap 自持媒体复制、静音渲染和校验 |
| `prepare_course` | `PrepareCourseRequest` | app 重写、规则锁、独立核对和翻译 |
| `get_material` | `{material_id}` | app 材料查询 |
| `events_since` | `{seq}` | app 事件日志 |
| `workspace_command` | 类型化 WorkspaceCommand JSON | 课程/学习/复习/进度/播放等共享命令 |

文件 TXT 示例（不提供音频时降级阅读稿，不生成时间戳）：

```json
{"jsonrpc":"2.0","id":1,"method":"process_text_file","params":{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000000070","source_path":"course.txt","language":"en","audio_path":null},"config":null}}
```

写请求必须在发送前保存 UUID v7，重试沿用原 UUID；内容哈希与原件任务另作业务去重。配置和请求均从严解析，未知字段拒绝。原件未知结果不能由入口自动重发。文件路径只用于显式业务动作，本入口不执行传入的任意 shell 文本；本地运行时路径和模型由使用者明确配置。

验收：`cargo test -p linewise-headless --offline` 实际启动独立进程、写 SQLite、读取 Unicode TXT、处理有样本的 PCM WAV，删除外部原音频后重启重放，验证自持文件和响应仍相同；另覆盖未知配置与非法请求不加载模型。该回归没有运行真实 Whisper/CTC 模型，模型完整链与跨三个壳事件一致性仍分别验收。

文件恢复：共享 bootstrap 现先持久接收请求，再分块复制输入至数据库旁的自持目录，核对 SHA256 后封存输入清单；未完成重试使用同一快照，完成 UUID 在读取源文件或模型前返回原响应。TXT、本地 ASR、PCM 和已落盘原件导入共用该协议，`attach_audio` 保留原有前置重放。独立进程回归同时删除 TXT 和外部音频后重启重放；bootstrap 另有真实 kill 后删除源文件、未知派发不重发的回归。业务去重与请求 UUID 仍为两层。旧版无接收记录的已完成请求须先恢复原输入证明业务指纹；旧版未完成派发不能靠新路径猜测恢复。非法 UUID 在 IO 前拒绝；自持输入目录属于工作区恢复数据，不能仅复制 SQLite 而丢弃该目录。
