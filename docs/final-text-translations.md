# Final-text bounded translations v1

Only newly frozen `translation_recipe=final_text_bounded_v1` together with V6 enables this pass. `neighbor_context_v1` keeps its original behavior, even when old jobs are resumed. Optional TranslateBatch `completion=None` is omitted from JSON; old prompts, registry identities and serialized requests stay unchanged.

A row starts with Primary provenance. Only a successfully adopted Review replacement changes it to Review; a failed review keeps Primary. Coarse playback merges retain the sorted member set: all Primary uses Primary, any adopted Review member assigns the final block to its frozen Review profile. Notices, account balance and errors never determine provenance. Missing Review configuration is a local failure, never permission to switch to Primary.

The pass begins after the actual final candidate is formed. A nonempty translation whose language and SHA match the selected text is retained; matching withdrawn candidates are reusable. Other items are translated in existing bounded windows grouped by origin. Requests bind the final texts, ordered origin members, version and frozen registry. The response can only supply translations. It cannot edit/resegment text or audio. Stored raw/Unknown use the existing journal and executor. Dynamic cache subsets do not alter deterministic retry windows. Optional failure leaves the course usable and states which translations remain missing.

## Shared admission wiring

- GUI `WorkspaceController.importAudio` (controller.dart around1904) creates `preparation.translation_recipe=neighbor_context_v1`, without choosing text_batch_recipe. Windows/Android and agent import use this normal controller route.
- `WorkspaceController.prepare` around1966 creates queue_prepare's separate optional recipe. It is not the V6 audio import default; leave it unchanged for this feature.
- `queue_transport.dart` queue_audio forwards preparation unchanged; queue_prepare moves its recipe into the typed command. FFI and `linewise-headless` queue_submit deserialize the same ProcessingCommand; they do not add another preparation default.
- Shared new-admission decision is `QueueIngress::freeze_text_batch_recipe` in bootstrap/processing_queue.rs (around459–539). It already distinguishes previous commands from fresh admission and auto-selects V6.
- Implemented shared admission rule: only fresh audio admission with an automatically selected V6 recipe freezes `FinalTextBoundedV1`. On an existing UUID, freeze the previous command's exact translation recipe; never upgrade a Neighbor command. A prior Final command retried by an older GUI must recover its already frozen Final value instead of replacing it with the GUI's Neighbor initial value. Explicit V6+Neighbor remains a supported legacy opt-out. Settle recipe selection before final validation/hash creation; reject an explicit changed recipe for an existing UUID.
- Four offline admission fixtures cover all three audio command roots, old None/frozen Neighbor replay, explicit V6+Neighbor legacy opt-out, old-client retry of a frozen Final command, and rejection of explicit recipe changes. Normal GUI-shaped JSON and headless queue_submit reach this same freeze function. queue_prepare and offline early-return paths are unchanged. No Flutter/FFI code duplicates the selection rule.

This isolated branch does not change the running integration worktree, any SDK, real course DB, review permissions or word-target alignment. Its text_batch_semantic changes are limited to Row/source_row provenance, successful Review replacement, pre-binding MT retention and materialize metadata; align_semantic_rows/adopt_semantic_endpoints/bind_text_edits are untouched.

## Focused validation

Passed App final_translation_tests (4), provider final_translation_contract_tests (3), and core final_text_translation_recipe_tests (1). The public V6 fixture covers coarse merging, optional successful/failed review provenance, legacy opt-out and saved-response replay. Strict core/App/provider-http library clippy passed with warnings denied; bootstrap library check passed with factory-native-ctc,factory-http,factory-sqlite. All fixtures are offline; no API, model, SDK or running-course mutation was performed. The safe review-failure observation is an earlier independent commit, not part of this feature.

Retained translations are reusable only for the exact canonical source span, ordered origin member set and final text SHA. Identical text at another position or from a different author role is not interchangeable. Optional completion metadata or derived repair rejection keeps the established candidate and records only MT diagnostics. The original candidate, journal, raw evidence and request identity still pass their existing strict validation; storage/identity failures are never broadly caught.

Shared-admission follow-up: final_translation_admission_tests 4/4 passed; strict bootstrap library clippy passed with factory-native-ctc,factory-http,factory-sqlite and warnings denied. The shared target core package alone was cleaned first, and compilation logs name this independent source root. No SDK, model or external provider call was made.
