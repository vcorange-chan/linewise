"""Independent Python wave oracle for the isolated Rust PCM frame-slice spike.

Creates only synthetic local PCM, renders full-length clean fixtures using the
existing renderer, and compares every clip byte with Python's source-frame read.
Does not play sound, invoke models, change playback defaults, or measure latency.
"""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import uuid
import wave


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def invoke(executable, *arguments, success=True):
    result = subprocess.run([str(executable), *map(str, arguments)], capture_output=True, timeout=30, check=False)
    if (result.returncode == 0) != success:
        raise RuntimeError(f"unexpected driver outcome: code={result.returncode}, stderr={result.stderr.decode(errors='replace')[:1000]}")
    return json.loads(result.stdout) if success else result.returncode


def write_fixture(path, rate, channels, junk):
    pcm = bytearray()
    for frame in range(rate):
        for channel in range(channels):
            # Distinct channels and consecutive frames, including nonzero end
            # sentinels. No speech/content source is involved.
            sample = ((frame * 37 + channel * 1009 + 7001) % 60001) - 30000
            pcm.extend(struct.pack("<h", sample))
    with wave.open(str(path), "wb") as output:
        output.setparams((channels, 2, rate, 0, "NONE", "not compressed"))
        output.writeframes(pcm)
    if junk:
        original = path.read_bytes()
        chunk = b"JUNK" + struct.pack("<I", 3) + b"omp\0"
        modified = bytearray(original[:36] + chunk + original[36:])
        struct.pack_into("<I", modified, 4, len(modified) - 8)
        path.write_bytes(modified)


def read_pcm(path, start=0, count=None):
    with wave.open(str(path), "rb") as audio:
        assert audio.getsampwidth() == 2
        total, rate, channels = audio.getnframes(), audio.getframerate(), audio.getnchannels()
        audio.setpos(start)
        data = audio.readframes(total - start if count is None else count)
        return total, rate, channels, data


def main():
    if not __debug__:
        raise RuntimeError("The verification oracle requires Python assertions enabled (no -O/PYTHONOPTIMIZE)")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--driver", type=Path, required=True)
    parser.add_argument("--renderer", type=Path, required=True)
    args = parser.parse_args()
    for executable in (args.driver, args.renderer):
        if not executable.is_file():
            raise ValueError("Build and explicitly supply the two local Rust example executables")
    repo = Path(__file__).resolve().parents[3]
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-") + uuid.uuid4().hex[:12]
    directory = repo / "target/frame-slice-proof" / run_id
    directory.mkdir(parents=True, exist_ok=False)
    proof = {
        "run_id": run_id, "scope": "synthetic_pcm16_integer_frame_payload_spike",
        "physical_audio_measured": False, "player_measured": False,
        "default_playback_changed": False, "production_module_exported": False,
        "driver_sha256": digest(args.driver), "renderer_sha256": digest(args.renderer),
        "oracle_sha256": digest(Path(__file__)),
        "module_sha256": digest(Path(__file__).resolve().parents[1] / "src/frame_slice.rs"),
        "git_source_head": subprocess.run(["git", "rev-parse", "HEAD"], cwd=repo, capture_output=True, text=True, check=True).stdout.strip(),
        "fixtures": [], "clips": [], "negative_cases": [], "errors": [],
    }
    try:
        # Independently fixed expected frame boundaries, rather than calling
        # Rust's millisecond conversion or copying its implementation.
        limits = {22050: (23, 111, 441, 6593, 15458), 44100: (45, 221, 882, 13186, 30915), 48000: (48, 240, 960, 14352, 33648)}
        for rate, channels, junk in ((22050, 1, True), (44100, 2, False), (48000, 1, False)):
            raw = directory / f"原轨-{rate}-{channels}.wav"
            clean = directory / f"清理-{rate}-{channels}.wav"
            plan = directory / f"plan-{rate}.json"
            write_fixture(raw, rate, channels, junk)
            plan.write_text(json.dumps({"spans": [{"start_ms": 300, "end_ms": 700, "reason": "filler"}]}), encoding="utf-8")
            raw_hash = digest(raw)
            rendered = invoke(args.renderer, raw, clean, plan)
            clean_hash = digest(clean)
            raw_info, clean_info = read_pcm(raw), read_pcm(clean)
            assert raw_info[:3] == clean_info[:3] == (rate, rate, channels)
            assert rendered["source_pcm_samples"] == rendered["rendered_pcm_samples"] == rate
            assert raw_hash == digest(raw)
            assert raw_info[3] != clean_info[3]
            proof["fixtures"].append({"rate": rate, "channels": channels, "frames": rate, "source_has_odd_junk_chunk": junk, "raw_sha256": raw_hash, "clean_sha256": clean_hash, "full_track_frame_count_equal": True})
            start1, end5, end20, start299, end701 = limits[rate]
            cases = [
                ("full", "slice", 0, rate, 0, rate),
                ("first_frame", "slice", 0, 1, 0, 1),
                ("last_frame", "slice", rate - 1, rate, rate - 1, rate),
                ("unaligned_frame", "slice", 7, 1111, 7, 1111),
                ("1_to_5ms", "slice-ms", 1, 5, start1, end5),
                ("5_to_20ms", "slice-ms", 5, 20, end5, end20),
                ("across_clean_zero_band", "slice-ms", 299, 701, start299, end701),
            ]
            for layer, source, source_hash in (("raw", raw, raw_hash), ("clean", clean, clean_hash)):
                for label, operation, first, last, start_frame, end_frame in cases:
                    clip = directory / f"{rate}-{channels}-{layer}-{label}.wav"
                    report_path = clip.with_suffix(".json")
                    report = invoke(args.driver, operation, source, clip, first, last, layer, source_hash)
                    report_path.write_text(json.dumps(report), encoding="utf-8")
                    assert invoke(args.driver, "verify", source, clip, report_path) == {"verified": True}
                    total, actual_rate, actual_channels, payload = read_pcm(clip)
                    _, _, _, expected = read_pcm(source, start_frame, end_frame - start_frame)
                    assert (total, actual_rate, actual_channels) == (end_frame - start_frame, rate, channels)
                    assert payload == expected
                    assert len(payload) == total * channels * 2
                    assert report["range"] == {"start_frame": start_frame, "end_frame": end_frame}
                    assert report["clip_frames"] == total
                    assert report["source_layer"] == layer
                    pcm_hash = hashlib.sha256(expected).hexdigest()
                    assert report["pcm_sha256"] == pcm_hash
                    proof["clips"].append({"fixture_rate": rate, "channels": channels, "layer": layer, "case": label, "start_frame": start_frame, "end_frame": end_frame, "frames": total, "payload_bytes": len(payload), "expected_pcm_sha256": pcm_hash, "clip_sha256": digest(clip), "first_frame_hex": payload[:channels * 2].hex(), "last_frame_hex": payload[-channels * 2:].hex(), "every_pcm_byte_equal": True})
                assert digest(source) == source_hash
            # Inputs and both full tracks still have exactly their original
            # frames/bytes after every clip and validation operation.
            assert digest(raw) == raw_hash and digest(clean) == clean_hash

        source, source_hash = raw, raw_hash
        for label, start, end, expected_hash in (("zero_length", 7, 7, source_hash), ("past_eof", 0, rate + 1, source_hash), ("stale_source", 0, 1, "0" * 64)):
            target = directory / f"rejected-{label}.wav"
            code = invoke(args.driver, "slice", source, target, start, end, "raw", expected_hash, success=False)
            assert not target.exists()
            proof["negative_cases"].append({"case": label, "returncode": code, "no_output": True})
        invoke(args.driver, "slice", source, source, 0, 1, "raw", source_hash, success=False)
        assert digest(source) == source_hash
        proof["negative_cases"].append({"case": "source_overwrite", "source_unchanged": True})
        clip = directory / "tamper.wav"
        report = invoke(args.driver, "slice", source, clip, 7, 1111, "raw", source_hash)
        saved = clip.read_bytes()
        report_file = directory / "tamper-report.json"
        report_file.write_text(json.dumps(report), encoding="utf-8")
        changed = bytearray(saved); changed[44] ^= 1; clip.write_bytes(changed)
        invoke(args.driver, "verify", source, clip, report_file, success=False)
        proof["negative_cases"].append({"case": "same_size_changed_clip", "rejected": True})
        clip.write_bytes(saved[:-2])
        invoke(args.driver, "verify", source, clip, report_file, success=False)
        proof["negative_cases"].append({"case": "truncated_clip", "rejected": True})
        clip.write_bytes(saved)
        report["range"] = {"start_frame": 8, "end_frame": 1112}
        report_file.write_text(json.dumps(report), encoding="utf-8")
        invoke(args.driver, "verify", source, clip, report_file, success=False)
        proof["negative_cases"].append({"case": "wrong_frame_range_same_length", "rejected": True})
    except Exception as error:
        proof["errors"].append(str(error))
    finally:
        proof["clip_count"] = len(proof["clips"])
        proof_path = directory / "proof.json"
        proof_path.write_text(json.dumps(proof, ensure_ascii=False, indent=2), encoding="utf-8")
        print(json.dumps({"run_id": run_id, "proof": str(proof_path), "clips": proof["clip_count"], "errors": proof["errors"]}, ensure_ascii=False))
    if proof["errors"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
