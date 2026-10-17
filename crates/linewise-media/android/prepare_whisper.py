"""Explicit reproducible source setup; never called at app startup.

Optional conversion uses an already installed official .pt model and Whisper assets.
No model download is performed by this script or by the runtime.
"""
import argparse
from pathlib import Path
import subprocess
import sys

PIN = "d1be6fde11ac6e0407606b4e42fe72d34add8037"  # official v1.9.5


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--convert-model", type=Path)
    parser.add_argument("--whisper-assets-root", type=Path)
    parser.add_argument("--output-dir", type=Path)
    args = parser.parse_args()
    workspace = Path(__file__).resolve().parents[3]
    source = workspace / "target/vendor/whisper.cpp"
    source.parent.mkdir(parents=True, exist_ok=True)
    if not source.exists():
        subprocess.run(["git", "clone", "--depth", "1", "--branch", "v1.9.5", "https://github.com/ggml-org/whisper.cpp.git", str(source)], check=True)
    actual = subprocess.check_output(["git", "-C", str(source), "rev-parse", "HEAD"], text=True).strip()
    if actual != PIN:
        raise RuntimeError("Whisper source must be pinned to " + PIN)
    if subprocess.check_output(["git", "-C", str(source), "status", "--porcelain", "--untracked-files=no"], text=True).strip():
        raise RuntimeError("Pinned Whisper source contains uncommitted changes")
    print("Official whisper.cpp v1.9.5 source verified at " + str(source))
    if args.convert_model:
        if not args.convert_model.is_file() or not args.whisper_assets_root or not args.output_dir:
            raise RuntimeError("Conversion needs an existing model, installed Whisper assets root, and output directory")
        args.output_dir.mkdir(parents=True, exist_ok=True)
        subprocess.run([sys.executable, str(source / "models/convert-pt-to-ggml.py"), str(args.convert_model.resolve()), str(args.whisper_assets_root.resolve()), str(args.output_dir.resolve())], check=True)


if __name__ == "__main__":
    main()
