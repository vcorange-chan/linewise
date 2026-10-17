"""Compile the real Kotlin call coordinator and test it with an injected JNI boundary.

Uses only already-installed Kotlin/JDK artifacts. No Android build, download, or
model runs. This proves coordination, not JNI inference or device lifecycle.
"""
import argparse
import datetime
import hashlib
import json
from pathlib import Path
import subprocess
import uuid


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--java", type=Path, required=True)
    parser.add_argument("--gradle-cache", type=Path, required=True)
    options = parser.parse_args()
    repository = Path(__file__).resolve().parents[3]
    android = repository / "crates/linewise-media/android"
    sources = [
        android / "src/main/kotlin/dev/linewise/media/LocalSpeechCall.kt",
        android / "src/main/kotlin/dev/linewise/media/LocalWhisper.kt",
        android / "tests/LocalSpeechCallTest.kt",
    ]
    before = {str(path.relative_to(repository)): digest(path) for path in sources}
    required = [
        ("org.jetbrains.kotlin", "kotlin-compiler-embeddable", "2.4.0"),
        ("org.jetbrains.kotlin", "kotlin-build-tools-api", "2.4.0"),
        ("org.jetbrains.kotlin", "kotlin-stdlib", "2.4.0"),
        ("org.jetbrains.kotlin", "kotlin-script-runtime", "2.4.0"),
        ("org.jetbrains.kotlin", "kotlin-reflect", "1.6.10"),
        ("org.jetbrains.kotlin", "kotlin-daemon-embeddable", "2.4.0"),
        ("org.jetbrains.kotlinx", "kotlinx-coroutines-core-jvm", "1.8.0"),
        ("org.jetbrains", "annotations", "13.0"),
    ]
    jars = {}
    for group, artifact, version in required:
        candidates = list(
            (options.gradle_cache / group / artifact / version).glob(f"*/{artifact}-{version}.jar")
        )
        if len(candidates) != 1:
            raise RuntimeError(f"expected one installed {artifact}:{version}, found {len(candidates)}")
        jars[artifact] = candidates[0]
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    run = repository / "target/local-speech-coordination" / f"{stamp}-{uuid.uuid4().hex[:12]}"
    run.mkdir(parents=True, exist_ok=False)
    classes = run / "classes"
    classes.mkdir()
    import os
    runtime = os.pathsep.join(str(jars[name]) for name in ("kotlin-stdlib", "annotations"))
    compile_result = subprocess.run(
        [str(options.java), "-Xmx512m", "-cp", os.pathsep.join(map(str, jars.values())),
         "org.jetbrains.kotlin.cli.jvm.K2JVMCompiler", "-no-stdlib", "-no-reflect",
         "-jvm-target", "17", "-classpath", runtime, "-d", str(classes), *map(str, sources)],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=90,
    )
    (run / "compile.log").write_text(compile_result.stdout + compile_result.stderr, encoding="utf-8")
    if compile_result.returncode:
        raise RuntimeError(f"Kotlin compilation failed; see {run / 'compile.log'}")
    test = subprocess.run(
        [str(options.java), "-ea", "-cp", str(classes) + os.pathsep + runtime,
         "dev.linewise.media.LocalSpeechCallTestKt"],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=30,
    )
    (run / "test.log").write_text(test.stdout + test.stderr, encoding="utf-8")
    after = {str(path.relative_to(repository)): digest(path) for path in sources}
    success = test.returncode == 0 and "LOCAL_SPEECH_COORDINATION_OK cases=5" in test.stdout and before == after
    summary = {
        "run_id": run.name, "scope": "jvm_injected_native_coordination",
        "sources": before, "compiler_artifacts": {name: digest(path) for name, path in jars.items()},
        "cases": 5, "test_output": test.stdout.strip(), "sources_unchanged": before == after,
        "passed": success, "jni_model_run": False, "apk_or_device_validation": False,
    }
    (run / "summary.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps({"passed": success, "proof": str(run / "summary.json"), "cases": 5}))
    if not success:
        raise RuntimeError(f"Kotlin coordination tests failed; see {run / 'test.log'}")


if __name__ == "__main__":
    main()
