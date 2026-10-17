# Native chunk completion and cancellation evidence

The Kotlin late-cancel fix alone did not protect complete raw responses: the C++
adapter still rejected `whisper_full(...) == 0` whenever the shared cancel flag
was set afterwards. This batch fixes that lower boundary without changing the
successful `language + segments` business response.

## Completion boundary

One inference chunk is at most 30 seconds. A chunk is committed only when:

1. `whisper_full` returns zero;
2. its abort callback has not actually observed a cancellation request;
3. all segment evidence and JSON for that chunk have been extracted and validated.

The cancellation flag and the abort-observed latch are distinct. A cancellation
request arriving after successful inference must not discard the last chunk.
An actual abort is never treated as completion, including a defensive fixture
where the engine returns zero after accepting the abort callback.

Each chunk serializes to a temporary stream and only then appends to the completed
prefix. If a later segment is invalid, no object/segment from that failing chunk
is appended. After committing the final chunk, the response is complete even if
cancel is now requested. Successful responses keep their existing top-level
`language` and `segments`; only `runtime.complete` and
`runtime.cancelled_after_completion` are added to runtime metadata.

After a nonfinal completed chunk, a cancellation request stops further work while
preserving the completed prefix. A later chunk failing or aborting also retains
earlier successful chunks. Such a response has **no top-level `segments`**:

```json
{
  "language": "en",
  "partial_segments": ["completed chunk evidence only; normal segment objects"],
  "runtime": {
    "complete": false,
    "cancelled_after_completion": false,
    "completed_frames": 480000,
    "total_frames": 496000,
    "code": "cancelled"
  }
}
```

The array above is schematic; actual artifacts contain the exact segment/word
objects. `code` is `cancelled` or `chunk_failed`, without exception text/paths.
Frame counts refer to the original decoded PCM rate, not resampled ASR frames.
Rust's existing `WhisperResponse.segments` is required (no serde default), so this
explicit partial shape cannot be consumed as an entire course. There is no
automatic prefix reuse/resume policy in this batch. No completed chunk means no
prefix response; the existing cancelled/failed exception path remains.

## JNI length versus consumption limit

JNI no longer rejects a complete raw string merely because it exceeds 16 MiB.
`byte_array_size` guards only JNI's actual signed 32-bit array-length capacity.
The synchronous Kotlin runner preserves complete bytes first and then returns
`failed + artifact / raw_size_exceeded` above its 16 MiB consumption limit. Rust
also retains its separate consumption limit. No bytes are truncated.

Actual JNI allocation failure or a string above JNI's representable array size
still cannot be delivered as a ByteArray; this batch does not add a second native
file publisher or claim evidence was saved when no Kotlin callback occurred.

## Controlled Android proof

Run `verify_chunk_response.py --sdk <SDK> --adb <adb.exe>`. It uses the installed
NDK and pinned official `whisper.h`, directly includes the actual
`local_whisper.cpp`, and substitutes deterministic implementations of that public
Whisper ABI. The binary runs on the actual x86_64 API36 emulator without loading
a model, opening audio output, or registering an app service.

Immutable run `20261017T124539Z-a2fb7b5ff2ca` passed 13 cases, with independent
Python JSON/evidence checks on all nine emitted raw files:

- Single-chunk and two-chunk final late cancellation retain full segments.
- Cancellation during final evidence extraction also retains a complete response.
- Nonfinal completed-chunk cancellation preserves a marked prefix.
- Later inference abort, zero-return observed abort, engine failure, and a later
  invalid segment retain only the previous completed chunk.
- Two chunks without cancellation retain the existing success shape and offsets.
- Pre-cancel and first-chunk observed abort do not become successful responses.
- JNI length policy admits 17 MiB and int32 maximum and rejects int32 overflow.

Compilation used `-Wall -Wextra -Werror`; source and fixture hashes, binary hash,
device SDK/ABI, raw hashes and metadata are recorded in
`validation/native-chunk-response-20261017T124539Z-a2fb7b5ff2ca.json`. Raw files
remain under `target/native-chunk-response/<run_id>/` and the unique device temp
directory. The first local compile failed due to a sandbox temp-object rename;
the script now uses its own run temp directory. A later sandboxed ADB daemon
startup failed; the successful run used approved access to the local emulator.

This proves actual adapter control flow/serialization on Android with a controlled
engine ABI. It is **not** real Whisper quality, real model cancellation timing,
APK/foreground service execution, Rust queue integration, or speaker stop accuracy.
Existing ignored `target/media-android-jniLibs` libraries were **not rebuilt** by
this test. Existing APKs therefore still contain the earlier C++ implementation.
Before product acceptance, rebuild both default JNI ABIs explicitly, archive
their input/output hashes, package them, and validate the actual resulting APK.
