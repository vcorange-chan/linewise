# Windows service removal and queued video report, 2026-10-20

- Installed test DLL is still 8d220142 artifact SHA256 a83d70c90f2e8fb805a6e98f099ed29039edaea999c1a5ef927f8e2e2f4e8db5. No package replacement or configuration write was performed.
- User reports clicking service trash does not remove the card. Two new widget regressions remove a routed text profile and a routed speech profile, save the remaining configuration, and check route clearing. Both pass against current main; this does NOT reproduce or close the installed UI defect. Immediate controller disposal is not proven to be the cause.
- User screenshot and public UI show task 5 subtitle import needs_manual at segment; new ComputerArchitectureLecture1.mp4 task 6 is queued without stages. The WS 15 / 45000081 audio-packet timeout displayed below belongs to cancelled historical task 1, not task 6. Do not retry cloud upload based on this screenshot.
- Current UI observation did not show rename/cancel/resume actions on these task cards. Investigate queue action projection/runtime health before claiming task 6 has started ASR. Preserve all real inputs, request IDs and existing results.
- FFmpeg/ffprobe exist, and the installed omp-runtime.json references the existing executables. This excludes missing files only, not successful decoding or invocation.
- Regression run: flutter test --no-pub test/speech_settings_test.dart --plain-name "removing a selected": 2 passed, actual exit 0. An earlier driver used an incorrect relative path and later ran no matching tests (exit 1); no passing result is attributed to that attempt.
- User pressed physical Escape during the following read-only window observation. Computer Use stopped immediately; no further UI input in this turn. Both reported defects remain open.
## User clarification: full-window unresponsiveness

- User clarified the trash icon was not an isolated removal defect: the entire Windows App stopped responding, including the title-bar Close button. The user terminated it in Task Manager.
- User then confirmed a normal restart restored page navigation, service removal and title-bar Close. This is a transient application responsiveness defect; do not report service deletion as independently broken or fixed by the new widget tests.
- Root cause remains unconfirmed; no original hang dump/stack was captured. The historical task-1 provider timeout still cannot be attributed to queued task 6.
- Static follow-up: ShellPage._closeForExit cancels OS exit on WorkspaceController.close failure. close seals input admission and sets ready=false before asynchronous cleanup; on cleanup failure it retains the window and reports a retry-close notice. This path can explain an inert retained window AFTER a close attempt, but does not establish the cause of the user's initial hang BEFORE clicking Close. Do not silently relax shutdown ownership/data guarantees based on this hypothesis.
- No new real-service requests, model runs, package replacement, service deletion or task cancellation were performed for this clarification. Existing regression results remain 2 passed; the installed-hang issue is open pending reproduction evidence.
