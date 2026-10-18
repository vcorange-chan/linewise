# GLM 5.3：取消与恢复的跨层独立核对

项目根目录：`C:/Users/1/Documents/OMP/zhuju-step`。本任务书准备于2026-10-18；先读AGENTS.md、DEVELOPMENT.md、PROGRESS.md及现行用户决策，复用已确认的接口边界。产品业务代码集中在Rust，客户端负责入口和状态呈现。

Codex当前正在构建固定源 `35a8c1b520c925e8b8e00c1d04c7904d714f3b1e` 的Windows包，Android同源包已通过主机构建和独立静态检查。固定源为 `target/geek-notices-source-01`；本轮先只读核对该版本，并记录实际读取文件的SHA。主目录存在用户未提交文件，勿覆盖。不能把旧包、组件控制或静态核对当作最新整端验收。

目标是找出会影响实际取消、恢复和任务接续的具体遗漏，或明确哪些场景已有充分控制。请先看现有测试再提问题，最多报告3项有行动价值的确认问题；没有发现就如实报告，不扩展成架构重写或新功能。

1. 沿公开入口追踪一次活动取消：Flutter保存的原UUID和revision，Rust队列/NativeStage，Android broker/JNI或Windows worker，再回到UI。核对取消受理、实际执行退出、释放active槽分别依据什么；晚到完成原件是否先保全，旧取消能否串到新任务。超时或cancel回执不能充当退出证明。
2. 核对普通关闭、进程kill、用户取消三条路径。Cancelled为终态，不强行Resume；kill/普通关闭可恢复时必须使用原UUID及当前allowed_actions。重点检查chunk原件已发布但DB游标尚未确认的间隙、旧执行域死亡证明、模型路径变化及回调晚到；已保存chunk不得重新推理，外部Ambiguous不得借本机续推规则重发。
3. 核对客户端收尾：后台已成功时，本地清理失败是否可能覆盖成功；停止中状态能否过早变终态；关闭/切工作区/Activity重建后，旧响应是否仍能写入新状态。对既有已修问题标注对应回归，不重复当作新缺陷。
4. 每项结论给出文件与行号、最短事件顺序、预期/实际行为、已有测试覆盖范围。静态可证实的问题与仅缺实际运行证据的风险分列。可附最小复现测试建议或补丁文本，但不直接应用生产修改。

建议入口：`crates/linewise-bootstrap/src/processing_api.rs`、`processing_queue.rs`、`native_stage.rs`、`asr_chunk_stage.rs`及对应tests；`crates/linewise-ffi/src/android_audio_platform.rs`；Flutter `lib/src/workspace/controller.dart`、`platform.dart`；Android `NativeChunkBroker.kt`、`LocalWhisperSession.kt`与取消/退出处理。按实际源码搜索定位，不假定文件名等同完整调用链。

已有材料：`validation/reviews/android-chunk-recovery-plan.md`、`validation/windows-shutdown-asr-serialization-20261018-01.json`、`validation/native-text-streaming-upgrade-20261018-01.json`、`validation/android-ctc-jni-adapter-20261018-01.json`。既有媒体诊断竞态审计仅覆盖其声明范围，不自动覆盖所有队列路径；也不要重复做已经交付的发布/许可证审计。

交付 `validation/reviews/glm53-cancel-recovery-audit-20261018.md`，仅新增该报告及报告明确引用的小型证据文件。报告末尾列出新增文件、实际执行过的检查和仍需真机/GUI确认的项目；交Codex核对后及时定向Git提交。

本轮不修改业务代码、生成桥文件、依赖、冻结源或旧证据；不运行Cargo/Flutter/Gradle、模型、GUI、音频、ADB、设备安装、数据库写操作或外部服务；不读取凭据。模型资源预检保持用户已确认的4GiB，SDK与模型不并行。发现需要执行或改代码的复现，先交具体方案，由Codex统一安排执行窗口。
