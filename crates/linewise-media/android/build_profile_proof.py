"""Archive complete Android profile/release builds without excluding native tasks.

The historical filename is retained for reproducible profile commands. Release
mode produces a build artifact; its public signing identity is recorded separately.
"""
import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import uuid
import zipfile
from release_support import digest, local_speech_inputs, public_signature, verify_apk_media, APK_NOTICE


def verify_default_loader(workspace):
    # Use the same implementation as both geek release targets. The subprocess
    # avoids aliasing this directory's different release_support module.
    result = subprocess.run(
        [sys.executable, str(workspace / "scripts/release_support.py"),
         "verify-default-loader", "--repo", str(workspace)],
        capture_output=True, text=True, encoding="utf-8", timeout=45)
    if result.returncode:
        raise ValueError("Default loader preflight failed: " + result.stdout + result.stderr)
    return json.loads(result.stdout)


def resolve_entrypoint(application, target, mode):
    """Explicit app-relative source only; diagnostic targets never ship as release."""
    target = Path(target)
    if target.is_absolute():
        raise ValueError("Dart target must be application-relative")
    resolved = (application / target).resolve()
    if not resolved.is_relative_to(application.resolve()) or not resolved.is_file() or resolved.suffix != ".dart":
        raise ValueError("Dart target must be an existing application-owned .dart file")
    relative = resolved.relative_to(application.resolve()).as_posix()
    if mode == "release" and relative != "lib/main.dart":
        raise ValueError("Release packaging requires the default production entrypoint")
    return {"path": relative, "sha256": digest(resolved),
            "default_product_entrypoint": relative == "lib/main.dart"}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--java-home", type=Path, required=True)
    parser.add_argument("--flutter-root", type=Path, required=True)
    parser.add_argument("--mode", choices=["profile", "release"], default="profile")
    parser.add_argument("--target", default="lib/main.dart", help="Explicit application-relative Dart entrypoint; diagnostic profile builds only")
    parser.add_argument("--abi", choices=["x86_64", "arm64-v8a"], action="append", help="Repeat to build both; default x86_64")
    parser.add_argument("--with-tests", action="store_true", help="Include debug instrumentation APK (always included in profile mode)")
    parser.add_argument("--expected-certificate-sha256", help="Optional expected public signer fingerprint; no private key is accessed")
    args = parser.parse_args()
    if args.expected_certificate_sha256 and args.mode != "release":
        raise ValueError("Expected distribution certificate is checked only in release mode")
    workspace = Path(__file__).resolve().parents[3]
    application = workspace / "apps/linewise_app"
    if not all(path.is_dir() for path in (args.sdk, args.java_home, args.flutter_root)):
        raise ValueError("Explicit installed SDK, Java and Flutter directories required")
    entrypoint = resolve_entrypoint(application, args.target, args.mode)
    default_loader = verify_default_loader(workspace)
    abis = list(dict.fromkeys(args.abi or ["x86_64"]))
    native_inputs = local_speech_inputs(abis, allow_experiment=args.mode == "profile")
    build_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    archive = workspace / "target/media-android-proof/build-runs" / build_id
    archive.mkdir(parents=True, exist_ok=False)
    with_tests = args.mode == "profile" or args.with_tests
    targets = {"x86_64": "android-x64", "arm64-v8a": "android-arm64"}
    command = [str(application / "android/gradlew.bat"), ":app:assemble" + args.mode.title()]
    if with_tests:
        command.append(":app:assembleDebugAndroidTest")
    command.extend(["-Ptarget-platform=" + ",".join(targets[abi] for abi in abis),
                    "-Ptarget=" + entrypoint["path"], "--console=plain"])
    record = {"build_id": build_id, "build_mode": args.mode, "scope": "complete AOT Android app" + (" plus debug instrumentation" if with_tests else "") + "; no excluded tasks", "requested_abis": abis, "local_speech_inputs": native_inputs, "git_head_at_start": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=workspace, text=True).strip(), "source_dirty": bool(subprocess.check_output(["git", "status", "--porcelain"], cwd=workspace)), "command": command, "started_utc": datetime.now(timezone.utc).isoformat()}
    record["dart_entrypoint"] = entrypoint
    record["default_loader"] = default_loader
    if not entrypoint["default_product_entrypoint"]:
        record["scope"] += "; explicit diagnostic entrypoint, not the default production main package"
    (archive / "build-start.json").write_text(json.dumps(record, indent=2), encoding="utf-8")
    (workspace / "target/media-android-proof/current-profile-build-path.txt").write_text(str(archive), encoding="utf-8")
    changed = subprocess.check_output(["git", "diff", "--name-only", "-z"], cwd=workspace).decode("utf-8").split("\0")
    sources = [{"path": name, "sha256": digest(workspace / name)} for name in changed if name and (workspace / name).is_file()]
    (archive / "source-dirty-hashes.json").write_text(json.dumps(sources, indent=2), encoding="utf-8")
    environment = dict(os.environ, JAVA_HOME=str(args.java_home.resolve()), ANDROID_HOME=str(args.sdk.resolve()), FLUTTER_ROOT=str(args.flutter_root.resolve()))
    with (archive / "build.log").open("wb") as log:
        result = subprocess.run(command, cwd=application / "android", env=environment, stdout=log, stderr=subprocess.STDOUT)
    if result.returncode:
        (archive / "failure.json").write_text(json.dumps({"build_id": build_id, "exit_code": result.returncode}, indent=2), encoding="utf-8")
        raise RuntimeError("Complete Android build failed; immutable log: " + str(archive))
    artifacts = []
    sources = [application / ("build/app/outputs/apk/" + args.mode + "/app-" + args.mode + ".apk")]
    if with_tests:
        sources.append(application / "build/app/outputs/apk/androidTest/debug/app-debug-androidTest.apk")
    for source in sources:
        destination = archive / source.name
        shutil.copyfile(source, destination)
        artifacts.append({"name": destination.name, "bytes": destination.stat().st_size, "sha256": digest(destination)})
    (archive / "artifacts.json").write_text(json.dumps(artifacts, indent=2), encoding="utf-8")
    record.update(apk_bytes=artifacts[0]["bytes"], apk_sha256=artifacts[0]["sha256"], finished_utc=datetime.now(timezone.utc).isoformat())
    if resolve_entrypoint(application, args.target, args.mode) != entrypoint:
        raise RuntimeError("Dart entrypoint changed during build; retain artifact and rebuild fixed source")
    if verify_default_loader(workspace) != default_loader:
        raise RuntimeError("Default loader changed during build; retain artifact and rebuild fixed source")
    with zipfile.ZipFile(archive / artifacts[0]["name"]) as apk:
        names = set(apk.namelist())
        record["aot_layout"] = all("lib/" + abi + "/libapp.so" in names for abi in abis) and "assets/flutter_assets/kernel_blob.bin" not in names
        record["whisper_notice_packaged"] = APK_NOTICE in names
    if not record["aot_layout"]:
        raise RuntimeError("Expected complete AOT layout; retain the archived build for diagnosis")
    if args.mode == "release":
        record["media_package"] = verify_apk_media(archive / artifacts[0]["name"], abis)
        if record["media_package"]["packaged_native_inputs"] != native_inputs:
            raise RuntimeError("Ignored native inputs changed after build-start; preserve the artifact and rebuild from fixed inputs")
        signature, public_information = public_signature(archive / artifacts[0]["name"], args.sdk, args.java_home, args.expected_certificate_sha256)
        (archive / "public-signing.txt").write_bytes(public_information)
        record.update(signature)
    (archive / "build.json").write_text(json.dumps(record, indent=2), encoding="utf-8")
    print("COMPLETE_ANDROID_BUILD_ARCHIVED " + json.dumps(record))


if __name__ == "__main__":
    main()
