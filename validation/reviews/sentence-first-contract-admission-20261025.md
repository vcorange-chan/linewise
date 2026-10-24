# Sentence-first contract and admission — 2026-10-25

## Frozen compatibility contract

`AudioFileRequest.sentence_policy` and `CourseBatchPlan.sentence_policy` are optional, omitted for historical `None`. New queued GUI audio imports explicitly save `sentence_first_v1` in the outbox before sending; retry/reopen reuse that field. An accepted UUID cannot add/remove its policy. The policy participates in the plan/course/window and recorded-import fingerprints, independently of translation language or review Disabled/Configured. ASR provider identity and `LocalAsrRequest` bytes remain unchanged.

The shared English implementation reuses the existing complete-sentence and original-timing helpers. Length alone no longer splits a single long sentence. Non-English retains the accepted model semantic group without a length-only split; further local non-English grammar refinement is not implemented. Missing safe internal timing keeps a marked coarse range. No bad grouping response is repaired into success.

## Entry migration map

| Entry | This batch |
| --- | --- |
| New Windows/Android GUI queued file audio, supported chunk-capability cloud ASR | Explicit new policy → existing batch plan → shared App sentence construction |
| New queued GPU Whisper plus configured text services | Same policy → existing native/recorded producer → shared App construction |
| New queued audio using a whole-file-only adapter | Freeze the existing recorded text-batch recipe, record its ASR response once, then shared text batches; this does **not** add audio chunk/prefix capability |
| Pure Windows English offline | Existing original/local complete-sentence route retained; GUI does not inject text/review policy or cause online calls |
| Old pending/accepted audio UUIDs without the field | No upgrade, old bytes/behavior retained |
| Headless/other clients using `queue_submit` audio | Can explicitly send the same optional field; omission keeps legacy behavior |
| Legacy nonqueue direct audio APIs | New explicit policy is rejected before work rather than silently ignored; use the shared queue |
| Subtitle imports, general TXT/API alignment, local-transcript import | Not migrated to this new optional policy in this batch; existing individual policies stay. Do not claim universal entry coverage |

## Actual checks

This engine batch: **8 Rust + 62 Dart tests passed**.

- Core plan identity test: 1. `None` JSON bytes round-trip unchanged; Some changes plan/course/window IDs.
- `audio_preparation_admission`: 6. Frozen independent policy, old/new UUID conflict, no invented chunk capability, direct API rejects silent legacy fallback.
- `sentence_policy_queue`: 1. Real public queue/private SQLite/PCM with a synthetic whole-file-only ASR. One original ASR call, one semantic grouping call, one complete long sentence; persisted production plan carries the policy. Cold reopen/replay adds zero ASR/text calls. The ASR wire has no sentence-policy field.
- `processing_queue_test.dart` + `sentence_policy_transport_test.dart`: 62. New intent persists/reopens/retries, old pending bytes stay legacy, both desktop/native transport forward policy, pure offline remains original.
- Bootstrap library and the two named tests strict Clippy: exit 0.
- Four changed Dart production/test files analyze: no issues.

The companion `validation/sentence-first-shared-policy-20261025-01.json` records the pipeline agent's **49 distinct Rust cases** and strict checks, including the original 205-Latin/13.1-second sentence remaining one unit versus historical None producing two. Combined: **57 Rust + 62 Dart = 119 distinct tests**. This is synthetic/module/public-command acceptance, not a new package or actual model/device listening acceptance.

First-check corrections: the existing new-GUI complete-command fixture initially expected no new field and failed; only that new-intent expectation was updated, while old-pending absence checks remain. The Core test command initially omitted `--lib` and compiled other Core test targets whose filters ran zero cases; those are not counted as passed. No API/model or production A database was used or changed.
