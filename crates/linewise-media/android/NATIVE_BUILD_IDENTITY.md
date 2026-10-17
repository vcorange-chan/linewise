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
- `src/main/cpp/native_publish.hpp`
- `src/main/cpp/native_session.hpp`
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

## Explicit default rebuild completed

After committing the guard as `329edbf`, build run
`20261017T130039Z-7468983281d5` completed both default ABIs with no model runs.
Both receipts bind the C++ cancellation fix `94b1a2e` through adapter SHA-256
`514054ed0a05e1aa55c481a62517a5ed16435104362fb04fbd8b34d1ac344f76`
and header SHA-256
`394fff202d09921d99828f0e9e6a30bba7cb1f5c5bf26adbdd15fadc86402265`.

| ABI | Bytes | New library SHA-256 |
| --- | ---: | --- |
| x86_64 | 2,047,032 | `4960dd5d0673b9360e3e5d26693c0cf9fe0bbfe85020c0faaf0f91e1e3d70e76` |
| arm64-v8a | 1,758,944 | `4f9a9194fff67ebe2d9aac822a1ebbcc2efc52bd0db0e104c852546ee28ebb45` |

The real `check-jni-inputs` consumer accepted both new pairs. Postflight checked
actual ELF64 little-endian machines 62/183, all three PT_LOAD alignments of 16 KiB,
both required LocalWhisper JNI exports, exact source-bound receipts, and previous
pair archive hashes. Both `decoder_init_overlay` values are null. The original
default binaries/proofs remain under the run's `previous/` directories with their
rejection facts, and the newly built pairs remain under `built/`.

Tracked evidence is
`validation/native-jni-build-20261017T130039Z-7468983281d5.json` and
`validation/native-jni-build-20261017T130039Z-7468983281d5-postflight.json`.
At that source snapshot the rebuilt ignored defaults could be used for APK packaging; existing APKs
were not changed by this build. Actual app/service/JNI execution on the emulator
or a physical device remains a separate acceptance step. The requested shared
Rust 30-second checkpoint/recovery protocol is not implemented by this rebuild.

## Atomic-publication adapter rebuild

The physical app-storage hardlink failure led to a new no-replace publisher.
Its `native_publish.hpp` is a fifth required base source; proofs with the earlier
four-entry map are rejected rather than backfilled. The five-source guard passed
all 11 methods in `20261017T132451Z-80f4c19305bf`.

Both default libraries were actually rebuilt in
`20261017T132835Z-c92e9eaa925d`, preserving the earlier pairs and their stale-source
rejection facts. The new C++ SHA is
`c33caf416048835d01148cd6af13455b5e113534fa945e662a3f4435679bcbd6`;
the publisher header SHA is
`6bbedf9e947bf0e191ee0f08e0ec9880423f9a1cb4110293ccc78b0d8e3d8921`.

| ABI | Bytes | New library SHA-256 |
| --- | ---: | --- |
| x86_64 | 2,047,896 | `31d3a08771d8473c132de489fc8a3b898919d755f6678e1876c58a4f9d379aa7` |
| arm64-v8a | 1,759,760 | `492b2a445472b5170ebf35655dd1786e0e0cc745ef7c158df3a558423abf15a5` |

Postflight passed the actual source-bound consumer, ELF machines, every PT_LOAD
alignment (16 KiB), both existing LocalWhisper exports and the new
`NativeStageRunner_publishNative` export, and previous-pair archive hashes.
Both overlays remain null; no model was run. Immutable validation summaries use
the same run ID, including its `-postflight.json`. APK/device acceptance is separate.

The later bounded-session implementation `eab6f60` adds the required sixth base
source `native_session.hpp`. Actual default rebuild
`20261017T140022Z-8a2c97ed1a55` includes it, with x64 2,073,736 bytes / SHA
`b84cc9463d884a6815f095657b24515126312e2f93063af387d07df158f45a73`
and ARM 1,780,672 bytes / SHA
`8a839d4c1ec8400cc7ed3784b410052573131f27d79344e7ca8c9123b539b97f`.
Both postflight receipts check all **seven** required JNI exports, not only the
legacy three, and retain 16 KiB LOAD alignment/source-map/archive checks. There
were no model runs. See `NATIVE_ASR_SESSION.md` for the separate fixture scope.

## Explicit diagnostic Dart entrypoint

`build_profile_proof.py --target <application-relative .dart>` supports a single
complete profile main/test build containing an explicit diagnostic wrapper and
the actual production pages/ports. Its default remains `lib/main.dart`.
The receipt records the resolved relative target, its SHA-256, and whether it
is the default product entrypoint; the hash is checked again after packaging.
Absolute/outside/missing/non-Dart targets are rejected. Release mode accepts
only the default product entrypoint, so a diagnostic package cannot silently be
labelled as the formal default-main release.

The six offline guards passed in
`validation/build-entrypoint-20261017T152443Z-8bf003e53bee.json`. They do not run
Gradle, R8, a model, or a device. A diagnostic APK remains development evidence
even when its complete Flutter/Rust/JNI packaging and real-page flow pass. The
formal geek release package must still be built with the default entrypoint.

Actual ARM profile/debugTest build `20261017T153937Z-bef97c58d2a9` completed
without excluded tasks. Its 235 source inputs stayed unchanged and packaged JNI
matched the source-bound default ARM library. The diagnostic APK SHA is
`f51f458da9f8e9418bb6d5570c8e0d7d5d456b21e4edd6afa2f544764cdce0a1`.
Signature checks and update installation with both installed APK hashes passed
on `physical-arm64-01`; existing application data was retained.

The first public route `android-short-20261017-01` stopped at opening the Rust
workspace, before foreground admission/JNI registration, job submission or model
inference. This is a retained failure, not Android pipeline acceptance. The APK's
Rust ELF `.comment` identifies Rust 1.95.0 / commit
`59807616e1fa2540724bfbac14d7976d7e4a3860`. That exact upstream `std` version
excludes Android from `File::try_lock` support and returns `Unsupported`; the
current development documentation has different platform support and cannot
identify this binary. The caught runtime error text was not retained by the old
Dart entry, so this diagnosis binds the actual compiler and its source rather
than claiming an observed Throwable. A JNI ClassLoader error was not observed.
See `validation/android-public-startup-20261017T153937Z-bef97c58d2a9.json`.

## Physical short-flow 06: range behavior passed, automatic service cleanup failed

Build `20261017T165226Z-495d533ea5fa` used HEAD `62ef190`, the explicit
`tool/android_short_flow.dart` target, and 240 unchanged guarded inputs. The
complete ARM profile/debugTest build, packaged source-bound JNI, public signatures,
update installation and installed APK hashes passed. Main APK SHA-256 is
`c7255f77a79f88816b37354579b5b1600f294643b6881b5e064ac1c32815aedc`.
Existing data and the unresolved run-02 workspace were retained.

Fresh physical run `android-short-20261017-06` completed with host exit 0:
actual SAF/import, native chunk/SQLite receipt, queued cancellation, same-UUID
NotSent/resume, three real native EOF loop restarts, one lost Ended reply after
Rust commit and identical replay, whole-range paused hold, loop cancellation,
continuous mode at 1.25 speed, dictation, review, export and reopen. The numeric
`LinewiseNativeChunk` trace matches the durable execution key and original
`[0,149135)` frame window. The fixed synthetic text is correct; word timestamps
remain empty and have not passed. Native ranges remain disabled by default.
This diagnostic package is not the formal default-main release, human listening,
or functional-v3 acceptance.

The separately observed automatic foreground-service cleanup **failed**. Across
13 valid observations before diagnostic finally, both processing jobs were
Completed, the same app PID remained live, and `NativeMediaService` still existed;
several observations also show the app's actual OpenSL ES player started. The
first service dump reports a newly created service after the ASR completion
observation. Static inspection identifies legacy attachment decode as an admission
path outside Dart runtime ownership; this run did not log the exact prior
onDestroy/restart boundary. The eventual explicit finally stop succeeded, but
does not satisfy automatic cleanup. No native stop proof is inferred from
dumpsys or player state. Full scoped playback/learning success and this service
failure are recorded separately in
`validation/android-native-ranges-20261017-06.json`.

The follow-up complete build `20261017T170217Z-6212c80cf7d7` binds HEAD
`158a3e4` and 240 unchanged inputs. Its ARM diagnostic APK SHA-256 is
`8b344614978f800dc1ba96a93f77cdc28e9387278c9783b08f6aa138f23a82dc`.
One earlier wrapper invocation failed before compilation because its restricted
environment could not write the Gradle cache lock; that failed archive is
retained separately. The successful build excluded no tasks and reused the same
source-bound default JNI. Both update installations and installed hashes passed,
without clearing application data. An optional Play Protect prompt for submitting
the test APK to Google was declined; system verification settings were unchanged.

Physical run `android-short-20261017-07` repeated the full explicit-range short
flow with host exit 0. The independent observation now verifies automatic service
cleanup **before** the diagnostic finally: at host elapsed 25.812 s both queue
jobs were Completed, the same PID 11926 remained alive before/after the dump, its
OpenSL ES player was started, `NativeMediaService` had no instance, and both phase
reads were still `native_range_functional` with no terminal result. Three native
EOF restarts, lost/replayed Ended, paused hold, continuous/rate, dictation and
review also completed. This resolves the scoped run-06 cleanup failure while
preserving its original negative evidence. See
`validation/android-native-ranges-20261017-07.json`. This remains a diagnostic
package with synthetic input, no human listening acceptance, no valid word
timestamps for that fixed sample, and native ranges off by default.

## Default-main Release update and real Activity recreation, 2026-10-18

The clean isolated candidate at `d724b2227bf51adbc8bfbf40b6a25c839c988733`
was genuinely rebuilt with canonical LF inputs, including both source-bound JNI
ABIs. The default `lib/main.dart` APK is Release optimized and nondebuggable;
it still uses the development certificate, so distribution identity is unconfirmed.
APK and installed `base.apk` SHA-256 both equal
`4a2e41b7421295676100a9b72f42db73c42330c8c3dd903db48f5bf3e8bbed72`.
New packaged ARM JNI SHA-256 is
`8ac1a63b8d21e7b969fa37a5396348ce765c806074264c5a397d07d92e0feb79`;
x64 is `4fb15bd99bcd2a8e1f9960df79929b20665df3752f13e8a22054ebf3a22b4b52`.
These replace neither the old profile-package proof nor its original binaries.

The physical update used `install -r`, with no uninstall/data clear. Before the
update, a frozen SQLite/WAL archive and model/settings hashes were retained.
The new default UI shows the same model path and the original two task rows.
Our B test was then explicitly stopped through its actual UI to unblock FIFO;
its row remains, and this is not B whole-course completion. Release `run-as`
and external `/proc/<pid>/maps` reads were refused. Consequently post-update
private model/raw/DB hashes and the actually mapped native-library hash are not
independently claimed. Installed APK bytes and packaged JNI entries are verified.

A new default-page SAF/import task used the existing synthetic short fixture.
The new native runtime logged its exact key and frame window `[0,149135)`;
the UI advanced from ASR to `needs_manual / segment` with no external semantic
provider configured. Its foreground service automatically disappeared while the
app stayed live. This proves actual new-Release model execution and scoped cleanup,
not transcript/word-timestamp quality or whole-course completion.

A separate natural 95-second task then exercised one existing OS `CLEAR_TASK`
launch, without changing global preferences. PID 19409 survived; system events
record new Activity `onCreate` for token 233267288 and old Activity `onDestroy`
for token 104126155 (creation occurred before old destruction). The same original
execution key progressed through windows 0, 1, 2, 3; windows 2/3 began after
recreation. The new UI became ready and showed the original task at
`needs_manual / segment`. **Automatic foreground-service cleanup failed**:
`NativeMediaService` remained at final-window start +25 seconds, and again after
the recreated UI displayed the terminal projection. This is separate from actual
native resource-stop proof. No second recreation attempt was made.

Sampled full-app dumps report short-ASR PSS/RSS 630185/751176 kB and lifecycle
sample maxima 642807/761260 kB. These are sampled Android PSS/RSS, not measured
process high-water values; the 400 MB optimization target has not passed.
The proposed repeated-natural four-hour inference and optional TXT reading probe
were not started after the real lifecycle cleanup failure. No extra testing
interface, old instrumentation, debug permission, or production-source edit was
used to bypass Release restrictions. Immutable scoped evidence is recorded in
`validation/android-release-lifecycle-20261018-01.json`.

The next default-main Release at `ecd5bc5e66751f5a282c656a413ba3d1c3a23480`
uses the process-owned cached FlutterEngine repair and preserves the failed
run above. Its APK/installed SHA-256 is
`2c4af3b2a1e6f9bcb72e5d9c687ba3b1073ee2e15f66bdb715acbc8664912cc1`;
both source-bound packaged JNI hashes remain unchanged. It was installed with
`-r`, remains nondebuggable and development-signed, and uses no old test APK.

An independent natural 95-second source (offset 293.489 s, SHA-256
`df410249a60418a06d173cea0d1a7d4dcb9e0e60a7af3424592461561b41741c`)
was selected through actual default-page SAF and submitted as a new UUID.
One CLEAR_TASK launch during window 1 produced real old-token 95769843
`onDestroy` and new-token 87426133 `onCreate`, with PID 24099 unchanged.
The same execution key progressed through all four exact original-frame windows.
After window 2, Home sent the app to the background; window 3 started there with
the foreground service present. At final-window start +25 s, before returning
to the app, the service was absent. Normal Launcher return retained the Dart
progress page and original task row at `needs_manual / segment`; another service
dump remained empty. No external semantic provider was configured, so this does
not claim whole-course completion.

The recreated Activity also opened a fresh real SAF picker, selected an existing
test WAV, and received its new private-copy path in the import page. Selection
alone did not start the service. These actual results resolve the scoped
recreation/automatic-cleanup failure without changing the earlier negative proof.
Release private raw/DB hashes and transcript quality remain unverified. The
four-hour run was not yet started when this receipt was frozen; it will use a
separate task/evidence record. See
`validation/android-release-lifecycle-20261018-02.json`.

### Failed-projection repair: independent fresh two-ABI JNI build

The production repair `5ea945e` and explicit bounded builder `2cf8eb6` were
rebuilt from clean canonical source ref
`2cf8eb6e8465a0540a3beb378ed9ca3fa5e27b53` in the new actual C-path worktree
`target/native-projection-source-01`. Its vendor was cloned locally from the
already verified pinned official source. No prior binary/cache was copied into
the new build directories. The two ABIs built sequentially with explicit
`--jobs 1`, default upstream initialization, no overlay, quantizer or model.
Both new library/proof pairs passed the source-bound admission check.

| ABI | New SO bytes | SHA-256 |
| --- | ---: | --- |
| arm64-v8a | 1786448 | `bb6303bcd87e850e72c0d26e4a76e19ef89b74041a1abc473d84c48fb8d98e18` |
| x86_64 | 2080520 | `cb7229acab4d875a577b152ec290c9ac4f3fa2ea4dec03341d0f4278fd645402` |

Each ELF has all seven required JNI exports, including the four session methods;
all three LOAD segments in each library have 0x4000 alignment. The new source
and six bound source bytes remained unchanged through build/postflight. The
old main-repo/e503 JNI pairs and 17 existing package/manifest files (25 files in
total) retained their before-build hashes. Old pairs were not relabeled as new
source-compatible binaries. The new pairs are only under the new worktree's
`target/media-android-jniLibs`; e503/ecd5 artifacts remain separate.

The recipe computed using the existing Rust tuple/order is now
`9c98c2af3ee7041f4c12903e7f79b7380edfd3d572dbc4608985f3286810ea27`,
versus old e503 `62ae856c8bb7c6fbded665d4d2834b29874b80636d244b3dc1feff3023cb985e`.
The two changed headers and builder option are part of the existing six-source
byte binding. In Android Rust, these inputs are embedded at compile time by
`include_bytes!`, not read from a source checkout at runtime. New recipe/provider
identity cannot continue the original Task7 plan or automatically reuse its 94
accepted chunks under a new plan. Those raw records stay readable under their
saved identity; no Resume, migration, cancellation, deletion or rewrite happened
in this build-only batch.

The actual build took 215.812 seconds. Four concurrency CLI/subprocess-boundary
tests and eleven temporary identity admission tests passed before the clean
ref was created. This is a real new two-ABI library build, not new APK packaging,
installation, recognition, raw-publication device validation or a successful
four-hour task. The source and output directory were handed to the Android
packager after all postflight checks. A future installed-package test must bind
the APK entries to these exact new pairs and use a separate new task; no phone
or model was used here. Receipt:
`validation/jni-failed-projection-build-20261018-01.json`.
