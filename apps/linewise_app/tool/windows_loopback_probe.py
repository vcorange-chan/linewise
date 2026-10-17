"""One synthetic WASAPI endpoint-loopback session; diagnostic only.

Never changes product buffering or claims acoustic speaker measurements. Capture
and pause observations share Windows QPC. Raw samples and packet timestamps are
retained so threshold sensitivity can be recomputed without playing audio again.
"""
import argparse
import ctypes as ct
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import threading
import time
import uuid
import wave

import numpy as np


class Node(ct.Structure):
    pass


class NodeList(ct.Structure):
    pass


class NodeValue(ct.Union):
    _fields_ = [("string", ct.c_char_p), ("flag", ct.c_int),
                ("integer", ct.c_int64), ("double", ct.c_double),
                ("list", ct.POINTER(NodeList)), ("pointer", ct.c_void_p)]


Node._fields_ = [("u", NodeValue), ("format", ct.c_int)]
NodeList._fields_ = [("num", ct.c_int), ("values", ct.POINTER(Node)),
                    ("keys", ct.POINTER(ct.c_char_p))]


def node_value(node):
    if node.format == 1:
        return node.u.string.decode("utf8")
    if node.format == 7:
        value = node.u.list.contents
        return [node_value(value.values[i]) for i in range(value.num)]
    if node.format == 8:
        value = node.u.list.contents
        return {value.keys[i].decode("utf8"): node_value(value.values[i])
                for i in range(value.num)}
    raise ValueError(f"Unexpected device-list node type {node.format}")


def sha(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def analyze_capture(directory, report):
    entries = [json.loads(line) for line in
               (directory / "packets.jsonl").read_text(encoding="utf8").splitlines()]
    fmt = entries[0]
    raw = (directory / "capture.raw").read_bytes()
    packets = []
    rate, channels, bits = fmt["sample_rate"], fmt["channels"], fmt["bits_per_sample"]
    for item in entries[1:]:
        size = item["frames"] * fmt["block_align"]
        payload = memoryview(raw)[item["byte_offset"]:item["byte_offset"] + size]
        require(len(payload) == size, "Captured packet/raw bytes disagree")
        if fmt["subformat_tag"] == 3:
            values = np.frombuffer(payload, dtype="<f4").astype(np.float64)
        elif bits == 24:
            data = np.frombuffer(payload, dtype=np.uint8).reshape(-1, 3).astype(np.int32)
            integers = data[:, 0] | (data[:, 1] << 8) | (data[:, 2] << 16)
            values = ((integers ^ 0x800000) - 0x800000) / float(1 << 23)
        else:
            values = np.frombuffer(payload, dtype=f"<i{bits // 8}") / float(1 << (bits - 1))
        peaks = np.max(np.abs(values.reshape(-1, channels)), axis=1)
        require(np.isfinite(peaks).all(), "Nonfinite captured samples")
        timestamps = item["qpc_100ns"] + np.arange(item["frames"]) * (10_000_000 / rate)
        packets.append((item, timestamps, peaks))

    baseline = report["baseline"]
    require(not any(item["flags"] & 5 for item, times, _ in packets if len(times) and
                    times[-1] >= baseline["started_qpc_100ns"] and
                    times[0] <= baseline["stopped_qpc_100ns"]),
            "Silent baseline has invalid packet timestamps/discontinuity")
    baseline_peaks = [peaks[(times >= baseline["started_qpc_100ns"]) &
                            (times <= baseline["stopped_qpc_100ns"])]
                      for _, times, peaks in packets]
    baseline_peaks = [value for value in baseline_peaks if len(value)]
    require(bool(baseline_peaks), "No actually captured silent-baseline frames")
    baseline_max = max(float(value.max()) for value in baseline_peaks)
    storage_step = 2.0 ** (-23 if fmt["subformat_tag"] == 3 else
                           -(fmt["valid_bits"] or bits) + 1)
    threshold = max(baseline_max * 2, storage_step * 2)
    report["analysis"] = {
        "scope": "known_997Hz_synthetic_signal_only",
        "threshold_rule": "max(2 * observed silent-baseline peak, 2 * storage quantization step)",
        "baseline_frames": sum(len(value) for value in baseline_peaks),
        "baseline_peak": baseline_max,
        "storage_quantization_step": storage_step,
        "float32_step_note": "For float32 this is the ULP at full scale, not constant spacing at every amplitude",
        "nonzero_threshold": threshold,
        "threshold_sensitivity_factors": [0.5, 1.0, 2.0],
        "frame_time_resolution_ms": 1000 / rate,
        "timestamp_uncertainty": "Packet QPC is endpoint timestamp; hardware tap is unknown. Command-start and pause-confirm-return bound only the observed pause call, not the actual render/engine-stop instant",
        "attribution_limit": "System mix may contain other processes; quiet baseline does not prove no later unrelated audio. Inspect retained synthetic capture; do not generalize this threshold to other material.",
    }
    valid = []
    for trial in report["trials"]:
        window = [(item, times, peaks) for item, times, peaks in packets
                  if len(times) and times[-1] >= trial["play_qpc_100ns"] and
                  times[0] <= trial["observation_end_qpc_100ns"]]
        frame_data = [(times[(times >= trial["play_qpc_100ns"]) &
                             (times <= trial["observation_end_qpc_100ns"])],
                       peaks[(times >= trial["play_qpc_100ns"]) &
                             (times <= trial["observation_end_qpc_100ns"])])
                      for _, times, peaks in window]
        invalid_flags = [item["flags"] for item, _, _ in window if item["flags"] & 5]
        results = []
        for factor in [0.5, 1.0, 2.0]:
            last = [float(times[peaks > threshold * factor][-1])
                    for times, peaks in frame_data if np.any(peaks > threshold * factor)]
            last_frame = max(last) if last else None
            results.append({
                "threshold_factor": factor,
                "last_nonzero_qpc_100ns": last_frame,
                "delta_from_pause_confirmation_ms": None if last_frame is None else
                    (last_frame - trial["pause_confirmed_qpc_100ns"]) / 10_000,
                "pause_call_window_delta_interval_ms": None if last_frame is None else [
                    (last_frame - trial["pause_confirmed_qpc_100ns"]) / 10_000,
                    (last_frame - trial["pause_command_started_qpc_100ns"]) / 10_000],
            })
        peak = max((float(values.max()) for _, values in frame_data if len(values)), default=0)
        usable = not invalid_flags and results[1]["last_nonzero_qpc_100ns"] is not None and peak > threshold * 10
        trial["analysis"] = {"peak": peak, "bad_packet_flags": invalid_flags,
                             "measurable": usable, "sensitivity": results}
        if usable:
            valid.append(results[1]["delta_from_pause_confirmation_ms"])
    report["distribution"] = {
        "measurable_trials": len(valid), "attempted_trials": len(report["trials"]),
        "delta_from_pause_confirmation_ms": valid,
        "minimum_ms": min(valid) if valid else None,
        "maximum_ms": max(valid) if valid else None,
        "median_ms": float(np.median(valid)) if valid else None,
        "p95_ms": float(np.percentile(valid, 95)) if valid else None,
        "hard_gate": False,
    }
    report["measurement_completed"] = len(valid) == len(report["trials"]) and bool(valid)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture-exe", type=Path, required=True)
    parser.add_argument("--libmpv", type=Path, required=True)
    parser.add_argument("--output-root", type=Path, required=True)
    parser.add_argument("--trials", type=int, default=8)
    args = parser.parse_args()
    require(os.name == "nt", "Windows QPC/WASAPI required")
    require(1 <= args.trials <= 30, "Diagnostic trials must be 1..30")
    require(args.capture_exe.is_file() and args.libmpv.is_file(), "Explicit binaries required")
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    directory = args.output_root.resolve() / run_id
    directory.mkdir(parents=True, exist_ok=False)
    report = {"schema_version": 2, "run_id": run_id,
              "scope": "wasapi_endpoint_digital_loopback_synthetic_diagnostic",
              "metric": "last_nonzero_minus_pause_confirmation_proxy",
              "actual_engine_stop_qpc_observed": False,
              "requested_actual_engine_stop_drain_measurement_completed": False,
              "physical_speaker_measurement": False, "hard_gate": False,
              "product_buffer_changed": False, "trials": [], "errors": [],
              "synthetic_source": {"frequency_hz": 997, "sample_rate": 48000,
                                   "amplitude": 0.15, "duration_ms": 1200},
              "capture_exe_sha256": sha(args.capture_exe), "libmpv_sha256": sha(args.libmpv)}
    report["tool_sources_sha256"] = {
        path.name: sha(path) for path in [Path(__file__),
            Path(__file__).with_name("windows_loopback_capture.cpp")]}
    report["windows_version"] = list(os.sys.getwindowsversion())
    rate = 48000
    tone = directory / "known-signal.wav"
    silence = directory / "known-silence.wav"
    for path, values in [(tone, np.sin(np.arange(int(rate * 1.2)) * (2 * np.pi * 997 / rate)) * 0.15),
                         (silence, np.zeros(rate))]:
        with wave.open(str(path), "wb") as output:
            output.setparams((1, 2, rate, 0, "NONE", "not compressed"))
            output.writeframes(np.rint(values * 32767).astype("<i2").tobytes())
    report["source_sha256"] = sha(tone)
    kernel = ct.WinDLL("kernel32", use_last_error=True)
    kernel.QueryPerformanceCounter.argtypes = [ct.POINTER(ct.c_int64)]
    kernel.QueryPerformanceFrequency.argtypes = [ct.POINTER(ct.c_int64)]
    frequency = ct.c_int64()
    require(kernel.QueryPerformanceFrequency(ct.byref(frequency)) != 0, "QPC unavailable")

    def qpc():
        value = ct.c_int64()
        require(kernel.QueryPerformanceCounter(ct.byref(value)) != 0, "QPC read failed")
        return value.value * 10_000_000 // frequency.value

    capture = None
    handle = None
    stop = directory / "stop.capture"
    capture_log = (directory / "capture.stderr.log").open("w", encoding="utf8")
    dependency = os.add_dll_directory(str(args.libmpv.resolve().parent))
    mpv = ct.CDLL(str(args.libmpv.resolve()))
    mpv.mpv_create.restype = ct.c_void_p
    for name in ["mpv_set_option_string", "mpv_set_property_string"]:
        getattr(mpv, name).argtypes = [ct.c_void_p, ct.c_char_p, ct.c_char_p]
        getattr(mpv, name).restype = ct.c_int
    mpv.mpv_initialize.argtypes = [ct.c_void_p]
    mpv.mpv_initialize.restype = ct.c_int
    mpv.mpv_get_property_string.argtypes = [ct.c_void_p, ct.c_char_p]
    mpv.mpv_get_property_string.restype = ct.c_void_p
    mpv.mpv_get_property.argtypes = [ct.c_void_p, ct.c_char_p, ct.c_int, ct.c_void_p]
    mpv.mpv_get_property.restype = ct.c_int
    mpv.mpv_free_node_contents.argtypes = [ct.POINTER(Node)]
    mpv.mpv_free.argtypes = [ct.c_void_p]
    mpv.mpv_command.argtypes = [ct.c_void_p, ct.POINTER(ct.c_char_p)]
    mpv.mpv_command.restype = ct.c_int
    mpv.mpv_terminate_destroy.argtypes = [ct.c_void_p]

    def check(result):
        require(result >= 0, f"libmpv error {result}")

    def get(name):
        value = mpv.mpv_get_property_string(handle, name.encode())
        if not value:
            return None
        try:
            return ct.string_at(value).decode("utf8")
        finally:
            mpv.mpv_free(value)

    def put(name, value):
        check(mpv.mpv_set_property_string(handle, name.encode(), str(value).encode()))

    def command(*items):
        values = (ct.c_char_p * (len(items) + 1))(*(item.encode("utf8") for item in items), None)
        check(mpv.mpv_command(handle, values))

    def pause():
        began = qpc()
        put("pause", "yes")
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            if get("pause") == "yes":
                return began, qpc()
            time.sleep(0.001)
        raise RuntimeError("Native pause was not confirmed")

    try:
        capture = subprocess.Popen([str(args.capture_exe.resolve()), str(directory), str(stop), "180"],
                                   stdout=subprocess.PIPE, stderr=capture_log, text=True,
                                   encoding="utf8", creationflags=subprocess.CREATE_NO_WINDOW)
        ready = []
        reader = threading.Thread(target=lambda: ready.append(capture.stdout.readline()), daemon=True)
        reader.start()
        reader.join(10)
        require(bool(ready) and bool(ready[0]), "Loopback recorder did not become ready")
        fmt = json.loads(ready[0])
        report["capture_format"] = fmt
        require(fmt["qpc_frequency"] == frequency.value, "QPC frequency mismatch")
        handle = mpv.mpv_create()
        require(bool(handle), "mpv_create failed")
        options = {"config": "no", "terminal": "no", "idle": "yes", "vo": "null",
                   "pause": "yes", "keep-open": "yes", "audio-display": "no",
                   "audio-fallback-to-null": "no"}
        for name, value in options.items():
            check(mpv.mpv_set_option_string(handle, name.encode(), value.encode()))
        check(mpv.mpv_initialize(handle))
        report["mpv_version"] = get("mpv-version")
        report["mpv_configuration"] = get("mpv-configuration")
        devices = Node()
        check(mpv.mpv_get_property(handle, b"audio-device-list", 6, ct.byref(devices)))
        try:
            device_list = node_value(devices)
        finally:
            mpv.mpv_free_node_contents(ct.byref(devices))
        guid = re.findall(r"\{[0-9a-fA-F-]{36}\}", fmt["endpoint_id"])[-1].lower()
        matches = [entry["name"] for entry in device_list
                   if entry["name"].startswith("wasapi/") and guid in entry["name"].lower()]
        require(len(matches) == 1, "Cannot uniquely match captured endpoint to mpv output")
        put("audio-device", matches[0])
        report["forced_audio_device"] = matches[0]
        command("loadfile", str(silence), "replace")
        time.sleep(0.15)
        put("pause", "no")
        baseline_start = qpc() + 500_000
        time.sleep(0.3)
        baseline_stop, _ = pause()
        report["baseline"] = {"started_qpc_100ns": baseline_start,
                              "stopped_qpc_100ns": baseline_stop}
        time.sleep(0.5)
        require(get("current-ao") == "wasapi", "Actual output backend is not WASAPI")
        report["actual_audio_output"] = get("current-ao")
        report["native_audio_buffer_seconds"] = get("audio-buffer")
        report["native_volume"] = get("volume")
        report["actual_audio_output_parameters"] = get("audio-out-params")
        command("loadfile", str(tone), "replace")
        time.sleep(0.2)
        for trial in range(args.trials):
            pause()
            command("seek", "0", "absolute+exact")
            time.sleep(0.05)
            require(get("seeking") == "no", "Could not arm synthetic signal")
            began = qpc()
            put("pause", "no")
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                value = get("audio-pts")
                if value is not None and float(value) >= 0.4:
                    break
                time.sleep(0.002)
            else:
                raise RuntimeError("Synthetic signal never reached the diagnostic pause point")
            started, confirmed = pause()
            item = {"trial": trial + 1, "play_qpc_100ns": began,
                    "pause_command_started_qpc_100ns": started,
                    "pause_confirmed_qpc_100ns": confirmed,
                    "pause_command_and_confirmation_elapsed_ms": (confirmed - started) / 10000,
                    "audio_pts_at_confirmation": get("audio-pts")}
            time.sleep(0.55)
            item["observation_end_qpc_100ns"] = qpc()
            report["trials"].append(item)
    except Exception as error:
        report["errors"].append(str(error))
    finally:
        if handle:
            mpv.mpv_terminate_destroy(handle)
        if capture:
            stop.touch(exist_ok=False)
            try:
                remaining, _ = capture.communicate(timeout=10)
                report["capture_stdout_tail"] = remaining.strip()
                report["capture_exit_code"] = capture.returncode
            except subprocess.TimeoutExpired:
                capture.kill()
                capture.communicate()
                report["errors"].append("Owned capture process did not stop in time")
        capture_log.close()
        dependency.close()
    if not report["errors"]:
        try:
            require(report["capture_exit_code"] == 0, "Capture helper failed")
            analyze_capture(directory, report)
        except Exception as error:
            report["errors"].append(str(error))
    report["completed_at"] = datetime.now(timezone.utc).isoformat()
    (directory / "diagnostic.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf8")
    print(json.dumps({"run_id": run_id, "errors": report["errors"],
                      "measurement_completed": report.get("measurement_completed", False)}))
    return 0 if report.get("measurement_completed") and not report["errors"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
