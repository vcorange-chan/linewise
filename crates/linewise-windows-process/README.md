# Windows 本机进程所有权

此小 crate 隔离 WinAPI unsafe；`core`、`media`、`bootstrap` 的
`forbid(unsafe_code)` 不变。只有 Windows 导出平台接口；构造 `SpawnSpec`
不启动进程、模型或网络，`spawn_suspended` 明确创建但不运行用户代码。
未接默认 ASR 或任何公开 JSON 终止接口，不代表 Whisper、真实课件或 4h 通过。

## 组合根用法

1. 显式绝对 exe 路径构造 `SpawnSpec`，添加原样参数及可选工作目录。
   继承当前环境，不增加另一套环境/密钥配置；Debug 不打印参数。
2. `OwnedJobChild::spawn_suspended` 用 `PROC_THREAD_ATTRIBUTE_JOB_LIST`
   在 CreateProcess 同一动作中加入 KILL_ON_JOB_CLOSE job，并保持 primary
   thread suspended。没有“先 spawn、后 assign”孤儿窗口。
3. 读取真实 `identity()`，把 coordinator 与实际 child incarnation 先绑定
   原 NativeStage；**不可以 runner=self 代替尚未知的 Python 进程**。
4. 取得 stdin/stdout File；DB 绑定成功后显式 `resume()`，再握手/load。
   由上层做有界帧协议，stderr 指向 NUL，不记录模型正文。
5. 正常结束调用 `wait`，取消调用 `terminate_and_wait`；两者检查主进程
   已退出并等待该 job ActiveProcesses=0。上层仍须 join reader/watcher
   后才能构造 NativeStopProof。`try_wait` 仅查询主进程，不是全管线停止证明。

Job handle 不继承，HANDLE_LIST 只允许三个 stdio 句柄；不启动 shell，
UTF16 参数按 Windows CRT 规则处理空串、引号、尾反斜杠和 Unicode。
Drop 关闭唯一 job handle 并等待主进程，作为异常路径兜底，**不签任何证明**。
若正式 wait/查询失败，组合根须保持未知与原 OS worker 所有权，不能将
Drop 或 kill 请求作为可信 stop。等待 suspended child 自然退出会一直等待；
取消尚未 resume 的进程同样用 terminate_and_wait。

## 原 incarnation 核验

`capture_current_identity` 使用 GetProcessTimes 的创建 FILETIME；boot identity
使用动态解析 NtQuerySystemInformation 的 native class 90 BootIdentifier GUID。
仅接受成功状态、准确 32 字节布局和非空 GUID；无支持、访问失败或布局变化
均失败关闭。该 native class 不是稳定公开 Win32 契约，禁止退回“墙钟减 uptime”
或本次 worker 随机 UUID 伪装 boot；后续 OS 不支持时明确保留 Unknown。

`observe_incarnation` 返回 Alive、Dead(reason)、Unknown(issue)。PID0、格式
不规范、访问被拒绝都保持 Unknown；OpenProcess 的 INVALID_PARAMETER 还需
成功枚举完整 OS process snapshot 确认该 PID 缺失，不能单靠错误码判死。
相同 PID 若创建 FILETIME 不同，说明原 incarnation 不再存在，不能终止当前进程。

`verify_execution_domain_dead(old_key,stored_binding,terminate_matching_runner)`
仅供已取得真实 worker OS 锁的可信组合根，输入必须来自精确存档绑定：

- 先独立确认旧 coordinator 已死；活或未知时不会终止 runner。
- 只有必要且授权时，重新打开 runner HANDLE，并在**同一 HANDLE** 核验旧
  创建 FILETIME 后 TerminateProcess + 实际 wait，避免 PID 复用误杀。
- 不会终止当前调用进程；boot/PID/创建时间查询或 wait 出错都无证明。
- 只有整个已绑定域都确证死亡才返回 `Proven(Box<NativeProcessDeathProof>)`；
  其他情况返回 NotProven。读取 JSON/取得新任期/拿到锁不能代替此证明。

当前域模型是协调进程和单一模型 runner；Python worker 不应自行创建未登记
的外部执行域。存活 owner 的 wait 会等待其 job 全部进程；跨进程恢复时不能
把仅记录的两 PID 自动扩展为任意未知进程树的完整证明。

模型会话必须显式 `SpawnSpec::single_process_job()`：以
JOB_OBJECT_LIMIT_ACTIVE_PROCESS / ActiveProcessLimit=1 禁止额外进程。
`cancellation_handle()` 可克隆准确的主进程 HANDLE 作独立终止通知，但不持
Job HANDLE、不签proof。真正停止仍要 owner wait 和上层 reader/watcher join；
持有迟到取消句柄不会妨碍唯一 Job handle 关闭触发 kill-on-close。

## 已验证与边界

`spawn_suspended_tracked` 把 CreateProcess 之后的失败和原 suspended child 一起
返回；调用方必须保留该 owner 并实际 terminate/wait。出生身份查询失败不等于
未创建，Drop的kill/wait仍不是停止证明。未创建的错误才无 child。

`cargo test -p linewise-windows-process --all-features --offline`：3 单元 +
9 实际 Windows 进程测试通过；all-features/all-targets 严格 Clippy 通过。
受控 fixture 覆盖父进程在子 suspended 与 running 两窗口实际 kill/wait、
原子入 job 后没有遗留 child、真实创建身份、UTF8 管道/Unicode 参数、
真实受保护 System PID4 访问被拒仍 Unknown、活 owner 不动 runner，及
旧 owner 已死后仅终止匹配 runner 并 wait。

PID 复用防护使用真实旧创建 token 与当前 PID 的受控失配，验证现活进程
不被误杀；**没有声称强制 Windows 实际复用了某 PID**。未改用户进程权限、
未启动模型、未测机器重启/冬眠、未将本机测试移记 Android 或 4h 验收。

微软主源：[JOB_LIST 原子创建说明](https://devblogs.microsoft.com/oldnewthing/20230209-00/?p=107812)、
[UpdateProcThreadAttribute 的 HANDLE_LIST/JOB_LIST 与生命周期](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute)、
[OpenProcess 的访问拒绝](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-openprocess)、
[NtQuerySystemInformation 的动态兼容边界](https://learn.microsoft.com/en-us/windows/win32/api/winternl/nf-winternl-ntquerysysteminformation)。
