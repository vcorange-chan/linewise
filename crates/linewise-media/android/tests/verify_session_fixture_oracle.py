"""Temporary byte-only fixtures for the independent device-session oracle."""
import copy
from datetime import datetime, timezone
import hashlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
import uuid
import wave

MODULE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(MODULE))
from session_fixture_oracle import exact_response_bytes, verify_session_fixture


class OracleTests(unittest.TestCase):
    def setUp(self):
        self.root = MODULE.parents[2] / "target/session-fixture-oracle-fixtures"
        self.root.mkdir(parents=True, exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=self.root, prefix="oracle-")
        self.directory = Path(self.temporary.name)
        self.source = self.directory / "source.wav"
        samples = b"\x01\x00" * 22050 * 7
        with wave.open(str(self.source), "wb") as pcm:
            pcm.setparams((1, 2, 22050, 0, "NONE", "not compressed")); pcm.writeframes(samples)
        combined = io.BytesIO()
        with wave.open(combined, "wb") as pcm:
            pcm.setparams((1, 2, 22050, 0, "NONE", "not compressed")); pcm.writeframes(samples * 5)
        self.response = '{ "language":"en", "segments":[{"start":0,"end":0.1,"text":" 海", "words":[]}], "runtime":{"complete":true,"context_policy":"independent"} }'.encode()
        self.report = {"passed": True, "scope": "direct_platform_session_not_rust_journal_or_fgs", "fixture_plan_is_trusted": False,
            "source_unchanged": True, "source_sha256": hashlib.sha256(self.source.read_bytes()).hexdigest(),
            "load_calls": 2, "next_calls": 3, "close_calls": 2, "sample_rate": 22050, "channels": 1,
            "total_frames": 22050 * 35, "combined_sha256": hashlib.sha256(combined.getvalue()).hexdigest(), "plan_id": "c" * 64, "files": []}
        self.artifacts = {}
        for suffix, index, start, end in (("chunk-000000.json", 0, 0, 661500), ("chunk-000001.json", 1, 661500, 771750), ("resume/chunk-000001.json", 1, 661500, 771750)):
            key = {"request_id": "test", "worker": {"owner_id": "test", "term": 1}, "generation": 1, "stage_id": "a" * 64, "attempt": 1, "request_hash": "b" * 64, "broker_session": "test"}
            window = {"index": index, "start_frame": start, "end_frame": end}
            metadata = {"version": 2, "plan_id": "c" * 64, "execution": key, "window": window, "complete": True,
                        "response_sha256": hashlib.sha256(self.response).hexdigest()}
            raw = json.dumps(metadata).encode()[:-1] + b',"response":' + self.response + b'}'
            name = "session-proof/" + suffix
            self.artifacts[name] = raw
            self.report["files"].append({"name": name, "window": window, "execution": key,
                "byte_len": len(raw), "sha256": hashlib.sha256(raw).hexdigest()})

    def tearDown(self):
        assert self.directory.resolve().is_relative_to(self.root.resolve())
        self.temporary.cleanup()

    def test_exact_whitespace_unicode_bytes(self):
        first = next(iter(self.artifacts.values()))
        self.assertEqual(exact_response_bytes(first), self.response)
        self.assertTrue(verify_session_fixture(self.report, self.artifacts, self.source, "proof")["passed"])

    def change_raw(self, transform):
        name = self.report["files"][1]["name"]
        changed = transform(self.artifacts[name])
        self.artifacts[name] = changed
        self.report["files"][1].update(byte_len=len(changed), sha256=hashlib.sha256(changed).hexdigest())

    def test_response_hash_mismatch_rejected(self):
        self.change_raw(lambda raw: raw.replace(hashlib.sha256(self.response).hexdigest().encode(), b"0" * 64))
        with self.assertRaises(ValueError): verify_session_fixture(self.report, self.artifacts, self.source, "proof")

    def test_global_timestamps_rejected_even_with_matching_hashes(self):
        response = self.response.replace(b'"start":0,"end":0.1', b'"start":30,"end":30.1')
        def mutate(raw):
            return raw.replace(hashlib.sha256(self.response).hexdigest().encode(), hashlib.sha256(response).hexdigest().encode()).replace(self.response, response)
        self.change_raw(mutate)
        with self.assertRaises(ValueError): verify_session_fixture(self.report, self.artifacts, self.source, "proof")

    def test_skip_original_frames_rejected(self):
        report = copy.deepcopy(self.report); report["files"][1]["window"]["start_frame"] += 1
        with self.assertRaises(ValueError): verify_session_fixture(report, self.artifacts, self.source, "proof")

    def test_outer_response_whitespace_is_not_silently_trimmed(self):
        response = self.response + b"\n"
        self.change_raw(lambda raw: raw.replace(hashlib.sha256(self.response).hexdigest().encode(), hashlib.sha256(response).hexdigest().encode()).replace(self.response, response))
        with self.assertRaises(ValueError): verify_session_fixture(self.report, self.artifacts, self.source, "proof")


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(OracleTests)
    output = io.StringIO(); result = unittest.TextTestRunner(stream=output, verbosity=2).run(suite)
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid.uuid4().hex[:12]
    run = MODULE.parents[2] / "target/session-fixture-oracle" / run_id; run.mkdir(parents=True, exist_ok=False)
    sources = [Path(__file__).resolve(), MODULE / "session_fixture_oracle.py"]
    proof = {"run_id": run_id, "passed": result.wasSuccessful(), "cases": result.testsRun,
        "scope": "temporary_bytes_independent_session_oracle_not_android_or_model", "models_run": 0,
        "sources": {str(path.relative_to(MODULE.parents[2])): hashlib.sha256(path.read_bytes()).hexdigest() for path in sources}, "test_output": output.getvalue()}
    (run / "summary.json").write_text(json.dumps(proof, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"passed": result.wasSuccessful(), "proof": str(run / "summary.json")}))
    if not result.wasSuccessful(): raise SystemExit(1)
