"""Cloud diagnostic offline controls; no ADB, SDK, build, model or provider."""
import copy
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import tempfile
import unittest
from unittest.mock import patch

from android_cloud_memory_host import (
    Captures, Device, PHASES, PACKAGE, digest, memory_summary, verify_closed_db, verify_phase_facts,
)


class PrivateReadTests(unittest.TestCase):
    def test_missing_optional_file_is_empty_and_existing_bytes_are_unchanged(self):
        device = Device("unused-adb", "offline")
        for path in ["files/fresh/milestone-request.json", "files/fresh/report.json", "files/fresh/linewise.sqlite-wal"]:
            with self.subTest(path=path), patch.object(device, "call", return_value=b"") as call:
                device.last_result = {"returncode": 44, "stderr": ""}
                self.assertEqual(device.private(path, check=False), b"")
                args = call.call_args.args
                self.assertEqual(args[:2], ("shell", "-T"))
                self.assertIn("exit 44", args[2])
                self.assertIn(PACKAGE, args[2])
        binary = b'\x00\xff\r\n{"phase":"baseline"}'
        with patch.object(device, "call", side_effect=[b"", binary]) as call:
            device.last_result = {"returncode": 0, "stderr": ""}
            self.assertEqual(device.private("files/fresh/report.json", check=False), binary)
            self.assertEqual(call.call_args_list[0].args[:2], ("shell", "-T"))
            self.assertNotIn("cat ", call.call_args_list[0].args[2])
            self.assertEqual(call.call_args_list[1].args[0], "exec-out")

    def test_publish_uses_one_quoted_remote_shell_and_preserves_noclobber(self):
        device = Device("unused-adb", "offline")
        payload = b'{"status":"captured","message":"small JSON"}'
        with patch.object(device, "call", return_value=b"") as call:
            device.publish("files/fresh/milestone-ack-1-test.json", payload)
            self.assertEqual(call.call_args.args[:2], ("shell", "-T"))
            command = call.call_args.args[2]
            import shlex
            parts = shlex.split(command)
            self.assertEqual(parts[:4], ["run-as", PACKAGE, "sh", "-c"])
            self.assertEqual(parts[4], "set -C; cat > files/fresh/milestone-ack-1-test.json")
            self.assertEqual(call.call_args.kwargs, {"data": payload})
        with patch.object(device, "call", side_effect=RuntimeError("File exists")):
            with self.assertRaisesRegex(RuntimeError, "File exists"):
                device.publish("files/fresh/milestone-ack-1-test.json", payload)

    def test_optional_read_does_not_suppress_adb_or_cat_failure(self):
        device = Device("unused-adb", "offline")
        for code, error in [(1, "device offline"), (45, "not a regular file"), (13, "Permission denied")]:
            with self.subTest(code=code), patch.object(device, "call", return_value=b"cat: read failed"):
                device.last_result = {"returncode": code, "stderr": error}
                with self.assertRaisesRegex(RuntimeError, "Private file read failed"):
                    device.private("files/fresh/report.json", check=False)
        with patch.object(device, "call", side_effect=RuntimeError("Device operation failed")):
            with self.assertRaisesRegex(RuntimeError, "Device operation failed"):
                device.private("files/fresh/report.json")


class CaptureTests(unittest.TestCase):
    def setUp(self):
        self.identities = {key: digest(key.encode()) for key in ["entry_sha256", "source_sha256", "video_sha256"]}
        self.protocol = Captures("fresh-test", "a" * 32, self.identities)
        self.request = {"schema_version": 1, "run_id": "fresh-test", "run_nonce": "a" * 32,
                        "seq": 1, "nonce": "b" * 32, "phase": PHASES[0],
                        "identities": self.identities, "facts": {}}

    def test_receipt_binds_original_bytes_and_cannot_claim_native_exit(self):
        raw = json.dumps(self.request).encode()
        value, fresh = self.protocol.check(raw)
        self.assertTrue(fresh)
        ack = self.protocol.acknowledge(value, raw)
        self.assertEqual(ack["request_sha256"], digest(raw))
        self.assertEqual(ack["host_observation_id"], "001-baseline")
        self.assertNotIn("worker_exit_confirmed", ack)
        self.assertFalse(self.protocol.check(raw)[1])
        changed = copy.deepcopy(value)
        changed["facts"]["changed"] = True
        with self.assertRaisesRegex(ValueError, "changed"):
            self.protocol.check(json.dumps(changed).encode())

    def test_stale_source_nonce_and_out_of_order_phase_rejected(self):
        for field, new in [("run_nonce", "c" * 32), ("identities", {**self.identities, "source_sha256": "0" * 64}),
                           ("seq", 2), ("phase", "asr_next_observed")]:
            with self.subTest(field=field):
                changed = copy.deepcopy(self.request)
                changed[field] = new
                with self.assertRaises(ValueError):
                    self.protocol.check(json.dumps(changed).encode())

    def test_phase_checks_reject_early_slot_release_and_non_muted_player(self):
        value = {"phase": "cancelling", "facts": {"job": {"state": "cancelling"},
            "follower": {"state": "queued"}, "actual_progress_stop": True,
            "transport": {"follower_requests": 0, "response_released": False}}}
        verify_phase_facts(value)
        value["facts"]["follower"]["state"] = "active"
        with self.assertRaisesRegex(ValueError, "slot"):
            verify_phase_facts(value)
        value = {"phase": "upload_playing", "facts": {
            "job": {"state": "active", "stage": "asr"},
            "playback": {"actual_buttons": True, "shared_playing": True, "native_volume": "0",
                "native_clock_before_ms": 10, "native_clock_after_ms": 50, "native_video_track": "1"},
            "transport": {"asr_requests": 1, "response_released": False, "upload_complete": False}}}
        verify_phase_facts(value)
        value["facts"]["playback"]["native_volume"] = "100"
        with self.assertRaisesRegex(ValueError, "Muted"):
            verify_phase_facts(value)

    def test_memory_reports_actual_retention_and_does_not_invent_zero(self):
        result = memory_summary([
            {"phase": "baseline", "memory": {"total_pss": 100}},
            {"phase": "upload_playing", "memory": {"total_pss": 180}},
            {"phase": "idle_30", "memory": {"total_pss": 140}},
        ])
        self.assertEqual(result["total_pss"]["observed_drop_from_active"], 40)
        self.assertEqual(result["total_pss"]["idle_30_minus_baseline"], 40)
        self.assertIsNone(result["total_rss"]["observed_drop_from_active"])


class ClosedDatabaseTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.path = Path(self.temp.name) / "linewise.sqlite"
        self.root = f"/data/user/0/{PACKAGE}/files/android-cloud-memory/fresh-test"
        self.report = {"cloud_request_id": "cloud", "follower_request_id": "follower",
                       "seed_request_ids": {"local_transcript": "seed", "prepare": "prepare"},
                       "asr_response_sha256": digest(b"saved exact synthetic raw")}
        db = sqlite3.connect(self.path)
        # Use the production schema, including its actual constraints and table
        # names, so a made-up test table cannot hide an audit SQL mistake.
        migrations = Path(__file__).resolve().parents[3] / "crates/linewise-storage/migrations"
        for migration in sorted(migrations.glob("*.sql")):
            db.executescript(migration.read_text(encoding="utf-8"))
        db.execute("PRAGMA user_version=19")
        for key, operation, state, variant in [
            ("cloud", "audio_source", "cancelled", "native_audio_source"),
            ("follower", "text_file", "completed", "text_file"),
            ("seed", "local_transcript", "completed", "local_transcript"),
            ("prepare", "prepare", "completed", "prepare"),
        ]:
            typed_id = "request_id" if variant == "prepare" else "idempotency_key"
            payload = {"version": 1, "command": {variant: {"request": {typed_id: key}}}}
            if key == "cloud":
                payload["file_speech"] = {"kind": "cloud", "identity": "cloud-file-asr-v1:elevenlabs:scribe_v2:hash"}
            encoded = json.dumps(payload).encode()
            envelope = {"request_id": key, "operation": operation, "payload": list(encoded), "payload_hash": digest(encoded)}
            db.execute("INSERT INTO processing_jobs(request_id,operation,state,command,cancel_requested,result) VALUES(?,?,?,?,?,?)",
                       (key,operation,state,json.dumps(envelope).encode(),int(key=="cloud"),b"{}" if state=="completed" else None))
        db.execute("INSERT INTO raw_responses VALUES(?,?,?)", ("asr",self.report["asr_response_sha256"],b"saved exact synthetic raw"))
        db.execute("INSERT INTO tasks VALUES('asr','request-hash')")
        db.execute("INSERT INTO task_dispatch VALUES('asr','request-hash')")
        db.execute("INSERT INTO dispatch_attempt_audit VALUES('asr',0,1,'request-hash','{}')")
        self.stage = {"key": {"request_id": "cloud", "stage_id": "decode"}, "state": "stopped",
                      "request": {"operation": {"kind": "decode"}},
                      "stop": {"key": {"request_id": "cloud", "stage_id": "decode"}},
                      "artifact": {"file": {"path": self.root + "/native/decoded.wav", "sha256": "a" * 64,"byte_len":460800044}}}
        encoded = json.dumps(self.stage).encode()
        db.execute("INSERT INTO native_stages(request_id,stage_id,attempt,generation,owner_id,owner_term,state,revision,record,record_hash,output_path) "
                   "VALUES('cloud','decode',1,1,'fixture-worker',1,'stopped',0,?,?,?)",(encoded,digest(encoded),self.stage["artifact"]["file"]["path"]))
        db.commit()
        db.close()

    def test_closed_cancelled_raw_follower_and_decode_receipt_are_verified_without_mutation(self):
        before = self.path.read_bytes()
        result = verify_closed_db(self.path,self.report,self.root)
        self.assertEqual(result["task_count"],4)
        self.assertEqual(result["cloud_attempts"],[1])
        self.assertEqual(self.path.read_bytes(),before)

    def test_actual_android_same_package_alias_is_allowed_but_other_package_is_not(self):
        stage = copy.deepcopy(self.stage)
        stage["artifact"]["file"]["path"] = self.root.replace("/data/user/0/", "/data/data/") + "/native/decoded.wav"
        encoded = json.dumps(stage).encode()
        with closing(sqlite3.connect(self.path)) as db, db:
            db.execute("UPDATE native_stages SET record=?,record_hash=?",(encoded,digest(encoded)))
        self.assertEqual(verify_closed_db(self.path,self.report,self.root)["task_count"],4)
        stage["artifact"]["file"]["path"] = stage["artifact"]["file"]["path"].replace(PACKAGE, "dev.unrelated.app")
        encoded = json.dumps(stage).encode()
        with closing(sqlite3.connect(self.path)) as db, db:
            db.execute("UPDATE native_stages SET record=?,record_hash=?",(encoded,digest(encoded)))
        with self.assertRaisesRegex(ValueError,"escaped"):
            verify_closed_db(self.path,self.report,self.root)

    def test_missing_raw_or_second_attempt_is_not_cancel_success(self):
        with closing(sqlite3.connect(self.path)) as db, db:
            db.execute("INSERT INTO dispatch_attempt_audit VALUES('asr',1,2,'request-hash','{}')")
        with self.assertRaisesRegex(ValueError,"redispatched"):
            verify_closed_db(self.path,self.report,self.root)
        with closing(sqlite3.connect(self.path)) as db, db:
            db.execute("DELETE FROM dispatch_attempt_audit WHERE attempt=2")
            db.execute("DELETE FROM raw_responses")
        with self.assertRaisesRegex(ValueError,"raw"):
            verify_closed_db(self.path,self.report,self.root)

    def test_model_stage_or_forged_exit_is_rejected(self):
        for mode in ["model","wrong_stop","escaped_path"]:
            stage = copy.deepcopy(self.stage)
            if mode == "model": stage["request"]["operation"]["kind"] = "transcribe"
            elif mode == "wrong_stop": stage["stop"]["key"]["request_id"] = "other"
            else: stage["artifact"]["file"]["path"] = self.root + "/../other/decoded.wav"
            encoded = json.dumps(stage).encode()
            with closing(sqlite3.connect(self.path)) as db, db:
                db.execute("UPDATE native_stages SET record=?,record_hash=?",(encoded,digest(encoded)))
            with self.assertRaises(ValueError):
                verify_closed_db(self.path,self.report,self.root)


if __name__ == "__main__":
    unittest.main()
