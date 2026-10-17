"""No native build: validate CLI and the actual subprocess argument boundary."""
import contextlib
import io
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import build_whisper as builder


class BuildJobsTests(unittest.TestCase):
    def test_existing_callers_keep_default_four(self):
        args = builder.parse_args(["--sdk", "unused", "--abi", "arm64-v8a"])
        self.assertEqual(args.jobs, 4)
        self.assertFalse(args.decoder_init_overlay)

    def test_explicit_single_job_and_both_abis(self):
        args = builder.parse_args(["--sdk", "unused", "--abi", "arm64-v8a", "--abi", "x86_64", "--jobs", "1"])
        self.assertEqual(args.jobs, 1)
        self.assertEqual(args.abi, ["arm64-v8a", "x86_64"])

    def test_invalid_count_is_rejected_before_build(self):
        for value in ("0", "-1", "1.5", "text"):
            with self.subTest(value=value), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                builder.parse_args(["--sdk", "unused", "--abi", "arm64-v8a", "--jobs", value])

    def test_actual_build_command_receives_selected_count_for_both_targets(self):
        environment = {"TASK_TEST": "controlled"}
        for target in ("linewise_whisper", "whisper-quantize"):
            with self.subTest(target=target), patch.object(builder.subprocess, "run") as run:
                builder.build_target(Path("cmake.exe"), Path("own-build"), target, 1, environment)
                run.assert_called_once_with(["cmake.exe", "--build", "own-build", "--target", target, "-j", "1"], check=True, env=environment)


if __name__ == "__main__":
    unittest.main()
