"""Stock libmpv hook/property capability probe with ao=null, no device audio.

Event receive QPC is deliberately not called engine-stop QPC. This does not
produce an NFR sample. Explicit fresh output and binaries keep evidence apart.
"""
import argparse
import ctypes as ct
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import time


class Event(ct.Structure):
    _fields_ = [("event_id", ct.c_int), ("error", ct.c_int),
                ("userdata", ct.c_uint64), ("data", ct.c_void_p)]


class Property(ct.Structure):
    _fields_ = [("name", ct.c_char_p), ("format", ct.c_int), ("data", ct.c_void_p)]


class Hook(ct.Structure):
    _fields_ = [("name", ct.c_char_p), ("id", ct.c_uint64)]


def require(value, message):
    if not value:
        raise RuntimeError(message)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--libmpv", required=True, type=Path)
    parser.add_argument("--audio", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    require(os.name == "nt", "Windows QPC required")
    require(args.libmpv.is_file() and args.audio.is_file(), "Explicit local inputs required")
    require(not args.output.exists(), "Fresh evidence output required")
    report = {"scope": "stock_client_API_capability_ao_null_no_physical_audio",
              "libmpv_sha256": sha(args.libmpv), "audio_sha256": sha(args.audio),
              "tool_sha256": sha(Path(__file__)), "scenarios": [], "errors": [],
              "actual_engine_stop_qpc_observed": False, "nfr_measured": False,
              "event_timestamps": "client_receive_QPC_not_native_transition_QPC"}
    dep = os.add_dll_directory(str(args.libmpv.resolve().parent))
    mpv = ct.CDLL(str(args.libmpv.resolve()))
    mpv.mpv_create.restype = ct.c_void_p
    mpv.mpv_initialize.argtypes = [ct.c_void_p]
    mpv.mpv_terminate_destroy.argtypes = [ct.c_void_p]
    mpv.mpv_free.argtypes = [ct.c_void_p]
    mpv.mpv_get_property_string.argtypes = [ct.c_void_p, ct.c_char_p]
    mpv.mpv_get_property_string.restype = ct.c_void_p
    mpv.mpv_set_option_string.argtypes = [ct.c_void_p, ct.c_char_p, ct.c_char_p]
    mpv.mpv_command.argtypes = [ct.c_void_p, ct.POINTER(ct.c_char_p)]
    mpv.mpv_observe_property.argtypes = [ct.c_void_p, ct.c_uint64, ct.c_char_p, ct.c_int]
    mpv.mpv_hook_add.argtypes = [ct.c_void_p, ct.c_uint64, ct.c_char_p, ct.c_int]
    mpv.mpv_hook_continue.argtypes = [ct.c_void_p, ct.c_uint64]
    mpv.mpv_wait_event.argtypes = [ct.c_void_p, ct.c_double]
    mpv.mpv_wait_event.restype = ct.POINTER(Event)
    kernel = ct.WinDLL("kernel32")
    kernel.QueryPerformanceCounter.argtypes = [ct.POINTER(ct.c_int64)]
    kernel.QueryPerformanceFrequency.argtypes = [ct.POINTER(ct.c_int64)]
    freq = ct.c_int64()
    require(kernel.QueryPerformanceFrequency(ct.byref(freq)), "QPC frequency unavailable")
    report["qpc_frequency"] = freq.value

    def qpc():
        raw = ct.c_int64()
        require(kernel.QueryPerformanceCounter(ct.byref(raw)), "QPC unavailable")
        return raw.value * 10_000_000 // freq.value

    def read(handle, name):
        ptr = mpv.mpv_get_property_string(handle, name.encode())
        if not ptr:
            return None
        try:
            return ct.string_at(ptr).decode("utf8")
        finally:
            mpv.mpv_free(ptr)

    def command(handle, *items):
        values = (ct.c_char_p * (len(items) + 1))(*(s.encode() for s in items), None)
        require(mpv.mpv_command(handle, values) >= 0, "Command failed")

    try:
        for keep in (True, False):
            handle = mpv.mpv_create()
            require(handle, "mpv_create failed")
            row = {"keep_open": keep, "events": [], "eof_snapshot": None}
            report["scenarios"].append(row)
            try:
                for name, value in {"config": "no", "terminal": "no", "ao": "null",
                                    "vo": "null", "idle": "yes", "pause": "no",
                                    "end": "0.4", "keep-open": "yes" if keep else "no"}.items():
                    require(mpv.mpv_set_option_string(handle, name.encode(), value.encode()) >= 0,
                            "Option failed: " + name)
                require(mpv.mpv_initialize(handle) >= 0, "initialize failed")
                report["mpv_version"] = read(handle, "mpv-version")
                report["mpv_configuration"] = read(handle, "mpv-configuration")
                for i, hook in enumerate((b"on_unload", b"on_after_end_file")):
                    require(mpv.mpv_hook_add(handle, 100 + i, hook, 0) >= 0, "Hook failed")
                require(mpv.mpv_observe_property(handle, 1, b"audio-pts", 5) >= 0,
                        "Audio observer failed")
                require(mpv.mpv_observe_property(handle, 2, b"eof-reached", 3) >= 0,
                        "EOF observer failed")
                command(handle, "loadfile", str(args.audio.resolve()), "replace")
                deadline = time.monotonic() + 4
                stopped = False
                while time.monotonic() < deadline:
                    event = mpv.mpv_wait_event(handle, .1).contents
                    received = qpc()
                    entry = {"event_id": event.event_id, "received_qpc_100ns": received}
                    if event.event_id == 22:
                        prop = ct.cast(event.data, ct.POINTER(Property)).contents
                        entry.update(name=prop.name.decode(), format=prop.format)
                        if prop.format == 5 and prop.data:
                            entry["audio_pts_seconds"] = ct.cast(prop.data, ct.POINTER(ct.c_double)).contents.value
                        if prop.format == 3 and prop.data:
                            entry["flag"] = bool(ct.cast(prop.data, ct.POINTER(ct.c_int)).contents.value)
                        if entry.get("name") == "eof-reached" and entry.get("flag"):
                            row["eof_snapshot"] = {"audio_pts": read(handle, "audio-pts"),
                                                   "pause": read(handle, "pause"),
                                                   "actual_ao": read(handle, "current-ao"),
                                                   "query_returned_qpc_100ns": qpc()}
                            if keep and not stopped:
                                row["stop_after_observed_eof"] = True
                                command(handle, "stop")
                                stopped = True
                    if event.event_id == 25:
                        hook = ct.cast(event.data, ct.POINTER(Hook)).contents
                        entry.update(hook=hook.name.decode(), audio_pts=read(handle, "audio-pts"),
                                     pause=read(handle, "pause"), query_returned_qpc_100ns=qpc())
                        require(mpv.mpv_hook_continue(handle, hook.id) >= 0, "Hook continue failed")
                    if event.event_id:
                        row["events"].append(entry)
                    if any(x.get("hook") == "on_after_end_file" for x in row["events"]):
                        break
                require(any(x.get("hook") == "on_unload" for x in row["events"]), "Unload hook missing")
                require(any(x.get("hook") == "on_after_end_file" for x in row["events"]), "After-end hook missing")
            finally:
                mpv.mpv_terminate_destroy(handle)
    except Exception as error:
        report["errors"].append(str(error))
    finally:
        dep.close()
    report["completed_at"] = datetime.now(timezone.utc).isoformat()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with args.output.open("x", encoding="utf8", newline="\n") as file:
        json.dump(report, file, indent=2)
        file.write("\n")
    print(json.dumps({"output": str(args.output), "errors": report["errors"]}))
    return 1 if report["errors"] else 0


if __name__ == "__main__":
    raise SystemExit(main())
