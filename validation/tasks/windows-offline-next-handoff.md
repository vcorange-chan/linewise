# Windows 原生离线接续 — 2026-10-23

## 当前状态

- 独立工作区：`D:/Projects/Linewise-integration-20261020`，分支`codex/native-integration-20261020`；主仓库`D:/Projects/Linewise`和已发布版本未被本批改动。
- 累计 **61/65 = 93.8%**；本轮只新增关闭#20，#19此前已通过。发布云基线59/65未由本批改变。当前细目看`validation/releases/native-offline-current-20261022.md`。
- 最新源码批次`0199ef0`：已知CTC失败时只回退相关可靠Whisper原范围粗块，38项检查/strict0；尚未进入安装包。纯TXT/无CTC配置路线不变，0.5未降低。
- 最新固定安装候选仍`7acaac6f`：Windows ZIP/setup与manifest在`target/geek-release`；已构建0、实际包内DLL对健康资料复制件读写/连接重开1/0、integrity ok/FK0。未安装/发布。

## 先读这些，不必重读历史快照

1. `validation/windows-gpu-cancel-recovery-20261023-01.json`：真实75秒GPU取消、进程中断、同UUID冷恢复及完整比较器通过，关闭#20。
2. `validation/offline-whisper-coarse-fallback-20261023-01.json`：0199源码及38项检查；旧v1 UUID不静默升级新v2，ASR/Align请求身份未改。
3. `validation/windows-course-continuity-package-20261023-02.json`：固定7aca包的实际组件/复制件证据。
4. `validation/windows-database-origin-correction-20261023-01.json`：真实用户数据库健康，旧缺页归因作废。
5. `validation/tasks/offline-ctc-sentence-evaluation-20261022.md`：句级方案是评估；弱词时间尚未获准直接作为可靠位置。

## 已有成果及证据边界

- #19此前真实新GUI从空库完成GPU英文短课、保存、播放、普通退出及另OS进程重开；`validation/windows-gpu-offline-gui-import-20261022-01.json`。没有用户运行Python/PyTorch依赖。
- #20固定7aca包+已编译7a1测试壳，在75秒/3块自然素材上：取消保留2完整块，冷重开仍Cancelled、不出现Resume；另一组prefix1时杀自有进程树，Interrupted后显式Resume，只产出后缀[1,2]，原块/输入/计划/收条不变，manifest及课程完成。
- 真实恢复收条：`target/windows-gpu-offline-recovery-run-20261023-05/{execution.json,verification-final.json}`，比较器3项全通过；4个OS阶段0/0/预期-1/0，无残留原生进程。不是新人工试听、CTC成功或长任务验收。
- 已编译测试AOT来源在`target/windows-gpu-offline-recovery-run-20261022-02/developer-build.json`；后续05复用它，没有重编。当前build/Release是开发target，交付只取固定ZIP/setup。
- 前三次工具失败02/03/04保留：Windows扩展路径写法、PS自动转换时间字符串、退出后空路径竞态。05已修；不要为观察失败重启仍活的进程，不把旧失败改成成功。
- ASR局部词时间、逐句翻译、接缝保粗块、处理音轨失败原文原声同事务回退及完成提示已在7aca。见ADR-CODEX-13及对应validation；真实job11保存ASR重放全文78,711字符保留，**完整原任务续跑尚未验**。

## 剩余四项，保持原范围

- #21：自然TXT真实CTC完整链；现严格对齐仍有低分拒绝，阅读稿不等于精确课程。
- #33：真实TXT对齐成品逐词/逐句播放；粗块或句级可用不能冒签词级。
- #62：自然长课GPU推理、播放并行、取消后资源释放。400MB仅优化目标；已有4小时合成PCM不能替代自然推理。
- #63：完整GUI本机推理中的取消/异常/关闭/重启。新短样本补了恢复证据，旧整窗卡死根因仍未知，不能宣称彻底修复。

## 当前并行准备

- 最新长测02保留原UUID `01a16834-2fe6-7fb9-8fbb-f96181df34db` 的11块/330秒，完整链尚未完成；BLANK_AUDIO相关块已accepted，首因未能确定，AB暂态断言/未及时保存catch是具体工具缺口。工具修复与19项检查见validation/windows-gpu-long-driver-20261023-03.json。下一次只用`run-gpu-long-20261023-03.ps1`：先新固定AOT、封存root02整目录，再long-resume原UUID，核旧11个raw/receipt不变；完成后另一素材取消并实采资源。不要重新导入同一长课，也不要重跑旧01/02。

- 长课开发驱动已补齐并通过定向检查：见validation/windows-gpu-long-driver-20261023-01.json。long-complete原MP4走生产解码/GPU并播放只读种子旧课；long-cancel用另一素材，取消后四时点须外层实采ACK。尚未运行长模型；一小时首轮不等于四小时通过。外层runner在C:/Users/1/Documents/OMP/working/windows-offline-20261022/run-gpu-long-20261023-02.ps1。01因工具跨句AB在新识别前失败，已仅修当前句循环并7项/strict通过；见validation/windows-gpu-long-driver-20261023-02.json。下一批固定干净提交build，再run，不覆盖01。
- CTC已有完整概率词证据的诊断汇总已完成：3测试/2报告/strict0，见validation/ctc-saved-sentence-evaluation-20261023-01.json；用户句级试听采用选择仍待答，不改生产门槛、不跑模型。文件所有权`crates/linewise-media/examples/ctc_sentence_report.rs`；主代理协调Cargo/模型窗口。
- 下一次出包应合并需要交付的源码批次再从干净固定提交构建，不要每改一处重新打包。继续每批验证后明确Git提交。

## CTC事实：不要盲目重复旧模型实验

- 自然20.160秒首词Anyways分数0.222<0.5；同一概率的Rust/TorchAudio第一词结果一致。原Torch与ONNX前1000帧argmax差0、最大logprob差0.00216675，未发现该样本导出差异。
- 加真实前文的24.949秒对照中首词升0.796，但同后缀低词6→9；没有整体通过。原后缀PCM逐字节保留。结论与诊断入口见`validation/ctc-{natural,original-forward,context}-attribution-20261022-01.json`。
- 已存reference报告其实有完整word_evidence：natural48词/6低词，context59词/14低词；当时把整段作为1句。优先按core本地划句重映射，不新跑推理。
- 0.5仍是历史严格门槛；CTC低词的句级采纳只有评估授权，不造时间/补置信度/把试听当完整词级。

## 数据与运行纪律

- 正式Windows App曾按用户要求卸载，资料保留。真实桌面库schema19、5,091,328B/1243页，SHA`f02b6487426090acbb0a3afca64a4502f96eeadc6df74850a5f3fa03f8a011c8`，稳定封存复制件integrity ok/FK0，2课程/3句/11任务/20原件/62checkpoint。
- Codex MSIX可把Roaming映射到LocalCache；普通提权/ShellExecute不保证真实桌面路径。确需查正式路径时复用既有Explorer FindWindowSW桌面代理并验证resolved来源。旧79页副本/WAL来源不代表用户数据丢失；不要清库、恢复残缺candidate、删WAL或自动重发未知任务。
- 本树schema20；只用私有复制件/空库，不能静默迁移正式schema19或覆盖安装。设置保留是本地用户资料，不是安装包内置key。
- 模型实验默认空闲3.5GiB、单模型串行；本轮75秒结束且所有阶段均高于门槛。后续不据此前短样本授权降低长课门槛。
- 不同模型服务身份固定进任务；功能页不重复验证服务，保存设置才检查且失败仍保存并逐项红字。产品不做上传前费用提示/检查。

## 复用构建资产

- CUDA worker：`target/native-cuda-worker-20261022-01/Release/linewise-whisper-worker.exe`，SHA`1cf5a6829334dd9e23815c6289b04eb10d1c4dccc2866dcf718b7ddbfbf85014`，固定whisper.cpp d1be6fde/sm89；不要再冷编51分钟。
- Whisper模型：`target/offline-assets-20261022-01/ggml-base-q5_1.bin`；CTC：`target/ctc-export-20261022-01/english-ls960.onnx`；ORT：`target/offline-assets-20261022-01/runtime/onnxruntime.dll`，1.22.0。
- `CARGO_HOME=D:/Rustlang/cargo`、`RUSTUP_HOME=D:/Rustlang/rustup`、`CARGO_TARGET_DIR=D:/Rustlang/rust-target`，Cargo `--offline --locked -j1`；Flutter/Pub在D:/flutter，`PUB_CACHE=D:/flutter/pub-cache`。
- C:/Users/1/Documents/OMP/working内Python/PS是开发验收辅助，不是客户端运行依赖。品牌素材`C:/Users/1/Documents/OMP/brand`不动。
