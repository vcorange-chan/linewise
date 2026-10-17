# JNI adapter build identity

Matching the upstream Whisper pin and the packaged `.so` checksum did not prove
that a library contained the current local adapter. After the C++ cancellation
fix, an old library and its old proof still matched each other. The new guard
requires a source-bound build receipt; it never fills missing fields into an
existing proof.

## Source snapshot

`release_support.adapter_inputs(abi, overlay_metadata=None)` returns version 1
with fixed workspace-relative SHA-256 entries for:

- `src/main/cpp/local_whisper.cpp`
- `src/main/cpp/native_response.hpp`
- `CMakeLists.txt`
- `build_whisper.py`

An explicitly enabled decoder overlay also includes its generated C++ file,
companion proof, preparation script, and patch. Its companion metadata must match
the declared overlay. Default builds include no unused overlay inputs. Release
still rejects experimental overlays.

`build_whisper.py` records `adapter_inputs` in each ABI proof, captures the common
source snapshot before building, and checks it again before publishing. Each
publication checks both the staged binary's size/hash and its source snapshot,
including a second source check after staging the publish files. An input change
aborts publication. The existing default configure path explicitly clears the
overlay CMake cache entry.

`local_speech_inputs` requires the exact current map and integer version 1.
Missing identity, unknown/additional paths, missing files, wrong hashes and old
source snapshots are rejected. Old metadata remains unchanged. Package checks
continue comparing the full `native_inputs` record before/after the build and
the actual APK entry bytes; the existing API shapes are unchanged.

## Preserve previous output and fail closed

Each explicit build has a unique `target/media-jni-builds/<run_id>/` containing:

- `previous/<abi>/`: exact previous library and proof copies, hashes, and whether
  the current guard rejected their source identity;
- `built/<abi>/`: newly built and stripped library plus source-bound proof;
- `summary.json`: requested ABIs, source snapshot, status, prior inputs and new
  artifacts; failures record a non-secret exception class, not an inferred success.

New output is prepared and synced before replacing default files. Source changes
before either publication check retain the default pair unchanged. Replacing the
library and its companion JSON uses two atomic file replacements; a crash between
them can leave a mismatched pair, which consumers reject. The previous complete
pair remains in the build run. This is not an atomic two-file transaction, and a
failed build is not silently relabelled as a usable output.

No signing key, model or network service is used by these guards. A library must
actually be rebuilt to obtain a new receipt; the consumer performs no migration.

## Guard evidence before rebuilding

`tests/verify_native_identity.py` uses temporary byte fixtures under the workspace.
It does not call them valid ELF files or runnable APKs. Run
`20261017T125743Z-7443c029494d` passed 11 test methods, with subcases for every base
source, every overlay input, and malformed maps/versions. It covers:

- Matching library/proof/APK bytes accepted with current source identity.
- Missing identity rejected without altering the old proof.
- Each C++/header/CMake/builder change rejects otherwise unchanged `.so` and APK.
- Unknown/missing paths, wrong hashes, boolean/float/wrong versions rejected.
- Exact previous pair archived.
- Changes before publication and during staging preserve the previous pair.
- A controlled failure between the two replacements leaves a rejected mismatch.
- A matching new staged pair publishes and passes the guard.
- Experimental overlay admission remains explicit; all actual overlay inputs
  are bound, while release denies the experiment.

The successful guard proof is
`validation/native-identity-tests-20261017T125743Z-7443c029494d.json`.
Separately, actual pre-existing x86_64 and arm64-v8a default libraries were both
rejected for missing adapter identity, without changing either file or metadata:
`validation/native-identity-old-inputs-20261017T125818Z-aac0fb80346b.json`.

These are guard tests and an actual rejection check, not a new native build or
client runtime validation. The old binaries must remain rejected until the next
explicit two-ABI default rebuild completes and its new hashes are verified.
