# 已验证前缀与程序持有后缀（2026-10-26）

沿用已答的共用边界：ASR/文字服务商继续增加，各端和外部命令共用Rust；本轮只修来源覆盖的局部保留，不引入新服务、补尾请求、历史任务升级或新的诊断表。

## 实际问题与新规则

真实Ark原件完整返回stop及168候选，来源覆盖0..1438，pending_tail声明1438..1465，实际来源有1466单元。旧严格规则拒绝整响应，导致整窗只保留1粗块。原件和这次拒绝事实保留。

新受理V6任务冻结`hold_unclaimed_suffix_v2`。V2对原始完整source plan使用与旧严格入口相同的逐句校验，先证明从0开始的连续prefix；不重建trim视图、不修写模型JSON、不把非法tail标成模型成功。所有内部gap/overlap/重排、越界、错误source_binding仍全拒。可选清洗/译文字段继续按各句既有规则处理。

只有已证明连续prefix且仅尾部未完整声明时，程序持有cursor..N的**全部**后缀。非EOF沿已有retained_raw和完整原始cue holdback续接；prefix和tail共用原始cue时仍整cue留到下一窗，不凭文字边界截音频。EOF不发新请求，只把未确认后缀作为原文原声粗块并给该尾段具体warning；好prefix不复制这个红标。

## 版本与多入口

App保留原`prepare_semantic_primary`，默认tail=None保持旧严格行为；Bootstrap五处cloud/native主处理调用新包装并传同UUID冻结版本。新V6选择V2、新V5仍V1；previous None/V1完全保持原值。V2进入已有tail identity wrapper，旧None/V1字符串golden不变。storage的typed gate接受V6+V2、拒V5+V2，三种音频标签及recorded变体共用发布授权。

## 诊断与重放

现EventLog新增`TextTailDeferred`，每逻辑请求窗口一个小事件：request_fingerprint及TailCoverageRecovery（绑定hash、已验证/总单元数、原model_pending_tail、EOF和typed reason）。没有文稿、音频、reasoning或凭据。严格Deserialize拒未知字段/坏范围；不用新SQLite表或孤儿收条。

原始response保留原字节，chunk也保留原response。再次处理使用相同原件确定性重算；本次进程内同窗口事件去重。该事件说明部分覆盖尚未完成，不代替发布、对齐或译文成功证据。

本轮只做源码和离线SQLite/受控provider验证，未启动真实API/模型/App或新第三课实验。记录见validation/semantic-tail-prefix-20261026.md。
