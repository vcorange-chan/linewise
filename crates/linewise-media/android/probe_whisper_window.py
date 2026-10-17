"""One source-bound standalone ARM64 component call. Never resumes/writes an App job."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import queue
import shlex
import shutil
import subprocess
import threading
import time
import uuid
import wave

COMMIT = "ecd5bc5e66751f5a282c656a413ba3d1c3a23480"
PIN = "d1be6fde11ac6e0407606b4e42fe72d34add8037"
DEVICE = "d2285f8877ed7c2fb273753d278ca30e88bc6343936b9d93c35c576b8386f65f"


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def read_identity(shell, pid):
    present = shell("test", "-d", f"/proc/{pid}", check=False, timeout=5)
    if present.returncode == 1:
        shell("test", "-d", "/proc/self", timeout=5)
        return None
    assert present.returncode == 0, "Cannot establish process existence"
    stat = shell("cat", f"/proc/{pid}/stat", timeout=5).stdout.decode()
    fields = stat[stat.rfind(")") + 2:].split()
    cmdline = shell("cat", f"/proc/{pid}/cmdline", timeout=5).stdout.split(b"\0")[0].decode()
    return {"pid": pid, "start_token": fields[19], "executable": cmdline}


def settle_process(process, identity, shell):
    """On every path: close admission, kill only our exact incarnation, wait."""
    if process.stdin and not process.stdin.closed:
        process.stdin.close()
    if process.poll() is None:
        try:
            process.wait(timeout=.5)
        except subprocess.TimeoutExpired:
            assert identity is not None, "Unknown process identity; never guess a PID"
            current = read_identity(shell, identity["pid"])
            if current == identity:
                shell("kill", "-KILL", str(identity["pid"]), timeout=5)
            process.wait(timeout=15)
    assert process.poll() is not None
    if identity is not None:
        current = read_identity(shell, identity["pid"])
        assert current != identity, "Original helper has not exited"
    return True


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("source-tree", "native-build", "vendor", "model", "clip", "input-receipt", "sdk", "output"):
        p.add_argument("--" + name, required=True, type=Path)
    p.add_argument("--serial", required=True)
    p.add_argument("--run-once", action="store_true")
    a = p.parse_args()
    source = a.source_tree.resolve()
    out = a.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    record = {"scope": "single fresh-context component reproduction; never original App/queue execution",
              "models_run": 0, "App_modified": False, "App_resume_called": False,
              "serial_sha256": hashlib.sha256(a.serial.encode()).hexdigest(),
              "original_window": [45120000, 45600000], "clip_window": [0, 480000],
              "fresh_context_not_original_cumulative_state": True,
              "actual_App_native_library_or_memory_measurement_claimed": False}
    def save():
        (out / "summary.json").write_text(json.dumps(record, indent=2) + "\n")
    def adb(*args, check=True, timeout=45):
        r = subprocess.run([str(a.sdk / "platform-tools/adb.exe"), "-s", a.serial, *args],
                           capture_output=True, timeout=timeout)
        if check and r.returncode:
            raise RuntimeError("Scoped device command failed; preserve evidence")
        return r
    def shell(*args, check=True, timeout=45):
        return adb("shell", shlex.join(args), check=check, timeout=timeout)
    try:
        assert record["serial_sha256"] == DEVICE
        assert subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True).strip() == COMMIT
        assert not subprocess.check_output(["git", "status", "--porcelain"], cwd=source).strip()
        assert subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=a.vendor, text=True).strip() == PIN
        assert not subprocess.check_output(["git", "status", "--porcelain", "--untracked-files=no"], cwd=a.vendor).strip()
        native = a.native_build / "liblinewise_whisper.so"
        published = a.native_build.parent / "media-android-jniLibs/arm64-v8a/liblinewise_whisper.so"
        assert sha(published) == "8ac1a63b8d21e7b969fa37a5396348ce765c806074264c5a397d07d92e0feb79"
        expected = json.loads((a.native_build.parent / "media-android-jniLibs/arm64-v8a/liblinewise_whisper.json").read_text())
        assert expected["whisper_commit"] == PIN and expected["decoder_init_overlay"] is None
        actual_sources = {name: sha(source / name) for name in expected["adapter_inputs"]["sources"]}
        assert actual_sources == expected["adapter_inputs"]["sources"]
        binding = json.loads(a.input_receipt.read_text())["original_app_window"]
        with wave.open(str(a.clip), "rb") as clip:
            assert (clip.getnframes(), clip.getframerate(), clip.getnchannels(), clip.getsampwidth()) == (480000, 16000, 1, 2)
            payload = hashlib.sha256(clip.readframes(480000)).hexdigest()
        assert payload == binding["payload_sha256"]
        assert sha(a.model) == binding["model_file_sha256"]
        assert binding["language"] == "en" and binding["context_policy"] == "independent"
        archives = [a.native_build / name for name in ("whisper/src/libwhisper.a", "whisper/ggml/src/libggml.a",
                    "whisper/ggml/src/libggml-cpu.a", "whisper/ggml/src/libggml-base.a")]
        record.update(adapter_inputs=actual_sources, whisper_pin=PIN, input_binding=binding,
                      model_sha256=sha(a.model), clip_sha256=sha(a.clip), clip_payload_sha256=payload,
                      vendor_archives={str(path.relative_to(a.native_build)): sha(path) for path in archives},
                      archive_scope="Current archives of the verified source-bound JNI build directory, independently linked component; not a call into the installed App SO")
        ndk = a.sdk / "ndk/28.2.13676358"
        tool = ndk / "toolchains/llvm/prebuilt/windows-x86_64/bin"
        compiler = tool / "clang++.exe"
        # Original build keeps its unstripped library and publishes a stripped
        # copy. Verify this relation in our own directory without changing either.
        shadow = out / "original-stripped-shadow.so"
        shutil.copyfile(native, shadow)
        subprocess.run([str(tool / "llvm-strip.exe"), "--strip-unneeded", str(shadow)], check=True)
        assert sha(shadow) == sha(published) == expected["sha256"]
        record.update(original_unstripped_so_sha256=sha(native), published_so_sha256=sha(published),
                      original_stripped_shadow_sha256=sha(shadow))
        fixture = Path(__file__).resolve().parent / "tests/whisper_window_probe.cpp"
        binary = out / "window94-probe"
        command = [str(compiler), "--target=aarch64-linux-android23", "--sysroot=" + str(tool.parent / "sysroot"),
                   "-std=c++17", "-O3", "-DNDEBUG", "-DANDROID", "-fPIE", "-pie", "-fdata-sections", "-ffunction-sections",
                   "-fstack-protector-strong", "-static-libstdc++", "-Wall", "-Wextra", "-Werror",
                   '-DLINEWISE_ADAPTER_TU="' + (source / "crates/linewise-media/android/src/main/cpp/local_whisper.cpp").as_posix() + '"',
                   "-I" + str(a.vendor / "include"), "-I" + str(a.vendor / "ggml/include"), str(fixture),
                   *map(str, archives), "-llog", "-lm", "-ldl", "-pthread", "-latomic",
                   "-Wl,--wrap=whisper_full", "-Wl,--gc-sections", "-Wl,--exclude-libs,ALL", "-Wl,-z,max-page-size=16384",
                   "-o", str(binary)]
        record.update(compiler_sha256=sha(compiler), fixture_sha256=sha(fixture), compile_command=command)
        save()
        temporary = out / "compiler-tmp"
        temporary.mkdir()
        environment = dict(os.environ, TMP=str(temporary), TEMP=str(temporary))
        build = subprocess.run(command, capture_output=True, env=environment)
        (out / "compile.txt").write_bytes(build.stdout + build.stderr)
        assert build.returncode == 0, "Standalone helper compilation failed; no model call made"
        record["binary_sha256"] = sha(binary)
        (out / "ELF.txt").write_bytes(subprocess.check_output([str(tool / "llvm-readelf.exe"), "-h", str(binary)]))
        assert b"AArch64" in (out / "ELF.txt").read_bytes()
        if not a.run_once:
            save()
            return
        service = shell("dumpsys", "activity", "services", "dev.linewise.linewise_app").stdout
        (out / "App-service-before.txt").write_bytes(service)
        assert b"NativeMediaService" not in service
        remote = "/data/local/tmp/omp-window94-" + uuid.uuid4().hex[:12]
        shell("mkdir", "-m", "700", remote)
        for local, name in ((binary, "probe"), (a.model, "model.bin"), (a.clip, "clip.wav")):
            adb("push", str(local), remote + "/" + name)
            assert shell("sha256sum", remote + "/" + name).stdout.decode().split()[0] == sha(local)
        shell("chmod", "700", remote + "/probe")
        record.update(remote_own_directory=remote, input_device_hashes_verified=True)
        process = subprocess.Popen([str(a.sdk / "platform-tools/adb.exe"), "-s", a.serial, "shell",
                                    remote + "/probe", remote + "/model.bin", remote + "/clip.wav"],
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        lines = queue.Queue()
        def reader(stream, name):
            with (out / name).open("wb") as log:
                for line in iter(stream.readline, b""):
                    log.write(line); log.flush()
                    if name == "stdout.jsonl":
                        lines.put(line)
        readers = [threading.Thread(target=reader, args=(process.stdout, "stdout.jsonl"), daemon=True),
                   threading.Thread(target=reader, args=(process.stderr, "stderr.txt"), daemon=True)]
        for thread in readers:
            thread.start()
        started = time.monotonic()
        events = []
        identity = None
        try:
            while process.poll() is None and time.monotonic() - started < 90:
                try:
                    event = json.loads(lines.get(timeout=.2))
                    events.append(event)
                    if event.get("event") == "probe_start":
                        pid = event["pid"]
                        assert event["uid"] == 2000 and isinstance(pid, int) and pid > 0
                        candidate = read_identity(shell, pid)
                        assert candidate is not None and candidate["executable"] == remote + "/probe"
                        identity = candidate
                        record["helper_process_identity"] = identity
                        assert record["models_run"] == 0
                        # Persist intent before sending the one-shot admission.
                        record["models_run"] = 1
                        save()
                        process.stdin.write(b"RUN\n"); process.stdin.flush()
                        process.stdin.close()
                        print("WINDOW94_SINGLE_COMPONENT_STARTED", flush=True)
                except queue.Empty:
                    pass
            if process.poll() is None:
                record["timeout_seconds"] = 90
        except BaseException as error:
            record["monitor_failure_type"] = type(error).__name__
            raise
        finally:
            try:
                record["process_exit_confirmed"] = settle_process(process, identity, shell)
            except BaseException as error:
                record["process_exit_confirmed"] = False
                record["cleanup_failure_type"] = type(error).__name__
            for thread in readers:
                thread.join(timeout=5)
            record["reader_threads_joined"] = all(not thread.is_alive() for thread in readers)
            while not lines.empty():
                events.append(json.loads(lines.get_nowait()))
            record.update(exit_code=process.poll(), wall_seconds=round(time.monotonic()-started, 3), events=events)
            save()
        assert record["process_exit_confirmed"] and record["reader_threads_joined"]
        calls = [e for e in events if e.get("event") == "engine_call"]
        assert len(calls) == 1 and calls[0]["sample_count"] == 480000 and calls[0]["threads"] == 4
        assert calls[0]["no_context"] and calls[0]["token_timestamps"] and calls[0]["split_on_word"] and not calls[0]["translate"]
        assert calls[0]["strategy"] == 0 and calls[0]["language_en"]
        assert calls[0]["abort_callback_present"] and calls[0]["abort_user_data_present"]
        results = [e for e in events if e.get("event") == "probe_result"]
        assert len(results) == 1 and results[0]["full_calls"] == 1 and results[0]["close_returned"] and results[0]["registry_empty"]
        record["bounded_single_component_observation_passed"] = True
        print("WINDOW94_SINGLE_COMPONENT_FINISHED " + results[0]["code"], flush=True)
    finally:
        save()


if __name__ == "__main__":
    main()
