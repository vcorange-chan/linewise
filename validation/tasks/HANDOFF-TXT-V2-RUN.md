# TXT V2 实测已完成：不要重复推理

当前状态（2026-10-24）：真实模型与冷重开已经完成，人工试听按用户要求放最后。

- 独立原树：D:/Projects/Linewise-ctc-boundary-20261024，模型源码698fb752，实测证据提交84ea2f9。
- 已合入独立整合树：D:/Projects/Linewise-integration-20261020，分支codex/native-integration-20261020，52a4ebc；发布master和e80候选未覆盖。
- 只需读validation/natural-txt-v2-runtime-20261024-01.json。实际模型59个CTC词、780个VAD观察帧；5原句→4播放单元，其中1个合并两句粗块，词时间仍未核定。
- 私例：D:/Projects/Linewise-ctc-boundary-20261024/target/natural-txt-v2-20261024-01/。first.execution.json原始字段是监督器尚未核模型时的记录；正式validation收条已经用响应原件验证真实模型，不回改原始日志。
- 316字符全文和课程拼接一致；两OS进程同UUID回执字节相同、全表计数和原件摘要不变。私例bin的ORT已移到.absent-after-first以验证重放，禁止将此目录重新当首次推理环境。
- GUI阶段由主代理和已分配子代理执行：新增tool/natural_txt_playback_validation.dart，复制私例数据库到新GUI私根后，用真实FFI/MediaKit读已存课程；不导入、不跑模型、不调云。课程ID和全文ID在正式收条中。
- 当前自动检查：target/integrated-v2-rust-20261024-02/execution.json，完整工作区测试/Clippy进行中；先查终态，不重复启动。首轮01全仓fmt含历史差异已保留，本批修改Rust文件格式已单独通过。
- 接手者只做被明确分配的一个模块，不读全项目。没有新模块卡就先交回当前状态，由主代理派发。不得合主线、发布、重发旧任务或要求用户试听。

用户持续授权：同类短样本、单模型串行、监测内存、不并行重型构建，低内存可直接开发验证；不扩大到长课/多模型并行。资源实测仍如实保存。
用户停止规则：本周剩余低于20%停止新开发/构建/推理，收集在途证据后交接。