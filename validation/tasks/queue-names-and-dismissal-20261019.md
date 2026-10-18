# 制课命名与已停止任务移出列表

依据：用户2026-10-19明确要求，停止后的制课任务能从列表删除；多个制课任务要有名称，默认使用原MP4/MP3等素材文件名。此批属于六阶段已有导入、进度与课程列表体验的补齐，不增加独立发布阶段或供应商验收矩阵。

## 已复用的设计答案

- 会变多：Windows/Android以及多种输入格式、识别服务；显示元数据共用一份Rust/SQLite实现，不分平台写规则。
- 不止一个入口：Flutter和headless/后续外部入口共用JSON契约。界面只收集原文件名、用户名称与操作意图，展示Rust投影的名称及允许操作。
- 当前不做：批量清理、文件/课程物理删除、账号同步、云回收站；不更改已受理任务的服务身份、内容哈希或恢复权限。

## 行为与边界

1. 默认名称取系统文件选择器提供的原文件名，保留扩展名；不得展示应用私有副本的UUID前缀。无可靠来源名的旧数据使用稳定的“课程N”。
2. 名称允许用户修改，任务列表、本地课程列表和课程详情可辨识；任务完成后与对应课程读取同一课程显示名称。Prepare任务沿用已有课程名。
3. 名称和列表隐藏状态存独立显示元数据。改名不变更Material正文、冻结command、payload/hash、服务身份或worker进度revision，不触发网络请求或重新识别。
4. “从列表删除”只移除completed/cancelled且本任务底层已经退出的列表项；未停止、取消中或仍需处理的FIFO任务不可提前隐藏。
5. 从列表删除后，原UUID的查询/完成收条、原始响应、课程与源文件保留；同UUID重放不再次显示或再次派发。此操作不负责释放磁盘。
6. 仅增加schema19迁移；旧18数据保留，新库由旧版本按既有未来版本拒绝规则处理。不迁移或合并当前Windows MSIX路径投影数据。

## 共用契约

- `queue_submit`：在原`command`、`now_ms`外层可选`display_name`；已有UUID重放不覆盖现名称。
- `queue_rename`：`request_id`、`display_name`；返回`request_id`、`display_name`、`hidden`及可空的`material_id`，用于同步关联课程名称；未关联课程时为`null`。
- `queue_delete`：`request_id`、`expected_revision`；返回`request_id`、`hidden:true`。
- `queue_snapshot.jobs`、`queue_get`：增加`display_name`；`queue_get`另提供`hidden`。
- `library`、`course`：增加`display_name`。
- `rename_course`：`material_id`、`display_name`；返回同两字段。
- 名称规范化仅在共享Rust：trim、拒绝空名和控制字符、最多255个Unicode字符。薄壳不复制校验算法或生命周期规则。

## 分工与发布安排

- course_recovery：core/storage/app/bootstrap、元数据迁移、JSON控制接线和相关Rust回归。
- providers：本批转接薄Dart输入/标题/改名/删除控件及transport、定向客户端回归；不再改供应商实现。
- root：接口整合、记录、Git批次和实际GUI/包验证。
- 当前播放修复候选固定`5948f218`，已通过完整Rust736/0/20忽略、严格Clippy及客户端216/0/32环境跳过。它在独立缓存构建；本批主工作树改动不得混入该候选或覆盖其证据。
- Android05构建期间可编写主工作树源码及运行独立格式器；重型Cargo/Flutter验证等待构建通道释放。

## 必须验证

- 处理中改名后原worker仍能按原revision正常推进/完成；不产生新供应商请求。
- active/cancelling及底层尚未退出时不能删除；停止完成后删除不影响下个FIFO任务。
- 隐藏后冷启动与原UUID重放不复显，原结果/原件/课程不变。
- 原文件名正确传入；名称在进度/课程入口保持一致，中文及emoji正常。
- 旧18库升级保留历史数据；未来版本拒绝保持。
- 两端控件显示、输入与共享模块连接分别验证；源码或控件通过不能替代最新安装包运行。

状态：契约已确认、开发中；尚未通过新功能回归或进入安装包。
