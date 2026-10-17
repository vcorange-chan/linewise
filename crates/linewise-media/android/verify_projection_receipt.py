"""Only a new signed standard test APK; never install/modify the target App.

Read the fixed original Task7 and, optionally, one explicitly supplied new
window-test UUID. Bind all reads to the exact new candidate/test build receipt.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shlex
import subprocess
import zipfile

from release_support import public_signature
from verify_release_receipt import dex_classes

TARGET = "dev.linewise.linewise_app"
RUNNER = "dev.linewise.media.ProjectionReceiptInstrumentation"
OLD = "01a14b24-9429-7b36-9938-7d51d077fd41"
COMMIT = "96e59923e5fa1f97d9800f2bf631ac282d01e318"
CERT = "90672631504565476d74bae8f51b0a2d791a8aedefa7b71c80c8e0653dfe212c"
DEVICE = "d2285f8877ed7c2fb273753d278ca30e88bc6343936b9d93c35c576b8386f65f"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def validate_arguments(apk_hash, state, new):
    if not re.fullmatch(r"[0-9a-f]{64}", apk_hash or ""):
        raise ValueError("Exact target APK SHA required")
    if state not in {"needs_manual", "cancelled"}:
        raise ValueError("Explicit bounded old-task state required")
    if new is not None and (state != "cancelled" or new == OLD or not re.fullmatch(
            r"[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}", new)):
        raise ValueError("Only one explicit new UUIDv7 after old-task cancellation")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("test-apk", "build-receipt", "old-before-receipt", "sdk", "java-home", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    for name in ("expected-test-sha", "target-apk-sha", "serial"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--expected-old-state", choices=["needs_manual", "cancelled"], required=True)
    parser.add_argument("--new-request-id")
    args = parser.parse_args()
    validate_arguments(args.target_apk_sha, args.expected_old_state, args.new_request_id)
    assert hashlib.sha256(args.serial.encode()).hexdigest() == DEVICE
    build = json.loads(args.build_receipt.read_text())
    assert build["source_commit"] == COMMIT and build["exit_code"] == 0
    assert build["product_sources_unchanged"] and build["runner_unchanged"]
    assert build["target_apk_sha256"] == args.target_apk_sha == digest(Path(build["target_apk_path"]))
    assert build["test_apk_sha256"] == args.expected_test_sha == digest(args.test_apk)
    original = json.loads(args.old_before_receipt.read_text())
    assert original["request_id"] == OLD and original["accepted_count"] == 94
    out = args.output.resolve(); out.mkdir(parents=True, exist_ok=False)
    record = {"scope": "Standard signed release read-only task/failed-projection evidence; no product hook",
              "serial_sha256": DEVICE, "device_alias": "physical-arm64-01", "target_installed": False,
              "test_installed": False, "task_cancel_or_Resume_called": False, "models_run": 0,
              "target_apk_sha256": args.target_apk_sha, "test_apk_sha256": args.expected_test_sha,
              "expected_old_state": args.expected_old_state, "new_request_id": args.new_request_id,
              "build_receipt_sha256": digest(args.build_receipt), "old_before_receipt_sha256": digest(args.old_before_receipt)}
    def adb(*command, check=True):
        result = subprocess.run([str(args.sdk / "platform-tools/adb.exe"), "-s", args.serial, *command],
                                capture_output=True, timeout=240)
        if check and result.returncode:
            raise RuntimeError("Scoped standard test command failed")
        return result
    def shell(*command):
        return adb("shell", shlex.join(command)).stdout.decode(errors="replace")
    def installed_hash(package):
        path = shell("pm", "path", package).strip().removeprefix("package:")
        assert path.startswith("/data/app/") and "\n" not in path
        return shell("sha256sum", path).split()[0]
    try:
        signature, text = public_signature(args.test_apk, args.sdk, args.java_home, CERT)
        record["test_signature"] = signature
        (out / "test-signature.txt").write_bytes(text)
        manifest = subprocess.check_output([str(args.sdk / "build-tools/36.1.0/aapt.exe"), "dump", "xmltree",
                                            str(args.test_apk), "AndroidManifest.xml"], text=True)
        (out / "test-manifest.txt").write_text(manifest)
        assert 'package="' + TARGET + '.test"' in manifest and RUNNER in manifest
        assert 'android:targetPackage' in manifest and '="' + TARGET + '"' in manifest
        classes = []
        with zipfile.ZipFile(args.test_apk) as archive:
            for name in archive.namelist():
                if re.fullmatch(r"classes\d*\.dex", name):
                    classes += dex_classes(archive.read(name))
        assert [n for n in classes if n.startswith("Ldev/linewise/media/")] == ["L" + RUNNER.replace(".", "/") + ";"]
        assert not any(n.startswith("Ldev/linewise/linewise_app/") and n != "Ldev/linewise/linewise_app/test/R;" for n in classes)
        record["test_defined_classes"] = classes
        assert installed_hash(TARGET) == args.target_apk_sha
        services = shell("dumpsys", "activity", "services", TARGET)
        (out / "services-before.txt").write_text(services)
        assert "NativeMediaService" not in services
        record["PID_before"] = adb("shell", "pidof", TARGET, check=False).stdout.decode().strip()
        result = adb("install", "-r", str(args.test_apk))
        (out / "test-install.txt").write_bytes(result.stdout + result.stderr)
        record["test_installed"] = True
        assert installed_hash(TARGET + ".test") == args.expected_test_sha
        arguments = ["shell", "am", "instrument", "-w", "-r", "-e", "target_apk_sha256", args.target_apk_sha,
                     "-e", "expected_old_state", args.expected_old_state]
        if args.new_request_id is not None:
            arguments += ["-e", "new_request_id", args.new_request_id]
        result = adb(*arguments, TARGET + ".test/" + RUNNER, check=False)
        (out / "instrumentation.txt").write_bytes(result.stdout + result.stderr)
        match = re.search(r"PROJECTION_RECEIPT_READ_ONLY (\{[^\n]+\})", (result.stdout + result.stderr).decode())
        assert match, "Standard mechanism refused; do not bypass platform protection"
        receipt = json.loads(match.group(1))
        (out / "read-only-receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
        assert receipt["read_only_diagnostic_passed"]
        old = receipt["old_task"]
        assert old["request_id"] == OLD and old["job"]["state"] == args.expected_old_state
        assert old["published_raw"] == original["published_raw"]
        assert all(old["plan"][k] == v for k, v in original["plan"].items())
        assert old["job"]["generation"] == original["job"]["generation"]
        if args.new_request_id is not None:
            new = receipt["new_task"]
            assert new["request_id"] == args.new_request_id and new["raw_count"] == 1 and new["accepted_count"] == 0
            assert new["chunks"][0]["failed_projection_statistics"]["nonempty_zero_width_segments"] > 0
            binding = new["input_binding"]
            assert binding["model_file_sha256"] == "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898"
            assert binding["payload_sha256"] == "040efdd1579cea1bc72034e84e775b6dfed88c5823f276ac993f908f14d5ed01"
            assert binding["total_frames"] == 480000 and binding["model_and_pcm_content_unchanged"]
        assert installed_hash(TARGET) == args.target_apk_sha and installed_hash(TARGET + ".test") == args.expected_test_sha
        record.update(passed=True, target_and_test_APK_hashes_unchanged=True,
                      old94_raw_and_cursor_unchanged=True, standard_test_may_restart_target_process=True,
                      instrumentation_PID=receipt["instrumentation_pid"])
        print("PROJECTION_STANDARD_READ_ONLY_PASSED " + str(out / "summary.json"), flush=True)
    finally:
        (out / "summary.json").write_text(json.dumps(record, indent=2) + "\n")


if __name__ == "__main__":
    main()
