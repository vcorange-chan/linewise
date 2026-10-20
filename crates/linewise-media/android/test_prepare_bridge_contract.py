"""Input-control tests only. They do not execute Android/FFI/model contracts."""
import importlib.util
import base64
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import tempfile
import unittest

_SPEC = importlib.util.spec_from_file_location("prepare_bridge_contract", Path(__file__).with_name("prepare_bridge_contract.py"))
module = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(module)


class FixturePreparationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.source = self.root / "completed.sqlite"
        self.tool = self.root / "diagnostic.dart"
        self.tool.write_text("// explicit test-only source\n", encoding="utf-8")
        word = {"text": "synthetic", "start_ms": 0, "end_ms": 1, "confidence": 0.37}
        track = {"lang": "en", "cues": [{"id": 0, "start_ms": 0, "end_ms": 34,
                                         "text": "synthetic", "words": [word] * 34}]}
        material = {"material_id": "test-material", "source_hash": "test-source",
                    "processing_fingerprint": "test-processing", "raw": track,
                    "linear": track, "sentences": []}
        raw = b'{"synthetic_fixture":true}'
        with closing(sqlite3.connect(self.source)) as db:
            db.executescript("CREATE TABLE processing_jobs(request_id TEXT,state TEXT);"
                             "CREATE TABLE materials(material_id TEXT,json TEXT);"
                             "CREATE TABLE raw_responses(task_id TEXT,hash TEXT,bytes BLOB);"
                             "CREATE TABLE processing_worker(owner TEXT);"
                             "INSERT INTO processing_jobs VALUES('test-job','completed');")
            db.execute("INSERT INTO materials VALUES(?,?)", ("test-material", json.dumps(material)))
            db.execute("INSERT INTO raw_responses VALUES(?,?,?)", ("test-task", module.hashlib.sha256(raw).hexdigest(), raw))
            db.commit()

    def tearDown(self):
        self.temp.cleanup()

    def prepare(self, name="prepared"):
        return module.prepare(self.source, self.root / name, "bridge-api3-input-control", self.tool)

    def test_backup_exact_business_and_source_immutable_without_execution(self):
        before = self.source.read_bytes()
        expected = module.snapshot(self.source)
        report = self.prepare()
        self.assertEqual(report["status"], "prepared_not_run")
        self.assertFalse(report["build_install_model_or_adb_performed"])
        self.assertEqual(self.source.read_bytes(), before)
        self.assertEqual(module.snapshot(self.root / "prepared/getter-input.sqlite"), expected)
        manifest = json.loads((self.root / "prepared/fixture.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["raw_word_count"], 34)
        self.assertNotIn("material_value", manifest)
        self.assertEqual(module.digest(self.root / "prepared/fixture.json"), report["fixture_sha256"])
        expected_define = "LINEWISE_BRIDGE_SOURCE_SHA=" + manifest["diagnostic_source_sha256"]
        self.assertNotIn("gradle_environment", report)
        self.assertEqual(report["flutter_arguments"], [
            "--target=tool/android_bridge_contract.dart", "--dart-define=" + expected_define])
        self.assertEqual(report["gradle_arguments"][0], "-Ptarget=tool/android_bridge_contract.dart")
        self.assertEqual(base64.b64decode(
            report["gradle_arguments"][1].removeprefix("-Pdart-defines=")).decode(), expected_define)

    def test_unfinished_source_rejected_before_output_creation(self):
        with closing(sqlite3.connect(self.source)) as db:
            db.execute("UPDATE processing_jobs SET state='active'")
            db.commit()
        with self.assertRaisesRegex(ValueError, "unfinished"):
            self.prepare()
        self.assertFalse((self.root / "prepared").exists())

    def test_raw_checksum_tampering_rejected_without_modifying_source(self):
        with closing(sqlite3.connect(self.source)) as db:
            db.execute("UPDATE raw_responses SET bytes=?", (b'changed',))
            db.commit()
        before = self.source.read_bytes()
        with self.assertRaisesRegex(ValueError, "checksum"):
            self.prepare()
        self.assertEqual(self.source.read_bytes(), before)
        self.assertFalse((self.root / "prepared").exists())

    def test_existing_output_and_invalid_run_id_never_overwritten(self):
        self.prepare()
        before = (self.root / "prepared/fixture.json").read_bytes()
        with self.assertRaisesRegex(ValueError, "never overwritten"):
            self.prepare()
        self.assertEqual((self.root / "prepared/fixture.json").read_bytes(), before)
        with self.assertRaisesRegex(ValueError, "Invalid run ID"):
            module.prepare(self.source, self.root / "other", "../escape", self.tool)
        self.assertFalse((self.root / "other").exists())


if __name__ == "__main__":
    unittest.main()
