"""Compile the real Android stage adapter; test coordination through injected platform IO.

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
    parser.add_argument("--android-sdk", type=Path, required=True)
    parser.add_argument("--flutter-engine-version", default="1.0.0-deb287481e3ce9468f3434937ced4240a70539ca")
    options = parser.parse_args()
    repository = Path(__file__).resolve().parents[3]
    android = repository / "crates/linewise-media/android"
    kotlin = android / "src/main/kotlin/dev/linewise/media"
    sources = [kotlin / name for name in (
        "LocalSpeechCall.kt", "LocalWhisper.kt", "LocalCtc.kt", "LocalMediaDecoder.kt",
        "NativeResourceCleanup.kt", "NativeStageCoordinator.kt", "NativeStageWire.kt", "NativeStageRunner.kt",
        "LocalWhisperSession.kt", "NativeChunkEnvelope.kt",
        "NativeChunkCoordinator.kt", "NativeForegroundAdmission.kt", "NativeChunkBroker.kt",
    )] + [android / "tests/NativeStageCoordinatorTest.kt", android / "tests/NativeChunkEnvelopeTest.kt",
          android / "tests/LocalAsrDeviceFixtureTest.kt", android / "src/androidTest/kotlin/dev/linewise/media/LocalAsrDeviceFixture.kt",
          android / "src/androidTest/kotlin/dev/linewise/media/LocalWhisperSessionDeviceFixture.kt",
          android / "src/androidTest/kotlin/dev/linewise/media/NativeStageDeviceFixture.kt",
          android / "src/androidTest/kotlin/dev/linewise/media/NativeChunkLifecycleDeviceFixture.kt",
          android / "tests/NativeChunkCoordinatorTest.kt",
          android / "tests/NativeServiceStopReceiptsTest.kt",
          android / "tests/ProcessEngineOwnerTest.kt",
          android / "src/androidTest/kotlin/dev/linewise/media/MediaDecoderInstrumentation.kt"] + [
              repository / "apps/linewise_app/android/app/src/main/kotlin/dev/linewise/linewise_app" / name
              for name in ("NativeMediaService.kt", "LegacyMediaOwner.kt", "MainActivity.kt", "ProcessEngineOwner.kt", "NativeMediaChannel.kt")]
    input_files = sources + [
        repository / "apps/linewise_app/android/app/src/main/AndroidManifest.xml",
        repository / "apps/linewise_app/android/app/build.gradle.kts",
        repository / "apps/linewise_app/android/app/proguard-rules.pro",
    ]
    before = {str(path.relative_to(repository)): digest(path) for path in input_files}
    required = [
        ("org.jetbrains.kotlin", "kotlin-compiler-embeddable", "2.4.0"),
        ("org.jetbrains.kotlin", "kotlin-build-tools-api", "2.4.0"),
        ("org.jetbrains.kotlin", "kotlin-stdlib", "2.4.0"),
        ("org.jetbrains.kotlin", "kotlin-script-runtime", "2.4.0"),
        ("org.jetbrains.kotlin", "kotlin-reflect", "1.6.10"),
        ("org.jetbrains.kotlin", "kotlin-daemon-embeddable", "2.4.0"),
        ("org.jetbrains.kotlinx", "kotlinx-coroutines-core-jvm", "1.8.0"),
        ("org.jetbrains", "annotations", "13.0"),
        ("io.flutter", "flutter_embedding_profile", options.flutter_engine_version),
        ("androidx.lifecycle", "lifecycle-common-jvm", "2.10.0"),
    ]
    jars = {}
    for group, artifact, version in required:
        candidates = list(
            (options.gradle_cache / group / artifact / version).glob(f"*/{artifact}-{version}.jar")
        )
        if len(candidates) != 1:
            raise RuntimeError(f"expected one installed {artifact}:{version}, found {len(candidates)}")
        jars[artifact] = candidates[0]
    android_jar = options.android_sdk / "platforms/android-36/android.jar"
    json_candidates = list((options.gradle_cache / "org.json/json/20180813").glob("*/json-20180813.jar"))
    if not android_jar.is_file() or len(json_candidates) != 1:
        raise RuntimeError("installed Android 36 API and org.json JVM artifact required")
    jars["org-json"] = json_candidates[0]
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    run = repository / "target/native-stage-coordination" / f"{stamp}-{uuid.uuid4().hex[:12]}"
    run.mkdir(parents=True, exist_ok=False)
    classes = run / "classes"
    classes.mkdir()
    import os
    runtime = os.pathsep.join(str(jars[name]) for name in (
        "kotlin-stdlib", "annotations", "org-json", "flutter_embedding_profile", "lifecycle-common-jvm"))
    compile_result = subprocess.run(
        [str(options.java), "-Xmx512m", "-cp", os.pathsep.join(map(str, jars.values())),
         "org.jetbrains.kotlin.cli.jvm.K2JVMCompiler", "-no-stdlib", "-no-reflect",
         "-jvm-target", "17", "-classpath", runtime + os.pathsep + str(android_jar), "-d", str(classes), *map(str, sources)],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=90,
    )
    (run / "compile.log").write_text(compile_result.stdout + compile_result.stderr, encoding="utf-8")
    if compile_result.returncode:
        raise RuntimeError(f"Kotlin compilation failed; see {run / 'compile.log'}")
    test = subprocess.run(
        [str(options.java), "-ea", "-cp", str(classes) + os.pathsep + runtime,
         "dev.linewise.media.NativeStageCoordinatorTestKt"],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=30,
    )
    (run / "test.log").write_text(test.stdout + test.stderr, encoding="utf-8")
    chunk = subprocess.run(
        [str(options.java), "-ea", "-cp", str(classes) + os.pathsep + runtime,
         "dev.linewise.media.NativeChunkCoordinatorTestKt"],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=30,
    )
    (run / "chunk-test.log").write_text(chunk.stdout + chunk.stderr, encoding="utf-8")
    service = subprocess.run(
        [str(options.java), "-ea", "-cp", str(classes) + os.pathsep + runtime,
         "dev.linewise.linewise_app.NativeServiceStopReceiptsTestKt"],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=30,
    )
    (run / "service-stop-test.log").write_text(service.stdout + service.stderr, encoding="utf-8")
    engine_owner = subprocess.run(
        [str(options.java), "-ea", "-cp", str(classes) + os.pathsep + runtime,
         "dev.linewise.linewise_app.ProcessEngineOwnerTestKt"],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=30,
    )
    (run / "engine-owner-test.log").write_text(engine_owner.stdout + engine_owner.stderr, encoding="utf-8")
    after = {str(path.relative_to(repository)): digest(path) for path in input_files}
    success = test.returncode == 0 and "NATIVE_STAGE_COORDINATION_OK cases=14" in test.stdout and "NATIVE_CHUNK_ENVELOPE_OK cases=4" in test.stdout and "LOCAL_ASR_DEVICE_AGGREGATION_OK cases=2" in test.stdout and before == after and chunk.returncode == 0 and "NATIVE_CHUNK_COORDINATION_OK cases=21" in chunk.stdout and service.returncode == 0 and "NATIVE_SERVICE_STOP_RECEIPTS_OK cases=13" in service.stdout
    success = success and engine_owner.returncode == 0 and "PROCESS_ENGINE_OWNER_OK cases=6" in engine_owner.stdout
    summary = {
        "run_id": run.name, "scope": "jvm_stage_coordination_android_sources_compiled",
        "sources": before, "compiler_artifacts": {name: digest(path) for name, path in jars.items()},
        "cases": 14, "envelope_cases": 4, "asr_aggregation_cases": 2, "test_output": test.stdout.strip(), "sources_unchanged": before == after,
        "passed": success, "android_api_sha256": digest(android_jar), "android_platform_sources_compiled": True,
        "jni_model_run": False, "apk_or_device_validation": False,
        "chunk_coordination_cases": 21, "chunk_test_output": chunk.stdout.strip(),
        "service_stop_receipt_cases": 13, "service_stop_test_output": service.stdout.strip(),
        "engine_owner_cases": 6, "engine_owner_test_output": engine_owner.stdout.strip(),
        "actual_service_on_destroy_device_receipt_validated": False,
        "foreground_service_api_compiled": True, "foreground_service_device_validation": False,
        "activity_and_instrumentation_sources_compiled": True,
        "gradle_and_manifest_inputs_hashed_not_built": True,
    }
    (run / "summary.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps({"passed": success, "proof": str(run / "summary.json"), "cases": 14}))
    if not success:
        raise RuntimeError(f"Kotlin coordination tests failed; see {run / 'test.log'}")


if __name__ == "__main__":
    main()
