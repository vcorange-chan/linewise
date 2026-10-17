"""Test the actual no-replace helper on an explicit Android shell target.

This does not substitute for the subsequent application-domain instrumentation.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import subprocess
import uuid


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--adb", type=Path, required=True)
    parser.add_argument("--device", required=True)
    parser.add_argument("--device-alias", required=True)
    parser.add_argument("--abi", choices=["arm64-v8a", "x86_64"], required=True)
    args = parser.parse_args()
    module = Path(__file__).resolve().parent
    workspace = module.parents[2]
    sources = [module / "src/main/cpp/native_publish.hpp", module / "tests/cpp/native_publish.cpp"]
    before = {str(path.relative_to(workspace)): sha(path) for path in sources}
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid.uuid4().hex[:12]
    run = workspace / "target/native-publish" / run_id
    (run / "tmp").mkdir(parents=True)
    ndk = args.sdk / "ndk/28.2.13676358/toolchains/llvm/prebuilt/windows-x86_64"
    binary = run / "native-publish"
    target = "aarch64-linux-android23" if args.abi == "arm64-v8a" else "x86_64-linux-android23"
    environment = dict(os.environ, TEMP=str(run / "tmp"), TMP=str(run / "tmp"))
    compiled = subprocess.run([str(ndk / "bin/clang++.exe"), "--target=" + target,
                               "--sysroot=" + str(ndk / "sysroot"), "-std=c++17", "-Wall", "-Wextra", "-Werror",
                               "-O1", "-fPIE", "-pie", "-static-libstdc++", str(sources[1]), "-o", str(binary)],
                              env=environment, capture_output=True, timeout=90)
    (run / "compile.log").write_bytes(compiled.stdout + compiled.stderr)
    if compiled.returncode: raise RuntimeError("Native publisher compilation failed")
    def adb(*arguments):
        result = subprocess.run([str(args.adb), "-s", args.device, *arguments], capture_output=True, timeout=45)
        if result.returncode: raise RuntimeError("Explicit Android publisher fixture operation failed")
        return result.stdout
    remote = "/data/local/tmp/linewise-publish-" + run_id
    adb("shell", "mkdir", remote)
    adb("push", str(binary), remote + "/native-publish")
    adb("shell", "chmod", "755", remote + "/native-publish")
    output = adb("shell", remote + "/native-publish", remote).decode("utf-8", "replace")
    (run / "test.log").write_text(output, encoding="utf-8")
    if "NATIVE_PUBLISH_OK cases=7" not in output: raise RuntimeError("Publisher fixture did not complete")
    if before != {str(path.relative_to(workspace)): sha(path) for path in sources}: raise RuntimeError("Source changed during fixture")
    record = {"run_id": run_id, "passed": True, "cases": 7, "scope": "actual_android_shell_no_replace_syscall_not_application_domain",
              "device": args.device_alias, "device_serial_sha256": hashlib.sha256(args.device.encode()).hexdigest(),
              "abi": args.abi, "sources": before, "binary_sha256": sha(binary), "models_run": 0, "test_output": output.strip()}
    (run / "summary.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"passed": True, "proof": str(run / "summary.json")}))


if __name__ == "__main__":
    main()
