"""Build the pinned CPU JNI library explicitly; models are never bundled."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys


def version(path):
    return tuple(int(part) for part in path.name.split(".") if part.isdigit())


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--abi", choices=["x86_64", "arm64-v8a"], action="append", required=True)
    parser.add_argument("--quantizer", action="store_true")
    parser.add_argument("--decoder-init-overlay", action="store_true", help="Explicit experimental batch32 initializer; default remains unmodified upstream")
    args = parser.parse_args()
    module = Path(__file__).resolve().parent
    workspace = module.parents[2]
    subprocess.run([sys.executable, str(module / "prepare_whisper.py")], check=True)
    cmake_dir = max((args.sdk / "cmake").iterdir(), key=version) / "bin"
    ndk = max((args.sdk / "ndk").iterdir(), key=version)
    executable = ".exe" if sys.platform == "win32" else ""
    cmake = cmake_dir / ("cmake" + executable)
    ninja = cmake_dir / ("ninja" + executable)
    platform = "windows-x86_64" if sys.platform == "win32" else "linux-x86_64"
    strip = ndk / "toolchains/llvm/prebuilt" / platform / "bin" / ("llvm-strip" + executable)
    for abi in args.abi:
        build = workspace / "target" / ("whisper-android-" + ("x64" if abi == "x86_64" else abi))
        overlay = build / "linewise-overlay/whisper.cpp"
        if args.decoder_init_overlay:
            subprocess.run([sys.executable, str(module / "prepare_decoder_overlay.py"), "--source", str(workspace / "target/vendor/whisper.cpp"), "--output", str(overlay)], check=True)
        subprocess.run([str(cmake), "-S", str(module), "-B", str(build), "-G", "Ninja", "-DCMAKE_MAKE_PROGRAM=" + str(ninja), "-DCMAKE_TOOLCHAIN_FILE=" + str(ndk / "build/cmake/android.toolchain.cmake"), "-DANDROID_ABI=" + abi, "-DANDROID_PLATFORM=android-23", "-DANDROID_STL=c++_static", "-DCMAKE_BUILD_TYPE=Release", "-DLINEWISE_BUILD_MODEL_TOOLS=" + ("ON" if args.quantizer else "OFF"), "-DLINEWISE_DECODER_SOURCE_OVERLAY=" + (str(overlay) if args.decoder_init_overlay else "")], check=True)
        subprocess.run([str(cmake), "--build", str(build), "--target", "linewise_whisper", "-j", "4"], check=True)
        destination = workspace / "target/media-android-jniLibs" / abi / "liblinewise_whisper.so"
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(build / "liblinewise_whisper.so", destination)
        subprocess.run([str(strip), "--strip-unneeded", str(destination)], check=True)
        digest = hashlib.sha256(destination.read_bytes()).hexdigest()
        proof = {"abi": abi, "bytes": destination.stat().st_size, "sha256": digest, "whisper_commit": "d1be6fde11ac6e0407606b4e42fe72d34add8037"}
        proof["decoder_init_overlay"] = json.loads(overlay.with_suffix(".json").read_text(encoding="utf-8")) if args.decoder_init_overlay else None
        destination.with_suffix(".json").write_text(json.dumps(proof, indent=2), encoding="utf-8")
        print("LOCAL_WHISPER_JNI_BUILT " + json.dumps(proof))
        if args.quantizer:
            subprocess.run([str(cmake), "--build", str(build), "--target", "whisper-quantize", "-j", "4"], check=True)
            tool = workspace / "target/media-android-tools" / abi / "whisper-quantize"
            tool.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(build / "bin/whisper-quantize", tool)
            subprocess.run([str(strip), "--strip-unneeded", str(tool)], check=True)


if __name__ == "__main__":
    main()
