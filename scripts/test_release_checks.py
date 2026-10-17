"""Tests for the release check fixes (audit W2 + A4).

Covers:
- scripts/release_support.py verify-windows-contents: core file missing,
  manifest entry missing from release dir, non-PE dll, good fixture passes.
- scripts/verify-android-apk.ps1: whisper .so now gets the same ELF64/16KiB
  checks as the Rust bridge (wrong machine, unaligned LOAD, missing whisper
  must fail; a well-formed fixture must pass).

Only these scripts run here: no build, no model, no device, no network.
Run: py scripts/test_release_checks.py
"""

import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
SUPPORT = REPO / "scripts" / "release_support.py"
PS1 = REPO / "scripts" / "verify-android-apk.ps1"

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
    path.write_bytes(b"MZ" + b"\x00" * 66)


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


class WindowsContentsTests(unittest.TestCase):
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
