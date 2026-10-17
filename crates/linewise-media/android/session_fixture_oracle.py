"""Independent test oracle for explicit synthetic device session files.

Not a production plan validator, checkpoint implementation or retry authority.
"""
import hashlib
import io
import json
import math
import wave


def exact_response_bytes(raw):
    text = raw.decode("utf-8", "strict")
    decoder = json.JSONDecoder()
    def whitespace(index):
        while index < len(text) and text[index] in " \t\r\n": index += 1
        return index
    index = whitespace(0)
    if text[index:index + 1] != "{": raise ValueError("Envelope object required")
    index += 1; response = None; keys = set()
    while True:
        index = whitespace(index)
        if text[index:index + 1] == "}":
            index += 1; break
        key, index = decoder.raw_decode(text, index)
        if not isinstance(key, str) or key in keys: raise ValueError("Duplicate or invalid envelope key")
        keys.add(key); index = whitespace(index)
        if text[index:index + 1] != ":": raise ValueError("Envelope separator missing")
        index = whitespace(index + 1); start = index
        _, index = decoder.raw_decode(text, index)
        if key == "response": response = text[start:index].encode("utf-8")
        index = whitespace(index)
        if text[index:index + 1] == ",": index += 1; continue
        if text[index:index + 1] != "}": raise ValueError("Envelope end missing")
        index += 1; break
    if whitespace(index) != len(text) or response is None or keys != {"version", "plan_id", "execution", "window", "complete", "response_sha256", "response"}:
        raise ValueError("Exact v2 envelope fields required")
    return response


def verify_session_fixture(report, artifacts, source_audio, proof_id):
    if (report.get("passed") is not True or report.get("scope") != "direct_platform_session_not_rust_journal_or_fgs"
            or report.get("fixture_plan_is_trusted") is not False or report.get("source_unchanged") is not True
            or (report.get("load_calls"), report.get("next_calls"), report.get("close_calls")) != (2, 3, 2)):
        raise ValueError("Session fixture scope or lifetime differs")
    source = source_audio.read_bytes()
    if report["source_sha256"] != hashlib.sha256(source).hexdigest(): raise ValueError("Source identity differs")
    with wave.open(io.BytesIO(source), "rb") as pcm:
        rate, channels, width, frames = pcm.getframerate(), pcm.getnchannels(), pcm.getsampwidth(), pcm.getnframes()
        samples = pcm.readframes(frames)
    if (rate, channels, width) != (22050, 1, 2): raise ValueError("Fixed synthetic PCM format required")
    total = frames * 5
    reconstructed = io.BytesIO()
    with wave.open(reconstructed, "wb") as pcm:
        pcm.setparams((channels, width, rate, 0, "NONE", "not compressed")); pcm.writeframes(samples * 5)
    if report["combined_sha256"] != hashlib.sha256(reconstructed.getvalue()).hexdigest(): raise ValueError("Combined fixture bytes differ")
    if (report["sample_rate"], report["channels"], report["total_frames"]) != (rate, channels, total): raise ValueError("Original frame metadata differs")
    expected = [("chunk-000000.json", 0, 0, rate * 30), ("chunk-000001.json", 1, rate * 30, total), ("resume/chunk-000001.json", 1, rate * 30, total)]
    if len(report["files"]) != 3: raise ValueError("Exactly two chunks and one explicit resumed tail required")
    summaries = []
    for entry, (suffix, index, start, end) in zip(report["files"], expected):
        name = "session-" + proof_id + "/" + suffix
        window = {"index": index, "start_frame": start, "end_frame": end}
        if entry["name"] != name or entry["window"] != window: raise ValueError("Published frame/path differs")
        raw = artifacts[name]
        if entry["byte_len"] != len(raw) or entry["sha256"] != hashlib.sha256(raw).hexdigest(): raise ValueError("Published envelope bytes differ")
        response_raw = exact_response_bytes(raw); envelope = json.loads(raw)
        if (envelope["version"] != 2 or envelope["complete"] is not True or envelope["plan_id"] != report["plan_id"]
                or envelope["window"] != window or envelope["execution"] != entry["execution"]
                or envelope["response_sha256"] != hashlib.sha256(response_raw).hexdigest()):
            raise ValueError("Exact response hash or execution/window differs")
        if set(envelope["execution"]) != {"request_id", "worker", "generation", "stage_id", "attempt", "request_hash", "broker_session"}:
            raise ValueError("Complete execution key required")
        response = json.loads(response_raw)
        if (response["language"] != "en" or response["runtime"]["complete"] is not True
                or response["runtime"]["context_policy"] != "independent"):
            raise ValueError("Incomplete or context-carrying response")
        seconds = (end - start) / rate
        word_count = 0
        for segment in response["segments"]:
            for item in [segment, *segment["words"]]:
                a, b = item["start"], item["end"]
                if any(type(value) not in (int, float) or not math.isfinite(value) for value in (a, b)) or not 0 <= a < b <= seconds:
                    raise ValueError("Response is not bounded chunk-relative evidence")
            word_count += len(segment["words"])
        summaries.append({"name": name, "window": window, "envelope_sha256": entry["sha256"],
            "response_sha256": envelope["response_sha256"], "segments": len(response["segments"]), "words": word_count,
            "word_evidence": response["runtime"].get("word_evidence"), "max_rss_kb": response["runtime"].get("max_rss_kb")})
    return {"passed": True, "scope": "synthetic_platform_session_frames_bytes_not_rust_journal_or_kill_recovery",
        "load_calls": 2, "next_calls": 3, "close_calls": 2, "total_frames": total, "sample_rate": rate, "files": summaries}
