# 06 · Class Diagram：EditOp v2 与核心领域类型（U0Schema 落地结构）

> 当前发布范围（ADR-CODEX-06，2026-10-18）：本轮极客版验收本地模型文件导入、校验、私有保存及重启使用；图中 OTA 下载、断点续传、更新回滚和 CDN 为后续设计，不是当前实现或本轮发布门。后续云端回退也须有真实已配置能力；当前无模型或无可用服务时明确提示，不虚构自动回退。

> 事实源：06 v2 §3.2/§3.4/§3.5/§3.7/§10；03-PRD §5；08 术语表。对应 06 §13 图清单 #4。
> **已按 U0Schema 落地代码绘制**（`crates/linewise-core/src/`：edit_script/learning/practice/task/cache/consent/mute；ADR-U0-01…08，2026-10-17）；图中类型名/字段与代码一致。
> Rust 习惯：`struct`/`enum`/newtype；serde 派生单源在 core，`deny_unknown_fields` 入站。

```mermaid
classDiagram
    class EditScript {
        +ops: Vec~EditOp~
        +schema_version: u32
    }
    class EditOp {
        +op: EditOpKind
        +src_span: Span
        +new_text: Option~String~ "仅 Substitute"
        +ts: Option~WordSpanRange~ "仅 Delete/Substitute；Strip 免"
        +grounded: Option~bool~ "None=未判定；false=仅角标不静音"
        +reason: Option~Reason~ "ADR-U0-05 Q14 冻结"
    }
    class EditOpKind {
        <<enumeration snake_case>>
        Keep
        Delete
        Substitute
        Strip
    }
    class Reason {
        <<enumeration（ADR-U0-05 冻结）· Delete→StutterRepeat|Filler|Interjection|NonSpeech；Substitute→AsrError|SelfCorrection；Strip→NonSpeech；Keep→无>>
        StutterRepeat
        Filler
        Interjection
        NonSpeech
        AsrError
        SelfCorrection
    }
    class Span {
        +start: u32 "Unicode 标量序数"
        +end: u32 "半开 [start,end)"
    }
    class WordSpanRange {
        +from_word: u32
        +to_word: u32
    }
    class WordSpan {
        +text: String
        +start_ms: u64
        +end_ms: u64
        +confidence: f32
    }
    class SubtitleCue {
        +id: u64
        +start_ms: u64
        +end_ms: u64
        +text: String
        +words: Vec~WordSpan~
    }
    class SentenceId {
        <<newtype>>
        +0: Uuid/string
    }
    class Fragment {
        +cue: SubtitleCue
    }
    class Sentence {
        +id: SentenceId
        +start_ms: i64
        +end_ms: i64
        +raw_text: String
        +clean_text: String
        +script: EditScript
    }
    class TextTrack {
        +kind: TrackKind
        +sentences: Vec~Sentence~
    }
    class TrackKind {
        <<enumeration>>
        Raw
        Clean
    }
    class Mode {
        <<enumeration canonical>>
        continuous
        intensive
    }
    class ViewState {
        +mode: Mode
        +current_sentence_id: SentenceId
        +tracks: Map~TrackKind,TextTrack~
        +scoring: ScoringResult
        +dictation_state: DictationState
        +srs_queue: SrsQueueSnapshot
        +quota: Option~QuotaSnapshot~
        +consent: ConsentState
        +queue_depth: u32
    }
    class ConsentState {
        +granted: bool
        +prompt_pending: bool
    }
    class DictationState {
        +composition_active: bool
        +draft_text: String
    }
    class ScoringResult {
        +sentence_id: SentenceId
        +tokens: Vec~TokenVerdict~
    }
    class TokenVerdict {
        <<enumeration（ADR-U0-05）>>
        Correct
        Marked
        Wrong
        Extra
    }
    class SrsQueueSnapshot {
        <<struct · ViewState 准入收窄（Q17：UI 不显 stability/difficulty）>>
        +due_new: u32
        +due_review: u32
        +records: Vec~SrsQueueEntry~
    }
    class SrsQueueEntry {
        <<struct · SentenceCard 对外投影（快照桥接待 ViewState 批）>>
        +sentence_id: String
        +due_at: i64
    }
    class SentenceCard {
        <<struct · srs_records 行形态；句级卡 sentence_id 单主键（ADR-U0-02）>>
        +sentence_id: String
        +due_at: i64
        +stability: f32 "落库不显 UI"
        +difficulty: f32 "落库不显 UI"
        +reps: u32
        +lapses: u32
        +last_review_at: i64 "落库不显 UI"
        +updated_at: i64 "派生快照重放时钟"
    }
    class WrongWordRecord {
        <<struct · wrong_words 行形态；非 FSRS 调度（ADR-U0-02 定案 A）>>
        +sentence_id: String
        +word: String
        +first_wrong_at: i64
        +count: u32
    }
    class QuotaSnapshot {
        +provisional: bool
        +remaining: i64
    }
    class QuotaEntitlementChanged {
        <<event>>
        +type_
        +delta
        +remaining
        +reason: Consumption|Refill|Adjust
    }
    class TaskState {
        +task_id
        +stage: Stage
        +percent: u8
        +checkpoint: Checkpoint
    }
    class Stage {
        <<enumeration typed>>
        asr
        segment
        refill
        resegment
        rewrite
        mute
        translate
        export
    }
    class Checkpoint {
        +block_index: u64
        +stage: Stage
    }
    class TaskLifecycle {
        <<enumeration snake_case · 外层七值定名冻结（ADR-U0-05 Q16）＋两终态>>
        Queued
        Active
        AwaitingRetry
        NeedsManual
        Cancelling
        Interrupted
        Restoring
        Completed "终态"
        Cancelled "终态，携 CancelSettlement"
    }
    class DispatchStep {
        <<enumeration · Active 内派发偏序（非第八生命周期态；#9 outbox）>>
        Dispatched "意图落盘，先于一切网络副作用"
        Sent
        ResponsePersisted "原始响应先落盘"
        Parsed
        StateAdvanced
    }
    class OtaState {
        <<七态主链 + 失败分支，见状态机图 09>>
        Idle / Checking / Downloading
        Paused / Verifying / Activating
        Active / Failed / Retrying
    }
    class ProcessedAudio {
        +source_audio_id
        +mute_spans: Vec~MuteSpan~
        +file_path: PathBuf
        +checksum: String
        +created_at: i64
    }
    class MuteSpan {
        +start_ms: u64
        +end_ms: u64
        +reason: MuteReason "Delete 域四值闭集（R2 收窄）；非全六值 Reason"
    }
    class MuteSpans {
        <<struct · 连续段合并/保护间隙产出；L3 时空集>>
        +spans: Vec~MuteSpan~
    }
    class ProcessedAudioContract {
        <<双断言类型级表达（ADR-U0-01）>>
        +verify_length_unchanged() "断言①渲染前后解码域 PCM 样本数相等"
        +verify_mute_spans() "区间合法性（非样本归零验证）"
    }
    class Verdict {
        <<enum · LlmProvider::verify_equivalence 返回（06 §3.6 契约目标）>>
        Pass
        Mismatch(locations)
    }
    class CancelSettlement {
        <<enum 三态（ADR-U0-03）；serde tag=kind>>
        KnownUsage(billable_ms: u64, usage_proof)
        PendingSettlement(query_proof)
        Unknown "不估算"
    }
    class PracticeEvent {
        <<struct · practice_events 行形态；append-only 端侧永不 update（ADR-U0-04）>>
        +event_id: String "字典序 tie-break"
        +device_id: String
        +local_seq: u64 "HLC 仅推荐实现"
        +material_id: String "分区键①"
        +sentence_id: String "分区键②"
        +kind: String "dictation|review|srs_rating…"
        +payload: String
        +client_ts: i64
        +server_seq: Option~i64~ "仅审计/同步游标，不参与 fold"
    }
    class FoldPartitionKey {
        <<struct · (material_id, sentence_id)>>
    }
    class FoldSortKey {
        <<struct · (device_id, local_seq, event_id 字典序)>>
    }
    class TranslationCacheKey {
        <<struct · 五元组（ADR-U0-07，发布前冻结）>>
        +normalize_algo_version: u32
        +src_lang: String
        +tgt_lang: String
        +sentence_hash: String
        +context: Option~String~ "公共域恒 None"
    }
    class CacheEntryClass {
        <<enumeration · 缓存隐私分类（ADR-U0-07；区别于同意流 scope）>>
        Public
        PrivateNeverPublic
    }

    EditScript *-- EditOp
    EditOp --> EditOpKind
    EditOp --> Span : src_span
    EditOp --> WordSpanRange : ts?（Strip 免）
    EditOp --> Reason
    SubtitleCue *-- WordSpan : words 挂点（M6 补）
    Fragment --> SubtitleCue
    Sentence --> SentenceId
    Sentence *-- EditScript : raw→clean
    TextTrack --> TrackKind
    TextTrack *-- Sentence
    ViewState --> Mode
    ViewState --> SentenceId
    ViewState --> TextTrack : raw|clean
    ViewState --> ScoringResult
    ViewState --> DictationState
    ViewState --> SrsQueueSnapshot
    ViewState --> QuotaSnapshot : provisional ≤3
    ViewState --> ConsentState
    SrsQueueSnapshot *-- SrsQueueEntry
    SrsQueueEntry ..> SentenceCard : 投影（stability/difficulty 等内部字段留 core）
    SentenceCard ..> PracticeEvent : 由事件流 fold 重放（ADR-U0-02/04）
    WrongWordRecord --> SentenceId
    TaskState --> Stage
    TaskState --> TaskLifecycle : lifecycle_state
    TaskState --> Checkpoint
    TaskLifecycle ..> DispatchStep : Active 内偏序（ADR-U0-05）
    TaskLifecycle ..> CancelSettlement : Cancelled 携三态（ADR-U0-03）
    PracticeEvent --> FoldPartitionKey
    PracticeEvent --> FoldSortKey
    ScoringResult --> SentenceId
    ProcessedAudio *-- MuteSpan
    MuteSpans *-- MuteSpan
    ProcessedAudioContract ..> MuteSpans : 双断言（ADR-U0-01）
    TranslationCacheKey ..> CacheEntryClass : 隐私分治（ADR-U0-07）
```

## EditOp v2 字段规则矩阵（06 §3.5；ADR-U0-05 Q14）

| op | new_text | ts（WordSpanRange） | grounded | 静音 | 合法 reason | 语义 |
|---|---|---|---|---|---|---|
| Keep | 无 | 无 | — | 否 | 无 | 原文保留 |
| Delete | 无 | **有** | 逐条判定 | 是（grounded=true 且对齐成功） | StutterRepeat/Filler/Interjection/NonSpeech | 结巴/填充词等，入免责词表 |
| Substitute | **有** | **有** | 逐条判定；false=仅角标 | 默认否（ASR 错字场景可选） | AsrError/SelfCorrection | 保留原词，音近/形近后校验 |
| Strip | 无 | **免** | 保留 src_span 与 reason | **否** | 仅 NonSpeech | 非语音标记（[音乐]/♪） |

- 硬约束：ts 仅 Delete/Substitute 有；Strip 免音频 ts；`grounded=false` 永不静音、永不自动进判分基准。
- SentenceId newtype 贯穿**编辑脚本/判分/复习三表**。
- schema_version：EditOp 升级 → domain_schema_version +1 → storage 迁移（§3.4）。

## ViewState 准入（§3.2）

- 只含业务语义，不含布局/颜色/层级；canonical 语义词表 golden。
- 每字段须两个独立代码库真实消费者，至少一个人机 UI 壳；headless golden 可占一席不可占二席。
- provisional 逃生舱上限 3 个，一周期复核未获第二消费者自动移除；`quota` 为首例。


## 落地代码对照（crates/linewise-core/src/，2026-10-17）

| 图中类型 | 代码位置 | ADR |
|---|---|---|
| EditScript/EditOp/EditOpKind/Reason/Span | edit_script.rs（EDIT_SCRIPT_SCHEMA_VERSION=2，serde deny_unknown_fields） | ADR-U0-05 Q14 |
| SentenceCard/WrongWordRecord | learning.rs | ADR-U0-02（定案 A：句级卡＋错词记录入 wrong_words 表，非 FSRS 卡） |
| SrsQueueSnapshot/SrsQueueEntry | fsrs.rs（DailyQueue 为纯调度中间量；快照对外只露 sentence_id/due_at/档位统计，桥接待 ViewState 批） | ADR-U0-02 Q17（ViewState 准入：无 stability/difficulty） |
| PracticeEvent/FoldPartitionKey/FoldSortKey | practice.rs（sort_for_fold；server_seq 不参与排序） | ADR-U0-04 |
| TaskLifecycle（七值＋两终态）/Stage（八值）/DispatchStep/CancelSettlement | task.rs（validate_dispatch_order） | ADR-U0-03／ADR-U0-05 Q16/Q21 |
| TranslationCacheKey/CacheEntryClass | cache.rs（public_key 恒 context=None） | ADR-U0-07 |
| ConsentState（granted/prompt_pending，无 scope 字段） | consent.rs | ADR-U0-05 Q13 |
| MuteSpan/MuteSpans/ProcessedAudioContract | mute.rs（双断言类型级表达） | ADR-U0-01 |
| ProviderError 六态/RetryClass | linewise-providers/src/error.rs（非本 crate） | ADR-U0-06 |

> 销账：Q13（ADR-U0-05：scope 无枚举一揽子授权）、Q14（ADR-U0-05：Reason 六值冻结，见上）、Q15（ADR-U0-05：TokenVerdict 四值 Correct/Marked/Wrong/Extra，ScoringResult 删 extra_words）、Q16（ADR-U0-05：外层七值定名、迁移表落地）、Q17（ADR-U0-02 定案 A：fsrs_state 五字段冻结、句级卡）均已裁定并落地代码。