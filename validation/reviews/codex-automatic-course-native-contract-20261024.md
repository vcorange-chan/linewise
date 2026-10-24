# 自动制课：候选 DLL / Headless 公开协议验证

日期：2026-10-24。结果：**通过**。这是安装包原生库及同源码 Headless 的协议、SQLite 与文件证据，不代替真实服务识别质量、设备播放器或人工试听。

## 固定产物

- 产品源码：`f34f56f668c8d73103a2859f1bfd82f07781bdbe`。
- Windows ZIP：`Linewise-geek-windows-x64-f34f56f6.zip`，SHA-256 `025fc2a5be5e07cc1cf5dba31e68ae8d5261d9eff7f09d37be10f402a3489f64`。
- 从该 ZIP 提取的 `linewise_ffi.dll`：SHA-256 `099d26f54f758db2d62759d2237867ce95f51080105b0a8959d75d9afc7e5dd1`。提取收条确认与正常 Release 输出一致。
- 同源码 `linewise-headless.exe`：SHA-256 `f4bb24675fbd92ed54bb59c729abefe347f3da60d8e30532fc318c4286614916`。
- 本批仅新增测试与本收条，不改变上述固定产物。

## 入口和夹具

测试：`apps/linewise_app/test/native_automatic_course_contract_test.dart`。

两种入口分别使用独立临时 SQLite，发送相同公开 `queue_submit` / typed `audio_source` 命令，携带用户显式选择的 `preparation: {target_language: "zh", translation_recipe: "neighbor_context_v1"}`。没有新增业务入口，也没有直接修改数据库来制造完成结果。

- FFI：真实桥接 `openSession`、`configureServices`、`workspaceCommand`。
- Headless：真实子进程 `workspace_command` JSON-RPC。
- HTTP 仅绑定 `127.0.0.1`，假密钥；OpenAI 文件识别 multipart 协议、文字整理和独立核对使用声明响应，无外部请求。
- 输入为 3 秒、16 kHz、单声道、PCM16 WAV；两个有可靠词戳的声明句子。第一句 `Um we can hear this.` 允许确定性删除 filler，核对返回通过，翻译采用声明结果。

## 实际结果

`flutter test --no-pub test/native_automatic_course_contract_test.dart`：**1 项通过、0 跳过**；其中 FFI 与 Headless 各完整执行一次。最后一轮证据标识为 `actual-f986cc92`，私有运行文件保留在测试 build 目录，不提交原响应/数据库/本机完整路径。

| 检查 | FFI | Headless |
| --- | --- | --- |
| 文件 ASR → 划句 → 清洗 → 独立核对 → 翻译 → 媒体 → 课程 | 通过 | 通过 |
| 阶段末态 | ASR、清洗、翻译、核对、媒体均 Completed | 同左 |
| 阶段实数 | ASR 3000/3000 ms；清洗 2/2；翻译 2/2；核对 1/1；媒体 1/1 | 同左 |
| 初次服务调用 | 7 次 | 7 次 |
| 同 UUID 重放新增调用 | 0 | 0 |
| 正常关闭、重开、再次重放新增调用 | 0 | 0 |
| SQLite | 1 课程、2 句、2 分析、1 媒体、7 原响应、7 任务 | 同左 |

每端调用组成：文件识别 1、分句 1、清洗 2、独立核对 1、翻译 2。两入口最终 CourseView 和发送给模拟服务的业务请求内容一致。此短素材不覆盖多个十分钟窗口的增量流水。

独立只读 Python 标准库 oracle 核验真实 SQLite / WAV，不参与产品执行：

- 数据库 `integrity_check=ok`；每份原响应 SHA-256 与保存值一致；译文目标为 `zh`，来源文本哈希存在。
- 两轨均为 48,000 样本、16 kHz，保持原课程时间轴；处理版没有截短。
- 删除 `Um` 后显示 `we can hear this.`，保存对应 filler 静音范围 150–250 ms；范围内样本全零，保护过渡带外保留原样，过渡样本幅度合法。现有 30 ms 淡入淡出没有误判为损坏。
- 原声 SHA-256 `28bc757dcf05af4240dd28d5dc780e796d5e6974d2d5c79c0fdb0b62ba168608`；处理版 `f78f60635d34085a66035279463c072971a4212dfdf4f2163d49c2bd09c7d9b3`。两入口各自产物字节一致。
- 最后一轮两端第一次完成观察即已包含完整阶段末态；保留两秒有界核对，未删除严格末态断言。

## 发现与修正记录

1. 旧候选 `76f9f3ab` 的首次 `actual-fc9453fb`：两端业务制课及重开已经成功，独立 oracle 最初错误要求处理音频只含原幅度或零，忽略既有淡入淡出。修正的是测试断言，产品渲染规则未改，失败证据保留。
2. 增加真实末态检查后，旧候选 `actual-f1d0e9a1` / `actual-bc10950d` 捕到 Headless 媒体阶段持续 `Running 0/1`。尤其后者 FFI 已通过，Headless 关闭后私库仍保存该值，不应解释为一次普通 UI 瞬态。
3. 根因定位到显示进度的 `try_lock` 可能丢掉最后一条终态写入。独立补丁保持高频 Running 计数不等待，将 Completed / Failed / Stopped 的短 SQLite 写入串行完成；不把显示失败覆盖为业务失败。该补丁已有 9 项相关存储/排空回归及严格检查（见对应补丁提交），本次固定 `f34f56f6` 产物重新验证两端均通过。

## 重跑

设置 `LINEWISE_FFI_LIBRARY` 为固定 ZIP 提取库，`LINEWISE_HEADLESS_EXE` 为同源码程序，`LINEWISE_CONTRACT_PYTHON` 为开发环境 Python；`PUB_CACHE` 沿本机已配置缓存。然后在 Flutter App 目录执行上述单文件测试。不提供环境变量时默认跳过，不把跳过计为实际通过。

`dart analyze` 对该测试无问题，格式检查及 `git diff --check` 通过。测试不打开正式 GUI、不读写用户资料、不调用模型、不构建安装包。