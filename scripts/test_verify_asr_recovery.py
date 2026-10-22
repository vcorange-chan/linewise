"""Comparator behavior using retained files and realistic observer JSON; no model/DB."""
from __future__ import annotations

import copy
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location(
    "verifier", Path(__file__).with_name("verify-asr-recovery.py"))
verifier = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verifier)


def sha(value):
    return verifier.digest(value.encode())


def put(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2), encoding="utf-8")


def process(pid):
    return {"platform": "windows", "boot_identity": "nt-boot:test",
            "pid": pid, "start_token": f"filetime:{pid:016x}"}


class Evidence:
    def __init__(self, directory, expanded=False, needs_manual=True):
        self.target = Path(directory) / "target"
        self.run = self.target / "windows-gpu-offline-recovery-run-test"
        self.run.mkdir(parents=True)
        self.execution = {"build_exit": 0, "actual_exit": 0, "error": None,
                          "formal_workspace_opened": False, "installer_executed": False,
                          "cloud_credentials_loaded": False, "production_source_commit": "fixed",
                          "zip_sha256": sha("zip"), "phases": [], "process_domains": []}
        self.data = {}
        for kind in ("cancel", "crash"):
            root = self.target / f"windows-gpu-offline-recovery-{kind}-test"
            root.mkdir()
            self.execution[f"{kind}_workspace"] = str(root)
            self.scenario(kind, root, expanded, needs_manual)
        self.save()

    def key(self, kind, attempt):
        return {"request_id": f"019a0000-0000-7000-8000-00000000000{1 if kind == 'cancel' else 2}",
                "worker": {"owner_id": f"{kind}-worker-{attempt}", "term": attempt},
                "generation": attempt, "stage_id": sha(kind + "stage"), "attempt": attempt,
                "request_hash": sha(kind + "request"), "broker_session": f"broker-{attempt}"}

    def stage(self, root, key, plan, state):
        output = root / "speech" / f"attempt-{key['attempt']}" / "response.json"
        output.parent.mkdir(parents=True, exist_ok=True)
        request = {"stage_id": key["stage_id"], "operation": {"kind": "transcribe",
                   "pcm": {"path": str(root / "pcm.wav"), "sha256": plan["source_pcm_hash"], "byte_len": 10},
                   "model": {"path": str(root / "model.bin"), "sha256": plan["model_hash"], "byte_len": 10},
                   "language": "en"}, "request_hash": key["request_hash"]}
        key["request_hash"] = request["request_hash"] = verifier.digest(verifier.encoded(request["operation"]))
        record = {"key": key, "request": request, "output_path": str(output), "state": state,
                  "revision": 3 if state == "stopped" else 2, "cancel_requested": False,
                  "artifact": None, "stop": {"key": key} if state == "stopped" else None}
        return {"request_id": key["request_id"], "stage_id": key["stage_id"], "attempt": key["attempt"],
                "generation": key["generation"], "state": state, "revision": record["revision"],
                "record": record, "record_hash": verifier.digest(verifier.encoded(record)),
                "output_path": str(output)}

    def binding(self, key, gui):
        binding = {"coordinator": process(gui), "runner": process(gui + 10)}
        return {"request_id": key["request_id"], "stage_id": key["stage_id"], "attempt": key["attempt"],
                "binding": binding, "binding_hash": verifier.digest(verifier.encoded(binding))}

    def chunks(self, root, plan, keys):
        plan_id = verifier.digest(verifier.encoded(plan))
        previous, result = plan_id, []
        for index, key in enumerate(keys):
            window = {"index": index, "start_frame": index * 480000,
                      "end_frame": min((index + 1) * 480000, 1200000)}
            response = {"transcript": f"Real-shaped fixture chunk {index}.", "chunks": []}
            wire = {"version": 2, "plan_id": plan_id, "execution": key, "window": window,
                    "complete": True, "response_sha256": verifier.digest(verifier.encoded(response)),
                    "response": response}
            raw = verifier.encoded(wire)
            path = root / "speech" / f"attempt-{key['attempt']}" / f"chunk-{index:06}.json"
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(raw)
            raw_hash = verifier.digest(raw)
            chain = verifier.digest(verifier.encoded([plan_id, window, previous, raw_hash, len(raw)]))
            receipt = {"plan_id": plan_id, "execution": key, "window": window,
                       "previous_chain_hash": previous, "raw_hash": raw_hash,
                       "raw_len": len(raw), "chain_hash": chain}
            result.append({"plan_id": plan_id, "chunk_index": index, "receipt": receipt,
                           "receipt_hash": verifier.digest(verifier.encoded(receipt)),
                           "raw_hash": raw_hash, "raw_len": len(raw), "accepted": 1})
            previous = chain
        return result

    def snapshot(self, root, plan, chunks, n, state, stages, bindings, deaths=(), complete=False):
        plan_id = verifier.digest(verifier.encoded(plan))
        chain = chunks[n - 1]["receipt"]["chain_hash"] if n else plan_id
        manifest = ({"version": 1, "plan_id": plan_id, "chunk_count": 3,
                     "total_frames": 1200000, "chain_hash": chain} if complete else None)
        return {"observed_at": "test", "root": str(root), "user_version": 20,
                "jobs": [{"request_id": plan["request_id"], "state": state, "stage": "asr",
                          "revision": n, "generation": stages[-1]["generation"],
                          "cancel_requested": state == "cancelled", "command_sha256": sha("command"),
                          "failure": None}],
                "plans": [{"plan_id": plan_id, "request_id": plan["request_id"],
                           "parent_task_id": plan["parent_task_id"], "plan": plan, "plan_hash": plan_id,
                           "next_index": n, "next_frame": min(n * 480000, 1200000),
                           "chain_hash": chain, "revision": n, "manifest": manifest,
                           "manifest_hash": verifier.digest(verifier.encoded(manifest)) if manifest else None,
                           "chunks": copy.deepcopy(chunks)}],
                "native_stages": stages, "bindings": bindings, "deaths": list(deaths),
                "counts": {"processing_jobs": 1, "materials": int(complete), "sentences": 0,
                           "asr_chunks": len(chunks)}}

    def scenario(self, kind, root, expanded, needs_manual):
        old, new = self.key(kind, 1), self.key(kind, 2)
        plan = dict(zip(verifier.PLAN_FIELDS, [1, old["request_id"], sha("parent"), sha("parent-request"),
                    sha("pcm"), sha("model"), sha("recipe"), "en", 16000, 1, 1200000, 480000, "independent"]))
        old_running = self.stage(root, old, plan, "running")
        old_stopped = self.stage(root, old, plan, "stopped")
        new_stopped = self.stage(root, new, plan, "stopped")
        gui = 100 if kind == "cancel" else 200
        old_binding, new_binding = self.binding(old, gui), self.binding(new, gui + 1)
        recovered = 2 if expanded else 1
        chunks = self.chunks(root, plan, [old] * recovered + [new] * (3 - recovered))
        prefix = self.snapshot(root, plan, chunks[:1], 1, "active", [old_running], [old_binding])
        prefix["prefix_observed_for"] = old["request_id"]
        after = self.snapshot(root, plan, chunks[:1], 1, "cancelled" if kind == "cancel" else "active",
                              [old_stopped if kind == "cancel" else old_running], [old_binding])
        if kind == "cancel":
            final = copy.deepcopy(after)
        else:
            death = {"key": old, "processes": old_binding["binding"], "verified_by": new["worker"]}
            deaths = [{"request_id": old["request_id"], "stage_id": old["stage_id"], "attempt": 1,
                       "receipt": death, "receipt_hash": verifier.digest(verifier.encoded(death))}]
            final = self.snapshot(root, plan, chunks, 3, "needs_manual" if needs_manual else "completed",
                                  [old_stopped, new_stopped], [old_binding, new_binding], deaths, complete=True)
            final["jobs"][0]["stage"] = "prepare" if needs_manual else "complete"
            final["jobs"][0]["failure"] = {"code": "alignment_needed"} if needs_manual else None
        first, last = (("cancel-first", "cancel-reopen") if kind == "cancel"
                       else ("crash-first", "crash-resume"))
        inputs = {"model": {"sha256": sha("model")}, "audio": {"sha256": sha("audio")}}
        source = {"path": str(root / "imports" / "audio.wav"), "bytes": 10, "sha256": sha("audio")}
        initial = {"pid": gui, "job_id": old["request_id"], "inputs": inputs, "selected_source": source,
                   "status": "passed" if kind == "cancel" else "awaiting_external_kill",
                   "control": {"action": kind, "request_id": old["request_id"], "evidence": prefix},
                   "control_received_by_pid": gui, "errors": [], "full_course_acceptance_claimed": False,
                   "queries": [{"command": {"queue_cancel": {"request_id": old["request_id"]}},
                                "response": {}}] if kind == "cancel" else [],
                   "native_close_completed": kind == "cancel",
                   "app_exit_response": "exit" if kind == "cancel" else None,
                   "cancellation_settled": kind == "cancel", "resume_exposed": False,
                   "ready_for_external_kill": kind == "crash"}
        reopened = {"pid": gui + 1, "job_id": old["request_id"], "inputs": copy.deepcopy(inputs),
                    "selected_source": copy.deepcopy(source), "new_import_count": 0,
                    "status": "passed", "native_close_completed": True, "app_exit_response": "exit",
                    "full_course_acceptance_claimed": False, "errors": [], "inference_requested": kind == "crash",
                    "cancellation_settled": kind == "cancel", "resume_exposed": False,
                    "interrupted_before_resume": {"request_id": old["request_id"], "state": "interrupted",
                                                  "cancel_requested": False},
                    "queries": [{"command": {"queue_resume": {"request_id": old["request_id"]}},
                                 "response": {}}] if kind == "crash" else [],
                    "jobs_after": copy.deepcopy(final["jobs"]), "course_completed": not needs_manual}
        self.data[first + "-prefix"] = prefix
        self.data[first + "-after"] = after
        self.data[last + "-after"] = final
        self.data[kind + "-proof"] = {"root": str(root), first: initial, last: reopened}
        self.execution["process_domains"].append(
            {"phase": first, "request_id": old["request_id"], "processes": old_binding["binding"],
             "observed_running": True, "runner_parent": gui, "cursor": 1})
        for name, process_id in ((first, gui), (last, gui + 1)):
            crash = name == "crash-first"
            self.execution["phases"].append({"phase": name, "pid": process_id, "actual_exit": 1 if crash else 0,
                                              "external_kill_expected": crash, "external_kill_performed": crash,
                                              "timed_out": False})

    def save(self):
        put(self.run / "execution.json", self.execution)
        for name, value in self.data.items():
            if name.endswith("-proof"):
                root = Path(self.execution[name.split("-")[0] + "_workspace"])
                put(root / "proof.json", value)
            else:
                put(self.run / (name + ".json"), value)

    def verify(self):
        self.save()
        return verifier.Verifier(self.run).verify()


class RecoveryComparison(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.fixture = Evidence(self.temporary.name)

    def assertFailed(self, result, reason):
        self.assertEqual(result["status"], "failed", result)
        self.assertTrue(any(reason in item.get("reason", "") for item in result["checks"]), result)

    def test_complete_asr_needs_manual_does_not_sign_course(self):
        result = self.fixture.verify()
        self.assertEqual(result["status"], "passed", result)
        self.assertFalse(result["full_course_acceptance_claimed"])
        crash = result["checks"][2]["detail"]
        self.assertEqual(crash["downstream_state"], "needs_manual")
        self.assertFalse(crash["course_completed"])
        self.assertEqual(crash["new_suffix_indexes"], [1, 2])

    def test_old_late_final_can_extend_the_recovered_prefix(self):
        fixture = Evidence(Path(self.temporary.name) / "expanded", expanded=True)
        result = fixture.verify()
        self.assertEqual(result["status"], "passed", result)
        self.assertEqual(result["checks"][2]["detail"]["recovered_prefix"], 2)
        self.assertEqual(result["checks"][2]["detail"]["new_suffix_indexes"], [2])

    def test_completed_course_still_only_signs_protocol(self):
        fixture = Evidence(Path(self.temporary.name) / "completed", needs_manual=False)
        result = fixture.verify()
        self.assertEqual(result["status"], "passed", result)
        self.assertTrue(result["checks"][2]["detail"]["course_completed"])
        self.assertFalse(result["full_course_acceptance_claimed"])

    def test_preflight_stop_is_pending_without_any_phase(self):
        self.fixture.execution["phases"] = []
        self.fixture.execution["actual_exit"] = 1
        self.fixture.execution["error"] = "memory preflight"
        self.fixture.data.clear()
        self.fixture.save()
        for path in self.fixture.run.glob("*-*.json"):
            path.unlink()
        result = verifier.Verifier(self.fixture.run).verify()
        self.assertEqual(result["status"], "pending", result)

    def test_new_uuid_or_command_cannot_hide_in_cold_task(self):
        self.fixture.data["cancel-reopen-after"]["jobs"][0]["command_sha256"] = sha("replacement")
        self.assertFailed(self.fixture.verify(), "UUID/command")

    def test_model_change_even_with_rehashed_plan_is_rejected(self):
        value = self.fixture.data["crash-resume-after"]
        value["plans"][0]["plan"]["model_hash"] = sha("new model")
        self.assertFailed(self.fixture.verify(), "checksum")

    def test_original_receipt_hash_cannot_be_replaced(self):
        self.fixture.data["crash-resume-after"]["plans"][0]["chunks"][0]["receipt_hash"] = sha("changed")
        self.assertFailed(self.fixture.verify(), "receipt: JSON checksum")

    def test_raw_disk_mutation_is_detected_independently(self):
        root = Path(self.fixture.execution["crash_workspace"])
        (root / "speech/attempt-1/chunk-000000.json").write_bytes(b"corrupt")
        self.assertFailed(self.fixture.verify(), "Retained chunk bytes")

    def test_chain_link_cannot_be_replaced_with_valid_receipt_checksum(self):
        chunk = self.fixture.data["crash-resume-after"]["plans"][0]["chunks"][1]
        chunk["receipt"]["previous_chain_hash"] = sha("other chain")
        chunk["receipt_hash"] = verifier.digest(verifier.encoded(chunk["receipt"]))
        self.assertFailed(self.fixture.verify(), "previous link")

    def test_cancel_requires_stop_receipt_and_cold_terminal(self):
        row = self.fixture.data["cancel-first-after"]["native_stages"][0]
        row["record"]["stop"] = None
        row["record_hash"] = verifier.digest(verifier.encoded(row["record"]))
        self.assertFailed(self.fixture.verify(), "stop receipt/state")

    def test_cancelled_task_exposing_resume_fails(self):
        self.fixture.data["cancel-proof"]["cancel-reopen"]["resume_exposed"] = True
        self.assertFailed(self.fixture.verify(), "cold-terminal")

    def test_missing_exact_death_receipt_is_failure(self):
        self.fixture.data["crash-resume-after"]["deaths"] = []
        self.assertFailed(self.fixture.verify(), "old death receipt")

    def test_death_of_other_process_domain_is_rejected(self):
        death = self.fixture.data["crash-resume-after"]["deaths"][0]
        death["receipt"]["processes"] = {"coordinator": process(900), "runner": process(910)}
        death["receipt_hash"] = verifier.digest(verifier.encoded(death["receipt"]))
        self.assertFailed(self.fixture.verify(), "exact bound stopped execution")

    def test_needs_manual_cannot_claim_course_completion(self):
        self.fixture.data["crash-proof"]["crash-resume"]["course_completed"] = True
        self.assertFailed(self.fixture.verify(), "NeedsManual")

    def test_new_attempt_cannot_replace_already_accepted_receipts(self):
        root = Path(self.fixture.execution["crash_workspace"])
        final = self.fixture.data["crash-resume-after"]
        plan = final["plans"][0]["plan"]
        key = final["native_stages"][1]["record"]["key"]
        chunks = self.fixture.chunks(root, plan, [key, key, key])
        stored = final["plans"][0]
        stored["chunks"] = chunks
        stored["chain_hash"] = stored["manifest"]["chain_hash"] = chunks[-1]["receipt"]["chain_hash"]
        stored["manifest_hash"] = verifier.digest(verifier.encoded(stored["manifest"]))
        self.assertFailed(self.fixture.verify(), "Original durable chunk")

    def test_resume_requires_a_different_exact_runner_incarnation(self):
        final = self.fixture.data["crash-resume-after"]
        binding = final["bindings"][1]
        binding["binding"]["runner"] = copy.deepcopy(final["bindings"][0]["binding"]["runner"])
        binding["binding_hash"] = verifier.digest(verifier.encoded(binding["binding"]))
        self.assertFailed(self.fixture.verify(), "new process/worker authority")

    def test_new_attempt_extra_prefix_file_is_rejected(self):
        root = Path(self.fixture.execution["crash_workspace"])
        source = root / "speech/attempt-1/chunk-000000.json"
        (root / "speech/attempt-2/chunk-000000.json").write_bytes(source.read_bytes())
        self.assertFailed(self.fixture.verify(), "extra/duplicate prefix")

    def test_cancel_cold_reopen_cannot_add_native_work(self):
        self.fixture.data["cancel-reopen-after"]["counts"]["asr_chunks"] += 1
        self.assertFailed(self.fixture.verify(), "cold reopen changed counts")

    def test_comparison_does_not_modify_any_retained_input(self):
        self.fixture.save()
        before = {str(p): p.read_bytes() for p in self.fixture.target.rglob("*") if p.is_file()}
        result = verifier.Verifier(self.fixture.run).verify()
        self.assertEqual(result["status"], "passed", result)
        after = {str(p): p.read_bytes() for p in self.fixture.target.rglob("*") if p.is_file()}
        self.assertEqual(before, after)

    def test_windows_verbatim_and_ordinary_paths_are_same_identity(self):
        if not str(self.fixture.run).startswith(("C:", "D:")):
            self.skipTest("Windows path spelling test")
        self.assertEqual(verifier.resolved("\\\\?\\" + str(self.fixture.run)),
                         verifier.resolved(self.fixture.run))

    def test_response_hash_uses_exact_bytes_not_reserialized_numbers(self):
        raw = b'{"version":2,"response": { "number":1e-3, "text":"response" }}'
        self.assertEqual(verifier.raw_member(raw, "response"),
                         b'{ "number":1e-3, "text":"response" }')

    def test_missing_retained_final_is_pending(self):
        root = Path(self.fixture.execution["crash_workspace"])
        (root / "speech/attempt-2/chunk-000002.json").unlink()
        self.assertEqual(self.fixture.verify()["status"], "pending")

    def test_paths_cannot_escape_the_private_workspace(self):
        row = self.fixture.data["crash-resume-after"]["native_stages"][1]
        row["output_path"] = row["record"]["output_path"] = str(Path(self.temporary.name) / "outside/response.json")
        row["record_hash"] = verifier.digest(verifier.encoded(row["record"]))
        self.assertFailed(self.fixture.verify(), "escapes private root")


if __name__ == "__main__":
    unittest.main()
