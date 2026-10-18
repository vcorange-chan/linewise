"""Read a frozen monitor log, never contact live processes, SQLite, or models.

Statistics are descriptive. The caller must separately verify complete ASR,
immutable evidence and actual actor exit before making a final run claim.
"""
import argparse
from collections import Counter, defaultdict
import hashlib
import json
from pathlib import Path
import statistics


def quantile(values, fraction):
    values = sorted(values)
    position = (len(values) - 1) * fraction
    lo = int(position)
    hi = min(lo + 1, len(values) - 1)
    return values[lo] + (values[hi] - values[lo]) * (position - lo)


def distribution(values):
    return {"min": min(values), "p10": quantile(values, .1),
            "median": statistics.median(values), "p90": quantile(values, .9),
            "max": max(values), "last": values[-1]}


def slope(rows, field):
    xs = [r["elapsed_seconds"] for r in rows]
    ys = [r[field] for r in rows]
    xbar, ybar = statistics.mean(xs), statistics.mean(ys)
    denominator = sum((x - xbar) ** 2 for x in xs)
    return (sum((x - xbar) * (y - ybar) for x, y in zip(xs, ys)) /
            denominator * 3600 / 1024 ** 2) if denominator else None


def analyze(path):
    raw = path.read_bytes()
    assert raw.endswith(b"\n"), "Only complete frozen JSONL records are accepted"
    events = [json.loads(line) for line in raw.splitlines()]
    samples = [e for e in events if e["kind"] == "sample"]
    assert samples and all(a["elapsed_seconds"] <= b["elapsed_seconds"]
                           for a, b in zip(samples, samples[1:]))
    actors = defaultdict(list)
    for event in samples:
        for process in event["memory"]:
            if process.get("exited"):
                continue
            row = {**process, "elapsed_seconds": event["elapsed_seconds"],
                   "cursor": (event.get("cursor") or {}).get("next_index", 0)}
            actors[(row["role"], row["pid"], row["start_token"])].append(row)
    results = []
    for (role, pid, token), rows in actors.items():
        steady = [row for row in rows if row["cursor"] > 0]
        bins = defaultdict(list)
        for row in steady:
            bins[int(row["elapsed_seconds"] // 600)].append(row)
        block_summary = []
        for index, block in sorted(bins.items()):
            block_summary.append({"elapsed_bin_start_seconds": index * 600,
                "samples": len(block), "cursor_min": min(r["cursor"] for r in block),
                "cursor_max": max(r["cursor"] for r in block),
                **{field: distribution([r[field] for r in block]) for field in
                   ("private_bytes", "working_set_bytes", "peak_working_set_bytes")}})
        fifth = max(1, len(steady) // 5)
        results.append({"role": role, "pid": pid, "start_token": token,
            "samples": len(rows), "first_elapsed_seconds": rows[0]["elapsed_seconds"],
            "last_elapsed_seconds": rows[-1]["elapsed_seconds"],
            "cpu_seconds_first": rows[0]["cpu_seconds"],
            "cpu_seconds_last": rows[-1]["cpu_seconds"],
            "full_observed_distribution": {field: distribution([r[field] for r in rows])
                for field in ("private_bytes", "working_set_bytes", "peak_working_set_bytes")},
            "post_first_accepted": {"samples": len(steady),
                "ols_private_MiB_per_wall_hour_descriptive_only": slope(steady, "private_bytes") if steady else None,
                "first_fifth_private_median_bytes": statistics.median(r["private_bytes"] for r in steady[:fifth]) if steady else None,
                "last_fifth_private_median_bytes": statistics.median(r["private_bytes"] for r in steady[-fifth:]) if steady else None,
                "ten_minute_bins": block_summary}})
    gaps = [b["elapsed_seconds"] - a["elapsed_seconds"]
            for a, b in zip(samples, samples[1:])]
    cursor = max((e.get("cursor") or {}).get("next_index", 0) for e in samples)
    return {"input": str(path.resolve()), "input_sha256": hashlib.sha256(raw).hexdigest(),
        "input_bytes": len(raw), "events": len(events),
        "event_kinds": dict(Counter(e["kind"] for e in events)),
        "sample_count": len(samples), "first_sample_utc": samples[0]["utc"],
        "last_sample_utc": samples[-1]["utc"], "accepted_cursor_at_freeze": cursor,
        "sampling_gap_seconds": distribution(gaps) if gaps else None,
        "gaps_above_10_seconds": sum(g > 10 for g in gaps),
        "actors": results, "full_4h_pass_claimed": False,
        "complete_App_memory_claimed": False, "leak_free_claimed": False,
        "terminal_events_present": any(e["kind"] == "monitor_end" for e in events),
        "limitations": [
            "PrivateUsage is committed private process memory, not resident RAM or Python heap alone.",
            "WorkingSetSize is current resident working set and is affected by OS paging and concurrent builds.",
            "PeakWorkingSetSize is a lifetime OS high-water mark, not monotonic live growth.",
            "PrivateUsage is sampled, with no recorded PeakPrivateUsage; brief commit spikes may be missed.",
            "OLS and bin summaries describe this run only; warmup, varying chunk content and allocator caching confound leak diagnosis.",
            "Only the headless coordinator and its bound Python runner are observed; no Flutter GUI, decoder subprocess tree, GPU allocator or whole-system memory is measured.",
            "No concurrent host free-memory/build-pressure series was collected by this monitor.",
            "Final480 completion, raw/hash chain/manifest, native stop receipts and same-HANDLE parent/runner/reader exits require independent verification."]}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    result = analyze(args.input)
    with args.output.open("x", encoding="utf-8") as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2, allow_nan=False)
        stream.write("\n")
