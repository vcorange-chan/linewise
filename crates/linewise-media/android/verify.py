"""Local emulator proof: Android system decode -> the same Rust PCM renderer.

Prerequisites: target app + MediaDecoderInstrumentation APK installed, x86_64
render_pcm example cross-compiled with the Android NDK. No external network IO.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import uuid
import wave
import shutil
from datetime import datetime, timezone


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--adb", required=True)
    parser.add_argument("--device", default="emulator-5554")
    parser.add_argument("--package", default="dev.linewise.linewise_app")
    parser.add_argument("--renderer", type=Path)
    args = parser.parse_args()
    workspace = Path(__file__).resolve().parents[3]
    renderer = args.renderer or workspace / "target/x86_64-linux-android/debug/examples/render_pcm"
    if not renderer.is_file():
        raise RuntimeError("Cross-compile the Android render_pcm example first")
    output = workspace / "target/media-android-proof"
    output.mkdir(parents=True, exist_ok=True)

    def adb(*arguments):
        return subprocess.run([args.adb, "-s", args.device, *arguments], check=True, capture_output=True, timeout=120).stdout

    instrumentation = adb("shell", "am", "instrument", "-w", "-r", args.package + ".test/dev.linewise.media.MediaDecoderInstrumentation").decode("utf-8", "replace")
    print(instrumentation.strip())
    if "MEDIA_DECODE_OK" not in instrumentation:
        raise RuntimeError("Android system decoder device test failed")
    source = output / "android-decoded.wav"
    source.write_bytes(adb("exec-out", "run-as", args.package, "cat", "files/media-proof/decoded.wav"))
    plan = output / "mute-plan.json"
    plan.write_text(json.dumps({"spans": [{"start_ms": 300, "end_ms": 700, "reason": "filler"}]}), encoding="utf-8")
    remote = "/data/local/tmp/linewise-media-" + uuid.uuid4().hex
    adb("shell", "mkdir", remote)
    adb("push", str(renderer), remote + "/render_pcm")
    adb("push", str(source), remote + "/source.wav")
    adb("push", str(plan), remote + "/mute-plan.json")
    adb("shell", "chmod", "755", remote + "/render_pcm")
    report = json.loads(adb("shell", remote + "/render_pcm", remote + "/source.wav", remote + "/clean.wav", remote + "/mute-plan.json"))
    clean = output / "android-clean.wav"
    adb("pull", remote + "/clean.wav", str(clean))
    with wave.open(str(source), "rb") as raw, wave.open(str(clean), "rb") as rendered:
        if raw.getparams() != rendered.getparams():
            raise RuntimeError("Android source/clean PCM timeline changed")
        if rendered.getsampwidth() != 2:
            raise RuntimeError("Android output is not PCM16")
        rate, channels, frames = rendered.getframerate(), rendered.getnchannels(), rendered.getnframes()
        rendered.setpos((300 * rate + 999) // 1000)
        zero_frames = (700 * rate + 999) // 1000 - (300 * rate + 999) // 1000
        if any(rendered.readframes(zero_frames)):
            raise RuntimeError("Android rendered mute interval contains nonzero samples")
        if report["source_pcm_samples"] != frames or report["rendered_pcm_samples"] != frames or report["verified_zero_frames"] != zero_frames:
            raise RuntimeError("Android renderer sample-count report differs")
    with clean.open("rb") as artifact:
        checksum = hashlib.file_digest(artifact, "sha256").hexdigest()
    if checksum != report["file_sha256"]:
        raise RuntimeError("Android rendered SHA-256 differs after pull")
    host_renderer = workspace / "target/debug/examples/render_pcm.exe"
    host_equal = None
    if host_renderer.is_file():
        host_clean = output / "windows-clean.wav"
        host_clean.unlink(missing_ok=True)
        subprocess.run([str(host_renderer), str(source), str(host_clean), str(plan)], check=True, capture_output=True, timeout=120)
        host_equal = clean.read_bytes() == host_clean.read_bytes()
        if not host_equal:
            raise RuntimeError("Windows/Android renderer artifacts differ")
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    run = output / "render-runs" / run_id
    run.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(source, run / "source.wav")
    shutil.copyfile(clean, run / "clean.wav")
    shutil.copyfile(plan, run / "mute-plan.json")
    with renderer.open("rb") as binary:
        renderer_hash = hashlib.file_digest(binary, "sha256").hexdigest()
    proof = {"run_id": run_id, "run_directory": str(run), "renderer_binary_sha256": renderer_hash, "device": args.device, "sample_rate_hz": rate, "channels": channels, "frames": frames, "zero_frames": zero_frames, "file_sha256": checksum, "windows_android_byte_equal": host_equal, "renderer": report}
    (run / "verification.json").write_text(json.dumps(proof, indent=2), encoding="utf-8")
    (output / "verification.json").write_text(json.dumps(proof, indent=2), encoding="utf-8")
    print("ANDROID_SYSTEM_DECODE_AND_SHARED_RUST_RENDER_OK " + json.dumps(proof))


if __name__ == "__main__":
    main()
