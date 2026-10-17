"""Install only a signed test APK, then read the fixed failed Task7 via Android Instrumentation."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shlex
import struct
import subprocess
import zipfile
from release_support import public_signature

TARGET = "dev.linewise.linewise_app"
RUNNER = "dev.linewise.media.ReleaseReceiptInstrumentation"
TARGET_SHA = "2c4af3b2a1e6f9bcb72e5d9c687ba3b1073ee2e15f66bdb715acbc8664912cc1"
CERT = "90672631504565476d74bae8f51b0a2d791a8aedefa7b71c80c8e0653dfe212c"
DEVICE = "d2285f8877ed7c2fb273753d278ca30e88bc6343936b9d93c35c576b8386f65f"


def dex_classes(data):
    assert data[:4] == b"dex\n"
    strings, string_off, types, type_off = struct.unpack_from("<IIII", data, 56)
    count, offset = struct.unpack_from("<II", data, 96)
    def text(index):
        assert index < strings
        pos = struct.unpack_from("<I", data, string_off + 4 * index)[0]
        while data[pos] & 128:
            pos += 1
        pos += 1
        return data[pos:data.index(0, pos)].decode("utf8")
    result = []
    for index in range(count):
        kind = struct.unpack_from("<I", data, offset + 32 * index)[0]
        assert kind < types
        result.append(text(struct.unpack_from("<I", data, type_off + 4 * kind)[0]))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test-apk", type=Path, required=True)
    parser.add_argument("--expected-test-sha", required=True)
    parser.add_argument("--serial", required=True)
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--java-home", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    assert hashlib.sha256(args.serial.encode()).hexdigest() == DEVICE
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    proof = {"serial_sha256": DEVICE, "target_apk_expected_sha256": TARGET_SHA,
             "test_apk_sha256": hashlib.sha256(args.test_apk.read_bytes()).hexdigest(),
             "target_reinstalled": False, "test_apk_installed": False,
             "model_or_resume_called": False}
    def adb(*command, check=True):
        result = subprocess.run([str(args.sdk / "platform-tools/adb.exe"), "-s", args.serial, *command],
                                capture_output=True, timeout=240)
        if check and result.returncode:
            raise RuntimeError("Standard device command failed; preserve scoped output")
        return result
    def shell(*command):
        return adb("shell", shlex.join(command)).stdout.decode(errors="replace")
    def installed_hash():
        path = shell("pm", "path", TARGET).strip().removeprefix("package:")
        return shell("sha256sum", path).split()[0]
    try:
        assert proof["test_apk_sha256"] == args.expected_test_sha
        signature, signing_text = public_signature(args.test_apk, args.sdk, args.java_home, CERT)
        proof["test_signature"] = signature
        (out / "test-public-signature.txt").write_bytes(signing_text)
        badge = subprocess.check_output([str(args.sdk / "build-tools/36.1.0/aapt.exe"), "dump", "badging", str(args.test_apk)], text=True)
        test_id = re.search(r"package: name='([^']+)'", badge).group(1)
        assert test_id == TARGET + ".test"
        manifest = subprocess.check_output([str(args.sdk / "build-tools/36.1.0/aapt.exe"), "dump", "xmltree", str(args.test_apk), "AndroidManifest.xml"], text=True)
        (out / "test-manifest.xmltree.txt").write_text(manifest)
        assert 'android:targetPackage' in manifest and '="' + TARGET + '"' in manifest and RUNNER in manifest
        classes = []
        with zipfile.ZipFile(args.test_apk) as apk:
            for name in apk.namelist():
                if re.fullmatch(r"classes\d*\.dex", name):
                    classes += dex_classes(apk.read(name))
        own = [name for name in classes if name.startswith("Ldev/linewise/media/")]
        assert own == ["L" + RUNNER.replace(".", "/") + ";"]
        assert not any(name.startswith("Ldev/linewise/linewise_app/")
                       and name != "Ldev/linewise/linewise_app/test/R;" for name in classes)
        proof["test_defined_classes"] = classes
        proof["test_defined_media_classes"] = own
        assert installed_hash() == TARGET_SHA
        before_service = shell("dumpsys", "activity", "services", TARGET)
        (out / "before-instrument-services.txt").write_text(before_service)
        assert "NativeMediaService" not in before_service
        previous_pid = adb("shell", "pidof", TARGET, check=False)
        assert previous_pid.returncode in (0, 1)
        proof["PID_before"] = previous_pid.stdout.decode().strip()
        print("STANDARD_RELEASE_TEST_PREFLIGHT_PASSED", flush=True)
        result = adb("install", "-r", str(args.test_apk))
        (out / "test-install.txt").write_bytes(result.stdout + result.stderr)
        proof["test_apk_installed"] = True
        result = adb("shell", "am", "instrument", "-w", "-r", test_id + "/" + RUNNER, check=False)
        (out / "instrumentation.txt").write_bytes(result.stdout + result.stderr)
        text = (result.stdout + result.stderr).decode(errors="replace")
        match = re.search(r"RELEASE_RECEIPT_READ_ONLY (\{[^\n]+\})", text)
        proof["standard_instrumentation_return_code"] = result.returncode
        proof["target_apk_after_sha256"] = installed_hash()
        assert proof["target_apk_after_sha256"] == TARGET_SHA
        if match:
            receipt = json.loads(match.group(1))
            proof["receipt"] = receipt
            (out / "read-only-receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
            assert receipt["read_only_diagnostic_passed"]
        else:
            proof["standard_instrumentation_no_receipt"] = True
            raise RuntimeError("Standard instrumentation denied or failed; do not bypass platform protection")
        print("STANDARD_RELEASE_READ_ONLY_RECEIPT_PASSED", flush=True)
    finally:
        (out / "summary.json").write_text(json.dumps(proof, indent=2) + "\n")


if __name__ == "__main__":
    main()
