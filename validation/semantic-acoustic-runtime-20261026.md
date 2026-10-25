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
