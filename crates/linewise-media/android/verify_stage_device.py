"""Install this project's identified APK pair and run explicit platform fixtures."""
import argparse
from datetime import datetime, timezone
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import uuid
import wave
import zipfile
from release_support import digest, local_speech_inputs, public_signature, verify_apk_media

PACKAGE = "dev.linewise.linewise_app"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--adb", type=Path, required=True)
    parser.add_argument("--device", required=True)
    parser.add_argument("--device-alias", required=True)
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--java-home", type=Path, required=True)
    parser.add_argument("--build-record", type=Path, required=True)
    parser.add_argument("--with-lifecycle", action="store_true",
                        help="Also test actual foreground service and Activity recreation with an idle session, no model")
    options = parser.parse_args()
    if not re.fullmatch(r"[a-zA-Z0-9_-]{1,80}", options.device_alias):
        raise ValueError("A non-secret device alias is required")
    build = json.loads(options.build_record.read_text(encoding="utf-8-sig"))
    archive = options.build_record.parent
    artifacts = json.loads((archive / "artifacts.json").read_text(encoding="utf-8"))
    mode = build["build_mode"]
    main_apk = archive / ("app-" + mode + ".apk")
    test_apk = archive / "app-debug-androidTest.apk"
    for apk in (main_apk, test_apk):
        expected = next(item for item in artifacts if item["name"] == apk.name)
        if digest(apk) != expected["sha256"] or apk.stat().st_size != expected["bytes"]:
            raise ValueError("APK differs from its immutable build archive")
    if digest(main_apk) != build["apk_sha256"]:
        raise ValueError("Build record does not identify the main APK")
    abis = build["requested_abis"]
    native = local_speech_inputs(abis)
    package = verify_apk_media(main_apk, abis)
    if native != build["local_speech_inputs"] or package["packaged_native_inputs"] != native:
        raise ValueError("Source-bound JNI inputs changed since APK build start")
    with zipfile.ZipFile(main_apk) as apk:
        advertised = {name.split("/")[1] for name in apk.namelist() if name.startswith("lib/") and name.endswith(".so")}
        if advertised != set(abis):
            raise ValueError("APK advertises unverified native ABIs")
    for abi in abis:
        with zipfile.ZipFile(main_apk) as apk:
            for library in ("libflutter.so", "liblinewise_ffi.so", "liblinewise_whisper.so"):
                if apk.namelist().count("lib/" + abi + "/" + library) != 1:
                    raise ValueError("Complete Flutter/Rust/Whisper ABI set required")
    tools = sorted((options.sdk / "build-tools").iterdir(), key=lambda p: tuple(map(int, re.findall(r"\d+", p.name))))
    aapt = next(directory / "aapt.exe" for directory in reversed(tools) if (directory / "aapt.exe").is_file())
    for apk, expected_package in ((main_apk, PACKAGE), (test_apk, PACKAGE + ".test")):
        badging = subprocess.check_output([str(aapt), "dump", "badging", str(apk)], text=True, encoding="utf-8", errors="replace")
        if not re.search(r"^package: name='" + re.escape(expected_package) + r"'", badging, re.MULTILINE):
            raise ValueError("Only this project's APK pair may be installed")
    main_signature, _ = public_signature(main_apk, options.sdk, options.java_home)
    test_signature, _ = public_signature(test_apk, options.sdk, options.java_home)
    if main_signature["certificate_sha256"] != test_signature["certificate_sha256"]:
        raise ValueError("Instrumentation/main APK signing identities differ")

    repository = Path(__file__).resolve().parents[3]
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid.uuid4().hex[:12]
    run = repository / "target/native-stage-device" / run_id
    run.mkdir(parents=True, exist_ok=False)
    record = {"run_id": run_id, "scope": "installed_platform_fixture_not_rust_jni_or_fgs",
              "device": options.device_alias, "device_serial_sha256": hashlib.sha256(options.device.encode("utf-8")).hexdigest(),
              "build_id": build["build_id"], "build_mode": mode, "build_record_sha256": digest(options.build_record),
              "main_apk_sha256": digest(main_apk), "test_apk_sha256": digest(test_apk),
              "native_inputs": native, "main_signature": main_signature, "test_signature": test_signature,
              "models_run": 0, "flutter_ui_started_by_test": False, "rust_jni_bridge_registered": False,
              "foreground_service": False, "status": "starting", "passed": False}

    def adb(*arguments, timeout=180):
        result = subprocess.run([str(options.adb), "-s", options.device, *arguments],
                                capture_output=True, timeout=timeout)
        if result.returncode:
            # Never serialize the subprocess command, which contains the serial.
            message = (result.stdout + result.stderr).decode("utf-8", "replace").replace(options.device, "[device]")
            (run / "android-error.txt").write_text(message, encoding="utf-8")
            raise RuntimeError("Explicit target Android operation failed")
        return result.stdout

    def installed_hash(name):
        paths = adb("shell", "pm", "path", name).decode().splitlines()
        hashes = [adb("shell", "sha256sum", line.removeprefix("package:")).split()[0].decode()
                  for line in paths if line.startswith("package:")]
        if len(hashes) != 1:
            raise RuntimeError("Single identified project APK required")
        return hashes[0]

    try:
        device_abis = adb("shell", "getprop", "ro.product.cpu.abilist").decode().strip().split(",")
        if not set(abis).intersection(device_abis):
            raise RuntimeError("APK ABIs do not match explicit target")
        record.update(device_abis=device_abis,
                      device_model=adb("shell", "getprop", "ro.product.model").decode().strip(),
                      device_sdk=adb("shell", "getprop", "ro.build.version.sdk").decode().strip())
        adb("install", "-r", str(main_apk)); adb("install", "-r", "-t", str(test_apk))
        record["installed_main_apk_sha256"] = installed_hash(PACKAGE)
        record["installed_test_apk_sha256"] = installed_hash(PACKAGE + ".test")
        if record["installed_main_apk_sha256"] != record["main_apk_sha256"] or record["installed_test_apk_sha256"] != record["test_apk_sha256"]:
            raise RuntimeError("Installed project APK identity differs")
        lifecycle = ("-e", "foregroundLifecycle", "true") if options.with_lifecycle else ()
        result = adb("shell", "am", "instrument", "-w", "-r", "-e", "stageRunner", "true", *lifecycle,
                     PACKAGE + ".test/dev.linewise.media.MediaDecoderInstrumentation").decode("utf-8", "replace")
        (run / "instrumentation.txt").write_text(result, encoding="utf-8")
        marker = re.search(r"NATIVE_STAGE_FIXTURE_OK (\{[^\r\n]+\})", result)
        if "MEDIA_DECODE_OK" not in result or marker is None:
            raise RuntimeError("Platform fixture did not finish")
        fixture = json.loads(marker.group(1))
        if options.with_lifecycle:
            lifecycle_marker = re.search(r"NATIVE_CHUNK_LIFECYCLE_OK (\{[^\r\n]+\})", result)
            if lifecycle_marker is None:
                raise RuntimeError("Foreground lifecycle fixture did not finish")
            lifecycle_report = json.loads(lifecycle_marker.group(1))
            if lifecycle_report.get("cases") != 4 or lifecycle_report.get("models_run") != 0 or not all(
                lifecycle_report.get(name) is True for name in
                ("foreground_service", "activity_recreated", "idle_session_retained", "close_confirmed")
            ) or lifecycle_report.get("rust_jni_bridge") is not False or lifecycle_report.get("default_queue_route") is not False:
                raise RuntimeError("Foreground lifecycle fixture scope differs")
            record.update(foreground_service=True, foreground_lifecycle=lifecycle_report,
                          flutter_ui_started_by_test=True,
                          scope="installed_platform_and_idle_fgs_lifecycle_not_rust_queue")
        if fixture["cases"] != 4 or fixture["source_unchanged"] is not True or fixture["model_run"] or fixture["jni_rust_bridge"]:
            raise RuntimeError("Fixture scope or invariants differ")
        name = fixture["artifact_name"]
        if not re.fullmatch(r"stage-[a-f0-9-]+\.wav", name):
            raise RuntimeError("Unexpected private fixture artifact name")
        raw = adb("exec-out", "run-as", PACKAGE, "cat", "files/media-proof/" + name)
        (run / "stage.wav").write_bytes(raw)
        if hashlib.sha256(raw).hexdigest() != fixture["artifact_sha256"] or len(raw) != fixture["artifact_byte_len"]:
            raise RuntimeError("Pulled fixture differs from platform receipt")
        with wave.open(io.BytesIO(raw), "rb") as pcm:
            rate, channels, frames, width = pcm.getframerate(), pcm.getnchannels(), pcm.getnframes(), pcm.getsampwidth()
            if rate != 48000 or channels != 1 or width != 2 or not 0.95 <= frames / rate <= 1.1 or not any(pcm.readframes(frames)):
                raise RuntimeError("Independent PCM oracle rejected decoded fixture")
        record.update(status="passed", passed=True, cases=4, fixture=fixture,
                      pcm_oracle={"rate": rate, "channels": channels, "frames": frames, "sample_width": width})
    except BaseException as failure:
        record.update(status="failed", failure_type=type(failure).__name__)
        raise
    finally:
        (run / "summary.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
        print(json.dumps({"status": record["status"], "proof": str(run / "summary.json")}))


if __name__ == "__main__":
    main()
