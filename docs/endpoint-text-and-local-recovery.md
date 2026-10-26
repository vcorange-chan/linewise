# V7 连续终点协议与局部来源回退

用户裁定：2026-10-26，修补真实第三课暴露的来源范围错误与整窗回退；保留已发布 rc.3，先离线复用本次原件验证，不重跑语音识别。

## 变化点和共用边界

服务商、平台与入口会增加，沿用已确认的边界：Rust core 负责来源覆盖、候选采纳、局部回退；providers 共用文字协议和流式解包；app/bootstrap 执行同一业务；Flutter/headless 只收集与展示。无需按方舟、Kimi、Claude等另写处理链。商业账号、计费、远端课程管理不在本批范围。

## 模型填写终点，程序推导起点

新受理的联合文字处理使用 `endpoint_processed_text_v7`，既有操作名不变，请求 `schema_version=2`。响应示意：

```json
{"schema_version":2,"source_binding":"exact-input-binding","sentences":[{"source_end":8,"processed_text":"A complete sentence.","deleted_ranges":[],"translation":null}],"pending_tail":false}
```

- 模型逐字阅读不可变来源，按语义形成整句，输出加工稿及其译文，不重复抄写原稿。
- 每句只声明半开范围的终点。程序令第一句起点为0，下一句起点为上一句终点；不要求模型重复填写这些起点。
- 终点必须严格递增并位于本窗口内。来源绑定、加工稿允许操作、删除凭证和译文归属继续检查；自动推导起点不证明语义正确。
- `pending_tail=true` 只用于窗口切断且后文尚未到达的剩余后缀。已到全文末尾不得继续等不存在的后文。删除凭证仍使用精确来源范围，不能因简化句界协议而扩大删词权限。
- 不修改历史 V6 请求、提示词、供应商身份、原件或 UUID。V7 配方和 schema 显式进入请求身份；未来语义变化应另行版本化，不能修改旧请求的含义。

## 局部错误只影响对应来源

先执行既有严格校验。若来源绑定正确、范围可解释且仅相邻候选有重叠或缺口，新策略将相关冲突组拒绝，程序另行生成该来源的原文原声粗块；其余独立可靠候选、加工稿与匹配译文保留。原件不被重写，不把排序、截断或猜范围伪装成模型成功。

程序生成的回退范围必须与其他采用范围连续、无重复、覆盖全部已认领来源。回退处不继承被拒候选的清洗脚本和译文，只对该处记录原因；不把一条批次诊断贴满全部正常句子。粗块不冒充已精确分句或声音对齐。

身份不符、未知协议、不可解析响应，以及无法证明局部边界的非法范围，仍明确失败或沿用原文粗块兜底；不能宣称任意损坏结果均可局部挽救。V7 非递增或越界终点不自动剪裁成合法终点。

核对结果的局部错误保留该范围内已有可靠主处理结果；必要时扩大到完整主处理句界，避免只拼接半句。其余互不相交的合法核对修正仍可采用。核对服务失败继续沿用主处理，不重新识别。

## 原件回归与交付口径

本次使用保存的方舟第二窗口363候选、第三窗口295候选及对应不可变原稿，只做离线重放。检查完整来源覆盖、无重复、可靠候选及其译文保留、仅局部清洗/译文停用、旧严格配方仍拒绝原错误。原稿、私有响应与密钥不提交仓库。

另外保留首窗口151句/28尾部来源单元的空白归属修复：纯空白的字节交叉不能充当共享语音，但真实共享词仍须保留。151句保留不代表151句声音均已对齐。

源码、离线检查、安装包、真实制课和人工试听分别记录；本批完成源码回归后再决定包更新，不覆盖当前已发布版本或给旧任务套新解释。


## 本批实际验证（2026-10-26）

核心26、真实保存原件回放1、providers14次执行（13不同）、App/storage/bootstrap23项均通过；相关实际features严格检查及24对文档漂移检查通过。两真实候选响应分别从363/295项保留208/261项原样正文及译文，其余按具体范围/可选增强原因回退，不丢原文。私有原件回放使用持久课程的原文粗块，未重建历史完整wire/request身份，故不据此宣称可重解释已受理V6。

用户随后批准模型执行优化：任务内复用CTC/Silero、减少重复时间定位、记录加载/推理等分项耗时、已知局部声学失败继续基本课程。媒体可复用接口已另批提交；平台生命周期接线、真实模型效果和安装包尚待。本轮后续真实第三课服务组合明确为ElevenLabs文件ASR、Kimi联合文字处理、DeepSeek核对，用户已确认补充额度。


## 任务内原生模型复用和声音局部降级（源码完成，候选待构建）

Windows平台每个已认领任务按request_id、generation和worker lease持有至多一个CTC、一个Silero会话；模型、运行库、实际会话配置变更失效，任务结束释放。共享media提供可变借用API，旧消耗式API仍明确释放。每次推理重建取消注册、评估收集、VAD recurrent state/context，模型复用不等于复用上次输入、结果或取消信号。同步调用退出后才授予原生退出证明；闲置权重可留到本任务收尾，取消回执不代替退出。

同一完整PCM的Silero观察只缓存一份，键包含真实PCM、模型、运行库和策略/采样配方，命中时仍核对PCM。数字指标由显式开发观察出口记录，写入失败不能覆盖成功原件。原CTC原件仍先保存，再尝试可选声音修整。Android保留默认平台生命周期实现，接收共用协议/局部降级；本轮不声称已给Android JNI加Windows会话缓存。

已知安全的未执行可选声音能力缺失只记具体稳定原因并保留可靠正文/译文/句子；坏词范围只撤对应词精确增强并维护source-map，不撤整段可靠词。不吞取消、未退出、Unknown、原件/身份变化、存储失败或未知原因。现有历史错误未保存具体detail，不能倒推本次唯一marker已确定。

真实两短窗和Windows原生端口验收见[收条](../validation/native-model-job-reuse-integration-20261026.json)。用户要求候选交付后单独新跑第三视频，组合ElevenLabs文件ASR、Kimi文本、DeepSeek核对；本次新指令允许该轮真实识别，修补阶段仍未重跑任何识别。

## Actual recorded audio bounds (2026-10-26)

A frozen V7 file-source batch opts into the shared provider recorded-duration decoder after raw response persistence. The duration comes from the accepted PCM slice schedule, not vendor audio_duration_secs. Zero-width edge cues can retain complete original text as coarse ranges while independently reliable word spans remain unchanged. No word duration is invented. Inverted/overlapping/out-of-recording base ranges still fail. Default/historical direct decoders and V6 source jobs do not adopt this projection. ASR provider identity, logical request bytes, saved response hash and task ID are unchanged; a saved rejected original is reparsed without granting a new dispatch. Unknown original responses remain non-resendable.

Kimi K2.6 has an explicit optional native mode: low maps to thinking.disabled and medium to thinking.enabled, without an unsupported reasoning budget. Prompt mode and its frozen contract remain unchanged. The new mode has a separate contract fingerprint, so changing a task's text settings cannot reinterpret its old request. See the official model README: https://huggingface.co/moonshotai/Kimi-K2.6/blob/main/README.md .

An independent ASR producer immediately commits a Failed/Stopped observation before queueing its error receipt. This observation neither cancels usable text work nor releases the owned active slot. The consumer and real-exit handshake retain their existing authority.
