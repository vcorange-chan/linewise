"""Archive a complete x64 profile app/test build without excluding native tasks."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import uuid


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--java-home", type=Path, required=True)
    parser.add_argument("--flutter-root", type=Path, required=True)
    args = parser.parse_args()
    workspace = Path(__file__).resolve().parents[3]
    application = workspace / "apps/linewise_app"
    if not all(path.is_dir() for path in (args.sdk, args.java_home, args.flutter_root)):
        raise ValueError("Explicit installed SDK, Java and Flutter directories required")
    build_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    archive = workspace / "target/media-android-proof/build-runs" / build_id
    archive.mkdir(parents=True, exist_ok=False)
    command = [str(application / "android/gradlew.bat"), ":app:assembleProfile", ":app:assembleDebugAndroidTest", "-Ptarget-platform=android-x64", "-Ptarget=lib/main.dart", "--console=plain"]
    record = {"build_id": build_id, "build_mode": "profile", "scope": "x64 AOT/profile full app and instrumentation; no excluded tasks", "git_head_at_start": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=workspace, text=True).strip(), "source_dirty": bool(subprocess.check_output(["git", "status", "--porcelain"], cwd=workspace)), "command": command, "started_utc": datetime.now(timezone.utc).isoformat()}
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
        raise RuntimeError("Complete profile build failed; immutable log: " + str(archive))
    artifacts = []
    for source in [application / "build/app/outputs/apk/profile/app-profile.apk", application / "build/app/outputs/apk/androidTest/debug/app-debug-androidTest.apk"]:
        destination = archive / source.name
        shutil.copyfile(source, destination)
        artifacts.append({"name": destination.name, "bytes": destination.stat().st_size, "sha256": digest(destination)})
    (archive / "artifacts.json").write_text(json.dumps(artifacts, indent=2), encoding="utf-8")
    record.update(apk_bytes=artifacts[0]["bytes"], apk_sha256=artifacts[0]["sha256"], finished_utc=datetime.now(timezone.utc).isoformat())
    (archive / "build.json").write_text(json.dumps(record, indent=2), encoding="utf-8")
    print("COMPLETE_PROFILE_BUILD_ARCHIVED " + json.dumps(record))


if __name__ == "__main__":
    main()
