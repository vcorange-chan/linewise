"""Public apksigner output controls; no private keys, signing, or device calls."""
import importlib.util
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

_SPEC = importlib.util.spec_from_file_location("release_support", Path(__file__).with_name("release_support.py"))
module = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(module)


class PublicSignatureTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        tool = self.root / "build-tools" / "37.0.0"
        tool.mkdir(parents=True)
        (tool / ("apksigner.bat" if module.os.name == "nt" else "apksigner")).touch()
        self.digest = "a" * 64

    def check(self, stdout, expected=None):
        with patch.object(module.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, stdout=stdout)) as run:
            result = module.public_signature(self.root / "app.apk", self.root, self.root, expected)
            self.assertTrue(run.call_args.kwargs["check"])
            return result[0]

    def test_old_and_sdk37_formats(self):
        for prefix in ("Signer #1", "V2 Signer:"):
            with self.subTest(prefix=prefix):
                output = (prefix + " certificate SHA-256 digest: " + self.digest + "\nCN=Android Debug").encode()
                result = self.check(output, self.digest)
                self.assertEqual(result["certificate_sha256"], [self.digest])
                self.assertTrue(result["debug_signing_certificate"])

    def test_wrong_identity_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "does not match"):
            self.check(("V2 Signer: certificate SHA-256 digest: " + self.digest).encode(), "b" * 64)

    def test_missing_identity_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "public certificate identity"):
            self.check(b"Verifies\n")

    def test_failed_verifier_is_not_parsed(self):
        with patch.object(module.subprocess, "run", side_effect=subprocess.CalledProcessError(1, [])):
            with self.assertRaises(subprocess.CalledProcessError):
                module.public_signature(self.root / "app.apk", self.root, self.root)


if __name__ == "__main__":
    unittest.main()
