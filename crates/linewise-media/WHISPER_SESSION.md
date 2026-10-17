# Windows 持久 ASR 块会话（底层 IO）

这是供共享 Rust chunk coordinator 消费的本机 IO，不新增 UI、业务重放、
云重试或公开 stop JSON。默认 `WhisperPythonRuntime` 旧整任务入口没有被替换。
`media` 继续 `forbid(unsafe_code)`，最小 WinAPI 留在 `linewise-windows-process`。

## 已确认的变化点和边界

- Windows / Android 各有模型执行 IO；计划、完整原件、游标 CAS、哈希链、
  UUID/模型/语言冲突及恢复权限只在 core/storage/bootstrap，不在 Python 重写。
- Flutter/headless/未来入口共用 Rust coordinator。此模块既不递增数据库游标，
  也不擅自开始下一块；只有上层确认原件已持久保存才可调用下一次 `next`。
- 本批不做模型下载、付费 API、账号、云任务未知结果重发、Whisper 上下文续接。
  每块独立 `condition_on_previous_text=False`，因此恢复不需要隐含 token 状态。

## 调用顺序

1. `WhisperChunkRuntime::new(WhisperChunkConfig)` 无 IO、进程、模型探测。
   显式配置 Python 绝对路径、本地 `.pt` 文件、1–4 CPU threads、
   `WhisperPythonPackages { whisper, torch, numpy }`，以及 `python_version`
   和 `python_machine`。包和解释器的**版本字符串本身**是配方输入，
   不能靠启动时自动探测悄悄更新配方。
2. `recipe_hash()` 绑定脚本完整字节、版本、架构、线程、CPU FP32、贪心温度0、
   词戳、无前文策略和重采样版本。上层的新 plan 使用此值；不改变旧 task bytes。
3. `prepare(record,plan,resume_start_frame)` 验证 plan / Transcribe 记录、
   PCM/模型长度和完整 SHA256，检查 PCM16 WAV 整数帧。源和模型用
   FILE_SHARE_READ 句柄锁定，直到实际 close，防止 hash 后改写/改名。
   只做每会话一次 hash，绝不逐块重复读整片/整模型。
4. 在原 attempt 目录不可覆盖发布内嵌脚本，以绝对 Python `-I -u` 启动；
   **原子入 KILL_ON_JOB_CLOSE job + CREATE_SUSPENDED**。
   job 强制 ACTIVE_PROCESS_LIMIT=1：Python 不可另起 FFmpeg / shell / 子模型。
   `identity()` 是实际 suspended Python incarnation，不是 coordinator=self。
5. 上层先持久绑定 coordinator + runner，随后调用 `load()`。
   Python 在该控制帧前只导入标准库；收到 load 后精确核对解释器/包版本，
   才 import NumPy/Torch/Whisper，从显式现存 `.pt` load 一次。
   不使用模型名、不调用 downloader、CLI、`whisper.load_audio` 或 FFmpeg。
6. `next(window, final_path)` 只接受当前授权的连续原 PCM 帧窗口和
   `chunk-NNNNNN.json` 固定同 attempt 路径。恢复可以从完整块边界开始，
   第一块未必是0；已存在 final 不覆盖、不再次推理。错误/丢 ACK 后 session
   被 poison，不能在同会话重发。恢复由上层核验旧停止证明/原件决定。
7. `cancel_handle()` 只持准确进程 HANDLE，可不等待 session mutex 发终止通知；
   不持 Job HANDLE、不签停止证明。`close()` 终止自有 job、真实 wait 主进程与
   ActiveProcesses=0，再释放控制接收器并 join reader。后者即使 ACK 洪泛堵在
   有界通道也能退出。返回 `SessionExit` 仅是低层事实；root 薄适配器还要 join
   自己的取消 watcher 才能构造 NativeStopProof。

`prepare` 返回的 `SessionPrepareFailure` 不等于未派发：
`has_pending_process()` 为真时仍持有真实 suspended child（例如出生身份查询
失败、管道/reader创建失败），必须保留错误对象直到 `cleanup()` 真实 terminate/
wait 成功。wait 失败返回 Uncertain 且仍保留句柄；不能通过丢弃错误对象猜停止。
`PrepareExit::NeverCreated` 只适用于在 CreateProcess 之前失败；
`ActuallyExited { exit_code }` 来自实际 wait，两者不是可反序列化stop证明。
普通 `spawn_suspended` 的兼容接口仍没有proof语义；本会话用新
`spawn_suspended_tracked` 接住所有 post-create 错误的所有权。

共享装配薄层 `bootstrap::windows_chunk_session::WindowsChunkSessionIo` 实现
`ChunkSessionIo`。`begin_execution` 在任何prepare前建立精确key及输入/输出绑定的
NoResources gate；不存在的key不能签stop。prepare失败也放进同一gate保留owner，
close在同锁中先明确关闭派发，再证实无资源或真实wait/join，最后签可信收条。
cancel只取独立cancel mutex/原进程HANDLE，不取阻塞next的session mutex；closed/
retired key不能重新打开。release清理所有资源并留compact retired key防同代次ABA。

`reader_failed=true` 表示已经 join 的 reader 遇到协议/IO错误，不表示还有活资源；
不能因此抹掉已验证进程死亡。无法 wait 的返回是 Uncertain，无停止事实。
Drop 的 kill/wait 仅是兜底，不代替必须保留 OS worker owner 的可信收口。

## 音频和原件

每次 `wave.setpos(start_frame)`，最多读取原素材30秒。PCM16多声道先以 float64
求平均再变 float32。非16kHz使用有版本的256相位 windowed-sinc（半径
ceil(16×max(1,source_rate/16000))，cutoff=.95×min(1,16000/source_rate)），
输出数为 floor(source_frames×16000/source_rate+.5)。每256输出帧临时矩阵，
只保留单块 mono/audio/model/result，不累积完整字幕前缀或整片谱图。
此配方与当前 C++ 的公式一致；两模型 backend 并不据此保证识别字节相同。

Whisper JSON 内时间仍是本块相对秒；只由 Rust validator 加原 PCM 帧偏移一次。
发布格式为 v2 单个自描述原件：

```text
version=2, plan_id, execution(原 NativeStageKey), window(原帧), complete=true,
response_sha256, response(原始 Whisper JSON)
```

响应只序列化一次，SHA256 对确切嵌入的 UTF8 JSON bytes。先 `.part` create_new，
完整写入、flush/fsync，再同目录 hard_link 原子 no-replace 到 final，最后删 part。
final 与元数据无两个发布之间的崩溃窗。失败保留 part/final；取消和缺 ACK 不删
已发布 final。Rust 在 SQLite 保存完整文件后才可解析/接受游标。
单块上限16MiB；控制帧128KiB，有界通道2项。控制 stdout 使用独立 fd，
模型/原生库 fd1 重定向 NUL；stderr 也丢弃，不输出正文/异常详情。

## 验证与尚未完成

- 平台 crate：3单元+9真实Windows进程测试，覆盖原子入Job/骤停父进程、
  真实出生身份、PID复用防误杀、访问未知保守、禁止孙进程和独立取消等待。
- 显式设置 `LINEWISE_CHUNK_TEST_PYTHON`，运行
  `cargo test -p linewise-media whisper_session::tests --offline -- --include-ignored --skip actual_installed`：
  6项受控会话测试（4项Python IPC默认ignored，纯构造/冲突及失败wait保留owner默认执行）。
  模型是明确的测试夹具，不是真实推理；覆盖
  suspended零执行、一次load、恢复游标、不覆盖final、已发布缺ACK取消保全、
  wrong-key拒绝、ACK泛滥/超限有界及真实process/reader退出。
- `python -I crates/linewise-media/tests/test_whisper_chunk_worker.py`：
  7项标准 unittest，测试进程注入 fake model，实际 NumPy 数值路径；
  覆盖原帧切窗、声道混合/16k重采样/DC/反走样、独立上下文、v2确切响应SHA、
  版本/重复字段/错窗口和不可覆盖发布。
- 沙箱对 Python temp 目录和 NTFS hard_link 会报 AccessDenied；正常权限同命令
  验证，不能当作代码通过或模型失败，亦不删掉 no-replace 规则迎合沙箱。
- 真实新worker短smoke已过：本机现存small.pt、约6.76秒英文，75.10秒；
  v2完整原件2171字节，严格重解析含hello及15个有效词戳，实际process/job wait +
  reader join。摘要与SHA见 [独立证据](validation/windows-whisper-session-20261017T144950Z.json)。
  这是本会话实际模型 IO，和上述fake模型协议测试分开；不是共用队列全链。
- 未验收：共享 coordinator 端到端 kill→续推、实际4h语音、
  长时内存趋势。分块不降低常驻模型权重；400MB优化目标不阻塞新checkpoint。

真实模型 smoke 独立为默认 ignored 的
`actual_installed_whisper_worker_preserves_v2_raw_word_evidence`：仅显式提供
`LINEWISE_CHUNK_PYTHON`、`LINEWISE_CHUNK_MODEL`、`LINEWISE_CHUNK_WAV`（<=30秒含hello）、
`LINEWISE_CHUNK_WHISPER_VERSION`、`LINEWISE_CHUNK_TORCH_VERSION`、
`LINEWISE_CHUNK_NUMPY_VERSION`、`LINEWISE_CHUNK_PYTHON_VERSION`、
`LINEWISE_CHUNK_MACHINE` 后，串行窗口运行
`cargo test -p linewise-media actual_installed_whisper_worker --offline -- --ignored --nocapture`。
它先保存实际 suspended incarnation，随后 load→单块→退出→保存原件后严格重解析；
没有数据库，不能冒称共用队列完整接线或 kill恢复验收。
