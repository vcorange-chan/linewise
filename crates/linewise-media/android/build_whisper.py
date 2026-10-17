"""Build the pinned CPU JNI library explicitly; models are never bundled."""
import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import uuid

from release_support import adapter_inputs, confirm_adapter_inputs, digest, local_speech_inputs, WHISPER_PIN


def version(path):
    return tuple(int(part) for part in path.name.split(".") if part.isdigit())


def write_json_sync(path, value):
    with path.open("w", encoding="utf-8", newline="\n") as output:
        output.write(json.dumps(value, indent=2) + "\n")
        output.flush(); os.fsync(output.fileno())


def archive_previous(destination, directory):
    directory.mkdir(parents=True, exist_ok=False)
    records = []
    for source in (destination, destination.with_suffix(".json")):
        if source.is_file():
            archived = directory / source.name
            shutil.copyfile(source, archived)
            records.append({"name": source.name, "bytes": source.stat().st_size, "sha256": digest(archived)})
    return records


def publish_library(staged, destination, metadata, expected_inputs, abi, overlay_metadata=None):
    # Do not "upgrade" an old proof: only a newly built/staged pair may publish.
    confirm_adapter_inputs(expected_inputs, abi, overlay_metadata)
    confirm_adapter_inputs(metadata.get("adapter_inputs"), abi, overlay_metadata)
    if metadata.get("abi") != abi or metadata.get("whisper_commit") != WHISPER_PIN or metadata.get("decoder_init_overlay") != overlay_metadata or metadata.get("sha256") != digest(staged) or metadata.get("bytes") != staged.stat().st_size:
        raise ValueError("Staged native library does not match its build proof")
    destination.parent.mkdir(parents=True, exist_ok=True)
    token = uuid.uuid4().hex
    temporary = destination.parent / (".publish-" + token + ".so")
    proof = destination.parent / (".publish-" + token + ".json")
    shutil.copyfile(staged, temporary)
    with temporary.open("r+b") as stream: os.fsync(stream.fileno())
    write_json_sync(proof, metadata)
    confirm_adapter_inputs(expected_inputs, abi, overlay_metadata)
    # A crash between the two replaces leaves a mismatched pair; consumers fail
    # closed. The previous complete pair is retained in the immutable build run.
    os.replace(temporary, destination)
    os.replace(proof, destination.with_suffix(".json"))


def positive_jobs(value):
    try:
        jobs = int(value)
    except ValueError as failure:
        raise argparse.ArgumentTypeError("jobs must be a positive integer") from failure
    if jobs < 1:
        raise argparse.ArgumentTypeError("jobs must be a positive integer")
    return jobs


def parse_args(arguments=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--abi", choices=["x86_64", "arm64-v8a"], action="append", required=True)
    parser.add_argument("--quantizer", action="store_true")
    parser.add_argument("--decoder-init-overlay", action="store_true", help="Explicit experimental batch32 initializer; default remains unmodified upstream")
    parser.add_argument("--jobs", type=positive_jobs, default=4, help="Parallel native compile jobs (default: 4)")
    return parser.parse_args(arguments)


def build_target(cmake, build, target, jobs, environment):
    subprocess.run([str(cmake), "--build", str(build), "--target", target, "-j", str(jobs)], check=True, env=environment)


def main():
    args = parse_args()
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
    abis = list(dict.fromkeys(args.abi))
    initial_base = adapter_inputs(abis[0])
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid.uuid4().hex[:12]
    run = workspace / "target/media-jni-builds" / run_id
    run.mkdir(parents=True, exist_ok=False)
    environment = os.environ.copy()
    (run / "tmp").mkdir()
    environment["TEMP"] = environment["TMP"] = str(run / "tmp")
    record = {"run_id": run_id, "status": "building", "models_run": 0, "abis": abis, "build_jobs": args.jobs,
              "adapter_base_inputs": initial_base, "artifacts": [], "previous": []}
    write_json_sync(run / "summary.json", record)
    try:
        for abi in abis:
            confirm_adapter_inputs(initial_base, abi)
            destination = workspace / "target/media-android-jniLibs" / abi / "liblinewise_whisper.so"
            previous = {"abi": abi, "files": archive_previous(destination, run / "previous" / abi)}
            try:
                local_speech_inputs([abi], allow_experiment=args.decoder_init_overlay)
                previous["current_source_validation"] = "passed"
            except (OSError, ValueError):
                previous["current_source_validation"] = "rejected_missing_or_stale_build_identity"
            record["previous"].append(previous)
            write_json_sync(run / "summary.json", record)
            build = workspace / "target" / ("whisper-android-" + ("x64" if abi == "x86_64" else abi))
            overlay = build / "linewise-overlay/whisper.cpp"
            if args.decoder_init_overlay:
                subprocess.run([sys.executable, str(module / "prepare_decoder_overlay.py"), "--source", str(workspace / "target/vendor/whisper.cpp"), "--output", str(overlay)], check=True, env=environment)
            overlay_metadata = json.loads(overlay.with_suffix(".json").read_text(encoding="utf-8")) if args.decoder_init_overlay else None
            expected_inputs = adapter_inputs(abi, overlay_metadata)
            subprocess.run([str(cmake), "-S", str(module), "-B", str(build), "-G", "Ninja", "-DCMAKE_MAKE_PROGRAM=" + str(ninja), "-DCMAKE_TOOLCHAIN_FILE=" + str(ndk / "build/cmake/android.toolchain.cmake"), "-DANDROID_ABI=" + abi, "-DANDROID_PLATFORM=android-23", "-DANDROID_STL=c++_static", "-DCMAKE_BUILD_TYPE=Release", "-DLINEWISE_BUILD_MODEL_TOOLS=" + ("ON" if args.quantizer else "OFF"), "-DLINEWISE_DECODER_SOURCE_OVERLAY=" + (str(overlay) if args.decoder_init_overlay else "")], check=True, env=environment)
            build_target(cmake, build, "linewise_whisper", args.jobs, environment)
            staged = run / "built" / abi / "liblinewise_whisper.so"
            staged.parent.mkdir(parents=True, exist_ok=False)
            shutil.copyfile(build / "liblinewise_whisper.so", staged)
            subprocess.run([str(strip), "--strip-unneeded", str(staged)], check=True, env=environment)
            confirm_adapter_inputs(initial_base, abi)
            confirm_adapter_inputs(expected_inputs, abi, overlay_metadata)
            proof = {"abi": abi, "bytes": staged.stat().st_size, "sha256": digest(staged), "whisper_commit": WHISPER_PIN,
                     "decoder_init_overlay": overlay_metadata, "adapter_inputs": expected_inputs, "build_run_id": run_id}
            write_json_sync(staged.with_suffix(".json"), proof)
            publish_library(staged, destination, proof, expected_inputs, abi, overlay_metadata)
            record["artifacts"].append(proof)
            write_json_sync(run / "summary.json", record)
            print("LOCAL_WHISPER_JNI_BUILT " + json.dumps(proof))
            if args.quantizer:
                build_target(cmake, build, "whisper-quantize", args.jobs, environment)
                tool = workspace / "target/media-android-tools" / abi / "whisper-quantize"
                tool.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(build / "bin/whisper-quantize", tool)
                subprocess.run([str(strip), "--strip-unneeded", str(tool)], check=True, env=environment)
        confirm_adapter_inputs(initial_base, abis[0])
        record["status"] = "complete"
    except BaseException as failure:
        record["status"] = "failed"
        record["failure_type"] = type(failure).__name__
        raise
    finally:
        write_json_sync(run / "summary.json", record)
        print("LOCAL_WHISPER_JNI_BUILD_RUN " + str(run / "summary.json"))



if __name__ == "__main__":
    main()
