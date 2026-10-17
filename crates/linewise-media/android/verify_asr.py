"""Run installed JNI ASR on an explicit local model/audio in an Android emulator."""
import argparse
import json
import hashlib
import math
from pathlib import Path
import re
import subprocess
import uuid
from datetime import datetime, timezone
from session_fixture_oracle import verify_session_fixture


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--adb", required=True)
    parser.add_argument("--device", default="emulator-5554")
    parser.add_argument("--device-alias", default="android-device", help="Public evidence label; raw serial is never saved")
    parser.add_argument("--package", default="dev.linewise.linewise_app")
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--audio", type=Path, default=Path(__file__).resolve().parent / "src/androidTest/assets/hello.fixture.wav", help="Fixed synthetic English PCM fixture; optional explicit override must match the test oracle")
    parser.add_argument("--with-ui", action="store_true", help="Start installed full Flutter app and require its first frame before ASR")
    parser.add_argument("--session-fixture", action="store_true", help="Also run explicit synthetic two-window session plus resumed tail, not the Rust queue")
    parser.add_argument("--build-record", type=Path, help="Immutable build.json with build_mode/build_id/apk_sha256; must match installed APK")
    parser.add_argument("--require-allocation-metrics", action="store_true", help="Require all eight numeric-only initialization allocation counters")
    parser.add_argument("--expect-decoder-overlay", choices=["none", "decoder-init-batch32-v1"], help="Reject a run using a different experimental initializer")
    parser.add_argument("--reference-response", type=Path, help="Require exactly unchanged language, text, word timings and probabilities against an archived raw response")
    args = parser.parse_args()
    if not re.fullmatch(r"[a-zA-Z0-9_.]+", args.package):
        raise ValueError("Invalid application package")
    if not args.model.is_file() or not args.audio.is_file():
        raise ValueError("Explicit existing model and speech fixture required")
    base = [args.adb, "-s", args.device]

    def adb(*arguments, timeout=180):
        return subprocess.run([*base, *arguments], check=True, capture_output=True, timeout=timeout).stdout

    build = None
    if args.build_record:
        build = json.loads(args.build_record.read_text(encoding="utf-8-sig"))
        installed = adb("shell", "pm", "path", args.package).decode("utf-8").splitlines()
        installed_hashes = [adb("shell", "sha256sum", path.removeprefix("package:")).split()[0].decode("ascii")
                            for path in installed if path.startswith("package:")]
        if build["apk_sha256"] not in installed_hashes:
            raise RuntimeError("Build record does not match installed APK; refusing model run")

    adb("shell", "run-as", args.package, "mkdir", "-p", "files/media-proof")
    remote_model = "files/media-proof/ggml-model.bin"
    remote_audio = "files/media-proof/hello-\U0001f30d.wav"
    checksums = {}
    for source, target in [(args.model, remote_model), (args.audio, remote_audio)]:
        # Windows adb shell stdin stops at Ctrl-Z (0x1a), even without a PTY.
        # adb push is a binary transfer; then copy into the debuggable app sandbox.
        staging = "/data/local/tmp/linewise-asr-" + uuid.uuid4().hex
        adb("push", str(source), staging)
        try:
            adb("shell", "run-as", args.package, "cp", staging, target)
        finally:
            adb("shell", "rm", "-f", staging)
        remote_hash = adb("shell", "run-as", args.package, "sha256sum", target).split()[0].decode("ascii")
        with source.open("rb") as file:
            local_hash = hashlib.file_digest(file, "sha256").hexdigest()
            if local_hash != remote_hash:
                raise RuntimeError("Model/audio binary transfer failed checksum verification")
            checksums[target] = local_hash
    root = "/data/user/0/" + args.package + "/"
    workspace = Path(__file__).resolve().parents[3]
    output = workspace / "target/media-android-proof"
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    run = output / "asr-runs" / run_id
    run.mkdir(parents=True, exist_ok=False)
    result = adb("shell", "am", "instrument", "-w", "-r", "-e", "proofId", run_id, "-e", "sessionFixture", str(args.session_fixture).lower(), "-e", "withUi", str(args.with_ui).lower(), "-e", "model", root + remote_model, "-e", "audio", root + remote_audio,
                 args.package + ".test/dev.linewise.media.MediaDecoderInstrumentation", timeout=900).decode("utf-8", "replace")
    (run / "instrumentation.txt").write_text(result, encoding="utf-8")
    print(result.strip())
    failures = []
    normal_passed = "LOCAL_WHISPER_ASR_OK" in result
    cancel_passed = "LOCAL_WHISPER_CANCEL_OK" in result
    if not normal_passed: failures.append("normal_fixture_failed")
    if not cancel_passed: failures.append("cancel_fixture_failed")
    if args.with_ui and "FULL_APP_FLUTTER_FIRST_FRAME_OK" not in result: failures.append("flutter_first_frame_unconfirmed")
    try:
        raw = adb("exec-out", "run-as", args.package, "cat", "files/media-proof/asr-response-" + run_id + ".json")
    except subprocess.CalledProcessError:
        raw = b""; failures.append("normal_raw_missing")
    (run / "response.json").write_bytes(raw)
    try:
        response = json.loads(raw)
        if not isinstance(response, dict): raise ValueError("Response object required")
    except (ValueError, UnicodeError):
        response = {}; failures.append("normal_raw_invalid_json")
    if args.expect_decoder_overlay and response.get("runtime", {}).get("decoder_init_overlay") != args.expect_decoder_overlay:
        failures.append("decoder_initializer_mismatch")
    if args.require_allocation_metrics:
        allocations = response.get("runtime", {}).get("initial_allocated_mb", {})
        expected_keys = {"model", "kv_self", "kv_cross", "kv_pad", "conv", "encode", "cross", "decode"}
        if set(allocations) != expected_keys or any(type(value) not in (int, float) or not math.isfinite(value) or value <= 0 for value in allocations.values()):
            failures.append("allocation_metrics_invalid")
    if response.get("runtime", {}).get("complete") is not True:
        failures.append("normal_raw_incomplete")
    segments = response.get("segments", [])
    proof = {"run_id": run_id, "scope": "full_app" if args.with_ui else "native_component", "execution_route": "instrumentation_direct_localwhisper_not_rust_queue", "foreground_service": False, "outer_stop_proof": False, "run_directory": str(run), "model_path": str(args.model.resolve()), "model_sha256": checksums[remote_model], "model_bytes": args.model.stat().st_size, "audio_sha256": checksums[remote_audio], "device": args.device_alias, "device_serial_sha256": hashlib.sha256(args.device.encode("utf-8")).hexdigest(), "segments": len(segments), "words": sum(len(segment.get("words", [])) for segment in segments), "runtime": response.get("runtime", {}), "normal_passed": normal_passed, "cancel_passed": cancel_passed, "raw_sha256": hashlib.sha256(raw).hexdigest()}
    if args.reference_response:
        reference_bytes = args.reference_response.read_bytes()
        reference = json.loads(reference_bytes)
        if response.get("language") != reference.get("language") or response.get("segments") != reference.get("segments"):
            failures.append("reference_segments_mismatch")
        proof["reference_response_sha256"] = hashlib.sha256(reference_bytes).hexdigest()
        proof["matches_reference_segments"] = "reference_segments_mismatch" not in failures
    apk_paths = adb("shell", "pm", "path", args.package).decode("utf-8").splitlines()
    proof["installed_apk_sha256"] = {
        path.removeprefix("package:"): adb("shell", "sha256sum", path.removeprefix("package:")).split()[0].decode("ascii")
        for path in apk_paths if path.startswith("package:")
    }
    proof["installed_apk_bytes"] = {
        path.removeprefix("package:"): int(adb("shell", "stat", "-c", "%s", path.removeprefix("package:")))
        for path in apk_paths if path.startswith("package:")
    }
    if args.with_ui:
        proof["flutter_first_frame"] = "FULL_APP_FLUTTER_FIRST_FRAME_OK" in result
        proof["rust_library_loaded"] = "FULL_APP_FLUTTER_FIRST_FRAME_OK" in result
        proof["debuggable"] = "debuggable=true" in result
    if args.build_record:
        if build["apk_sha256"] not in proof["installed_apk_sha256"].values():
            raise RuntimeError("Build record does not match the actually installed APK")
        proof["build_mode"] = build["build_mode"]
        proof["build_id"] = build["build_id"]
        with args.build_record.open("rb") as record:
            proof["build_record_sha256"] = hashlib.file_digest(record, "sha256").hexdigest()
    for field, pattern in [("jni_sha256", r"jniSha256=([0-9a-f]{64})"), ("elapsed_ms", r"LOCAL_WHISPER_ASR_(?:OK|RESULT) elapsedMs=(\d+)"), ("cancel_elapsed_ms", r"LOCAL_WHISPER_CANCEL_(?:OK|FAILED) elapsedMs=(\d+)"), ("baseline_rss_kb", r"LOCAL_ASR_BASELINE_OK rssKb=(\d+)"), ("baseline_peak_rss_kb", r"LOCAL_ASR_BASELINE_OK rssKb=\d+ peakRssKb=(\d+)"), ("process_peak_rss_kb", r"PROCESS_MEMORY_OK peakRssKb=(\d+)")]:
        match = re.search(pattern, result)
        if match:
            proof[field] = match.group(1) if field == "jni_sha256" else int(match.group(1))
    cancellation = re.search(r"LOCAL_WHISPER_CANCEL_OK elapsedMs=\d+ outcome=([a-z_]+)", result)
    proof["cancel_outcome"] = cancellation.group(1) if cancellation else "unrecorded"
    proof["native_abort_exercised"] = proof["cancel_outcome"] == "cancelled"
    if proof["cancel_outcome"] == "late_complete_preserved":
        late = adb("exec-out", "run-as", args.package, "cat", "files/media-proof/asr-late-cancel-response-" + run_id + ".json")
        (run / "late-cancel-response.json").write_bytes(late)
        proof["late_cancel_raw_sha256"] = hashlib.sha256(late).hexdigest()
    if args.session_fixture:
        session_raw = {}
        for suffix in ("chunk-000000.json", "chunk-000001.json", "resume/chunk-000001.json"):
            name = "session-" + run_id + "/" + suffix
            try:
                artifact = adb("exec-out", "run-as", args.package, "cat", "files/media-proof/" + name)
                path = run / name; path.parent.mkdir(parents=True, exist_ok=True); path.write_bytes(artifact)
                session_raw[name] = artifact
            except subprocess.CalledProcessError:
                pass # Missing is unconfirmed, never a zero-byte or successful chunk.
        marker = re.search(r"LOCAL_WHISPER_SESSION_OK (\{[^\r\n]+\})", result)
        try:
            if marker is None: raise ValueError("Session completion unconfirmed")
            report = json.loads(marker.group(1))
            (run / "session-device-report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
            proof["session"] = verify_session_fixture(report, session_raw, args.audio, run_id)
        except (ValueError, KeyError):
            proof["session"] = {"passed": False, "preserved_artifacts": len(session_raw)}
            failures.append("session_fixture_unconfirmed")
        memory = re.search(r"SESSION_PROCESS_MEMORY_OK peakRssKb=(\d+)", result)
        if memory: proof["session_process_peak_rss_kb"] = int(memory.group(1))
    proof["failure_codes"] = failures
    proof["passed"] = not failures
    (run / "verification.json").write_text(json.dumps(proof, indent=2), encoding="utf-8")
    # Compatibility/latest aliases; immutable evidence is always the run directory.
    (output / "asr-response.json").write_bytes(raw)
    (output / "asr-verification.json").write_text(json.dumps(proof, indent=2), encoding="utf-8")
    print("ANDROID_LOCAL_ASR_RAW_REPLAY_READY " + json.dumps(proof))
    if failures:
        (run / "failure.json").write_text(json.dumps(proof, indent=2), encoding="utf-8")
        raise RuntimeError("Android local ASR acceptance failed; raw and independent cancellation evidence retained: " + str(run))


if __name__ == "__main__":
    main()
