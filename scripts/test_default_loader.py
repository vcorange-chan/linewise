"""Real offline Cargo metadata and pre-build entrypoint guards; no build/model."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from release_support import default_loader_stem, verify_default_loader

ROOT = Path(__file__).resolve().parent.parent


class DefaultLoaderTests(unittest.TestCase):
    def setUp(self):
        parent = ROOT / "target/default-loader-tests"
        parent.mkdir(parents=True, exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=parent)
        self.repo = Path(self.temp.name)
        self.manifest = self.repo / "crates/linewise-ffi/Cargo.toml"
        self.generated = self.repo / "apps/linewise_app/lib/src/rust/frb_generated.dart"
        self.manifest.parent.mkdir(parents=True)
        (self.manifest.parent / "src").mkdir()
        (self.manifest.parent / "src/lib.rs").write_text("// Metadata only; never compiled.\n")
        self.generated.parent.mkdir(parents=True)
        (self.repo / "Cargo.toml").write_text('[workspace]\nmembers=["crates/linewise-ffi"]\nresolver="2"\n')
        self.configure()

    def tearDown(self):
        self.temp.cleanup()

    def configure(self, library_name=None, crate_type="cdylib"):
        explicit = f'name="{library_name}"\n' if library_name else ""
        self.manifest.write_text('[package]\nname="transport-native"\nversion="0.1.0"\nedition="2021"\n[lib]\n' + explicit + f'crate-type=["{crate_type}"]\n')
        result = subprocess.run(["cargo", "generate-lockfile", "--offline"],
                                cwd=self.repo, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.write_loader(library_name or "transport_native")

    def write_loader(self, stem):
        self.generated.write_text("class RustLib {\nstatic const kDefaultExternalLibraryLoaderConfig =\nExternalLibraryLoaderConfig(\nstem: '" + stem + "',\nioDirectory: '../target/release/',\n);\n}\n")

    def test_cargo_default_name_is_derived_without_compiling(self):
        proof = verify_default_loader(self.repo)
        self.assertEqual(proof["default_loader_stem"], "transport_native")
        self.assertEqual(proof["native_basenames"], {"Windows": "transport_native.dll", "Android": "libtransport_native.so"})
        self.assertFalse((self.repo / "target").exists())

    def test_explicit_library_target_overrides_package_name(self):
        self.configure("actual_bridge")
        self.assertEqual(verify_default_loader(self.repo)["cargo_cdylib_target"], "actual_bridge")
        self.write_loader("transport_native")
        with self.assertRaisesRegex(ValueError, "differs from Cargo"):
            verify_default_loader(self.repo)

    def test_exact_manifest_selected_even_when_decoy_package_has_real_project_name(self):
        decoy = self.repo / "decoy"
        (decoy / "src").mkdir(parents=True)
        (decoy / "src/lib.rs").write_text("// Not the selected FFI manifest.\n")
        (decoy / "Cargo.toml").write_text('[package]\nname="linewise_ffi"\nversion="0.1.0"\n[lib]\ncrate-type=["cdylib"]\n')
        (self.repo / "Cargo.toml").write_text('[workspace]\nmembers=["crates/linewise-ffi","decoy"]\nresolver="2"\n')
        self.configure()
        self.assertEqual(verify_default_loader(self.repo)["cargo_package"], "transport-native")

    def test_unknown_empty_missing_wrong_stems_fail(self):
        for stem in ("UNKNOWN", "unknown", "", "wrong_name"):
            with self.subTest(stem=stem):
                self.write_loader(stem)
                with self.assertRaises(ValueError):
                    verify_default_loader(self.repo)
        self.generated.write_text("class RustLib {}\n")
        with self.assertRaisesRegex(ValueError, "Expected one"):
            verify_default_loader(self.repo)

    def test_comments_do_not_replace_a_missing_or_wrong_config(self):
        self.write_loader("UNKNOWN")
        actual = self.generated.read_text()
        self.write_loader("transport_native")
        example = self.generated.read_text()
        self.generated.write_text("/*\n" + example + "\n*/\n" + actual)
        with self.assertRaises(ValueError):
            verify_default_loader(self.repo)
        self.generated.write_text("/*\n" + actual + "\n*/\n" + example)
        self.assertEqual(verify_default_loader(self.repo)["default_loader_stem"], "transport_native")

    def test_duplicate_and_expression_stems_are_rejected(self):
        source = self.generated.read_text()
        invalid = [source + source, source.replace("stem: 'transport_native',", "stem: 'transport_native', stem: 'transport_native',"), source.replace("'transport_native'", "computeName()")]
        for value in invalid:
            with self.subTest(source=value), self.assertRaises(ValueError):
                default_loader_stem(value)

    def test_missing_cdylib_and_failed_metadata_do_not_guess(self):
        self.configure(crate_type="staticlib")
        with self.assertRaisesRegex(ValueError, "cdylib target"):
            verify_default_loader(self.repo)
        self.configure()
        with self.assertRaisesRegex(ValueError, "Cannot read locked offline Cargo"):
            verify_default_loader(self.repo, cargo=str(self.repo / "absent-cargo.exe"))
        self.manifest.write_text("not valid TOML [\n")
        with self.assertRaisesRegex(ValueError, "metadata failed"):
            verify_default_loader(self.repo)

    def install_entrypoint_scripts(self):
        (self.repo / ".gitignore").write_text("__pycache__/\n/target/\n")
        for name in ["scripts/build-geek-release.ps1", "scripts/release_support.py", "scripts/windows_pe_imports.py", "crates/linewise-media/android/build_profile_proof.py", "crates/linewise-media/android/release_support.py"]:
            dest = self.repo / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, dest)
        (self.repo / "apps/linewise_app/lib/main.dart").write_text("void main() {}\n")
        (self.repo / "apps/linewise_app/tool").mkdir()
        (self.repo / "apps/linewise_app/tool/diagnostic.dart").write_text("void main() {}\n")
        fake = self.repo / "flutter.bat"
        fake.write_text('@echo called>"%~dp0unexpected-build.txt"\n@exit /b 97\n')
        self.write_loader("UNKNOWN")
        subprocess.run(["git", "init", "--quiet"], cwd=self.repo, check=True, capture_output=True)
        subprocess.run(["git", "add", "."], cwd=self.repo, check=True, capture_output=True)
        subprocess.run(["git", "-c", "user.name=Loader Gate Test", "-c", "user.email=loader-test@example.invalid", "commit", "-qm", "owned fixture"], cwd=self.repo, check=True, capture_output=True)
        return fake

    def test_both_geek_targets_reject_real_unknown_before_build_even_skipchecks(self):
        flutter = self.install_entrypoint_scripts()
        for target in ("Windows", "Android"):
            with self.subTest(target=target):
                result = subprocess.run(["powershell.exe", "-NoProfile", "-File", str(self.repo / "scripts/build-geek-release.ps1"), "-Target", target, "-SkipChecks", "-Flutter", str(flutter), "-Python", sys.executable], cwd=self.repo, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=45)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("UNKNOWN", result.stdout + result.stderr)
                self.assertFalse((self.repo / "unexpected-build.txt").exists())
                self.assertFalse((self.repo / "target/geek-release").exists())

    def test_profile_and_release_diagnostic_builder_reject_before_native_or_gradle(self):
        self.install_entrypoint_scripts()
        for mode, target in (("profile", "lib/main.dart"), ("release", "lib/main.dart"), ("profile", "tool/diagnostic.dart")):
            with self.subTest(mode=mode, target=target):
                result = subprocess.run([sys.executable, str(self.repo / "crates/linewise-media/android/build_profile_proof.py"), "--sdk", str(self.repo), "--java-home", str(self.repo), "--flutter-root", str(self.repo), "--mode", mode, "--target", target], cwd=self.repo, capture_output=True, text=True, encoding="utf-8", timeout=45)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Default loader preflight failed", result.stderr)
                self.assertIn("UNKNOWN", result.stderr)
                self.assertFalse((self.repo / "target/media-android-proof/build-runs").exists())


if __name__ == "__main__":
    unittest.main(verbosity=2)
