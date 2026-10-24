# 可选清洗与翻译失败保全（2026-10-25）

范围：共享 App preparation 内核；没有运行模型、第三方 API、正式数据库或客户端安装包。

已修：
- 清洗、核对、翻译的可选失败保留安全 JSON category/line/column、编辑规则与操作位置，或适配器已有脱敏状态、业务码、请求号、原因；不复制任意解码器回显的原文或 ProviderError 自由文本。
- 历史 code-only PermanentRejected 回放仅在精确 task/request hash、Sent checkpoint 和终态审计相符时保原文降级；不改已发记录，不重发。输入身份、原件、存储及取消错误继续严格处理。
- 缺译文不撤销可靠原文原声或其他句子；清洗版译文失败保留已有原版初译，后续媒体回退也保留本次诊断。
- 原有候选 CAS、用户选择、媒体及播放位置不被候选计算改动；未新增队列或状态机。

定向证据：
- App preparation_failure_retention 2 项（多场景循环）与 inline_course_preparation 12 项通过：schema、明确拒绝、未知结果、旧 code-only 拒绝、输入 hash 冲突；响应/审计不变、重复执行无新增派发、其他译文继续、媒体回退保留原因。
- Bootstrap preparation 7、preparation_context 3、preparation_overlap 4、preparation_pipeline 5 项通过。覆盖旧显式 Prepare 字节重放、邻句上下文、取消后排空、有界重叠及未完成译文进度不冒充100%。
- App lib+新测试严格 Clippy 通过；Bootstrap lib（factory-native-ctc,factory-http,factory-sqlite）严格 Clippy 通过；相关 diff 检查通过。

限制：以上是私有 SQLite + 合成服务夹具及共享模块检查。当前真实 Astro 没有译文目标，不能据此声称真实 Astro 翻译已通过；实际新包及人工体验由主线继续验收。
