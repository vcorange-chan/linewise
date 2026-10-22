#!/usr/bin/env python3
"""Developer-only recovery export; the shipped client uses Rust/ORT, not Python.

Example (root schedules the GPU/resource window):
  python scripts/export-ctc-model.py --checkpoint C:/models/wav2vec2_fairseq_base_ls960_asr_ls960.pth --output D:/models/new-ctc.onnx --device cuda

--check-only hashes inputs and prints the planned recipe without importing model
libraries. No download, package installation, checkpoint mutation or CPU fallback.
An export creates new ONNX and .export.json files; it does not reproduce the
historical ONNX hash or establish natural-speech alignment quality.
"""
from __future__ import annotations

import argparse
import gc
import hashlib
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
from datetime import datetime, timezone

CHECKPOINT_SHA256 = "488fd4f16de84438ffc945334278c1b9fb9b7159a806c1080b16111a958c945d"
CHECKPOINT_BYTES = 377_664_473
CHECKPOINT_URL = "https://download.pytorch.org/torchaudio/models/wav2vec2_fairseq_base_ls960_asr_ls960.pth"
EXPORT_FORMAT = "linewise-ctc-recovery-export-20261022-v1"
LABELS = ["-", "|", "E", "T", "A", "O", "N", "I", "H", "S", "R", "D", "L", "U", "M", "W", "C", "F", "G", "Y", "P", "B", "V", "K", "'", "X", "J", "Q", "Z"]
PROJECTION_AXES = [0] + list(range(4, 32))
DUMMY_SAMPLES = 16_000


def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            value.update(block)
    return value.hexdigest()


def encoded(value: object) -> str:
    return json.dumps(value, ensure_ascii=True, sort_keys=True, separators=(",", ":"), allow_nan=False)


def model_recipe(reference: Path) -> dict:
    # This identifies the Python reference used in the original model contract,
    # not the current Rust decoder (which has its own production identity).
    return {
        "format": "linewise-ctc-onnx-ls960-v1",
        "original_checkpoint_sha256": CHECKPOINT_SHA256,
        "language": "en", "sample_rate": 16_000,
        "stride_samples": 320, "receptive_samples": 400,
        "labels": LABELS, "blank_index": 0,
        "projection_axes": PROJECTION_AXES,
        "output": "unnormalized_float32_logits", "opset_version": 17,
        "quantized": False, "external_data": False,
        "alignment_algorithm_sha256": digest(reference),
        "min_word_confidence": 0.5,
    }


def arguments() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--checkpoint", type=Path, required=True, help="Existing exact official LS960 .pth; never downloaded")
    parser.add_argument("--output", type=Path, required=True, help="New .onnx path; parent directory must exist")
    parser.add_argument("--device", choices=("cuda", "cpu"), default="cuda", help="Developer export device; CUDA failure never falls back to CPU")
    parser.add_argument("--reference-script", type=Path, default=Path(__file__).resolve().parents[1] / "crates/linewise-media/src/ctc_alignment.py")
    parser.add_argument("--check-only", action="store_true", help="Validate paths/checkpoint hash and print recipe; no Torch/ONNX import")
    return parser.parse_args()


def checked_paths(args: argparse.Namespace) -> tuple[Path, Path, Path, Path]:
    checkpoint = args.checkpoint.resolve(strict=True)
    reference = args.reference_script.resolve(strict=True)
    output = args.output.absolute()
    if output.suffix.lower() != ".onnx":
        raise ValueError("Output must have an .onnx extension")
    if not output.parent.is_dir():
        raise ValueError("Output parent directory must already exist")
    manifest = output.with_suffix(output.suffix + ".export.json")
    if output.exists() or manifest.exists():
        raise FileExistsError("Output or export manifest exists; choose a new path")
    if checkpoint.stat().st_size != CHECKPOINT_BYTES or digest(checkpoint) != CHECKPOINT_SHA256:
        raise ValueError("Checkpoint differs from the pinned official LS960 weight")
    return checkpoint, output, manifest, reference


def check_container(model, onnx) -> None:
    if not 7 <= model.ir_version <= 10:
        raise ValueError(f"Exported IR {model.ir_version} is not supported by the current Rust reader")
    if [(item.domain, item.version) for item in model.opset_import] != [("", 17)]:
        raise ValueError("Expected exactly the standard ONNX opset 17")
    if model.functions or model.training_info:
        raise ValueError("Function/training containers are not supported by the current Rust reader")
    if len(model.graph.input) != 1 or len(model.graph.output) != 1:
        raise ValueError("Expected one waveform input and one logits output")
    input_value, output_value = model.graph.input[0], model.graph.output[0]
    for value in (input_value, output_value):
        if value.type.tensor_type.elem_type != onnx.TensorProto.FLOAT:
            raise ValueError("Expected FP32 input and output")
    input_shape = input_value.type.tensor_type.shape.dim
    output_shape = output_value.type.tensor_type.shape.dim
    if input_value.name != "waveform" or len(input_shape) != 2 or input_shape[0].dim_value != 1 or not input_shape[1].dim_param:
        raise ValueError("Input must be waveform Float[1,dynamic_samples]")
    if output_value.name != "logits" or len(output_shape) != 3 or not ((output_shape[0].HasField("dim_value") and output_shape[0].dim_value == 1) or output_shape[0].dim_param) or not output_shape[1].dim_param or output_shape[2].dim_value != 29:
        raise ValueError("Output must be logits Float[1-or-symbolic,dynamic_frames,29]")
    # Export is self-contained; no external tensor file may be shipped silently.
    def graph_tensors(graph):
        yield from graph.initializer
        for item in graph.sparse_initializer:
            yield item.values
            yield item.indices
        for node in graph.node:
            for attribute in node.attribute:
                if attribute.HasField("t"):
                    yield attribute.t
                yield from attribute.tensors
                if attribute.HasField("g"):
                    yield from graph_tensors(attribute.g)
                for nested in attribute.graphs:
                    yield from graph_tensors(nested)
    if any(tensor.external_data or tensor.data_location == onnx.TensorProto.EXTERNAL for tensor in graph_tensors(model.graph)):
        raise ValueError("External tensor data is forbidden by the current model contract")


def export(args, checkpoint: Path, output: Path, manifest: Path, recipe: dict) -> dict:
    # Heavy imports occur only after explicit input checks and never under --help
    # or --check-only. No hub.get_model()/URL-loading API is used.
    import torch
    import torchaudio
    import onnx

    if torch.__version__.split("+")[0] != "2.7.0" or torchaudio.__version__.split("+")[0] != "2.7.0":
        raise ValueError("This recovery exporter expects Torch/TorchAudio 2.7.0; it never installs or upgrades them")
    if args.device == "cuda" and not torch.cuda.is_available():
        raise RuntimeError("CUDA export requested but unavailable; no CPU fallback was attempted")
    if list(torchaudio.pipelines.WAV2VEC2_ASR_BASE_960H.get_labels()) != LABELS:
        raise ValueError("Installed TorchAudio English labels differ from the pinned 29-label order")
    torch.set_num_threads(1)
    if args.device == "cuda":
        torch.backends.cuda.matmul.allow_tf32 = False
        torch.backends.cudnn.allow_tf32 = False
    device = torch.device(args.device)
    # Source-checked Torch 2.7 APIs: mmap avoids eagerly copying the checkpoint,
    # meta avoids random full-size CPU weights, assign avoids copying into them.
    state = torch.load(checkpoint, map_location="cpu", weights_only=True, mmap=True)
    if state["aux.weight"].shape != (32, 768) or state["aux.bias"].shape != (32,):
        raise ValueError("Checkpoint does not have the original fairseq 32-axis auxiliary layer")
    if any(value.is_floating_point() and value.dtype != torch.float32 for value in state.values()):
        raise ValueError("The pinned export must use FP32 checkpoint parameters")
    state["aux.weight"] = state["aux.weight"][PROJECTION_AXES]
    state["aux.bias"] = state["aux.bias"][PROJECTION_AXES]
    with torch.device("meta"):
        model = torchaudio.models.wav2vec2_base(aux_num_out=29)
    model.load_state_dict(state, strict=True, assign=True)
    del state
    model.eval().requires_grad_(False).to(device)

    class LogitsOnly(torch.nn.Module):
        def __init__(self, acoustic_model):
            super().__init__()
            self.acoustic_model = acoustic_model

        def forward(self, waveform):
            # No waveform normalization and no log-softmax: Rust owns the latter.
            return self.acoustic_model(waveform)[0]

    wrapper = LogitsOnly(model).eval()
    dummy = torch.zeros((1, DUMMY_SAMPLES), dtype=torch.float32, device=device)
    export_identity = {
        "format": EXPORT_FORMAT,
        "exporter_sha256": digest(Path(__file__).resolve()),
        "torch": torch.__version__, "torchaudio": torchaudio.__version__,
        "onnx": onnx.__version__, "device": args.device,
        "dummy_samples": DUMMY_SAMPLES,
        "checkpoint_sha256": CHECKPOINT_SHA256,
        "reference_sha256": recipe["alignment_algorithm_sha256"],
        "waveform_normalization": "none", "weights_dtype": "float32",
        "dynamo": False, "do_constant_folding": True,
        "historical_onnx_hash_reproduction_claimed": False,
    }
    with tempfile.TemporaryDirectory(prefix=".ctc-export-", dir=output.parent) as folder:
        temporary = Path(folder) / "model.onnx"
        with torch.inference_mode():
            torch.onnx.export(
                wrapper, (dummy,), str(temporary),
                input_names=["waveform"], output_names=["logits"],
                dynamic_axes={"waveform": {1: "samples"}, "logits": {1: "frames"}},
                opset_version=17, dynamo=False, external_data=False,
                export_params=True, do_constant_folding=True,
                training=torch.onnx.TrainingMode.EVAL,
            )
        del dummy, wrapper, model
        gc.collect()
        if args.device == "cuda":
            torch.cuda.empty_cache()
        container = onnx.load_model(str(temporary), load_external_data=False)
        check_container(container, onnx)
        metadata = {
            "linewise_ctc_recipe_json": encoded(recipe),
            "linewise_ctc_recipe_sha256": hashlib.sha256(encoded(recipe).encode()).hexdigest(),
            "linewise_ctc_export_json": encoded(export_identity),
        }
        del container.metadata_props[:]
        for key, value in metadata.items():
            entry = container.metadata_props.add()
            entry.key, entry.value = key, value
        onnx.checker.check_model(container)
        onnx.save_model(container, str(temporary), save_as_external_data=False)
        del container
        gc.collect()
        # Check the original input again before publication. New files only;
        # a collision never overwrites an earlier model or validation artifact.
        if digest(checkpoint) != CHECKPOINT_SHA256:
            raise ValueError("Original checkpoint changed during export")
        with temporary.open("rb") as source, output.open("xb") as target:
            shutil.copyfileobj(source, target, length=1024 * 1024)
            target.flush()
            os.fsync(target.fileno())
    result = {
        "status": "exported_not_inference_validated",
        "recorded_at": datetime.now(timezone.utc).isoformat(),
        "model_path": str(output), "model_bytes": output.stat().st_size,
        "model_sha256": digest(output), "model_recipe": recipe,
        "recipe_sha256": metadata["linewise_ctc_recipe_sha256"],
        "export_identity": export_identity,
        "checkpoint_source": CHECKPOINT_URL,
        "natural_audio_or_client_acceptance": False,
    }
    with manifest.open("x", encoding="utf-8", newline="\n") as target:
        target.write(json.dumps(result, indent=2, ensure_ascii=False, allow_nan=False) + "\n")
        target.flush()
        os.fsync(target.fileno())
    return result


def main() -> int:
    args = arguments()
    try:
        checkpoint, output, manifest, reference = checked_paths(args)
        recipe = model_recipe(reference)
        if args.check_only:
            result = {"status": "inputs_verified_no_model_loaded", "recipe": recipe, "device": args.device}
        else:
            result = export(args, checkpoint, output, manifest, recipe)
        print(json.dumps(result, ensure_ascii=False, allow_nan=False))
        return 0
    except Exception as error:
        print(json.dumps({"status": "failed", "type": type(error).__name__, "reason": str(error)}, ensure_ascii=False), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())