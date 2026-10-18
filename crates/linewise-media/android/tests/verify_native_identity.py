"""Temporary byte fixtures test build identity admission, never ELF validity."""
import copy
from datetime import datetime, timezone
import json
from pathlib import Path
import shutil
import sys
import tempfile
import unittest
from unittest.mock import patch
import uuid
import zipfile

MODULE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(MODULE))
import release_support as release
import build_whisper as builder


class NativeIdentityTests(unittest.TestCase):
    def setUp(self):
        self.fixture_root = MODULE.parents[2] / "target/native-identity-fixtures"
        self.fixture_root.mkdir(parents=True, exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(prefix="identity-", dir=self.fixture_root)
        self.workspace = Path(self.temporary.name)
        self.module = self.workspace / "crates/linewise-media/android"
        self.original = release.MODULE, release.WORKSPACE
        for relative in ("src/main/cpp/local_whisper.cpp", "src/main/cpp/native_response.hpp", "src/main/cpp/native_publish.hpp", "src/main/cpp/native_session.hpp", "CMakeLists.txt", "build_whisper.py", "../native-whisper/shared_engine.hpp"):
            destination = self.module / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(MODULE / relative, destination)
        release.MODULE, release.WORKSPACE = self.module, self.workspace
        self.abi = "x86_64"
        self.library = self.workspace / "target/media-android-jniLibs" / self.abi / "liblinewise_whisper.so"
        self.library.parent.mkdir(parents=True)
        self.library.write_bytes(b"ELF-validation-is-outside-this-synthetic-identity-fixture")
        self.proof = self.metadata(self.library)
        self.save(self.proof)
        self.apk = self.workspace / "fixture.apk"
        with zipfile.ZipFile(self.apk, "w") as archive:
            archive.writestr(release.APK_NOTICE, release.notice_bytes())
            archive.writestr("lib/x86_64/liblinewise_whisper.so", self.library.read_bytes())

    def tearDown(self):
        release.MODULE, release.WORKSPACE = self.original
        if not self.workspace.resolve().is_relative_to(self.fixture_root.resolve()):
            raise RuntimeError("Refusing fixture cleanup outside its workspace root")
        self.temporary.cleanup()

    def metadata(self, library):
        return {"abi": self.abi, "bytes": library.stat().st_size, "sha256": release.digest(library),
                "whisper_commit": release.WHISPER_PIN, "decoder_init_overlay": None,
                "adapter_inputs": release.adapter_inputs(self.abi)}

    def save(self, metadata):
        self.library.with_suffix(".json").write_text(json.dumps(metadata), encoding="utf-8")

    def rejected(self):
        with self.assertRaises(ValueError): release.local_speech_inputs([self.abi])

    def test_matching_identity_and_packaged_bytes(self):
        self.assertEqual(release.local_speech_inputs([self.abi]), [self.proof])
        self.assertEqual(release.verify_apk_media(self.apk, [self.abi])["packaged_native_inputs"], [self.proof])

    def test_missing_identity_is_rejected_without_rewriting_old_proof(self):
        previous = copy.deepcopy(self.proof); del previous["adapter_inputs"]
        self.save(previous)
        before = self.library.with_suffix(".json").read_bytes()
        self.rejected()
        self.assertEqual(before, self.library.with_suffix(".json").read_bytes())
        self.assertEqual(release.digest(self.library), previous["sha256"])

    def test_each_build_source_change_rejects_unchanged_so_and_apk(self):
        for relative in ("src/main/cpp/local_whisper.cpp", "src/main/cpp/native_response.hpp", "src/main/cpp/native_publish.hpp", "src/main/cpp/native_session.hpp", "CMakeLists.txt", "build_whisper.py", "../native-whisper/shared_engine.hpp"):
            with self.subTest(relative=relative):
                source = self.module / relative; original = source.read_bytes()
                source.write_bytes(original + b"\nchanged\n")
                self.rejected()
                with self.assertRaises(ValueError): release.verify_apk_media(self.apk, [self.abi])
                self.assertEqual(release.digest(self.library), self.proof["sha256"])
                source.write_bytes(original)

    def test_forged_maps_versions_and_missing_paths(self):
        mutations = []
        for version in (0, 2, True, 1.0):
            value = copy.deepcopy(self.proof); value["adapter_inputs"]["version"] = version; mutations.append(value)
        value = copy.deepcopy(self.proof); value["adapter_inputs"]["sources"].pop(next(iter(value["adapter_inputs"]["sources"]))); mutations.append(value)
        value = copy.deepcopy(self.proof); value["adapter_inputs"]["sources"]["../outside"] = "a" * 64; mutations.append(value)
        value = copy.deepcopy(self.proof); value["adapter_inputs"]["sources"][next(iter(value["adapter_inputs"]["sources"]))] = "0" * 64; mutations.append(value)
        for value in mutations:
            with self.subTest(identity=value["adapter_inputs"]): self.save(value); self.rejected()

    def test_deleted_header_is_not_inferred_from_old_so(self):
        (self.module / "src/main/cpp/native_response.hpp").unlink()
        self.rejected()

    def test_archive_preserves_exact_previous_pair(self):
        archive = self.workspace / "run/previous/x86_64"
        records = builder.archive_previous(self.library, archive)
        self.assertEqual(len(records), 2)
        self.assertEqual((archive / self.library.name).read_bytes(), self.library.read_bytes())
        self.assertEqual((archive / "liblinewise_whisper.json").read_bytes(), self.library.with_suffix(".json").read_bytes())

    def staged(self):
        staged = self.workspace / "new.so"; staged.write_bytes(b"newly-built-test-byte-fixture")
        return staged, self.metadata(staged)

    def test_changed_source_before_publication_keeps_previous_pair(self):
        staged, metadata = self.staged()
        previous = self.library.read_bytes(), self.library.with_suffix(".json").read_bytes()
        (self.module / "src/main/cpp/local_whisper.cpp").write_bytes(b"changed before publish")
        with self.assertRaises(ValueError): builder.publish_library(staged, self.library, metadata, metadata["adapter_inputs"], self.abi)
        self.assertEqual(previous, (self.library.read_bytes(), self.library.with_suffix(".json").read_bytes()))

    def test_changed_source_during_staging_keeps_previous_pair(self):
        staged, metadata = self.staged()
        previous = self.library.read_bytes(), self.library.with_suffix(".json").read_bytes()
        original_copy = builder.shutil.copyfile
        def change(source, destination):
            result = original_copy(source, destination)
            (self.module / "CMakeLists.txt").write_bytes(b"changed during staged copy")
            return result
        with patch.object(builder.shutil, "copyfile", change), self.assertRaises(ValueError):
            builder.publish_library(staged, self.library, metadata, metadata["adapter_inputs"], self.abi)
        self.assertEqual(previous, (self.library.read_bytes(), self.library.with_suffix(".json").read_bytes()))

    def test_successful_new_pair_publishes_and_passes(self):
        staged, metadata = self.staged()
        builder.publish_library(staged, self.library, metadata, metadata["adapter_inputs"], self.abi)
        self.assertEqual(release.local_speech_inputs([self.abi]), [metadata])

    def test_interrupted_pair_replacement_fails_closed(self):
        staged, metadata = self.staged()
        original_replace = builder.os.replace
        count = 0
        def replace(source, destination):
            nonlocal count
            count += 1
            if count == 2: raise OSError("fixture interrupted proof publication")
            return original_replace(source, destination)
        with patch.object(builder.os, "replace", replace), self.assertRaises(OSError):
            builder.publish_library(staged, self.library, metadata, metadata["adapter_inputs"], self.abi)
        self.rejected()

    def test_overlay_inputs_are_explicit_and_hashed(self):
        generated = self.workspace / "target/whisper-android-x64/linewise-overlay/whisper.cpp"
        generated.parent.mkdir(parents=True); generated.write_text("controlled overlay", encoding="utf-8")
        overlay = {"id": "decoder-init-batch32-v1"}
        generated.with_suffix(".json").write_text(json.dumps(overlay), encoding="utf-8")
        for relative in ("prepare_decoder_overlay.py", "patches/decoder-init-batch32-v1.patch"):
            path = self.module / relative; path.parent.mkdir(parents=True, exist_ok=True); path.write_text("fixture", encoding="utf-8")
        metadata = copy.deepcopy(self.proof)
        metadata["decoder_init_overlay"] = overlay
        metadata["adapter_inputs"] = release.adapter_inputs(self.abi, overlay)
        self.save(metadata)
        self.rejected()  # Release forbids the experiment even when identity matches.
        self.assertEqual(release.local_speech_inputs([self.abi], allow_experiment=True), [metadata])
        for source in (generated, generated.with_suffix(".json"), self.module / "prepare_decoder_overlay.py", self.module / "patches/decoder-init-batch32-v1.patch"):
            with self.subTest(overlay_source=source.name):
                before = source.read_bytes(); source.write_bytes(before + b"\n")
                with self.assertRaises(ValueError): release.local_speech_inputs([self.abi], allow_experiment=True)
                source.write_bytes(before)


if __name__ == "__main__":
    repository = MODULE.parents[2]
    sources = [MODULE / "build_whisper.py", MODULE / "release_support.py", Path(__file__).resolve()]
    before = {str(path.relative_to(repository)): release.digest(path) for path in sources}
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid.uuid4().hex[:12]
    run = repository / "target/native-identity-tests" / run_id; run.mkdir(parents=True)
    with (run / "test.log").open("w", encoding="utf-8") as stream:
        result = unittest.TextTestRunner(stream=stream, verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(NativeIdentityTests))
    if before != {str(path.relative_to(repository)): release.digest(path) for path in sources}:
        raise RuntimeError("Guard source changed during test")
    summary = {"run_id": run_id, "scope": "temporary_synthetic_native_build_identity_guards", "passed": result.wasSuccessful(),
               "tests": result.testsRun, "failures": len(result.failures), "errors": len(result.errors), "sources": before,
               "actual_native_build": False, "models_run": 0, "elf_or_apk_runtime_validation": False}
    (run / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"passed": result.wasSuccessful(), "tests": result.testsRun, "proof": str(run / "summary.json")}))
    if not result.wasSuccessful(): raise SystemExit(1)
