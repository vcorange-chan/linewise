"""Probe official libmpv end/keep-open behavior; no application business rules.

Uses actual audio output and an explicit local video plus external WAV. Does not
change player buffer sizes, output exclusivity, source files, or shared course
boundaries. A native clock reading is not a physical audio loopback measurement.
"""

import argparse
import ctypes
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import time
import uuid
import wave


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--libmpv", type=Path, required=True)
    parser.add_argument("--video", type=Path, required=True)
    parser.add_argument("--audio", type=Path, required=True)
    parser.add_argument("--short", action="store_true", help="Probe 1/5/20ms startup/completion ranges")
    parser.add_argument("--pcm-range", nargs=2, type=float, metavar=("START", "END"), help="Separate PCM-output sample-count proof; never physical-output proof")
    parser.add_argument("--no-initial-audio-sync", action="store_true", help="Compare documented start/seek sample trimming; probe only")
    parser.add_argument("--audio-only", action="store_true", help="Compare a separate audio player with video/external-track mode; probe only")
    args = parser.parse_args()
    for path in (args.libmpv, args.video, args.audio):
        if not path.is_file():
            raise ValueError("Explicit existing player and local media paths required")
    if args.pcm_range and (args.short or not 0 <= args.pcm_range[0] < args.pcm_range[1]):
        raise ValueError("Use one positive PCM range, separately from --short")
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    repo = Path(__file__).resolve().parents[1]
    output = repo / "target/mpv-range-proof" / run_id
    output.mkdir(parents=True, exist_ok=False)
    report = {
        "run_id": run_id,
        "scope": "native_libmpv_pcm_sample_range_probe" if args.pcm_range else "native_libmpv_local_range_probe",
        "physical_loopback": False,
        "audio_stop_precision_verified": False,
        "audio_only": args.audio_only,
        "libmpv": str(args.libmpv.resolve()),
        "video": str(args.video.resolve()),
        "external_audio": str(args.audio.resolve()),
        "clock_property": "audio-pts",
        "trials": [],
        "errors": [],
    }
    def digest(path):
        with path.open("rb") as source:
            return hashlib.file_digest(source, "sha256").hexdigest()

    report["source_hashes"] = {str(path.resolve()): digest(path) for path in (args.video, args.audio)}
    report["libmpv_sha256"] = digest(args.libmpv)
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
        options = {
            "config": "no", "terminal": "no", "idle": "yes",
            "keep-open": "yes", "pause": "yes", "vo": "null", "audio-display": "no",
            # Match media_kit's existing seek configuration; this is not a new
            # product latency or buffering setting.
            "hr-seek": "yes", "hr-seek-framedrop": "no",
        }
        if args.no_initial_audio_sync:
            options["initial-audio-sync"] = "no"
        if args.pcm_range:
            with wave.open(str(args.audio), "rb") as source:
                if source.getsampwidth() != 2 or source.getnchannels() not in (1, 2):
                    raise ValueError("PCM proof requires PCM16 mono/stereo source")
                options.update({
                    "ao": "pcm", "ao-pcm-file": str(output / "range.wav"),
                    "audio-format": "s16", "audio-samplerate": str(source.getframerate()),
                    "audio-channels": "mono" if source.getnchannels() == 1 else "stereo",
                })
        for name, value in options.items():
            check(mpv.mpv_set_option_string(handle, name.encode(), value.encode()), "option " + name)
        report["native_options"] = options
        check(mpv.mpv_initialize(handle), "initialize")
        command("loadfile", str((args.audio if args.audio_only else args.video).resolve()), "replace")
        deadline = time.monotonic() + 10
        while get("duration") is None and time.monotonic() < deadline:
            time.sleep(0.01)
        if not args.audio_only:
            command("audio-add", str(args.audio.resolve()), "select")
            deadline = time.monotonic() + 5
            while get("current-tracks/audio/external-filename") is None and time.monotonic() < deadline:
                time.sleep(0.01)
        report["selected_external_audio"] = get("current-tracks/audio/external-filename")
        report["audio_output"] = get("current-ao")
        if not args.audio_only and not report["selected_external_audio"]:
            raise RuntimeError("No selected external audio track")
        ranges = [args.pcm_range] if args.pcm_range else (
            ((0.0, 0.001), (0.001, 0.006), (0.006, 0.026)) if args.short
            else ((0.0, 0.4), (0.4, 0.8), (0.0, 0.4))
        )
        for start, end in ranges:
            set_property("pause", "yes")
            set_property("end", end)
            command("seek", str(start), "absolute+exact")
            # Arm before play, rather than relying on catching a later event.
            # Otherwise a stale prior EOF or a sub-poll-duration completion can
            # be misclassified as a successful new playback generation.
            deadline = time.monotonic() + 2
            while (get("seeking") == "yes" or get("eof-reached") == "yes") and time.monotonic() < deadline:
                time.sleep(0.001)
            armed_eof = get("eof-reached")
            if armed_eof != "no" or get("seeking") != "no":
                report["arm_failure"] = {
                    "start_seconds": start, "end_seconds": end,
                    **{name: get(name) for name in ("audio-pts", "time-pos", "pause", "eof-reached", "seeking")},
                }
                raise RuntimeError("Could not arm a new playback generation before play")
            set_property("pause", "no")
            trial = {"start_seconds": start, "end_seconds": end, "armed_eof_before_play": armed_eof, "samples": []}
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
            trial["completed_in_first_poll"] = len(trial["samples"]) == 1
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
        report["source_files_unchanged"] = all(
            digest(Path(path)) == original for path, original in report["source_hashes"].items()
        )
        if not report["source_files_unchanged"]:
            report["errors"].append("A full source media file changed during the probe")
        if args.pcm_range and not report["errors"]:
            try:
                with wave.open(str(args.audio), "rb") as source, wave.open(str(output / "range.wav"), "rb") as rendered:
                    start, end = args.pcm_range
                    rate = rendered.getframerate()
                    target_frames = round((end - start) * rate)
                    duration_error = abs(rendered.getnframes() - target_frames) * 1000 / rate
                    report["pcm_range"] = {
                        "sample_rate": rate, "channels": rendered.getnchannels(),
                        "actual_frames": rendered.getnframes(), "target_frames": target_frames,
                        "decoded_duration_error_ms": duration_error,
                        "duration_within_2_ms": duration_error <= 2,
                    }
                    if duration_error > 2:
                        report["errors"].append("PCM decoded range duration differs by more than 2ms")
            except Exception as error:
                report["errors"].append("PCM output verification: " + str(error))
        (output / "probe.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
        print(json.dumps({"output": str(output), "errors": report["errors"]}))
    if report["errors"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
