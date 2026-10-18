"""Development-only future-schema rejection check against a private SQLite backup.

The source must be a closed test database, never a user's database. No schema
rewriting, provider configuration, model, SDK or network fixture is involved.
"""
from __future__ import annotations

import argparse
import base64
from contextlib import closing
import hashlib
import json
from pathlib import Path
import sqlite3
import subprocess
import time


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def save(path: Path, data) -> None:
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def file_identity(path: Path) -> dict:
    if not path.exists():
        return {"path": str(path), "exists": False}
    data = path.read_bytes()
    return {"path": str(path), "exists": True, "bytes": len(data), "sha256": sha(data)}


def sqlite_files(path: Path) -> list[dict]:
    return [file_identity(Path(str(path) + suffix)) for suffix in ("", "-wal", "-shm")]


def cell(value):
    if isinstance(value, bytes):
        return {"blob_base64": base64.b64encode(value).decode("ascii")}
    return {"type": type(value).__name__, "value": value}


def snapshot(path: Path) -> dict:
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as conn:
        version = conn.execute("PRAGMA user_version").fetchone()[0]
        integrity = conn.execute("PRAGMA integrity_check").fetchone()[0]
        schema = conn.execute("SELECT type,name,tbl_name,sql FROM sqlite_schema ORDER BY type,name").fetchall()
        tables = []
        for name, in conn.execute("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name"):
            quoted = '"' + name.replace('"', '""') + '"'
            encoded = sorted(json.dumps([cell(v) for v in row], ensure_ascii=False, separators=(",", ":")).encode()
                             for row in conn.execute("SELECT * FROM " + quoted))
            tables.append({"table": name, "rows": len(encoded),
                           "sha256": sha(b"\n".join(encoded))})
        media = []
        for payload, in conn.execute("SELECT json FROM material_media"):
            assets = json.loads(payload)
            for key in ("raw_audio_path", "clean_audio_path", "source_media_path"):
                if assets.get(key):
                    media.append({"kind": key, **file_identity(Path(assets[key]))})
        raws = [{"stored_hash": row[0], "actual_sha256": sha(row[1]), "bytes": len(row[1])}
                for row in conn.execute("SELECT hash,bytes FROM raw_responses ORDER BY task_id")]
        assert all(row["stored_hash"] == row["actual_sha256"] for row in raws)
        return {"user_version": version, "integrity_check": integrity,
                "schema_sha256": sha(json.dumps(schema, separators=(",", ":")).encode()),
                "tables": tables, "tables_sha256": sha(json.dumps(tables, separators=(",", ":")).encode()),
                "raw_response_identities": raws, "referenced_media_readonly_identities": media}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, required=True)
    parser.add_argument("--closed-test-db", type=Path, required=True)
    parser.add_argument("--run-dir", type=Path, required=True)
    args = parser.parse_args()
    repo, source, root = args.repo.resolve(), args.closed_test_db.resolve(), args.run_dir.resolve()
    allowed = (repo.parent / "working/native-offline-next/target").resolve()
    assert source.is_relative_to(allowed), "Source must be the confirmed isolated-branch test DB"
    root.mkdir(parents=True, exist_ok=False)
    clone = root / "private-schema20.sqlite"
    binary = repo / "target/geek-final-integration-20261019-01/headless-2c5e7a2e/linewise-headless.exe"
    inputs = [file_identity(Path(__file__).resolve()), file_identity(binary)]
    source_files_before = sqlite_files(source)
    source_before = snapshot(source)
    save(root / "source-before.json", {"files": source_files_before, "database": source_before})
    assert source_before["user_version"] == 20, source_before["user_version"]
    counts = {row["table"]: row["rows"] for row in source_before["tables"]}
    assert counts["materials"] > 0 and counts["raw_responses"] > 0 and counts["material_media"] > 0, counts
    with closing(sqlite3.connect(source.as_uri() + "?mode=ro", uri=True)) as reader:
        with closing(sqlite3.connect(clone)) as writer:
            reader.backup(writer)
    clone_before = snapshot(clone)
    clone_files_before = sqlite_files(clone)
    save(root / "clone-before.json", {"files": clone_files_before, "database": clone_before})
    assert source_before == clone_before, "Backup must include the exact WAL-visible source state"
    started = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    # No --config/--replay/commands; future-version refusal occurs before worker startup.
    process = subprocess.run([str(binary), "--db", str(clone)], input=b"", capture_output=True,
                             timeout=15, creationflags=subprocess.CREATE_NO_WINDOW)
    (root / "headless.stdout.log").write_bytes(process.stdout)
    (root / "headless.stderr.log").write_bytes(process.stderr)
    save(root / "headless-exit.json", {"actual_exit": process.returncode, "started_utc": started,
                                      "ended_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                                      "argv": [str(binary), "--db", str(clone)], "stdin_bytes": 0, "config_passed": False})
    clone_after = snapshot(clone)
    source_after = snapshot(source)
    clone_files_after = sqlite_files(clone)
    source_files_after = sqlite_files(source)
    after_inputs = [file_identity(Path(__file__).resolve()), file_identity(binary)]
    save(root / "clone-after.json", {"files": clone_files_after, "database": clone_after})
    save(root / "source-after.json", {"files": source_files_after, "database": source_after})
    result = {"status": "pending_assertions", "inputs_before": inputs, "inputs_after": after_inputs,
              "actual_exit": process.returncode, "stderr": process.stderr.decode("utf-8", errors="replace"),
              "clone_user_version_before": clone_before["user_version"], "clone_user_version_after": clone_after["user_version"],
              "source_database_unchanged": source_before == source_after,
              "clone_database_unchanged": clone_before == clone_after,
              "source_sqlite_file_identities_unchanged": source_files_before == source_files_after,
              "clone_sqlite_file_identities_unchanged": clone_files_before == clone_files_after,
              "inputs_unchanged": inputs == after_inputs,
              "counts": counts, "business_tables_sha256": clone_before["tables_sha256"],
              "referenced_original_files_unchanged": source_before["referenced_media_readonly_identities"] == source_after["referenced_media_readonly_identities"],
              "external_requests": 0, "models_run": 0, "formal_user_data_used": False,
              "sqlite_file_interpretation": "Business/schema/raw/media digests are authoritative. WAL/SHM or DB-header housekeeping changes, if any, are separately recorded, not a business migration."}
    save(root / "result.json", result)
    assert process.returncode != 0 and not process.stdout, "Future DB must be rejected before any RPC result"
    assert b"database version newer than supported" in process.stderr, process.stderr
    assert source_before == source_after and clone_before == clone_after
    assert clone_after["user_version"] == 20 and inputs == after_inputs
    result["status"] = "passed_actual_packaged_future_schema_refusal"
    save(root / "result.json", result)
    print(json.dumps({key: result[key] for key in ("status", "actual_exit", "clone_user_version_after", "source_database_unchanged", "clone_database_unchanged", "source_sqlite_file_identities_unchanged", "clone_sqlite_file_identities_unchanged")}), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
