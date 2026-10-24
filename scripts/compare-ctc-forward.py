"""Private developer numeric comparison; not a client runtime component."""
from pathlib import Path
import hashlib
import json
import sys
import time
import wave


def sha(path):
    with open(path, "rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def main():
    audio, checkpoint, capture, output = map(Path, sys.argv[1:])
    expected = "488fd4f16de84438ffc945334278c1b9fb9b7159a806c1080b16111a958c945d"
    if sha(checkpoint) != expected:
        raise ValueError("Pinned checkpoint required")
    if (output / "comparison.json").exists():
        raise FileExistsError("Use a fresh output")
    started = time.monotonic()
    import numpy as np
    import torch
    import torchaudio

    if not torch.cuda.is_available():
        raise RuntimeError("CUDA required; no CPU fallback")
    torch.set_num_threads(1)
    torch.backends.cuda.matmul.allow_tf32 = False
    torch.backends.cudnn.allow_tf32 = False
    with wave.open(str(audio), "rb") as source:
        if (source.getframerate(), source.getnchannels(), source.getsampwidth()) != (16000, 1, 2):
            raise ValueError("Exact 16 kHz mono PCM16 input required")
        pcm = source.readframes(source.getnframes())
    samples = np.frombuffer(pcm, dtype="<i2").astype(np.float32) / np.float32(32768)
    state = torch.load(checkpoint, map_location="cpu", weights_only=True, mmap=True)
    axes = [0] + list(range(4, 32))
    state["aux.weight"] = state["aux.weight"][axes]
    state["aux.bias"] = state["aux.bias"][axes]
    with torch.device("meta"):
        model = torchaudio.models.wav2vec2_base(aux_num_out=29)
    model.load_state_dict(state, strict=True, assign=True)
    del state
    model.eval().requires_grad_(False).to("cuda")
    with torch.inference_mode():
        values = model(torch.from_numpy(samples).unsqueeze(0).to("cuda"))[0][0]
        probabilities = values.log_softmax(dim=-1).cpu().numpy()
    metadata = json.loads((capture / "emissions-000.json").read_text())
    reference_path = capture / metadata["file"]
    if sha(reference_path) != metadata["sha256"]:
        raise ValueError("Captured ONNX output digest mismatch")
    reference = np.fromfile(reference_path, dtype="<f4").reshape(-1, 29)
    if len(reference) != metadata["frames"] or probabilities.shape != (1007, 29):
        raise ValueError("Unexpected input/output shape")
    current = probabilities[:len(reference)]
    difference = np.abs(current - reference)
    mismatches = np.flatnonzero(current.argmax(1) != reference.argmax(1))
    destination = output / "torch-capture"
    destination.mkdir()
    tensor_path = destination / "emissions-000.f32le"
    with tensor_path.open("xb") as target:
        target.write(probabilities.astype("<f4").tobytes())
    model_recipe = capture / "model-recipe.json"
    (destination / "model-recipe.json").write_bytes(model_recipe.read_bytes())
    (destination / "emissions-000.json").write_text(json.dumps({
        "schema_version": 1, "file": tensor_path.name, "sha256": sha(tensor_path),
        "frames": len(probabilities), "classes": 29, "global_frame_start": 0,
        "encoding": "float32-little-endian-log-probabilities",
        "read_start_sample": 0, "read_end_sample": len(samples),
        "core_start_sample": 0, "core_end_sample": len(samples),
    }, indent=2))
    record = {
        "schema_version": 1, "status": "measured", "elapsed_seconds": time.monotonic()-started,
        "torch": torch.__version__, "torchaudio": torchaudio.__version__,
        "device": torch.cuda.get_device_name(0), "waveform_normalization": "none",
        "input_samples": len(samples), "full_torch_frames": len(probabilities),
        "compared_frames": len(reference), "classes": 29,
        "audio_sha256": sha(audio), "checkpoint_sha256": expected,
        "onnx_capture_sha256": sha(reference_path), "torch_capture_sha256": sha(tensor_path),
        "max_absolute_log_probability_difference": float(difference.max()),
        "mean_absolute_log_probability_difference": float(difference.mean()),
        "argmax_mismatched_frame_count": len(mismatches),
        "argmax_mismatched_frames": mismatches[:32].tolist(),
        "gpu_peak_allocated_bytes": torch.cuda.max_memory_allocated(),
        "gpu_peak_reserved_bytes": torch.cuda.max_memory_reserved(),
        "scope": "Exact same audio and checkpoint; compare first ONNX read window retained 1000 frames against Torch full-window output. Remaining 7 ONNX seam frames are excluded because their window context differs.",
        "quality_acceptance": False, "threshold_changed": False,
        "runtime_python_required": False,
    }
    with (output / "comparison.json").open("x") as target:
        json.dump(record, target, indent=2)
    print(json.dumps(record))


if __name__ == "__main__":
    main()
