"""Explicit offline model conversion with the pinned official quantizer on a device.

Produces a new file; does not mutate the user's original model or runtime settings.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import uuid


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--adb", required=True)
    parser.add_argument("--device", default="emulator-5554")
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--type", choices=["q4_0", "q4_1", "q5_0", "q5_1", "q8_0"], required=True)
    args = parser.parse_args()
    if not args.model.is_file() or args.output.exists():
        raise ValueError("Need existing input and unused output model paths")
    base = [args.adb, "-s", args.device]

    def adb(*arguments):
        return subprocess.run([*base, *arguments], check=True, capture_output=True, timeout=600).stdout

    abi = adb("shell", "getprop", "ro.product.cpu.abi").decode("ascii").strip()
    if abi not in ["x86_64", "arm64-v8a"]:
        raise RuntimeError("Build a compatible model quantizer explicitly")
    workspace = Path(__file__).resolve().parents[3]
    tool = workspace / "target/media-android-tools" / abi / "whisper-quantize"
    if not tool.is_file():
        raise RuntimeError("Run build_whisper.py with --quantizer first")
    remote = "/data/local/tmp/linewise-model-" + uuid.uuid4().hex
    adb("shell", "mkdir", remote)
    adb("push", str(tool), remote + "/quantize")
    adb("push", str(args.model), remote + "/input.bin")
    adb("shell", "chmod", "755", remote + "/quantize")
    adb("shell", remote + "/quantize", remote + "/input.bin", remote + "/output.bin", args.type)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    adb("pull", remote + "/output.bin", str(args.output))
    with args.output.open("rb") as model:
        checksum = hashlib.file_digest(model, "sha256").hexdigest()
    proof = {"type": args.type, "source_bytes": args.model.stat().st_size, "output_bytes": args.output.stat().st_size, "sha256": checksum, "official_whisper_commit": "d1be6fde11ac6e0407606b4e42fe72d34add8037"}
    args.output.with_suffix(args.output.suffix + ".json").write_text(json.dumps(proof, indent=2), encoding="utf-8")
    # Delete only our explicitly named temporary files; no recursive device deletion.
    adb("shell", "rm", "-f", remote + "/quantize", remote + "/input.bin", remote + "/output.bin")
    adb("shell", "rmdir", remote)
    print("OFFICIAL_LOCAL_MODEL_QUANTIZED " + json.dumps(proof))


if __name__ == "__main__":
    main()
