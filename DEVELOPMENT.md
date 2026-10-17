# OMP 开发交接记录

2026-10-17：Codex 接替 GLM 5.3 编码。依据产品文档 02/03/04/05/06、Q4/Q9 定稿及本次遗漏评审。

## 已确认边界

- 扩展点：多服务商、多语种、Windows/Android；核心算法单源 Rust，provider 经端口注入。
- 多入口：Flutter、headless、未来 MCP 共用 app 业务及 bootstrap 装配；商业云 driver 只共享 core。
- 暂不实现：账号、支付、云同步、后置需求登记项；本轮不因预留接口提前建设。
- 用户批准：命令发送前持久化 UUID，重试复用；材料内容哈希/draft_id 独立作业务去重键。替代 02-R1 / 06 §10.8 将它们直接作为请求重放键的表述，后续接线同步正文。
- 用户要求：每批完成后立即 Git 提交，附验证结果和待办，便于 AI 衔接。旧任务书的“不提交”指令已被覆盖。
- 原 ADR-U0-04 规范排序保持不变；跨设备 FSRS 时间/因果重放需另定政策，不能直接使用按设备排序的 fold。

## 进度

1. 合并正确性：同 event_id 校验课程/句子归属；同内容修订的 conflict_flag 单调 OR。永久回归测试 `merge_regressions` 验证归属冲突及合并三定律。
2. 已修复评审 1–13：重叠正文合并保留、词戳合法性显式拒绝、完整 token 保护、采纳选择与证据分离、逐字符无损切分、脚本版本 999 变异、不可变 FSRS 校验参数、LRC 终点估计标记及真实媒体终点覆写、命令面板空结果、桥生命周期、系统返回和 Esc 共用动作。FFI 原生布局新增 end_estimated，api_version 升为 2，Rust/Dart 绑定已重新生成。
   - `cargo test --workspace --quiet` 全通过（core 单元 216、边界回归 5、合并回归 2，golden/变异及其他 crate 全过）。
   - `cargo clippy --workspace --all-targets -- -D warnings` 通过；沙箱文件系统有 incremental hard-link 环境警告，无代码 lint。
   - Flutter 8 个测试通过，`flutter analyze --no-pub` 无问题。新增延迟握手成功/失败、根页/跳转页系统返回、空搜索恢复及真实 launch 加载器失败回归。
   - 未验证：Android 实机、真实音频渲染、发布产物；不能把组件测试当作实机验收。
3. 已按路线同批创建 app + bootstrap + headless，FFI 根与 headless 根共用 `assemble(WiringSpec)`。真实 SQLite：WAL+FULL、只增迁移、三端口（MaterialRepo / CheckpointRepo 派发子协议 / IdempotencyStore）。Q4 全 13 端口尚未全部实现；当前不引入未消费的空实现。
4. 已打通：UTF 字幕解析→重叠簇保正文→原始响应录制/分组回放→无损切句/二切→SQLite 材料和句子保存→JSON-RPC 查询。相同 UUID 重放不重做；异 UUID 同内容命中业务去重；同 UUID 改输入报冲突；处理参数不同必须显式重建，不能静默复用旧结果。
5. 恢复实证：`recovery_process` 启动真实子进程，七个断点由父进程 kill（含响应/检查点写了一半、事务未提交的窗口）。无响应时保持 Ambiguous，不重发；有真实响应时从 SQLite BLOB 原件与 SHA-256 校验继续解析。`durability` 覆盖检查点写失败使响应同事务回滚、存档篡改被拒、24h 键过期不删除 task_dispatch、拒绝未来版本数据库。`replay_parse` 证明解析失败保留原件，重复解析及离线重解释不再次派发。旧 core S4 仅保留顺序说明，不再算恢复实证。
6. FFI 新增类型化会话入口 open/close/process/get；DTO 单源在 app，绑定已生成。会话失败可重试、重复 init 不双开、close 释放文件句柄有测试。GUI 六页仍使用 mock 数据，尚未接这些新业务入口及完整 ViewState/事件；不能宣布三壳 diff=0 已通过。
7. 本批验证：workspace 全测通过（含 core 217、app 事件严格负例、进程恢复、bootstrap 2、headless 独立预期 JSON-RPC 1、SQLite 3、FFI 3）；最后新增的七断点/重解析/跨设备反例分别重跑通过，Clippy 严格检查通过。bootstrap 最小 feature 的普通依赖树不含 SQLite/媒体/模型运行库。
8. Windows `flutter build windows --debug --no-pub` 成功；**实际加载本轮 DLL** 的 `native_bridge_test` 通过：Unicode/RTL/emoji/组合字符字节无损、endEstimated 往返、headless SQLite 写入→FFI 查询/重放、重复会话与释放。开启原生环境变量后 Flutter 全套 **9 项通过、0 跳过**，analyze 无问题。此为 Windows 桥接实证，不代表媒体播放/Android 已验收。

## 附件评审收口表

| 评审项 | 本轮状态 | 永久证据/剩余门 |
|---|---|---|
| 1–5 数据正确性 | 修复 | linearize 单测、boundary_regressions、merge_regressions |
| 6–9 切分/词戳/FSRS/脚本版本 | 修复 | boundary_regressions、execution_contracts、schema_version=999 变异 |
| 10–13 Flutter 边界与 LRC 精度 | 修复 | boundary_test/widget_test/native_bridge_test、LRC 媒体终点回归 |
| 请求恢复 | 新执行器及真实 SQLite/进程测试落地 | 真实服务商、流式逐包录制和完整业务状态机仍须接入验证 |
| 超时重试 | 按发送阶段的分类函数与测试落地 | 六态真实 adapter 映射、已知失败审计与自动重试未完成；未知结果无自动重发 |
| 幂等冲突 | 用户批准分层，代码和文档已落实 | Flutter 实际写入口发送前 UUID 持久化须在接线时完成 |
| 跨设备复习序 | 保留冻结规范序，补早/午/晚交错反例和明确禁用说明 | 未把 fold 接入 FSRS；因果/时间重放政策待真正接同步时确定 |
| P3 四项守卫/证据 | 修复 | 显式穷尽 match、目录/零配对负例、类图区间校验纠正、真实 launch 失败测试 |

## 下一步与接线门

最新批：共享复查增加逐句还原/恢复清洗/明确采纳推测修改，选择与 grounded 原件分开保存；已有练习的基准不能静默覆盖。译文落地五元组本地私域缓存，源文本选择改变时不展示旧译文；再次 prepare 复用已验证脚本与缓存。处理音轨计划改变后旧 clean 轨不能播放，attach_audio 的 source_path=null 可用自持 PCM 重建而无需重选长视频。20ms 播放时钟查询已缓存课程/边界/音轨，prepare/登记/复查显式失效缓存。SQLite 只增 0006，也作为 LocalCancelled 新审计载荷的读取版本门。bootstrap 回归与严格 Clippy 通过；完整窗口交互仍在验收。

原生入口已补独立 begin_operation/cancel_current；同次 Android Native→Rust 流水线不清除取消。Android raw 响应由文件传入，Rust 核对 PCM/原件/模型哈希，先持久化再解析词戳；Flutter不拼字幕。`66d45df` 已收取消/原件保留/可信本地停止后重试回归。`4e28267` 已收 Android JNI ASR 与真实停止证明，small 实测原件证据按不可变 run_id 保存；超内存门继续量化，不计手机性能通过。进度单独以 `PROGRESS.md` 的 60 项检查点为准（当前32/60）。

六阶段已获用户授权启动，执行与分工见 `SIX_PHASE_PLAN.md`。本批新增共享课程查询/JSON 导出、听写（英文/中文、IME 闸门）、错句自动入复习、四档 FSRS 与到期队列。学习动作的事件/结果/卡片/错词同一 SQLite 事务提交，事件 UUID 冲突拒绝、重放不双计、卡片 CAS 防覆盖。只增迁移 0002，保留初版迁移。`cargo test -p linewise-bootstrap --offline` 4 项通过，含真实关闭重开、旧库升级、触发器故障证明四表全部回滚。这是共享业务验证；GUI 接线和实际听写交互仍待完成。

制课追加：已接受限重写→格式/规则锁→独立模型语义核对→翻译，未通过规则/语义时保留原句；句分析迁移 0003，听写基准从脚本派生、已练习后禁止静默换基准。真实 wire 原件持久化后才拆聊天响应，FFI/headless 共用课程/学习命令和服务注册工厂。preparation 回归覆盖语义通过/不通过与重复命令不再次派发；mute_planning 覆盖保护带、错接相同词序/无词戳/无据操作降级。服务子代理提交 `1223ea9`：通用兼容 HTTP 四类集中路由、凭据引用与脱敏、15 项协议回环/单测通过。尚未使用真实付费凭据调用外部服务；本批协议回环不算外部服务验收。

后续已提交：`135af64` 持久派发尝试审计与安全用户重试（明确 NotSent/429 才解锁；未知、取消及缺证据不重发）；`b8de49e`/`3a0fc9b` Windows 实际 FFmpeg/Whisper 和流式 PCM 渲染/SHA256；`a9380a3` Android 系统解码→端内同 Rust 渲染，48,128 帧不变、19,200 静音帧全零，与 Windows 完整文件字节一致。`f207260` 修复 Cargokit 掩盖失败码并增加 APK 架构/16 KiB 验证；`1b52746` 平台薄桥。Android 专项测试不启动 Flutter/FFI，不能代替最新完整 App 的启动/播放验收。

`7b09c79` 的实际内容还包含本地 ASR 共用链（当时两个代理共用 Git 索引使该批与发布脚本同提交，代码未丢）：真实 small 模型→词戳→app→SQLite→重启重放不再推理已跑通过，分组使用明确夹具。后续所有 Git add/commit 串行申请窗口，文件开发仍并行。

本批共用音频登记、原视频自持复制、UUID 媒体命令重放、模式边界换源/句末暂停/速度/AB、独立事件读取已接 FFI；媒体清洗计划和判分免责均来自 core。SQLite 只增迁移至 0005。`cargo test --workspace --all-features --offline` 全通过（真实 HTTP 回环、进程 kill、原生会话、学习/媒体登记等；5 个显式重资源测试在该全量命令中 ignored，真实运行结果分别记媒体/ASR文档）。窗口界面正在接实际状态，最新主 App 安装/播放与最终发布包待后续验收。

- 下一批优先：真实 provider/adapters 注册配置与 RawProvider 接线（保留现有 LlmProvider 方法，只增不删，补 group/rewrite/verify/cancel 等欠缺面）；目前无配置 provider 在实际调用时才报错，不在启动时验证。
- 当前 RawProvider 是**整段原始响应**边界，尚非流式逐包录制；真实适配器须按协议补逐包保存、发送阶段证据、明确拒绝/安全可重试映射。当前执行器对任何无响应的既有派发保守停为 Ambiguous；已知 NotSent/RateLimited 的自动重试与审计证明尚未装配，不能宣称恢复/重试全部商业验收完成，也不假设服务商有单笔查询能力。
- Flutter R2–R5 仍在门上：canonical stage/percent、稳定语义锚点、Rust ViewState 换源、统一注入。引入真实 UI 命令时在客户端发送前保存 UUID，再复用本批同一 app 实现。
- 补媒体 trait 与真实抽轨/对齐/渲染/播放，完成四个原架构 spike 的平台实测。TXT 当前显式返回需音频对齐；真实 ASR、重写/交叉校验、静音、翻译尚未进入本批最小链。
- 首迁移已含句级 SRS、练习事件、错词与长期派发/账本承载；学习写入口、其余 Q4 端口、迁移升级夹具、跨设备 FSRS 时钟/迟到政策、商业 quota/账号/支付/同步仍待对应批次，不能用空表认定功能验收。
- 原 03-PRD 后置登记项（ElevenLabs/Supadata/MCP/录音等）不在本批扩展；无旧产品，不做迁移适配层。

验收口径：设计、实现、模拟验证、真实平台验证分别记录；尚未实机验证的四个架构 spike 不因已有演示被视为通过。

## 2026-10-17 接线补充：TXT 阅读稿和独立播放时钟

TXT 现在走同一 `App::process_text`：原文逐字保留，缺音频或不能可靠对齐时保存独立阅读稿，SQLite 0007 只增迁移。课程投影的 `reading_only` / `reading_notice` 显式说明状态；阅读稿时间为 null，不能播放、提交听写或生成复习卡。旧 `process_subtitle(Txt)` 也转该入口，不另写一份业务。FFI `processText` 转发文件导入及可选本地对齐配置，已重新生成 Rust/Dart 桥；headless 的文本命令复用 App。

实际英文 CTC 已完成短音频 3 句 / 15 词对齐、原文一致和 SQLite 重启验收，语义切句使用明确夹具；这不等同配置真实外部服务后的全链验收。目前本地对齐运行时的长音频窗口、中文和 Android 对齐仍待补齐，不能将短样本通过视为四小时 TXT 目标完成。

播放状态新增共享 `PlaybackReader`，热路径只访问缓存，复用唯一状态转换实现；长制课持有 FFI 会话时，已有播放器的 Tick/Pause/Rate 不再等待制课结束。复查/处理使缓存失效后，时钟仍能返回暂停状态，新快照和显式播放重新装载课程。回归已覆盖持有会话锁仍可读取播放控制、真实 WAV 句末暂停、失效即停及挂接音频后更新快照。实际设备暂停误差仍由客户端验收记录，不能用这些回归替代。

每个客户端写动作须先保存 UUID，再调用 `beginOperation` 一次；已移除 FFI 各处理阶段内部的取消重置。回归覆盖取消后进入字幕/TXT 阶段仍停止，只有新的显式动作才能清除取消。六阶段进度继续以 `PROGRESS.md` 固定 60 项检查点计算。

## 2026-10-17 文稿复查：已练习课程的修订并存

逐句还原/恢复清洗/采纳推测修改不再因已有练习而只报“请创建新版本”。共享 App 在目标句已有答题或复习卡且选择改变时，原子创建并切到新课程修订；旧课程、练习事件、错词和 FSRS 卡片保留，新修订的学习记录独立建立。未练习的句子仍可直接修改选择，同一选择不制造修订。Flutter/headless 均调用同一业务，返回 CourseView 的 material_id 可改变，客户端已支持刷新课程列表。

SQLite 只增迁移 0008，记录修订父子关系。材料、句子、清洗证据、审查选择、媒体引用、修订关系和命令响应在同一事务提交；同 UUID 重放直接返回已提交响应。基准快照冲突时拒绝覆盖后来的选择。grounded 原件始终不变，旧音频文件不覆写；新选择与旧静音计划不一致时仍禁止播放旧 clean 轨，用户可从自持原始 PCM 重建。

回归覆盖：事务末尾强制失败全部回滚；同请求重试只有一个修订；旧卡片不变、新句身份不同、推测仍无声音证据；SQLite 重启后重放相同响应；过期审查快照不能覆盖新选择；实际 WAV 媒体引用在两版本间保留可用。完整复查界面验收仍待原生 runner，不凭业务回归提前勾选进度。

## 2026-10-17 学习设置与真实调度

PRD §7 的目标记忆保持率已接入实际 `rate`，不再固定使用默认参数。共享 `learning_settings` 查询返回 desired_retention 和每日学习安排 study_limits；`set_learning_settings{request_id,desired_retention,now_ms}` 验证 UUID 和参数后，将偏好与重放响应原子保存至 SQLite 0009。新设置作用于后续自评，不批量改写旧卡片；自评事件原件携带当时完整 FSRS 参数，避免设置变更后无法解释历史间隔。Flutter/headless 共用工作区命令，不在界面复制公式。

真实 SQLite 回归已验证提高保持率使相同新卡自评的间隔缩短、旧卡片不变；设置重放不覆盖后来偏好；事务失败回滚；重启后参数保留、旧评分请求返回原间隔；非法/未知字段拒绝。设置页的实际操作验收由客户端后续补齐，总进度不因该模块回归自动增加。

## 2026-10-17 本地播放进度

SQLite 0010 保存每门课程的句身份、位置、模式/待切模式和速度。`save_playback` 写命令先存 UUID，Rust 按已验证句边界规范位置、拒绝无时间的阅读稿，并在同一事务提交书签与重放响应。进度使用现有 core LWW 合并，晚到的旧时间戳和旧 UUID 重放都不覆盖新的落点；重启首次快照从该书签恢复，始终暂停，不自动播放。

PlaybackView 的 `progress_dirty` 是本次动作的单次保存提示：显式控制、句边界或播放转暂停时为 true，普通 20ms Tick 和 Snapshot 为 false。客户端先执行设备指令，再异步串行保存，不让 SQLite 等待拖慢播放器；自动保存不调用 beginOperation，不清除长任务取消状态。各入口复用该规则，不在 Flutter 推断边界。业务回归已覆盖重启恢复、旧请求/旧时间不回退、事务失败回滚、归属校验、非法速度及真实 WAV 句末保存提示；实际客户端保存和恢复另行验收。

文档守门已补：缺预期目录、任一目录零配对均失败；成功只声明标题/ADR/指定作废表述/孤儿检查。`scripts/test_check_drift.py` 2 项通过，实际 21 对通过。02/06 md+现有 html 同步请求重放键批准项；类图纠正区间合法性与样本归零校验的区别。核心版号拒绝无迁移猜测；尚未实现旧版迁移器。

## 2026-10-17 每日学习安排

共享设置新增 `study_limits{new_per_day,review_per_day}`，两项默认 null（不限量），旧设置可直接读取；保持率和每日安排各自修改时保留另一项。`set_study_limits` 使用发送前持久化的 UUID，设置与重放响应原子保存。每日安排只控制自动复习队列，用户明确打开课程继续练习仍可保存，不把个人学习计划当商业配额拦截。

`review_queue_summary{now_ms,utc_offset_minutes}` 返回当天完成数、剩余安排、推迟数与到期句子；core 按当地日历日计算，优先复习再放入新句。自评请求可携带当地 UTC 偏移，缺省为 UTC，零偏移序列化省略，保持旧评分请求指纹；时区范围为 -840..840 分钟。学习计数按同一天、同一句第一次自评的角色只记一次，反复四档操作和 UUID 重放不重复扣减。只增迁移 0011，计数与练习事件、卡片及结果在同一事务提交；旧历史不猜测补记每日角色。

真实 SQLite 与 headless 回归覆盖当地午夜、重复请求、手动超出计划后剩余归零、次日重置、复习/新句分配、事务失败全部回滚、重启及旧评分序列化兼容。该批是共享学习规则接线，不据此增加完整客户端验收检查点。
