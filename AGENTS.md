# OMP 接续开发

## 项目文件存储（用户2026-10-25）

- 代码主仓库使用 `D:/Projects/Linewise`；工作树、编译缓存继续使用已核对的D盘项目目录。
- 发布包、验证资料、开发工具输出和维护收条统一放 `D:/Projects/Linewise-artifacts`。不要再把大型构建、实验输出或安装包新写入C盘旧 `OMP/working`；构建应显式选择D盘输出目录。
- C盘历史路径中的兼容目录连接仅为保留旧引用，实际数据在D盘；不得把它当成可递归清理的普通目录。历史原件、冻结任务身份及证据中的路径不批量回改。
- Windows程序安装位置本机使用 `D:/Apps/Linewise`。系统正常管理的AppData、系统运行库、用户原始下载和凭据不因“项目在D盘”而自动搬迁或清除。
- 清理仅限已确认可再生且无活跃构建使用的缓存；删除或迁移前核对绝对路径、目录链接和当前进程，保留源码、模型、当前/已发布包、原件及用户资料。

## 有界任务与额度（用户2026-10-24）

收到具体模块任务卡时，仅先读任务卡及其列出的必要文件；此条优先于下文通用的全项目接续阅读顺序。不得要求低额度接手者通读历史会话/整套设计。执行范围、验证命令与禁做项以卡为准，扩大范围交回主代理。周剩余额度低于20%停止新开发并写精简交接，规则见 validation/tasks/LOW_TOKEN_HANDOFF.md。接手者不合并或发布，主代理复核整合。

当前主仓库已迁至 `D:/Projects/Linewise`（用户2026-10-20确认）。先读本仓库 `DEVELOPMENT.md`，再读 `Productmanager/docs/02-用户决策记录.md`、03/04/05/06；装配及端口背景仍在外层资料目录 `C:/Users/1/Documents/OMP/deliverables/q4-repo-ports-draft.md` 与同目录 `q9-composition-roots.md`。旧工作区不是代码根；历史验收中的旧路径保留其原始来源，不批量改写。

- 复用文档中已确认的变化点，只问缺失项；产品未裁定的变化不能作为既定实现。
- 核心规则只在 Rust；Flutter/headless/未来 MCP 共用 app，两个本地组合根共用 bootstrap。core 零 IO；storage 直接实现 core::ports，不依赖 providers。
- 用户 2026-10-17 要求每批验证后即时 Git 提交，更新交接记录；旧 GLM 任务书的“不提交”已失效。
- Windows 构建可使用短盘符路径避免 MAX_PATH；Android Gradle（包括 androidTest）使用原盘实际路径。不要在短盘别名上执行 Both/Android：Pub 缓存与项目跨根会触发 Kotlin 增量缓存错误；已发生的失败保留，不反复套用同一方案。
- 发送前保存请求 UUID v7，重试复用；材料哈希和 draft_id 是另一个业务去重层。没有原始响应不能补写已保存/已解析；用户采纳不改变 grounded 证据。
- 设计、实现、离线验证和真实平台验证分别记。GUI 已接共享 Rust/SQLite，最新验收状态以 `PROGRESS.md` 的固定检查点及平台运行证据为准；完整制课、两端播放和多入口一致性中尚未勾选的项目，不得从模块回归推断已完成。
- 根据改动运行相应回归；Rust 全量入口 `cargo test --workspace`，代码守门 `cargo clippy --workspace --all-targets -- -D warnings`，文档守门 `scripts/check-drift.py`。Flutter/原生桥接验证见 `apps/linewise_app/README.md`。
