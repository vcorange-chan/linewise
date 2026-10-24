# Shared candidate media and explicit optional review adoption — 2026-10-25

## Implemented scope

- New `PrepareCourseRequest.batch_review: Some(...)` uses the same unpublished candidate/review kernel, then an asynchronous completion callback, then one matching text/media publication transaction. Legacy `None` keeps its original synchronous callback and serialized command behavior.
- Shared `media::prepare_candidate_media` renders immutable same-length PCM through the existing renderer. Both whole-course explicit preparation and the audio append adapter can call it. The append scope merges already verified prefix mutes with the new batch; it does not review the previous prefix.
- The helper verifies raw media using the supplied candidate snapshot, allowing a first unpublished batch without reading a nonexistent live course. Original checksum/cancellation/identity failures remain errors.
- Optional rendering failure keeps a matching existing published text/audio version when available. Append fallback retains the previous selected clean file/mutes and only discards the new batch's unmanufactured edits. A raw fallback is used when no matching processed baseline exists.
- Fallback translations must match the actual retained text hash. Existing matching translations are reused; otherwise that text is translated through the existing recorded/cache path. Unknown responses are not resent, and a clean-text translation is never retagged as a raw-text translation. Failed replacement remains explicitly marked and the draft/raw/cache stays available.
- Media-free explicit preparation publishes actual paired `None` assets through the storage port. It does not create dummy audio or silently ignore the new mode.
- A successful batch review removes only its superseded `批次核对未完成：` diagnostic. Acoustic/coarse/cleanup diagnostics stay.

## Executed checks

24 distinct tests passed:

| Command target | Passed |
| --- | ---: |
| `cargo test -p linewise-app --test batch_review` | 8 |
| Bootstrap `--features factory-media,factory-sqlite --lib media::fallback_tests` | 9 |
| Bootstrap `--features factory-media,factory-sqlite --test preparation_review_adoption` | 3 |
| Bootstrap `--features factory-media,factory-sqlite --lib media::acoustic_tests` | 4 |

Strict checks passed:

- `cargo clippy -p linewise-app --lib --test batch_review -- -D warnings`
- `cargo clippy -p linewise-bootstrap --features factory-http,factory-native-ctc,factory-sqlite --lib --test preparation_review_adoption -- -D warnings`

The three public queued tests use synthetic recorded services, actual private SQLite and, for the audio case, real PCM/WAV rendering. They prove text-only adoption/cold replay, reviewer HTTP failure retaining the main draft and translation with matching audio, and source-only disabled review with no translation. They also assert no duplicate per-sentence LLM verification and exactly one batch review when configured. Reopen/replay adds no provider calls.

## First failures and corrections

- A first media test filter used the source filename instead of its module and matched zero tests; it was corrected to `media::fallback_tests` and all 9 actually ran. A separate partial-name `--exact` filter also matched zero; it was corrected and was never counted as a pass.
- The first public fixture used only `um hello.`; deleting its filler exceeded the existing conservative edit allowance, so the valid fallback retained the raw sentence. The fixture was replaced by the already-supported complete sentence `um we can go home now`, keeping the same production validation. All 3 then passed.
- A rerun encountered the parallel append module's missing `SentenceAnalysis` import. Its owning agent fixed that import; the public 3 and acoustic 4 checks were then rerun successfully.
- Media-only integration compilation shows the two existing optional-native `encode` dead-code warnings; the normal full-native feature strict command above passes with no warnings. No warning suppression or unrelated source change was made.

## Not claimed

This is module/public-queue acceptance using synthetic services. It is not real-vendor recognition/translation acceptance, a new Windows/Android package, device playback, or proof that the separately owned audio append gate is integrated. The current real GUI experiment and published binaries were not modified by these tests. The audio gate must publish each new reviewed batch only once; final media/EOF processing must not re-review an entire growing prefix.

## Follow-up: batch EOF does not repeat full-course review

The queued audio completion adapter now reuses the already adopted batch result only for explicit new review mode and a fully persisted cursor whose material ID, plan fingerprint, sentence counts and complete Material hash match. Legacy `None`, incomplete/mismatched cursors and non-batch preparation retain the final candidate/media gate. An identical completed course reused by an explicitly admitted new parent does not need another review.

Two additional Bootstrap library tests passed in the pipeline agent's same full-native verification run (`reviewed_batch_completion_tests`): exact complete-prefix reuse versus partial/changed prefix, and legacy/new non-batch gate retention. The pipeline owner separately reports its native/public audio-gate tests; those results are not counted again among this module's original 24. Its full-feature library and selected audio-pipeline strict checks also passed with this queue change present. No API, model or installed binary was invoked by these checks.
