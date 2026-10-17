"""Probe official libmpv end/keep-open behavior; no application business rules.

Uses actual audio output and an explicit local video plus external WAV. Does not
change player buffer sizes, output exclusivity, source files, or shared course
boundaries. A native clock reading is not a physical audio loopback measurement.
"""

import argparse
import ctypes
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import time
import uuid


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--libmpv", type=Path, required=True)
    parser.add_argument("--video", type=Path, required=True)
    parser.add_argument("--audio", type=Path, required=True)
    args = parser.parse_args()
    for path in (args.libmpv, args.video, args.audio):
        if not path.is_file():
            raise ValueError("Explicit existing player and local media paths required")
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    repo = Path(__file__).resolve().parents[1]
    output = repo / "target/mpv-range-proof" / run_id
    output.mkdir(parents=True, exist_ok=False)
    report = {
        "run_id": run_id,
        "scope": "native_libmpv_local_range_probe",
        "physical_loopback": False,
        "libmpv": str(args.libmpv.resolve()),
        "video": str(args.video.resolve()),
        "external_audio": str(args.audio.resolve()),
        "clock_property": "audio-pts",
        "trials": [],
        "errors": [],
    }
    dependency_dir = os.add_dll_directory(str(args.libmpv.resolve().parent))
    mpv = ctypes.CDLL(str(args.libmpv.resolve()))
    mpv.mpv_create.restype = ctypes.c_void_p
    for name in ("mpv_set_option_string", "mpv_set_property_string"):
        function = getattr(mpv, name)
        function.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p]
        function.restype = ctypes.c_int
    mpv.mpv_initialize.argtypes = [ctypes.c_void_p]
    mpv.mpv_initialize.restype = ctypes.c_int
    mpv.mpv_command.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_char_p)]
    mpv.mpv_command.restype = ctypes.c_int
    mpv.mpv_get_property_string.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
    mpv.mpv_get_property_string.restype = ctypes.c_void_p
    mpv.mpv_free.argtypes = [ctypes.c_void_p]
    mpv.mpv_terminate_destroy.argtypes = [ctypes.c_void_p]
    handle = mpv.mpv_create()
    if not handle:
        raise RuntimeError("mpv_create failed")

    def check(result, operation):
        if result < 0:
            raise RuntimeError(f"{operation}: mpv error {result}")

    def get(name):
        value = mpv.mpv_get_property_string(handle, name.encode())
        if not value:
            return None
        try:
            return ctypes.string_at(value).decode("utf-8")
        finally:
            mpv.mpv_free(value)

    def set_property(name, value):
        check(mpv.mpv_set_property_string(handle, name.encode(), str(value).encode()), "set " + name)

    def command(*items):
        values = (ctypes.c_char_p * (len(items) + 1))(
            *(item.encode("utf-8") for item in items), None
        )
        check(mpv.mpv_command(handle, values), "command " + items[0])

    try:
        for name, value in {
            "config": "no", "terminal": "no", "idle": "yes",
            "keep-open": "yes", "pause": "yes", "vo": "null", "audio-display": "no",
        }.items():
            check(mpv.mpv_set_option_string(handle, name.encode(), value.encode()), "option " + name)
        check(mpv.mpv_initialize(handle), "initialize")
        command("loadfile", str(args.video.resolve()), "replace")
        deadline = time.monotonic() + 10
        while get("duration") is None and time.monotonic() < deadline:
            time.sleep(0.01)
        command("audio-add", str(args.audio.resolve()), "select")
        deadline = time.monotonic() + 5
        while get("current-tracks/audio/external-filename") is None and time.monotonic() < deadline:
            time.sleep(0.01)
        report["selected_external_audio"] = get("current-tracks/audio/external-filename")
        report["audio_output"] = get("current-ao")
        if not report["selected_external_audio"]:
            raise RuntimeError("No selected external audio track")
        for start, end in ((0.0, 0.4), (0.4, 0.8), (0.0, 0.4)):
            set_property("pause", "yes")
            set_property("end", end)
            command("seek", str(start), "absolute+exact")
            set_property("pause", "no")
            trial = {"start_seconds": start, "end_seconds": end, "samples": []}
            deadline = time.monotonic() + 4
            began = time.monotonic()
            while time.monotonic() < deadline:
                trial["samples"].append({
                    "elapsed_ms": round((time.monotonic() - began) * 1000),
                    "audio_pts": get("audio-pts"),
                    "pause": get("pause"),
                    "eof": get("eof-reached"),
                })
                if get("eof-reached") == "yes" and get("pause") == "yes":
                    break
                time.sleep(0.01)
            trial["at_end"] = {name: get(name) for name in ("audio-pts", "time-pos", "pause", "eof-reached")}
            time.sleep(0.3)
            trial["after_300_ms"] = {name: get(name) for name in ("audio-pts", "time-pos", "pause", "eof-reached")}
            trial["audio_output"] = get("current-ao")
            final_pts = trial["after_300_ms"]["audio-pts"]
            trial["final_error_ms"] = None if final_pts is None else round((float(final_pts) - end) * 1000, 3)
            report["trials"].append(trial)
            if trial["audio_output"] in (None, "null"):
                raise RuntimeError("No real audio output driver; refusing silent-output proof")
            if trial["at_end"]["eof-reached"] != "yes" or trial["at_end"]["pause"] != "yes":
                raise RuntimeError("Native range did not stop with EOF and pause")
    except Exception as error:
        report["errors"].append(str(error))
    finally:
        mpv.mpv_terminate_destroy(handle)
        dependency_dir.close()
        (output / "probe.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
        print(json.dumps({"output": str(output), "errors": report["errors"]}))
    if report["errors"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
