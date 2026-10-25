# CTC + Silero parent scope correction (2026-10-26)

## Actual failure and cause

The first new Windows acceptance course stopped as `needs_manual` with `course_batch.parent_scope_changed`. Read-only SQLite inspection of request `01a17546-c111-7c5a-8e5d-45746e16db7d` found generation 1, owner `ffi-25688-0`, term 1, cancellation false, and the same global worker. No production/publication rows had been committed. The inspected payload SHA256 was `0f5adab6d0aa2960ba11e44d8082d62c5166885d5ff7798499d8e0108ae11a76`.

The newly wired semantic producer correctly included the frozen `offline_alignment.acoustic` configuration in `local-semantic-ctc-silero-v1`. Storage's separately reconstructed parent identity still called the old CTC-only helper and ignored that acoustic configuration. The wiring change updated the producer but missed this existing consumer. This is a shared service contract/consumer enumeration error, not evidence of a changed worker or native exit.

For the actual frozen payload, the producer provider identity ends in `25e71688d193691301581f51268e2dcefc3d753dba0973e8d9db2927b159ec05`, while old storage reconstructed CTC-only `e80391cfe968e5d86fcba172216addf1f48a2a9c54267620bc4599760e25e183`. After the recorded-source, tail, fallback, twenty-minute and source-budget wrappers, the actual producer scope is `semantic-source-budget-v1:e97f01a547a3be342d3904f6486dcd1e2a11e5c500d5bfdc3d6db256d7c046b3`; old storage expected `semantic-source-budget-v1:54d45be11914536064e57dd496a89e65711febd5d50e04b44e37d706916c9c5c`.

## Correction and boundaries

- Core now owns one pure `semantic_ctc_silero_provider_identity` helper. Bootstrap's actual native producer and storage's frozen-parent reconstruction both call it.
- Its serialization matches the producer's already-existing CTC + Silero identity byte for byte; it does not change the saved task's plan, ASR request or originals.
- Storage reads the admitted acoustic model path and default/explicit boundary policy, rejecting unknown/invalid fields. The ordinary CTC-only path is unchanged.
- Parent identity equality, worker identity/term, generation, cancellation, lifecycle, deleted-task and native actual-exit checks are not weakened.
- No SQLite writes, new task, external API, ASR rerun or model inference was performed during diagnosis or verification.

## Targeted offline verification

- SQLite publication regression: 2 tests passed, covering five audio entry variants (desktop source, recorded source, PCM, native local, native cloud) with the frozen V6 + CTC + Silero + twenty-minute configuration. Negative controls reject omitted/wrong Silero identity, changed acoustic policy, wrong owner term, wrong generation and cancellation.
- The producer byte-equivalence regression uses the actual frozen model/job paths and requires the existing `25e71688...59ec05` provider identity. It passed (1 test), including byte-equivalence to the existing producer identity and identity changes for another Silero model or boundary policy.

Real installed-application resume and full three-course completion remain separate acceptance work owned by the main task.
