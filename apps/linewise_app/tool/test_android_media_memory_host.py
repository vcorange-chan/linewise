"""Offline adversarial controls. No ADB, SDK, model or platform process."""
import copy
import io
import json
from pathlib import Path
import struct
import sqlite3
import shutil
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import wave

from android_media_memory_host import (
    IDENTITIES, PHASES, Milestones, Viewport, capture, digest, evaluate_observations, local_asset,
    next_start_event, parse_memory, probe_video, process_identity, safe_extract, service_state, verify_assets, verify_closed_db,
)


class MilestoneTests(unittest.TestCase):
    def setUp(self):
        self.identities = {name: digest(name.encode()) for name in IDENTITIES}
        self.protocol = Milestones("controlled-case", "a" * 32, self.identities)
        self.request = {"schema_version": 1, "run_id": "controlled-case", "run_nonce": "a" * 32,
                        "seq": 1, "nonce": "b" * 32, "phase": "baseline", "identities": self.identities,
                        "facts": {"pid": 123, "native_exit_claimed": False}}

    def check(self, request):
        return self.protocol.check(json.dumps(request).encode())

    def test_one_capture_ack_binds_exact_request_and_same_poll_does_not_recapture(self):
        request, sha, fresh = self.check(self.request)
        self.assertTrue(fresh)
        ack = self.protocol.commit(request, sha)
        self.assertEqual(ack["request_sha256"], sha)
        self.assertEqual(ack["identities"], self.identities)
        self.assertNotIn("native_exit_claimed", ack)
        self.assertFalse(self.check(self.request)[2])

    def test_stale_run_nonce_and_each_changed_input_digest_rejected(self):
        for field in ["run_id", "run_nonce"]:
            changed = copy.deepcopy(self.request)
            changed[field] = "c" * 32
            with self.assertRaisesRegex(ValueError, "binding"):
                self.check(changed)
        for identity in IDENTITIES:
            changed = copy.deepcopy(self.request)
            changed["identities"][identity] = "0" * 64
            with self.assertRaisesRegex(ValueError, "binding"):
                self.check(changed)

    def test_same_sequence_with_changed_facts_is_not_a_new_capture(self):
        request, sha, _ = self.check(self.request)
        self.protocol.commit(request, sha)
        changed = copy.deepcopy(self.request)
        changed["facts"]["pid"] = 456
        with self.assertRaisesRegex(ValueError, "sequence changed"):
            self.check(changed)

    def test_skipped_sequence_reused_nonce_or_phase_is_rejected(self):
        request, sha, _ = self.check(self.request)
        self.protocol.commit(request, sha)
        for seq, nonce, phase in [(3, "c" * 32, "layout"), (2, "b" * 32, "layout"), (2, "c" * 32, "baseline")]:
            changed = {**self.request, "seq": seq, "nonce": nonce, "phase": phase}
            with self.assertRaisesRegex(ValueError, "Out-of-order/reused"):
                self.check(changed)

    def test_bool_sequence_unknown_action_and_legacy_schema_are_rejected(self):
        for change in [{"seq": True}, {"phase": "force_stop"}, {"action": "cancel"}]:
            with self.assertRaises(ValueError):
                self.check({**self.request, **change})


class ArchiveTests(unittest.TestCase):
    @staticmethod
    def archive(name, kind=tarfile.REGTYPE):
        stream = io.BytesIO()
        with tarfile.open(fileobj=stream, mode="w") as tar:
            item = tarfile.TarInfo(name)
            item.type = kind
            if kind == tarfile.REGTYPE:
                item.size = 4
                tar.addfile(item, io.BytesIO(b"data"))
            else:
                item.linkname = "outside"
                tar.addfile(item)
        return stream.getvalue()

    def test_archive_preserves_bytes_and_never_overwrites_existing_file(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            safe_extract(self.archive("./proof/source.bin"), root)
            self.assertEqual((root / "proof/source.bin").read_bytes(), b"data")
            with self.assertRaises(FileExistsError):
                safe_extract(self.archive("./proof/source.bin"), root)

    def test_traversal_absolute_and_links_refused(self):
        with tempfile.TemporaryDirectory() as temp:
            for name, kind in [("../escape", tarfile.REGTYPE), ("/escape", tarfile.REGTYPE),
                               ("link", tarfile.SYMTYPE), ("link", tarfile.LNKTYPE)]:
                with self.assertRaises(ValueError):
                    safe_extract(self.archive(name, kind), Path(temp))


class PcmOracleTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.remote = "/data/user/0/dev.linewise.linewise_app/files/android-media-memory/controlled-case"
        self.write("raw.wav", [1000] * 1000)
        clean = [1000] * 1000
        clean[200:400] = [0] * 200
        self.write("clean.wav", clean)
        (self.root / "video.mp4").write_bytes(b"controlled source bytes; no decoder claim")
        self.assets = {"raw_audio_path": self.remote + "/raw.wav", "clean_audio_path": self.remote + "/clean.wav",
                       "source_media_path": self.remote + "/video.mp4",
                       "rendered_sha256": digest((self.root / "clean.wav").read_bytes()),
                       "contract": {"source_pcm_samples": 1000, "rendered_pcm_samples": 1000,
                                    "sample_rate_hz": 1000,
                                    "mute_spans": {"spans": [{"start_ms": 200, "end_ms": 400, "reason": "filler"}]}}}

    def write(self, name, values):
        with wave.open(str(self.root / name), "wb") as output:
            output.setparams((1, 2, 1000, len(values), "NONE", "not compressed"))
            output.writeframes(struct.pack("<" + "h" * len(values), *values))

    def test_distinct_render_actual_frames_zero_regions_unchanged_samples_and_clip_hashes(self):
        result = verify_assets(self.root, self.remote, self.assets)
        self.assertEqual(result["verified_zero_frames"], 200)
        self.assertEqual(result["unchanged_frames_outside_fades"], 740)
        self.assertNotEqual(result["raw_sha256"], result["clean_sha256"])
        self.assertEqual(result["mute_clips"][0]["clean_payload_sha256"], digest(b"\0" * 400))

    def test_nonzero_inside_mute_fails_even_when_render_hash_matches(self):
        values = [1000] * 1000
        values[200:400] = [0] * 200
        values[250] = 3
        self.write("clean.wav", values)
        self.assets["rendered_sha256"] = digest((self.root / "clean.wav").read_bytes())
        with self.assertRaisesRegex(ValueError, "Nonzero mute"):
            verify_assets(self.root, self.remote, self.assets)

    def test_changed_unmuted_sample_and_changed_frame_count_fail(self):
        values = [1000] * 1000
        values[200:400] = [0] * 200
        values[700] = 2
        self.write("clean.wav", values)
        with self.assertRaisesRegex(ValueError, "Unchanged region changed"):
            verify_assets(self.root, self.remote, self.assets)
        self.write("clean.wav", values[:-1])
        with self.assertRaisesRegex(ValueError, "headers differ"):
            verify_assets(self.root, self.remote, self.assets)

    def test_empty_plan_same_tracks_and_wrong_sha_fail(self):
        changed = copy.deepcopy(self.assets)
        changed["contract"]["mute_spans"]["spans"] = []
        with self.assertRaisesRegex(ValueError, "No actual Rust mute"):
            verify_assets(self.root, self.remote, changed)
        changed = copy.deepcopy(self.assets)
        changed["rendered_sha256"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "render hash mismatched"):
            verify_assets(self.root, self.remote, changed)

    def test_assets_outside_isolated_root_are_never_read(self):
        for path in ["/data/user/0/dev.linewise.linewise_app/files/user.wav", self.remote + "/../user.wav"]:
            with self.assertRaises(ValueError):
                local_asset(self.root, self.remote, path)


class FakeDevice:
    def __init__(self):
        self.original = "Physical size: 2304x1440\nOverride size: 1200x900"
        self.size = self.original
        self.calls = []
        self.fail_after_apply = False

    def shell(self, *parts, **kwargs):
        self.calls.append(parts)
        if parts == ("wm", "size"):
            return self.size.encode()
        if parts == ("wm", "density"):
            return b"Physical density: 240"
        if parts == ("settings", "get", "system", "font_scale"):
            return b"1.15"
        if parts[:2] == ("wm", "size"):
            self.size = "Physical size: 2304x1440" + ("\nOverride size: " + parts[2] if parts[2] != "reset" else "")
            if self.fail_after_apply:
                self.fail_after_apply = False
                raise RuntimeError("Controlled response lost after actual wm mutation")
            return b""
        if parts == ("pidof", "dev.linewise.linewise_app"):
            return b"1234"
        if parts[:2] == ("dumpsys", "meminfo"):
            return b"TOTAL PSS: 500000 TOTAL RSS: 600000"
        if parts[:3] == ("dumpsys", "activity", "services"):
            return b"ACTIVITY MANAGER SERVICES\n(no services)"
        return b"controlled text"

    def call(self, *parts, **kwargs):
        self.calls.append(parts)
        if parts == ("exec-out", "screencap -p"):
            return b"controlled screenshot, not a real PNG or device proof"
        raise AssertionError(parts)

    def private(self, path, check=True):
        self.calls.append(("private", path))
        return ("1234 (test worker (name)) S" + " 0" * 18 + " 12345 0").encode()


class ClosedArchiveDbTests(unittest.TestCase):
    """Controlled bad archive cases, not a synthetic native-business pass."""
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.db = self.root / "linewise.sqlite"
        self.remote = "/data/user/0/dev.linewise.linewise_app/files/android-media-memory/controlled-case"
        self.request, self.model, self.plan_id = "original-controlled-request", "c" * 64, "b" * 64
        self.seeds = {"short": {"local_transcript": "short-import", "prepare": "short-prepare"},
                      "long": {"local_transcript": "long-import", "prepare": "long-prepare"}}
        key = {"request_id": self.request, "stage_id": "stage-one", "attempt": 1, "generation": 1}
        output = self.remote + "/speech/session/output.json"
        record = {"key": key, "state": "stopped", "stop": {"key": key}, "output_path": output,
                  "request": {"operation": {"kind": "transcribe", "model": {"sha256": self.model}}}}
        plan = {"request_id": self.request, "model_hash": self.model}
        raw = b'{"scope":"controlled raw bytes, not real ASR"}'
        self.published = self.root / "speech/session/chunk-000000.json"
        self.published.parent.mkdir(parents=True)
        self.published.write_bytes(raw)
        receipt = {"execution": key, "plan_id": self.plan_id, "raw_hash": digest(raw), "raw_len": len(raw),
                   "window": {"index": 0, "start_frame": 0, "end_frame": 480000}}
        blob = lambda value: json.dumps(value).encode()
        with sqlite3.connect(self.db) as db:
            db.executescript("""
                CREATE TABLE processing_jobs(enqueue_seq INTEGER PRIMARY KEY,request_id TEXT,state TEXT,stage TEXT,generation INT,cancel_requested INT,operation TEXT,command BLOB,result BLOB);
                CREATE TABLE native_stages(request_id TEXT,stage_id TEXT,attempt INT,state TEXT,record BLOB,record_hash TEXT,output_path TEXT);
                CREATE TABLE asr_plans(request_id TEXT,plan_id TEXT,next_index INT,next_frame INT,plan BLOB,plan_hash TEXT,manifest BLOB);
                CREATE TABLE asr_chunks(plan_id TEXT,chunk_index INT,accepted INT,raw BLOB,raw_hash TEXT,receipt BLOB,receipt_hash TEXT);
            """)
            def add_job(rid, variant, material=None):
                request = {"request_id" if variant == "prepare" else "idempotency_key": rid}
                if variant == "prepare":
                    request["material_id"] = material
                payload = blob({"version": 1, "command": {variant: {"request": request}}})
                operation = "audio_source" if variant == "native_audio_source" else variant
                envelope = blob({"request_id": rid, "operation": operation, "payload": list(payload), "payload_hash": digest(payload)})
                state = "cancelled" if variant == "native_audio_source" else "completed"
                result = blob({"material_id": material}) if material is not None else None
                db.execute("INSERT INTO processing_jobs(request_id,state,stage,generation,cancel_requested,operation,command,result) VALUES(?,?,?,?,?,?,?,?)",
                           (rid, state, "asr" if state == "cancelled" else None, 1, int(state == "cancelled"), operation, envelope, result))
            for role, ids in self.seeds.items():
                add_job(ids["local_transcript"], "local_transcript", "material-" + role)
                add_job(ids["prepare"], "prepare", "material-" + role)
            add_job(self.request, "native_audio_source")
            db.execute("INSERT INTO native_stages VALUES(?,?,?,?,?,?,?)", (self.request, "stage-one", 1, "stopped", blob(record), digest(blob(record)), output))
            db.execute("INSERT INTO asr_plans VALUES(?,?,?,?,?,?,?)", (self.request, self.plan_id, 1, 480000, blob(plan), digest(blob(plan)), None))
            db.execute("INSERT INTO asr_chunks VALUES(?,?,?,?,?,?,?)", (self.plan_id, 0, 1, raw, digest(raw), blob(receipt), digest(blob(receipt))))
        db.close()

    def mutate(self, statement, args=()):
        with sqlite3.connect(self.db) as db:
            db.execute(statement, args)
        db.close()

    def verify(self):
        return verify_closed_db(self.root, self.remote, self.request, self.model, self.seeds)

    def test_closed_copy_read_preserves_db_bytes_and_binds_original_stop_and_completed_raw(self):
        result = self.verify()
        self.assertEqual(result["db_wal_before"], result["db_wal_after"])
        self.assertEqual(result["real_asr_sessions"], 1)
        self.assertEqual(len(result["captured_jobs"]), 5)
        self.assertEqual([r["command_variant"] for r in result["captured_jobs"]].count("native_audio_source"), 1)
        self.assertEqual(result["accepted_prefix_count"], 1)
        self.assertEqual(result["chunks"][0]["raw_sha256"], digest(self.published.read_bytes()))

    def test_wrong_request_or_nonfinal_original_job_does_not_accept_cleanup(self):
        with self.assertRaisesRegex(ValueError, "durably Cancelled"):
            verify_closed_db(self.root, self.remote, "different-request", self.model, self.seeds)
        self.mutate("UPDATE processing_jobs SET state='cancelling'")
        with self.assertRaisesRegex(ValueError, "durably Cancelled"):
            self.verify()

    def test_stage_still_running_or_stop_blob_tamper_fails(self):
        self.mutate("UPDATE native_stages SET state='running'")
        with self.assertRaisesRegex(ValueError, "stop receipt"):
            self.verify()
        self.mutate("UPDATE native_stages SET state='stopped',record_hash=?", ("0" * 64,))
        with self.assertRaisesRegex(ValueError, "stop receipt"):
            self.verify()

    def test_published_raw_loss_and_cursor_mismatch_fail(self):
        original = self.published.read_bytes()
        self.published.write_bytes(b"changed bytes")
        with self.assertRaisesRegex(ValueError, "not retained"):
            self.verify()
        self.published.write_bytes(original)
        self.mutate("UPDATE asr_plans SET next_frame=7")
        with self.assertRaisesRegex(ValueError, "frame cursor"):
            self.verify()

    def test_saved_wal_is_read_instead_of_silently_using_stale_main_database(self):
        keeper = sqlite3.connect(self.db)
        self.addCleanup(keeper.close)
        keeper.execute("PRAGMA journal_mode=WAL")
        keeper.execute("PRAGMA wal_autocheckpoint=0")
        keeper.execute("UPDATE processing_jobs SET state='cancelling'")
        keeper.commit()
        copied = self.root / "retained-closed-copy"
        copied.mkdir()
        for source in [self.db, Path(str(self.db) + "-wal"), self.published]:
            target = copied / source.relative_to(self.root)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)
        keeper.close()  # The copied WAL remains the sole new-state evidence.
        before = {p.name: digest(p.read_bytes()) for p in copied.glob("linewise.sqlite*")}
        with self.assertRaisesRegex(ValueError, "durably Cancelled"):
            verify_closed_db(copied, self.remote, self.request, self.model, self.seeds)
        for name, sha in before.items():
            self.assertEqual(digest((copied / name).read_bytes()), sha)

    def test_undeclared_job_or_forged_seed_uuid_set_cannot_pass_a_count_only_check(self):
        wrong = copy.deepcopy(self.seeds)
        wrong["short"]["local_transcript"] = wrong["long"]["local_transcript"]
        with self.assertRaisesRegex(ValueError, "reused"):
            verify_closed_db(self.root, self.remote, self.request, self.model, wrong)
        self.mutate("INSERT INTO processing_jobs(request_id,state,operation) VALUES('extra','completed','prepare')")
        with self.assertRaisesRegex(ValueError, "exactly the four"):
            self.verify()

    def replace_command(self, rid, change):
        with sqlite3.connect(self.db) as db:
            envelope = json.loads(db.execute("SELECT command FROM processing_jobs WHERE request_id=?", (rid,)).fetchone()[0])
            payload = json.loads(bytes(envelope["payload"]))
            change(payload)
            encoded = json.dumps(payload).encode()
            envelope.update(payload=list(encoded), payload_hash=digest(encoded))
            db.execute("UPDATE processing_jobs SET command=? WHERE request_id=?", (json.dumps(envelope).encode(), rid))
        db.close()

    def test_audio_source_operation_cannot_hide_a_desktop_payload_variant(self):
        def change(payload):
            payload["command"]["audio_source"] = payload["command"].pop("native_audio_source")
        self.replace_command(self.request, change)
        with self.assertRaisesRegex(ValueError, "payload binding"):
            self.verify()

    def test_completed_prepare_must_target_its_own_seed_material(self):
        def change(payload):
            payload["command"]["prepare"]["request"]["material_id"] = "material-long"
        self.replace_command(self.seeds["short"]["prepare"], change)
        with self.assertRaisesRegex(ValueError, "own imported material"):
            self.verify()


class ObservationTests(unittest.TestCase):
    @staticmethod
    def observations():
        return [{"phase": phase, "process_before": {"pid": "1234", "start_token": "5678"},
                 "process_after": {"pid": "1234", "start_token": "5678"},
                 "memory": {"total_pss": 600000, "total_rss": 700000},
                 "native_service_present": False} for phase in sorted(PHASES)]

    def test_aggregate_only_passes_complete_identity_and_service_absence_before_cleanup(self):
        result = evaluate_observations(self.observations())
        self.assertEqual(result["status"], "passed")
        self.assertTrue(result["same_app_process_at_all_milestones"])

    def test_same_pid_with_recycled_start_token_fails_and_unknown_token_is_partial(self):
        observations = self.observations()
        observations[-1]["process_after"]["start_token"] = "another-start"
        self.assertEqual(evaluate_observations(observations)["status"], "failed")
        observations[-1]["process_after"]["start_token"] = None
        result = evaluate_observations(observations)
        self.assertEqual(result["status"], "partial")
        self.assertIsNone(result["same_app_process_at_all_milestones"])
        observations[-1]["process_after"]["pid"] = "9999"
        self.assertEqual(evaluate_observations(observations)["status"], "failed")

    def test_service_present_fails_and_unreadable_is_partial_at_each_precleanup_phase(self):
        for phase in ["native_idle_before_cleanup", "post_cancel_idle", "terminal_before_cleanup"]:
            observations = self.observations()
            target = next(item for item in observations if item["phase"] == phase)
            target["native_service_present"] = True
            self.assertEqual(evaluate_observations(observations)["status"], "failed", phase)
            target["native_service_present"] = None
            self.assertEqual(evaluate_observations(observations)["status"], "partial", phase)

    def test_missing_phase_and_missing_process_cannot_pass(self):
        observations = self.observations()
        self.assertEqual(evaluate_observations(observations[:-1])["status"], "partial")
        baseline = next(item for item in observations if item["phase"] == "baseline")
        baseline["memory"] = None
        self.assertEqual(evaluate_observations(observations)["status"], "partial")
        observations[-1]["process_before"]["pid"] = None
        self.assertEqual(evaluate_observations(observations)["status"], "failed")

    def test_missing_memory_is_null_and_service_errors_are_not_false(self):
        self.assertIsNone(parse_memory("permission denied")["total_pss"])
        self.assertEqual(parse_memory("TOTAL PSS: 655756 TOTAL RSS: 773316")["total_rss"], 773316)
        self.assertIsNone(service_state("permission denied"))
        self.assertFalse(service_state("ACTIVITY MANAGER SERVICES\n(no services)"))
        self.assertTrue(service_state("ACTIVITY MANAGER SERVICES\nServiceRecord{123 dev.linewise.linewise_app/.NativeMediaService}"))

    def test_process_token_handles_parenthesized_comm_and_never_replaces_missing_token_with_pid(self):
        device = FakeDevice()
        self.assertEqual(process_identity(device, "1234")["start_token"], "12345")
        self.assertIsNone(process_identity(device, None)["start_token"])
        device.private = lambda *args, **kwargs: b"permission denied"
        self.assertIsNone(process_identity(device, "1234")["start_token"])

    def test_native_next_log_requires_fresh_epoch_original_uuid_pid_and_first_window(self):
        request = "019a0000-0000-7000-8000-000000000001"
        event = {"event": "next_start", "key": {"request_id": request}, "index": 0,
                 "start_frame": 0, "end_frame": 480000}
        line = "1234.567 1234 5678 I LinewiseNativeChunk: " + json.dumps(event)
        self.assertEqual(next_start_event(line, "1234", request, 1234)["event"], event)
        for pid, original, since in [("9999", request, 1234), ("1234", "different-original", 1234), ("1234", request, 1235)]:
            self.assertIsNone(next_start_event(line, pid, original, since))
        changed = {**event, "index": 1, "start_frame": 480000, "end_frame": 960000}
        self.assertIsNone(next_start_event("1234.567 1234 5678 I LinewiseNativeChunk: " + json.dumps(changed), "1234", request, 1234))

    def test_log_permission_error_emits_negative_observation_not_fabricated_capture(self):
        device = FakeDevice()
        def denied(*args, **kwargs):
            raise RuntimeError("controlled log read denied")
        device.call = denied
        request = {"phase": "asr_next_observed", "facts": {"original_request_id": "019a0000-0000-7000-8000-000000000001"}}
        with tempfile.TemporaryDirectory() as temp:
            result = capture(device, Path(temp) / "next", request, 1234)
        self.assertIsNone(result["native_next_entrance"])
        self.assertIn("unavailable", result["observation_unavailable"])
        identities = {name: digest(name.encode()) for name in IDENTITIES}
        protocol = Milestones("controlled-case", "a" * 32, identities)
        ack = protocol.commit({"seq": 1, "nonce": "b" * 32, "phase": "asr_next_observed"}, "c" * 64, result["observation_unavailable"])
        self.assertEqual(ack["status"], "unavailable")
        self.assertNotEqual(ack["status"], "captured")

    def test_exit_info_permission_failure_does_not_block_independent_pid_evidence(self):
        device = FakeDevice()
        original = device.shell
        def shell(*parts, **kwargs):
            if "exit-info" in parts:
                self.assertFalse(kwargs["check"])
                device.last_result = {"returncode": 1, "stderr": "Permission denied"}
                return b"Permission Denial"
            return original(*parts, **kwargs)
        device.shell = shell
        with tempfile.TemporaryDirectory() as temp:
            result = capture(device, Path(temp) / "baseline", {"phase": "baseline"})
        self.assertFalse(result["exit_info_available"])
        self.assertTrue(result["same_start_token_during_capture"])

    def test_video_wrong_codec_short_duration_and_nan_rejected_without_decoding_or_model(self):
        with tempfile.TemporaryDirectory() as temp:
            video = Path(temp) / "controlled.mp4"
            video.write_bytes(b"controlled bytes; subprocess is explicitly stubbed")
            for codec, duration in [("mpeg4", "61"), ("h264", "1"), ("h264", "NaN")]:
                response = type("Response", (), {"returncode": 0, "stderr": b"", "stdout": json.dumps({
                    "streams": [{"codec_type": "video", "codec_name": codec}], "format": {"duration": duration}}).encode()})()
                with patch("android_media_memory_host.subprocess.run", return_value=response):
                    with self.assertRaisesRegex(ValueError, "codec/duration"):
                        probe_video("ffprobe-not-executed", video, "h264", 61)

    def test_default_viewport_does_not_mutate_any_global_setting(self):
        device = FakeDevice()
        view = Viewport(device, None)
        view.start()
        self.assertTrue(view.restore()["restored"])
        self.assertFalse(any(len(call) > 2 for call in device.calls if call[:2] == ("wm", "size")))
        self.assertFalse(any(call[:2] == ("settings", "put") for call in device.calls))

    def test_original_override_restored_even_if_apply_returned_failure(self):
        device = FakeDevice()
        view = Viewport(device, "720x1280")
        device.fail_after_apply = True
        with self.assertRaises(RuntimeError):
            view.start()
        self.assertTrue(view.restore()["restored"])
        self.assertEqual(device.size, device.original)

    def test_active_capture_omits_slow_exit_dump_and_stop_capture_omits_memory_and_screen(self):
        with tempfile.TemporaryDirectory() as temp:
            device = FakeDevice()
            active = capture(device, Path(temp) / "active", {"phase": "asr_active_playing"})
            self.assertEqual(active["memory"]["total_pss"], 500000)
            self.assertFalse(any("exit-info" in call for call in device.calls))
            device.calls.clear()
            stopped = capture(device, Path(temp) / "stop", {"phase": "stop_requested"})
            self.assertIsNone(stopped["memory"])
            self.assertFalse(any("meminfo" in call or "screencap -p" in call for call in device.calls))
            self.assertFalse(any("force-stop" in call or "stopservice" in call for call in device.calls))


if __name__ == "__main__":
    unittest.main()
