"""Offline evidence comparator. No DB access, control messages or model execution.

Usage: python -B scripts/verify-asr-recovery.py --run-root target/... --output target/.../verification.json
Exit codes: 0 passed (ASR recovery protocol only), 2 failed, 3 pending.
Inputs are developer observer JSON plus the retained original chunk files. Hashes
of decoded Rust structs are reconstructed in their recorded field order; raw
chunk hashes are independently checked against the exact retained file bytes.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re


PHASES = ("cancel-first", "cancel-reopen", "crash-first", "crash-resume")
PLAN_FIELDS = ("version", "request_id", "parent_task_id", "parent_request_hash",
               "source_pcm_hash", "model_hash", "engine_recipe_hash", "language",
               "sample_rate", "channels", "total_frames", "chunk_frames", "context_policy")


class InvalidEvidence(ValueError):
    pass


class PendingEvidence(ValueError):
    pass


def require(condition, message):
    if not condition:
        raise InvalidEvidence(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def encoded(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def hashed(value, declared, label):
    require(isinstance(declared, str) and re.fullmatch("[0-9a-f]{64}", declared),
            f"{label}: missing SHA256")
    require(digest(encoded(value)) == declared, f"{label}: JSON checksum mismatch")


def load(path):
    if not path.is_file():
        raise PendingEvidence(f"Missing evidence: {path}")
    try:
        return json.loads(path.read_text(encoding="utf-8-sig"))
    except (ValueError, UnicodeError) as error:
        raise InvalidEvidence(f"Invalid JSON: {path}: {error}") from error


def resolved(path):
    # Rust canonicalize uses Windows verbatim paths; GUI/observer roots usually
    # use ordinary drive paths. Compare the same filesystem identity.
    value = str(path)
    if value.startswith("\\\\?\\UNC\\"):
        value = "\\\\" + value[8:]
    elif value.startswith("\\\\?\\"):
        value = value[4:]
    return Path(value).resolve()


def inside(path, root):
    value = resolved(path)
    require(value.is_relative_to(resolved(root)), f"Evidence path escapes private root: {path}")
    return value


def single(items, label):
    require(len(items) == 1, f"{label}: expected one, found {len(items)}")
    return items[0]


def slot(value):
    return value["request_id"], value["stage_id"], value["attempt"]


def stage_for(snapshot, key):
    row = single([s for s in snapshot["native_stages"] if slot(s) == slot(key)], "native stage")
    require(row["record"]["key"] == key, "Native receipt key changed within its stage")
    return row


def binding_for(snapshot, key):
    return single([b for b in snapshot["bindings"] if slot(b) == slot(key)], "process binding")


def stopped(snapshot):
    for row in snapshot["native_stages"]:
        record = row["record"]
        require(row["state"] == "stopped" and record["state"] == "stopped"
                and record.get("stop") == {"key": record["key"]},
                "Native stage lacks matching Stopped/stop receipt; slot release unproven")


def raw_member(data, wanted):
    """Return exact top-level JSON member bytes, retaining response number formatting."""
    text = data.decode("utf-8")
    decoder = json.JSONDecoder()
    position = 1
    while position < len(text):
        while text[position].isspace() or text[position] == ",":
            position += 1
        if text[position] == "}":
            break
        key, position = decoder.raw_decode(text, position)
        while text[position].isspace():
            position += 1
        require(text[position] == ":", "Invalid raw JSON member")
        position += 1
        while text[position].isspace():
            position += 1
        start = position
        _, position = decoder.raw_decode(text, position)
        if key == wanted:
            return text[start:position].encode("utf-8")
    raise InvalidEvidence(f"Raw chunk lacks {wanted}")


def final_file(snapshot, chunk, root):
    receipt = chunk["receipt"]
    row = stage_for(snapshot, receipt["execution"])
    path = inside(Path(row["output_path"]).parent / f"chunk-{chunk['chunk_index']:06}.json", root)
    if not path.is_file():
        raise PendingEvidence(f"Retained raw final missing: {path}")
    data = path.read_bytes()
    require(len(data) == chunk["raw_len"] and digest(data) == chunk["raw_hash"],
            f"Retained chunk bytes changed: {path}")
    wire = json.loads(data)
    require(wire["version"] == 2 and wire["complete"] is True
            and wire["plan_id"] == receipt["plan_id"]
            and wire["execution"] == receipt["execution"]
            and wire["window"] == receipt["window"], "Raw final identity/window mismatch")
    require(digest(raw_member(data, "response")) == wire["response_sha256"],
            "Raw response checksum mismatch")
    binding_for(snapshot, receipt["execution"])
    return path


def validate_snapshot(value, root):
    require(value["user_version"] == 20 and resolved(value["root"]) == resolved(root),
            "Snapshot must describe its original schema20 private root")
    job = single(value["jobs"], "processing job")
    stored = single(value["plans"], "ASR plan")
    plan = stored["plan"]
    require(tuple(plan) == PLAN_FIELDS, "Unexpected ASR plan fields/order")
    hashed(plan, stored["plan_hash"], "plan")
    require(stored["plan_id"] == stored["plan_hash"] and plan["version"] == 1
            and stored["request_id"] == plan["request_id"] == job["request_id"]
            and stored["parent_task_id"] == plan["parent_task_id"]
            and plan["language"] == "en" and plan["context_policy"] == "independent"
            and plan["channels"] == 1 and plan["sample_rate"] == 16000
            and plan["chunk_frames"] == plan["sample_rate"] * 30
            and plan["total_frames"] > plan["chunk_frames"], "ASR plan identity/recipe mismatch")
    require(re.fullmatch("[0-9a-f]{64}", job["command_sha256"]), "Missing command SHA")
    for field in ("parent_task_id", "parent_request_hash", "source_pcm_hash",
                  "model_hash", "engine_recipe_hash"):
        require(re.fullmatch("[0-9a-f]{64}", plan[field]), f"Invalid plan {field}")
    count = (plan["total_frames"] + plan["chunk_frames"] - 1) // plan["chunk_frames"]
    n = stored["next_index"]
    require(0 <= n <= count and stored["revision"] == n
            and stored["next_frame"] == min(n * plan["chunk_frames"], plan["total_frames"]),
            "Invalid committed cursor")
    previous = stored["plan_id"]
    require(len(stored["chunks"]) >= n and len(stored["chunks"]) <= min(n + 1, count),
            "Missing accepted chunks or invalid pending suffix")
    for index, chunk in enumerate(stored["chunks"]):
        receipt = chunk["receipt"]
        hashed(receipt, chunk["receipt_hash"], "chunk receipt")
        window = {"index": index, "start_frame": index * plan["chunk_frames"],
                  "end_frame": min((index + 1) * plan["chunk_frames"], plan["total_frames"])}
        require(chunk["plan_id"] == receipt["plan_id"] == stored["plan_id"]
                and chunk["chunk_index"] == index and receipt["window"] == window
                and receipt["previous_chain_hash"] == previous
                and receipt["raw_hash"] == chunk["raw_hash"]
                and 0 < receipt["raw_len"] == chunk["raw_len"] <= 16 * 1024 * 1024
                and receipt["execution"]["request_id"] == job["request_id"]
                and chunk["accepted"] == (1 if index < n else 0),
                "Chunk gap, invalid acceptance, raw identity or previous link")
        expected = digest(encoded([stored["plan_id"], window, previous,
                                   chunk["raw_hash"], chunk["raw_len"]]))
        require(receipt["chain_hash"] == expected, "Invalid receipt chain hash")
        final_file(value, chunk, root)
        if index < n:
            previous = expected
    require(stored["chain_hash"] == previous, "Cursor chain head differs from accepted prefix")
    manifest = stored["manifest"]
    if manifest is not None:
        hashed(manifest, stored["manifest_hash"], "manifest")
        require(n == count and manifest == {"version": 1, "plan_id": stored["plan_id"],
                "chunk_count": count, "total_frames": plan["total_frames"], "chain_hash": previous},
                "Manifest does not cover the entire committed chain")
    else:
        require(stored["manifest_hash"] is None, "Manifest checksum without manifest")
    for row in value["native_stages"]:
        hashed(row["record"], row["record_hash"], "native stage")
        record = row["record"]
        hashed(record["request"]["operation"], record["request"]["request_hash"], "native operation")
        require(record["key"]["request_id"] == job["request_id"]
                and record["key"]["stage_id"] == record["request"]["stage_id"]
                and record["key"]["request_hash"] == record["request"]["request_hash"],
                "Native operation/key identity mismatch")
        require(slot(record["key"]) == slot(row) and record["key"]["generation"] == row["generation"]
                and record["state"] == row["state"] and record["revision"] == row["revision"]
                and record["output_path"] == row["output_path"], "Native row/record identity mismatch")
        require((row["state"] == "stopped") == (record.get("stop") is not None),
                "Native stop receipt/state mismatch")
        if record.get("stop") is not None:
            require(record["stop"] == {"key": record["key"]}, "Stop receipt key mismatch")
        if record["request"]["operation"]["kind"] == "transcribe":
            operation = record["request"]["operation"]
            require(operation["pcm"]["sha256"] == plan["source_pcm_hash"]
                    and operation["model"]["sha256"] == plan["model_hash"]
                    and operation["language"] == plan["language"], "Native input changed from ASR plan")
    for row in value["bindings"]:
        hashed(row["binding"], row["binding_hash"], "process binding")
        domain = row["binding"]
        require(domain["coordinator"]["platform"] == domain["runner"]["platform"] == "windows"
                and domain["coordinator"]["boot_identity"] == domain["runner"]["boot_identity"],
                "Invalid Windows process domain")
        for process in domain.values():
            require(process["pid"] > 0 and process["boot_identity"]
                    and re.fullmatch("filetime:[0-9a-f]{16}", process["start_token"]),
                    "Missing exact process incarnation")
    for row in value["deaths"]:
        hashed(row["receipt"], row["receipt_hash"], "death receipt")
        receipt = row["receipt"]
        require(slot(receipt["key"]) == slot(row), "Death row/key mismatch")
        require(receipt["processes"] == binding_for(value, receipt["key"])["binding"]
                and receipt["verified_by"]["term"] > receipt["key"]["worker"]["term"]
                and stage_for(value, receipt["key"])["state"] == "stopped",
                "Death audit does not prove the exact bound stopped execution")
    return job, stored


def preserve(before, after):
    old_job, old_plan = before["jobs"][0], before["plans"][0]
    new_job, new_plan = after["jobs"][0], after["plans"][0]
    require((old_job["request_id"], old_job["command_sha256"]) ==
            (new_job["request_id"], new_job["command_sha256"]), "Original UUID/command SHA changed")
    for name in ("plan_id", "plan_hash", "parent_task_id", "plan"):
        require(old_plan[name] == new_plan[name], f"Immutable {name} changed")
    require(new_plan["next_index"] >= old_plan["next_index"], "Committed prefix moved backwards")
    # Pending raw is also immutable; acceptance may advance on a later snapshot.
    for index, old in enumerate(old_plan["chunks"]):
        require(index < len(new_plan["chunks"]), "Durable raw disappeared")
        new = new_plan["chunks"][index]
        for name in ("plan_id", "chunk_index", "receipt", "receipt_hash", "raw_hash", "raw_len"):
            require(new[name] == old[name], f"Original durable chunk {index} {name} changed")
        require(new["accepted"] >= old["accepted"], "Accepted prefix was revoked")


def action(report, name, request_id):
    entries = [q for q in report.get("queries", []) if f"queue_{name}" in q["command"]]
    entry = single(entries, f"actual {name} query")
    require(entry["command"][f"queue_{name}"]["request_id"] == request_id
            and "response" in entry and "error" not in entry, "Original action did not complete")


def closed(report):
    require(report["status"] == "passed" and report.get("native_close_completed") is True
            and report.get("app_exit_response") == "exit" and not report["errors"],
            "GUI did not normally close native owner")
    require(report.get("full_course_acceptance_claimed") is False,
            "Recovery proof must not sign full course quality")


def same_inputs(first, reopened):
    require(first["inputs"] == reopened["inputs"]
            and first["selected_source"] == reopened["selected_source"]
            and reopened["new_import_count"] == 0, "Reopen replaced input or admitted a new task")


class Verifier:
    def __init__(self, run_root):
        self.run = run_root.resolve()
        self.inputs = {}
        self.checks = []

    def read(self, path):
        value = load(path)
        self.inputs[str(path)] = digest(path.read_bytes())
        return value

    def section(self, name, callback):
        try:
            detail = callback()
            self.checks.append({"check": name, "status": "passed", "detail": detail})
        except PendingEvidence as error:
            self.checks.append({"check": name, "status": "pending", "reason": str(error)})
        except (InvalidEvidence, KeyError, TypeError, IndexError, ValueError, OSError) as error:
            self.checks.append({"check": name, "status": "failed", "reason": str(error)})

    def outer(self):
        execution = self.read(self.run / "execution.json")
        phases = execution["phases"]
        require(execution["build_exit"] == 0 and execution["formal_workspace_opened"] is False
                and execution["installer_executed"] is False
                and execution["cloud_credentials_loaded"] is False, "Invalid isolated outer execution")
        if len(phases) < 4:
            raise PendingEvidence(f"Only {len(phases)}/4 phases executed; {execution.get('error')}")
        require([p["phase"] for p in phases] == list(PHASES)
                and execution["actual_exit"] == 0 and not execution.get("error"),
                "Outer phases failed or are out of order")
        for phase in phases:
            require(not phase["timed_out"], "Outer phase timed out")
            if phase["phase"] == "crash-first":
                require(phase["external_kill_expected"] and phase["external_kill_performed"],
                        "No actual external crash")
            else:
                require(phase["actual_exit"] == 0 and not phase["external_kill_performed"],
                        "A normal GUI phase did not exit zero")
        return {"production_commit": execution["production_source_commit"],
                "zip_sha256": execution["zip_sha256"], "phases": phases}

    def scenario(self, kind):
        execution = self.read(self.run / "execution.json")
        root = resolved(execution[f"{kind}_workspace"])
        require(root.parent == self.run.parent and root.name.startswith("windows-gpu-offline-recovery-"),
                "Scenario root is not this checkout's isolated target")
        first, last = (("cancel-first", "cancel-reopen") if kind == "cancel"
                       else ("crash-first", "crash-resume"))
        prefix = self.read(self.run / f"{first}-prefix.json")
        after = self.read(self.run / f"{first}-after.json")
        final = self.read(self.run / f"{last}-after.json")
        proof = self.read(root / "proof.json")
        require(resolved(proof["root"]) == root, "GUI proof root changed")
        initial, reopened = proof[first], proof[last]
        for snapshot in (prefix, after, final):
            validate_snapshot(snapshot, root)
        request_id = prefix["jobs"][0]["request_id"]
        require(prefix["prefix_observed_for"] == request_id == initial["job_id"] == reopened["job_id"],
                "Control/GUI/snapshot original UUID mismatch")
        plan = prefix["plans"][0]
        require(0 < plan["next_index"] < (plan["plan"]["total_frames"] +
                plan["plan"]["chunk_frames"] - 1) // plan["plan"]["chunk_frames"]
                and plan["manifest"] is None
                and prefix["jobs"][0]["state"] in ("active", "restoring")
                and not prefix["jobs"][0]["cancel_requested"],
                "Stop was not armed on an actual incomplete active committed prefix")
        require(initial["control"]["evidence"] == prefix
                and initial["control"]["request_id"] == request_id
                and initial["control"]["action"] == kind
                and initial["control_received_by_pid"] == initial["pid"],
                "Control not bound to the exact observed prefix/process")
        domains = [d for d in execution["process_domains"] if d["phase"] == first]
        observed = single(domains, "externally observed live domain")
        require(observed["request_id"] == request_id and observed["observed_running"] is True
                and observed["cursor"] == plan["next_index"]
                and observed["runner_parent"] == initial["pid"],
                "Missing actual live process-tree binding")
        domain = observed["processes"]
        require(domain["coordinator"]["pid"] == initial["pid"], "Wrong GUI process incarnation")
        old_binding = single([b for b in prefix["bindings"] if b["binding"] == domain
                              and b["request_id"] == request_id], "old exact binding")
        old_stage = single([s for s in prefix["native_stages"]
                            if slot(s) == slot(old_binding)], "old running ASR stage")
        old_key = old_stage["record"]["key"]
        require(old_stage["state"] == "running"
                and old_stage["record"]["request"]["operation"]["kind"] == "transcribe",
                "Live prefix was not in the bound ASR stage")
        preserve(prefix, after)
        preserve(after, final)
        require(initial["pid"] != reopened["pid"], "Reopen reused GUI process")
        same_inputs(initial, reopened)
        require(initial["inputs"]["model"]["sha256"] == plan["plan"]["model_hash"]
                and initial["selected_source"]["sha256"] == initial["inputs"]["audio"]["sha256"],
                "GUI selected model/audio does not match durable input identity")
        for name, report in ((first, initial), (last, reopened)):
            phase = single([p for p in execution["phases"] if p["phase"] == name], "outer phase")
            require(phase["pid"] == report["pid"], "Outer/GUI phase process IDs differ")
        closed(reopened)
        stopped(final)
        require(reopened["job_id"] == final["jobs"][0]["request_id"]
                and reopened["jobs_after"][0]["state"] == final["jobs"][0]["state"],
                "GUI/SQLite final state mismatch")
        for snapshot in (after, final):
            require(binding_for(snapshot, old_key) == old_binding, "Old process binding was replaced")
        if kind == "cancel":
            action(initial, "cancel", request_id)
            closed(initial)
            stopped(after)
            require(after["jobs"][0]["state"] == final["jobs"][0]["state"] == "cancelled"
                    and after["jobs"][0]["cancel_requested"]
                    and initial["cancellation_settled"] and reopened["cancellation_settled"]
                    and initial["resume_exposed"] is False and reopened["resume_exposed"] is False
                    and reopened["inference_requested"] is False, "Cancellation was not cold-terminal")
            for name in ("jobs", "plans", "native_stages", "bindings", "deaths", "counts"):
                require(after[name] == final[name], f"Cancelled cold reopen changed {name}")
            require(not any("queue_resume" in q["command"] for q in reopened.get("queries", [])),
                    "Cancelled task was resumed")
            return {"request_id": request_id, "retained_chunks": final["plans"][0]["next_index"],
                    "terminal": "cancelled", "all_native_stopped": True}
        require(initial["status"] == "awaiting_external_kill"
                and initial["ready_for_external_kill"] is True
                and initial.get("native_close_completed") is not True
                and initial.get("app_exit_response") is None
                and after["jobs"][0]["state"] in ("active", "restoring")
                and not after["jobs"][0]["cancel_requested"], "Crash was replaced by graceful cancellation")
        interrupted = reopened["interrupted_before_resume"]
        require(interrupted["request_id"] == request_id and interrupted["state"] == "interrupted"
                and interrupted["cancel_requested"] is False, "No cold Interrupted before Resume")
        action(reopened, "resume", request_id)
        death = single([d for d in final["deaths"] if slot(d) == slot(old_key)], "old death receipt")
        receipt = death["receipt"]
        require(receipt["key"] == old_key and receipt["processes"] == domain
                and receipt["verified_by"]["term"] > old_key["worker"]["term"],
                "Death receipt is not bound to the old exact domain")
        require(stage_for(final, old_key)["state"] == "stopped", "Old native attempt not stopped")
        stored = final["plans"][0]
        require(stored["manifest"] is not None, "Resumed ASR has no complete committed manifest")
        state = final["jobs"][0]["state"]
        require(state == "completed" or (state == "needs_manual" and final["jobs"][0]["stage"] != "asr"),
                "Recovery failed before complete ASR publication")
        require(reopened["course_completed"] == (state == "completed"), "NeedsManual was signed as completed")
        old_slots = {slot(s) for s in after["native_stages"]}
        new_stages = [s for s in final["native_stages"] if slot(s) not in old_slots
                      and s["record"]["request"]["operation"]["kind"] == "transcribe"]
        if not new_stages:
            raise PendingEvidence("No new ASR attempt: old finals may cover all work; suffix inference untested")
        new_stage = single(new_stages, "resumed ASR attempt")
        new_key = new_stage["record"]["key"]
        require(new_key["stage_id"] == old_key["stage_id"]
                and new_key["attempt"] > old_key["attempt"]
                and new_key["generation"] > old_key["generation"]
                and new_key["request_hash"] == old_key["request_hash"]
                and new_key["worker"]["term"] > old_key["worker"]["term"],
                "New attempt changed ASR identity or reused old authority")
        new_binding = binding_for(final, new_key)["binding"]
        require(new_binding["coordinator"]["pid"] == reopened["pid"]
                and new_binding["runner"] != domain["runner"]
                and receipt["verified_by"] == new_key["worker"], "Resume lacks a new process/worker authority")
        chunks = stored["chunks"]
        new_indexes = [i for i, c in enumerate(chunks) if c["receipt"]["execution"] == new_key]
        if not new_indexes:
            raise PendingEvidence("New attempt published no suffix; inference continuation untested")
        resumed_at = new_indexes[0]
        require(resumed_at >= after["plans"][0]["next_index"]
                and new_indexes == list(range(resumed_at, len(chunks))),
                "New attempt reran committed prefix or published a noncontiguous suffix")
        for chunk in chunks[:resumed_at]:
            key = chunk["receipt"]["execution"]
            require(slot(key) in old_slots and stage_for(final, key)["state"] == "stopped",
                    "Expanded prefix did not come from a stopped original attempt")
            binding_for(final, key)
        # Read all current finals in the new attempt, including any unjournaled
        # file: a new duplicate prefix must not hide behind unchanged DB receipts.
        directory = inside(Path(new_stage["output_path"]).parent, root)
        actual = sorted(int(p.stem.split("-")[1]) for p in directory.glob("chunk-*.json"))
        require(actual == new_indexes, "New attempt produced extra/duplicate prefix finals")
        return {"request_id": request_id, "observed_prefix": plan["next_index"],
                "prefix_after_kill": after["plans"][0]["next_index"],
                "recovered_prefix": resumed_at, "new_suffix_indexes": new_indexes,
                "all_native_stopped": True, "downstream_state": state,
                "downstream_stage": final["jobs"][0]["stage"],
                "downstream_failure": final["jobs"][0]["failure"],
                "course_completed": state == "completed",
                "scope": "ASR protocol; no full-course quality acceptance"}

    def verify(self):
        self.section("outer_four_phases", self.outer)
        self.section("cancel_cold_terminal", lambda: self.scenario("cancel"))
        self.section("crash_same_uuid_suffix", lambda: self.scenario("crash"))
        statuses = {c["status"] for c in self.checks}
        status = "failed" if "failed" in statuses else "pending" if "pending" in statuses else "passed"
        return {"schema_version": 1, "observed_at": datetime.now(timezone.utc).isoformat(),
                "run_root": str(self.run), "status": status,
                "scope": "GPU ASR cancellation and crash-resume evidence comparison",
                "full_course_acceptance_claimed": False, "ctc_success_claimed": False,
                "hidden_unpublished_inference_claimed": False,
                "source_json_sha256": self.inputs, "checks": self.checks}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run-root", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    root = args.run_root.resolve(strict=True)
    require(root.parent.name == "target" and root.name.startswith("windows-gpu-offline-recovery-run-")
            and (root.parent.parent / "Cargo.toml").is_file(), "Use an isolated recovery run root")
    output = args.output.resolve()
    require(output.parent == root and output.suffix == ".json" and not output.exists(),
            "Use a fresh verification JSON directly inside the run root")
    result = Verifier(root).verify()
    with output.open("x", encoding="utf-8", newline="\n") as destination:
        json.dump(result, destination, ensure_ascii=False, indent=2)
        destination.write("\n")
    print(json.dumps({"status": result["status"], "output": str(output), "checks": result["checks"]},
                     ensure_ascii=False))
    return {"passed": 0, "failed": 2, "pending": 3}[result["status"]]


if __name__ == "__main__":
    raise SystemExit(main())
