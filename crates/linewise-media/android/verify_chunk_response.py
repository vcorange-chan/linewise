"""Run the actual C++ adapter with a controlled Whisper ABI on Android; no model."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import subprocess
import uuid
import wave


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--adb", type=Path, required=True)
    parser.add_argument("--device", default="emulator-5554")
    options = parser.parse_args()
    module = Path(__file__).resolve().parent
    repository = module.parents[2]
    vendor = repository / "target/vendor/whisper.cpp"
    ndk = options.sdk / "ndk/28.2.13676358/toolchains/llvm/prebuilt/windows-x86_64"
    compiler = ndk / "bin/clang++.exe"
    sources = [module / "src/main/cpp/local_whisper.cpp", module / "src/main/cpp/native_response.hpp",
               module / "tests/cpp/native_chunk_response.cpp", vendor / "include/whisper.h", module / "src/main/cpp/native_publish.hpp", module / "src/main/cpp/native_session.hpp"]
    before = {str(path.relative_to(repository)): sha(path) for path in sources}
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid.uuid4().hex[:12]
    output = repository / "target/native-chunk-response" / run_id
    output.mkdir(parents=True, exist_ok=False)
    temporary = output / "tmp"
    temporary.mkdir()
    environment = os.environ.copy()
    environment["TEMP"] = environment["TMP"] = str(temporary)
    binary = output / "native-chunk-response"
    compile_result = subprocess.run([
        str(compiler), "--target=x86_64-linux-android23", "--sysroot=" + str(ndk / "sysroot"),
        "-std=c++17", "-Wall", "-Wextra", "-Werror", "-O1", "-fPIE", "-pie", "-static-libstdc++",
        "-I" + str(vendor / "include"), "-I" + str(vendor / "ggml/include"),
        str(sources[2]), "-o", str(binary),
    ], capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=90, env=environment)
    (output / "compile.log").write_text(compile_result.stdout + compile_result.stderr, encoding="utf-8")
    if compile_result.returncode:
        raise RuntimeError(f"Controlled adapter compilation failed: {output / 'compile.log'}")
    for name, seconds in (("one.wav", 1), ("two.wav", 31)):
        with wave.open(str(output / name), "wb") as writer:
            writer.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            writer.writeframes(b"\x01\x00" * (seconds * 16000))

    def adb(*args):
        return subprocess.run([str(options.adb), "-s", options.device, *args],
                              check=True, capture_output=True, timeout=30).stdout

    remote = "/data/local/tmp/linewise-chunk-" + run_id
    adb("shell", "mkdir", remote)
    for name in (binary.name, "one.wav", "two.wav"):
        adb("push", str(output / name), remote + "/" + name)
    adb("shell", "chmod", "755", remote + "/" + binary.name)
    result = adb("shell", remote + "/" + binary.name, remote + "/one.wav", remote + "/two.wav", remote).decode("utf-8", "replace")
    (output / "test.log").write_text(result, encoding="utf-8")
    if "NATIVE_CHUNK_RESPONSE_OK cases=13 models_run=0" not in result:
        raise RuntimeError("Controlled native adapter did not finish all cases")

    expectations = {
        "last_chunk_late_cancel": (True, True, 1),
        "cancel_during_last_extract": (True, True, 1),
        "complete_two_chunks": (True, False, 2),
        "last_chunk_late_cancel_two": (True, True, 2),
        "prefix_cancel": (False, False, 1),
        "prefix_engine_abort": (False, False, 1),
        "prefix_zero_return_abort": (False, False, 1),
        "prefix_engine_failure": (False, False, 1),
        "prefix_invalid_later_segment": (False, False, 1),
    }
    artifacts = {}
    for name, (complete, late_cancel, count) in expectations.items():
        raw = adb("exec-out", "cat", remote + "/" + name + ".json")
        path = output / (name + ".json")
        path.write_bytes(raw)
        value = json.loads(raw)
        runtime = value["runtime"]
        if runtime["complete"] is not complete or runtime["cancelled_after_completion"] is not late_cancel:
            raise RuntimeError(f"Completion metadata differs for {name}")
        if "cancelled_after_completion" in value:
            raise RuntimeError("Cancellation metadata leaked into business root")
        field = "segments" if complete else "partial_segments"
        absent = "partial_segments" if complete else "segments"
        if absent in value or len(value[field]) != count:
            raise RuntimeError(f"Unsafe response envelope for {name}")
        if not complete:
            expected_code = "chunk_failed" if name in ("prefix_engine_failure", "prefix_invalid_later_segment") else "cancelled"
            if runtime["completed_frames"] != 480000 or runtime["total_frames"] != 496000 or runtime["code"] != expected_code:
                raise RuntimeError(f"Partial evidence bounds differ for {name}")
        for index, segment in enumerate(value[field]):
            if segment["text"] != " hello" or segment["start"] != index * 30 or segment["end"] != index * 30 + 0.1:
                raise RuntimeError(f"Completed chunk evidence differs for {name}")
            if len(segment["words"]) != 1 or segment["words"][0]["word"] != segment["text"]:
                raise RuntimeError(f"Word evidence differs for {name}")
        artifacts[name] = {"sha256": sha(path), "byte_len": len(raw), "complete": complete,
                           "segments": count, "cancelled_after_completion": late_cancel}
    after = {str(path.relative_to(repository)): sha(path) for path in sources}
    if before != after:
        raise RuntimeError("Adapter source changed during proof")
    summary = {"run_id": run_id, "scope": "actual_android_cpp_adapter_controlled_whisper_abi",
               "passed": True, "cases": 13, "sources": before, "sources_unchanged": True,
               "compiler_sha256": sha(compiler), "binary_sha256": sha(binary),
               "abi": adb("shell", "getprop", "ro.product.cpu.abi").decode().strip(),
               "device_sdk": adb("shell", "getprop", "ro.build.version.sdk").decode().strip(),
               "test_output": result.strip(), "artifacts": artifacts, "models_run": 0,
               "actual_whisper_inference": False, "apk_or_rust_queue_validation": False,
               "size_policy": {"17_mib_admitted_to_jni": True, "int32_max_admitted": True, "int32_overflow_rejected": True}}
    (output / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"passed": True, "cases": 13, "proof": str(output / "summary.json")}))


if __name__ == "__main__":
    main()
