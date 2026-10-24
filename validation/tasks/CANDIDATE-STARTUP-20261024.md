# Candidate startup checklist — 2026-10-24

Scope: read-only preparation. No build, installation, GUI launch, model execution, settings read or formal-data change was performed.

## Windows: normal main and workspace ownership

- `apps/linewise_app/lib/main.dart`: normal `main()` calls `launch()` with default `LinewiseApp` / `ShellPage`.
- `lib/src/workspace/platform.dart:createLocalWorkspace()` always uses `getApplicationSupportDirectory()/workspace`; no existing normal-main argument or environment switch supplies another root.
- Windows runner forwarding command-line arguments does not add a Dart workspace parser. Do not invent `--workspace` or assume APPDATA redirection works.
- Therefore starting the normal candidate EXE as the current Windows user can access the user's actual saved workspace. A formal-data backup / specifically chosen isolation environment must precede that visible GUI check.

## Existing isolated default-DLL check

Use the app source matching the fixed candidate. Set the library directory to the fixed candidate's verified unpacked folder containing `linewise_ffi.dll` (not an unrelated mutable build output).

From `apps/linewise_app`, after the candidate exists:

```powershell
$env:PUB_CACHE = 'D:/flutter/pub-cache'
$env:LINEWISE_DEFAULT_LOADER_NATIVE = '1'
$env:FRB_DART_LOAD_EXTERNAL_LIBRARY_NATIVE_LIB_DIR = '<verified fixed candidate unpacked directory>'
& 'D:/flutter/bin/flutter.bat' test --no-pub test/native_default_startup_test.dart --reporter expanded
```

`test/native_default_startup_test.dart` calls production `launch(app: SizedBox())` with the default `RustLib.init()`, performs the API handshake and opens an isolated `build/default-native-startup/actual-*/state.sqlite` session, then closes it. Do not substitute an explicitly named DLL (`LINEWISE_FFI_LIBRARY`) for this default-name check. This is native initialization evidence, **not visible normal-main GUI acceptance**. The README documents the same distinction. The static packaging guard is `scripts/release_support.py verify-default-loader --repo <absolute repo>`.

## Existing development GUI entry points

`tool/queue_gui_acceptance.dart` uses explicit root / DLL / fixture inputs via `LINEWISE_QUEUE_ACCEPTANCE_ROOT`, `LINEWISE_QUEUE_ACCEPTANCE_DLL`, `LINEWISE_QUEUE_ACCEPTANCE_PORT`, and `LINEWISE_QUEUE_ACCEPTANCE_INPUTS`. It injects a workspace factory and a synthetic loopback service. Other `tool/*validation.dart` entries are also dedicated validation roots. They must not be described as normal-main / packaged AOT GUI acceptance, nor rebuilt solely to imitate that acceptance.

Existing outer scripts are under `C:/Users/1/Documents/OMP/working/windows-offline-20261022/`. `verify-windows-native-candidate-20261024.ps1` verifies package contents; `run-deleted-diagnostics-startup-20261024.ps1` runs tests and formatting, not an isolated normal-main GUI launcher.

## Android availability observed

Command used: `D:/Android/sdk/platform-tools/adb.exe devices -l` (only device listing; adb auto-started its local daemon).

- `R5GL112SCMN`: `device`, physical tablet model `SM_X520` / `gts10fewifi`.
- No online emulator listed.
- No APK installation, activity launch, shell data inspection or device modification was performed.

These are point-in-time availability facts; check the device list again at actual acceptance time.
