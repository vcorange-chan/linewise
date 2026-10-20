"""Observe one already installed independent Profile diagnostic; never build/install.

Same existing milestone ACK format as android_media_memory, with cloud-only
phases. It samples the diagnostic package only. No models or vendor endpoints.
"""
from __future__ import annotations

import argparse
from contextlib import closing
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import secrets
import shlex
import sqlite3
import subprocess
import time
import urllib.parse
import wave

from android_media_memory_host import Device as MediaDevice, parse_memory, process_identity, service_state

PACKAGE = "dev.linewise.linewise_app.cloudmemory"
ACTIVITY = "dev.linewise.linewise_app.MainActivity"
ENTRY = "tool/android_cloud_memory.dart"
SOURCE_BYTES = 460800044
SOURCE_FRAMES = 230400000
PHASES = ("baseline", "upload_playing", "waiting_playing", "cancelling",
          "idle_0", "idle_10", "idle_30", "session_closed")
HEX = re.compile(r"[0-9a-f]{64}")
TOKEN = re.compile(r"[0-9a-f]{32}")


def sha(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class Device(MediaDevice):
    """The inherited runner is reused; private reads/writes target only this ID."""
    def private(self, path: str, check: bool = True) -> bytes:
        if check:
            return self.call("exec-out", shlex.join(["run-as", PACKAGE, "cat", path]))
        # shell reports the existence check's exit status; exec-out is needed
        # for actual bytes (Windows adb shell can translate LF even with -T).
        # Missing-file diagnostics must never be mistaken for JSON/SQLite.
        quoted = shlex.quote(path)
        command = (f"if [ -f {quoted} ]; then exit 0; "
                   f"elif [ ! -e {quoted} ]; then exit 44; else exit 45; fi")
        self.call("shell", "-T", shlex.join(["run-as", PACKAGE, "sh", "-c", command]), check=False)
        code = self.last_result["returncode"]
        if code == 44:
            return b""  # Expected not-yet-created milestone/report or absent WAL.
        if code:
            raise RuntimeError(f"Private file read failed ({code}): {self.last_result['stderr'][:400]}")
        return self.call("exec-out", shlex.join(["run-as", PACKAGE, "cat", path]))

    def publish(self, path: str, data: bytes) -> None:
        command = "set -C; cat > " + shlex.quote(path)
        self.call("shell", "-T", shlex.join(["run-as", PACKAGE, "sh", "-c", command]), data=data)


class Captures:
    """Cloud fixture's consecutive one-use receipts, in the existing ACK format."""
    def __init__(self, run_id: str, nonce: str, identities: dict):
        if not TOKEN.fullmatch(nonce) or set(identities) != {"entry_sha256", "source_sha256", "video_sha256"}:
            raise ValueError("Invalid cloud capture binding")
        if not all(isinstance(v, str) and HEX.fullmatch(v) for v in identities.values()):
            raise ValueError("Invalid cloud input digest")
        self.run_id, self.nonce, self.identities = run_id, nonce, identities
        self.seen: dict[int, str] = {}
        self.nonces: set[str] = set()

    def check(self, raw: bytes) -> tuple[dict, bool]:
        request = json.loads(raw)
        if (request.get("schema_version"), request.get("run_id"), request.get("run_nonce"), request.get("identities")) != (
                1, self.run_id, self.nonce, self.identities):
            raise ValueError("Stale cloud capture binding")
        seq = request.get("seq")
        if type(seq) is not int or not 1 <= seq <= len(PHASES):
            raise ValueError("Invalid capture sequence")
        if request.get("phase") != PHASES[seq - 1] or not isinstance(request.get("facts"), dict):
            raise ValueError("Unexpected cloud phase")
        if not isinstance(request.get("nonce"), str) or not TOKEN.fullmatch(request["nonce"]):
            raise ValueError("Invalid one-use capture nonce")
        if seq in self.seen:
            if self.seen[seq] != digest(raw):
                raise ValueError("Previously captured request changed")
            return request, False
        if seq != len(self.seen) + 1 or request["nonce"] in self.nonces:
            raise ValueError("Out-of-order/reused capture")
        return request, True

    def acknowledge(self, request: dict, raw: bytes, unavailable: str | None = None) -> dict:
        seq = request["seq"]
        self.seen[seq] = digest(raw)
        self.nonces.add(request["nonce"])
        return {"schema_version": 1, "run_id": self.run_id, "run_nonce": self.nonce,
                "seq": seq, "nonce": request["nonce"], "phase": request["phase"],
                "identities": self.identities, "request_sha256": digest(raw),
                "host_observation_id": f"{seq:03d}-{request['phase']}",
                "status": "unavailable" if unavailable else "captured",
                **({"reason": unavailable} if unavailable else {})}


def capture(device: Device, output: Path, request: dict) -> dict:
    output.mkdir()
    pid = device.shell("pidof", PACKAGE, check=False).decode().strip() or None
    before = process_identity(device, pid)
    files = {}
    for filename, command in {
        "meminfo.txt": ("dumpsys", "meminfo", PACKAGE),
        "services.txt": ("dumpsys", "activity", "services", PACKAGE),
        "exit-info.txt": ("dumpsys", "activity", "exit-info", PACKAGE),
    }.items():
        data = device.shell(*command, check=filename == "meminfo.txt")
        (output / filename).write_bytes(data)
        files[filename] = {"sha256": digest(data), "bytes": len(data),
                           "command_result": dict(device.last_result)}
    if request["phase"] in {"baseline", "waiting_playing"}:
        image = device.call("exec-out", "screencap -p")
        (output / "screen.png").write_bytes(image)
        files["screen.png"] = {"bytes": len(image), "sha256": digest(image)}
    after_pid = device.shell("pidof", PACKAGE, check=False).decode().strip() or None
    after = process_identity(device, after_pid)
    memory = parse_memory((output / "meminfo.txt").read_text(errors="replace"))
    present = service_state((output / "services.txt").read_text(errors="replace"))
    reasons = []
    if before != after or before.get("start_token") is None or not before.get("pid"):
        reasons.append("Diagnostic PID/start token unavailable or changed")
    if any(type(memory.get(k)) is not int for k in ["total_pss", "total_rss"]):
        reasons.append("PSS/RSS observation unavailable")
    if request["phase"] in {"idle_0", "idle_10", "idle_30", "session_closed"} and present is not False:
        reasons.append("Automatic native-service absence not confirmed before diagnostic cleanup")
    report = {"phase": request["phase"], "process_before": before, "process_after": after,
              "memory": memory, "native_service_present": present, "files": files,
              "unavailable": reasons, "captured_utc": datetime.now(timezone.utc).isoformat()}
    (output / "observation.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    return report


def verify_phase_facts(request: dict) -> None:
    phase, facts = request["phase"], request["facts"]
    if phase in {"upload_playing", "waiting_playing"}:
        job, play, transport = facts["job"], facts["playback"], facts["transport"]
        if (job.get("state"), job.get("stage")) != ("active", "asr"):
            raise ValueError("Cloud request was not Active/ASR during playback")
        if not (play.get("actual_buttons") is True and play.get("shared_playing") is True
                and float(play["native_volume"]) == 0
                and type(play["native_clock_before_ms"]) is int
                and type(play["native_clock_after_ms"]) is int
                and play["native_clock_after_ms"] > play["native_clock_before_ms"]):
            raise ValueError("Muted real playback/state overlap was not demonstrated")
        if play.get("native_video_track") in {None, "no"}:
            raise ValueError("Real native video track missing")
        if transport.get("asr_requests") != 1 or transport.get("response_released") is not False:
            raise ValueError("Unexpected transport count or early response release")
        if phase == "upload_playing" and transport.get("upload_complete") is not False:
            raise ValueError("Upload was already complete")
        if phase == "waiting_playing" and transport.get("upload_complete") is not True:
            raise ValueError("Full upload was not consumed")
    if phase == "cancelling":
        if not (facts["job"].get("state") == "cancelling"
                and facts["follower"].get("state") == "queued"
                and facts.get("actual_progress_stop") is True
                and facts["transport"].get("follower_requests") == 0
                and facts["transport"].get("response_released") is False):
            raise ValueError("Active slot was not retained until transport returned")
    if phase == "session_closed" and facts.get("worker_exit_authority") != "successful Rust closeSession receipt":
        raise ValueError("Worker exit cannot be inferred from cancellation/host ACK")


def memory_summary(observations: list[dict]) -> dict:
    indexed = {row["phase"]: row for row in observations}
    summary = {"unit": "Android dumpsys kB", "gates": "No 400 MB or return-to-baseline requirement",
               "scope": "Profile milestone samples, not a process high-water measurement"}
    for field in ["total_pss", "total_rss"]:
        get = lambda phase: indexed.get(phase, {}).get("memory", {}).get(field)
        active = [v for v in [get("upload_playing"), get("waiting_playing"), get("cancelling")] if type(v) is int]
        baseline, idle = get("baseline"), get("idle_30")
        peak = max(active) if active else None
        summary[field] = {"baseline": baseline, "largest_observed_active": peak, "idle_30": idle,
                          "idle_30_minus_baseline": idle - baseline if type(idle) is int and type(baseline) is int else None,
                          "observed_drop_from_active": peak - idle if peak is not None and type(idle) is int else None}
    return summary


def verify_closed_db(path: Path, report: dict, remote_root: str) -> dict:
    files = [p for p in [path, Path(str(path) + "-wal")] if p.is_file()]
    before = {p.name: sha(p) for p in files}
    with closing(sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)) as db:
        db.execute("PRAGMA query_only=ON")
        if db.execute("PRAGMA quick_check").fetchall() != [("ok",)]:
            raise ValueError("Closed private SQLite snapshot invalid")
        expected = {report["cloud_request_id"]: ("audio_source", "cancelled", "native_audio_source"),
                    report["follower_request_id"]: ("text_file", "completed", "text_file")}
        for operation, key in report["seed_request_ids"].items():
            expected[key] = (operation, "completed", operation)
        rows = db.execute("SELECT request_id,operation,state,command,cancel_requested FROM processing_jobs").fetchall()
        if len(rows) != len(expected) or {row[0] for row in rows} != set(expected):
            raise ValueError("Unexpected task count or captured UUIDs")
        for key, operation, state, blob, cancelled in rows:
            wanted_operation, wanted_state, variant = expected[key]
            envelope = json.loads(blob)
            payload_bytes = bytes(envelope["payload"])
            payload = json.loads(payload_bytes)
            if (operation, state) != (wanted_operation, wanted_state) or set(payload["command"]) != {variant}:
                raise ValueError("Queue task state/type differs from original captured command")
            typed_request = payload["command"][variant]["request"]
            typed_id = typed_request.get("request_id") if variant == "prepare" else typed_request.get("idempotency_key")
            if (digest(payload_bytes) != envelope["payload_hash"] or envelope["request_id"] != key
                    or envelope.get("operation") != operation or typed_id != key):
                raise ValueError("Queue command hash/UUID changed")
            if key == report["cloud_request_id"]:
                binding = payload.get("file_speech") or {}
                if not (cancelled == 1 and binding.get("kind") == "cloud"
                        and "elevenlabs:scribe_v2:" in binding.get("identity", "")):
                    raise ValueError("Original task did not retain the selected cloud service")
        matches = db.execute("SELECT task_id,hash,bytes FROM raw_responses WHERE hash=?", (report["asr_response_sha256"],)).fetchall()
        if len(matches) != 1 or digest(matches[0][2]) != matches[0][1]:
            raise ValueError("Cancelled cloud task's exact returned raw was not preserved")
        task_id = matches[0][0]
        dispatches = db.execute("SELECT COUNT(*) FROM task_dispatch WHERE task_id=?", (task_id,)).fetchone()[0]
        attempts = db.execute("SELECT DISTINCT attempt FROM dispatch_attempt_audit WHERE task_id=?", (task_id,)).fetchall()
        if dispatches != 1 or attempts != [(1,)]:
            raise ValueError("Cloud request was redispatched")
        stages = []
        for state, blob, hash_value in db.execute("SELECT state,record,record_hash FROM native_stages WHERE request_id=?", (report["cloud_request_id"],)):
            record = json.loads(blob)
            if (digest(blob) != hash_value or state != "stopped" or record.get("state") != "stopped"
                    or record["request"]["operation"].get("kind") != "decode"
                    or (record.get("stop") or {}).get("key") != record.get("key")):
                raise ValueError("Actual native decode exit was not preserved, or a model stage ran")
            file = record["artifact"]["file"]
            def private_path(value: str) -> PurePosixPath:
                path = PurePosixPath(value)
                # Flutter and run-as may name the same fixed lab sandbox via
                # /data/data and /data/user/0. No other package is aliased.
                alias = PurePosixPath(f"/data/data/{PACKAGE}")
                if path.is_relative_to(alias):
                    path = PurePosixPath(f"/data/user/0/{PACKAGE}") / path.relative_to(alias)
                return path
            if ".." in PurePosixPath(file["path"]).parts or not private_path(file["path"]).is_relative_to(private_path(remote_root)):
                raise ValueError("Decode artifact escaped this private diagnostic")
            stages.append({"record_sha256": hash_value, "operation": "decode", "stop_present": True, "artifact": file})
        if len(stages) != 1 or db.execute("SELECT COUNT(*) FROM asr_plans").fetchone()[0] != 0:
            raise ValueError("Expected one decoder and no local model/chunk plan")
    if before != {p.name: sha(p) for p in files}:
        raise ValueError("Read-only audit changed copied database bytes")
    return {"task_count": len(rows), "original_cancelled": True, "follower_completed": True,
            "returned_raw_sha256": matches[0][1], "cloud_dispatches": dispatches,
            "cloud_attempts": [row[0] for row in attempts], "native_stages": stages,
            "local_asr_plans": 0, "db_wal_sha256": before}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adb", default="D:/Android/sdk/platform-tools/adb.exe")
    parser.add_argument("--serial", required=True)
    parser.add_argument("--apk", type=Path, required=True)
    parser.add_argument("--build-proof", type=Path, required=True)
    parser.add_argument("--entry-source", type=Path, required=True)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--source-sha", required=True)
    parser.add_argument("--video", type=Path, required=True)
    parser.add_argument("--video-sha", required=True)
    parser.add_argument("--run-id", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", args.run_id) or args.output.exists():
        parser.error("Fresh run ID and output directory required")
    entry_sha, apk_sha = sha(args.entry_source), sha(args.apk)
    build = json.loads(args.build_proof.read_text(encoding="utf-8-sig"))
    if not (build.get("build_mode") == "profile" and build.get("application_id") == PACKAGE
            and build.get("apk_sha256") == apk_sha and build.get("actual_exit") == 0
            and build.get("dart_entrypoint", {}).get("path") == ENTRY
            and build["dart_entrypoint"].get("sha256") == entry_sha):
        parser.error("Independent Profile build/entrypoint receipt mismatch")
    if args.source.stat().st_size != SOURCE_BYTES or sha(args.source) != args.source_sha:
        parser.error("Declared long source identity mismatch")
    with wave.open(str(args.source), "rb") as wave_input:
        if (wave_input.getnframes(), wave_input.getframerate(), wave_input.getnchannels(), wave_input.getsampwidth()) != (SOURCE_FRAMES, 16000, 1, 2):
            parser.error("Expected four-hour declared PCM16 mono16k fixture")
    args.output.mkdir(parents=True)
    device = Device(args.adb, args.serial)
    nonce = secrets.token_hex(16)
    if sha(args.video) != args.video_sha:
        parser.error("Declared video SHA mismatch")
    identities = {"entry_sha256": entry_sha, "source_sha256": args.source_sha, "video_sha256": args.video_sha}
    protocol = Captures(args.run_id, nonce, identities)
    relative = f"files/android-cloud-memory/{args.run_id}"
    remote_root = f"/data/user/0/{PACKAGE}/{relative}"
    host = {"run_id": args.run_id, "run_nonce": nonce, "identities": identities, "package": PACKAGE,
            "apk_sha256": apk_sha, "build_proof_sha256": sha(args.build_proof),
            "device_serial_sha256": digest(args.serial.encode()), "observations": [], "errors": [],
            "terminal": False, "scope_completed": False,
            "scope": "Private Profile loopback transport/resources; not real four-hour recognition or Release peak"}
    save = lambda: (args.output / "host.json").write_text(json.dumps(host, indent=2), encoding="utf-8")
    try:
        if device.shell("pidof", PACKAGE, check=False).strip():
            raise RuntimeError("Diagnostic package already alive; refusing to interrupt it")
        installed_paths = device.shell("pm", "path", PACKAGE).decode().splitlines()
        if len(installed_paths) != 1 or not installed_paths[0].startswith("package:"):
            raise RuntimeError("Expected one installed independent Profile base APK")
        if device.shell("sha256sum", installed_paths[0][8:]).decode().split()[0] != apk_sha:
            raise RuntimeError("Installed diagnostic APK differs from build proof")
        staged = device.shell("run-as", PACKAGE, "ls", relative).decode().split()
        if sorted(staged) != ["four-hours.wav", "video.mp4"]:
            raise RuntimeError("Root must first stage only four-hours.wav and video.mp4 in a fresh private directory")
        if device.shell("run-as", PACKAGE, "sha256sum", relative + "/four-hours.wav", timeout=60).decode().split()[0] != args.source_sha:
            raise RuntimeError("Staged private input SHA mismatch")
        if device.shell("run-as", PACKAGE, "sha256sum", relative + "/video.mp4").decode().split()[0] != args.video_sha:
            raise RuntimeError("Staged private video SHA mismatch")
        host["device"] = {"model": device.shell("getprop", "ro.product.model").decode().strip(),
                          "api": device.shell("getprop", "ro.build.version.sdk").decode().strip()}
        route = "/cloud-memory?" + urllib.parse.urlencode({"run_id": args.run_id, "run_nonce": nonce, **identities})
        host["launch"] = device.shell("am", "start", "-W", "-n", f"{PACKAGE}/{ACTIVITY}", "--es", "route", route).decode(errors="replace")
        save()
        deadline = time.monotonic() + 900
        terminal = None
        while time.monotonic() < deadline:
            raw = device.private(relative + "/milestone-request.json", check=False)
            if raw:
                request, fresh = protocol.check(raw)
                if fresh:
                    verify_phase_facts(request)
                    stem = f"{request['seq']:03d}-{request['phase']}"
                    (args.output / (stem + "-request.json")).write_bytes(raw)
                    observation = capture(device, args.output / stem, request)
                    ack = protocol.acknowledge(request, raw, "; ".join(observation["unavailable"]) or None)
                    device.publish(f"{relative}/milestone-ack-{request['seq']}-{request['nonce']}.json", json.dumps(ack,separators=(",", ":")).encode())
                    host["observations"].append(observation)
                    save()
                    print("Observed diagnostic phase: " + request["phase"], flush=True)
            raw = device.private(relative + "/report.json", check=False)
            if raw:
                value = json.loads(raw)
                if value.get("terminal"):
                    if (value.get("run_id"), value.get("run_nonce"), value.get("identities"), value.get("package")) != (args.run_id, nonce, identities, PACKAGE):
                        raise RuntimeError("Terminal report binding mismatch")
                    (args.output / "app-report.json").write_bytes(raw)
                    terminal = value
                    host["terminal"] = True
                    break
            time.sleep(0.2)
        if terminal is None:
            raise RuntimeError("Host deadline reached; no forced stop or invented native-exit proof")
        if terminal.get("errors") or not terminal.get("scope_completed") or not terminal.get("session_closed") or not terminal.get("worker_exit_confirmed_by_close_session"):
            raise RuntimeError("App diagnostic did not successfully close its real session; copied-DB audit skipped")
        if len(protocol.seen) != len(PHASES):
            raise RuntimeError("Missing cloud resource milestones")
        identities_observed = {tuple((row["process_before"].get("pid"),row["process_before"].get("start_token"))) for row in host["observations"]}
        if len(identities_observed) != 1 or any(row["unavailable"] for row in host["observations"]):
            raise RuntimeError("Diagnostic process/measurement continuity incomplete")
        private = args.output / "closed-private"
        private.mkdir()
        for name in ["linewise.sqlite", "linewise.sqlite-wal"]:
            data = device.private(relative + "/" + name, check=False)
            if data:
                (private / name).write_bytes(data)
        host["closed_db"] = verify_closed_db(private / "linewise.sqlite", terminal, remote_root)
        for stage in host["closed_db"]["native_stages"]:
            artifact = stage["artifact"]
            actual = device.shell("run-as", PACKAGE, "sha256sum", artifact["path"], timeout=60).decode().split()[0]
            if actual != artifact["sha256"]:
                raise RuntimeError("Owned decoder output digest changed")
        if device.shell("run-as", PACKAGE, "sha256sum", relative + "/four-hours.wav", timeout=60).decode().split()[0] != args.source_sha:
            raise RuntimeError("Staged original source changed")
        host["resource_observations"] = memory_summary(host["observations"])
        host["scope_completed"] = True
    except Exception as error:
        host["errors"].append(str(error).replace(args.serial,"physical-device"))
    finally:
        save()
    print(json.dumps({"scope_completed": host["scope_completed"], "terminal": host["terminal"], "errors": host["errors"]}), flush=True)
    return 0 if host["scope_completed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
