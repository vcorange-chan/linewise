"""Windows release content gate for the geek packaging script.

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
import json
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
    windows = commands.add_parser("verify-windows-contents")
    windows.add_argument("--release-dir", type=Path, required=True)
    windows.add_argument("--manifest", type=Path, default=None)
    args = parser.parse_args()
    if args.action == "verify-windows-contents":
        sys.exit(verify_windows_contents(args.release_dir, args.manifest))


if __name__ == "__main__":
    main()
