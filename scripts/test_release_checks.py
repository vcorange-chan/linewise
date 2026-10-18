"""Tests for the release check fixes (audit W2 + A4).

Covers:
- scripts/release_support.py verify-windows-contents: core file missing,
  manifest entry missing, truncated PE, extra Debug CRT dependency rejected,
  and a well-formed format fixture passes.
- scripts/verify-android-apk.ps1: whisper .so now gets the same ELF64/16KiB
  checks as the Rust bridge (wrong machine, unaligned LOAD, missing whisper
  must fail; a well-formed fixture must pass).

Only these scripts run here: no build, no model, no device, no network.
Run: py scripts/test_release_checks.py
"""

import hashlib
import importlib.util
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch
import warnings

from test_windows_pe_imports import pe_image

REPO = Path(__file__).resolve().parent.parent
SUPPORT = REPO / "scripts" / "release_support.py"
PS1 = REPO / "scripts" / "verify-android-apk.ps1"
MEDIA_SUPPORT = REPO / "crates/linewise-media/android/release_support.py"
NOTICE_PATH = "crates/linewise-media/android/licenses/whisper.cpp-LICENSE.txt"
MEDIA_SPEC = importlib.util.spec_from_file_location("media_release_gate", MEDIA_SUPPORT)
MEDIA = importlib.util.module_from_spec(MEDIA_SPEC)
MEDIA_SPEC.loader.exec_module(MEDIA)

MACHINE_ARM64 = 183
MACHINE_X64 = 62

CORE_DLLS = [name for name, _ in (
    ("linewise_app.exe", "entry"),
    ("linewise_ffi.dll", "bridge"),
    ("flutter_windows.dll", "engine"),
    ("libmpv-2.dll", "playback"),
    ("media_kit_video_plugin.dll", "video plugin"),
    ("media_kit_libs_windows_video_plugin.dll", "libs plugin"),
    ("flutter_secure_storage_windows_plugin.dll", "secure storage"),
    ("data/icudtl.dat", "icu"),
)]


def write_pe(path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(pe_image())


def write_data(path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"icu-data")


def build_release_dir(root: Path, skip=(), corrupt_pe=None, manifest_lines=None):
    release = root / "Release"
    for name in CORE_DLLS + ["data/flutter_assets/kernel_blob.bin"]:
        if name in skip:
            continue
        if name.endswith((".exe", ".dll")):
            write_pe(release / name)
        else:
            write_data(release / name)
    if corrupt_pe:
        target = release / corrupt_pe
        target.write_bytes(b"XX-not-a-pe" + b"\x00" * 64)
    manifest = root / "install_manifest.txt"
    if manifest_lines is None:
        manifest_lines = [
            f"C:/repo/apps/linewise_app/build/windows/x64/runner/Release/{name}"
            for name in CORE_DLLS + ["data/flutter_assets/kernel_blob.bin"]
        ]
    manifest.write_text("\n".join(manifest_lines), encoding="utf-8")
    return release, manifest


def run_support(release, manifest):
    command = [sys.executable, str(SUPPORT), "verify-windows-contents",
               "--release-dir", str(release)]
    if manifest is not None:
        command += ["--manifest", str(manifest)]
    return subprocess.run(command, capture_output=True, text=True, encoding="utf-8")


def elf64(machine, align=16384, pt_load_count=1):
    """Minimal ELF64 little-endian image with the given LOAD alignment."""
    header = bytearray(64)
    header[0:7] = b"\x7fELF\x02\x01\x01"
    struct.pack_into("<H", header, 18, machine)   # e_machine
    struct.pack_into("<Q", header, 32, 64)        # e_phoff
    struct.pack_into("<H", header, 54, 56)        # e_phentsize
    phnum = pt_load_count + 1
    struct.pack_into("<H", header, 56, phnum)     # e_phnum
    image = bytearray(header)
    for index in range(pt_load_count):
        phdr = bytearray(56)
        struct.pack_into("<I", phdr, 0, 1)          # PT_LOAD
        struct.pack_into("<Q", phdr, 48, align)     # p_align
        image += phdr
    image += bytearray(56)                          # PT_NULL padding
    return bytes(image)


def build_apk(path: Path, abi="arm64-v8a", machine=MACHINE_ARM64,
              whisper="aligned", ffi_align=16384):
    machine_by_abi = {"arm64-v8a": MACHINE_ARM64, "x86_64": MACHINE_X64}
    if machine is None:
        machine = machine_by_abi[abi]
    with zipfile.ZipFile(path, "w") as apk:
        apk.writestr("AndroidManifest.xml", "binary manifest placeholder")
        apk.writestr(f"lib/{abi}/libflutter.so", b"engine")
        apk.writestr(f"lib/{abi}/liblinewise_ffi.so", elf64(machine, ffi_align))
        if whisper == "aligned":
            apk.writestr(f"lib/{abi}/liblinewise_whisper.so", elf64(machine))
        elif whisper == "wrong-machine":
            apk.writestr(f"lib/{abi}/liblinewise_whisper.so",
                         elf64(MACHINE_X64 if machine == MACHINE_ARM64 else MACHINE_ARM64))
        elif whisper == "unaligned":
            apk.writestr(f"lib/{abi}/liblinewise_whisper.so", elf64(machine, align=4096))
        elif whisper == "missing":
            pass


def run_ps1(apk_path, abis=("arm64-v8a",), require_whisper=True):
    command = [
        "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
        "-File", str(PS1), "-ApkPath", str(apk_path),
        "-RequiredAbis", *abis,
    ]
    if require_whisper:
        command.append("-RequireWhisper")
    return subprocess.run(command, capture_output=True, text=True,
                          encoding="utf-8", errors="replace")


class CanonicalMediaNoticeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Reproduce a clean checkout independently of the developer's working
        # tree newline settings; do not normalize the package under test.
        cls.blob = subprocess.check_output(
            ["git", "show", "HEAD:" + NOTICE_PATH], cwd=REPO)

    def test_clean_git_blob_passes_both_archive_gates(self):
        self.assertNotIn(b"\r", self.blob)
        self.assertEqual(len(self.blob), 1078)
        self.assertEqual(hashlib.sha256(self.blob).hexdigest(), MEDIA.NOTICE_SHA256)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            notice = root / "source-notice.txt"
            notice.write_bytes(self.blob)
            release = root / "Release"
            release.mkdir()
            with patch.object(MEDIA, "NOTICE", notice):
                self.assertEqual(MEDIA.notice_bytes(), self.blob)
                MEDIA.copy_windows_notice(release)
                copied = release / MEDIA.WINDOWS_NOTICE
                self.assertEqual(copied.read_bytes(), self.blob)
                for entry in (MEDIA.WINDOWS_NOTICE, MEDIA.APK_NOTICE):
                    archive = root / ("windows.zip" if entry == MEDIA.WINDOWS_NOTICE else "android.apk")
                    with zipfile.ZipFile(archive, "w") as package:
                        package.writestr(entry, self.blob)
                    proof = MEDIA.verify_notice_archive(archive, entry)
                    self.assertEqual(proof["sha256"], MEDIA.NOTICE_SHA256)

    def test_archive_newline_substitution_and_changes_are_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            notice = root / "source-notice.txt"
            notice.write_bytes(self.blob)
            with patch.object(MEDIA, "NOTICE", notice):
                for entry in (MEDIA.WINDOWS_NOTICE, MEDIA.APK_NOTICE):
                    for changed in (self.blob.replace(b"\n", b"\r\n"), self.blob + b" "):
                        with self.subTest(entry=entry, length=len(changed)):
                            archive = root / "changed.zip"
                            with zipfile.ZipFile(archive, "w") as package:
                                package.writestr(entry, changed)
                            with self.assertRaises(ValueError):
                                MEDIA.verify_notice_archive(archive, entry)

    def test_source_crlf_is_rejected_and_existing_notice_not_overwritten(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            notice = root / "source-notice.txt"
            notice.write_bytes(self.blob.replace(b"\n", b"\r\n"))
            with patch.object(MEDIA, "NOTICE", notice):
                with self.assertRaises(ValueError):
                    MEDIA.notice_bytes()
                notice.write_bytes(self.blob)
                destination = root / "Release" / MEDIA.WINDOWS_NOTICE
                destination.parent.mkdir(parents=True)
                prior = self.blob.replace(b"\n", b"\r\n")
                destination.write_bytes(prior)
                with self.assertRaises(ValueError):
                    MEDIA.copy_windows_notice(root / "Release")
                self.assertEqual(destination.read_bytes(), prior)


class CtcRuntimeByteGateTests(unittest.TestCase):
    """Small declared ZIP bytes, NOT a compiled/real ORT runtime fixture.

    Expected digest tables and resolver file are scoped to these explicit
    synthetic inputs. Separate tests bind production pins to the real resolver.
    """
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.libraries = {
            abi: {name: ("declared-format-fixture:" + abi + ":" + name).encode()
                  for name in ["libonnxruntime.so", "libonnxruntime4j_jni.so"]}
            for abi in ["arm64-v8a", "x86_64"]}
        hashes = {abi: {name: hashlib.sha256(data).hexdigest() for name, data in values.items()}
                  for abi, values in self.libraries.items()}
        self.notices = {"LICENSE.txt": b"declared notice A\n", "ThirdPartyNotices.txt": b"declared notice B\n"}
        notice_root = self.root / "source-notices"
        notice_root.mkdir()
        for name, data in self.notices.items():
            (notice_root / name).write_bytes(data)
        resolver = self.root / "resolver.kt"
        resolver.write_text('check(sha in setOf(' + ','.join('"' + hashes[abi]['libonnxruntime.so'] + '"'
                            for abi in hashes) + ')) { "ctc_runtime_bundle_hash_mismatch" }', encoding="utf-8")
        patcher = patch.multiple(MEDIA, ORT_NATIVE_SHA256=hashes,
                                 ORT_NOTICE_SHA256={n: hashlib.sha256(b).hexdigest() for n, b in self.notices.items()},
                                 ORT_NOTICE_ROOT=notice_root, CTC_RESOLVER_SOURCE=resolver)
        patcher.start()
        self.addCleanup(patcher.stop)

    def archive(self, skip=(), replacements=None, duplicates=()):
        entries = {"lib/" + abi + "/" + name: data for abi, values in self.libraries.items() for name, data in values.items()}
        entries.update({"assets/onnxruntime-1.22.0/" + name: data for name, data in self.notices.items()})
        entries.update(replacements or {})
        path = self.root / "declared-format-only.apk"
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", UserWarning)
            with zipfile.ZipFile(path, "w") as archive:
                for name, data in entries.items():
                    if name not in skip:
                        archive.writestr(name, data)
                for name in duplicates:
                    archive.writestr(name, entries[name])
        return path

    def test_exact_declared_two_abi_libraries_and_notices_return_structured_proof(self):
        proof = MEDIA.verify_apk_ctc(self.archive(), ["arm64-v8a", "x86_64"])
        self.assertEqual(proof["version"], "1.22.0")
        self.assertEqual(proof["verified_abis"], ["arm64-v8a", "x86_64"])
        self.assertEqual(len(proof["native_members"]), 4)
        self.assertEqual(len(proof["notices"]), 2)
        self.assertEqual(set(proof["resolver_binding"]["accepted_runtime_sha256"]),
                         {MEDIA.ORT_NATIVE_SHA256[abi]["libonnxruntime.so"] for abi in MEDIA.ORT_NATIVE_SHA256})

    def test_rewritten_runtime_is_rejected_for_each_abi(self):
        for abi in self.libraries:
            entry = "lib/" + abi + "/libonnxruntime.so"
            with self.subTest(abi=abi), self.assertRaisesRegex(ValueError, "official pinned AAR"):
                MEDIA.verify_apk_ctc(self.archive(replacements={entry: b"strip-changed"}), list(self.libraries))

    def test_rewritten_jni_wrapper_is_also_rejected(self):
        entry = "lib/x86_64/libonnxruntime4j_jni.so"
        with self.assertRaisesRegex(ValueError, "official pinned AAR"):
            MEDIA.verify_apk_ctc(self.archive(replacements={entry: b"changed-wrapper"}), list(self.libraries))

    def test_missing_requested_abi_or_member_is_rejected(self):
        absent = ["lib/x86_64/" + name for name in self.libraries["x86_64"]]
        with self.assertRaisesRegex(ValueError, "missing or duplicated"):
            MEDIA.verify_apk_ctc(self.archive(skip=absent), list(self.libraries))

    def test_duplicate_runtime_or_notice_is_rejected(self):
        for entry in ["lib/arm64-v8a/libonnxruntime.so", "assets/onnxruntime-1.22.0/LICENSE.txt"]:
            with self.subTest(entry=entry), self.assertRaisesRegex(ValueError, "duplicated"):
                MEDIA.verify_apk_ctc(self.archive(duplicates=[entry]), list(self.libraries))

    def test_missing_and_changed_packaged_notices_are_rejected(self):
        entry = "assets/onnxruntime-1.22.0/ThirdPartyNotices.txt"
        with self.assertRaisesRegex(ValueError, "notice missing, duplicated or changed"):
            MEDIA.verify_apk_ctc(self.archive(skip=[entry]), list(self.libraries))
        with self.assertRaisesRegex(ValueError, "notice missing, duplicated or changed"):
            MEDIA.verify_apk_ctc(self.archive(replacements={entry: b"changed"}), list(self.libraries))

    def test_changed_source_notice_is_not_accepted_as_a_new_expected_notice(self):
        apk = self.archive()
        (MEDIA.ORT_NOTICE_ROOT / "LICENSE.txt").write_bytes(b"changed source too")
        with self.assertRaisesRegex(ValueError, "source notice differs"):
            MEDIA.verify_apk_ctc(apk, list(self.libraries))

    def test_resolver_pin_drift_blocks_even_an_otherwise_valid_package(self):
        MEDIA.CTC_RESOLVER_SOURCE.write_text('check(sha in setOf("' + '0' * 64 +
                                           '")) { "ctc_runtime_bundle_hash_mismatch" }', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "resolver.*pins differ"):
            MEDIA.verify_apk_ctc(self.archive(), list(self.libraries))

    def test_empty_or_unsupported_abi_selection_is_rejected(self):
        for abis in [[], ["armeabi-v7a"]]:
            with self.subTest(abis=abis), self.assertRaisesRegex(ValueError, "supported CTC runtime ABIs"):
                MEDIA.verify_apk_ctc(self.archive(), abis)


class ProductionCtcPinBindingTests(unittest.TestCase):
    def test_production_gate_uses_actual_app_resolver_runtime_hashes(self):
        proof = MEDIA.ctc_resolver_pin_binding()
        self.assertEqual(set(proof["accepted_runtime_sha256"]), {
            "999ecfdb5b5a13e4097487773b6d71ce8a075408a237daab072e8f5e817bd78e",
            "e3e67500ac56271802355bad3a46dcfcb90ce6392d9c4793b5a2c48da0d2a4e9"})
        self.assertEqual(MEDIA.ORT_NATIVE_SHA256["arm64-v8a"]["libonnxruntime4j_jni.so"],
                         "5614bd018cca9031c4dbcfc2a3bece42fae52861a92ff09c4bd2491bd93ac758")
        self.assertEqual(MEDIA.ORT_NATIVE_SHA256["x86_64"]["libonnxruntime4j_jni.so"],
                         "bc96f7f9245dbf66110dccab9394c9283188ce28c4ad6d8ba3dc1ded842b9324")


class WindowsContentsTests(unittest.TestCase):
    def test_extra_debug_crt_dll_rejected_even_outside_manifest(self):
        with tempfile.TemporaryDirectory() as tmp:
            release, manifest = build_release_dir(Path(tmp))
            (release / "zlib.dll").write_bytes(pe_image(
                ["VCRUNTIME140D.dll"], ["ucrtbased.dll"]))
            result = run_support(release, manifest)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("debug_crt_dependencies", result.stdout)
            self.assertIn("zlib.dll", result.stdout)
            self.assertIn("ucrtbased.dll", result.stdout)

    def test_truncated_mz_is_not_accepted_as_a_real_pe(self):
        with tempfile.TemporaryDirectory() as tmp:
            release, manifest = build_release_dir(Path(tmp))
            (release / "linewise_ffi.dll").write_bytes(b"MZ" + bytes(66))
            result = run_support(release, manifest)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing PE signature", result.stdout)

    def test_empty_native_library_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            release, manifest = build_release_dir(Path(tmp))
            (release / "libmpv-2.dll").write_bytes(b"")
            result = run_support(release, manifest)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("libmpv-2.dll", result.stdout + result.stderr)

    def test_missing_flutter_assets_fails_without_manifest(self):
        with tempfile.TemporaryDirectory() as tmp:
            release, _ = build_release_dir(Path(tmp), skip=["data/flutter_assets/kernel_blob.bin"])
            result = run_support(release, None)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("data/flutter_assets", result.stdout + result.stderr)

    def test_stale_debug_manifest_cannot_verify_release(self):
        with tempfile.TemporaryDirectory() as tmp:
            release, manifest = build_release_dir(Path(tmp))
            manifest.write_text(manifest.read_text().replace("runner/Release/", "runner/Debug/"))
            result = run_support(release, manifest)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("config", result.stdout + result.stderr)

    def test_good_fixture_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            release, manifest = build_release_dir(Path(tmp))
            result = run_support(release, manifest)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("verified", result.stdout)

    def test_missing_required_dll_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            release, manifest = build_release_dir(Path(tmp), skip=["libmpv-2.dll"])
            result = run_support(release, manifest)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("libmpv-2.dll", result.stdout + result.stderr)

    def test_manifest_entry_missing_from_release_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            release, _ = build_release_dir(Path(tmp))
            manifest = Path(tmp) / "install_manifest.txt"
            manifest.write_text(
                "C:/repo/apps/linewise_app/build/windows/x64/runner/Release/"
                "d3dcompiler_47.dll", encoding="utf-8")
            result = run_support(release, manifest)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("d3dcompiler_47.dll", result.stdout + result.stderr)

    def test_non_pe_dll_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            release, manifest = build_release_dir(Path(tmp), corrupt_pe="media_kit_video_plugin.dll")
            result = run_support(release, manifest)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("media_kit_video_plugin.dll", result.stdout + result.stderr)

    def test_core_checked_even_without_manifest(self):
        with tempfile.TemporaryDirectory() as tmp:
            release, _ = build_release_dir(Path(tmp))
            result = run_support(release, None)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


class AndroidWhisperElfTests(unittest.TestCase):
    def test_aligned_whisper_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            apk = Path(tmp) / "fixture.apk"
            build_apk(apk, whisper="aligned")
            result = run_ps1(apk)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("liblinewise_whisper.so", result.stdout)

    def test_missing_whisper_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            apk = Path(tmp) / "fixture.apk"
            build_apk(apk, whisper="missing")
            result = run_ps1(apk)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("whisper", (result.stdout + result.stderr).lower())

    def test_wrong_machine_whisper_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            apk = Path(tmp) / "fixture.apk"
            build_apk(apk, machine=MACHINE_ARM64, whisper="wrong-machine")
            result = run_ps1(apk)
            self.assertNotEqual(result.returncode, 0)

    def test_unaligned_whisper_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            apk = Path(tmp) / "fixture.apk"
            build_apk(apk, whisper="unaligned")
            result = run_ps1(apk)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("16 KiB", result.stdout + result.stderr)

    def test_x86_64_whisper_wrong_abi_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            apk = Path(tmp) / "fixture.apk"
            build_apk(apk, abi="x86_64", machine=MACHINE_ARM64, whisper="wrong-machine")
            result = run_ps1(apk, abis=("x86_64",))
            self.assertNotEqual(result.returncode, 0)


if __name__ == "__main__":
    unittest.main(verbosity=2)
