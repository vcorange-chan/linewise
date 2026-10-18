"""Development-only packaged-host media/recovery contract; never a runtime dependency.

Synthetic PCM and declared loopback replies prove media IO and durable recovery,
not speech recognition, semantic quality, installed GUI or device compatibility.
"""
from __future__ import annotations

import argparse
import hashlib
import http.server
import io
import json
import os
from pathlib import Path
import queue
import sqlite3
import struct
import subprocess
import threading
import time
import traceback
import uuid
import wave
from email import policy
from email.parser import BytesParser


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def request_uuid7() -> str:
    stamp, random = f"{int(time.time() * 1000):012x}", uuid.uuid4().hex
    return f"{stamp[:8]}-{stamp[8:]}-7{random[:3]}-8{random[3:6]}-{random[6:18]}"


def save(path: Path, value) -> None:
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def identity(path: Path) -> dict:
    data = path.read_bytes()
    return {"path": str(path.resolve()), "bytes": len(data), "sha256": digest(data)}


def wav_samples(data: bytes) -> tuple[tuple, tuple[int, ...]]:
    with wave.open(io.BytesIO(data), "rb") as reader:
        shape = (reader.getnchannels(), reader.getsampwidth(), reader.getframerate(), reader.getnframes())
        assert shape[:3] == (1, 2, 16000), shape
        frames = reader.readframes(reader.getnframes())
    return shape, struct.unpack("<" + "h" * (len(frames) // 2), frames)


ASR_REPLY = {
    "language": "english", "duration": 1.0, "text": "Um we can hear this.",
    "segments": [{"start": 0.0, "end": 1.0, "text": "Um we can hear this."}],
    "words": [
        {"word": "Um", "start": .1, "end": .4},
        {"word": "we", "start": .45, "end": .55},
        {"word": "can", "start": .6, "end": .7},
        {"word": "hear", "start": .75, "end": .85},
        {"word": "this.", "start": .9, "end": .99},
    ],
}
TEXT_REPLIES = {
    "group_fragments": {"groups": [[0]]},
    "rewrite_sentence": {"schema_version": 2, "ops": [
        {"op": "delete", "src_span": {"start": 0, "end": 3}, "new_text": None,
         "ts": None, "grounded": None, "reason": "filler"},
        {"op": "keep", "src_span": {"start": 3, "end": 20}, "new_text": None,
         "ts": None, "grounded": None, "reason": None},
    ]},
    "verify_equivalence": {"verdict": "pass"},
    "translate": {"translation": "Hello translation."},
}


class Peer(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.calls = []
        self.errors = []
        self.lock = threading.Lock()


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        try:
            body = self.rfile.read(int(self.headers["Content-Length"]))
            if self.path == "/v1/audio/transcriptions":
                message = BytesParser(policy=policy.default).parsebytes(
                    ("Content-Type: " + self.headers["Content-Type"] + "\r\nMIME-Version: 1.0\r\n\r\n").encode() + body)
                fields = {}
                for part in message.iter_parts():
                    name = part.get_param("name", header="content-disposition")
                    value = part.get_payload(decode=True)
                    fields.setdefault(name, []).append(value)
                shape, samples = wav_samples(fields["file"][0])
                assert shape == (1, 2, 16000, 16000) and all(v != 0 for v in samples)
                assert fields["model"] == [b"whisper-1"]
                assert fields["response_format"] == [b"verbose_json"]
                operation = "file_asr"
                result = ASR_REPLY
                receipt = {"file_sha256": digest(fields["file"][0]), "file_shape": shape,
                           "model": "whisper-1", "timestamp_granularities": [v.decode() for v in fields.get("timestamp_granularities[]", [])],
                           "word_timestamps_requested": b"word" in fields.get("timestamp_granularities[]", [])}
                assert receipt["word_timestamps_requested"]
            else:
                assert self.path in ("/primary/chat/completions", "/independent/chat/completions"), self.path
                request = json.loads(body)
                logical = json.loads(request["messages"][1]["content"])
                operation = logical["operation"]
                result = {"choices": [{"finish_reason": "stop", "message": {"content": json.dumps(TEXT_REPLIES[operation], separators=(",", ":"))}}]}
                receipt = {"model": request["model"], "logical_request": logical}
                if operation == "verify_equivalence":
                    assert self.path == "/independent/chat/completions"
            response = json.dumps(result, separators=(",", ":")).encode()
            with self.server.lock:
                self.server.calls.append({"ordinal": len(self.server.calls) + 1, "path": self.path,
                                          "operation": operation, "request_sha256": digest(body),
                                          "response_sha256": digest(response), "response_bytes": len(response), **receipt})
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(response)))
            self.end_headers()
            self.wfile.write(response)
        except Exception:
            self.server.errors.append(traceback.format_exc())
            self.send_error(500, "controlled fixture validation failed")


class Actor:
    def __init__(self, binary: Path, db: Path, config: Path, root: Path, ordinal: int):
        self.root = root
        self.ordinal = ordinal
        self.lines = queue.Queue()
        self.stderr = (root / f"actor-{ordinal}-stderr.log").open("w", encoding="utf-8")
        env = os.environ.copy()
        env["LINEWISE_MEDIA_SYNTHETIC_KEY"] = "synthetic-loopback-only"
        self.proc = subprocess.Popen([str(binary), "--db", str(db), "--config", str(config)],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.stderr,
                                     text=True, encoding="utf-8", env=env, creationflags=subprocess.CREATE_NO_WINDOW)
        self.reader = threading.Thread(target=self._read, daemon=True)
        self.reader.start()
        self.sequence = 0
        self.requests = (root / f"actor-{ordinal}-requests.jsonl").open("w", encoding="utf-8")
        self.responses = (root / f"actor-{ordinal}-responses.jsonl").open("w", encoding="utf-8")

    def _read(self):
        for line in self.proc.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def rpc(self, method: str, params: dict):
        self.sequence += 1
        wire = json.dumps({"jsonrpc": "2.0", "id": self.sequence, "method": method, "params": params}, separators=(",", ":"))
        self.requests.write(wire + "\n")
        self.requests.flush()
        self.proc.stdin.write(wire + "\n")
        self.proc.stdin.flush()
        reply = self.lines.get(timeout=30)
        assert reply is not None, f"actor {self.ordinal} exited before RPC response ({self.proc.poll()})"
        self.responses.write(reply)
        self.responses.flush()
        value = json.loads(reply)
        assert value["id"] == self.sequence, value
        assert "error" not in value, value
        return value["result"]

    def workspace(self, command: dict):
        return self.rpc("workspace_command", command)

    def submit(self, command: dict):
        return self.workspace({"queue_submit": {"command": command, "now_ms": int(time.time() * 1000)}})

    def wait(self, request_id: str):
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            value = self.workspace({"queue_get": {"request_id": request_id}})
            if value["state"] in ("completed", "needs_manual", "cancelled", "interrupted", "awaiting_retry"):
                return value
            assert self.proc.poll() is None, "worker process exited while waiting"
            time.sleep(.02)
        raise TimeoutError("bounded job completion wait expired")

    def close(self):
        self.proc.stdin.close()
        try:
            code = self.proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            code = self.proc.wait(timeout=5)
            save(self.root / f"actor-{self.ordinal}-forced-termination.json", {"actual_exit": code})
            raise
        finally:
            self.reader.join(timeout=5)
            self.stderr.close()
            self.requests.close()
            self.responses.close()
            save(self.root / f"actor-{self.ordinal}-exit.json", {"pid": self.proc.pid, "actual_exit": self.proc.returncode,
                                                               "reader_joined": not self.reader.is_alive()})
        assert code == 0 and not self.reader.is_alive(), code


def snapshot(db: Path) -> dict:
    with sqlite3.connect(db.resolve().as_uri() + "?mode=ro", uri=True) as conn:
        conn.row_factory = sqlite3.Row
        tables = ("processing_jobs", "tasks", "task_dispatch", "dispatch_attempt_audit", "checkpoints", "raw_responses", "materials", "material_media")
        counts = {name: conn.execute(f"SELECT COUNT(*) FROM {name}").fetchone()[0] for name in tables}
        raws = [{"task_id": row[0], "hash": row[1], "actual_sha256": digest(row[2]), "bytes": len(row[2])}
                for row in conn.execute("SELECT task_id,hash,bytes FROM raw_responses ORDER BY task_id")]
        assert all(row["hash"] == row["actual_sha256"] for row in raws)
        return {"counts": counts, "raw_responses": raws,
                "audit": [dict(row) for row in conn.execute("SELECT * FROM dispatch_attempt_audit ORDER BY task_id,ordinal")],
                "checkpoints": [dict(row) for row in conn.execute("SELECT * FROM checkpoints ORDER BY task_id,ordinal")],
                "jobs": [dict(row) for row in conn.execute("SELECT request_id,state,stage,revision,generation,cancel_requested FROM processing_jobs ORDER BY enqueue_seq")],
                "assets": [json.loads(row[0]) for row in conn.execute("SELECT json FROM material_media")],
                "completion_receipts": [{"request_id": row[0], "result": json.loads(row[1]) if row[1] is not None else None}
                                        for row in conn.execute("SELECT request_id,result FROM processing_commands ORDER BY request_id")]}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, required=True)
    parser.add_argument("--run-dir", type=Path, required=True)
    args = parser.parse_args()
    repo, root = args.repo.resolve(), args.run_dir.resolve()
    root.mkdir(parents=True, exist_ok=False)
    binary = repo / "target/geek-final-integration-20261019-01/headless-2c5e7a2e/linewise-headless.exe"
    tools = repo / "target/geek-final-integration-20261019-01/windows-2c5e7a2e/unpacked/tools"
    inputs = [Path(__file__).resolve(), binary, tools / "ffmpeg.exe", tools / "ffprobe.exe",
              repo / "crates/linewise-bootstrap/tests/audio_media_completion.rs"]
    before = [identity(path) for path in inputs]
    save(root / "inputs-before.json", before)
    peer = Peer()
    server = threading.Thread(target=peer.serve_forever, daemon=True)
    server.start()
    actor = None
    result = {"fixed_commit": "2c5e7a2e", "status": "started", "models_run": 0,
              "external_requests": 0, "user_data_used": False, "started_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
    try:
        base = f"http://127.0.0.1:{peer.server_port}"
        config = {"profiles": [{"id": name, "endpoint": base + f"/{name}/chat/completions",
                                  "model": "declared-" + name, "credential_ref": "LINEWISE_MEDIA_SYNTHETIC_KEY", "timeout_ms": 10000}
                                 for name in ("primary", "independent")],
                  "routes": {op: "independent" if op == "verify_equivalence" else "primary" for op in TEXT_REPLIES},
                  "speech": {"schema_version": 1, "profiles": [{"id": "file-asr", "provider_id": "openai", "model": "whisper-1",
                               "endpoint": base + "/v1/audio/transcriptions", "credential_refs": {"api_key": "LINEWISE_MEDIA_SYNTHETIC_KEY"}, "options": {}}],
                             "routes": {"file_asr": {"kind": "cloud", "profile_id": "file-asr"}, "dictation_asr": {"kind": "disabled"}}}}
        config_path = root / "declared-services.json"
        save(config_path, config)
        source = root / "synthetic-nonzero.wav"
        with wave.open(str(source), "wb") as writer:
            writer.setparams((1, 2, 16000, 16000, "NONE", "not compressed"))
            writer.writeframes(struct.pack("<h", 1200) * 16000)
        source_identity = identity(source)
        import_id, prepare_id = request_uuid7(), request_uuid7()
        import_command = {"audio_source": {"request": {"idempotency_key": import_id, "pcm_path": str(source), "language": "en"},
                                          "config": {"executable": "", "ffmpeg": str(tools / "ffmpeg.exe"), "ffprobe_path": str(tools / "ffprobe.exe"),
                                                     "model_dir": "", "model": "", "job_root": str(root / "jobs")}}}
        save(root / "allocated-intents.json", {"import": import_command, "prepare_request_id": prepare_id, "source": source_identity})
        db = root / "private.sqlite"
        actor = Actor(binary, db, config_path, root, 1)
        actor.submit(import_command)
        imported = actor.wait(import_id)
        save(root / "import-terminal.json", imported)
        assert imported["state"] == "completed", imported
        material = imported["result"]["material_id"]
        initial = snapshot(db)
        save(root / "import-sqlite.json", initial)
        assets = initial["assets"][0]
        raw = Path(assets["raw_audio_path"])
        clean = Path(assets["clean_audio_path"])
        raw_bytes, clean_bytes = raw.read_bytes(), clean.read_bytes()
        shape, raw_samples = wav_samples(raw_bytes)
        assert shape == (1, 2, 16000, 16000)
        assert raw_samples == wav_samples(clean_bytes)[1]
        assert assets["contract"]["mute_spans"]["spans"] == []
        assert initial["counts"]["raw_responses"] == 2 and len(peer.calls) == 2
        assert peer.calls[0]["response_sha256"] in [row["hash"] for row in initial["raw_responses"]]
        print("IMPORT completed: actual ASR HTTP adapter + grouping + automatic raw/clean assets", flush=True)

        raw.write_bytes(b"controlled private invalid WAV media-tail fixture")
        prepare_command = {"prepare": {"request": {"request_id": prepare_id, "material_id": material, "target_language": "zh"}}}
        actor.submit(prepare_command)
        failed = actor.wait(prepare_id)
        course = actor.workspace({"course": {"material_id": material}})
        failed_db = snapshot(db)
        save(root / "prepare-media-failure.json", {"job": failed, "course": course, "database": failed_db, "calls": peer.calls})
        assert failed["state"] == "needs_manual" and failed["failure"]["code"] == "media.preparation_failed", failed
        assert course["sentences"][0]["translation"] == "Hello translation."
        assert course["sentences"][0]["clean_text"] == "we can hear this.", course
        assert len(peer.calls) == 5 and failed_db["counts"]["raw_responses"] == 5
        assert next(row for row in failed_db["completion_receipts"] if row["request_id"] == prepare_id)["result"] is None
        calls_before_resume = list(peer.calls)
        actor.close()
        actor = None
        raw.write_bytes(raw_bytes)
        print("PREPARE controlled media-tail failure: transcript/translation/raw replies retained; actor 1 exited", flush=True)

        actor = Actor(binary, db, config_path, root, 2)
        current = actor.workspace({"queue_get": {"request_id": prepare_id}})
        actor.workspace({"queue_resume": {"request_id": prepare_id, "expected_revision": current["revision"]}})
        resumed = actor.wait(prepare_id)
        restored = snapshot(db)
        final_assets = restored["assets"][0]
        final_raw = Path(final_assets["raw_audio_path"]).read_bytes()
        final_clean = Path(final_assets["clean_audio_path"]).read_bytes()
        final_shape, final_samples = wav_samples(final_clean)
        spans = final_assets["contract"]["mute_spans"]["spans"]
        assert resumed["state"] == "completed", resumed
        assert final_raw == raw_bytes and final_shape == shape
        assert final_assets["contract"]["source_pcm_samples"] == final_assets["contract"]["rendered_pcm_samples"] == 16000
        assert spans and final_assets["rendered_sha256"] == digest(final_clean)
        assert digest(final_clean) != digest(clean_bytes)
        for span in spans:
            assert span["reason"] == "filler"
            assert all(value == 0 for value in final_samples[span["start_ms"] * 16:span["end_ms"] * 16])
        assert final_samples[12800] == 1200 and final_samples[15200] == 1200
        assert restored["raw_responses"] == failed_db["raw_responses"]
        assert restored["audit"] == failed_db["audit"] and peer.calls == calls_before_resume
        save(root / "resumed-media.json", {"job": resumed, "assets": final_assets, "database": restored,
                                          "raw_identity": identity(Path(final_assets["raw_audio_path"])),
                                          "clean_identity": identity(Path(final_assets["clean_audio_path"])),
                                          "pcm_shape": final_shape, "mute_spans_all_zero": True, "retained_tail_nonzero": True})
        actor.close()
        actor = None
        print("RESUME completed in new process: only media tail rebuilt; 16000 samples; grounded filler mute verified", flush=True)

        actor = Actor(binary, db, config_path, root, 3)
        replay_import = actor.submit(import_command)
        replay_prepare = actor.submit(prepare_command)
        replay_db = snapshot(db)
        assert replay_import["state"] == replay_prepare["state"] == "completed"
        assert replay_import["result"] == imported["result"] and replay_prepare["result"] == resumed["result"]
        assert peer.calls == calls_before_resume and replay_db["raw_responses"] == restored["raw_responses"]
        assert replay_db["audit"] == restored["audit"] and replay_db["counts"] == restored["counts"]
        save(root / "same-uuid-process-replay.json", {"import": replay_import, "prepare": replay_prepare, "database": replay_db, "call_count": len(peer.calls)})
        actor.close()
        actor = None
        assert not peer.errors, peer.errors
        result.update(status="passed", import_request_id=import_id, prepare_request_id=prepare_id, material_id=material,
                      total_http_calls=len(peer.calls), operation_counts={op: sum(call["operation"] == op for call in peer.calls) for op in ["file_asr", *TEXT_REPLIES]},
                      calls_after_failure=len(calls_before_resume), calls_after_resume=len(peer.calls), calls_after_replay=len(peer.calls),
                      same_uuid_receipts_replayed=True, pcm_samples=16000, source_identity=source_identity,
                      source_unchanged=identity(source) == source_identity, supplied_provider_bytes_saved_before_parsing=True)
        print("REPLAY completed in third process: same original UUIDs, HTTP still 5 total", flush=True)
        return 0
    except Exception:
        result.update(status="failed", error=traceback.format_exc())
        print(result["error"], flush=True)
        return 1
    finally:
        if actor is not None:
            try:
                actor.close()
            except Exception:
                result["cleanup_error"] = traceback.format_exc()
        peer.shutdown()
        peer.server_close()
        server.join(timeout=5)
        save(root / "http-receipts.json", {"calls": peer.calls, "errors": peer.errors})
        after = [identity(path) for path in inputs]
        save(root / "inputs-after.json", after)
        result.update(inputs_unchanged=before == after, input_count=len(inputs), ended_utc=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()))
        save(root / "result.json", result)


if __name__ == "__main__":
    raise SystemExit(main())
