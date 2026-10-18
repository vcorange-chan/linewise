"""Read-only offline analysis of the three saved float32 logit arrays.

Answers one question with the already-saved arrays (no Torch/ORT import, no new
inference): do the raw-logit elements that exceed the atol=1e-4/rtol=1e-3 gate
ever include a top-1 or top-2 label of their frame, i.e. could the numeric
difference change a CTC argmax or near-decision? Uses the existing Python312
NumPy 1.26.4 only; records its identity.
"""
import hashlib
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
PREP = Path("C:/Users/1/Documents/OMP/zhuju-step/target/android-ctc-runtime-preparation-20261018-01")
SRC = PREP / "runs/v2-20261018-06"
DIS = PREP / "ort-disable-all-v2-20261018-06-01"
OUT = HERE / "deepseekv4-ctc-rank-analysis-20261018.json"

ATOL = 1e-4
RTOL = 1e-3


def ref(p):
    with p.open("rb") as f:
        return {"path": str(p), "bytes": p.stat().st_size,
                "sha256": hashlib.file_digest(f, "sha256").hexdigest()}


def main():
    paths = [SRC / "pytorch-logits.npy", SRC / "ort-logits.npy", DIS / "ort-logits.npy"]
    before = [ref(p) for p in paths]
    import numpy as np
    assert np.__version__ == "1.26.4", np.__version__
    assert "torch" not in sys.modules and "onnxruntime" not in sys.modules

    reference, optimized, disabled = [np.load(p, allow_pickle=False)[0] for p in paths]
    assert all(x.shape == (337, 29) and x.dtype == np.float32 and np.isfinite(x).all()
               for x in (reference, optimized, disabled))

    result = {}
    for name, actual in [("default_all", optimized), ("disabled", disabled)]:
        delta = np.abs(actual - reference)
        tol = np.float32(ATOL) + np.float32(RTOL) * np.abs(reference)
        failed = delta > tol
        # Rank of each element within its frame by reference logit (0 = argmax).
        rank = (reference < reference.max(axis=-1, keepdims=True)).sum(axis=-1)  # labels below max
        rank_of = np.zeros_like(reference, dtype=np.int64)
        order = np.argsort(reference, axis=-1)[:, ::-1]  # descending
        for f in range(reference.shape[0]):
            for r, j in enumerate(order[f]):
                rank_of[f, j] = r
        top1 = int((failed & (rank_of == 0)).sum())
        top2 = int((failed & (rank_of == 1)).sum())
        beyond2 = int((failed & (rank_of >= 2)).sum())
        max_abs_flat = int(delta.ravel().argmax())
        mi, mj = map(int, np.unravel_index(max_abs_flat, delta.shape))
        # The single failing element with largest |reference| magnitude.
        big = np.abs(reference).copy()
        big[~failed] = 0.0
        bi, bj = map(int, np.unravel_index(int(big.ravel().argmax()), big.shape))

        def prob(x):
            v = x.astype(np.float64)
            s = v - v.max()
            return float(np.exp(s[mi, mj]) / np.exp(s[mi]).sum())

        result[name] = {
            "failing_elements": int(failed.sum()),
            "failing_top1_rank": top1,
            "failing_top2_rank": top2,
            "failing_rank_beyond2": beyond2,
            "argmax_changed": int((actual.argmax(-1) != reference.argmax(-1)).sum()),
            "max_abs_error_location": {"frame": mi, "label": int(mj),
                                       "error": float(delta[mi, mj]),
                                       "reference": float(reference[mi, mj]),
                                       "rank": int(rank_of[mi, mj]),
                                       "reference_probability": prob(reference)},
            "largest_magnitude_failing_location": {"frame": int(bi), "label": int(bj),
                                                    "reference": float(reference[bi, bj]),
                                                    "error": float(delta[bi, bj]),
                                                    "rank": int(rank_of[bi, bj])},
            "rank_histogram": {int(r): int((failed & (rank_of == r)).sum())
                               for r in range(5)},
        }

    after = [ref(p) for p in paths]
    assert before == after
    report = {"status": "offline_rank_analysis_only",
              "numpy_version": np.__version__,
              "numpy_file": ref(Path(np.__file__).resolve()),
              "inputs_before": before, "inputs_after": after, "inputs_unchanged": True,
              "arrays": result,
              "scope": "Saved float32 arrays only; no model executed, no Torch/ORT imported."}
    with OUT.open("x", encoding="utf-8") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    print(json.dumps({"result": ref(OUT), "arrays": result}, indent=2))


if __name__ == "__main__":
    main()
