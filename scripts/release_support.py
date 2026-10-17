"""Shared default-loader and Windows content gates for packaging.

Verifies the runtime files that the audit (validation/reviews/glm53-release-audit.md,
W2) found missing from the previous four-item check:

1. A small core set of necessary runtime files, each justified by a function
   (engine, Rust bridge, playback engine, media plugins, credential plugin,
   ICU data, assets). The core set is required even when a manifest is absent.
2. Every entry of the Flutter-generated install_manifest.txt must exist in the
   release directory, so a plugin that silently drops a file fails packaging.
   The manifest is produced by the build itself; nothing is hardcoded from a
   developer machine beyond the functional core set.
3. Every shipped EXE/DLL is parsed as x64 PE, including files outside the
   manifest. Normal/delay Debug CRT imports and bundled Debug runtime files are
   rejected. Host-installed DLLs are never used as proof of redistributability.

Executable checks only; no build, no model, no network.
"""

import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

from windows_pe_imports import InvalidPE, inspect_release

REPO = Path(__file__).resolve().parent.parent

# (relative path, why it is necessary). Kept minimal: each entry maps to a
# named runtime function; the full file list still comes from the manifest.
CORE_RUNTIME_FILES = (
    ("linewise_app.exe", "application entry"),
    ("linewise_ffi.dll", "Rust business bridge"),
    ("flutter_windows.dll", "Flutter engine"),
    ("data", "Flutter assets directory"),
    ("data/flutter_assets", "Flutter application assets"),
    ("data/icudtl.dat", "engine ICU runtime data"),
    ("libmpv-2.dll", "playback engine (media_kit)"),
    ("media_kit_video_plugin.dll", "video plugin"),
    ("media_kit_libs_windows_video_plugin.dll", "bundled playback libs plugin"),
    ("flutter_secure_storage_windows_plugin.dll", "credential storage plugin"),
)

MANIFEST_ENTRY = "runner/{0}/{1}"


def default_loader_stem(source):
    """Read the generated literal, ignoring comments rather than matching examples."""
    tokens = [m.group() for m in re.finditer(
        r'\s+|//[^\r\n]*|/\*.*?\*/|r?\'(?:\\.|[^\'\\])*\'|r?"(?:\\.|[^"\\])*"|[A-Za-z_$][\w$]*|.',
        source, re.S)
        if not m.group().isspace() and not m.group().startswith(("//", "/*"))]
    start = ["static", "const", "kDefaultExternalLibraryLoaderConfig", "=",
             "ExternalLibraryLoaderConfig", "("]
    matches = [i + len(start) for i in range(len(tokens))
               if tokens[i:i + len(start)] == start]
    if len(matches) != 1:
        raise ValueError("Expected one generated kDefaultExternalLibraryLoaderConfig constructor")
    depth, stems = 1, []
    for i in range(matches[0], len(tokens)):
        token = tokens[i]
        if depth == 1 and tokens[i:i + 2] == ["stem", ":"]:
            literal = tokens[i + 2] if i + 2 < len(tokens) else ""
            match = re.fullmatch(r'''r?(['"])([A-Za-z_][A-Za-z0-9_]*)\1''', literal)
            if not match or i + 3 >= len(tokens) or tokens[i + 3] not in (",", ")"):
                raise ValueError("Generated loader stem must be a nonempty native-library literal")
            stems.append(match.group(2))
        if token == "(":
            depth += 1
        elif token == ")":
            depth -= 1
            if depth == 0:
                break
    if depth != 0 or len(stems) != 1 or stems[0].upper() == "UNKNOWN":
        raise ValueError("Generated default loader stem is UNKNOWN, missing or ambiguous")
    return stems[0]


def verify_default_loader(repo, cargo="cargo"):
    """Cargo decides the cdylib name; no dependency fetch or compilation runs."""
    repo = Path(repo).resolve()
    manifest = (repo / "crates/linewise-ffi/Cargo.toml").resolve(strict=True)
    generated = repo / "apps/linewise_app/lib/src/rust/frb_generated.dart"
    command = [cargo, "metadata", "--no-deps", "--offline", "--locked",
               "--format-version", "1", "--manifest-path", str(manifest)]
    try:
        result = subprocess.run(command, cwd=repo, capture_output=True,
                                text=True, encoding="utf-8", timeout=30)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise ValueError(f"Cannot read locked offline Cargo native target: {error}") from error
    if result.returncode:
        raise ValueError("Locked offline Cargo metadata failed: " + result.stderr.strip())
    metadata = json.loads(result.stdout)
    packages = [p for p in metadata["packages"]
                if Path(p["manifest_path"]).resolve() == manifest]
    if len(packages) != 1:
        raise ValueError("Cargo metadata did not uniquely identify the exact FFI manifest")
    targets = [t for t in packages[0]["targets"] if "cdylib" in t["crate_types"]]
    if len(targets) != 1 or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", targets[0]["name"]):
        raise ValueError("Exact FFI package must have one valid cdylib target")
    expected = targets[0]["name"]
    actual = default_loader_stem(generated.read_text(encoding="utf-8"))
    if actual != expected:
        raise ValueError(f"Generated default loader stem {actual!r} differs from Cargo cdylib {expected!r}")
    digest = lambda path: hashlib.sha256(path.read_bytes()).hexdigest()
    return {"manifest": str(manifest), "manifest_sha256": digest(manifest),
            "generated": str(generated), "generated_sha256": digest(generated),
            "cargo_package": packages[0]["name"], "cargo_cdylib_target": expected,
            "default_loader_stem": actual,
            "native_basenames": {"Windows": expected + ".dll", "Android": "lib" + expected + ".so"},
            "metadata_mode": "--no-deps --offline --locked", "verified": True}


def fail(message):
    print(json.dumps({"error": message}, ensure_ascii=False))
    return 1


def verify_windows_contents(release_dir, manifest):
    release = release_dir.resolve()
    if not release.is_dir():
        return fail(f"release directory does not exist: {release}")

    missing = []
    not_pe = []
    checked = []

    def check_entry(relative, origin):
        target = release / relative
        directory = relative in ("data", "data/flutter_assets")
        if (directory and not target.is_dir()) or (
            not directory and (not target.is_file() or target.stat().st_size == 0)
        ):
            missing.append({"path": relative, "required_by": origin})
            return
        if relative.lower().endswith((".exe", ".dll")):
            with target.open("rb") as stream:
                if stream.read(2) != b"MZ":
                    not_pe.append(relative)
        checked.append({"path": relative, "origin": origin})

    for relative, why in CORE_RUNTIME_FILES:
        check_entry(relative, f"core:{why}")

    manifest_entries = 0
    if manifest:
        for line in manifest.read_text(encoding="utf-8").splitlines():
            entry = line.strip()
            if not entry:
                continue
            marker = "runner/"
            index = entry.find(marker)
            if index < 0:
                return fail(f"manifest line is not a runner path: {entry}")
            after = entry[index + len(marker):]
            config, separator, relative = after.partition("/")
            if not separator or config not in ("Debug", "Release") or not relative:
                return fail(f"manifest line lacks build config segment: {entry}")
            if release.name in ("Debug", "Release") and config != release.name:
                return fail(f"manifest build config differs from release directory: {entry}")
            manifest_entries += 1
            check_entry(relative, "install_manifest")

    if missing or not_pe:
        return fail(json.dumps({
            "missing": missing,
            "not_a_windows_pe_image": not_pe,
        }, ensure_ascii=False))

    try:
        imports = inspect_release(release)
    except (InvalidPE, OSError) as error:
        return fail(f"invalid release PE imports: {error}")
    if imports["debug_crt_dependencies"]:
        return fail(json.dumps({
            "debug_crt_dependencies": imports["debug_crt_dependencies"],
            "reason": "Debug CRT dependencies cannot be accepted in a Release package",
        }, ensure_ascii=False))

    print(json.dumps({
        "release_dir": str(release),
        "core_files": len(CORE_RUNTIME_FILES),
        "manifest_entries": manifest_entries,
        "verified": checked,
        "pe_imports": imports,
        "dependency_scope": "Normal and delay imports only; no clean-machine or dynamic-loading proof",
    }, ensure_ascii=False, indent=2))
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    loader = commands.add_parser("verify-default-loader")
    loader.add_argument("--repo", type=Path, default=REPO)
    windows = commands.add_parser("verify-windows-contents")
    windows.add_argument("--release-dir", type=Path, required=True)
    windows.add_argument("--manifest", type=Path, default=None)
    args = parser.parse_args()
    if args.action == "verify-default-loader":
        try:
            proof = verify_default_loader(args.repo)
        except (ValueError, OSError, KeyError) as error:
            sys.exit(fail(str(error)))
        print(json.dumps(proof, ensure_ascii=False, indent=2))
        return
    if args.action == "verify-windows-contents":
        sys.exit(verify_windows_contents(args.release_dir, args.manifest))


if __name__ == "__main__":
    main()
