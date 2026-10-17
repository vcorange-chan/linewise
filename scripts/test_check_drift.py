import importlib.util
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("check_drift", Path(__file__).with_name("check-drift.py"))
drift = importlib.util.module_from_spec(spec)
spec.loader.exec_module(drift)


class DriftTests(unittest.TestCase):
    def test_missing_and_empty_roots_fail(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1] / "target") as tmp:
            root = Path(tmp)
            self.assertEqual(drift.main(root), 1)
            (root / "Productmanager/docs/diagrams").mkdir(parents=True)
            self.assertEqual(drift.main(root), 1)

    def test_each_expected_directory_needs_a_pair(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1] / "target") as tmp:
            root = Path(tmp)
            for sub in ["Productmanager/docs", "Productmanager/docs/diagrams"]:
                d = root / sub
                d.mkdir(parents=True, exist_ok=True)
                (d / "sample.md").write_text("# Sample", encoding="utf8")
                (d / "sample.html").write_text("<h1>Sample</h1>", encoding="utf8")
            self.assertEqual(drift.main(root), 0)
            (root / "Productmanager/docs/diagrams/sample.html").unlink()
            self.assertEqual(drift.main(root), 1)


if __name__ == "__main__":
    unittest.main()
