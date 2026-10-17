"""Offline argument guard regression; no Gradle, model, device or signer runs."""
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
import uuid

MODULE = Path(__file__).resolve().parents[1]
ROOT = MODULE.parents[2]
sys.path.insert(0, str(MODULE))
from build_profile_proof import resolve_entrypoint


class EntrypointTests(unittest.TestCase):
    def setUp(self):
        base = ROOT / "target/build-entrypoint-tests"
        base.mkdir(parents=True, exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=base)
        self.app = Path(self.temporary.name)
        (self.app / "lib").mkdir()
        (self.app / "tool").mkdir()
        (self.app / "lib/main.dart").write_text("void main() {}\n")
        (self.app / "tool/diagnostic.dart").write_text("void main() {}\n")

    def tearDown(self):
        self.temporary.cleanup()

    def test_default_profile_and_release_are_production(self):
        for mode in ("profile", "release"):
            value = resolve_entrypoint(self.app, "lib/main.dart", mode)
            self.assertTrue(value["default_product_entrypoint"])
            self.assertEqual(value["sha256"], hashlib.sha256((self.app / "lib/main.dart").read_bytes()).hexdigest())

    def test_explicit_diagnostic_is_named_and_hashed(self):
        value = resolve_entrypoint(self.app, "tool/diagnostic.dart", "profile")
        self.assertFalse(value["default_product_entrypoint"])
        self.assertEqual(value["path"], "tool/diagnostic.dart")
        self.assertEqual(len(value["sha256"]), 64)

    def test_release_diagnostic_is_rejected(self):
        with self.assertRaises(ValueError):
            resolve_entrypoint(self.app, "tool/diagnostic.dart", "release")

    def test_absolute_and_escape_rejected(self):
        for target in (str(self.app / "lib/main.dart"), "../external.dart"):
            with self.assertRaises(ValueError):
                resolve_entrypoint(self.app, target, "profile")

    def test_missing_and_non_dart_rejected(self):
        (self.app / "tool/diagnostic.txt").write_text("not source")
        for target in ("tool/absent.dart", "tool/diagnostic.txt"):
            with self.assertRaises(ValueError):
                resolve_entrypoint(self.app, target, "profile")

    def test_source_changes_are_visible_to_postflight(self):
        before = resolve_entrypoint(self.app, "tool/diagnostic.dart", "profile")
        (self.app / "tool/diagnostic.dart").write_text("void main() { print('changed'); }\n")
        self.assertNotEqual(before, resolve_entrypoint(self.app, "tool/diagnostic.dart", "profile"))


if __name__ == "__main__":
    sources = [Path(__file__), MODULE / "build_profile_proof.py", MODULE / "release_support.py"]
    hashes = {p.relative_to(ROOT).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest() for p in sources}
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(EntrypointTests)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    directory = ROOT / "target/build-entrypoint-tests" / run_id
    directory.mkdir()
    record = {"run_id": run_id, "scope": "offline_dart_entrypoint_guard_no_build", "sources": hashes,
              "cases": result.testsRun, "passed": result.wasSuccessful(), "gradle_run": False,
              "device_or_model_run": False}
    (directory / "summary.json").write_text(json.dumps(record, indent=2) + "\n")
    print(json.dumps({"passed": record["passed"], "proof": str(directory / "summary.json")}))
    raise SystemExit(0 if result.wasSuccessful() else 1)
