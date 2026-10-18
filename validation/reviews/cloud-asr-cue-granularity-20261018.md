# F1：云 ASR cue 粒度对切句与静音的影响

2026-10-18 初审只读；以下初审结论按修正前源码保留。范围仅为父目录 `gpt-cloud-asr-review-ds.md:32–35` 的 F1，不代表模型质量或完整业务验收。用户随后已采纳 A，源修正和待验证状态见文末续记。

## 结论

**三家源片段粒度确实不同，但“ElevenLabs 必然生成逐词课程句”不成立。** `SubtitleCue` 在实际链中是带时间的输入片段，共享 App 另做语义分组与二次切句，能跨多个词级 cue 合成一句。应保留 F1 的粒度差异与下游影响，收窄其必然退化结论；尚无三家同输入、完整制课结果的对照实测。

| 当前适配器 | 实际 cue 来源 | 证据 |
| --- | --- | --- |
| OpenAI Whisper | 每个 segment 一 cue，收集范围内的 words | `crates/linewise-providers/src/cloud_asr.rs:563–618` |
| ElevenLabs | 每个 word 一 cue；spacing 附在前 cue 的 text，首部 spacing 暂存；每 cue 保留一个原 WordSpan | 同文件 `633–680` |
| 豆包文件流式 | 每个 definite utterance 一 cue，带合法 words；不合法词表清空但不造词戳 | `crates/linewise-providers/src/cloud_asr/doubao.rs:365–412` |

segment、utterance 本来也不等于产品语义句，简单把三家改成“每 cue 一句”不能保证同粒度。三家当前词置信度均可为 `None`；不能用 segment logprob 或固定数字填成词概率。

## 实际下游链与副作用

1. **不是 cue 直接变课程句。** 音频识别原件经 executor 保存后才解码，再进入 `group_and_store`（`linewise-app/src/audio_import.rs:105–108,130–132`）。共享链为线性化 → `group_cues` → `segment_cues` → `resegment`（`linewise-app/src/lib.rs:269–303,338–351`）。分组是源 cue 索引的完整有序划分，允许一组含多个词级 cue。合句时间取这些 cue 的最小 start / 最大 end，拼接其 words；词序不符就丢弃词证据，不均分时间（`linewise-core/src/segmentation.rs:254,353–395`）。

2. **分块和二切结果可能不同。** 分组请求最多 64 cues、4096 字符、32KiB；超限使用有界分块及接缝复核（`linewise-app/src/grouping.rs:21–23,280–318,324–435`）。词级 cue 更容易触及 cue 数限制，可能增加分组/接缝请求，改变上下文与检查点。二切阈值是时长 >25s、CJK >24 字、拉丁 >180 字符，先按 cue 边界切，单个超长 cue 才尝试词边界（`linewise-core/src/resegment.rs:29–35,197–267`）。因此细粒度提供更多可切边界，不能承诺三家输出句界相同；但也不是自动逐词切开。

3. **有一个具体文本差异。** Eleven 已保存原 spacing，而共享 `join_cue_texts` 在非 CJK cue 间再插一个空格（`cloud_asr.rs:640–649`；`segmentation.rs:369–372,417–431`）。现有测试输入 `Hello`、spacing ` `、`world.` 解码为 `Hello ` 与 `world.`；若分到同一句，按当前代码得到 `Hello  world.`，与 OpenAI 单 cue 的 `Hello world.` 不逐字相等。这是静态可推导路径，本轮未执行。词序校验可通过，所以不会因双空格自动拒收；需明确原空白与合句连接符的规则，不能未经批准直接 trim、重排或重建原文。

4. **整理、翻译与静音按最终句运行。** 整理循环使用 `material.sentences`，不是源 cues（`linewise-app/src/preparation.rs:70,97,107,155`）。若语义分组确实返回很多单词句，才会增加逐句工作，且删除单个填充词会触发单句改动率 >20% 回退（`linewise-core/src/guard.rs:347–368`）；这是分组输出的条件性后果，不是 Eleven cue 粒度必然导致。

5. **静音依赖词证据，不按 cue 个数静音。** `plan_mute` 校验完整词序、单调词戳、grounded Delete 及完整词区间，再以原词起止加保护带生成区间（`linewise-core/src/mute.rs:73–148`；App 调用 `linewise-app/src/playback.rs:205–212`）。当前 `None` 置信度合法保留词戳，但不授权自动静音：`mute.rs:92–94` 及 `tests/mute_planning.rs:94` 明确要求降级。因此此时云 ASR 的未知置信度静音限制与“一词一 cue”是两个问题；不能靠合并 cue 获得静音授权，也不能伪造 confidence。

改变 cue 划分还会改变分组请求、源索引范围和句 ID（`segmentation.rs:114`），需处理已有原件重放与身份版本；本件不修改这些规则。

## 现有测试覆盖与缺口

- `linewise-providers/tests/cloud_asr_contract.rs:142–216` 有真实本机 HTTP 协议控制：原始响应字节保全、OpenAI/Eleven 解码后 text 拼接、词戳与 `None`。**未经过完整 App 分组、二切、整理与静音对照。**
- 共享 core 已有多 cue 合句/原时间 min-max（`segmentation.rs:501,543`）、脚本感知连接符（`:562,576`）、cue/word 两类超长二切（`resegment.rs:466,528`）及未知置信度不静音控制。这些证明相应能力，不证明三家真实识别输出等价；本轮未重跑。
- 后续最小集成对照应包含：相同声明原文及词戳的三种源结构、已有 spacing、无空格文字、超过 64 词、超长句与合法 Delete；分别比较最终文本/句界/词戳、请求数量和静音降级。不能要求真实三家 ASR 自然输出逐字完全相同，也不能补造缺失时间或概率来凑对照。

## 两条可行方案（待用户选择）

**A．保留源粒度，由共享切句收敛产品行为（推荐）。** 明确 cue 是时间片段；继续复用现有分组与二切。获批后针对上述集成缺口与空白连接规则做窄修，不在每家适配器再造一套语义切句。优点是保留 Eleven 最细源证据；代价是更多 cue 可能增加分组请求，最终句界也不能预先保证跨厂商一致。

**B．Eleven 适配器先聚合为有界片段，再交共享切句。** 用获批的标点/spacing/长度规则取连续原文子串，保留全部原 WordSpan，时间仅取实际首尾证据；不将启发式片段冒称语义句。可减少 cue 数，但需处理缩写、无标点、CJK、长停顿、非语音事件等边界，并引入新的适配规则/身份兼容成本。它仍不能使其天然等同 OpenAI segment 或豆包 utterance。

**初审待裁定项（历史）：** 要求统一的是最终课程行为，还是适配器 cue 结构也必须接近；是否接受 A 的细粒度请求成本；最终合句需保留原空白字节，还是另定统一连接符规则。初审推荐 A，当时尚未实施任何归一化或时间轴改动。

## 用户裁定与窄修续记（2026-10-18）

用户已同意 **A：各家适配统一字段、时间、词戳和错误，共享 Rust 统一拼接与切句；不在各家再实现语义切句。** 本批仅修 `linewise-core/src/segmentation.rs::join_cue_texts`：任一侧已有 Unicode 空白时不再补空格；已有空白、标点和片段内部文本不 trim、不 collapse，缺空格英语/CJK 的原连接规则保留。厂商 word cues、原响应字节、词戳和原请求身份未改。

新增源控制（**尚未执行**）：

- core 现有脚本连接控制保留，新增已存在空白、两侧显式空白、制表/换行/NBSP、标点和词序不变断言。
- `linewise-app/tests/asr_cue_granularity.rs` 用明确声明的段级与含 spacing 词级输入，各自经实际 App/executor/SQLite 分组保存：断言最终 `Hello world.`、原词时间与 `None` 完整保留、原 raw/linear cues 和已保存响应不变、分组请求仍含原 cues/processing_version=1、完成 UUID 重放不新增 ASR/分组调用。夹具不执行云服务或模型，不主张厂商真实识别质量。

版本/恢复边界已由根确认：完成 UUID 或已有 Material 直接重放旧产物，不迁移；已有原件和分组、尚未落 Material 的任务恢复时，沿原 request/raw/组索引用修正后的共享 join 派生文本，不因本修正重发外部请求。不会为了复现旧双空格缺陷另加 legacy 拼接实现。`NORMALIZE_ALGO_VERSION` 是句 hash 规范化版本，并非此拼接算法；本批不乱升它或既有 grouping/processing 请求版本。定向验证交根代理统一运行，当前只记录源码与控制已写，不能标为测试通过或新包已包含。

## 主代理实际验证

原48522的共享切句19项及App集成1项均实际0；段级与词级声明输入得到相同课程文本，原始响应/词戳/请求原片段保留，UUID重放无额外调用。随后原70496全workspace/all-targets/all-features严格Clippy实际0。完整证据及日志SHA见validation/cloud-asr-audit-fixes-20261018-01.json；不是三家真实识别质量或最新安装包验收。
