# GLM：Windows 三个实际界面闭环

用户于2026-10-18明确交办。仓库：`C:/Users/1/Documents/OMP/zhuju-step`。先读AGENTS.md、DEVELOPMENT.md、PROGRESS.md及对应产品裁定。目标是实际跑通和修复，不再做一份纯静态审计。

## 负责范围

1. 导入页：正常选择一个现有短音频或音视频/字幕，受理任务，打开实际生成课程，能进入学习。云ASR共用模块已接；不逐供应商重复整课测试。
2. 进度页：展示真实任务事件；取消即时显示停止中，底层退出后才终态；关闭/中断任务可按Rust允许动作显式恢复；有证据的失败可按原UUID重试。检查重启后记录和动作仍正确。
3. 设置页：文字、文件ASR、实时听写独立配置；保存有成功/失败反馈，完全退出再启动仍保留模型和用途，能调用已选服务。不得读取、输出或提交密钥。

这三项当前尚无最新Windows完整GUI通过记录。已有设置/录音/错误展示控件、Rust队列和真实本地ASR证据可复用，但不能替代GUI验收。`validation/course-recovery-ui-controls-20261018-01.json`是25项控件测试；`validation/speech-config-persistence-acceptance-20261018-01.json`含Android留存，不外推Windows。

## 并行边界

- Codex负责播放错位、platform.dart、服务商模块、共享Rust、Android整合及两端固定版本构建。不要改这些文件、重启其进程或争抢SDK构建通道。
- 可先检查/修复Windows使用的导入、进度、设置页面及其测试。若需修改共用controller或Rust接口，先把具体位置和最小改法交接，避免两AI覆盖。
- 最新整合包正在从固定`7720dcbc978b1aa75a40c186759a2dfbfc737b24`构建；`target/geek-client-source-01`已更新为该源并复用W盘缓存，原构建owner61305。尚未有新包终态，不可把目录内旧Release/旧ZIP作为7720验收。由Codex提供最终包路径和SHA；等待期间可以做定向页面测试，不用自行重构建整套。后补纯核心静音修复a69157c未进入此固定7720包。
- 若你的工具无法驱动Windows界面，如实记录限制和可运行入口，不用mock结果勾选真实GUI项，也不绕过工具或系统审批。

## 已定规则

- 全部业务规则复用Rust；界面只收集输入、发命令和显示结果。
- 新请求先持久化UUID；原请求重试复用UUID。云结果未知不得自动重发，也不能换UUID冒充恢复。
- 用户取消是终态；关闭/崩溃导致的中断才按允许动作续推。本地保留已完成30秒chunk，不给已取消任务擅自增加继续。
- 不做上传前对象/费用提示或费用检查。服务失败显示实际状态、业务错误码与原因，保留脱敏。
- 不增加毫秒级播放门槛、400MB发布门槛、全断网双文字模型门槛或三家分别端到端验收。

## 现成材料与交付

- 短音频：`target/android-real-api-short-media-20261018-01/OMP-course-short.wav`（20.16秒）。
- 配套字幕：`target/playback-listening-pack-20261018-01/02-math0910.vtt`。
- Codex真实云短课已完成，见`validation/real-cloud-course-short-20261018-02.json`：一次文件识别、8次文字响应、3句完成并正常退出，重开原UUID无新请求；清洗降级单列。原失败任务保留。GUI可以复用该已存课程/现成资料；确需另一次真实制课时先协调，避免两边重复派发，已有供应商API可用性不重测。
- 写`validation/reviews/glm53-windows-gui-closeout.md`：每项列包身份、实际操作、结果、缺陷/修复、仍需用户动作。不记录密钥或整份设置截图。
- 每批验证后仅提交自有修改，报告commit；不提交其他AI脏文件。完成实际GUI验证后再建议修改对应PROGRESS勾选，不预先勾选。
