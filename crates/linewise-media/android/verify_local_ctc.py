"""Compile actual pure Kotlin CTC transport; injected JNI calls run no models/ORT."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import uuid


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--java', type=Path, required=True)
    parser.add_argument('--gradle-cache', type=Path, required=True)
    options = parser.parse_args()
    root = Path(__file__).resolve().parents[3]
    media = root / 'crates/linewise-media/android'
    kotlin = media / 'src/main/kotlin/dev/linewise/media'
    sources = [kotlin / name for name in ['LocalSpeechCall.kt', 'LocalCtc.kt',
               'NativeStageCoordinator.kt', 'NativeStageWire.kt']] + [media / 'tests/LocalCtcTest.kt']
    def hashes():
        return {str(p.relative_to(root)): hashlib.sha256(p.read_bytes()).hexdigest() for p in sources}
    before = hashes()
    coordinates = [('org.jetbrains.kotlin', name, version) for name, version in [
        ('kotlin-compiler-embeddable', '2.4.0'), ('kotlin-build-tools-api', '2.4.0'),
        ('kotlin-stdlib', '2.4.0'), ('kotlin-script-runtime', '2.4.0'),
        ('kotlin-reflect', '1.6.10'), ('kotlin-daemon-embeddable', '2.4.0')]] + [
        ('org.jetbrains.kotlinx', 'kotlinx-coroutines-core-jvm', '1.8.0'),
        ('org.jetbrains', 'annotations', '13.0'), ('org.json', 'json', '20180813')]
    jars = {}
    for group, name, version in coordinates:
        found = list((options.gradle_cache / group / name / version).glob(f'*/{name}-{version}.jar'))
        if len(found) != 1:
            raise ValueError(f'Expected exactly one installed {name} {version}')
        jars[name] = found[0]
    output = root / 'target/local-ctc-coordination' / uuid.uuid4().hex
    output.mkdir(parents=True, exist_ok=False)
    classes = output / 'classes'
    classes.mkdir()
    runtime = os.pathsep.join(str(jars[name]) for name in ['kotlin-stdlib', 'annotations', 'json'])
    compile_argv = [str(options.java), '-Xmx512m', '-cp', os.pathsep.join(map(str, jars.values())),
        'org.jetbrains.kotlin.cli.jvm.K2JVMCompiler', '-no-stdlib', '-no-reflect', '-jvm-target', '17',
        '-classpath', runtime, '-d', str(classes), *map(str, sources)]
    compiled = subprocess.run(compile_argv, capture_output=True, timeout=90)
    (output / 'compile.log').write_bytes(compiled.stdout + compiled.stderr)
    test = None
    if compiled.returncode == 0:
        test = subprocess.run([str(options.java), '-ea', '-cp', str(classes) + os.pathsep + runtime,
            'dev.linewise.media.LocalCtcTestKt'], capture_output=True, timeout=30)
        (output / 'test.log').write_bytes(test.stdout + test.stderr)
    after = hashes()
    passed = (compiled.returncode == 0 and test is not None and test.returncode == 0
              and b'LOCAL_CTC_COORDINATION_OK cases=12' in test.stdout and before == after)
    report = {'scope': 'pure JVM real Kotlin transport with injected JNI only',
        'compile_argv': compile_argv, 'compile_exit': compiled.returncode,
        'test_exit': test.returncode if test else None, 'sources_before': before,
        'sources_after': after, 'source_unchanged': before == after,
        'model_or_ort_loaded': False, 'apk_device_or_rust_validation': False, 'passed': passed}
    (output / 'summary.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
    print(json.dumps({'passed': passed, 'summary': str(output / 'summary.json')}))
    raise SystemExit(0 if passed else 1)


if __name__ == '__main__':
    main()
