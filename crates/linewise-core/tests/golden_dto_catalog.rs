//! Golden ③：命令/事件目录 golden——现有 DTO 类型序列化全集快照（06 §4.2 L0）。
//!
//! 命令/事件目录本体（ViewState 全 schema、CloudConsentChanged 等事件枚举）随
//! 各自批次落地；本目录冻结**现有**复合 DTO 的全形态：每个条目同时断言
//! 序列化往返一致后快照。闭集纯枚举的字面量全集归 Golden ④ canonical 词表；
//! EditOp 全形态归 Golden ①。

mod common;

use common::{assert_golden, json_of};
use linewise_core::{
    CancelSettlement, ConsentState, DispatchOrderError, DispatchStep, EditOp, EditOpKind,
    EditScript, EquivalenceVerdict, FoldDuplicateKey, FoldPartitionKey, FoldSortKey, GuardRule,
    GuardViolation, MuteReason, MuteSpan, MuteSpans, PracticeEvent, ProcessedAudioContract, Reason,
    RewriteGuardOutcome, ScoreOutcome, ScoringResult, SentenceCard, Span, Subtitle, SubtitleCue,
    TextTrack, TokenDiff, TokenScore, TokenVerdict, TranslationCacheKey, ValidationError,
    ValidationRule, WordSpan, WordSpanRange, WrongWordRecord, EDIT_SCRIPT_SCHEMA_VERSION,
};
use serde_json::{Map, Value};

fn practice_event(server_seq: Option<i64>) -> PracticeEvent {
    PracticeEvent {
        event_id: "evt-0001".to_string(),
        device_id: "dev-a".to_string(),
        local_seq: 42,
        material_id: "mat-0007".to_string(),
        sentence_id: "cue-0003".to_string(),
        kind: "dictation".to_string(),
        payload: r#"{"verdict":"correct"}"#.to_string(),
        client_ts: 1_763_000_000_000,
        server_seq,
    }
}

/// TokenScore 载荷构造（判分条目共用）。
fn token(
    verdict: TokenVerdict,
    expected: Option<&str>,
    actual: Option<&str>,
    span: Option<Span>,
) -> TokenScore {
    TokenScore {
        verdict,
        expected: expected.map(str::to_string),
        actual: actual.map(str::to_string),
        span,
    }
}

fn subtitle_cue(words: Vec<WordSpan>) -> SubtitleCue {
    SubtitleCue {
        end_estimated: false,
        id: 7,
        start_ms: 0,
        end_ms: 900,
        text: "hello world".to_string(),
        words,
    }
}

fn subtitle() -> Subtitle {
    Subtitle {
        cues: vec![
            subtitle_cue(vec![
                WordSpan {
                    start_ms: 0,
                    end_ms: 400,
                    text: "hello".to_string(),
                    confidence: Some(0.9),
                },
                WordSpan {
                    start_ms: 500,
                    end_ms: 900,
                    text: "world".to_string(),
                    confidence: Some(0.82),
                },
            ]),
            SubtitleCue {
                end_estimated: false,
                id: 8,
                start_ms: 1000,
                end_ms: 1500,
                text: "uh fine".to_string(),
                words: Vec::new(),
            },
        ],
        lang: "en".to_string(),
    }
}

fn mute_spans() -> MuteSpans {
    MuteSpans {
        spans: vec![
            MuteSpan {
                start_ms: 0,
                end_ms: 400,
                reason: MuteReason::Filler,
            },
            MuteSpan {
                start_ms: 500,
                end_ms: 900,
                reason: MuteReason::StutterRepeat,
            },
        ],
    }
}

fn edit_script() -> EditScript {
    EditScript {
        ops: vec![EditOp {
            op: EditOpKind::Delete,
            src_span: Span { start: 0, end: 2 },
            new_text: None,
            ts: Some(WordSpanRange {
                from_word: 0,
                to_word: 1,
            }),
            grounded: Some(true),
            reason: Some(Reason::Filler),
        }],
        schema_version: EDIT_SCRIPT_SCHEMA_VERSION,
    }
}

#[test]
fn golden_dto_catalog() {
    let mut catalog = Map::new();

    macro_rules! entry {
        ($name:literal => $ty:ty => [$($value:expr),* $(,)?]) => {{
            let mut forms: Vec<Value> = Vec::new();
            $(
                let value: $ty = $value;
                let json = json_of(&value);
                let back: $ty = serde_json::from_value(json.clone())
                    .unwrap_or_else(|e| panic!("目录条目 {} 形态反序列化失败: {e}", $name));
                assert_eq!(back, value, "目录条目 {} 往返不一致", $name);
                forms.push(json);
            )*
            catalog.insert($name.to_string(), Value::Array(forms));
        }};
    }

    entry!("ValidationError" => ValidationError => [
        ValidationError { rule: ValidationRule::GraphemeBoundary, detail: "op[0] src_span 切开 grapheme cluster".to_string() },
        ValidationError { rule: ValidationRule::UngroundedNoMute, detail: "op[1] grounded=false（无据修正）不得携带静音 ts".to_string() },
    ]);
    entry!("DispatchOrderError" => DispatchOrderError => [
        DispatchOrderError::MissingDispatched { first: DispatchStep::Sent },
        DispatchOrderError::OutOfOrder { at: 1, prev: DispatchStep::Parsed, next: DispatchStep::Sent },
    ]);
    entry!("PracticeEvent" => PracticeEvent => [
        practice_event(Some(1001)),
        practice_event(None),
    ]);
    entry!("FoldPartitionKey" => FoldPartitionKey => [
        FoldPartitionKey { material_id: "mat-0007".to_string(), sentence_id: "cue-0003".to_string() },
    ]);
    entry!("FoldSortKey" => FoldSortKey => [
        FoldSortKey { device_id: "dev-a".to_string(), local_seq: 42, event_id: "evt-0001".to_string() },
    ]);
    entry!("FoldDuplicateKey" => FoldDuplicateKey => [
        FoldDuplicateKey { at: 3, event_id: "evt-0001".to_string() },
    ]);
    entry!("SentenceCard" => SentenceCard => [
        SentenceCard {
            sentence_id: "cue-0003".to_string(),
            due_at: 1_763_088_000_000,
            stability: 3.2,
            difficulty: 5.1,
            reps: 2,
            lapses: 0,
            last_review_at: 1_763_000_000_000,
            updated_at: 1_763_000_060_000,
        },
    ]);
    entry!("WrongWordRecord" => WrongWordRecord => [
        WrongWordRecord { sentence_id: "cue-0003".to_string(), word: "rhythm".to_string(), first_wrong_at: 1_763_000_000_000, count: 3 },
    ]);
    entry!("TranslationCacheKey" => TranslationCacheKey => [
        TranslationCacheKey::public_key(2, "en".to_string(), "zh-CN".to_string(), "9f2c1a".to_string()),
        TranslationCacheKey {
            normalize_algo_version: 2,
            src_lang: "en".to_string(),
            tgt_lang: "zh-CN".to_string(),
            sentence_hash: "9f2c1a".to_string(),
            context: Some("course:42".to_string()),
        },
    ]);
    entry!("ScoringResult" => ScoringResult => [
        ScoringResult {
            sentence_id: "cue-0003".to_string(),
            tokens: vec![
                token(TokenVerdict::Correct, Some("the"), Some("the"), Some(Span { start: 0, end: 3 })),
                token(TokenVerdict::Marked, Some("their"), Some("there"), Some(Span { start: 4, end: 9 })),
                token(TokenVerdict::Wrong, Some("rhythm"), None, Some(Span { start: 10, end: 16 })),
                token(TokenVerdict::Extra, None, Some("big"), None),
            ],
        },
    ]);
    entry!("MuteSpan" => MuteSpan => [
        MuteSpan { start_ms: 0, end_ms: 400, reason: MuteReason::Filler },
    ]);
    entry!("MuteSpans" => MuteSpans => [MuteSpans::default(), mute_spans()]);
    entry!("ProcessedAudioContract" => ProcessedAudioContract => [
        ProcessedAudioContract {
            source_pcm_samples: 2_880_000,
            rendered_pcm_samples: 2_880_000,
            sample_rate_hz: 48_000,
            mute_spans: mute_spans(),
        },
    ]);
    entry!("WordSpan" => WordSpan => [
        WordSpan { start_ms: 120, end_ms: 340, text: "hello".to_string(), confidence: Some(0.87) },
    ]);
    entry!("WordSpanRange" => WordSpanRange => [WordSpanRange { from_word: 2, to_word: 5 }]);
    entry!("Span" => Span => [Span { start: 3, end: 8 }]);
    entry!("SubtitleCue" => SubtitleCue => [
        subtitle_cue(vec![WordSpan { start_ms: 0, end_ms: 400, text: "hello".to_string(), confidence: Some(0.9) }]),
        subtitle_cue(Vec::new()),
    ]);
    entry!("Subtitle" => Subtitle => [subtitle()]);
    entry!("TextTrack" => TextTrack => [
        TextTrack { raw: subtitle(), cleaned: Subtitle { cues: vec![subtitle_cue(Vec::new())], lang: "en".to_string() }, edit_script: edit_script() },
    ]);
    entry!("ConsentState" => ConsentState => [
        ConsentState { granted: false, prompt_pending: false },
        ConsentState { granted: false, prompt_pending: true },
        ConsentState { granted: true, prompt_pending: false },
        ConsentState { granted: true, prompt_pending: true },
    ]);
    entry!("CancelSettlement" => CancelSettlement => [
        CancelSettlement::KnownUsage { billable_ms: 12_345, usage_proof: "provider-receipt:task-42".to_string() },
        CancelSettlement::PendingSettlement { query_proof: "task-42:audit-trail".to_string() },
        CancelSettlement::Unknown,
    ]);
    entry!("EditScript" => EditScript => [edit_script()]);
    entry!("GuardViolation" => GuardViolation => [
        GuardViolation {
            rule: GuardRule::ImmutableToken,
            detail: "op[1] 不可变 token（数字/日期/金额）被改动: \"12\" Span { start: 9, end: 11 }".to_string(),
        },
    ]);
    entry!("EquivalenceVerdict" => EquivalenceVerdict => [
        EquivalenceVerdict::Pass,
        EquivalenceVerdict::Mismatch { locations: vec!["数字 12 被改为 13".to_string()] },
    ]);
    entry!("RewriteGuardOutcome" => RewriteGuardOutcome => [
        RewriteGuardOutcome::Accept,
        RewriteGuardOutcome::RuleRollback {
            violations: vec![GuardViolation {
                rule: GuardRule::ReasonWhitelist,
                detail: "op[0] 越权编辑".to_string(),
            }],
        },
        RewriteGuardOutcome::SemanticRollback { locations: vec!["op[1] 数字 12 → 13".to_string()] },
    ]);
    entry!("TokenDiff" => TokenDiff => [
        TokenDiff::Removed { word: "uh".to_string(), src_span: Span { start: 0, end: 2 } },
        TokenDiff::Replaced {
            original: "teh".to_string(),
            replacement: "the".to_string(),
            src_span: Span { start: 0, end: 3 },
        },
        TokenDiff::Inserted { word: "one".to_string(), src_span: Span { start: 2, end: 5 } },
    ]);
    entry!("ScoreOutcome" => ScoreOutcome => [
        ScoreOutcome::Scored(ScoringResult {
            sentence_id: "cue-0003".to_string(),
            tokens: vec![
                token(TokenVerdict::Correct, Some("the"), Some("the"), Some(Span { start: 0, end: 3 })),
                token(TokenVerdict::Marked, Some("their"), Some("there"), Some(Span { start: 4, end: 9 })),
                token(TokenVerdict::Wrong, Some("rhythm"), None, Some(Span { start: 10, end: 16 })),
                token(TokenVerdict::Extra, None, Some("big"), None),
            ],
        }),
        ScoreOutcome::CompositionActive,
    ]);

    // 目录自检：Stage/生命周期等闭集枚举不入本目录（归 ④ canonical 词表），
    // 防两套 golden 对同一字面量集重复记账。
    assert_eq!(catalog.len(), 27, "DTO 目录条目计数漂移");

    assert_golden("dto_catalog", &Value::Object(catalog));
}
