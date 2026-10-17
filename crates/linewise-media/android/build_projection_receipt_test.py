"""Build a separate, standard release-variant read-only Instrumentation APK.

Does not install either APK, execute a model, or change product Gradle sources.
The exact new candidate source revision is intentionally fixed for the scoped
old/new task evidence investigation; this is not a product diagnostics endpoint.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

COMMIT = "2cf8eb6e8465a0540a3beb378ed9ca3fa5e27b53"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def inputs(tree):
    names = subprocess.check_output(["git", "ls-files", "-z"], cwd=tree).decode().split("\0")
    return {name: digest(tree / name) for name in names if name and (tree / name).is_file()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-tree", required=True, type=Path)
    parser.add_argument("--sdk", required=True, type=Path)
    parser.add_argument("--java-home", required=True, type=Path)
    parser.add_argument("--flutter-root", required=True, type=Path)
    parser.add_argument("--target-apk", required=True, type=Path)
    parser.add_argument("--expected-target-sha", required=True)
    args = parser.parse_args()
    assert len(args.expected_target_sha) == 64 and digest(args.target_apk) == args.expected_target_sha
    # Android Gradle uses the actual source path, never a cross-drive SUBST alias.
    tree = args.source_tree.resolve()
    assert subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=tree, text=True).strip() == COMMIT
    assert not subprocess.check_output(["git", "status", "--porcelain"], cwd=tree).strip()
    root = Path(__file__).resolve().parent
    original = root / "src/projectionReceiptTest/java/dev/linewise/media/ProjectionReceiptInstrumentation.java"
    assert original.is_file()
    output = tree / "target/projection-receipt-test" / time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
    output.mkdir(parents=True, exist_ok=False)
    source = output / "sources/dev/linewise/media/ProjectionReceiptInstrumentation.java"
    source.parent.mkdir(parents=True)
    shutil.copyfile(original, source)
    source_root = (output / "sources").as_posix()
    init = output / "projection-receipt.init.gradle"
    init.write_text("""allprojects {
  plugins.withId('com.android.application') {
    androidComponents.finalizeDsl { dsl ->
      dsl.testBuildType = 'release'
      dsl.defaultConfig.testInstrumentationRunner = 'dev.linewise.media.ProjectionReceiptInstrumentation'
      dsl.sourceSets.getByName('androidTest').java.setSrcDirs(['""" + source_root + """'])
      dsl.sourceSets.getByName('androidTest').assets.setSrcDirs([])
    }
  }
}
""", encoding="utf8")
    before = inputs(tree)
    wrapper = tree / "apps/linewise_app/android/gradlew.bat"
    assert wrapper.is_file(), "Prepare the standard ignored Gradle wrapper before building"
    record = {"source_commit": COMMIT, "scope": "test APK only; release androidTest variant; no target installation",
              "target_apk_sha256": args.expected_target_sha, "target_apk_path": str(args.target_apk.resolve()),
              "test_runner_sha256": digest(source), "builder_sha256": digest(Path(__file__)),
              "init_script_sha256": digest(init), "product_sources_before": before,
              "gradle_wrapper_script_sha256": digest(wrapper),
              "gradle_wrapper_jar_sha256": digest(tree / "apps/linewise_app/android/gradle/wrapper/gradle-wrapper.jar")}
    command = [str(tree / "apps/linewise_app/android/gradlew.bat"), "-I", str(init),
               ":app:assembleReleaseAndroidTest", "-Ptarget-platform=android-arm64",
               "-Ptarget=lib/main.dart", "-Pkotlin.incremental=false",
               "--console=plain", "--offline", "--max-workers=1"]
    record["command"] = command
    (output / "build-start.json").write_text(json.dumps(record, indent=2) + "\n")
    env = dict(os.environ, JAVA_HOME=str(args.java_home.resolve()), ANDROID_HOME=str(args.sdk.resolve()),
               FLUTTER_ROOT=str(args.flutter_root.resolve()), CARGO_BUILD_JOBS="1")
    print("PROJECTION_RECEIPT_TEST_BUILD " + str(output), flush=True)
    with (output / "build.log").open("wb") as log:
        code = subprocess.run(command, cwd=tree / "apps/linewise_app/android", env=env,
                              stdout=log, stderr=subprocess.STDOUT).returncode
    after = inputs(tree)
    record.update(exit_code=code, product_sources_after=after, product_sources_unchanged=before == after,
                  runner_unchanged=digest(source) == record["test_runner_sha256"])
    if code == 0:
        built = tree / "apps/linewise_app/build/app/outputs/apk/androidTest/release/app-release-androidTest.apk"
        archived = output / built.name
        shutil.copyfile(built, archived)
        record.update(test_apk_path=str(archived), test_apk_sha256=digest(archived), test_apk_bytes=archived.stat().st_size)
    (output / "summary.json").write_text(json.dumps(record, indent=2) + "\n")
    assert code == 0 and before == after and record["runner_unchanged"], "Retain immutable build evidence; test build failed"
    print("PROJECTION_RECEIPT_TEST_FIXED " + record["test_apk_path"], flush=True)


if __name__ == "__main__":
    main()
