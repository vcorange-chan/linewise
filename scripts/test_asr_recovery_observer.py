"""Developer observer checks against a real SQLite WAL, without model inference."""
from __future__ import annotations

import importlib.util
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import tempfile
import unittest

spec = importlib.util.spec_from_file_location(
    "observer", Path(__file__).with_name("inspect-asr-recovery.py"))
observer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(observer)


def encoded(value):
    result = json.dumps(value, separators=(",", ":")).encode()
    return result, observer.digest(result)


class LiveWalEvidence(unittest.TestCase):
    def test_committed_wal_prefix_and_actual_receipts_are_required(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            db = root / "linewise.sqlite"
            with closing(sqlite3.connect(db)) as writer:
                writer.executescript("""
                    PRAGMA journal_mode=WAL;
                    PRAGMA user_version=20;
                    CREATE TABLE processing_jobs(enqueue_seq, request_id,state,stage,
                        revision,generation,cancel_requested,command,failure);
                    CREATE TABLE asr_plans(plan_id, request_id,parent_task_id,plan,
                        plan_hash,next_index,next_frame,chain_hash,revision,manifest,manifest_hash);
                    CREATE TABLE asr_chunks(plan_id,chunk_index,receipt,receipt_hash,
                        raw,raw_hash,accepted);
                    CREATE TABLE native_stages(request_id,stage_id,attempt,generation,
                        state,revision,record,record_hash,output_path);
                    CREATE TABLE native_execution_processes(request_id,stage_id,
                        attempt,binding,binding_hash);
                    CREATE TABLE native_process_deaths(request_id,stage_id,attempt,
                        receipt,receipt_hash);
                    CREATE TABLE materials(id); CREATE TABLE sentences(id);
                    CREATE TABLE tasks(id); CREATE TABLE task_dispatch(id);
                    CREATE TABLE dispatch_attempt_audit(id); CREATE TABLE raw_responses(id);
                """)
                plan, plan_hash = encoded({"total_frames": 1200000, "chunk_frames": 480000})
                receipt, receipt_hash = encoded({"window": {"index": 0}})
                record, record_hash = encoded({"request": {"operation": {"kind": "transcribe"}}})
                binding, binding_hash = encoded({"coordinator": {"pid": 42}})
                writer.execute("INSERT INTO processing_jobs VALUES(1,'job','active','asr',1,1,0,?,NULL)",
                               (b'{}',))
                writer.execute("INSERT INTO asr_plans VALUES('plan','job','parent',?,?,0,0,'initial',0,NULL,NULL)",
                               (plan, plan_hash))
                writer.execute("INSERT INTO asr_chunks VALUES('plan',0,?,?,?,?,0)",
                               (receipt, receipt_hash, b'raw', observer.digest(b'raw')))
                writer.execute("INSERT INTO native_stages VALUES('job','stage',1,1,'running',1,?,?, 'out')",
                               (record, record_hash))
                writer.execute("INSERT INTO native_execution_processes VALUES('job','stage',1,?,?)",
                               (binding, binding_hash))
                writer.commit()
                self.assertGreater(Path(str(db) + "-wal").stat().st_size, 0)
                # A raw receipt without accepted cursor advancement is not a prefix.
                first = observer.snapshot(root)
                self.assertIsNone(observer.active_prefix(first, 42))
                writer.execute("UPDATE asr_chunks SET accepted=1")
                writer.execute("UPDATE asr_plans SET next_index=1,next_frame=480000,revision=1")
                writer.commit()
                before = (db.read_bytes(), Path(str(db) + "-wal").read_bytes())
                committed = observer.snapshot(root)
                self.assertEqual(observer.active_prefix(committed, 42), "job")
                self.assertIsNone(observer.active_prefix(committed, 999))
                self.assertEqual(before, (db.read_bytes(), Path(str(db) + "-wal").read_bytes()))
                # Finished or cancellation-requested work must not arm a new action.
                writer.execute("UPDATE processing_jobs SET cancel_requested=1")
                writer.commit()
                self.assertIsNone(observer.active_prefix(observer.snapshot(root), 42))

    def test_changed_raw_bytes_cannot_trigger_a_stop(self):
        with self.assertRaisesRegex(ValueError, "checksum"):
            observer.checked_json(b'{"changed":true}', observer.digest(b'{}'))


if __name__ == "__main__":
    unittest.main()
