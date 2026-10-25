# V6 semantic acoustic runtime wiring (2026-10-26)

## Shared boundary

All text/ASR providers share the Rust semantic audio adapter. Explicit acoustic model selection opts into the existing complete CTC + Silero V2 original. Historical selections without acoustic keep the exact V5 identity. Account/payment/sync, a second queue, new timing algorithms and automatic migration of saved jobs are outside this change.

## First batch

- Fixed semantic configuration dropping Silero and lazy admission binding dropping its model.
- Explicit acoustic semantic windows now run the existing Windows V2 complete CTC -> Silero observation transport. Android accepts the same V2 permit and calls the same report encoder after its complete CTC JNI session returns.
- Saved semantic decoding verifies native artifact, model, PCM, Silero and runtime bindings, then uses supplied semantic units with the same Core V2 planner. Internal punctuation cannot silently re-split a supplied unit. CTC confidence and original word times remain unchanged.
- Missing endpoint CTC retains its existing 60-second maximum and bounded neighborhood fallback. Reliable ASR endpoints still bypass CTC; this batch alone does not establish independent Silero execution for that reliable path.
- Offline semantic-window controls: 5 passed, including new V2 low-word/strict-failed observation replay and artifact tamper rejection. No model session, external API or SDK build was started.

## Packaging limits

Android Gradle packages ONNX Runtime 1.22.0 and JNI libraries, plus licenses/notices. It does not package CTC or Silero model weights. Device model installation/configuration and actual APK acceptance remain separate work. Windows/Android packages have not yet been built or installed from this batch.

## Second batch: independent Silero execution

- `NativeStageOperation::AcousticOnly` is an explicit operation with source PCM, frozen Silero model/policy, exact source subtitle JSON and `source_words`/`source_envelopes` provenance. It reuses the existing Align JSON stage kind, native permit, process binding, immutable original, cancellation and real exit protocol. It has no CTC evaluation/binding.
- Windows and Android use the same `acoustic_only_raw` transport tail. It calls the existing Silero inference and Core acoustic range refinement without opening CTC. Reliable ASR timing therefore requires one Silero session per processed source batch, rather than a redundant full-audio CTC traversal.
- Source envelopes are explicit coarse evidence. The old `refine_audio` word requirement remains unchanged; the new envelope entry shares only inference and range calculation. Empty words remain empty and coarse flags remain visible. Unresolved semantic endpoints can be observed using original ASR cue envelopes without inventing sentence clocks.
- Derived playback ranges never trim the original evidence, and are bounded by neighbouring sentence envelopes. ASR source text/words and complete CTC originals remain unchanged. Optional Silero failure keeps original playback and a diagnostic; integrity and cancellation failures do not become successful refinement.
- Local CTC still runs only for missing semantic cut points, in the existing at-most-60-second neighbourhoods and bounded fallback search. Its explicit Silero V2 receipt is distinct from the independent AcousticOnly receipt.
- Alignment progress begins on the first actual local request and closes after the complete neighbourhood loop. Reliable ASR timing with zero CTC requests does not invent an Alignment inference event. Independent Acoustic progress spans its single real provider call and result validation; failures/cancellation have terminal failure/stopped states.
- Offline checks completed: semantic App 20/20 (both source-word and source-envelope paths), JNI native controls 9/9, Core acoustic 12/12, explicit media envelope/legacy-word protection 1/1, storage native-stage 14/14 and purge 6/6. FFI + tests compile check passed. Final progress and historical identity checks are recorded after completion below.
- No model loading, external API, SDK build or installation was performed by this agent. Full actual courses and package/device acceptance remain the root task's responsibility.

- Historical identity-only rerun was stopped at the root request to prioritise new product acceptance; it is not recorded as passed. Earlier frozen-identity code/tests remain intact. No further historical preservation work was added.

- Final actual stage assertion passed: one real independent Silero batch saves Acoustic Completed with 2 items, with no fabricated Alignment event. Cross-batch first-sentence padding is additionally bounded by the already-published preceding sentence end.
