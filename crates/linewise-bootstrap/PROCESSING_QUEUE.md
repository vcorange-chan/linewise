# 共享持久队列接续

2026-10-17。本模块是传输入口共用的接收器与执行器，尚未替换 FFI、headless、Flutter 的全部旧处理入口，不能据此认定后台队列或六阶段完成。

## 边界

- core 保存任务状态与转换；SQLite 0014 保存 FIFO、单活动槽、CAS 代次及取消意图。provider 的任务日志仍独立，队列记录不能证明请求已发出、结果已保存或允许重发。
- bootstrap `QueueIngress` 在取得长 App 锁之前接收文件。TXT、原始媒体、PCM、原始识别响应沿旧入口同一 envelope 和角色封存；队列 payload 保留原请求路径，执行时读取自持副本。模型和运行时不复制进队列。
- `ProcessingWorker` 使用仓库自身实际数据库派生的 OS 文件锁，不接受调用方指定另一把锁。worker 同步执行一条任务直到本地子过程退出，之后才释放执行槽；不使用 TTL 抢占活 worker。
- 崩溃后旧活动任务成为 Interrupted；用户明确恢复原任务才能进入 Restoring。不跳过 AwaitingRetry/NeedsManual 队首，不自动重派未知请求。
- 已提交业务结果优先于晚到取消；完成、取消与取消收尾都根据原 processing result 和服务身份核对，不能凭 worker 返回值制造完成证明。
- 原服务身份固定。设置切换后必须刷新新的 `QueueIngress`；原任务遇不同 provider 停到 NeedsManual，不偷偷使用新服务。当前没有自动重建历史 provider 注册表。
- 取消以任务 ID、worker 任期和执行代次为界。同步取消探针守住业务检查及实际 provider send 入口，监视线程负责给正在运行的本地解码器传播信号；不能撤回已经开始的外部调用。

## 已验证与剩余接线

core/storage 16 项队列回归覆盖 FIFO、双连接竞争、唯一活动槽、服务身份、封存证明、任期及代次、取消与完成交错。共享 worker 集成验证覆盖长 App 操作期间仍可接收第二任务、排队取消不影响首任务、删外部 TXT 后重开继续、服务切换停止、错库拒绝及 OS 锁释放。真实子进程派发后 kill 证明：活锁不能抢，重启保留原 UUID，未知结果恢复不再次 send，后续队列不越过。

接续必须完成：两组合根的独立提交/查询/取消入口、自动消费与明确恢复、旧处理入口统一入队、GUI 队列与出站 UUID 衔接。Android 必须在系统解码/JNI 识别之前取得同一持久任务的阶段许可，原始响应回交时核对同一代次；仅将 import_local_transcript 包进队列不构成全流程串行。

当前文件组合入口仍把 String 错误保守投影为 NeedsManual；派发日志照常禁止未知重发，但尚不能在队列 UI 保留所有原任务 ID 和六态错误。后续应保留类型化错误，不从异常文案猜重试权限。后台服务、托盘、SAF 授权、目标真机内存及正式包须另验。无新增产品容量限制，当前 capacity=None。

## 共享后台运行时

`ProcessingRuntime` 是线程所有者，`ProcessingHandle` 只持共享数据，不持 JoinHandle；关闭及 Drop 均停止消费并 join，活动本机步骤实际退出前保留 worker/OS 锁。普通关闭不伪造崩溃：Queued 保留；活动操作按真实业务结果收口 Completed 或等待人工处置，kill 后才由新 owner 恢复 Interrupted。恢复动作先在原任期内 CAS 落盘，再通知线程；停止后旧 handle 不能沿旧 lease 恢复任务。

FFI 初始化可使用 `start_suspended`：尚未发布设置时不消费历史排队项，提交/恢复明确报初始化未完成，查询仍可用；`replace_provider` 原子更新 App 和 ingress 后才开启消费。已配置好的组合根可使用 `start` 自动消费。设置发布不在长文件接收期间占用 App/control 锁；捕获期间配置变动会拒绝入队 ACK，保留原封存接收记录，不改为新服务。

等待使用 oneshot 先订阅、再离线程复查 SQLite，避免丢通知且不阻塞桥执行器；空闲 worker 使用 Condvar。服务/存储错误停止消费并唤醒等待者，不循环重发。首轮运行时回归发现嵌套 LocalPool：已将异步取得 App 锁与同步 worker 执行拆开，并补异常退出通知，避免等待者永久悬挂。

关闭信号独立于 App flag，任务起步重置不会清掉关闭请求。`reset_and_install_probe` 将清除旧 flag 与安装新任务 scope 合并为一个原子临界区；`cancel_unscoped/reset_unscoped` 只作用于无任务探针时，旧原生入口晚到的取消/开始不能污染新队列任务。每次文件接收使用独立取消控制及可停止、可 join 的转发器；关闭只取消该接收，不向活动处理任务复用调用方 token。

运行时 13 项真实 SQLite/线程回归覆盖并发接收、活动与排队取消、12 路异步等待不丢唤醒、持久恢复 ACK、服务切换、捕获期间发布冲突、关闭等待捕获退出、持锁直到响应保存、关闭重开原件复用、旧 handle 禁止恢复、App 锁等待可中断、设置初始化门，以及业务已完成但队列 ACK 失败后的停止与重开回放。App 取消回归另覆盖旧 scope/旧 callback/旧未归属入口与新任务的顺序。未运行外部付费服务或模型。

通知范围为同一运行时的 handle。当前没有跨进程客户端/IPC：另一进程不能抢 OS worker 锁；若绕过运行时裸写同库 ingress，空闲 worker 不会获得跨进程唤醒。此项及完整平台后台保活不能从模块回归推断完成。

## 组合根接线与剩余范围

共享 JSON 控制为 `queue_submit/snapshot/get/cancel/resume`，FFI 与 headless 转同一 schema；未知或畸形 queue 命令不落回另一实现。提交/查询响应只含任务摘要与结果，不回传源内容/payload。snapshot 只读 SQLite 元数据，不解码已完成任务的大 payload；队列阶段持久投影尚未接 App 事件，不以可查询摘要冒充完整进度条。

两根旧制课入口现在入队并异步等待，保留原结果格式；headless 新命令可 ACK 后继续处理 stdin。FFI 服务设置发布前暂不消费；开始新学习动作不会清掉活动任务的取消信号。旧 `cancel_current` 按原请求键取消，文件接收与最终入队共用取消窗口核对；同 UUID 并发接收在所有副本返回前复用一个信号，即使期间切换了当前动作。关闭串行保有会话发布锁直到 worker join，避免旧 close 清掉新 open 的读入口。

最新工作区 all-features 离线回归、all-targets 严格 Clippy、21 对文档守门终态通过。FFI 的 3 项单元回归含真实 provider 等待期间第二任务 ACK/取消/事件读取、同 UUID 接收取消及 close/open 竞争；共享 JSON API 3 项、运行时 13 项通过。实际 Windows 06e DLL 与新 headless 的 Flutter 桥接测试通过 Unicode/整数精度/同配置跨入口持久重放；HTTP 夹具仅收到一次调用。该 DLL 不含之后新增的 FFI 接收控制收口，后者目前只有上述最新源码回归，后续安装包仍需重验。

`attach_audio` 仍为直接媒体操作；Android 解码/JNI 仍发生于 Rust 原件导入前，完整原生阶段接线见 `NATIVE_STAGE_PLAN.md`（设计，尚未实现）。Flutter 全局 busy 及队列展示也仍需改接，不能据本批声称两端任务闭环完成。容量仍 None；不新增产品限制。

## 队列操作能力投影

所有共享 `queue_snapshot/get/submit/cancel/resume` 响应中的任务摘要现在包含 `allowed_actions`（`cancel`、`resume` 的合法子集）。core 复用既有生命周期 transition 计算；SQLite 只读取小元数据，以单条 overview SQL 同时计算 FIFO 队首与未停止 Native 槽，不读取 command/result/raw 大字段，不逐任务回查。单任务 actions 查询附带 revision；响应已过时则保守返回空动作。

非队首不能恢复，未停止 Native 的 Interrupted 既不能取消释放槽也不能恢复。Active/Restoring 可以记录取消意图，但完整 raw 或业务结果不代替真实停止。运行时服务未初始化时不提供 resume；关闭或错误后不提供任何变更动作。界面只按该数组显示按钮，仍需提交原 UUID/revision，数据库 CAS 和阶段守卫最终裁决。

`resume` 表示继续原任务，包括重新核对其原派发账本，不等于允许重发。能力投影不读取或猜测 failure.code，不以 Ambiguous 名称放宽外部未知结果守卫，也不会创建新任务、替换 provider 或改 processing fingerprint。此项仍需各客户端实际消费字段，不能从 Rust 模块回归推断队列界面或原生执行已经接通。
