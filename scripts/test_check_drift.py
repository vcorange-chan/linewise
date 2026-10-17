import importlib.util
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("check_drift", Path(__file__).with_name("check-drift.py"))
drift = importlib.util.module_from_spec(spec)
spec.loader.exec_module(drift)


class DriftTests(unittest.TestCase):
    def test_codex_decision_cannot_disappear_from_rendered_document(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1] / "target") as tmp:
            root = Path(tmp)
            md, html = root / "sample.md", root / "sample.html"
            md.write_text("# Decision\nADR-CODEX-06 local model import\n", encoding="utf8")
            html.write_text("<h1>Decision</h1><p>Older decision only.</p>", encoding="utf8")
            found = []
            drift.check_pair(md, html, found)
            self.assertTrue(any("ADR-CODEX-06" in item for item in found))

    def test_marker_number_requires_full_identity_and_preserves_u0_namespace(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1] / "target") as tmp:
            root = Path(tmp)
            md, html = root / "sample.md", root / "sample.html"
            md.write_text("# 决策记录\nADR-CODEX-06；ADR-U0-05。\n", encoding="utf8")
            html.write_text("<h1>决策记录</h1><p>ADR-CODEX-060；ADR-U0-05。</p>", encoding="utf8")
            found = []
            drift.check_pair(md, html, found)
            self.assertEqual(len(found), 1)
            self.assertIn("ADR-CODEX-06", found[0])
            html.write_text("<h1>决策记录</h1><p>ADR-CODEX-06；ADR-U0-05。</p>", encoding="utf8")
            found = []
            drift.check_pair(md, html, found)
            self.assertEqual(found, [])

    def test_heading_starting_with_a_decision_id_still_uses_heading_matching(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1] / "target") as tmp:
            root = Path(tmp)
            md, html = root / "sample.md", root / "sample.html"
            md.write_text("## ADR-CODEX-04 分块恢复边界\n", encoding="utf8")
            html.write_text("<h2>ADR-CODEX-04 分块恢复边界</h2>", encoding="utf8")
            found = []
            drift.check_pair(md, html, found)
            self.assertEqual(found, [])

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
