"""Byte/identity and failure controls only; no runtime, network or legal checks."""
import copy
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
import warnings
import zipfile

import media_notice_bundle as gate


def identity(data):
    return {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


class MediaNoticeBundleTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.source = self.root / "bundle"
        self.source.mkdir()
        self.manifest = self.source / gate.CATALOG
        self.notices = {"mpv/Copyright": b"upstream notice\n", "ffmpeg/COPYING.LGPLv2.1": b"license\n"}
        for name, content in self.notices.items():
            path = self.source / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(content)
        self.libraries = {"libmpv-2.dll": b"windows runtime", "lib/arm64-v8a/libmpv.so": b"arm runtime",
                          "lib/x86_64/libmpv.so": b"x64 runtime"}
        self.catalog = {
            "schema_version": 1, "bundle_id": "omp-media", "source_correspondence_confirmed": False,
            "unresolved": [{"platform": "windows", "id": "producer-build", "details": "Checkout/patch/config not confirmed"}],
            "runtime_bindings": {platform: [{"entry": name, **identity(self.libraries[name])}
                                           for name in sorted(names)] for platform, names in gate.RUNTIME_ENTRIES.items()},
            "components": [{"id": "format-fixture", "platforms": ["windows", "android"]}],
            "files": [{"path": name, **identity(data), "origin": {"url": "https://example.invalid/fixture"}}
                      for name, data in self.notices.items()]}
        self.write_catalog()
        self.release = self.root / "Release"
        self.release.mkdir()
        (self.release / "libmpv-2.dll").write_bytes(self.libraries["libmpv-2.dll"])

    def write_catalog(self, value=None):
        self.manifest.write_text(json.dumps(self.catalog if value is None else value), encoding="utf-8")

    def archive(self, platform="windows", skip=(), replacements=None, duplicate=None, extra=None):
        entries = {gate.PREFIXES[platform] + name: data for name, data in self.notices.items()}
        entries[gate.PREFIXES[platform] + gate.CATALOG] = self.manifest.read_bytes()
        entries.update({name: self.libraries[name] for name in gate.RUNTIME_ENTRIES[platform]})
        entries.update(replacements or {})
        entries.update(extra or {})
        path = self.root / ("package-" + str(len(list(self.root.glob('package-*')))) + ".zip")
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", UserWarning)
            with zipfile.ZipFile(path, "w") as archive:
                for name, data in entries.items():
                    if name not in skip:
                        archive.writestr(name, data)
                if duplicate:
                    archive.writestr(duplicate, entries[duplicate])
        return path

    def test_full_bundle_copied_idempotently_and_both_archives_preserve_false(self):
        source = gate.verify_source(self.manifest)
        self.assertEqual(source["platform"], "source_only")
        self.assertTrue(source["source_only"])
        self.assertFalse(source["runtime_checked"])
        self.assertEqual(source["source_file_count"], 3)
        for _ in range(2):
            result = gate.copy_windows(self.release, self.manifest)
            self.assertEqual(result["bundle_ref"], source["bundle_ref"])
            self.assertIs(result["source_correspondence_confirmed"], False)
            self.assertEqual(result["unresolved"], self.catalog["unresolved"])
        for name, data in {**self.notices, gate.CATALOG: self.manifest.read_bytes()}.items():
            self.assertEqual((self.release / gate.PREFIXES["windows"] / name).read_bytes(), data)
        for platform in ("windows", "android"):
            result = gate.verify_archive(self.archive(platform), platform, self.manifest)
            self.assertEqual(result["bundle_ref"], source["bundle_ref"])
            self.assertTrue(result["runtime_checked"])
            self.assertFalse(result["source_only"])
            self.assertEqual(len(result["files"]), 3)
            self.assertEqual(result["catalog"], identity(self.manifest.read_bytes()))
            self.assertEqual(result["unresolved"], self.catalog["unresolved"])
            self.assertIs(result["source_correspondence_confirmed"], False)

    def test_missing_or_changed_source_does_not_partially_copy(self):
        path = self.source / "mpv/Copyright"
        for changed in (None, b"changed", b"upstream notice\r\n"):
            with self.subTest(changed=changed):
                if changed is None:
                    path.unlink()
                else:
                    path.write_bytes(changed)
                with self.assertRaises(ValueError):
                    gate.copy_windows(self.release, self.manifest)
                self.assertFalse((self.release / "notices").exists())
                path.write_bytes(self.notices["mpv/Copyright"])

    def test_source_unlisted_file_and_directory_rejected(self):
        for name, directory in (("extra", False), ("empty", True)):
            path = self.source / name
            path.mkdir() if directory else path.write_bytes(b"unlisted")
            with self.assertRaises(ValueError):
                gate.load_bundle(self.manifest)
            path.rmdir() if directory else path.unlink()

    def test_catalog_path_escape_self_and_casefold_duplicate_rejected(self):
        for name in ("../outside", "/absolute", "C:/drive", "a\\b", "a/../b", "CON.txt", gate.CATALOG, "MPV/copyright"):
            value = copy.deepcopy(self.catalog)
            value["files"].append({"path": name, **identity(b"x"), "origin": {"url": "fixture"}})
            self.write_catalog(value)
            with self.subTest(name=name), self.assertRaises(ValueError):
                gate.load_bundle(self.manifest)

    def test_source_link_is_rejected_without_copy(self):
        target = self.source / "mpv/Copyright"
        original = target.read_bytes()
        external = self.root / "outside"
        external.write_bytes(original)
        target.unlink()
        try:
            target.symlink_to(external)
        except OSError:
            # Windows non-admin may lack symlink privilege; junction/link detection
            # is still exercised by the module's path guard below.
            target.write_bytes(original)
            from unittest.mock import patch
            with patch.object(Path, "is_symlink", return_value=True):
                with self.assertRaisesRegex(ValueError, "Symlink/junction"):
                    gate.load_bundle(self.manifest)
        else:
            with self.assertRaisesRegex(ValueError, "Symlink/junction"):
                gate.load_bundle(self.manifest)
        self.assertFalse((self.release / "notices").exists())

    def test_declared_resolution_or_missing_platform_or_bad_metadata_rejected(self):
        cases = []
        for key, value in (("source_correspondence_confirmed", True), ("unresolved", []), ("schema_version", True), ("components", [])):
            changed = copy.deepcopy(self.catalog)
            changed[key] = value
            cases.append(changed)
        changed = copy.deepcopy(self.catalog)
        changed["runtime_bindings"]["android"].pop()
        cases.append(changed)
        changed = copy.deepcopy(self.catalog)
        changed["files"][0]["bytes"] = True
        cases.append(changed)
        for changed in cases:
            self.write_catalog(changed)
            with self.assertRaises(ValueError):
                gate.load_bundle(self.manifest)

    def test_duplicate_catalog_json_key_rejected(self):
        self.manifest.write_text('{"schema_version":1,"schema_version":1}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Duplicate catalog JSON"):
            gate.load_bundle(self.manifest)

    def test_runtime_mismatch_before_copy_and_in_both_archives(self):
        (self.release / "libmpv-2.dll").write_bytes(b"wrong runtime")
        with self.assertRaises(ValueError):
            gate.copy_windows(self.release, self.manifest)
        self.assertFalse((self.release / "notices").exists())
        for platform in ("windows", "android"):
            for name in gate.RUNTIME_ENTRIES[platform]:
                with self.subTest(platform=platform, name=name), self.assertRaises(ValueError):
                    gate.verify_archive(self.archive(platform, replacements={name: b"bad"}), platform, self.manifest)

    def test_missing_changed_duplicate_notice_or_catalog_in_archive_rejected(self):
        for platform in ("windows", "android"):
            for name in ("mpv/Copyright", gate.CATALOG):
                entry = gate.PREFIXES[platform] + name
                paths = (self.archive(platform, skip=[entry]),
                         self.archive(platform, replacements={entry: b"changed"}),
                         self.archive(platform, duplicate=entry))
                for path in paths:
                    with self.subTest(platform=platform, name=name, path=path), self.assertRaises(ValueError):
                        gate.verify_archive(path, platform, self.manifest)

    def test_runtime_duplicate_and_archive_escape_alias_unlisted_rejected(self):
        for platform in ("windows", "android"):
            runtime = sorted(gate.RUNTIME_ENTRIES[platform])[0]
            archives = [self.archive(platform, duplicate=runtime)]
            for name in ("../outside", gate.PREFIXES[platform] + "extra", gate.PREFIXES[platform].upper() + "mpv/Copyright"):
                archives.append(self.archive(platform, extra={name: b"x"}))
            for path in archives:
                with self.assertRaises(ValueError):
                    gate.verify_archive(path, platform, self.manifest)

    def test_existing_destination_conflict_prevents_other_copies(self):
        target = self.release / gate.PREFIXES["windows"] / "mpv/Copyright"
        target.parent.mkdir(parents=True)
        target.write_bytes(b"existing different file")
        with self.assertRaisesRegex(ValueError, "Refusing changed"):
            gate.copy_windows(self.release, self.manifest)
        self.assertEqual(target.read_bytes(), b"existing different file")
        self.assertFalse((self.release / gate.PREFIXES["windows"] / gate.CATALOG).exists())
        self.assertFalse((self.release / gate.PREFIXES["windows"] / "ffmpeg").exists())


if __name__ == "__main__":
    unittest.main()
