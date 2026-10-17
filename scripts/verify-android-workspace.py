"""Run an explicitly built native_validation.dart APK; preserve device evidence.

Build with LINEWISE_SMOKE_MEDIA=/data/user/0/<package>/files/workspace-video-clock.mp4.
The tool APK uses a local grouping fixture. This is not a live-provider test.
"""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import time
import uuid


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adb", required=True)
    parser.add_argument("--device", default="emulator-5554")
    parser.add_argument("--apk", required=True, type=Path)
    parser.add_argument("--package", default="dev.linewise.linewise_app")
    parser.add_argument("--timeout", type=int, default=240)
    args = parser.parse_args()
    if not re.fullmatch(r"[a-zA-Z0-9_.]+", args.package):
        raise ValueError("Invalid package")
    repo = Path(__file__).resolve().parents[1]
    fixture = repo / "apps/linewise_app/tool/fixtures/video-clock.mp4"
    h264_fixture = fixture.with_name("video-clock-h264.mp4")
    if not args.apk.is_file() or not fixture.is_file() or not h264_fixture.is_file():
        raise ValueError("Existing tool APK and colorful video fixture required")
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    output = repo / "target/android-workspace-proof" / run_id
    output.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(args.apk, output / "tool.apk")
    base = [args.adb, "-s", args.device]

    def adb(*arguments, check=True, timeout=60):
        return subprocess.run(
            [*base, *arguments], check=check, capture_output=True, timeout=timeout
        ).stdout

    def digest(path):
        with path.open("rb") as source:
            return hashlib.file_digest(source, "sha256").hexdigest()

    def proofs():
        result = adb(
            "shell", "run-as", args.package, "find", "files", "-maxdepth", "2",
            "-name", "native_validation.json", check=False,
        ).decode("utf-8", "replace")
        return {
            line.strip() for line in result.splitlines()
            if re.fullmatch(r"files/native-proof-\d+/native_validation\.json", line.strip())
        }

    def capture_requests():
        result = adb(
            "shell", "run-as", args.package, "find", "files", "-maxdepth", "2",
            "-name", "capture-request*.json", check=False,
        ).decode("utf-8", "replace")
        return {
            line.strip() for line in result.splitlines()
            if re.fullmatch(r"files/native-proof-\d+/capture-request(?:-h264)?\.json", line.strip())
        }

    evidence = {
        "run_id": run_id,
        "scope": "full_android_workspace_local_grouping_fixture",
        "device": args.device,
        "apk_path": str(args.apk.resolve()),
        "apk_sha256": digest(args.apk),
        "apk_bytes": args.apk.stat().st_size,
        "fixture_sha256": digest(fixture),
        "h264_comparison_fixture_sha256": digest(h264_fixture),
        "status": "running",
    }
    try:
        adb("shell", "am", "force-stop", args.package)
        install = adb("install", "-r", str(args.apk.resolve()), timeout=180)
        (output / "install.txt").write_bytes(install)
        if "Success" not in install.decode("utf-8", "replace"):
            raise RuntimeError("APK installation did not succeed")
        installed_paths = adb("shell", "pm", "path", args.package).decode().splitlines()
        installed_hashes = {
            item.removeprefix("package:"): adb(
                "shell", "sha256sum", item.removeprefix("package:")
            ).split()[0].decode()
            for item in installed_paths if item.startswith("package:")
        }
        evidence["installed_apk_sha256"] = installed_hashes
        if evidence["apk_sha256"] not in installed_hashes.values():
            raise RuntimeError("Installed APK differs from the explicit artifact")
        evidence["android_abi"] = adb("shell", "getprop", "ro.product.cpu.abi").decode().strip()
        evidence["android_sdk"] = adb("shell", "getprop", "ro.build.version.sdk").decode().strip()
        evidence["android_graphics_environment"] = {
            name: adb("shell", "getprop", name).decode().strip()
            for name in ("ro.hardware", "ro.product.model", "ro.build.fingerprint")
        }
        evidence["page_size"] = int(adb("shell", "getconf", "PAGESIZE"))
        before = proofs()
        handled_captures = capture_requests()
        adb("shell", "run-as", args.package, "mkdir", "-p", "files")
        staging = "/data/local/tmp/linewise-workspace-" + uuid.uuid4().hex
        remote_fixture = "files/workspace-video-clock.mp4"
        adb("push", str(fixture), staging)
        try:
            adb("shell", "run-as", args.package, "cp", staging, remote_fixture)
        finally:
            adb("shell", "rm", "-f", staging)
        transferred = adb("shell", "run-as", args.package, "sha256sum", remote_fixture)
        if transferred.split()[0].decode() != evidence["fixture_sha256"]:
            raise RuntimeError("Fixture binary transfer checksum mismatch")
        staging = "/data/local/tmp/linewise-workspace-" + uuid.uuid4().hex
        remote_h264 = "files/workspace-video-clock-h264.mp4"
        adb("push", str(h264_fixture), staging)
        try:
            adb("shell", "run-as", args.package, "cp", staging, remote_h264)
        finally:
            adb("shell", "rm", "-f", staging)
        transferred = adb("shell", "run-as", args.package, "sha256sum", remote_h264)
        if transferred.split()[0].decode() != evidence["h264_comparison_fixture_sha256"]:
            raise RuntimeError("H.264 fixture transfer checksum mismatch")
        # APK replacement keeps private data; each tool run creates a fresh root.
        adb("logcat", "-c")
        start = adb("shell", "am", "start", "-W", "-n", args.package + "/.MainActivity")
        (output / "activity.txt").write_bytes(start)
        deadline = time.monotonic() + args.timeout
        remote_proof = None
        report = None
        while time.monotonic() < deadline:
            for capture_request in capture_requests() - handled_captures:
                capture = json.loads(adb("exec-out", "run-as", args.package, "cat", capture_request))
                if capture not in ({"name": "study-video"}, {"name": "study-video-h264"}):
                    raise RuntimeError("Unexpected native screen capture request")
                capture_name = capture["name"]
                screenshot = adb("exec-out", "screencap", "-p")
                if not screenshot.startswith(b"\x89PNG\r\n\x1a\n"):
                    raise RuntimeError("Android display capture did not return PNG")
                filename = capture_name + "-device.png"
                (output / filename).write_bytes(screenshot)
                capture_root = capture_request.rsplit("/", 1)[0]
                adb("shell", "run-as", args.package, "touch", capture_root + "/capture-" + capture_name + ".done")
                handled_captures.add(capture_request)
                evidence.setdefault("native_screens_captured", []).append(filename)
            candidates = proofs() - before
            if len(candidates) > 1:
                raise RuntimeError("Multiple new proof roots; refusing ambiguous result")
            if candidates:
                remote_proof = candidates.pop()
                raw = adb("exec-out", "run-as", args.package, "cat", remote_proof)
                try:
                    report = json.loads(raw)
                except json.JSONDecodeError:
                    time.sleep(1)
                    continue
                (output / "native_validation.json").write_bytes(raw)
                break
            time.sleep(1)
        if report is None:
            raise TimeoutError("No completed Android workspace report before timeout")
        if report.get("platform") != "android" or report.get("grouping_fixture") is not True:
            raise RuntimeError("Unexpected tool report scope")
        remote_root = remote_proof.rsplit("/", 1)[0]
        evidence["remote_root"] = remote_root
        # Keep the complete SQLite/outbox/source proof even when a later check fails.
        archive = adb("exec-out", "run-as", args.package, "tar", "-c", "-C", remote_root, ".")
        (output / "workspace-private.tar").write_bytes(archive)
        for name in (
            "native-video-frame.png", "import.png", "progress.png", "review.png",
            "study.png", "recall.png", "settings.png", "reading.png", "review-diff.png",
        ):
            content = adb("exec-out", "run-as", args.package, "cat", remote_root + "/" + name, check=False)
            if content.startswith(b"\x89PNG\r\n\x1a\n"):
                (output / name).write_bytes(content)
        evidence["completed_at"] = report.get("completed_at")
        evidence["errors"] = report.get("errors")
        evidence["status"] = "passed" if report.get("errors") == [] and report.get("completed_at") else "failed"
    except Exception as error:
        evidence["status"] = "failed"
        evidence["runner_error"] = str(error)
    finally:
        try:
            (output / "logcat.txt").write_bytes(adb("logcat", "-d", check=False))
        except Exception as error:
            evidence["logcat_error"] = str(error)
        (output / "verification.json").write_text(json.dumps(evidence, indent=2), encoding="utf-8")
        print(json.dumps({"output": str(output), **evidence}, indent=2))
    if evidence["status"] != "passed":
        raise SystemExit(1)


if __name__ == "__main__":
    main()
