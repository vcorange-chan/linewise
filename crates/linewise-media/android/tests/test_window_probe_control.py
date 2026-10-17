"""Host-only process-control checks. No device or inference calls."""
import importlib.util
import io
from pathlib import Path
import subprocess
import unittest
from unittest.mock import Mock, patch

spec = importlib.util.spec_from_file_location(
    "probe", Path(__file__).resolve().parents[1] / "probe_whisper_window.py")
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)


class Process:
    def __init__(self, running):
        self.stdin = io.BytesIO()
        self.running = running
        self.waits = 0

    def poll(self):
        return None if self.running else 0

    def wait(self, timeout):
        self.waits += 1
        if timeout == .5 and self.running:
            raise subprocess.TimeoutExpired("own-helper", timeout)
        self.running = False
        return 0


class ControlTests(unittest.TestCase):
    identity = {"pid": 12345, "start_token": "678", "executable": "/own/probe"}

    def test_exact_incarnation_killed_and_confirmed_absent(self):
        process, shell = Process(True), Mock()
        with patch.object(probe, "read_identity", side_effect=[self.identity, None]):
            self.assertTrue(probe.settle_process(process, self.identity, shell))
        shell.assert_called_once_with("kill", "-KILL", "12345", timeout=5)
        self.assertTrue(process.stdin.closed)
        self.assertEqual(process.waits, 2)

    def test_reused_pid_is_never_killed(self):
        process, shell = Process(True), Mock()
        other = dict(self.identity, start_token="999")
        with patch.object(probe, "read_identity", return_value=other):
            self.assertTrue(probe.settle_process(process, self.identity, shell))
        shell.assert_not_called()

    def test_unknown_pid_closes_gate_and_does_not_guess(self):
        process, shell = Process(True), Mock()
        with self.assertRaisesRegex(AssertionError, "Unknown process identity"):
            probe.settle_process(process, None, shell)
        self.assertTrue(process.stdin.closed)
        shell.assert_not_called()

    def test_reported_adb_exit_does_not_hide_live_helper(self):
        with patch.object(probe, "read_identity", return_value=self.identity):
            with self.assertRaisesRegex(AssertionError, "has not exited"):
                probe.settle_process(Process(False), self.identity, Mock())

    def test_normal_exit_is_confirmed_without_kill(self):
        shell = Mock()
        with patch.object(probe, "read_identity", return_value=None):
            self.assertTrue(probe.settle_process(Process(False), self.identity, shell))
        shell.assert_not_called()


if __name__ == "__main__":
    unittest.main()
