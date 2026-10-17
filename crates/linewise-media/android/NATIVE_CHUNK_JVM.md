# Private Android chunk JVM contract (implementation batch)

This document fixes the transport consumed by the Rust private JVM adapter. The
methods stay on `dev.linewise.media.NativeStageRunner`, using the registered
class GlobalRef and JavaVM. None is registered on the Dart MethodChannel. This
batch's prior device fixture is component evidence, not this default route.

The engine-scoped media channel's `prepareNativeRuntime` obtains foreground admission before calling
`System.loadLibrary("linewise_ffi")` through its Android ClassLoader and then
`registerNative`. Dart FFI initialization alone does not replace that JNI loader
association. Loading/registration errors never return ready. This load stays out
of `NativeStageRunner` class initialization so pure JVM coordination tests need
no native library. Controlled source-bound run
`20261017T155348Z-25eaa6c266b7` compiled the actual Activity and service and passed
20 chunk, 14 stage, four envelope and two fixture-aggregation cases. It did not
execute this Android native load. The earlier physical public route failed at
workspace open before registration; this wiring change is not a claim that a
ClassLoader error had been observed there. New package/device verification is
required separately.

## Process engine and replaceable Activity (2026-10-18)

Release candidate d724b222 proved a same-PID Activity destroy/create could keep
the Rust task running but lose the new Dart instance's foreground-service
cleanup responsibility. The immutable failure is
`validation/android-release-lifecycle-20261018-01.json`.

`MainActivity` now provides one lazy process-owned FlutterEngine and does not
destroy it with its Activity. Its initial route executes once; replacement
Activities reuse the live controller, admission holds and cleanup ownership.
The engine-scoped MethodChannel captures only application context and a weak,
identity-checked visible host. Pausing/destroying an old host cannot clear a
new host's visibility. New native admission still requires a visible Activity;
completion/idle cleanup works without one. ActivityAware plugins retain the
embedding's normal detach/attach path. Process death still uses SQLite recovery.
The single cached Dart heap remains resident while the process lives; this is
not evidence that full-App memory usage or physical lifecycle acceptance passed.

The installed embedding API was checked and the real Android sources compiled;
53 existing coordination cases plus six engine-owner cases pass. The engine
cases use an explicit fake engine, not Android UI. New release-device Activity
replacement, automatic service exit and a fresh SAF picker remain required.
See `validation/android-process-engine-20261018-01.json` and the
[Flutter engine lifecycle documentation](https://docs.flutter.dev/add-to-app/android/add-flutter-screen).

## First real public-route native execution

After the Android worker-lock correction, complete diagnostic profile build
`20261017T155836Z-da98d5442cdf` (APK SHA
`71597795f769d895ccaafed89dd05ffa3eb3f4b7df47fe70f3b896f932985f85`)
ran on `physical-arm64-01` as `android-short-20261017-02`. It passed workspace
open, actual SAF selection/import button, foreground admission, registered Rust
JNI decode and bounded local ASR, and the shared queue completed the audio task.
A second queued task was cancelled using the actual UI button. This uses the
synthetic 15-word fixture and explicit local HTTP semantic fixture, not natural
speech or external semantic quality evidence.

The independent host check compared decoded PCM payload with the source, exact
v2 response bytes/hash with the published chunk, the identical accepted SQLite
raw, execution key, original-frame window `[0,149135)`, durable cursor/manifest
and both stopped native-stage rows. The fixed text matched; word evidence did
not pass: one non-positive word interval caused the strict adapter to emit an
empty word list. Its raw diagnostics retain 15 candidates and the rejection
reason without inventing times. The app process high-water RSS at the response
was 544080 KiB; 400 MB remains an optimization target, not a blocker.

The full diagnostic flow **failed later** at a resume-observation race in the
tool: it reported the old prepare UUID's AwaitingRetry revision 3 while SQLite
already contained that same UUID Active/revision 4/generation 2. The original
workspace is retained; it has not completed recovery. A later fresh proof run
cannot count as recovery of this UUID. Active inference cancellation, two-chunk
physical recovery, playback and final release acceptance remain separate. The
service stopped and the process exited after this run. Immutable partial-success
and retained-failure summary:
`validation/android-public-native-20261017-02.json`.

After fixing the diagnostic's wait for the actual resume action, fresh run
`android-short-20261017-03` completed the whole scoped flow on the same physical
device with complete profile build `20261017T160942Z-54088f5d4633` (APK SHA
`dc8d26b8d360dd94f145a188c72e3c98795c8e580a50e4c7ee1e3ec814916222`).
The 237 guarded source inputs stayed unchanged. In this run, the **same** prepare
UUID `01a14aa2-bf31-73f8-94f2-53f70e128459` went from AwaitingRetry/revision 3/
generation 1 to Completed/revision 7/generation 2. Its durable dispatch audit
records attempt 1 intent/NotSent and attempt 2 intent/response-persisted. This
does not recover or replace run 02's separate retained task.

The host independently rechecked the native raw/PCM/plan/stop invariants and the
SQLite completion facts. Actual player start/pause, deliberately wrong dictation
scoring (15 saved wrong words), one SRS row, export, workspace reopen and original
completed-job replay passed. The service stopped and the app process exited.
Six actual page captures are hashed in the receipt. No claim is made about
speaker timing, human listening, active-ASR cancellation, kill recovery, natural
speech quality or formal release acceptance. The 15-word synthetic text still
matched while word timestamps remained empty and failed that separate quality
check. This is a diagnostic build using actual product pages, shared Rust logic,
local JNI ASR and explicit on-device HTTP semantic fixtures.
See `validation/android-public-native-20261017-03.json`.

The same installed build then completed fresh public route
`android-short-20261017-04` with the user's **natural course excerpt**, 33.8 seconds
at 16000 Hz, mono PCM16 (source SHA
`1724b86319fa2e2515bd098afc33675e09194d44cf56548472a236b0b71c1f2b`).
The original user media was not changed. The actual SAF test copy was identified
by hash, and the decoded PCM payload matched the excerpt sample for sample.
The fixed synthetic 15-word oracle was not applied to this different input.

The independent oracle verified two accepted v2 files and identical SQLite raw:
windows `[0,480000)` and `[480000,540800)`, exact embedded response hashes,
matching execution keys, durable cursor `(2,540800)` and the final manifest.
Chunk-relative response times acquired exactly one 30000 ms offset in the
merged course; its last interval is `[30000,33800]`. Both native stages stopped,
and this run also completed its own same-UUID NotSent/Resume, queued cancellation,
learning, dictation, review, export/reopen and service/process shutdown.

This proves a real natural-input **workflow**, not natural ASR quality or kill
recovery. The result had nine cues; chunk 0 retained ten valid word intervals
while six segments degraded, and chunk 1 had no accepted word intervals. Raw
rejection counts remain in the receipt. No timestamps were invented and no
model was substituted. Human transcript/listening review and complete word
alignment are still unaccepted. See
`validation/android-public-native-20261017-04.json`.

## Explicit native range and default model settings, physical run 05

Complete profile build `20261017T162650Z-db954e3f483f` (239 source inputs
unchanged, APK SHA
`f3f60b23ce87a984762ad96f05194709f37f0ece8a51b7a0af55c4e7323936a6`)
ran `android-short-20261017-05 --native-ranges`. Actual native EOF/restart
generations 9, 10 and 11 were observed. The first generation-8 Ended reply was
discarded after Rust committed generation 9; replaying that same Ended returned
generation 9 again, with no double advance. Pause held for the whole issued
6080 ms range without restarting. This is functional native-player evidence,
not human listening or speaker timing, and default nativeRanges remains false.

The **whole run remains failed**: the diagnostic cached an Element across an
await, and its final continuous-playback pause click accessed an unmounted
widget (`native_validation.dart:68`, caller `android_short_flow.dart:656`). The
last pause and later learning steps were not accepted for this run. The earlier
native-chain, queued-cancel and same-UUID prepare retry facts remain separate;
the previous complete run 03 remains unchanged. See
`validation/android-native-ranges-20261017-05.json`.

The same installed APK then ran the ordinary `/` route, which delegates to the
production app. On the actual Settings page, the model picker imported the
hash-checked 59,707,625-byte base-q5_1 test copy into a UUID-named private
`files/workspace/models/` file. Actual Save settings persisted its path. After
force-stop and ordinary restart, both the UI field and saved path referred to
the same readable file with SHA
`422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898`.
Cancelling the picker and selecting an invalid-magic `.bin` each kept the old
settings SHA, model path/hash and one-file inventory unchanged, with zero
`.part` files. The bad selection displayed the actual import-failure notice.
Clicks/scrolls came from current UI-tree bounds; no preset device coordinates
were used. Only model preferences/hash were recorded, not settings contents or
credentials. The retained run-02 database stayed byte-for-byte unchanged.

This settings test loads no weights and does not certify arbitrary GGML model
body compatibility; native loading remains a separate gate. It validates the
default product **route** inside the identified diagnostic package, not a
formal default-main release. See
`validation/android-default-model-20261017-05.json`.

## Asynchronous foreground-service stop receipt

`MainActivity.stopNativeRuntime` now delegates to
`NativeMediaService.stopWhenIdle(context, ready)` instead of returning the
`stopService` request Boolean. Busy rejects without revoking admission. Known
absence is idempotent true; otherwise a stop barrier rejects startVisible and
seals old admission while destruction is pending. Only the matching instance's
actual `onDestroy`, after generation revocation, old start-callback settlement
and `super.onDestroy`, completes the stop callback true. A 10-second timeout or
request exception returns false and retains the barrier until actual destruction.
An old instance's delayed destruction cannot clear a newer owner. A late first
onStart after all callers timed out publishes no new admission.

The synchronous `stopIfIdle` remains compatibility request-only behavior for
component fixtures. No gate-release callback automatically stops the service:
the gap between decode and ASR still belongs to the same user job. This service
lifecycle receipt does not constitute a native model/resource stop proof.

Source-bound host run `20261017T164415Z-e88914c72896` compiled the actual
MainActivity/Service and passed the original 40 coordination/envelope/aggregation
cases plus 13 stop-receipt cases. These use injected lifecycle events and time;
actual Android `onDestroy` receipt and Dart start/stop serialization still need
the next complete package/device test. See
`validation/native-stage-coordination-20261017T164415Z-e88914c72896.json`.

## Fixed signatures

All methods are `@JvmStatic`. String arguments/returns use JNI
`Ljava/lang/String;`; Unit is `V`. `stageKeyJson` is the exact original key JSON
serialized by Rust, never recreated by Kotlin.

| Method | JNI signature | Meaning |
| --- | --- | --- |
| `beginChunkExecution(stageKeyJson)` | `(Ljava/lang/String;)V` | Create the exact NoResources gate. No JNI/model/PCM call. Also used when every chunk is recovered and prepare is skipped. |
| `prepareChunkSession(wrapperJson)` | `(Ljava/lang/String;)Ljava/lang/String;` | Check known gate/admission; create idle Kotlin session; collect this app's process domain. No model load. |
| `loadChunkSession(stageKeyJson)` | `(Ljava/lang/String;)Ljava/lang/String;` | Load only this gate's immutable explicit model/PCM, after Rust commits process binding. |
| `nextChunkSession(wrapperJson)` | `(Ljava/lang/String;)Ljava/lang/String;` | One exact original-frame window; save its full v2 envelope before returning. No durable ACK or automatic next. |
| `publishChunkManifest(wrapperJson)` | `(Ljava/lang/String;)Ljava/lang/String;` | Stateless no-replace raw publication, including after close/all-prefix recovery. |
| `cancelChunkSession(stageKeyJson)` | `(Ljava/lang/String;)V` | Atomic cancellation notification/tombstone only. |
| `closeChunkSession(stageKeyJson)` | `(Ljava/lang/String;)V` | Known-gate synchronous close; only returns after actual native/model/PCM/registry and all Kotlin watchers are released. |
| `awaitChunkClosed(stageKeyJson)` | `(Ljava/lang/String;)V` | Wait for that known gate's confirmed close; interruption/timeout is not success. |
| `releaseChunkSession(stageKeyJson)` | `(Ljava/lang/String;)V` | Remove closed gate/tombstone after caller joined its own forwarding thread. Not stop evidence. |

Root adds `ChunkSessionIo.begin_execution` and calls begin before restored-prefix
handling. Missing/unknown keys throw a stable exception on close/await rather
than silently certifying no work. A known begin gate whose prepare was rejected
before resources existed can be closed successfully; it must not wait forever.
Cancellation before begin is retained when that gate becomes declared.

## Transport shapes

Prepare input:

```json
{"version":1,"stage_key_json":"<original>","record":{},"plan_id":"<exact>","plan":{},"resume_start_frame":0}
```

`record` is the complete NativeStageRecord, using its existing transcribe
operation's PCM/model file refs and language. Plan uses existing AsrChunkPlan
fields. Kotlin checks structural identity/transport consistency; Rust owns the
plan hash, cursor, input/provider identity and dispatch permission. The immutable
prepare data cannot be replaced under the same key.

Prepared response:

```json
{"version":1,"key":{},"status":"prepared","code":"prepared","processes":{"coordinator":{"platform":"android","boot_identity":"<actual>","pid":1,"start_token":"<actual>"},"runner":{"platform":"android","boot_identity":"<actual>","pid":1,"start_token":"<actual>"}}}
```

Coordinator and runner are the same actual application process. Root independently
checks `/proc` before binding the domain. A boot/start read error is failed/unknown,
never a guessed identity or process-death proof. A different identity-source
scheme cannot silently be substituted after a read error.

Next input:

```json
{"version":1,"stage_key_json":"<original>","window":{"index":0,"start_frame":0,"end_frame":480000},"final_path":"<root attempt>/chunk-000000.json"}
```

The stored plan/key and original response bytes form the v2 envelope already
defined in NATIVE_ASR_SESSION.md. Manifest input is
`{version:1,stage_key_json,record,body_base64}`. Base64 transports Rust's exact
manifest bytes; Kotlin does not deserialize/rewrite their business content.

Normal string results use `{version:1,key,status,code}` plus `artifact` when a
complete file exists. Statuses are `prepared`, `loaded`, `published`, `cancelled`,
`failed`, or `unknown`. Artifact is `{path,sha256,byte_len}`. Stable codes contain
no paths, exception messages or transcript fragments. Full raw remains saved if
later validation or cleanup fails. Any failed load retains its session object
for explicit close; no same-handle automatic retry occurs.

No string/JSON status constructs a Rust stop proof. In particular next returning,
artifact saved, `cancelled`, Java exceptions and release are not outer stop.
`closeChunkSession` instead returns Unit only at the known gate's real close
boundary. The trusted Rust adapter retains its exact key/call state, joins its
own cancellation forwarder, and only then constructs the non-deserializable
NativeStopProof. A close exception is unknown; the owner and OS lock stay held.
`awaitChunkClosed` waits on actual confirmed-close state, not a caller's bool.

## Foreground-service and lifecycle ownership

The app-scoped broker owns sessions; Activity recreation does not rebuild an
executor or cancel long work. A visible user action starts/binds the processing
service; actual foreground admission publishes a generation to the broker.
Prepare/load/next check that admission. Loss/timeout seals admission and requests
cancellation without blocking the Android main thread. No background automatic
restart/resend is introduced; recovery stays in the original Rust queue/UUID.

The implemented supported-version selection is mediaProcessing on API35+, dataSync local-file
processing on API29–34, and the untyped foreground API below 29. Declare the
corresponding permissions/types and ongoing notification; start service from
visible user interaction. The actual system start can be rejected and must fail
before model dispatch. Android15+ imposes shared background time limits and
onTimeout handling, so a foreground service is not unlimited process lifetime.
References: [service types](https://developer.android.com/develop/background-work/services/fgs/service-types),
[timeouts](https://developer.android.com/develop/background-work/services/fgs/timeout).

Existing Dart callers still consume decode/transcribe/cancel. During cutover
those signatures remain, with their existing worker moved out of Activity into
app/service ownership. The root queue route and legacy route must not execute
native work concurrently. They are removed/restricted only after root's new
source command and Dart queue forwarding are both wired. Keeping compatibility
does not make the old path queue-compliant.

## Acceptance boundaries

Controlled JVM tests must distinguish begin-only close, unavailable admission,
duplicate immutable prepare, cancel-before-register, load failure retaining
ownership, raw publication before semantic handling, close waiting for call/
watcher exit, unknown key/close refusal, and Activity-independent owner state.
Current main/test component APK evidence does not prove this new broker/FGS path.
Complete Android acceptance additionally requires actual GUI queue import,
foreground/background and Activity recreation, same-UUID cancellation/recovery,
no duplicate worker, and stage/chunk journal evidence on the target phone.

## Implemented boundary and current validation

`NativeChunkCoordinator` retains a declared NoResources gate even if foreground
admission is unavailable. Prepare only creates an idle `LocalWhisperSession`;
actual process identity must succeed before a prepared response. Load is a
one-shot call after Rust's bind. A repeated identical next call reuses the saved
outcome and never repeats inference; changing its path is rejected. Full raw is
published before the 16 MiB consumption check. Failed cleanup keeps the session
and the shared native exclusion, and cannot be released as stopped.

The native exclusion is shared by the new session, synchronous stage decoder,
and compatibility legacy owner. Production `executeStage` requires a foreground
generation; the explicit instrumentation-only `executeFixtureStage` preserves
the older four-case component test without pretending it proves FGS admission.
Revocation seals new calls and atomically requests cancellation of active stage,
session and compatibility jobs. Every next/close remains on its calling thread.

`NativeMediaService` publishes admission only after successful system
`startForeground`, returns `START_NOT_STICKY`, and revokes/cancels on timeout or
destruction before stopping itself. The main thread does not join model work.
`MainActivity` has no long-task executor and does not cancel work on destruction.
Its `prepareNativeRuntime` MethodChannel operation is called after the Rust
library is initialized, from visible UI: start service, then register the exact
`NativeStageRunner` GlobalRef. `stopNativeRuntime` refuses while native ownership
is held. Dart must explicitly consume these operations; their existence alone
does not wire the default queue. Existing decode/transcribe/cancel remain usable
through the application-owned compatibility worker, with no automatic retry.

Release shrinker rules retain the dynamically resolved JNI classes/methods.
Their actual R8/release package identity still needs a real release build.

Current controlled validation compiles the real Android 36 service, Activity,
instrumentation and broker sources against installed Flutter profile embedding
and runs 20 chunk coordination cases, plus the original 14 stage, four envelope,
two independent ASR aggregation and five call/watcher cases. This is JVM/API
evidence, not a foreground-service device test or full Android processing flow.
Manifest, Gradle and shrinker inputs are hashed in this receipt; Gradle/R8 have
not been executed for this batch yet.
The actual application-domain `processDomain` instrumentation option reads the
same `/proc` sources as Rust. `verify_stage_device.py --with-lifecycle` additionally
starts the real service, prepares an idle no-model handle, recreates Activity,
then closes/releases and stops the service. Both options await the next matching
identified full main/test APK; no existing installed package proves this batch.
The lifecycle fixture intentionally uses artificial transport metadata, not a
trusted Rust permit, and never loads its placeholder model reference.

There is no performance-threshold or model-selection experiment in this batch.
400 MB remains an optimization target, and millisecond probes stay stopped.

## Actual default-route cancellation and process-death recovery

Physical run `android-default-lifecycle-20261017-07` used the identified complete
ARM profile APK from `20261017T170217Z-6212c80cf7d7`. This APK has an explicit
diagnostic Dart wrapper, but this run launched ordinary `/`, which delegates to
the product: real ImportPage SAF selection, local-recognition button, progress
stop/resume buttons and normal workspace. It did not run the short-flow route or
an instrumentation substitute. It remains distinct from a formal default-main
release package.

Two separate 95-second natural course excerpts have different content hashes;
the original Downloads recording was read only. Both are mono PCM16 at 16 kHz,
1,520,000 frames. Source A starts at 8.489 s, SHA
`c8bb3b2e7dcd8baf2d55c111dc08d22cd33b4aae725b9328d64181c4bf660d4a`;
source B starts at 103.489 s, SHA
`1c8c87fcd097530458b359ac0d691c82acda972ff76b749fa11d4f9c62ddd860`.
New shared test copies were selected through live SAF controls. Different names
alone were not used to claim independent content identity.

Task A `01a14ad9-7b2c-7731-8496-674b17909092` was genuinely active in ASR.
At actual next-start index 1, SIGSTOP briefly froze the entire app while SQLite,
WAL and native files were copied. The snapshot proves accepted chunk 0 and cursor
`(1,480000)`, not merely a raw file. After continuing the app, the real stop button
was clicked while it still displayed ASR. Final state is Cancelled revision 4,
generation 1; both native stages are Stopped. Three complete chunks had been
accepted by then, cursor `(3,1440000)`; no complete manifest exists. Its completed
prefix was retained unchanged. A was never resumed, and its task ID was not
reused as the kill/recovery case. The actual foreground service was also absent
after cancellation.

Task B `01a14adb-6d31-7ca7-9f69-eaa7c4918c09` was independently started and,
at actual next-start index 1, frozen for an equivalent consistent snapshot. Its
first chunk was already accepted, cursor `(1,480000)`, while the ASR stage was
Running. Only then was this application force-stopped, without clearing data or
uninstalling. Cold product launch retained the same UUID as Interrupted revision
3, generation 1. Before pressing Resume, a second frozen snapshot proves the old
ASR stage Stopped, a durable process-death receipt, and worker term 3 -> 4 / PID
13185 -> 16018. No recovery was inferred from an exception or an unverified PID.

Actual Resume produced next-start indices **1, 2, 3** under the same request,
generation 2, new term 4 and attempt 2; index 0 was not inferred again. All four
chunks are accepted, final cursor `(4,1520000)` and the manifest hash is durable.
Original chunk-0 bytes/hash survive kill, cold start and completion unchanged.
An independent oracle verifies each v2 envelope, original frame window, exact
embedded response-byte SHA, execution receipt, SQLite/file raw equality, and
decoded/source PCM samples. While resumed ASR ran, Home was actually pressed;
index 2 started while the app was not resumed and its foreground service was
alive. Returning through the launcher retained PID 16018 and the original task.

Before Resume, the system URI-permission table contained no bucket for this
application's actual UID. Restoration therefore did not depend on a surviving
SAF grant. The test did not invoke an explicit revoke API, substitute READ_MEDIA
app-ops, delete personal media or claim those as grant evidence. Both task native
stages ultimately stopped and the foreground service was absent.

The **local ASR recovery passed**, but the whole B course did not complete. The
default workspace has no semantic profile or group-fragments route value; the
following segmentation dispatch records `not_sent/invalid_input`, and the job
honestly remains NeedsManual revision 7 at Segment with stable code
`local_processing_requires_review`. Its ASR task already records raw manifest,
Parsed and StateAdvanced. No external semantic call, synthetic successful reply,
new UUID or replay of accepted inference was introduced to hide this boundary.
Human transcript/listening quality and word-timestamp acceptance are separate.
The original B task remains bound to its initial service-registry identity.
Adding an API/profile later does not authorize that UUID to switch identities;
the shared guard may correctly reject it. A future full-course test must use an
explicit new task under the chosen configuration. This receipt promises neither
free reuse of B's ASR in that new task nor implicit rebinding of its old command.

Immutable proof: `validation/android-default-cancel-kill-20261017-07.json`.
The frozen archives, actual UI trees/screenshots, numeric-only next-start traces,
own-UID permission summary and service dumps are hash-bound there. Previous
run-02 unfinished workspace and existing settings/learning data were untouched.

Immutable controlled receipt:
`validation/native-stage-coordination-20261017T145840Z-334f3bbc4efc.json`
records 27 unchanged inputs, the actual API/Flutter/compiler artifact hashes,
20 chunk + 14 stage + four envelope + two aggregation cases. The original five
speech/watcher cases also passed unchanged in
`target/local-speech-coordination/20261017T145333Z-deaae3d5bcdb/summary.json`.
Explicit physical-device run-as boot-id read succeeded; this is only a read-only
capability observation, not proof that the target application's SELinux domain
can read the same file. The new processDomain/idle-lifecycle fixture supplies
that actual application-domain check after a matching APK is installed.

## Default-main Release four-hour input: negative result, 2026-10-18

After the real cached-engine lifecycle/SAF repair passed, the installed
nondebuggable Release `ecd5bc5e` (APK SHA-256
`2c4af3b2a1e6f9bcb72e5d9c687ba3b1073ee2e15f66bdb715acbc8664912cc1`)
started a new default-page SAF/local-ASR task with a 460,796,870-byte WAV.
The original source remained untouched; its shared test copy SHA-256 was
`b5e7ff795e42e802aca4e00f773f30b551e10abfd553af9dbff1dae345f09ffb`.
The input is a repeated natural excerpt, 230,398,396 mono PCM16 frames at
16 kHz (14399.89975 seconds / 480 intended windows), not four hours of distinct
content or transcript-quality acceptance.

The new UUID `01a14b24-9429-7b36-9938-7d51d077fd41` genuinely entered ASR.
With the app sent Home, numeric native entries progressed continuously through
indices 0–94 under exactly one execution key and PID 24099. The last started
window was `[45120000,45600000)`; first-to-last next entry took 804.229 seconds.
The task then stopped progressing. The default UI showed `needs_manual / asr`,
the foreground service automatically disappeared, and the same app process
remained alive. These are separate observations: service absence is not native
stop authority, and starting window 94 does not prove its completion.

**Four-hour ASR did not pass.** Only 95 next entries were observed; the last
window and accepted-prefix count cannot be independently verified through this
Release's private DB/raw files. Existing standard own-process error tags had no
entries in the failure window, and the public UI projects a generic message;
the specific rejection code remains unknown. The existing command palette is
navigation-only, so no query backdoor or debug permission was added. The original
UUID/data remain intact: no Resume, model change, new ID, or source retry was
issued after failure. The idle read-only observer was stopped and its evidence
frozen after actual terminal UI observation.

Across 35 full-app samples, maximum sampled PSS/RSS was 655756/773316 kB.
This is not a measured process high-water mark. The 400 MB optimization target
was not passed and did not stop the task. The immutable negative receipt and
79 hash-bound logs/UI/system snapshots are recorded in
`validation/android-release-4h-20261018-01.json`.

### Standard same-signature Release read-only follow-up

The initial nondebuggable run's limits remain recorded above. A later, explicitly
authorized standard Android Instrumentation test independently read the preserved
Task7 without reinstalling its target APK or making it debuggable. This is a
separate test APK, not a product export/query interface or an old profile/debug
fixture. Android's documented `testBuildType = release` was selected using a
test-only Gradle init configuration over an exact `ecd5bc5e` checkout. The new
pure-Java runner references only framework/JSON APIs, never product internal
classes, Flutter, JNI, queue dispatch, model inference, or settings.

The successful test build executed 257 tasks and compiled its release dependencies
normally, including a shadow Rust library; no tasks were excluded. All tracked
checkout bytes stayed unchanged. The 12,700-byte test APK SHA-256 is
`cf35e19d8c2cf5c5bc3111a26b01935f036253f32e7951ee9f588cded34cc9b3`.
DEX definitions contain only the new runner, the test resource class, and the
runner's R8 API outline. Its public certificate and target package were checked
before installing **only** that test APK. A final canonical-C-path incremental
build reproduced identical APK bytes. Earlier wrapper-preparation and cross-drive
Kotlin cache failures remain separate failed receipts; temporary V mapping was
verified as belonging to this isolated checkout and removed. Android Gradle must
use the actual source path, as required by the project guidance.

The OS accepted the same-signature instrumentation against the nondebuggable
target. It restarted target PID 24099 as instrumentation PID 26692 under target
UID 10316; this is not another same-PID lifecycle result. Installed target APK
SHA-256 remained `2c4af3b2...64912cc1` before and after. With SQLite opened
`OPEN_READONLY`, the fixed original request reads `needs_manual / asr`, revision
3 / generation 1, stable code `local_processing_requires_review`. Its actual
cursor is index 94 / frame 45120000, with no manifest. All **94** journal rows
(indices 0–93) are accepted; their raw/receipt checksums and corresponding
published-file checksums match. Published `chunk-000094.json` is absent, as is a
DB raw row for index 94. There is no original window-94 response to analyze for
segment/word statistics. The specific native failure is still unknown.

DB and WAL file bytes match before/after reading; the SQLite `-shm` hash changed
and is explicitly recorded separately. All published raw hashes stayed unchanged.
No caption text, credential, model call, Resume, or dispatch was exposed or
performed. The result narrows the failure boundary to the next call at zero-based index 94 before original-response publication; it does not establish four-hour ASR
success. Test sources, build/device receipts, and the numeric/hash-only result
are recorded in `validation/release-readonly-receipt-20261018-01.json`.

The bounded builder is `build_release_receipt_test.py`; it requires an exact,
clean `ecd5bc5e` actual-path checkout, installed SDK/JDK/Flutter, offline-resolved
Flutter dependencies and the standard Gradle wrapper. It changes only test
configuration through an archived init script. `verify_release_receipt.py` checks
the fixed target APK identity, device alias hash, certificate, no active media
service and test class definitions before installing/running the test APK.
Platform denial stops the procedure. It never installs a target APK or relaxes
Android permissions.

Before any isolated window reproduction, a subsequent 16-second incremental
standard Release test build added only fixed-Task7 input identity reads. The
target APK remained unchanged and no model/Resume was called. The actual private
PCM window 94 is exactly 480000 mono PCM16 frames at 16 kHz, original range
`[45120000,45600000)`, payload SHA-256
`040efdd1579cea1bc72034e84e775b6dfed88c5823f276ac993f908f14d5ed01`.
It matches the host's original-frame slice byte for byte. The actual model's
SHA-256 matches the host resource `422f1ae4...1a8898`; the persisted plan requests
`en / independent`, recipe `62ae856c...3cb985e`. The private decoded WAV's full
container SHA is `5720fdb6...d516727`; it is not claimed equal to the host source
WAV or the slice container. Model/PCM, DB/WAL, and all 94 published raw bytes
remained unchanged across the read, with SHM reported separately. Task7 still
has 94 accepted chunks and no manifest. See
`validation/release-window-input-20261018-02.json`. This input identity result
does not yet establish a component reproduction or original failure cause.

### One fresh-context window-94 component reproduction

After the input-identity check above, exactly one independent ARM64 helper call
reused the clean `ecd5bc5e` adapter translation unit and its actual session
`open -> next -> close` route. It used the same pinned upstream, model hash,
480000 PCM-frame payload, language `en`, four threads, greedy strategy and
independent-context flags. A transparent linker wrapper forwarded the original
`whisper_full` parameters/callbacks unchanged exactly once. Only numeric times,
byte lengths and validity flags were recorded; no caption text was emitted.

The helper completed in 9.438 seconds with engine status 0, but the unchanged
adapter rejected `invalid_segment_evidence` and produced no response bytes.
Of four engine segments, index 1 had `t0=t1=700` in 10-ms units, ten nonempty
UTF-8 bytes and five tokens. Other ranges were `[0,700)`, `[700,1500)` and
`[1500,3000)`. This reproduces a concrete nonempty zero-width segment rejection
for the matching single-window input. It does not prove what happened inside
the original long-lived App context, which has no original window-94 raw.
Nothing was removed, expanded, clamped or fabricated to make the output pass.

The helper was independently linked against separately hashed archives from
the verified source-bound build directory; it was not a call into the installed
App SO. A stripped shadow of the original unstripped build SO reproduced the
published `8ac1a63b...0feb79` SHA, and all six adapter input hashes matched the
exact checkout. Earlier build-only identity/temporary-directory failures are
retained as failed receipts, with zero model calls. The original failed identity
check compared the unstripped build SO with the published stripped SO; only a
copy inside the probe directory was subsequently stripped to verify that relation.

Before loading the model, the helper waited for a one-shot stdin admission;
the host first verified its unique executable, PID and process start token.
Normal close returned, the native session registry was empty, the original PID
incarnation exited and both output readers joined. Five host-only regressions
cover normal exit, exact-process kill, reused PID protection, unknown identity
and a live helper despite an adb-shell exit. There was no App task dispatch,
Resume, target installation, raw rewrite, additional instrumentation, model
switch or second inference. App private DB/raw bytes were not reread by this
component probe. Task7 and its 94 accepted original responses remain preserved;
the helper observation is separate from that original failure.

The numeric evidence, source/compiler/archive hashes and explicit limits are in
`validation/release-window-component-20261018-01.json`. This result does not
change the failed four-hour acceptance or provide a successful recovery.
