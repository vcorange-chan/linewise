"""Actual adapter TU with controlled Whisper ABI on an explicit Android target.

No model is loaded: the pinned public engine ABI is replaced by a deterministic
fixture. This tests window/session ownership, not recognition or app/FGS wiring.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import subprocess
import uuid
import wave


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--adb", type=Path, required=True)
    parser.add_argument("--device", required=True)
    parser.add_argument("--device-alias", required=True)
    parser.add_argument("--abi", choices=["x86_64", "arm64-v8a"], required=True)
    args = parser.parse_args()
    module = Path(__file__).resolve().parent
    repository = module.parents[2]
    vendor = repository / "target/vendor/whisper.cpp"
    ndk = args.sdk / "ndk/28.2.13676358/toolchains/llvm/prebuilt/windows-x86_64"
    sources = [module / name for name in ("src/main/cpp/local_whisper.cpp", "src/main/cpp/native_response.hpp",
        "src/main/cpp/native_publish.hpp", "src/main/cpp/native_session.hpp",
        "tests/cpp/native_chunk_response.cpp", "tests/cpp/native_session.cpp")]
    sources.append(vendor / "include/whisper.h")
    before = {str(path.relative_to(repository)): digest(path) for path in sources}
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid.uuid4().hex[:12]
    run = repository / "target/native-session" / run_id
    run.mkdir(parents=True, exist_ok=False)
    temporary = run / "tmp"; temporary.mkdir()
    environment = dict(os.environ, TEMP=str(temporary), TMP=str(temporary))
    binary = run / "native-session"
    target = {"x86_64": "x86_64-linux-android23", "arm64-v8a": "aarch64-linux-android23"}[args.abi]
    compilation = subprocess.run([str(ndk / "bin/clang++.exe"), "--target=" + target,
        "--sysroot=" + str(ndk / "sysroot"), "-std=c++17", "-Wall", "-Wextra", "-Werror", "-O1",
        "-fPIE", "-pie", "-static-libstdc++", "-I" + str(vendor / "include"), "-I" + str(vendor / "ggml/include"),
        str(module / "tests/cpp/native_session.cpp"), "-o", str(binary)], env=environment,
        capture_output=True, timeout=90)
    (run / "compile.log").write_bytes(compilation.stdout + compilation.stderr)
    if compilation.returncode: raise RuntimeError("Actual native session fixture compilation failed: " + str(run))
    for name, rate, channels, seconds in (("one.wav", 16000, 1, 1), ("two.wav", 16000, 1, 31), ("stereo.wav", 44100, 2, 31)):
        with wave.open(str(run / name), "wb") as pcm:
            pcm.setparams((channels, 2, rate, 0, "NONE", "not compressed"))
            if channels == 2:
                pcm.writeframes(b"\x00\x20" * channels * rate * 30 + b"\x00\x40" * channels * rate)
            else: pcm.writeframes(b"\x01\x00" * rate * seconds)

    def adb(*arguments):
        completed = subprocess.run([str(args.adb), "-s", args.device, *arguments], capture_output=True, timeout=60)
        if completed.returncode: raise RuntimeError("Explicit target session fixture operation failed")
        return completed.stdout

    remote = "/data/local/tmp/linewise-session-" + run_id
    adb("shell", "mkdir", remote)
    for name in (binary.name, "one.wav", "two.wav", "stereo.wav"):
        adb("push", str(run / name), remote + "/" + name)
    adb("shell", "chmod", "755", remote + "/" + binary.name)
    result = adb("shell", remote + "/" + binary.name, remote + "/one.wav", remote + "/two.wav", remote + "/stereo.wav", remote).decode("utf-8", "replace")
    (run / "test.log").write_text(result, encoding="utf-8")
    if "NATIVE_SESSION_OK cases=28 models_run=0 registry_empty=true" not in result:
        raise RuntimeError("Controlled session invariants failed: " + str(run))
    responses = {}
    for name in ("session_first", "session_last", "session_resume", "session_late_cancel", "session_stereo_resume",
                 "session_invalid_interval", "session_overlap", "session_text_mismatch", "session_projection_next",
                 "session_projection_after_invalid_utf8", "session_projection_after_negative_ticks"):
        raw = adb("exec-out", "cat", remote + "/" + name + ".json")
        value = json.loads(raw); (run / (name + ".json")).write_bytes(raw)
        if value["runtime"]["complete"] is not True or value["runtime"]["context_policy"] != "independent":
            raise RuntimeError("Incomplete or context-carrying session result")
        # Independent oracle: a resumed 30s+ chunk starts at zero in this raw;
        # Rust alone adds the original frame offset once.
        if value["segments"][0]["start"] != 0 or value["segments"][0]["end"] != 0.1:
            raise RuntimeError("Session raw uses a global or invented offset")
        diagnostic = value["runtime"]["word_evidence"]
        reason = {"session_invalid_interval": "non_positive_interval", "session_overlap": "start_before_previous", "session_text_mismatch": "text_mismatch"}.get(name)
        if reason:
            if value["segments"][0]["words"] or diagnostic["first_failure_code"] != reason:
                raise RuntimeError("Invalid word evidence was repaired or lost its numeric diagnostic")
        elif not value["segments"][0]["words"]:
            raise RuntimeError("Controlled valid word evidence was dropped")
        responses[name] = {"sha256": hashlib.sha256(raw).hexdigest(), "bytes": len(raw), "first_failure_code": diagnostic["first_failure_code"]}
    for name in ("session_projection_middle", "session_projection_invalid_utf8",
                 "session_projection_negative_ticks", "session_projection_late_cancel"):
        raw = adb("exec-out", "cat", remote + "/" + name + ".json")
        value = json.loads(raw); (run / (name + ".json")).write_bytes(raw)
        failure = value["failed_projection"]
        segments = failure["engine_segments"]
        if value["runtime"]["complete"] is not True or "segments" in value or failure["version"] != 1 or failure["code"] != "invalid_segment_evidence":
            raise RuntimeError("Projection raw invented a subtitle or lost completed engine evidence")
        if [segment["index"] for segment in segments] != list(range(len(segments))):
            raise RuntimeError("Projection raw lost original segment ordering")
        if name in ("session_projection_middle", "session_projection_late_cancel"):
            expected = [(0, 10), (10, 10), (20, 30)]
            if [(segment["t0_10ms"], segment["t1_10ms"]) for segment in segments] != expected or any(segment["text_bytes_hex"] != "2068656c6c6f" for segment in segments):
                raise RuntimeError("Zero-duration projection did not retain the full original engine result")
        elif name == "session_projection_invalid_utf8":
            if len(segments) != 2 or segments[1]["text_bytes_hex"] != "c328":
                raise RuntimeError("Invalid UTF8 was replaced or omitted")
            try:
                bytes.fromhex(segments[1]["text_bytes_hex"]).decode("utf-8")
            except UnicodeDecodeError:
                pass
            else:
                raise RuntimeError("Invalid UTF8 fixture no longer proves lossless hex retention")
        elif len(segments) != 2 or segments[1]["t0_10ms"] != -1 or segments[1]["t1_10ms"] != 10:
            raise RuntimeError("Signed illegal original ticks were clamped or stretched")
        if value["runtime"]["cancelled_after_completion"] is not (name == "session_projection_late_cancel"):
            raise RuntimeError("Late cancel was confused with an observed incomplete inference")
        responses[name] = {"sha256": hashlib.sha256(raw).hexdigest(), "bytes": len(raw),
            "projection_code": failure["code"], "engine_segments": len(segments)}
    if before != {str(path.relative_to(repository)): digest(path) for path in sources}:
        raise RuntimeError("Adapter sources changed during fixture")
    proof = {"run_id": run_id, "scope": "actual_android_adapter_controlled_whisper_abi_not_app_route",
        "passed": True, "cases": 28, "models_run": 0, "device": args.device_alias,
        "device_serial_sha256": hashlib.sha256(args.device.encode()).hexdigest(), "abi": args.abi,
        "sources": before, "binary_sha256": digest(binary), "responses": responses, "test_output": result.strip(),
        "outer_session_stop_proof_or_fgs_validation": False}
    (run / "summary.json").write_text(json.dumps(proof, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"passed": True, "cases": 28, "proof": str(run / "summary.json")}))


if __name__ == "__main__":
    main()
