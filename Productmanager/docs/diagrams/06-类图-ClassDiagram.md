# 06 · Class Diagram：EditOp v2 与核心领域类型（目标结构）

> 事实源：06 v2 §3.2/§3.4/§3.5/§3.7/§10；03-PRD §5；08 术语表。对应 06 §13 图清单 #4。
> **按目标结构绘制，不按现行骨架**（现骨架 EditOp 三变体无 Strip/src_span/ts/grounded/reason，属已知契约破缺 M2，06 §1）。
> Rust 习惯：`struct`/`enum`/newtype；serde 派生单源在 core，`deny_unknown_fields` 入站。

```mermaid
classDiagram
    class EditScript {
        +ops: Vec~EditOp~
        +schema_version: u32
    }
    class EditOp {
        +op: OpKind
        +src_span: Span
        +new_text: Option~String~
        +ts: Option~WordSpanRange~
        +grounded: Option~bool~
        +reason: Option~Reason~
    }
    class OpKind {
        <<enumeration>>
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
        +start: usize
        +end: usize
    }
    class WordSpanRange {
        +from_word: u32
        +to_word: u32
    }
    class WordSpan {
        +text: String
        +start_ms: i64
        +end_ms: i64
        +confidence: f32
    }
    class SubtitleCue {
        +index: u32
        +start_ms: i64
        +end_ms: i64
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
        +due_new: u32
        +due_review: u32
        +records: Vec~SrsRecord~
    }
    class SrsRecord {
        +sentence_id: SentenceId
        +due_at: i64
        +fsrs_state: {stability,difficulty,lapses,reps,last_review_at}（不进 ViewState）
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
        +start_ms: i64
        +end_ms: i64
        +reason
    }
    class Verdict {
        <<enum>>
        Pass
        Mismatch(locations)
    }
    class CancelSettlement {
        <<enum 三态>>
        KnownUsage(billable_ms, 凭证)
        PendingSettlement(查询凭证)
        Unknown
    }

    EditScript *-- EditOp
    EditOp --> OpKind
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
    SrsQueueSnapshot *-- SrsRecord
    TaskState --> Stage
    TaskState --> Checkpoint
    ScoringResult --> SentenceId
    ProcessedAudio *-- MuteSpan
```

## EditOp v2 字段规则矩阵（06 §3.5 + 裁定 B2）

| op | new_text | ts（WordSpanRange） | grounded | 静音 | 语义 |
|---|---|---|---|---|---|
| Keep | 无 | 无 | — | 否 | 原文保留 |
| Delete | 无 | **有** | 逐条判定 | 是（grounded=true 且对齐成功） | 结巴/填充词等，入免责词表 |
| Substitute | **有** | **有** | 逐条判定；false=仅角标 | 默认否（ASR 错字场景可选） | 保留原词，音近/形近后校验 |
| Strip | 无 | **免** | 保留 src_span 与 reason | **否** | 非语音标记（[音乐]/♪） |

- 硬约束：ts 仅 Delete/Substitute 有；Strip 免音频 ts；`grounded=false` 永不静音、永不自动进判分基准。
- SentenceId newtype 贯穿**编辑脚本/判分/复习三表**。
- schema_version：EditOp 升级 → domain_schema_version +1 → storage 迁移（§3.4）。

## ViewState 准入（§3.2）

- 只含业务语义，不含布局/颜色/层级；canonical 语义词表 golden。
- 每字段须两个独立代码库真实消费者，至少一个人机 UI 壳；headless golden 可占一席不可占二席。
- provisional 逃生舱上限 3 个，一周期复核未获第二消费者自动移除；`quota` 为首例。

> 销账：Q13（ADR-U0-05：scope 无枚举一揽子授权）、Q14（ADR-U0-05：Reason 六值冻结，见上）、Q15（ADR-U0-05：TokenVerdict 四值 Correct/Marked/Wrong/Extra，ScoringResult 删 extra_words）、Q16（ADR-U0-05：外层七值定名、迁移表落地）、Q17（ADR-U0-02 定案 A：fsrs_state 五字段冻结、句级卡）均已裁定。
