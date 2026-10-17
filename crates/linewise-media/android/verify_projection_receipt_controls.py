"""Compile new pure-Java test runner and exercise only its pure static controls.

No Gradle/test APK/device/model; old archived runner/builder/verifier untouched.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import subprocess
import uuid


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("java-home", "sdk", "gradle-cache"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    module = Path(__file__).resolve().parent
    root = module.parents[2]
    java = module / "src/projectionReceiptTest/java/dev/linewise/media/ProjectionReceiptInstrumentation.java"
    test = module / "tests/ProjectionReceiptTest.java"
    old = [module / "src/releaseReceiptTest/java/dev/linewise/media/ReleaseReceiptInstrumentation.java",
           module / "build_release_receipt_test.py", module / "verify_release_receipt.py"]
    previous = {str(p.relative_to(root)): digest(p) for p in old}
    assert previous[str(old[0].relative_to(root))] == "944edb3beab93e1ed75da02dda912ecc3b6063a5d209375a68e7df1025dad2b5"
    sources = [java, test, Path(__file__), module / "build_projection_receipt_test.py",
               module / "verify_projection_receipt.py", module / "tests/test_projection_receipt.py"]
    before = {str(p.relative_to(root)): digest(p) for p in sources}
    fixtures = [root / "target/course-test-media-20261018/math2302-window-000094.wav",
                root / "target/models/whisper-base/ggml-base-q5_1.bin"]
    fixture_hashes = {str(p.relative_to(root)): digest(p) for p in fixtures}
    android = args.sdk / "platforms/android-36/android.jar"
    jars = list((args.gradle_cache / "org.json/json/20180813").glob("*/json-20180813.jar"))
    assert len(jars) == 1
    run = root / "target/projection-receipt-controls" / (datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid.uuid4().hex[:12])
    classes = run / "classes"; classes.mkdir(parents=True)
    classpath = os.pathsep.join(map(str, [classes, jars[0], android]))
    compiled = subprocess.run([str(args.java_home / "bin/javac.exe"), "-encoding", "UTF-8", "-source", "17", "-target", "17",
                               "-classpath", classpath, "-d", str(classes), str(java), str(test)], capture_output=True, timeout=60)
    (run / "compile.log").write_bytes(compiled.stdout + compiled.stderr)
    assert compiled.returncode == 0, "New pure-Java runner compile failed"
    result = subprocess.run([str(args.java_home / "bin/java.exe"), "-ea", "-classpath", classpath,
                             "dev.linewise.media.ProjectionReceiptTest", str(root),
                             str(root / "target/course-test-media-20261018/math2302-window-000094.wav"),
                             str(root / "target/models/whisper-base/ggml-base-q5_1.bin"), str(run)], capture_output=True, timeout=30)
    (run / "java-test.log").write_bytes(result.stdout + result.stderr)
    assert result.returncode == 0 and b"PROJECTION_RECEIPT_HOST_OK cases=21" in result.stdout
    import sys
    python = subprocess.run([sys.executable, str(module / "tests/test_projection_receipt.py")], capture_output=True, timeout=30)
    (run / "python-test.log").write_bytes(python.stdout + python.stderr)
    assert python.returncode == 0
    assert before == {str(p.relative_to(root)): digest(p) for p in sources}
    assert previous == {str(p.relative_to(root)): digest(p) for p in old}
    assert fixture_hashes == {str(p.relative_to(root)): digest(p) for p in fixtures}
    summary = {"run_id": run.name, "passed": True, "scope": "New test-only runner pure Java/Python control validation; no Android runtime",
               "java_cases": 21, "python_tests": 3, "sources": before, "old_archived_sources_unchanged": previous,
               "sources_unchanged": True, "host_input_fixtures_unchanged": fixture_hashes, "android_api_sha256": digest(android), "org_json_sha256": digest(jars[0]),
               "test_apk_built": False, "device_used": False, "models_run": 0,
               "limits": "No SQLite/private data or standard Android Instrumentation was exercised by these host controls."}
    (run / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps({"passed": True, "proof": str(run / "summary.json")}))


if __name__ == "__main__":
    main()
