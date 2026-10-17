"""Explicit Profile-only media/memory observer; no build, install or inference.

Milestone ACK means capture finished, never that Rust stopped or a task passed.
The app must publish native-exit facts before cleanup; this host independently
captures service/process state and preserves the unmodified private archive.
"""
from __future__ import annotations

import argparse
from contextlib import closing
from datetime import datetime, timezone
import hashlib
import io
import json
import math
from pathlib import Path, PurePosixPath
import re
import secrets
import shlex
import sqlite3
import subprocess
import tarfile
import time
import urllib.parse
import wave

from android_short_flow_host import PACKAGE

HEX = re.compile(r"[0-9a-f]{64}")
TOKEN = re.compile(r"[0-9a-f]{32}")
PHASES = {"baseline", "assets_ready", "raw_video_mpeg4", "clean_video_mpeg4", "raw_video_h264", "clean_video_h264",
          "asr_next_observed", "asr_active_playing", "stop_requested", "native_idle_before_cleanup",
          "post_cancel_idle", "layout", "terminal_before_cleanup"}
IDENTITIES = {"entry_sha256", "source_sha256", "video_sha256", "mpeg4_sha256", "long_video_sha256", "model_sha256", "fixture_sha256"}


class ObservationUnavailable(RuntimeError):
    """A required measurement was not obtained; never a fabricated success."""


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def utc() -> str:
    return datetime.now(timezone.utc).isoformat()


class Milestones:
    """One fresh run, consecutive sequence and one-use phase/nonce bindings."""
    def __init__(self, run_id: str, run_nonce: str, identities: dict):
        if not TOKEN.fullmatch(run_nonce) or set(identities) != IDENTITIES:
            raise ValueError("Invalid run binding")
        if not all(isinstance(v, str) and HEX.fullmatch(v) for v in identities.values()):
            raise ValueError("Invalid identity digest")
        self.run_id, self.run_nonce, self.identities = run_id, run_nonce, identities
        self.accepted: dict[int, tuple[str, str]] = {}
        self.phases: set[str] = set()
        self.nonces: set[str] = set()

    def check(self, raw: bytes) -> tuple[dict, str, bool]:
        request = json.loads(raw)
        required = {"schema_version", "run_id", "run_nonce", "seq", "nonce", "phase", "identities", "facts"}
        if set(request) != required or request["schema_version"] != 1:
            raise ValueError("Unexpected milestone schema")
        if (request["run_id"], request["run_nonce"], request["identities"]) != (
                self.run_id, self.run_nonce, self.identities):
            raise ValueError("Stale or mismatched milestone binding")
        seq, nonce, phase = request["seq"], request["nonce"], request["phase"]
        if type(seq) is not int or seq < 1 or not isinstance(nonce, str) or not TOKEN.fullmatch(nonce):
            raise ValueError("Invalid milestone sequence/nonce")
        if phase not in PHASES or not isinstance(request["facts"], dict):
            raise ValueError("Invalid milestone phase/facts")
        request_sha = digest(raw)
        previous = self.accepted.get(seq)
        if previous:
            if previous != (request_sha, nonce):
                raise ValueError("Previously captured sequence changed")
            return request, request_sha, False  # Lost ACK read: same capture, no re-capture.
        if seq != len(self.accepted) + 1 or nonce in self.nonces or phase in self.phases:
            raise ValueError("Out-of-order/reused milestone")
        return request, request_sha, True

    def commit(self, request: dict, request_sha: str, unavailable: str | None = None) -> dict:
        seq, nonce = request["seq"], request["nonce"]
        self.accepted[seq] = (request_sha, nonce)
        self.phases.add(request["phase"])
        self.nonces.add(nonce)
        return {"schema_version": 1, "run_id": self.run_id, "run_nonce": self.run_nonce,
                "seq": seq, "nonce": nonce, "identities": self.identities,
                "request_sha256": request_sha, "host_observation_id": f"{seq:03d}-{request['phase']}",
                "status": "unavailable" if unavailable else "captured",
                **({"reason": unavailable} if unavailable else {})}


def safe_extract(archive: bytes, destination: Path) -> None:
    destination = destination.resolve()
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        for member in tar.getmembers():
            name = PurePosixPath(member.name)
            if name.is_absolute() or ".." in name.parts or member.issym() or member.islnk():
                raise ValueError("Unsafe private archive member")
            if member.isdir():
                continue
            if not member.isfile():
                raise ValueError("Unexpected private archive entry")
            target = destination.joinpath(*name.parts).resolve()
            if not target.is_relative_to(destination):
                raise ValueError("Archive escapes proof root")
            target.parent.mkdir(parents=True, exist_ok=True)
            with tar.extractfile(member) as source, target.open("xb") as output:
                output.write(source.read())


def local_asset(contents: Path, remote_root: str, remote_path: str) -> Path:
    root, path = PurePosixPath(remote_root), PurePosixPath(remote_path)
    if ".." in path.parts or not path.is_relative_to(root):
        raise ValueError("Asset is not owned by this fresh diagnostic root")
    resolved = (contents / Path(*path.relative_to(root).parts)).resolve()
    if not resolved.is_relative_to(contents.resolve()) or not resolved.is_file():
        raise ValueError("Archived asset missing or outside root")
    return resolved


def verify_assets(contents: Path, remote_root: str, assets: dict, fade_ms: int = 30) -> dict:
    """Independent PCM oracle; no reimplementation of edit/mute planning."""
    raw = local_asset(contents, remote_root, assets["raw_audio_path"])
    clean = local_asset(contents, remote_root, assets["clean_audio_path"])
    contract = assets["contract"]
    spans = contract["mute_spans"]["spans"]
    if not spans:
        raise ValueError("No actual Rust mute span: different-track scope not reached")
    with wave.open(str(raw), "rb") as a, wave.open(str(clean), "rb") as b:
        header = (a.getnchannels(), a.getsampwidth(), a.getframerate(), a.getnframes())
        if header != (b.getnchannels(), b.getsampwidth(), b.getframerate(), b.getnframes()):
            raise ValueError("Raw/clean WAV headers differ")
        channels, width, rate, frames = header
        if width != 2 or a.getcomptype() != "NONE" or b.getcomptype() != "NONE":
            raise ValueError("Oracle requires actual uncompressed PCM16")
        if (frames != contract["source_pcm_samples"] or frames != contract["rendered_pcm_samples"]
                or rate != contract["sample_rate_hz"]):
            raise ValueError("Actual WAV disagrees with Rust frame contract")
        edges = []
        previous = 0
        for span in spans:
            start = (span["start_ms"] * rate + 999) // 1000
            end = (span["end_ms"] * rate + 999) // 1000
            if not (previous <= start < end <= frames):
                raise ValueError("Invalid mute span in actual contract")
            previous = end
            edges.append((start, end))
        fade = (fade_ms * rate + 999) // 1000
        clips = [(hashlib.sha256(), hashlib.sha256()) for _ in edges]
        offset = zero_frames = untouched = changed = 0
        while offset < frames:
            ab, bb = a.readframes(4096), b.readframes(4096)
            stride = channels * width
            if not ab or len(ab) != len(bb):
                raise ValueError("Truncated PCM payload")
            for index in range(len(ab) // stride):
                frame = offset + index
                left, right = ab[index * stride:(index + 1) * stride], bb[index * stride:(index + 1) * stride]
                muted = next((i for i, (start, end) in enumerate(edges) if start <= frame < end), None)
                if muted is not None:
                    if any(right):
                        raise ValueError(f"Nonzero mute sample at frame {frame}")
                    clips[muted][0].update(left)
                    clips[muted][1].update(right)
                    zero_frames += 1
                elif not any(max(0, start - fade) <= frame < end + fade for start, end in edges):
                    if left != right:
                        raise ValueError(f"Unchanged region changed at frame {frame}")
                    untouched += 1
                changed += left != right
            offset += len(ab) // stride
    raw_sha, clean_sha = digest(raw.read_bytes()), digest(clean.read_bytes())
    if raw_sha == clean_sha or changed == 0 or clean_sha != assets["rendered_sha256"]:
        raise ValueError("Raw and clean are not actually distinct/render hash mismatched")
    source = local_asset(contents, remote_root, assets["source_media_path"])
    return {"raw_sha256": raw_sha, "clean_sha256": clean_sha, "source_video_sha256": digest(source.read_bytes()),
            "frames": frames, "sample_rate_hz": rate, "channels": channels,
            "verified_zero_frames": zero_frames, "unchanged_frames_outside_fades": untouched,
            "changed_frames": changed, "excluded_fade_ms": fade_ms,
            "mute_clips": [{"start_frame": start, "end_frame": end,
                            "raw_payload_sha256": clips[i][0].hexdigest(),
                            "clean_payload_sha256": clips[i][1].hexdigest()}
                           for i, (start, end) in enumerate(edges)],
            "fade_scope": "Only actual mute region and unchanged samples outside the renderer's fade bands are asserted"}


def verify_job_bindings(connection: sqlite3.Connection, request_id: str, seed_ids: dict) -> list[dict]:
    """Exact captured UUIDs, persisted enum and typed payload are distinct checks."""
    if not isinstance(seed_ids, dict) or set(seed_ids) != {"short", "long"}:
        raise ValueError("Expected captured short/long seed UUID mapping")
    expected = {request_id: ("real_asr", "audio_source", "native_audio_source", "cancelled")}
    for role in ["short", "long"]:
        ids = seed_ids[role]
        if not isinstance(ids, dict) or set(ids) != {"local_transcript", "prepare"}:
            raise ValueError("Expected exact local_transcript/prepare seed IDs")
        for operation, captured in ids.items():
            if not isinstance(captured, str) or not captured or captured in expected:
                raise ValueError("Seed/ASR UUID reused or absent")
            expected[captured] = (role, operation, operation, "completed")
    rows = connection.execute("SELECT request_id,state,operation,command,result FROM processing_jobs ORDER BY enqueue_seq").fetchall()
    if len(rows) != 5 or {row[0] for row in rows} != set(expected):
        raise ValueError("Jobs are not exactly the four captured seeds and original real-ASR UUID")
    verified, details = [], {}
    for rid, state, operation, blob, result_blob in rows:
        role, wanted_operation, wanted_variant, wanted_state = expected[rid]
        envelope = json.loads(blob)
        payload_bytes = bytes(envelope["payload"])
        payload = json.loads(payload_bytes)
        command = payload["command"]
        if (state != wanted_state or operation != wanted_operation or envelope.get("operation") != operation
                or envelope.get("request_id") != rid or digest(payload_bytes) != envelope.get("payload_hash")
                or payload.get("version") != 1 or set(command) != {wanted_variant}):
            raise ValueError("Captured job operation/state/envelope/payload binding mismatch")
        request = command[wanted_variant]["request"]
        embedded_id = request.get("request_id") if wanted_variant == "prepare" else request.get("idempotency_key")
        if embedded_id != rid:
            raise ValueError("Persisted typed command changed the captured original UUID")
        result = json.loads(result_blob) if result_blob is not None else None
        if role != "real_asr" and (not isinstance(result, dict) or not isinstance(result.get("material_id"), str)):
            raise ValueError("Completed seed material result missing")
        details[rid] = (request, result)
        verified.append({"request_id": rid, "role": role, "operation": operation,
                         "command_variant": wanted_variant, "state": state,
                         "envelope_sha256": digest(blob), "payload_sha256": digest(payload_bytes)})
    for role in ["short", "long"]:
        imported = details[seed_ids[role]["local_transcript"]][1]["material_id"]
        prepared_request, prepared_result = details[seed_ids[role]["prepare"]]
        if prepared_request.get("material_id") != imported or prepared_result["material_id"] != imported:
            raise ValueError("Seed preparation is not bound to its own imported material")
    return verified


def verify_closed_db(contents: Path, remote_root: str, request_id: str, model_sha: str, seed_ids: dict) -> dict:
    """Read the closed archive copy, never the live device or default workspace."""
    db = contents / "linewise.sqlite"
    if not db.is_file():
        raise ValueError("Closed isolated database missing")
    files = [p for p in [db, Path(str(db) + "-wal")] if p.is_file()]
    before = {p.name: digest(p.read_bytes()) for p in files}
    with closing(sqlite3.connect(db.resolve().as_uri() + "?mode=ro", uri=True)) as connection:
        connection.execute("PRAGMA query_only=ON")
        if connection.execute("PRAGMA quick_check").fetchall() != [("ok",)]:
            raise ValueError("Archived DB/WAL is not a consistent closed snapshot")
        rows = connection.execute("SELECT state,stage,generation,cancel_requested FROM processing_jobs WHERE request_id=?", (request_id,)).fetchall()
        if len(rows) != 1 or rows[0][0] != "cancelled" or rows[0][3] != 1:
            raise ValueError("Original ASR request was not durably Cancelled")
        jobs = verify_job_bindings(connection, request_id, seed_ids)
        stages, transcribe_keys = [], {}
        for stage, attempt, state, blob, sha, output in connection.execute(
                "SELECT stage_id,attempt,state,record,record_hash,output_path FROM native_stages WHERE request_id=? ORDER BY stage_id,attempt", (request_id,)):
            record = json.loads(blob)
            key = record["key"]
            if (digest(blob) != sha or state != "stopped" or record.get("state") != "stopped"
                    or (record.get("stop") or {}).get("key") != key or key.get("request_id") != request_id
                    or key.get("stage_id") != stage or key.get("attempt") != attempt or record.get("output_path") != output):
                raise ValueError("Native stage/stop receipt identity or content mismatch")
            operation = record["request"]["operation"]
            if operation["kind"] == "transcribe":
                if operation["model"]["sha256"] != model_sha:
                    raise ValueError("Real ASR stage used a different model")
                transcribe_keys[(stage, attempt)] = (key, PurePosixPath(output).parent)
            stages.append({"stage_id": stage, "attempt": attempt, "state": state, "record_sha256": sha,
                           "stop_present": True, "operation": operation["kind"], "native_key": key})
        if len(transcribe_keys) != 1:
            raise ValueError("Expected exactly one actual native ASR session, not fixture inference or a repeated run")
        plans = connection.execute("SELECT plan_id,next_index,next_frame,plan,plan_hash,manifest FROM asr_plans WHERE request_id=?", (request_id,)).fetchall()
        if len(plans) != 1:
            raise ValueError("Original ASR chunk plan missing")
        plan_id, cursor, next_frame, plan_blob, plan_sha, manifest = plans[0]
        plan = json.loads(plan_blob)
        if digest(plan_blob) != plan_sha or plan["request_id"] != request_id or plan["model_hash"] != model_sha or manifest is not None:
            raise ValueError("Cancelled plan binding/hash/manifest mismatch")
        chunks, accepted = [], []
        for index, is_accepted, raw, raw_sha, receipt_blob, receipt_sha in connection.execute(
                "SELECT chunk_index,accepted,raw,raw_hash,receipt,receipt_hash FROM asr_chunks WHERE plan_id=? ORDER BY chunk_index", (plan_id,)):
            receipt = json.loads(receipt_blob)
            execution, window = receipt["execution"], receipt["window"]
            execution_key = (execution["stage_id"], execution["attempt"])
            if (digest(raw) != raw_sha or digest(receipt_blob) != receipt_sha or receipt["raw_hash"] != raw_sha
                    or receipt["raw_len"] != len(raw) or receipt["plan_id"] != plan_id or window["index"] != index
                    or execution_key not in transcribe_keys or transcribe_keys[execution_key][0] != execution):
                raise ValueError("Completed raw chunk/receipt hash or original native-session binding mismatch")
            published = local_asset(contents, remote_root, str(transcribe_keys[execution_key][1] / f"chunk-{index:06d}.json"))
            if digest(published.read_bytes()) != raw_sha:
                raise ValueError("Published complete chunk bytes were not retained")
            if is_accepted:
                accepted.append(index)
            chunks.append({"index": index, "accepted": bool(is_accepted), "raw_sha256": raw_sha,
                           "receipt_sha256": receipt_sha, "raw_bytes": len(raw), "window": window})
        if accepted != list(range(cursor)):
            raise ValueError("Accepted chunk prefix does not match durable cursor")
        if next_frame != (chunks[cursor - 1]["window"]["end_frame"] if cursor else 0):
            raise ValueError("Durable frame cursor does not match retained accepted prefix")
    after = {p.name: digest(p.read_bytes()) for p in files}
    if before != after:
        raise ValueError("Read-only oracle modified copied DB/WAL bytes")
    return {"request_id": request_id, "state": rows[0][0], "stage": rows[0][1], "generation": rows[0][2],
            "native_stages": stages, "real_asr_sessions": len(transcribe_keys), "cursor": cursor,
            "captured_jobs": jobs,
            "next_frame": next_frame, "chunks": chunks, "completed_raw_rows": len(chunks),
            "accepted_prefix_count": len(accepted), "db_wal_before": before, "db_wal_after": after,
            "scope": "Closed isolated archive only; zero completed chunks is explicitly empty-prefix evidence, not a claim of nonempty prefix preservation"}


def parse_memory(text: str) -> dict:
    result = {"unit": "Android dumpsys kB", "total_pss": None, "total_rss": None}
    for field, pattern in [("total_pss", r"TOTAL PSS:\s*(\d+)"), ("total_rss", r"TOTAL RSS:\s*(\d+)")]:
        found = re.search(pattern, text)
        if found:
            result[field] = int(found[1])
    return result  # Missing property stays null; never fabricate zero.


def service_state(text: str) -> bool | None:
    if "ACTIVITY MANAGER SERVICES" not in text:
        return None
    return re.search(r"ServiceRecord\{[^\n]*[/.]NativeMediaService\b", text) is not None


def wm_override(text: str) -> str | None:
    match = re.search(r"^Override size:\s*(\d+x\d+)\s*$", text, re.M)
    return match[1] if match else None


def probe_video(ffprobe: str, path: Path, codec: str, minimum_seconds: float) -> dict:
    command = [ffprobe, "-v", "error", "-show_entries", "format=duration:stream=codec_type,codec_name,width,height",
               "-of", "json", str(path)]
    result = subprocess.run(command, capture_output=True, timeout=20)
    if result.returncode:
        raise ValueError(f"Video preflight failed ({result.returncode}): {result.stderr.decode(errors='replace')[:400]}")
    value = json.loads(result.stdout)
    videos = [item for item in value.get("streams", []) if item.get("codec_type") == "video"]
    duration = float(value.get("format", {}).get("duration", 0))
    if len(videos) != 1 or videos[0].get("codec_name") != codec or not math.isfinite(duration) or duration < minimum_seconds:
        raise ValueError("Video codec/duration does not match the declared fixture")
    return {"sha256": digest(path.read_bytes()), "duration_seconds": duration,
            "streams": value["streams"], "ffprobe_output_sha256": digest(result.stdout),
            "scope": "Container duration/codec, not AAC-to-declared-PCM sample identity or playback timing"}


class Device:
    def __init__(self, adb: str, serial: str):
        self.adb, self.serial = adb, serial
        self.last_result: dict = {}

    def call(self, *parts: str, data: bytes | None = None, check: bool = True, timeout: int = 20) -> bytes:
        result = subprocess.run([self.adb, "-s", self.serial, *parts], input=data,
                                capture_output=True, timeout=timeout)
        self.last_result = {"returncode": result.returncode,
                            "stderr": result.stderr.decode(errors="replace").replace(self.serial, "physical-arm64-01")[:2000]}
        if check and result.returncode:
            message = result.stderr.decode(errors="replace").replace(self.serial, "physical-arm64-01")
            raise RuntimeError(f"Device operation failed ({result.returncode}): {message[:400]}")
        return result.stdout

    def shell(self, *parts: str, **kwargs) -> bytes:
        return self.call("shell", shlex.join(parts), **kwargs)

    def private(self, path: str, check: bool = True) -> bytes:
        return self.call("exec-out", shlex.join(["run-as", PACKAGE, "cat", path]), check=check)

    def publish(self, path: str, data: bytes) -> None:
        # noclobber is required: an existing ACK is never silently replaced.
        command = "set -C; cat > " + shlex.quote(path)
        self.call("exec-in", "run-as", PACKAGE, "sh", "-c", shlex.quote(command), data=data)


def process_identity(device: Device, pid: str | None) -> dict:
    if pid is None or not re.fullmatch(r"[1-9]\d*", pid):
        return {"pid": pid, "start_token": None}
    stat = device.private(f"/proc/{pid}/stat", check=False).decode(errors="replace").strip()
    # comm may contain spaces/parentheses. Field 22 is starttime, index 19
    # after the final ')' where field 3 (state) starts.
    fields = stat.rsplit(")", 1)[-1].split() if ")" in stat else []
    start_token = fields[19] if len(fields) > 19 and fields[19].isdigit() else None
    return {"pid": pid, "start_token": start_token,
            "identity_scope": "Linux /proc starttime token; null means unavailable, never substituted with PID"}


def next_start_event(text: str, pid: str, request_id: str, since_epoch: float) -> dict | None:
    """Only the original numeric entrance row, not transcript or stop evidence."""
    for line in text.splitlines():
        match = re.fullmatch(r"\s*(\d+\.\d+)\s+(\d+)\s+\d+\s+I\s+LinewiseNativeChunk\s*:\s*(\{.*\})\s*", line)
        if not match or match[2] != pid or float(match[1]) < since_epoch:
            continue
        try:
            event = json.loads(match[3])
        except json.JSONDecodeError:
            continue
        key = event.get("key") or {}
        if (event.get("event") == "next_start" and key.get("request_id") == request_id
                and event.get("index") == 0 and event.get("start_frame") == 0
                and event.get("end_frame") == 480000):
            return {"device_epoch": float(match[1]), "pid": pid, "line": line, "event": event,
                    "scope": "Actual native next-call entrance after model load, not output persistence, quality or exit proof"}
    return None


def wait_next_start(device: Device, pid: str | None, request_id: str, since_epoch: float) -> dict:
    if not pid or not re.fullmatch(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}", request_id):
        raise ValueError("Original real ASR UUID/PID missing from next entrance observation")
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        # No log buffer clearing, no unrestricted archive, no Instrumentation.
        try:
            raw = device.call("logcat", "-d", "-v", "epoch", "--pid", pid,
                              "-s", "LinewiseNativeChunk:I", "*:S", timeout=5)
        except (RuntimeError, subprocess.TimeoutExpired) as error:
            raise ObservationUnavailable("Bound native log read unavailable: " + str(error)) from error
        found = next_start_event(raw.decode(errors="replace"), pid, request_id, since_epoch)
        if found:
            return found
        time.sleep(0.25)
    raise ObservationUnavailable("No bound original-ASR next_start observed within 20s; model activity remains unproven")


def evaluate_observations(observations: list[dict]) -> dict:
    """Host constraints only. Native receipt/task state remains Rust authority."""
    errors, unavailable = [], []
    phases = {item["phase"]: item for item in observations}
    missing = PHASES - phases.keys()
    if missing:
        unavailable.append("Missing milestone observations: " + ", ".join(sorted(missing)))
    identities, known_pids = [], set()
    for item in observations:
        if item.get("observation_unavailable"):
            unavailable.append(f"{item['phase']}: {item['observation_unavailable']}")
        for key in ["process_before", "process_after"]:
            identity = item.get(key) or {}
            pid, token = identity.get("pid"), identity.get("start_token")
            if not pid:
                errors.append(f"App process absent at {item['phase']}/{key}")
            else:
                known_pids.add(pid)
                if token is None:
                    unavailable.append(f"Process start token unavailable at {item['phase']}/{key}")
                else:
                    identities.append((pid, token))
    unique = set(identities)
    if len(unique) > 1 or len(known_pids) > 1:
        errors.append("App PID/start-token identity changed between milestone observations")
    for phase in ["native_idle_before_cleanup", "post_cancel_idle", "terminal_before_cleanup"]:
        item = phases.get(phase)
        if item is None:
            continue
        state = item.get("native_service_present")
        if state is True:
            errors.append(f"NativeMediaService still present at {phase}, before diagnostic cleanup")
        elif state is not False:
            unavailable.append(f"Service state unavailable at {phase}")
    memory = {}
    for phase in ["baseline", "asr_active_playing", "native_idle_before_cleanup", "post_cancel_idle"]:
        sample = (phases.get(phase) or {}).get("memory") or {}
        memory[phase] = sample
        if any(type(sample.get(field)) is not int or sample[field] < 0 for field in ["total_pss", "total_rss"]):
            unavailable.append(f"PSS/RSS sample unavailable at {phase}")
    deltas = {}
    for field in ["total_pss", "total_rss"]:
        baseline = memory["baseline"].get(field)
        active = memory["asr_active_playing"].get(field)
        idle = memory["post_cancel_idle"].get(field)
        deltas[field] = {"post_cancel_minus_active_kB": idle - active if type(idle) is int and type(active) is int else None,
                         "post_cancel_minus_baseline_kB": idle - baseline if type(idle) is int and type(baseline) is int else None}
    complete_identity = bool(observations) and len(identities) == 2 * len(observations)
    return {"status": "failed" if errors else "partial" if unavailable else "passed",
            "errors": errors, "unavailable": unavailable,
            "same_app_process_at_all_milestones": len(unique) == 1 if complete_identity else None,
            "memory_deltas": deltas,
            "memory_scope": "Observed kB differences only; no 400MB gate or requirement to return to baseline",
            "scope": "Observed app identity and automatic service absence only; not a native-exit or model-correctness verdict"}


class Viewport:
    """Only explicit wm-size mutation; preserve/restore original override."""
    def __init__(self, device: Device, requested: str | None):
        self.device, self.requested = device, requested
        self.before: dict = {}
        self.changed = False

    def read(self) -> dict:
        return {"size": self.device.shell("wm", "size").decode().strip(),
                "density": self.device.shell("wm", "density").decode().strip(),
                "font_scale": self.device.shell("settings", "get", "system", "font_scale").decode().strip()}

    def start(self) -> dict:
        self.before = self.read()
        if self.requested:
            if not re.fullmatch(r"[1-9]\d{2,3}x[1-9]\d{2,3}", self.requested):
                raise ValueError("Invalid explicit wm size")
            self.changed = True  # Even a command error can have applied a side effect.
            self.device.shell("wm", "size", self.requested)
        return {"before": self.before, "requested_size": self.requested,
                "scope": "Physical tablet; any override is a constrained viewport, never a real-phone claim"}

    def restore(self) -> dict:
        if self.changed:
            self.device.shell("wm", "size", wm_override(self.before["size"]) or "reset")
        after = self.read()
        if after != self.before:
            raise RuntimeError("Viewport restoration/unchanged density or font verification failed")
        return {"after": after, "restored": True, "density_or_font_modified_by_host": False}


def capture(device: Device, directory: Path, request: dict, since_epoch: float | None = None) -> dict:
    directory.mkdir()
    started = utc()
    before_pid = device.shell("pidof", PACKAGE, check=False).decode().strip() or None
    before_identity = process_identity(device, before_pid)
    phase = request["phase"]
    native_next = None
    observation_unavailable = None
    if phase == "asr_next_observed":
        if since_epoch is None:
            raise ValueError("Device launch epoch required before reading old log buffer")
        try:
            native_next = wait_next_start(device, before_pid, request["facts"].get("original_request_id", ""), since_epoch)
            (directory / "next-start-line.txt").write_text(native_next["line"] + "\n", encoding="utf-8")
        except ObservationUnavailable as error:
            observation_unavailable = str(error)
    # Expensive codec/layout/exit dumps belong outside live-ASR control time.
    # Only four semantic milestones sample memory; no polling/high-water probe.
    commands = {}
    if phase in {"baseline", "asr_active_playing", "stop_requested", "native_idle_before_cleanup", "post_cancel_idle", "terminal_before_cleanup"}:
        commands["services.txt"] = ("dumpsys", "activity", "services", PACKAGE)
    if phase in {"baseline", "asr_active_playing", "native_idle_before_cleanup", "post_cancel_idle"}:
        commands["meminfo.txt"] = ("dumpsys", "meminfo", PACKAGE)
    if phase in {"baseline", "post_cancel_idle"}:
        commands["exit-info.txt"] = ("dumpsys", "activity", "exit-info", PACKAGE)
    if phase == "layout":
        commands.update({"display-size.txt": ("wm", "size"), "density.txt": ("wm", "density"),
                         "window.txt": ("dumpsys", "window", "windows")})
    exit_result = service_result = None
    for name, command in commands.items():
        (directory / name).write_bytes(device.shell(*command, check=name not in {"exit-info.txt", "services.txt"}))
        if name == "exit-info.txt":
            exit_result = dict(getattr(device, "last_result", {}))
        if name == "services.txt":
            service_result = dict(getattr(device, "last_result", {}))
    if phase in {"baseline", "raw_video_mpeg4", "clean_video_mpeg4", "raw_video_h264", "clean_video_h264", "layout", "asr_active_playing", "post_cancel_idle"}:
        (directory / "screen.png").write_bytes(device.call("exec-out", "screencap -p"))
    after_pid = device.shell("pidof", PACKAGE, check=False).decode().strip() or None
    after_identity = process_identity(device, after_pid)
    memory = parse_memory((directory / "meminfo.txt").read_text(encoding="utf-8", errors="replace")) if (directory / "meminfo.txt").exists() else None
    services = service_state((directory / "services.txt").read_text(encoding="utf-8", errors="replace")) if (directory / "services.txt").exists() else None
    exit_text = (directory / "exit-info.txt").read_text(encoding="utf-8", errors="replace") if (directory / "exit-info.txt").exists() else ""
    exit_available = bool(exit_text.strip()) and not re.search(r"permission denial|not allowed|securityexception|denied", exit_text, re.I) if exit_result is not None else None
    result = {"started_utc": started, "finished_utc": utc(), "pid_before": before_pid,
              "pid_after": after_pid, "same_pid_during_capture": before_pid is not None and before_pid == after_pid,
              "process_before": before_identity, "process_after": after_identity,
              "same_start_token_during_capture": before_identity["start_token"] is not None and before_identity == after_identity,
              "memory": memory, "native_service_present": services, "phase": phase,
              "exit_info_command": exit_result,
              "service_command": service_result,
              "native_next_entrance": native_next,
              "observation_unavailable": observation_unavailable,
              "exit_info_available": exit_available,
              "limits": "Milestone samples, not process high-water, no 400MB or millisecond gate; OS exit-info may be unavailable; same PID plus start token records survival for the observed interval",
              "files": {p.name: {"sha256": digest(p.read_bytes()), "bytes": p.stat().st_size} for p in directory.iterdir()}}
    (directory / "observation.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    return result


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adb", default="C:/Users/1/AppData/Local/Android/Sdk/platform-tools/adb.exe")
    parser.add_argument("--serial", required=True)
    parser.add_argument("--expected-device-sha", default="d2285f8877ed7c2fb273753d278ca30e88bc6343936b9d93c35c576b8386f65f")
    parser.add_argument("--run-id", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--apk", type=Path, required=True)
    parser.add_argument("--build-proof", type=Path, required=True)
    parser.add_argument("--entry-source", type=Path, required=True)
    for name in ["source", "video", "mpeg4", "long_video", "fixture"]:
        parser.add_argument("--" + name.replace("_", "-"), type=Path, required=True)
        parser.add_argument("--" + name.replace("_", "-") + "-sha", required=True)
    parser.add_argument("--model-sha", default="422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898")
    parser.add_argument("--ffprobe", default="C:/Users/1/AppData/Local/Programs/ffmpeg/bin/ffprobe.exe")
    parser.add_argument("--wm-size", help="Optional explicitly requested physical-pixel viewport override, restored in finally")
    args = parser.parse_args()
    if digest(args.serial.encode()) != args.expected_device_sha or not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", args.run_id):
        parser.error("Wrong explicit device identity or invalid run ID")
    if args.output.exists():
        parser.error("Use a fresh output directory; old evidence is immutable")
    apk_sha = digest(args.apk.read_bytes())
    build = json.loads(args.build_proof.read_text(encoding="utf-8-sig"))
    entry_sha = digest(args.entry_source.read_bytes())
    if (build.get("build_mode") != "profile" or build.get("apk_sha256") != apk_sha
            or build.get("dart_entrypoint", {}).get("sha256") != entry_sha
            or build.get("dart_entrypoint", {}).get("path") != "tool/android_media_memory.dart"):
        parser.error("APK/Profile/compiled entrypoint proof mismatch")
    identities = {"entry_sha256": entry_sha, "model_sha256": args.model_sha}
    for name in ["source", "video", "mpeg4", "long_video", "fixture"]:
        path = getattr(args, name)
        actual = digest(path.read_bytes())
        if actual != getattr(args, name + "_sha"):
            parser.error(f"{name} fixture identity mismatch")
        identities[name + "_sha256"] = actual
    run_nonce = secrets.token_hex(16)
    protocol = Milestones(args.run_id, run_nonce, identities)
    device = Device(args.adb, args.serial)
    viewport = Viewport(device, args.wm_size)
    args.output.mkdir(parents=True)
    report = {"run_id": args.run_id, "run_nonce": run_nonce, "identities": identities,
              "device_alias": "physical-arm64-01", "device_serial_sha256": args.expected_device_sha,
              "apk_sha256": apk_sha, "build_proof_sha256": digest(args.build_proof.read_bytes()),
              "scope": "Profile diagnostic production pages in fresh isolated DB; not default Release memory/phone/human-listening acceptance",
              "observations": [], "errors": [], "unavailable": [], "terminal": False}
    relative = f"files/android-media-memory/{args.run_id}"
    remote_root = f"/data/user/0/{PACKAGE}/{relative}"
    save = lambda: (args.output / "host.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    started = False
    try:
        report["video_probes"] = {name: probe_video(args.ffprobe, getattr(args, name), codec, seconds)
                                  for name, codec, seconds in [("video", "h264", 1), ("mpeg4", "mpeg4", 1), ("long_video", "h264", 61)]}
        with wave.open(str(args.source), "rb") as pcm:
            report["natural_source_pcm"] = {"frames": pcm.getnframes(), "sample_rate_hz": pcm.getframerate(),
                                             "channels": pcm.getnchannels(), "sample_width": pcm.getsampwidth()}
            if (pcm.getnframes(), pcm.getframerate(), pcm.getnchannels(), pcm.getsampwidth()) != (1520000, 16000, 1, 2):
                raise RuntimeError("Expected the explicitly approved natural 95s PCM16 mono16k source")
        if device.shell("pidof", PACKAGE, check=False).strip():
            raise RuntimeError("App already alive; refusing to interrupt another device owner")
        report["device_model"] = device.shell("getprop", "ro.product.model").decode().strip()
        report["android_api"] = device.shell("getprop", "ro.build.version.sdk").decode().strip()
        if (device.shell("getprop", "ro.kernel.qemu").strip() == b"1"
                or device.shell("getprop", "ro.product.cpu.abi").strip() != b"arm64-v8a"):
            raise RuntimeError("Not the intended physical ARM64 target")
        if device.shell("run-as", PACKAGE, "ls", "-d", relative, check=False).strip():
            raise RuntimeError("Private run directory already exists")
        paths = device.shell("pm", "path", PACKAGE).decode().splitlines()
        if len(paths) != 1 or not paths[0].startswith("package:"):
            raise RuntimeError("Expected one installed base APK")
        installed = device.shell("sha256sum", paths[0][8:]).decode().split()[0]
        if installed != apk_sha:
            raise RuntimeError("Installed APK is not the supplied diagnostic artifact")
        model = f"/data/user/0/{PACKAGE}/files/media-proof/ggml-model.bin"
        if device.shell("run-as", PACKAGE, "sha256sum", model).decode().split()[0] != args.model_sha:
            raise RuntimeError("Existing private real ASR model identity mismatch")
        device.shell("run-as", PACKAGE, "mkdir", "-p", "files/android-media-memory")
        device.shell("run-as", PACKAGE, "mkdir", relative)
        staged = {}
        for name in ["source", "video", "mpeg4", "long_video", "fixture"]:
            local = getattr(args, name)
            filename = {"source": "natural-95s.wav", "video": "color-source-h264.mp4",
                        "mpeg4": "color-source-mpeg4.mp4", "long_video": "long-color-h264.mp4",
                        "fixture": "declared-words.json"}[name]
            path = relative + "/" + filename
            device.publish(path, local.read_bytes())
            if device.shell("run-as", PACKAGE, "sha256sum", path).decode().split()[0] != identities[name + "_sha256"]:
                raise RuntimeError("Staged input content mismatch")
            staged[name + "_path"] = remote_root + "/" + filename
        report["viewport"] = viewport.start()
        params = {"run_id": args.run_id, "run_nonce": run_nonce, **identities, **staged, "model_path": model}
        route = "/media-memory?" + urllib.parse.urlencode(params)
        report["device_launch_epoch_seconds"] = float(device.shell("date", "+%s").decode().strip())
        report["launch_output"] = device.shell("am", "start", "-W", "-n", f"{PACKAGE}/.MainActivity", "--es", "route", route).decode(errors="replace")
        started = True
        save()
        deadline = time.monotonic() + 480
        while time.monotonic() < deadline:
            raw = device.private(relative + "/milestone-request.json", check=False)
            if raw:
                request, request_sha, fresh = protocol.check(raw)
                if fresh:
                    name = f"{request['seq']:03d}-{request['phase']}"
                    (args.output / (name + "-request.json")).write_bytes(raw)
                    observation = capture(device, args.output / name, request, report["device_launch_epoch_seconds"])
                    ack = protocol.commit(request, request_sha, observation["observation_unavailable"])
                    if observation["observation_unavailable"]:
                        # Negative ACK aborts the diagnostic, allowing its own
                        # finally to settle the original task. No host Stop.
                        report["unavailable"].append(ack["reason"])
                    encoded = json.dumps(ack, separators=(",", ":")).encode()
                    ack_path = f"{relative}/milestone-ack-{request['seq']}-{request['nonce']}.json"
                    device.publish(ack_path, encoded)
                    (args.output / (name + "-ack.json")).write_bytes(encoded)
                    report["observations"].append(observation)
                    save()
                    print(f"Captured media/memory phase: {request['phase']}", flush=True)
            result = device.private(relative + "/android_media_memory.json", check=False)
            if result:
                value = json.loads(result)
                if value.get("terminal"):
                    if value.get("run_id") != args.run_id or value.get("run_nonce") != run_nonce or value.get("identities") != identities:
                        raise RuntimeError("Terminal report binding mismatch")
                    (args.output / "android_media_memory.json").write_bytes(result)
                    report["terminal"] = True
                    report["app_errors"] = value.get("errors", [])
                    report["scope_completed"] = value.get("scope_completed") is True
                    report["asr_active_stop_reached"] = value.get("asr_active_stop_reached") is True
                    report["session_closed"] = value.get("session_closed") is True
                    report["captured_phases"] = sorted(protocol.phases)
                    report["missing_phases"] = sorted(PHASES - protocol.phases)
                    break
            time.sleep(0.25)
        else:
            raise RuntimeError("Bounded diagnostic timeout; no cancellation or force-stop issued by host")
        archive = device.call("exec-out", shlex.join(["run-as", PACKAGE, "tar", "-C", relative, "-cf", "-", "."]))
        (args.output / "private-proof.tar").write_bytes(archive)
        report["archive_sha256"] = digest(archive)
        contents = args.output / "contents"
        safe_extract(archive, contents)
        if not report["session_closed"]:
            raise RuntimeError("Archive retained, but SQLite oracle skipped because the app did not confirm session closure")
        report["assets_oracle"] = verify_assets(contents, remote_root, value["assets"])
        if report["assets_oracle"]["source_video_sha256"] != identities["video_sha256"]:
            raise RuntimeError("Owned video bytes changed")
        for field, identity in [("long_assets", "long_video_sha256"), ("mpeg4_assets", "mpeg4_sha256")]:
            report[field + "_oracle"] = verify_assets(contents, remote_root, value[field])
            if report[field + "_oracle"]["source_video_sha256"] != identities[identity]:
                raise RuntimeError(f"{field} owned video bytes changed")
        for name, expected in [("natural-95s.wav", identities["source_sha256"]), ("declared-words.json", identities["fixture_sha256"])]:
            if digest((contents / name).read_bytes()) != expected:
                raise RuntimeError("Archived original input bytes changed")
        report["closed_db_oracle"] = verify_closed_db(contents, remote_root, value["asr_request_id"], identities["model_sha256"], value["seed_request_ids"])
        next_rows = [item["native_next_entrance"] for item in report["observations"] if item["native_next_entrance"]]
        if not next_rows:
            report["unavailable"].append("No original native inference entrance captured")
        elif (len(next_rows) != 1 or next_rows[0]["event"]["key"] not in
              [item["native_key"] for item in report["closed_db_oracle"]["native_stages"]]):
            raise RuntimeError("Observed native inference entrance is not the original archived task/session")
        report["remaining_app_pid"] = device.shell("pidof", PACKAGE, check=False).decode().strip() or None
    except Exception as error:
        report["errors"].append(str(error).replace(args.serial, "physical-arm64-01"))
    finally:
        report["host_constraints"] = evaluate_observations(report["observations"])
        if viewport.before:
            try:
                report["viewport_restore"] = viewport.restore()
            except Exception as error:
                report["errors"].append("Viewport restoration: " + str(error))
        report["host_forced_app_or_service_exit"] = False
        report["launch_attempted"] = started
        if report["errors"] or report["host_constraints"]["status"] == "failed" or (report.get("app_errors") and not report["unavailable"]):
            report["overall_status"] = "failed"
        elif (not report["terminal"] or not report.get("scope_completed") or not report.get("asr_active_stop_reached")
              or report.get("app_errors") or report.get("missing_phases") or report["unavailable"]
              or report["host_constraints"]["status"] != "passed"):
            report["overall_status"] = "partial"
        else:
            report["overall_status"] = "passed"
        report["performance_checkpoint_automatically_decided"] = False
        save()
    print(json.dumps({"terminal": report["terminal"], "overall_status": report["overall_status"],
                      "errors": report["errors"], "unavailable": report["unavailable"], "app_errors": report.get("app_errors")}), flush=True)
    return 0 if report["overall_status"] == "passed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
