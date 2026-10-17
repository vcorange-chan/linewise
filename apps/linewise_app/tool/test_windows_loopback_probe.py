"""Independent frame/time oracles; no audio device or model is used."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

import numpy as np

SPEC = importlib.util.spec_from_file_location(
    "loopback_probe", Path(__file__).with_name("windows_loopback_probe.py"))
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class CaptureTimingOracle(unittest.TestCase):
    def fixture(self, root, *, flags=0, baseline_flags=0, signal=True, baseline_noise=False):
        rate = 48000
        began = 1_000_000_000
        values = np.zeros((1200, 2), dtype="<f4")
        if signal:
            values[100:550] = 0.125
        if baseline_noise:
            values[:100] = 0.25
        (root / "capture.raw").write_bytes(values.tobytes())
        fmt = {"type": "format", "sample_rate": rate, "channels": 2,
               "bits_per_sample": 32, "valid_bits": 32,
               "subformat_tag": 3, "block_align": 8}
        baseline_packet = {"type": "packet", "frames": 100, "byte_offset": 0,
                           "flags": baseline_flags, "qpc_100ns": began}
        packet = {"type": "packet", "frames": 1100, "byte_offset": 800,
                  "flags": flags, "qpc_100ns": began + 100 * 10_000_000 / rate}
        (root / "packets.jsonl").write_text(
            json.dumps(fmt) + "\n" + json.dumps(baseline_packet) + "\n" +
            json.dumps(packet) + "\n", encoding="utf8")
        at = lambda frame: began + frame * 10_000_000 / rate
        return {"baseline": {"started_qpc_100ns": at(0),
                             "stopped_qpc_100ns": at(99)},
                "trials": [{"play_qpc_100ns": at(100),
                            "observation_end_qpc_100ns": at(1199),
                            "pause_command_started_qpc_100ns": at(stop - 2),
                            "pause_confirmed_qpc_100ns": at(stop)}
                           for stop in (500, 600)]}

    def check(self, **options):
        target = Path(__file__).resolve().parents[3] / "target"
        target.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="loopback-oracle-", dir=target) as name:
            root = Path(name).resolve()
            self.assertEqual(root.parent, target.resolve())
            report = self.fixture(root, **options)
            MODULE.analyze_capture(root, report)
            return report

    def test_exact_last_frame_and_negative_values_are_not_clamped(self):
        report = self.check()
        self.assertTrue(report["measurement_completed"])
        observed = report["distribution"]["delta_from_pause_confirmation_ms"]
        # Frame 549 is last nonzero. Two confirmations are at frame500/600.
        self.assertAlmostEqual(observed[0], 49 / 48, places=7)
        self.assertAlmostEqual(observed[1], -51 / 48, places=7)
        self.assertFalse(report["distribution"]["hard_gate"])
        sample = report["trials"][0]["analysis"]["sensitivity"][1]
        self.assertNotIn("engine_stop_uncertainty_interval_ms", sample)
        self.assertAlmostEqual(sample["pause_call_window_delta_interval_ms"][0],
                               49 / 48, places=7)
        self.assertAlmostEqual(sample["pause_call_window_delta_interval_ms"][1],
                               51 / 48, places=7)

    def test_timestamp_error_cannot_turn_into_zero_delay(self):
        report = self.check(flags=4)
        self.assertFalse(report["measurement_completed"])
        self.assertIsNone(report["distribution"]["maximum_ms"])
        self.assertEqual(report["distribution"]["measurable_trials"], 0)

    def test_missing_signal_and_contaminated_baseline_are_not_success(self):
        self.assertFalse(self.check(signal=False)["measurement_completed"])
        self.assertFalse(self.check(baseline_noise=True)["measurement_completed"])

    def test_unreliable_baseline_time_is_rejected(self):
        with self.assertRaisesRegex(RuntimeError, 'baseline has invalid'):
            self.check(baseline_flags=4)


if __name__ == "__main__":
    unittest.main()
