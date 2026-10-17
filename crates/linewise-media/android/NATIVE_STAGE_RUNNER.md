# Synchronous native stage adapter

This module is private platform IO for the shared Rust worker. It does not select
providers, parse transcripts, manufacture timestamps, or authorize tasks.

## Transport and ownership

`NativeStageRunner` exposes the fixed static JNI methods `registerNative`,
`executeStage(String): String`, `cancelStage(String)`, and `releaseStage(String)`.
There is no implicit library load/registration. The runner is **not wired into
MainActivity, a foreground service, or the default processing route** in this batch.
The existing Activity route remains unchanged and is not evidence that Rust owns
Android execution. Service admission, disabling conflicting old execution paths,
and release shrinker rules preserving these JNI method/class names remain required
integration work.

Rust passes `{version:1, stage_key_json:<exact serde key string>, record:<record>}`.
Kotlin checks the parsed key equals `record.key`, and the request stage/hash match,
then retains the original key string for execute/cancel/release. It does not
reimplement Rust key hashing, permit validation or canonical serialization.
The caller must supply an already-authorized record and exact output path.

The caller thread executes MediaExtractor/Codec or Whisper directly. There is no
job executor, Dart mailbox, or asynchronous completion callback. A local ASR
cancellation watcher only forwards cancellation and is joined before a cleanup
receipt. The internal synchronous `onRaw` callback publishes evidence; `onExited`
is invoked only at the actual cleanup boundary or an explicit no-start boundary.

`cancelStage` sets an atomic flag, retaining a tombstone if execution has not yet
registered. It never asserts native exit. Concurrent duplicate execution of the
same key/permit waits for and reuses the same result. A changed permit under the
same opaque key returns `permit_conflict` and does not execute. Rust's durable
stage permit and unique worker remain responsible for cross-key admission.

`releaseStage` removes a finished/no-start local slot only after Rust has joined
both the synchronous execution and its own cancel forwarder. It refuses an active
slot. Rust must never execute the released permit again; this in-memory table is
not the durable replay authority. Unknown cleanup remains blocked in the Rust
stage repository even after local bookkeeping is released.

## Evidence before cleanup

Complete raw bytes are written without semantic parsing to a same-directory
unique partial, file-synced, then published to **exactly** `record.output_path`
with Android `Os.link`. Existing output is never replaced. Directory sync occurs
after link and after partial removal. This is not an `exists + renameTo` protocol.
Input identities and produced metadata are stream-hashed locally. No video or
other local input is uploaded, and no model is downloaded implicitly.

A complete raw ByteArray is saved before applying the 16 MiB transport consumption
limit. Oversize response returns `failed + artifact / raw_size_exceeded` after
cleanup, retaining its exact bytes for recovery. Rust still enforces its own raw
consumption limit. Empty/invalid artifact metadata is not accepted as a successful
artifact. Failed writes/publication retain complete partial/final files wherever
the filesystem succeeded; they are not silently deleted.

Decoder output is closed and synced before publication. All codec stop/release
and extractor release actions are attempted. Any failure withholds the cleanup
receipt, rather than swallowing release errors. The prior public `decode`,
`transcribeRaw`, and `LocalSpeechCall.run` interfaces delegate to the lifecycle
variants, preserving caller signatures.

Outcome fields are `status`, original `key` object, optional `artifact` with
`path/sha256/byte_len`, `outcome`, and a non-secret `code`:

| status / outcome | Meaning |
| --- | --- |
| exited / artifact | No-replace publication and cleanup confirmed; Rust still validates artifact and business content. |
| exited / cancelled | Explicit no-start or actual platform return and cleanup; cancel notification alone cannot produce this receipt. |
| exited / failed | Actual cleanup confirmed, but IO/body/artifact/transport failed. Optional artifact does not imply usable/durable output. |
| unknown / any | Cleanup not confirmed. An artifact may be retained, but there is no stop proof and no permission to dispatch another stage. |

Stable failure codes include `cleanup_unconfirmed`, `artifact_verification_failed`,
`artifact_publication_failed`, `raw_size_exceeded`, `native_stage_failed`, and
`permit_conflict`. Exception messages, model/source paths and transcript contents
are not copied into failure codes.

## Validation

`verify_native_stage_runner.py` uses already-installed Kotlin/JDK, API36 stubs,
and the cached org.json JVM artifact. It compiles all seven actual platform Kotlin
sources plus the device fixture and runs 14 controlled JVM cases. These cover
pre-registration cancellation, late cancellation retaining raw, duplicate
execution once, active release rejection, changed permit rejection, cleanup
unknown with retained bytes, known failed body exit, invalid artifact vs exit,
publication failure, oversize preservation, attempting all cleanup actions,
raw-before-exit ordering, explicit no-start, opaque key mismatch, and an actually
blocked watcher with interrupted join. Some checks share a case. The original
speech coordinator's five cases are separately rerun without changing their tests.

Current immutable summaries:

- `validation/native-stage-coordination-20261017T123641Z-07d055a5e84c.json`: 14/14,
  actual Android source compilation, injected platform boundary; no model/device.
- `validation/speech-coordination-20261017T123203Z-da0009c94608.json`: original 5/5.

To build/run the controlled suite:

```powershell
python crates/linewise-media/android/verify_native_stage_runner.py --java '<JDK>/bin/java.exe' --gradle-cache '<user>/.gradle/caches/modules-2/files-2.1' --android-sdk '<Android SDK>'
```

The explicit device fixture is available through the existing instrumentation:

```text
adb shell am instrument -w -r -e stageRunner true dev.linewise.linewise_app.test/dev.linewise.media.MediaDecoderInstrumentation
```

It directly tests system decode + no-replace publication, duplicate reuse,
existing output refusal, and pre-start cancellation with local fixture media.
It does not call `registerNative`, run ASR or validate the Rust JNI bridge/service.
**Device execution is pending** until a matching main/test APK is built. JVM/API
compilation must not be reported as Android lifecycle or end-to-end acceptance.
