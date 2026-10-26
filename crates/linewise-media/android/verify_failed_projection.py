"""Host-only old/new real session-header byte oracle and complete Android TU compile.

Controlled engine/Wave/RSS inputs, no model/device/JNI publication. The baseline
comes from an explicit immutable Git commit; no successful JSON is re-created by
the oracle. MSVC runs the host fixture; installed NDK compiles the real adapter.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
import re
from pathlib import Path
import subprocess
import uuid


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", type=Path)
    parser.add_argument("--host-only", action="store_true", help="MSVC controlled header checks only; do not invoke NDK or a device")
    parser.add_argument("--whisper-source", type=Path, help="Existing pinned whisper.cpp checkout; default is this repo target/vendor/whisper.cpp")
    parser.add_argument("--vs-dev-cmd", type=Path, required=True)
    parser.add_argument("--baseline-commit", required=True)
    parser.add_argument("--output-root", type=Path, help="Private development proof directory; no runtime dependency")
    options = parser.parse_args()
    if not options.host_only and options.sdk is None:
        parser.error("--sdk is required unless --host-only is selected")
    module = Path(__file__).resolve().parent
    repo = module.parents[2]
    cpp = module / "src/main/cpp"
    vendor = (options.whisper_source or repo / "target/vendor/whisper.cpp").resolve()
    assert subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=vendor, text=True).strip() == "d1be6fde11ac6e0407606b4e42fe72d34add8037"
    run = (options.output_root or repo / "target/failed-projection") / (datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid.uuid4().hex[:12])
    run.mkdir(parents=True)
    inputs = [cpp / name for name in ("local_whisper.cpp", "native_response.hpp", "native_session.hpp", "native_publish.hpp")]
    shared = module.parent / "native-whisper/shared_engine.hpp"
    inputs += [shared, module / "tests/cpp/failed_projection.cpp", Path(__file__).resolve(), vendor / "include/whisper.h"]
    def input_key(path):
        try:
            return str(path.relative_to(repo))
        except ValueError:
            return "external-whisper-source/" + str(path.relative_to(vendor))
    before = {input_key(p): digest(p) for p in inputs}
    summary = {"run_id": run.name, "passed": False, "models_run": 0, "device_used": False,
               "jni_library_published": False, "baseline_commit": options.baseline_commit, "host_only": options.host_only, "sources": before}
    def save():
        (run / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    try:
        original = run / "baseline"
        original.mkdir()
        for name in ("native_response.hpp", "native_session.hpp"):
            path = cpp / name
            (original / name).write_bytes(subprocess.check_output(["git", "show", options.baseline_commit + ":" + path.relative_to(repo).as_posix()], cwd=repo))
        # Both builds use the production quote/UTF8 implementations unchanged.
        source = (cpp / "local_whisper.cpp").read_text()
        original_source = subprocess.check_output(["git", "show", options.baseline_commit + ":" + (cpp / "local_whisper.cpp").relative_to(repo).as_posix()], cwd=repo).decode()
        shared_source = shared.read_text(encoding="utf-8-sig")
        helper_source = shared_source[shared_source.index("std::string quote("):shared_source.index("uint16_t u16(")]
        if "std::string quote(" in original_source:
            original_helper = original_source[original_source.index("std::string quote("):original_source.index("uint16_t u16(")]
        else:
            old_shared = subprocess.check_output(["git", "show", options.baseline_commit + ":" + shared.relative_to(repo).as_posix()], cwd=repo).decode()
            original_helper = old_shared[old_shared.index("std::string quote("):old_shared.index("uint16_t u16(")]
        assert helper_source.replace("\r\n", "\n") == original_helper.replace("\r\n", "\n")
        helpers = run / "quote_utf8.hpp"
        helpers.write_text(helper_source)
        legacy = run / "legacy_transcribe.hpp"
        legacy.write_text(source[source.index("std::string transcribe("):source.index("}  // namespace")])
        outputs = {}
        host_counts = {}
        for label, headers in (("baseline", original), ("android-legacy", cpp), ("current", cpp)):
            directory = run / (label + "-output")
            directory.mkdir()
            wrapper = run / (label + "-includes.hpp")
            wrapper.write_text("\n".join([
                '#define LINEWISE_RESPONSE_HEADER "' + (headers / "native_response.hpp").as_posix() + '"',
                '#define LINEWISE_SESSION_HEADER "' + (headers / "native_session.hpp").as_posix() + '"',
                '#define LINEWISE_QUOTE_UTF8_HEADER "' + helpers.as_posix() + '"',
                '#define LINEWISE_LEGACY_HEADER "' + legacy.as_posix() + '"',
                "#define LINEWISE_BASELINE 1" if label == "baseline" else "",
                "#define LINEWISE_EXPECT_LEGACY_WORDS 1" if label == "android-legacy" else "", ""]))
            binary = run / (label + ".exe")
            command = ["cl.exe", "/nologo", "/std:c++17", "/EHsc", "/W4", "/WX", "/wd4244", "/wd4267",
                       "/I" + str(vendor / "include"), "/I" + str(vendor / "ggml/include"), "/FI" + str(wrapper),
                       str(module / "tests/cpp/failed_projection.cpp"), "/Fe:" + str(binary), "/Fo:" + str(run / (label + ".obj"))]
            script = run / (label + ".cmd")
            script.write_text('@echo off\ncall "' + str(options.vs_dev_cmd) + '" -arch=x64 >nul\nif errorlevel 1 exit /b 1\n' + subprocess.list2cmdline(command) + '\n')
            build = subprocess.run(["cmd.exe", "/d", "/c", str(script)], capture_output=True, timeout=90)
            (run / (label + "-compile.log")).write_bytes(build.stdout + build.stderr)
            assert build.returncode == 0, "Host fixture compilation failed: " + label
            result = subprocess.run([str(binary), str(directory)], capture_output=True, timeout=15)
            (run / (label + "-test.log")).write_bytes(result.stdout + result.stderr)
            assert result.returncode == 0
            count = re.search(rb"FAILED_PROJECTION_HOST_OK cases=(\d+)", result.stdout)
            assert count, "Host fixture omitted its actual case count"
            host_counts[label] = int(count.group(1))
            outputs[label] = {p.name: digest(p) for p in directory.glob("*.json")}
        for name in ("valid-first.json", "valid-last.json", "legacy-valid.json", "legacy-partial.json"):
            assert (run / "baseline-output" / name).read_bytes() == (run / "current-output" / name).read_bytes()
            assert (run / "baseline-output" / name).read_bytes() == (run / "android-legacy-output" / name).read_bytes()
        for index in range(4):
            name = f"partial-words-{index}.json"
            old = (run / "baseline-output" / name).read_bytes()
            android = (run / "android-legacy-output" / name).read_bytes()
            current = json.loads((run / "current-output" / name).read_bytes())
            assert old == android, "Android's historical word recipe changed"
            assert len(current["segments"][0]["words"]) == 2
            assert current["segments"][0]["text"] == " left um right"
        for mode in (1, 2, 3):
            value = json.loads((run / "current-output" / f"failed-{mode}.json").read_bytes())
            assert "segments" not in value and value["runtime"]["complete"] is True
            evidence = value["failed_projection"]
            assert evidence["version"] == 1 and len(evidence["engine_segments"]) == 3
            expected = [b" hello", b"\xff\xc3" if mode == 2 else b" hello", b"after"]
            assert [bytes.fromhex(s["text_bytes_hex"]) for s in evidence["engine_segments"]] == expected
            assert [(s["index"], s["t0_10ms"], s["t1_10ms"]) for s in evidence["engine_segments"]] == [(0, 0, 10), (1, 20, 30) if mode == 2 else (1, 700, 700), (2, -2, 9000)]
        if not options.host_only:
            tool = options.sdk / "ndk/28.2.13676358/toolchains/llvm/prebuilt/windows-x86_64"
            temporary = run / "tmp"
            temporary.mkdir()
            command = [str(tool / "bin/clang++.exe"), "--target=aarch64-linux-android23", "--sysroot=" + str(tool / "sysroot"),
                       "-std=c++17", "-Wall", "-Wextra", "-Werror", "-fPIC", "-I" + str(vendor / "include"),
                       "-I" + str(vendor / "ggml/include"), "-c", str(cpp / "local_whisper.cpp"), "-o", str(run / "actual-adapter.o")]
            compiled = subprocess.run(command, capture_output=True, timeout=90, env=dict(os.environ, TMP=str(temporary), TEMP=str(temporary)))
            (run / "actual-adapter-compile.log").write_bytes(compiled.stdout + compiled.stderr)
            assert compiled.returncode == 0, "Complete Android TU compile failed"
        assert before == {input_key(p): digest(p) for p in inputs}
        summary.update(passed=True, host_cases=host_counts["current"], host_case_counts=host_counts, token_word_cases=7, partial_word_cases=4, android_legacy_word_bytes_equal=True, successful_old_new_bytes_equal=True,
                       legacy_valid_and_partial_bytes_equal=True, outputs=outputs,
                       actual_arm64_TU_compile_only=not options.host_only, sources_unchanged=True,
                       scope="Actual production session header with controlled Wave/engine/RSS; production quote/UTF8 unchanged; independent old/new byte oracle. The optional complete Android TU compilation is recorded separately; no Android runtime/JNI build.")
    finally:
        save()
    print(json.dumps({"passed": True, "proof": str(run / "summary.json")}))


if __name__ == "__main__":
    main()
