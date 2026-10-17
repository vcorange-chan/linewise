"""Opt-in real SAF driver. Every tap comes from the device's current UI tree.

Build/install remains owned by the coordinated Android package batch. This
driver only launches that installed target and selects a hash-checked test copy.
"""
from __future__ import annotations

import argparse
import hashlib
import io
import json
from pathlib import Path, PurePosixPath
import re
import shlex
import subprocess
import tarfile
import time
import urllib.parse
import xml.etree.ElementTree as ET

PACKAGE = "dev.linewise.linewise_app"
PICKERS = {"com.android.documentsui", "com.google.android.documentsui", "com.sec.android.app.myfiles"}


def midpoint(node: ET.Element) -> tuple[int, int]:
    match = re.fullmatch(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]", node.get("bounds", ""))
    if not match:
        raise ValueError("Target UI node has no measurable bounds")
    left, top, right, bottom = map(int, match.groups())
    if not (0 <= left < right <= 10000 and 0 <= top < bottom <= 10000):
        raise ValueError("Invalid target bounds")
    return (left + right) // 2, (top + bottom) // 2


def unique(nodes: list[ET.Element]) -> ET.Element | None:
    by_bounds = {node.get("bounds"): node for node in nodes}
    if len(by_bounds) > 1:
        raise ValueError("Ambiguous UI target; refusing to guess a tap")
    return next(iter(by_bounds.values()), None)


def file_target(nodes: list[ET.Element], filename: str) -> ET.Element | None:
    return unique([node for node in nodes
        if node.get("text") in {filename, filename[:-4]}
        and not node.get("class", "").endswith("EditText")
        and "search_src_text" not in node.get("resource-id", "")])


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--adb", default="C:/Users/1/AppData/Local/Android/Sdk/platform-tools/adb.exe")
    parser.add_argument("--serial", required=True)
    parser.add_argument("--expected-device-sha", default="d2285f8877ed7c2fb273753d278ca30e88bc6343936b9d93c35c576b8386f65f")
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--expected-sha", required=True)
    parser.add_argument("--model-sha", default="422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898")
    parser.add_argument("--run-id", required=True)
    parser.add_argument("--source-kind", choices=["synthetic_tts", "natural_course_excerpt"], default="synthetic_tts")
    parser.add_argument("--native-ranges", action="store_true",
                        help="Opt into native range/loop and lost-Ended-reply checks")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if hashlib.sha256(args.serial.encode()).hexdigest() != args.expected_device_sha:
        parser.error("Explicit serial does not match the intended physical-device identity")
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", args.run_id):
        parser.error("Invalid run ID")
    if args.output.exists():
        parser.error("Existing proof must be preserved; use a fresh output path")
    source_sha = hashlib.sha256(args.source.read_bytes()).hexdigest()
    if source_sha != args.expected_sha:
        parser.error("Host source hash mismatch")
    args.output.mkdir(parents=True)
    report = {
        "device_alias": "physical-arm64-01",
        "device_serial_sha256": hashlib.sha256(args.serial.encode()).hexdigest(),
        "run_id": args.run_id, "source_kind": args.source_kind,
        "native_ranges": args.native_ranges,
        "source_sha256": source_sha, "source_bytes": args.source.stat().st_size,
        "actions": [], "errors": [],
    }
    report_path = args.output / "host.json"

    def save() -> None:
        report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")

    def adb(*parts: str, check: bool = True, timeout: int = 20) -> bytes:
        result = subprocess.run([args.adb, "-s", args.serial, *parts], capture_output=True, timeout=timeout)
        if check and result.returncode:
            detail = result.stderr.decode("utf-8", errors="replace").replace(args.serial, "physical-arm64-01")
            raise RuntimeError(f"ADB operation failed: {detail[:400]}")
        return result.stdout

    def shell(*parts: str, check: bool = True) -> bytes:
        return adb("shell", shlex.join(parts), check=check)

    def private(relative: str, check: bool = True) -> bytes:
        return adb("exec-out", shlex.join(["run-as", PACKAGE, "cat", relative]), check=check)

    relative = f"files/android-short-proofs/{args.run_id}"
    counter = 0

    def hierarchy() -> ET.Element:
        nonlocal counter
        remote = f"/sdcard/omp-ui-{args.run_id}.xml"
        shell("uiautomator", "dump", remote)
        raw = adb("exec-out", shlex.join(["cat", remote]))
        (args.output / f"ui-{counter:03d}.xml").write_bytes(raw)
        counter += 1
        return ET.fromstring(raw)

    def tap(node: ET.Element, reason: str) -> None:
        point = midpoint(node)
        report["actions"].append({"reason": reason, "text": node.get("text"),
            "description": node.get("content-desc"), "resource_id": node.get("resource-id"),
            "bounds": node.get("bounds"), "tap": point, "ui_snapshot_index": counter - 1})
        save()
        shell("input", "tap", str(point[0]), str(point[1]))

    def select_file(filename: str) -> None:
        searched = False
        roots_opened = False
        downloads_opened = False
        deadline = time.monotonic() + 50
        while time.monotonic() < deadline:
            tree = hierarchy()
            nodes = list(tree.iter("node"))
            packages = {node.get("package") for node in nodes}
            if not packages.intersection(PICKERS):
                report["last_ui_packages"] = sorted(p for p in packages if p)
                save()
                time.sleep(0.5)
                continue
            target = file_target(nodes, filename)
            if target is not None:
                (args.output / "saf-before-selection.png").write_bytes(adb("exec-out", "screencap -p"))
                tap(target, "exact test-copy name observed in SAF")
                time.sleep(0.8)
                # Some document providers require a separate Open/Done action.
                next_tree = hierarchy()
                next_nodes = list(next_tree.iter("node"))
                if {n.get("package") for n in next_nodes}.intersection(PICKERS):
                    confirmation = unique([n for n in next_nodes if n.get("text") in {"打开", "完成", "Open", "OPEN", "Done", "DONE"}
                        and n.get("enabled") == "true" and n.get("clickable") == "true"])
                    if confirmation is not None:
                        tap(confirmation, "observed SAF single-file confirmation")
                return
            if not searched:
                search = unique([n for n in nodes if n.get("content-desc") in {"搜索", "Search", "Search this phone"}
                    or n.get("resource-id", "").endswith(("/menu_search", "/action_search"))])
                if search is not None:
                    tap(search, "observed document-provider search control")
                    shell("input", "text", filename)
                    shell("input", "keyevent", "66")
                    searched = True
                    time.sleep(0.5)
                    continue
            if not roots_opened:
                roots = unique([n for n in nodes if n.get("content-desc") in {"显示根目录", "Show roots", "显示导航栏", "Open navigation drawer"}])
                if roots is not None:
                    tap(roots, "observed storage-navigation control")
                    roots_opened = True
                    continue
            if not downloads_opened:
                downloads = unique([n for n in nodes if n.get("text") in {"下载", "Downloads", "Download"}])
                if downloads is not None:
                    tap(downloads, "observed Downloads root")
                    downloads_opened = True
                    continue
            time.sleep(0.5)
        raise RuntimeError("Test copy not located in observed SAF UI; no coordinate guesses were used")

    try:
        report["device_model"] = shell("getprop", "ro.product.model").decode().strip()
        report["android_api"] = shell("getprop", "ro.build.version.sdk").decode().strip()
        report["primary_abi"] = shell("getprop", "ro.product.cpu.abi").decode().strip()
        if shell("getprop", "ro.kernel.qemu").decode().strip() == "1" or report["primary_abi"] != "arm64-v8a":
            raise RuntimeError("Target is not the intended physical ARM64 device")
        if shell("run-as", PACKAGE, "ls", "-d", relative, check=False).strip():
            raise RuntimeError("App-private proof directory already exists; use a fresh run ID")
        report["model_private_sha256"] = shell("run-as", PACKAGE, "sha256sum", "files/media-proof/ggml-model.bin").decode().split()[0]
        if report["model_private_sha256"] != args.model_sha:
            raise RuntimeError("Existing app-private model does not match the expected identity")
        filename = f"OMP-short-{args.run_id}.wav"
        remote = f"/sdcard/Download/{filename}"
        existing = shell("sha256sum", remote, check=False).decode().split()
        if existing and re.fullmatch(r"[0-9a-f]{64}", existing[0]):
            if existing[0] != source_sha:
                raise RuntimeError("A different shared file already occupies the test-copy name")
        else:
            adb("push", str(args.source), remote)
        actual = shell("sha256sum", remote).decode().split()[0]
        if actual != source_sha:
            raise RuntimeError("SAF test-copy hash mismatch")
        report["saf_shared_copy"] = remote
        shell("am", "broadcast", "-a", "android.intent.action.MEDIA_SCANNER_SCAN_FILE", "-d", f"file://{remote}")
        shell("am", "force-stop", PACKAGE)
        route_parameters = {"run_id": args.run_id, "filename": filename, "source_kind": args.source_kind}
        if args.native_ranges:
            route_parameters["native_ranges"] = "true"
        route = "/short-flow?" + urllib.parse.urlencode(route_parameters)
        report["launch_route"] = route
        report["launch_output"] = shell("am", "start", "-W", "-n", f"{PACKAGE}/.MainActivity", "--es", "route", route).decode(errors="replace")
        save()
        selected = False
        deadline = time.monotonic() + 660
        last = None
        while time.monotonic() < deadline:
            raw = private(f"{relative}/android_short_flow.json", check=False)
            try:
                value = json.loads(raw)
            except (ValueError, UnicodeDecodeError):
                value = None
            if value:
                phase = value.get("phase")
                if phase != last:
                    print(f"Android diagnostic phase: {phase}", flush=True)
                    last = phase
                if value.get("terminal"):
                    (args.output / "android_short_flow.json").write_bytes(raw)
                    report["flow_terminal"] = True
                    report["flow_errors"] = value["errors"]
                    break
            if not selected:
                request = private(f"{relative}/host-request.json", check=False)
                if request:
                    action = json.loads(request)
                    if action != {"action": "select_saf_media", "filename": filename, "run_id": args.run_id}:
                        raise RuntimeError("Unexpected host-action request")
                    select_file(filename)
                    selected = True
                    report["saf_target_selected_from_live_xml"] = True
                    save()
            time.sleep(0.5)
        else:
            raise RuntimeError("Diagnostic did not reach a terminal report")
        archive = adb("exec-out", shlex.join(["run-as", PACKAGE, "tar", "-C", relative, "-cf", "-", "."]))
        (args.output / "private-proof.tar").write_bytes(archive)
        report["private_archive_sha256"] = hashlib.sha256(archive).hexdigest()
        destination = (args.output / "contents").resolve()
        with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
            for member in tar.getmembers():
                name = PurePosixPath(member.name)
                if not member.isfile():
                    continue
                if name.is_absolute() or ".." in name.parts:
                    raise RuntimeError("Unexpected archive path")
                target = destination.joinpath(*name.parts).resolve()
                if not target.is_relative_to(destination):
                    raise RuntimeError("Archive path escapes proof directory")
                target.parent.mkdir(parents=True, exist_ok=True)
                with tar.extractfile(member) as stream:
                    target.write_bytes(stream.read())
        exit_deadline = time.monotonic() + 3
        while True:
            report["remaining_app_pid"] = shell("pidof", PACKAGE, check=False).decode().strip() or None
            if report["remaining_app_pid"] is None or time.monotonic() >= exit_deadline:
                break
            time.sleep(0.1)
        report["runtime_released"] = report["remaining_app_pid"] is None
        if not report["runtime_released"]:
            raise RuntimeError("Diagnostic report is terminal but the app process remains alive")
    except Exception as error:
        report["errors"].append(str(error).replace(args.serial, "physical-arm64-01"))
    finally:
        save()
    print(json.dumps({"flow_terminal": report.get("flow_terminal"), "errors": report["errors"], "flow_errors": report.get("flow_errors")}, ensure_ascii=False), flush=True)
    return 0 if report.get("flow_terminal") and not report["errors"] and not report.get("flow_errors") else 1


if __name__ == "__main__":
    raise SystemExit(main())
