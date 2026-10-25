# Semantic native recording admission scope (2026-10-26)

## Actual failure

A new request reusing the saved ASR source reached its final reviewed semantic sentences, then alignment failed before any new native dispatch. The local executor's recorded-response key was based on pure provider configuration plus logical request. It could therefore return a previous request's raw native original. `OfflineCtcProvider::decode_response_for` correctly required the current request's admitted model and stopped native stage, and rejected that foreign original with `semantic_alignment_saved_admission_missing`.

A read-only SQLite transaction after the requests were settled confirmed request `01a17546-c111-7c5a-8e5d-45746e16db7d` had one native alignment admission and ten native stages, while retry request `01a1755f-7eca-76e4-9ef0-fa71702efba0` had zero admissions and zero native stages. Both had by then been cancelled at generation 1. No database state was modified for diagnosis.

The mismatch was a cache ownership error: pure model configuration was suitable for course-plan identity, but too broad for originals containing an admitted job's native permit, owner/generation and actual-exit evidence. Independent AcousticOnly originals used the same provider/journal namespace and had the same exposure.

## Minimal correction

`semantic_provider` now derives its **recording** provider identity from the unchanged pure configuration identity plus an immutable admission hash of request UUID and file envelope. Both semantic CTC and AcousticOnly operations use this single provider instance.

- Same request and file envelope retain a stable recording namespace across owner/generation changes during resume.
- Different request UUIDs, or a different file envelope, do not consume one another's permit-bound local originals.
- `semantic_provider_identity` and course-plan fingerprints remain pure configuration identities with unchanged bytes.
- ASR provider identity, complete manifest/global ASR reuse and source originals are unchanged.
- Existing native admission, exact artifact/request/model/hash validation, owner/generation/cancellation checks and actual-exit guards remain unchanged. No global native-stage search, foreign-permit adoption or new recovery protocol was added.

## Offline regression

Two targeted tests passed. A real SQLite checkpoint journal and the actual executor prove that both local operations send once for one admission, reuse its own saved response, and dispatch separately for another UUID with identical logical input rather than consuming that first original. Configuration-only controls verify same-admission stability across resume owner/generation changes, changed-envelope separation and unchanged pure plan identity. The native transport itself is not called; no model/ASR/API was run.

Installed-app continuation and full-course completion remain real acceptance work for the main task.
