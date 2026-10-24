# Isolate invalid batch-review candidates by sentence — 2026-10-25

## Problem and change

A saved review window contained legal sentence identities and useful translations, but one script violated existing protection rules. The former `corrections()` returned `Err` for that row and discarded all other corrections in the window.

The adapter now validates schema/version and the entire ID scope before adopting anything. Duplicate or unknown IDs and malformed response structure still reject the whole response. For a validly identified sentence, the existing edit coverage/rule/basic-cleanup/audio checks run on a private clone. Its script and corresponding translation are one candidate: any failure keeps that sentence's current processor text/translation and adds an ID-specific diagnostic. Other valid rows are retained. No operation is repaired, sorted, truncated or silently omitted.

Verification counts accepted rows, not merely a syntactically valid response. A partial result remains `Failed` with its true accepted/total counts while the usable course continues. A validated reviewer translation also supersedes only that sentence's obsolete `本句翻译未完成：` projection; original dispatch audit/429 evidence and unrelated source/audio quality diagnostics remain. Legacy `batch_review: None` and request/journal bytes are unchanged.

## Evidence

11 distinct App tests passed:

- `cargo test -p linewise-app --test batch_review --test batch_review_partial`: the 8 existing cases passed; the final corrected partial test file ran 3/3.
- Actual two-sentence subset from saved response first-window correction indices 0 and 4: 199 source characters total. Test IDs/cue coordinates and baseline markers are projected. Original text, word times and reviewer script/translation are retained. HTTP envelope, reasoning and account metadata are excluded.
- Both existing-MT and failed-processor-MT cases retain the legal reviewer translation, preserve the rejected sentence's exact incoming script/MT, mark only the affected sentence and report verification `Failed`, accepted 1 / total 2. Cold reopen reuses stored original/cache with zero additional provider sends.
- Invalid sentence span coverage remains rejected for that sentence without poisoning the other translation.
- Duplicate-after-valid, unknown-after-valid and malformed-schema-after-valid responses reject even their valid prefix; no partial structural salvage occurs.
- `cargo clippy -p linewise-app --lib --test batch_review --test batch_review_partial -- -D warnings`: exit 0.

Initial fixture corrections: the mock first assumed `script=None` would not invoke the processor, although unpublished candidates deliberately revisit that state. It was changed to return a valid Keep suggestion. A later assertion assumed the processor baseline must be represented as a Keep script; the test now captures the actual review input and asserts exact script/MT preservation, allowing a genuine `None` baseline. No production validator was weakened for these corrections.

## Scope limits

The B database was read-only. Four saved windows contain 106 correction rows and 105 nonempty translation fields; this subset regression does not claim that all 105 are valid or recovered. No real API/model was called, no B course was changed, and no client package was hot-updated. Root must perform any separately authorized recovery with the new fixed build.
