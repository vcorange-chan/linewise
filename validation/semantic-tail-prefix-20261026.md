# 尾段V2离线接线收条（2026-10-26）

独立树D:/Projects/Linewise-tail-prefix-20261026，branch codex/semantic-tail-prefix-20261026，base c06ef20。接收root已写但未测试的三个Core文件并完成审查/接线。本批没有操作W、GUI、真实DB、API、模型或SDK。

## 结果

- 将严格逐句校验抽成原plan共用helper，解决草稿裁剪view trim尾空格/改变raw坐标的问题；原严格完整coverage入口保持原错误规则。
- V2只保留已证明连续prefix，整个未处理suffix由程序持有。非EOF通过整cue holdback续接；EOF只该尾段粗块+warning，不补请求。原模型response原字节与chunk不改。
- App新增显式tail包装，旧入口默认None；Bootstrap五处cloud/native入口传冻结版本。新V6冻V2、新V5仍V1、旧None/V1保持；storage同步V2 typed授权。
- 现EventLog单窗`TextTailDeferred`诊断，严格DTO和范围检查，不复制到好句，不增加表。

## 检查（全部通过，32个顶层测试）

共享target-manual-structure严格串行交接；TEMP/TMP均D。切回本树先只更新Core源mtime（字节未变），编译日志明确来自本树。

1. `cargo test -p linewise-core --lib processed_text_batch::`：16/16（包括V2新5项，旧完整覆盖/清洗/翻译/绑定规则）。
2. `cargo test -p linewise-app --test semantic_tail_prefix`：4/4。短/缺尾保留好prefix译文、EOF仅粗尾、共享cue整留、后续source无漏/无重、同raw重放send数不变；None/V1和内部坏范围不salvage。
3. `cargo test -p linewise-storage --test course_batches prefix_tail_v2`：1/1，包含三个音频tag×recorded两形态共6个发布正控、V5+V2负控。
4. `cargo test -p linewise-app --lib tail_deferred_event`：1/1，事件roundtrip、未知字段/非法范围/坏fingerprint拒绝。
5. `cargo test -p linewise-core --lib semantic_audio_identity::`：8/8，旧None/V1及路径/配方golden保持。
6. `cargo test -p linewise-bootstrap --features factory-sqlite,factory-http,factory-native-ctc --lib prefix_tail_v2`：2/2，新V6冻结、previous不升级和typed gate。
7. `cargo clippy -p linewise-core -p linewise-app -p linewise-storage -p linewise-bootstrap --features factory-sqlite,factory-http,factory-native-ctc --all-targets -- -D warnings`：exit0，27.40s。
8. `git diff --check`：通过。

原实际故障仅作来源字段说明，未重跑或改写：T2/observer-course-3-gen2-primary-batch0-rejected.json。旧真实任务已由root确认Cancelled。本批未对该任务重新派发，不宣称新包真实验收。

集成注意：本树基线早于root后续MT/ASR/word整合。processing_queue.rs、course_batch_pipeline.rs以及Core/App逐句增强字段若发生冲突，需保留其它分支的FinalTextOrigin/最终正文翻译规则，再把同一逐句逻辑放到新共用helper；本批不改变那些规则。
