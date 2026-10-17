"""Create one explicit experimental translation unit; never edit the vendor tree."""
import argparse
import difflib
import hashlib
import json
from pathlib import Path

SOURCE_SHA256 = "891168a838301bd2baa5e8b87422a854dafeeb7da914d40a2e4c6bf33ff448ed"
PATCH_SHA256 = "33b6b3d22b7a63819c97bcf576c35bd05f319c2842f4ada2c880f2c3c84cdecf"
OVERLAY_SHA256 = "a085e66c9b80db4899327484d47a42a718cfe3c9948617c419de3ae31258f075"
OLD = "                    // TODO: make sure this is the worst-case scenario\n                    const int n_tokens = hparams.n_text_ctx;\n"
NEW = "                    // Initial reservation only; GGML grows the graph for larger real batches.\n                    const int n_tokens = std::min(32, hparams.n_text_ctx);\n"


def digest(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", type=Path, required=True, help="Pinned vendor root")
    parser.add_argument("--output", type=Path, required=True, help="Generated translation unit outside vendor")
    args = parser.parse_args()
    vendor = args.source.resolve()
    output = args.output.resolve()
    if output.is_relative_to(vendor):
        raise ValueError("Experimental overlay must not modify the pinned vendor tree")
    source = (vendor / "src/whisper.cpp").read_text(encoding="utf-8")
    patch = (Path(__file__).resolve().parent / "patches/decoder-init-batch32-v1.patch").read_text(encoding="utf-8")
    if digest(source) != SOURCE_SHA256 or digest(patch) != PATCH_SHA256 or source.count(OLD) != 1:
        raise ValueError("Experimental overlay requires the exact pinned source and patch")
    changed = source.replace(OLD, NEW)
    actual_patch = "".join(difflib.unified_diff(source.splitlines(keepends=True), changed.splitlines(keepends=True), fromfile="a/src/whisper.cpp", tofile="b/src/whisper.cpp", n=3))
    if actual_patch != patch or digest(changed) != OVERLAY_SHA256:
        raise ValueError("Generated source does not exactly match the reviewed patch")
    if output.exists() and output.read_text(encoding="utf-8") != changed:
        raise ValueError("Refusing to overwrite an unrelated existing translation unit")
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(changed, encoding="utf-8", newline="\n")
    proof = {"id": "decoder-init-batch32-v1", "source_normalized_sha256": SOURCE_SHA256, "patch_sha256": PATCH_SHA256, "generated_source_sha256": OVERLAY_SHA256, "initial_tokens": 32, "actual_inference_parameters_changed": False}
    output.with_suffix(".json").write_text(json.dumps(proof, indent=2), encoding="utf-8")
    print("EXPLICIT_DECODER_OVERLAY_PREPARED " + json.dumps(proof))


if __name__ == "__main__":
    main()
