# Windows English GPU offline — current handoff

Read this file first. Do not reread historical DEVELOPMENT/PROGRESS logs unless a linked fact is needed.

## User-approved scope (2026-10-22)

- Independent worktree: D:/Projects/Linewise-integration-20261020; branch codex/native-integration-20261020; starting HEAD 83b926095288c47e008922e0276d012c81e2e937, clean under elevated Git.
- Windows, English, offline course creation, no translation, original transcript and original audio preserved. No cloud grouping/cleanup/review calls for this mode.
- Whisper must use GPU. A machine without a usable GPU does not silently run Whisper on CPU; keep cloud creation available. Development target: RTX 4060 Laptop, 8188 MiB VRAM, CUDA toolkit13.4 present. First dev build sm89 is not a claim of all-GPU compatibility.
- Native Whisper -> shared Rust English sentence boundaries -> reuse reliable timing or wav2vec2/CTC alignment -> existing media/save/playback. Do not treat subtitle/chunk boundaries as complete sentences or split a complete long sentence by the legacy length threshold.
- Diagnose natural CTC failure first; integrate local segmentation after attribution/evidence is available. Parallel preparation of pure functions/build adapters is allowed.
- Keep current master and published 78c4d861 packages/installations unchanged. No merge back, no release upload, no formal user DB or credentials.
- Latest user instruction (2026-10-22): continue full work; previous remaining25% stop/reserve28% rule is cancelled. Never redeem resets automatically.

## Architecture decisions already answered

More languages/backends/providers may follow: pure sentence rules in core; native execution/media in existing adapters; orchestration in app/bootstrap. Flutter/headless share implementation. No business rules in Dart. Accounts/payments/server remain out of scope. User runtime has no Python; development conversion/testing scripts may use Python.

## Live task ownership

- root: CTC diagnostics/attribution, app/bootstrap offline integration, batch verification/Git/handoff.
- offline_sentences: core/offline_sentences.rs + one lib.rs export; deterministic UTF8 spans, exact text preservation, no production callers yet.
- native_gpu_worker: Windows worker/CMake/packaging and Windows-only shared native-session macro; no Android behavior change, no real model or heavy build until root coordinates.
- offline_wiring_audit: read-only entry/identity/cloud-dependency and existing asset recovery audit.

## Confirmed gaps and precise locations

1. Historical natural CTC attempt: quality code conflates invalid/zero-width interval, non-finite confidence and out-of-range confidence. Only75B error summary was stored; exact cause UNKNOWN. First earlier fixture failure lost spaces and was fixed before actual inference.
2. ctc.rs align_section (~646) and assemble_subtitle (~715) reject evidence without retaining word/frame/score/predicate. ctc_onnx.rs serializes generic failure. Need bounded numeric/index diagnostics and replayable developer emissions before another model attempt; no threshold relaxation.
3. Existing Windows ASR route: AudioSource -> speech_for_job -> windows_chunk_factory. Do NOT switch Windows to NativeAudioSource: WindowsCtcPlatform::chunk_io cannot transcribe.
4. audio_import.rs -> lib.rs group_and_store -> grouping::group_cues still calls cloud text provider. preparation.rs cleanup/translation must not run for offline mode. analysis=None already projects clean=raw and translation=None.
5. lib.rs store_confirmed_grouping calls core resegment (25s/180 Latin chars) which can break complete sentences; offline mode needs its own explicit versioned preserve-sentence policy while reusing persistence.
6. windows_chunk_factory recipe saysdevice=cpu. New runtime/backend and offline sentence version must be persistent task identity; unrelated cloud/text settings must not invalidate offline jobs. Old commands/replay bytes remain authoritative.
7. Model importer only checks existing formats; English CTC alphabet normalization currently does not support numeric spoken forms. Do not delete numbers to pass alignment.
8. Model assets/old natural fixture were not found at exact historical paths (old C zhuju-step/working and D target equivalents). Do not use fake host test files. Asset recovery audit pending.
9. Runtime19->20 private sample upgrade/backup restore was verified historically; not a current native GUI/install acceptance. New integration package remains unbuilt/uninstalled.

## Resource and Git rules

- Latest physical free memory read about1.7 GiB. Existing developer model-start floor3.5 GiB still applies; do not infer previous one-time exceptions persist. GPU VRAM free about7956 MiB. One heavy build/model at a time.
- Git in ordinary restricted sandbox misreports worktree/cwd access. Elevated Git works; this is permissions, not a repository change. Always verify branch and use safe.directory. Do not change Git configuration to work around it.
- Batch commits stage explicit owned files only; other agents share this worktree. No blanket add/push. Original progress59/65, human listening5/5 remains unless actual new acceptance closes original items.
- C:/Users/1/Documents/OMP is outer materials/releases/brand; brand is user's logo asset. Never move or edit it in this batch. Main source D:/Projects/Linewise.
- User's old personal workflow notebook path C:/Users/1/Documents/ChatGPT/计算机/笔记/软件开发先验工作流.md is absent; the user-provided AGENTS instructions and recorded shared-boundary decisions are available. No new scope questions remain for this batch.

## Verification and next step

No new model/build/runtime acceptance yet. Root is implementing specific CTC evidence diagnostics before model recovery/rerun. Local sentence module and CUDA adapter are parallel preparation only.

Prior narrow evidence pointers (read only when needed):
- validation/native-ctc-evidence-triage-20261021-01.json
- validation/native-offline-next-natural-model-20261019-01.json
- validation/native-offline-next-real-model-20261019-01.json
- validation/tasks/native-integration-20261020.md
- Main tree validation/native-schema-upgrade-restore-20261021-01.json

Update this file after each verified batch: commit, exact commands/results, current files, model/input locations and hashes, next single action, quota. Keep it short; do not paste raw transcripts or long logs.

## Latest verified source batch (2026-10-22)

- CTC observer APIs now distinguish reject predicate/stage, word/sentence index, frames/ms and finite confidence. Legacy errors/threshold/raw fields unchanged. Production sidecar and developer emission capture remain next work.
- Root CTC15 + ONNX12 passed; media strictClippy0. First test compile1(no PartialEq) retained, then corrected final subtitle byte-comparison passed.
- Delegate core sentence spans13passed, strictClippy0; numeric-reference regression first failed then fixed. Prepared only, not used by production yet.40 different related cases combined.
- Receipt: validation/windows-offline-source-controls-20261022-01.json. No real inference, GUI, installation or master merge.
- Historical oldPython reference also failed same original natural WAV/TXT (validation/natural-text-fallback-20261018-01.json); root cause stillUNKNOWN. Original model/input caches absent; recovering exact source or explicitly new natural comparison required.
- GPU source controls12passed and object compile0; CUDA link/probe not yet passed. Delegate owns single heavy build window now; do not run other heavy build/model simultaneously.
- Quota last read48%used/52%remaining. Next: persist specific CTC numeric diagnostics and developer-replay emissions, restore assets, then one controlled diagnostic when resources allow. No production local segmentation until CTC attribution has evidence.

## GPU build and actual short-model batch (2026-10-22)

- Final CUDA worker linked0, positive GPU probe0 and masked-device probe3; exact compiled-source/binary/dependency hashes verified. No full CUDA rebuild needed.
- Actual base-q5_1 59,707,625B + new natural20.16s input:4.125s/exit0,5 cues/36 accepted words; one cue rejected word timing retained in raw. Not full word-timing/course/GUI acceptance.
- Masked GPU actual load:exit3,zero ACK/raw; no CPU fallback. Scope is RTX4060/sm89, not all GPU vendors.
- Receipts:validation/native-cuda-worker-build-20261022-01.json and native-cuda-worker-real-short-20261022-01.json. Developer runner:validation/tasks/run-windows-cuda-worker-short.ps1.
- Assets restored under target/offline-assets-20261022-01. Whisper59.7MB, official CTC377.7MB, locked ORT DLL SHA013017fa…; private developer ONNX/protobuf only, no user/global Python dependency.
- User explicitly approved this serial low-memory short experiment. CUDA conversion produced target/ctc-export-20261022-01/english-ls960.onnx SHA00425739055e2357b9f76ddbaba10d5cb1232cbb6fb263390b084495cf456952 (new identity, not historical ONNX).
- CTC new natural input diagnostic33s/exit0 captured2 emission windows; exact reject is word0,Anyways,confidence0.22224864<0.5,positive2–222ms. Root compares decoder against original reference before attribution. Old MP3/WAV absent:current MP4 audio is a new comparison, original253B target text exactSHA4305f849… . No threshold changed.
- Next:reference decoder replay over captured emissions; finish GPU identity and explicit cloud-free app tail; only then activate explicit offline route. Main/released install untouched.