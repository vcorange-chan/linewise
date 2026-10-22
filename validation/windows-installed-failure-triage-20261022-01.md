> **2026-10-23 来源更正：本报告的坏副本来自 Codex 可见视图，不能据此认定用户实际数据库缺页或课程丢失。** 已通过 Explorer 桌面进程确认另一份真实主库并稳定备份：5,091,328B/1243页，完整性检查ok、外键0、2课程/3句/11任务/20响应原件。旧页分析/恢复作为该副本历史证据保留；禁止拿残缺恢复候选替换用户库。见 [更正证据](windows-database-origin-correction-20261023-01.json)。

# 已安装 Windows 制课失败取证（2026-10-22）

用户提交 Downloads/linewise-runtime-log.jsonl 与 AstroTutorial 任务10截图。本次是只读诊断，没有触发第三方请求、取消任务、迁移/清理/修复正式库或更新安装。

## 已证实

- 已安装 FFI SHA256 为 eee614e959c9a4bc4558b8c5e81e9a85fb025aee5d83abc831c00a8eaed8347e，与已发布78c4d861收条一致。
- 日志中旧任务的 WS15/45000081 在多次启动重复出现，不能当作本次新的上传超时。新任务9：受理后发生会话重开，后来为 cancelled/asr/dispatch_ambiguous，无已保存原始响应可证明结果。不能重发或归因断网、Key、供应商超时。
- 新任务10为 needs_manual，stage=null，code=processing_requires_review；没有业务完成收条。源视频仍在（234202158字节），FFmpeg/FFprobe路径均存在；这不能单独证明工具运行/网络已正常。
- 原库schema19只读 quick_check 报 database disk image is malformed，processing_jobs(root53)的旧子页缺失。保存main/WAL/SHM前后SHA一致，获得稳定诊断副本；原库只读复核相同。
- main物理与header均79页；WAL的81帧盐及checksum完整，37个commit均宣称930页；841个页号没有main/WAL字节来源。root53的8个旧子页80/81/83/101/482/480/798/926缺失，新页913/914仍可读取。
- 私有副本带原SHM与重建临时SHM均同错，排除仅SHM复制失配。main-only quick_check虽ok，但34/35表为空，仅worker有一行，不能把它作为用户资料恢复备份。

## 尚未证实及后续

本次制课失败尚未修复。数据库缺页已确认，但未取得任务10当次底层错误堆栈，不能把泛化错误码等同于确切失败调用点。仍需调查main被替换/截短、checkpoint、历史备份还原等来源，并在私有副本设计恢复方案；缺页不能由重装程序或重发API补回。

内核头部/依赖均为SQLite3.46.0；官方记录其属于WAL-reset旧缺陷的版本范围，3.51.3及以后或指定backport已修复。尚无本机并发checkpoint/write时序证明，**不能宣布该缺陷是本次根因**；依赖升级是独立风险修正，也不能恢复已经缺失的页。参考：https://sqlite.org/wal.html#the_wal_reset_bug 。

原始日志、数据库、WAL、SHM及页级比较报告只保存在外层 working/windows-offline-20261022/installed-failure-20261022-01，不纳入Git，不导出密钥/课程正文。现场仍保留；未清库、删除WAL、修页或关闭用户进程。

进度卡片已加真实工序提示与动态条，但无stage的失败不冒写“正在识别”。完成历史与保存阶段仍需共享Rust提供明确事实。
