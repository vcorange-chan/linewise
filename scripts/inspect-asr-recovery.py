"""Developer-only, read-only SQLite evidence for native ASR recovery runs.

This script is not shipped or invoked by the client. In live mode it reads WAL
through SQLite mode=ro; immutable=1 would silently miss committed live receipts.
"""
from __future__ import annotations

import argparse
from contextlib import closing
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import sqlite3
import time


def digest(value: bytes) -> str:
    return hashlib.sha256(value).hexdigest()


def checked_json(value: bytes, declared: str) -> dict:
    if digest(value) != declared:
        raise ValueError("Stored evidence checksum does not match its bytes")
    return json.loads(value)


def snapshot(root: Path) -> dict:
    database = root / "linewise.sqlite"
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True,
                                 timeout=0.25)) as connection:
        connection.row_factory = sqlite3.Row
        connection.execute("PRAGMA query_only=ON")
        connection.execute("BEGIN")
        version = connection.execute("PRAGMA user_version").fetchone()[0]
        if version != 20:
            raise ValueError(f"Only isolated schema20 is supported, got {version}")
        jobs = []
        for row in connection.execute("SELECT request_id,state,stage,revision,"
                                      "generation,cancel_requested,command,failure "
                                      "FROM processing_jobs ORDER BY enqueue_seq"):
            item = dict(row)
            command = item.pop("command")
            item["command_sha256"] = digest(command)
            item["failure"] = json.loads(item["failure"]) if item["failure"] else None
            jobs.append(item)
        plans = []
        for row in connection.execute("SELECT * FROM asr_plans ORDER BY request_id"):
            item = dict(row)
            item["plan"] = checked_json(item["plan"], item["plan_hash"])
            item["manifest"] = (checked_json(item["manifest"], item["manifest_hash"])
                                if item["manifest"] is not None else None)
            chunks = []
            for chunk in connection.execute("SELECT * FROM asr_chunks WHERE "
                                            "plan_id=? ORDER BY chunk_index",
                                            (item["plan_id"],)):
                chunk = dict(chunk)
                chunk["receipt"] = checked_json(chunk["receipt"], chunk["receipt_hash"])
                raw = chunk.pop("raw")
                if digest(raw) != chunk["raw_hash"]:
                    raise ValueError("ASR raw bytes do not match their stored checksum")
                chunk["raw_len"] = len(raw)
                chunks.append(chunk)
            item["chunks"] = chunks
            plans.append(item)
        stages = []
        for row in connection.execute("SELECT request_id,stage_id,attempt,generation,"
                                      "state,revision,record,record_hash,output_path "
                                      "FROM native_stages ORDER BY request_id,attempt"):
            item = dict(row)
            item["record"] = checked_json(item["record"], item["record_hash"])
            stages.append(item)
        bindings = []
        for row in connection.execute("SELECT * FROM native_execution_processes "
                                      "ORDER BY request_id,attempt"):
            item = dict(row)
            item["binding"] = checked_json(item["binding"], item["binding_hash"])
            bindings.append(item)
        deaths = []
        for row in connection.execute("SELECT * FROM native_process_deaths "
                                      "ORDER BY request_id,attempt"):
            item = dict(row)
            item["receipt"] = checked_json(item["receipt"], item["receipt_hash"])
            deaths.append(item)
        counts = {table: connection.execute(f"SELECT count(*) FROM {table}").fetchone()[0]
                  for table in ("processing_jobs", "materials", "sentences", "tasks",
                                "task_dispatch", "dispatch_attempt_audit", "raw_responses",
                                "native_stages", "asr_plans", "asr_chunks")}
        return {"observed_at": datetime.now(timezone.utc).isoformat(),
                "root": str(root), "user_version": version, "jobs": jobs,
                "plans": plans, "native_stages": stages, "bindings": bindings,
                "deaths": deaths, "counts": counts}


def active_prefix(value: dict, coordinator_pid: int) -> str | None:
    """Observe a committed prefix with further work; never create stop authority."""
    if len(value["jobs"]) != 1 or len(value["plans"]) != 1:
        return None
    job, stored = value["jobs"][0], value["plans"][0]
    plan = stored["plan"]
    if (job["request_id"] != stored["request_id"]
            or job["state"] not in ("active", "restoring")
            or job["cancel_requested"]
            or stored["manifest"] is not None
            or not 1 <= stored["next_index"] < (
                plan["total_frames"] + plan["chunk_frames"] - 1) // plan["chunk_frames"]
            or stored["revision"] != stored["next_index"]
            or stored["next_frame"] != stored["next_index"] * plan["chunk_frames"]):
        return None
    prefix = stored["chunks"][:stored["next_index"]]
    if len(prefix) != stored["next_index"] or any(
            c["chunk_index"] != i or c["accepted"] != 1
            for i, c in enumerate(prefix)):
        return None
    for binding in value["bindings"]:
        if (binding["request_id"] == job["request_id"]
                and binding["binding"]["coordinator"]["pid"] == coordinator_pid
                and any(s["request_id"] == job["request_id"]
                        and s["stage_id"] == binding["stage_id"]
                        and s["attempt"] == binding["attempt"]
                        and s["state"] == "running"
                        and s["record"]["request"]["operation"]["kind"] == "transcribe"
                        for s in value["native_stages"])):
            return job["request_id"]
    return None


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--wait-prefix-pid", type=int)
    parser.add_argument("--timeout", type=float, default=120)
    arguments = parser.parse_args()
    root = arguments.root.resolve(strict=True)
    if (root.parent.name != "target"
            or not root.name.startswith(("windows-gpu-offline-recovery-",
                                         "windows-gpu-offline-import-"))
            or not (root.parent.parent / "Cargo.toml").is_file()):
        raise ValueError("Use an isolated checkout target GPU validation root")
    output = arguments.output.resolve()
    if not output.is_relative_to(root.parent) or output.exists():
        raise ValueError("Use a fresh output file inside this checkout target")
    until = time.monotonic() + arguments.timeout
    while True:
        try:
            value = snapshot(root)
            if arguments.wait_prefix_pid is None:
                break
            request_id = active_prefix(value, arguments.wait_prefix_pid)
            if request_id is not None:
                value["prefix_observed_for"] = request_id
                break
        except sqlite3.OperationalError:
            if arguments.wait_prefix_pid is None:
                raise
        if time.monotonic() >= until:
            raise TimeoutError("No committed active prefix observed; no action was sent")
        time.sleep(0.075)
    with output.open("x", encoding="utf-8", newline="\n") as destination:
        json.dump(value, destination, ensure_ascii=False, indent=2)
        destination.write("\n")
    print(json.dumps({"output": str(output), "counts": value["counts"],
                      "jobs": value["jobs"], "prefix_observed_for":
                      value.get("prefix_observed_for")}, ensure_ascii=False))


if __name__ == "__main__":
    main()
