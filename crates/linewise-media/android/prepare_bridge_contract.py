"""Prepare/check private fixtures for the explicit Android API3 profile target.

No build, ADB, installation, model, network, keys, or production-data mutation.
The original complete database is opened read-only; only an owned backup runs
on Android. Full course data stays in the private output, never console JSON.
"""
from __future__ import annotations

import argparse
import base64
from contextlib import closing
import hashlib
import json
from pathlib import Path
import re
import sqlite3
import struct


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        sha = hashlib.sha256()
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            sha.update(block)
        return sha.hexdigest()


def encoded(value):
    if isinstance(value, bytes):
        return {"blob_sha256": hashlib.sha256(value).hexdigest(), "bytes": len(value)}
    return value


def snapshot(path: Path) -> dict:
    with closing(sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)) as db:
        names = {row[0] for row in db.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        for name in ("processing_jobs", "materials", "raw_responses"):
            if name not in names:
                raise ValueError("Required fixture table missing: " + name)
        pending = db.execute("SELECT count(*) FROM processing_jobs WHERE state NOT IN ('completed','cancelled')").fetchone()[0]
        if pending:
            raise ValueError("Fixture contains unfinished jobs; copying for getter prohibited")
        tables = {}
        for name in sorted(names - {"sqlite_sequence", "processing_worker"}):
            quoted = name.replace('"', '""')
            rows = [json.dumps([encoded(value) for value in row], sort_keys=True, ensure_ascii=False,
                               separators=(",", ":")) for row in db.execute('SELECT * FROM "' + quoted + '"')]
            tables[name] = {"rows": len(rows), "rowset_sha256": hashlib.sha256("\n".join(sorted(rows)).encode()).hexdigest()}
        raw = []
        for task, expected, value in db.execute("SELECT task_id,hash,bytes FROM raw_responses ORDER BY task_id"):
            if hashlib.sha256(value).hexdigest() != expected:
                raise ValueError("Original raw checksum mismatch")
            raw.append({"task_id": task, "sha256": expected, "bytes": len(value)})
        materials = list(db.execute("SELECT material_id,json FROM materials ORDER BY material_id"))
        if len(materials) != 1:
            raise ValueError("Exactly one complete Material required")
        material_id, original = materials[0]
        material = json.loads(original)
        words = sum(len(cue["words"]) for cue in material["raw"]["cues"])
        if words != 34:
            raise ValueError("This diagnostic is bound to the existing 34-word saved-ASR fixture")
        return {"pending_jobs": pending, "business_tables": tables, "raw_receipts": raw,
                "material_id": material_id, "raw_word_count": words,
                "material_original_json_sha256": hashlib.sha256(original.encode()).hexdigest(),
                "material_value": material}


def write_new(path: Path, value: dict) -> None:
    with path.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def prepare(source: Path, output: Path, run_id: str, tool_source: Path) -> dict:
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", run_id):
        raise ValueError("Invalid run ID")
    source, output, tool_source = source.resolve(), output.resolve(), tool_source.resolve()
    if output.exists():
        raise ValueError("Output must not exist; original evidence is never overwritten")
    if not tool_source.is_file() or tool_source.suffix != ".dart":
        raise ValueError("Explicit existing diagnostic Dart source required")
    original_sha = digest(source)
    before = snapshot(source)
    output.mkdir(parents=True, exist_ok=False)
    backup = output / "getter-input.sqlite"
    with closing(sqlite3.connect(source.as_uri() + "?mode=ro", uri=True)) as db:
        with closing(sqlite3.connect(backup)) as destination:
            db.backup(destination)
    if snapshot(backup) != before or snapshot(source) != before or digest(source) != original_sha:
        raise ValueError("Source or backup changed during fixture preparation")
    expected = output / "getter-expected.json"
    write_new(expected, before.pop("material_value"))
    manifest = {"version": 1, "run_id": run_id,
                "diagnostic_target": "tool/android_bridge_contract.dart",
                "diagnostic_source_sha256": digest(tool_source),
                "source_database_sha256": original_sha,
                "database": {"file": backup.name, "sha256": digest(backup), "bytes": backup.stat().st_size},
                "expected_material": {"file": expected.name, "sha256": digest(expected), "bytes": expected.stat().st_size},
                **before,
                "scope": "completed saved-ASR getter backup; no model, provider setup, import, or FGS"}
    write_new(output / "fixture.json", manifest)
    return {"status": "prepared_not_run", "run_id": run_id, "output": str(output),
            "fixture_sha256": digest(output / "fixture.json"),
            "diagnostic_source_sha256": manifest["diagnostic_source_sha256"],
            # Flutter reads this via a project property, not the hyphenated
            # ORG_GRADLE_PROJECT environment name used by the failed old run.
            "flutter_arguments": ["--target=tool/android_bridge_contract.dart",
                                  "--dart-define=LINEWISE_BRIDGE_SOURCE_SHA=" + manifest["diagnostic_source_sha256"]],
            "gradle_arguments": ["-Ptarget=tool/android_bridge_contract.dart",
                                 "-Pdart-defines=" + base64.b64encode(
                                     ("LINEWISE_BRIDGE_SOURCE_SHA=" + manifest["diagnostic_source_sha256"]).encode()).decode()],
            "launch_route": f"/bridge-contract?run_id={run_id}&fixture_sha={digest(output / 'fixture.json')}",
            "private_input_relative_path": f"files/bridge-contract-inputs/{run_id}",
            "private_proof_relative_path": f"files/bridge-contract-proofs/{run_id}",
            "device_permission_gate": "Verify actual diagnostic profile run-as access first. Never weaken Release or clear app data.",
            "build_install_model_or_adb_performed": False}


def probabilities(material: dict) -> list[tuple[str, float, int]]:
    result = []
    def add(words, path):
        for index, word in enumerate(words):
            number = word["confidence"]
            bits = struct.unpack("<I", struct.pack("<f", number))[0]
            result.append((f"{path}[{index}]", number, bits))
    for track in ("raw", "linear"):
        for index, cue in enumerate(material[track]["cues"]):
            add(cue["words"], f"{track}.cues[{index}].words")
    for index, sentence in enumerate(material["sentences"]):
        add(sentence["words"], f"sentences[{index}].words")
    return result


def check(fixture_dir: Path, proof_dir: Path) -> dict:
    manifest_file = fixture_dir / "fixture.json"
    manifest = json.loads(manifest_file.read_text(encoding="utf-8"))
    for name in ("database", "expected_material"):
        item = manifest[name]
        if item["file"] not in ("getter-input.sqlite", "getter-expected.json") or digest(fixture_dir / item["file"]) != item["sha256"]:
            raise ValueError("Original prepared fixture checksum mismatch")
    report_file = proof_dir / "android_bridge_contract.json"
    report = json.loads(report_file.read_text(encoding="utf-8"))
    if report.get("status") != "passed" or report.get("errors"):
        raise ValueError("Diagnostic has not actually passed")
    if report.get("fixture") != manifest or report.get("fixture_sha256") != digest(manifest_file):
        raise ValueError("Device proof uses a different fixture")
    if report.get("source_sha256") != manifest["diagnostic_source_sha256"] or report.get("actual_api_version") != 3:
        raise ValueError("Actual source/API3 proof mismatch")
    expected = json.loads((fixture_dir / "getter-expected.json").read_text(encoding="utf-8"))
    current = snapshot(proof_dir / "getter.sqlite")
    if current["business_tables"] != manifest["business_tables"] or current["material_value"] != expected:
        raise ValueError("Getter altered durable business evidence")
    if current["raw_receipts"] != manifest["raw_receipts"]:
        raise ValueError("Original raw was changed")
    values = probabilities(expected)
    observed = report["getter"]["confidence_observations"]
    if len(observed) != len(values) * 2 or report["getter"]["missing_result"] is not None:
        raise ValueError("Missing/null or confidence coverage mismatch")
    for representation, observations in (("stored_json", observed[:len(values)]),
                                         ("typed_android", observed[len(values):])):
        for (path, original, bits), value in zip(values, observations, strict=True):
            actual_bits = struct.unpack("<I", struct.pack("<f", value["original_numeric_value"]))[0]
            if (value["representation"], value["path"], value["ieee754_binary32_bits"], actual_bits) != (representation, path, bits, bits):
                raise ValueError("Confidence IEEE754 evidence mismatch")
            if representation == "stored_json" and value["original_numeric_value"] != original:
                raise ValueError("Stored confidence decimal was changed")
    events = report["events"]
    if events["http_fixture_calls"] != 2 or events["fixture_errors"]:
        raise ValueError("Event fixture calls/errors mismatch")
    for name in ("events-first", "events-second"):
        with closing(sqlite3.connect((proof_dir / (name + ".sqlite")).resolve().as_uri()+"?mode=ro", uri=True)) as db:
            for table in ("native_stages", "asr_plans", "native_execution_processes"):
                if db.execute("SELECT count(*) FROM " + table).fetchone()[0] != 0:
                    raise ValueError("Model/native work appeared in no-model diagnostic")
            for expected_hash, raw in db.execute("SELECT hash,bytes FROM raw_responses"):
                if hashlib.sha256(raw).hexdigest() != expected_hash:
                    raise ValueError("Event raw checksum mismatch")
    startup = report.get("startup_channels")
    all_entrypoints = False
    if startup is not None:
        if startup.get("status") != "passed" or startup.get("metadata_loopback_calls") != 1:
            raise ValueError("Startup channels did not pass")
        api_dir = Path(__file__).resolve().parents[3] / "crates/linewise-ffi/src/api"
        declared = set()
        for source in api_dir.glob("*.rs"):
            declared.update(re.findall(r"pub (?:async )?fn (\w+)\(", source.read_text(encoding="utf-8")))
        observed = report.get("ffi_entrypoints_seen", [])
        if len(observed) != len(set(observed)) or set(observed) != declared or len(declared) != 27:
            raise ValueError("Declared/observed bridge entrypoints mismatch")
        with closing(sqlite3.connect((proof_dir / "startup.sqlite").resolve().as_uri()+"?mode=ro", uri=True)) as db:
            for table in ("processing_jobs", "native_stages", "asr_plans", "native_execution_processes", "raw_responses"):
                if db.execute("SELECT count(*) FROM " + table).fetchone()[0] != 0:
                    raise ValueError("Startup transport guards unexpectedly admitted business/model work")
        all_entrypoints = True
    return {"status": "passed", "run_id": manifest["run_id"], "api_version": 3,
            "all_declared_entrypoints_observed": all_entrypoints,
            "entrypoint_scope": "Registered transports and expected errors; not successful inference or microphone acceptance.",
            "proof_sha256": digest(report_file), "fixture_sha256": digest(manifest_file),
            "raw_words": manifest["raw_word_count"], "confidence_occurrences_per_representation": len(values),
            "getter_business_evidence_unchanged": True, "event_only_fixture_http_calls": 2,
            "no_model_stage_rows_in_event_databases": True,
            "default_release_gui_acceptance": False,
            "limits": ["Explicit profile diagnostic target, not default production Release.",
                       "Existing saved model evidence only; no inference or semantic quality acceptance.",
                       "Source/build/APK/SO/certificate and restored Release identity are separate device/build receipts."]}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    prep = commands.add_parser("prepare")
    prep.add_argument("--source-db", type=Path, required=True)
    prep.add_argument("--output", type=Path, required=True)
    prep.add_argument("--run-id", required=True)
    prep.add_argument("--tool-source", type=Path, required=True)
    verify = commands.add_parser("check")
    verify.add_argument("--fixture", type=Path, required=True)
    verify.add_argument("--proof", type=Path, required=True)
    args = parser.parse_args()
    result = (prepare(args.source_db, args.output, args.run_id, args.tool_source)
              if args.command == "prepare" else check(args.fixture, args.proof))
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
