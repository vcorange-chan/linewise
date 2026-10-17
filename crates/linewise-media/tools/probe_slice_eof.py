"""Native libmpv logical EOF comparison for an independently verified WAV slice.

Two fresh players: audio-only clip and a longer video plus that external clip.
No end/range/seek controls, UI changes, models, or physical-audio measurements.
The private probe player is muted; it still requires a real audio output driver.
"""
import argparse
import ctypes
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import time
import uuid
import wave


class Event(ctypes.Structure):
    # Exact leading layout from the bundled mpv client.h.
    _fields_ = [("event_id", ctypes.c_int), ("error", ctypes.c_int),
                ("reply_userdata", ctypes.c_uint64), ("data", ctypes.c_void_p)]


class EndFile(ctypes.Structure):
    # Only the first two fields are consumed; no later ABI fields are read.
    _fields_ = [("reason", ctypes.c_int), ("error", ctypes.c_int)]


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def number(value):
    if value is None:
        return None
    try:
        result = float(value)
    except ValueError:
        return None
    return result if math.isfinite(result) else None


class Native:
    def __init__(self, path):
        self.directory = os.add_dll_directory(str(path.resolve().parent))
        self.lib = ctypes.CDLL(str(path.resolve()))
        self.lib.mpv_create.restype = ctypes.c_void_p
        self.lib.mpv_initialize.argtypes = [ctypes.c_void_p]
        self.lib.mpv_initialize.restype = ctypes.c_int
        self.lib.mpv_terminate_destroy.argtypes = [ctypes.c_void_p]
        for name in ("mpv_set_option_string", "mpv_set_property_string"):
            function = getattr(self.lib, name)
            function.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p]
            function.restype = ctypes.c_int
        self.lib.mpv_command.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_char_p)]
        self.lib.mpv_command.restype = ctypes.c_int
        self.lib.mpv_get_property_string.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
        self.lib.mpv_get_property_string.restype = ctypes.c_void_p
        self.lib.mpv_free.argtypes = [ctypes.c_void_p]
        self.lib.mpv_wait_event.argtypes = [ctypes.c_void_p, ctypes.c_double]
        self.lib.mpv_wait_event.restype = ctypes.POINTER(Event)

    @staticmethod
    def check(result, operation):
        if result < 0:
            raise RuntimeError(f"{operation}: native error {result}")

    def get(self, handle, name):
        value = self.lib.mpv_get_property_string(handle, name.encode())
        if not value:
            return None
        try:
            return ctypes.string_at(value).decode("utf-8")
        finally:
            self.lib.mpv_free(value)

    def command(self, handle, *items):
        values = (ctypes.c_char_p * (len(items) + 1))(*(item.encode("utf-8") for item in items), None)
        self.check(self.lib.mpv_command(handle, values), "command " + items[0])

    def events(self, handle):
        result = []
        while True:
            event = self.lib.mpv_wait_event(handle, 0).contents
            if event.event_id == 0:
                return result
            item = {"event_id": event.event_id, "error": event.error}
            if event.event_id == 7 and event.data:
                end = ctypes.cast(event.data, ctypes.POINTER(EndFile)).contents
                item.update(reason=end.reason, end_error=end.error)
            result.append(item)

    def wait_loaded(self, handle):
        events = []
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            recent = self.events(handle)
            events.extend(recent)
            if any(event["event_id"] == 8 for event in recent):
                return events
            if any(event["event_id"] == 7 for event in recent):
                raise RuntimeError("file ended before FILE_LOADED")
            time.sleep(0.005)
        raise RuntimeError("FILE_LOADED was not observed")

    def snapshot(self, handle, began):
        properties = {name: self.get(handle, name) for name in (
            "audio-pts", "time-pos", "pause", "eof-reached", "seeking", "current-ao", "idle-active")}
        return {"elapsed_ms": round((time.monotonic() - began) * 1000, 3),
                "audio_pts_seconds": number(properties["audio-pts"]),
                "time_pos_seconds": number(properties["time-pos"]), **properties}

    def trial(self, video, clip, clip_seconds):
        handle = self.lib.mpv_create()
        if not handle:
            raise RuntimeError("mpv_create failed")
        options = {"config": "no", "terminal": "no", "idle": "yes", "keep-open": "yes",
                   "pause": "yes", "vo": "null", "audio-display": "no", "mute": "yes"}
        report = {"case": "audio_only_natural_eof" if video is None else "long_video_external_short_clip",
                  "native_options": options, "range_controls_used": False,
                  "clip_playback_offset_seconds": 0, "production_video_alignment_applied": False,
                  "samples": [], "events": [], "audio_outputs_seen": [], "errors": []}
        try:
            for name, value in options.items():
                self.check(self.lib.mpv_set_option_string(handle, name.encode(), value.encode()), "option " + name)
            self.check(self.lib.mpv_initialize(handle), "initialize")
            self.command(handle, "loadfile", str((clip if video is None else video).resolve()), "replace")
            report["load_events"] = self.wait_loaded(handle)
            primary_duration = number(self.get(handle, "duration"))
            report["primary_duration_seconds_before_external"] = primary_duration
            if video is not None:
                if primary_duration is None or primary_duration <= clip_seconds + 0.2:
                    raise RuntimeError("explicit video must be longer than the clip by at least 200ms")
                self.command(handle, "audio-add", str(clip.resolve()), "select")
                deadline = time.monotonic() + 3
                while time.monotonic() < deadline:
                    selected = self.get(handle, "current-tracks/audio/external-filename")
                    if selected and Path(selected).resolve() == clip.resolve():
                        break
                    time.sleep(0.005)
                else:
                    raise RuntimeError("short external audio was not selected")
                report["selected_external_audio"] = selected
            report["mpv_version"] = self.get(handle, "mpv-version")
            report["duration_seconds_after_selection"] = number(self.get(handle, "duration"))
            report["before_play"] = self.snapshot(handle, time.monotonic())
            if report["before_play"]["eof-reached"] != "no":
                raise RuntimeError("new handle was not armed before playback")
            self.events(handle)  # consume pre-play reconfiguration events
            began = time.monotonic()
            self.check(self.lib.mpv_set_property_string(handle, b"pause", b"no"), "play")
            deadline = began + 4
            eof_at = None
            first_eof_snapshot = None
            eof_and_pause_at = None
            continued = None
            last_audio_pts = None
            while time.monotonic() < deadline:
                sample = self.snapshot(handle, began)
                report["samples"].append(sample)
                output = sample["current-ao"]
                if output is not None and output not in report["audio_outputs_seen"]:
                    report["audio_outputs_seen"].append(output)
                if sample["audio_pts_seconds"] is not None:
                    last_audio_pts = sample["audio_pts_seconds"]
                for event in self.events(handle):
                    report["events"].append({"elapsed_ms": sample["elapsed_ms"], **event})
                if sample["eof-reached"] == "yes" and eof_at is None:
                    eof_at = sample["elapsed_ms"]
                    first_eof_snapshot = sample
                if sample["eof-reached"] == "yes" and sample["pause"] == "yes" and eof_and_pause_at is None:
                    eof_and_pause_at = sample["elapsed_ms"]
                if (video is not None and continued is None and sample["time_pos_seconds"] is not None
                    and sample["time_pos_seconds"] > clip_seconds + 0.08
                    and sample["pause"] == "no" and sample["eof-reached"] == "no"):
                    continued = sample
                # eof-reached may be set while output buffers still advance.
                # Observe past both nominal media duration and the first flag;
                # neither this window nor pause=yes proves physical drainage.
                if (eof_at is not None and sample["elapsed_ms"] >= max(
                    eof_at + 500, ((primary_duration if primary_duration is not None else clip_seconds) + 0.3) * 1000)):
                    break
                time.sleep(0.01)
            report["terminal"] = self.snapshot(handle, began)
            report["natural_eof_observed"] = eof_at is not None
            report["first_eof_observed_elapsed_ms"] = eof_at
            report["first_eof_snapshot"] = first_eof_snapshot
            report["first_eof_and_pause_yes_elapsed_ms"] = eof_and_pause_at
            report["terminal_is_observation_window_end"] = True
            report["last_non_null_audio_pts_seconds"] = last_audio_pts
            report["video_continued_after_clip_duration"] = None if video is None else continued is not None
            report["video_continuation_observation"] = continued
            report["individual_external_audio_eof_event_measured"] = False
            report["end_file_events"] = [event for event in report["events"] if event["event_id"] == 7]
            if not report["audio_outputs_seen"] or any(output in ("null", "pcm") for output in report["audio_outputs_seen"]):
                raise RuntimeError("a real native audio output driver was not observed")
        except Exception as error:
            report["errors"].append(str(error))
        finally:
            self.lib.mpv_terminate_destroy(handle)
        return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--libmpv", type=Path, required=True)
    parser.add_argument("--client-header", type=Path, required=True)
    parser.add_argument("--video", type=Path, required=True)
    parser.add_argument("--clip", type=Path, required=True)
    parser.add_argument("--clip-report", type=Path, required=True)
    args = parser.parse_args()
    paths = [args.libmpv, args.client_header, args.video, args.clip, args.clip_report]
    if not all(path.is_file() for path in paths):
        raise ValueError("all runtime, header and fixture paths must be explicit existing files")
    descriptor = json.loads(args.clip_report.read_text(encoding="utf-8"))
    if digest(args.clip) != descriptor["clip_sha256"]:
        raise ValueError("clip bytes differ from the independent frame-slice report")
    with wave.open(str(args.clip), "rb") as clip:
        frames, rate, channels = clip.getnframes(), clip.getframerate(), clip.getnchannels()
        if (clip.getsampwidth() != 2 or frames != descriptor["clip_frames"] or rate != descriptor["sample_rate_hz"]
            or channels != descriptor["channels"] or frames != descriptor["range"]["end_frame"] - descriptor["range"]["start_frame"]):
            raise ValueError("clip format or frame range differs from its report")
    repo = Path(__file__).resolve().parents[3]
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    run = repo / "target/slice-eof-proof" / run_id
    run.mkdir(parents=True, exist_ok=False)
    (run / "probe-source.py").write_bytes(Path(__file__).read_bytes())
    source_hashes = {str(path.resolve()): digest(path) for path in paths}
    proof = {"run_id": run_id, "scope": "native_mpv_slice_eof_comparison", "physical_audio_measured": False,
             "speaker_stop_precision_verified": False, "pause_80ms_verified": False,
             "default_playback_changed": False, "probe_muted": True, "poll_interval_ms": 10,
             "null_clock_values_are_not_zero": True, "script_sha256": digest(Path(__file__)),
             "eof_flag_is_not_physical_buffer_drain_proof": True,
             "source_hashes": source_hashes, "clip_frames": frames, "clip_rate": rate,
             "clip_duration_seconds_exact_ratio": [frames, rate],
             "clip_source_layer": descriptor["source_layer"], "clip_source_sha256": descriptor["source_sha256"],
             "clip_global_origin_frame": descriptor["range"]["start_frame"],
             "clip_global_origin_seconds": descriptor["range"]["start_frame"] / rate,
             "clip_source_range": descriptor["range"], "trials": [], "errors": []}
    native = None
    try:
        native = Native(args.libmpv)
        for video in (None, args.video):
            trial = native.trial(video, args.clip, frames / rate)
            proof["trials"].append(trial)
            proof["errors"].extend(trial["errors"])
    except Exception as error:
        proof["errors"].append(str(error))
    finally:
        if native is not None:
            native.directory.close()
        proof["source_files_unchanged"] = all(digest(Path(path)) == expected for path, expected in source_hashes.items())
        if not proof["source_files_unchanged"]:
            proof["errors"].append("an input artifact changed during the probe")
        (run / "probe.json").write_text(json.dumps(proof, ensure_ascii=False, indent=2), encoding="utf-8")
        print(json.dumps({"run_id": run_id, "proof": str(run / "probe.json"), "errors": proof["errors"]}))
    if proof["errors"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
