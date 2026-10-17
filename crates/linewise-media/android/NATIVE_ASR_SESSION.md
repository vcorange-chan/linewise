# Bounded local Whisper session (platform module)

This module is not registered in MainActivity, the default queue, a foreground
service, or the Rust JVM broker. It supplies synchronous platform IO to the
shared Rust owner. It does not grant permits, compute business replay keys,
advance a durable cursor, select a provider, or automatically retry work.

## Ownership and call boundary

`LocalWhisperSession.prepare()` creates an idle Kotlin handle without loading
JNI, opening PCM/model files, or dispatching inference. The shared owner must
bind its actual process incarnation durably before calling `load(...)`.

`load(model,pcm,language,rate,channels,total_frames,resume_start,cancelled)` loads
one explicit local model and keeps one PCM descriptor. Original PCM metadata
must match the decoded WAV exactly. Resume is zero or an exact 30-second boundary
in the original sample rate; the shared Rust journal decides the verified prefix.
No checkpoint is inferred from the native process. A failed load retains the
same handle/native slot for an explicit owner close, and cannot be repeated on
that handle. No model download occurs.

`next(start_frame,end_frame,cancelled,onRaw)` accepts only the exact next
`[start,end)` original-PCM window, at most 30 seconds with the final remainder.
It seeks the original frame position, averages channels, uses the existing
bounded resampler, and executes exactly one inference. Context policy is
explicitly `independent` (`no_context=true`). There is no prefetch, automatic
next block, automatic ACK, or context state carried across durable boundaries.
The model stays loaded between calls. An inference/read failure poisons the
session against another call, including failures without a cancel flag.

The shared single `infer_chunk` encoder also serves the legacy whole-task path.
Legacy output retains its existing global offsets and full/partial distinction.
New session output uses **chunk-relative seconds**; Rust adds the original frame
offset once after validating the exact plan/window. Native `whisper_full` success
is complete only if its abort callback did not actually observe cancellation.
A cancel arriving after full completion preserves the complete raw bytes.

Every open/load/next call uses the shared `LocalSpeechCall` cancellation watcher
and joins it before returning. A return from `next` proves only that this call
returned. It is **not** an outer `NativeStopProof`: the model and PCM remain open.
Only successful `close()` releases model, PCM and native registry, after waiting
for any active call. The caller must also join its own cancel forwarder before
elevating this fact into trusted outer stop. An uncertain close stays uncertain
on repeated calls; no exception class or missing callback is used to guess exit.

The root `ChunkSessionIo` adapter will combine these facts with prepare/process
binding, cancellation notifications, durable chunk publication/ACK and manifest
publication. That integration remains separate from these low-level tests.

## Exact v2 raw envelope

`NativeChunkEnvelope.encode(...)` constructs one self-describing file:

```json
{"version":2,"plan_id":"...","execution":{},"window":{"index":0,"start_frame":0,"end_frame":480000},"complete":true,"response_sha256":"...","response":{}}
```

Execution is the complete original key JSON provided by trusted Rust. It is
evidence, not stop authority. The response is embedded as its **exact original
UTF-8 byte sequence**, without parsing, text repair, timestamp synthesis or JSON
reserialization. SHA-256 covers precisely those response bytes. The single file
avoids a raw/sidecar publication gap. The trusted adapter must publish it to
Rust's fixed attempt path with no-replace atomic rename and fsync, then return to
Rust for validation and durable ACK; the envelope utility does not itself write
files or authorize another inference. Failed semantic validation cannot discard
the already preserved raw. A later resume verifies every prior receipt and file
before sending a new window. Existing whole-task raw is not accepted as a chunk.

## Word evidence diagnostics and independent cancellation fixture

The encoder preserves its strict word-evidence checks. When a candidate fails,
the segment keeps its original text and `words=[]`; it never repairs timestamps.
New `runtime.word_evidence` metadata contains only candidate/rejection counts,
overlap/invalid-interval/bounds/probability/UTF-8/text-mismatch counts, numeric
minimum/maximum times, and the first stable reason code/segment index. Missing
time ranges are null, not zero. There are no source/model paths or transcript
fragments in these diagnostic fields. The legacy runtime holds one small summary
per completed 30-second chunk; session runtime holds only the current summary.
This adds observability, not a claim about the physical ARM failure's cause.

The explicit androidTest helper `LocalAsrDeviceFixture` aggregates normal quality
and cancellation independently. A normal text/word failure still executes the
separate controlled cancellation attempt. Complete late-cancel bytes are saved
and reported as `late_complete_preserved`, not an exercised native abort.
`verify_asr.py` supplies a unique run ID, pulls that run's raw even on failure,
records both outcomes, and returns failure when quality fails. It cannot mistake
a stale file from a prior run for fresh evidence. This new helper has not yet
been installed or run on the physical device.

## Current evidence and limits

- Actual adapter TU with controlled pinned Whisper ABI on x64 API36 emulator:
  `20261017T135553Z-b76198927ef7`, **21 cases**. One load across multiple windows,
  idle model ownership, explicit close/empty registry, resume without first-window
  inference, 44.1 kHz stereo original-frame seek/resample, duplicate/skip/bad end/
  busy rejection, failed-load slot retention, failed-call poison, late-cancel raw
  retention and numeric rejection reasons passed. No model or audio output ran.
- Legacy 13-case raw/abort regression after the final extraction:
  `20261017T135654Z-9e44fee5f8f3`. Existing business segments and partial/completion
  fields also match the recorded pre-extraction fixture responses.
- JVM/API compilation of current platform sources and fixtures:
  `20261017T135626Z-39c91e956101`, **14 coordinator + 4 envelope + 2 aggregation
  cases**, including quality failure continuing cancellation. Idle session
  prepare/close ran without any JNI library available.
- Original five speech/watcher cases: `20261017T135240Z-2aac7436f7de`.
- Six-base-source JNI build identity guard: 11 methods in
  `20261017T135708Z-758c2acd8a0d`. `native_session.hpp` is now required.

Immutable summaries use the same IDs under `validation/`. These are controlled
ABI/JVM checks, not real model quality, physical cancellation, FGS ownership or
Rust-driver integration. Earlier default `.so` receipts are stale after this
source change and are refused until another actual source-bound rebuild.
The installed physical profile APK remains the earlier `cacd198`-documented
snapshot; it cannot prove these new session methods or diagnostics. A matching
new two-ABI build and explicit physical tests are still required. No old-path
four-hour job has been started and no four-hour acceptance is claimed.
