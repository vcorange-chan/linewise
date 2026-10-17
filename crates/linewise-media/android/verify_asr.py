"""Run installed JNI ASR on an explicit local model/audio in an Android emulator."""
import argparse
import json
import hashlib
from pathlib import Path
import re
import subprocess
import uuid
from datetime import datetime, timezone


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--adb", required=True)
    parser.add_argument("--device", default="emulator-5554")
    parser.add_argument("--package", default="dev.linewise.linewise_app")
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--audio", type=Path, required=True)
    args = parser.parse_args()
    if not re.fullmatch(r"[a-zA-Z0-9_.]+", args.package):
        raise ValueError("Invalid application package")
    if not args.model.is_file() or not args.audio.is_file():
        raise ValueError("Explicit existing model and speech fixture required")
    base = [args.adb, "-s", args.device]

    def adb(*arguments, timeout=180):
        return subprocess.run([*base, *arguments], check=True, capture_output=True, timeout=timeout).stdout

    adb("shell", "run-as", args.package, "mkdir", "-p", "files/media-proof")
    remote_model = "files/media-proof/ggml-model.bin"
    remote_audio = "files/media-proof/hello-\U0001f30d.wav"
    checksums = {}
    for source, target in [(args.model, remote_model), (args.audio, remote_audio)]:
        # Windows adb shell stdin stops at Ctrl-Z (0x1a), even without a PTY.
        # adb push is a binary transfer; then copy into the debuggable app sandbox.
        staging = "/data/local/tmp/linewise-asr-" + uuid.uuid4().hex
        adb("push", str(source), staging)
        try:
            adb("shell", "run-as", args.package, "cp", staging, target)
        finally:
            adb("shell", "rm", "-f", staging)
        remote_hash = adb("shell", "run-as", args.package, "sha256sum", target).split()[0].decode("ascii")
        with source.open("rb") as file:
            local_hash = hashlib.file_digest(file, "sha256").hexdigest()
            if local_hash != remote_hash:
                raise RuntimeError("Model/audio binary transfer failed checksum verification")
            checksums[target] = local_hash
    root = "/data/user/0/" + args.package + "/"
    result = adb("shell", "am", "instrument", "-w", "-r", "-e", "model", root + remote_model, "-e", "audio", root + remote_audio,
                 args.package + ".test/dev.linewise.media.MediaDecoderInstrumentation", timeout=900).decode("utf-8", "replace")
    print(result.strip())
    if "LOCAL_WHISPER_ASR_OK" not in result:
        raise RuntimeError("Android local ASR device check failed")
    raw = adb("exec-out", "run-as", args.package, "cat", "files/media-proof/asr-response.json")
    response = json.loads(raw)
    workspace = Path(__file__).resolve().parents[3]
    output = workspace / "target/media-android-proof"
    output.mkdir(parents=True, exist_ok=True)
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    run = output / "asr-runs" / run_id
    run.mkdir(parents=True, exist_ok=False)
    (run / "response.json").write_bytes(raw)
    (run / "instrumentation.txt").write_text(result, encoding="utf-8")
    proof = {"run_id": run_id, "run_directory": str(run), "model_path": str(args.model.resolve()), "model_sha256": checksums[remote_model], "model_bytes": args.model.stat().st_size, "audio_sha256": checksums[remote_audio], "device": args.device, "segments": len(response["segments"]), "words": sum(len(segment["words"]) for segment in response["segments"]), "runtime": response["runtime"]}
    for field, pattern in [("jni_sha256", r"jniSha256=([0-9a-f]{64})"), ("elapsed_ms", r"LOCAL_WHISPER_ASR_OK elapsedMs=(\d+)"), ("cancel_elapsed_ms", r"LOCAL_WHISPER_CANCEL_OK elapsedMs=(\d+)")]:
        match = re.search(pattern, result)
        if match:
            proof[field] = match.group(1) if field == "jni_sha256" else int(match.group(1))
    (run / "verification.json").write_text(json.dumps(proof, indent=2), encoding="utf-8")
    # Compatibility/latest aliases; immutable evidence is always the run directory.
    (output / "asr-response.json").write_bytes(raw)
    (output / "asr-verification.json").write_text(json.dumps(proof, indent=2), encoding="utf-8")
    print("ANDROID_LOCAL_ASR_RAW_REPLAY_READY " + json.dumps(proof))


if __name__ == "__main__":
    main()
