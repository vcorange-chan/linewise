"""Private local worker: stdlib at startup; explicit load is the only model gate.

No downloader, subprocess, ffmpeg, whole-file audio, prefix accumulation or repo
decisions. Rust owns durable admission/cursor and all stop/liveness evidence.
"""
import hashlib
import json
import math
import os
from pathlib import Path
import sys
import wave

MAX_FRAME = 128 * 1024
MAX_RAW = 16 * 1024 * 1024


def strict_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate field")
        result[key] = value
    return result


def fields(value, expected):
    if not isinstance(value, dict) or set(value) != set(expected):
        raise ValueError("invalid fields")


def integer(value):
    return type(value) is int and value >= 0


def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode("utf-8")


def publish(path, payload):
    if len(payload) > MAX_RAW:
        raise ValueError("raw too large")
    part = path.with_suffix(".part")
    # O_EXCL and same-directory hard link give atomic no-replace publication.
    # Failed publication retains the part as evidence, never deletes a final.
    with part.open("xb") as output:
        output.write(payload)
        output.flush()
        os.fsync(output.fileno())
    os.link(part, path)
    part.unlink()


def read_mono(source, start, end, np):
    source.setpos(start)
    mono = np.empty(end - start, dtype=np.float32)
    offset = 0
    while offset < len(mono):
        count = min(4096, len(mono) - offset)
        raw = source.readframes(count)
        if len(raw) != count * source.getnchannels() * 2:
            raise ValueError("truncated PCM")
        values = np.frombuffer(raw, dtype="<i2").reshape(-1, source.getnchannels())
        mono[offset:offset + count] = values.mean(axis=1, dtype=np.float64) / 32768.0
        offset += count
    return mono


def resample(samples, rate, np):
    """pcm16-mix-f64-sinc256-radius16-cutoff095-v1; bounded to one window."""
    if rate == 16000:
        return samples
    ratio = rate / 16000.0
    cutoff = min(1.0, 1.0 / ratio) * 0.95
    radius = math.ceil(16 * max(1.0, ratio))
    taps = np.arange(-radius, radius + 1, dtype=np.int64)
    kernels = []
    for phase in range(256):
        distance = taps.astype(np.float64) - phase / 256.0
        kernel = cutoff * np.sinc(cutoff * distance)
        kernel *= np.where(np.abs(distance) <= radius, .5 + .5 * np.cos(math.pi * distance / radius), 0)
        kernel /= kernel.sum()
        kernels.append(kernel)
    kernels = np.asarray(kernels)
    count = math.floor(len(samples) / ratio + 0.5)
    output = np.empty(count, dtype=np.float32)
    # Bound temporary tap arrays even at 384kHz; never a 4h spectrogram.
    for start in range(0, count, 256):
        positions = np.arange(start, min(start + 256, count), dtype=np.float64) * ratio
        center = np.floor(positions).astype(np.int64)
        phase = np.minimum(255, np.floor((positions - center) * 256).astype(np.int64))
        indices = np.clip(center[:, None] + taps[None, :], 0, len(samples) - 1)
        output[start:start + len(positions)] = (samples[indices] * kernels[phase]).sum(axis=1, dtype=np.float64)
    return output


class Worker:
    def __init__(self):
        self.loaded = False
        self.sequence = 0
        self.key = None

    def load(self, frame):
        if self.loaded:
            raise ValueError("already loaded")
        body = frame["body"]
        fields(body, ("pcm_path", "model_path", "threads", "packages", "python_version", "python_machine", "plan", "resume_start_frame"))
        plan = body["plan"]
        fields(plan, ("version", "request_id", "parent_task_id", "parent_request_hash", "source_pcm_hash",
                      "model_hash", "engine_recipe_hash", "language", "sample_rate", "channels", "total_frames", "chunk_frames", "context_policy"))
        if (plan["version"] != 1 or plan["context_policy"] != "independent"
                or not integer(body["threads"]) or not 1 <= body["threads"] <= 4
                or not integer(body["resume_start_frame"]) or body["resume_start_frame"] > plan["total_frames"]
                or (body["resume_start_frame"] != plan["total_frames"] and body["resume_start_frame"] % plan["chunk_frames"])):
            raise ValueError("invalid recipe")
        model_path = Path(body["model_path"])
        if not model_path.is_absolute() or model_path.suffix != ".pt" or not model_path.is_file():
            raise ValueError("installed model required")
        fields(body["packages"], ("whisper", "torch", "numpy"))
        import platform
        if platform.python_version() != body["python_version"] or platform.machine() != body["python_machine"]:
            raise ValueError("Python identity mismatch")
        from importlib.metadata import version
        for distribution, key in (("openai-whisper", "whisper"), ("torch", "torch"), ("numpy", "numpy")):
            if version(distribution) != body["packages"][key]:
                raise ValueError("installed package identity mismatch")
        # Imports happen here, after Rust persisted the real suspended child ID.
        import numpy as np
        import torch
        import whisper
        torch.set_num_threads(body["threads"])
        torch.set_num_interop_threads(1)
        source = wave.open(body["pcm_path"], "rb")
        if (source.getsampwidth() != 2 or source.getcomptype() != "NONE"
                or source.getframerate() != plan["sample_rate"] or source.getnchannels() != plan["channels"]
                or source.getnframes() != plan["total_frames"]):
            source.close()
            raise ValueError("PCM mismatch")
        self.model = whisper.load_model(str(model_path), device="cpu", in_memory=False)
        self.np, self.source, self.plan = np, source, plan
        self.frame = body["resume_start_frame"]
        self.loaded = True

    def next(self, frame):
        if not self.loaded:
            raise ValueError("not loaded")
        body = frame["body"]
        fields(body, ("window", "final_path"))
        window = body["window"]
        fields(window, ("index", "start_frame", "end_frame"))
        if (not all(integer(v) for v in window.values()) or window["start_frame"] != self.frame
                or window["start_frame"] != window["index"] * self.plan["chunk_frames"]
                or window["end_frame"] != min(window["start_frame"] + self.plan["chunk_frames"], self.plan["total_frames"])
                or window["end_frame"] <= window["start_frame"]):
            raise ValueError("unauthorized window")
        path = Path(body["final_path"])
        if (path.parent.resolve() != Path.cwd().resolve() or path.name != f'chunk-{window["index"]:06d}.json'
                or path.exists() or path.is_symlink()):
            raise ValueError("invalid final path")
        audio = read_mono(self.source, window["start_frame"], window["end_frame"], self.np)
        audio = resample(audio, self.plan["sample_rate"], self.np)
        result = self.model.transcribe(audio, language=self.plan["language"].split("-")[0],
            word_timestamps=True, fp16=False, verbose=None, temperature=0,
            condition_on_previous_text=False)
        response = encode(result)
        metadata = encode({"version":2,"plan_id":frame["plan_id"],"execution":frame["execution"],
                           "window":window,"complete":True,"response_sha256":hashlib.sha256(response).hexdigest()})
        payload = metadata[:-1] + b',"response":' + response + b'}'
        publish(path, payload)
        self.frame = window["end_frame"]

    def dispatch(self, frame):
        fields(frame, ("version", "execution", "plan_id", "sequence", "operation", "body"))
        if (frame["version"] != 1 or not integer(frame["sequence"]) or frame["sequence"] != self.sequence + 1
                or frame["operation"] not in ("load", "next")):
            raise ValueError("invalid protocol")
        if self.key is None:
            if frame["operation"] != "load":
                raise ValueError("load required")
            self.key, self.plan_id = frame["execution"], frame["plan_id"]
        elif frame["execution"] != self.key or frame["plan_id"] != self.plan_id:
            raise ValueError("session mismatch")
        self.sequence = frame["sequence"]
        getattr(self, frame["operation"])(frame)


def main():
    # Native libraries may print to fd1. Keep a private protocol fd; never put
    # diagnostics, model text or exception bodies on the control wire.
    wire = os.fdopen(os.dup(sys.stdout.fileno()), "wb", buffering=0)
    with open(os.devnull, "wb") as sink:
        os.dup2(sink.fileno(), sys.stdout.fileno())
    worker = Worker()
    while True:
        line = sys.stdin.buffer.readline(MAX_FRAME + 1)
        if not line:
            return
        if len(line) > MAX_FRAME or not line.endswith(b"\n"):
            return
        try:
            frame = json.loads(line, object_pairs_hook=strict_object,
                parse_constant=lambda _: (_ for _ in ()).throw(ValueError("nonfinite")))
            worker.dispatch(frame)
        except Exception:
            # A failed/missing ACK poisons the Rust session. No next retry here.
            return
        wire.write(encode({"version":1,"execution":frame["execution"],"plan_id":frame["plan_id"],
            "sequence":frame["sequence"],"operation":frame["operation"],"status":"ok","code":None}) + b"\n")


if __name__ == "__main__":
    main()
