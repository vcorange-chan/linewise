"""Host preflight only. No test/target installation or device commands."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from verify_projection_receipt import OLD, validate_arguments


class ProjectionReceiptTests(unittest.TestCase):
    def test_old_only_read_is_explicitly_bounded(self):
        for state in ("needs_manual", "cancelled"):
            validate_arguments("a" * 64, state, None)

    def test_one_distinct_new_uuid_requires_cancelled_old_test(self):
        validate_arguments("a" * 64, "cancelled", "019a0000-0000-7000-8000-000000009991")

    def test_unknown_states_hashes_or_unbounded_ids_fail_closed(self):
        for sha, state, new in [(None, "needs_manual", None), ("bad", "cancelled", None),
                ("a" * 64, "active", None), ("a" * 64, "cancelled", OLD),
                ("a" * 64, "cancelled", "any"),
                ("a" * 64, "needs_manual", "019a0000-0000-7000-8000-000000009991")]:
            with self.subTest(state=state, new=new), self.assertRaises(ValueError):
                validate_arguments(sha, state, new)


if __name__ == "__main__":
    unittest.main()
