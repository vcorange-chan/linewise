"""Exact media notice/catalog and runtime byte gates; no legal/source approval.

No download, build, SDK, model or signing operation is performed here.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import zipfile


DEFAULT_BUNDLE = (Path(__file__).resolve().parent.parent /
                  "crates/linewise-media/notices/omp-media/media-sources.json")
CATALOG = "media-sources.json"
PREFIXES = {"windows": "notices/omp-media/", "android": "assets/omp-media/"}
RUNTIME_ENTRIES = {"windows": {"libmpv-2.dll"}, "android": {
    "lib/arm64-v8a/libmpv.so", "lib/x86_64/libmpv.so"}}
SCOPE = ("Exact notice/catalog and declared runtime byte identity only; producer "
         "source correspondence remains unresolved. No legal or distribution approval.")


def require(value, message):
    if not value:
        raise ValueError(message)


def digest(stream):
    return hashlib.file_digest(stream, "sha256").hexdigest()


def file_identity(path):
    with path.open("rb") as stream:
        return {"bytes": path.stat().st_size, "sha256": digest(stream)}


def safe_relative(value):
    require(isinstance(value, str) and value and "\\" not in value,
            "Expected safe relative POSIX path")
    parts = value.split("/")
    for part in parts:
        require(part not in ("", ".", "..") and not part.endswith((".", " "))
                and not any(ord(c) < 32 or c in ':<>"|?*' for c in part),
                "Unsafe relative path: " + value)
        require(not re.fullmatch(r"(?i:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])",
                                 part.split(".")[0]), "Reserved path: " + value)
    return value


def reject_link(path):
    require(not path.is_symlink() and not path.is_junction(),
            "Symlink/junction is not an immutable bundle file: " + str(path))


def strict_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "Duplicate catalog JSON key: " + key)
        result[key] = value
    return result


def declared_identity(value):
    require(isinstance(value, dict) and type(value.get("bytes")) is int
            and value["bytes"] >= 0 and isinstance(value.get("sha256"), str)
            and re.fullmatch(r"[0-9a-f]{64}", value["sha256"]),
            "Invalid declared byte identity")
    return {"bytes": value["bytes"], "sha256": value["sha256"]}


def directories(names):
    return {"/".join(name.split("/")[:i]) for name in names
            for i in range(1, len(name.split("/")))}


def inspect_tree(root, allowed, complete):
    """Reject unexpected entries and aliases before any output is copied."""
    reject_link(root)
    require(root.is_dir(), "Bundle directory missing: " + str(root))
    seen, files = set(), set()
    allowed_dirs = directories(allowed)
    for path in root.rglob("*"):
        reject_link(path)
        name = safe_relative(path.relative_to(root).as_posix())
        folded = name.casefold()
        require(folded not in seen, "Casefold duplicate tree entry: " + name)
        seen.add(folded)
        require(path.resolve().is_relative_to(root.resolve()), "Tree path escapes root")
        if path.is_dir():
            require(name in allowed_dirs, "Unexpected bundle directory: " + name)
        else:
            require(path.is_file() and name in allowed, "Unexpected bundle file: " + name)
            files.add(name)
    if complete:
        require(files == set(allowed), "Bundle files missing from exact source tree")
    return files


def load_bundle(manifest=DEFAULT_BUNDLE):
    manifest = Path(manifest)
    require(manifest.name == CATALOG, "Catalog must be named " + CATALOG)
    reject_link(manifest)
    raw = manifest.read_bytes()
    value = json.loads(raw, object_pairs_hook=strict_object)
    require(isinstance(value, dict) and type(value.get("schema_version")) is int
            and value["schema_version"] == 1 and value.get("bundle_id") == "omp-media",
            "Unsupported media notice catalog")
    require(value.get("source_correspondence_confirmed") is False,
            "Catalog must preserve unresolved source correspondence")
    unresolved = value.get("unresolved")
    require(isinstance(unresolved, list) and unresolved, "Explicit unresolved evidence required")
    for item in unresolved:
        require(isinstance(item, dict) and all(isinstance(item.get(k), str)
                and item[k].strip() for k in ("platform", "id", "details")),
                "Invalid unresolved evidence item")
    require(isinstance(value.get("components"), list) and value["components"]
            and all(isinstance(c, dict) and c for c in value["components"]),
            "Nonempty component metadata required")
    bindings = value.get("runtime_bindings")
    require(isinstance(bindings, dict) and set(bindings) == set(RUNTIME_ENTRIES),
            "Both runtime platforms required")
    for platform, expected in RUNTIME_ENTRIES.items():
        items = bindings[platform]
        require(isinstance(items, list) and all(isinstance(x, dict) for x in items),
                "Runtime bindings must be a list")
        names = [safe_relative(x.get("entry")) for x in items]
        require(len(names) == len(set(n.casefold() for n in names))
                and set(names) == expected, "Incomplete/duplicate runtime bindings: " + platform)
        for item in items:
            declared_identity(item)
    records = value.get("files")
    require(isinstance(records, list) and records, "Notice files required")
    expected = {}
    seen = {CATALOG.casefold()}
    for item in records:
        require(isinstance(item, dict), "Invalid notice file record")
        name = safe_relative(item.get("path"))
        require(name.casefold() not in seen, "Duplicate/self catalog notice path: " + name)
        seen.add(name.casefold())
        require(isinstance(item.get("origin"), dict) and item["origin"],
                "Notice origin metadata required")
        expected[name] = declared_identity(item)
    expected[CATALOG] = {"bytes": len(raw), "sha256": hashlib.sha256(raw).hexdigest()}
    root = manifest.parent
    inspect_tree(root, expected, complete=True)
    for name, identity in expected.items():
        require(file_identity(root / name) == identity, "Source notice bytes changed: " + name)
    return {"root": root, "catalog": value, "files": expected}


def proof(bundle, platform, notices, runtime):
    return {"bundle_id": "omp-media", "platform": platform,
            "source_only": platform == "source_only",
            "source_correspondence_confirmed": False,
            "unresolved": bundle["catalog"]["unresolved"],
            "bundle_ref": {"path": str((bundle["root"] / CATALOG).resolve()),
                           **bundle["files"][CATALOG]},
            "source_file_count": len(bundle["files"]),
            "catalog": bundle["files"][CATALOG], "files": notices,
            "runtime_bindings": runtime, "runtime_checked": platform != "source_only", "scope": SCOPE}


def verify_source(manifest=DEFAULT_BUNDLE):
    bundle = load_bundle(manifest)
    return proof(bundle, "source_only", bundle["files"], [])


def copy_windows(release_dir, manifest=DEFAULT_BUNDLE):
    bundle = load_bundle(manifest)
    release = Path(release_dir)
    require(release.is_dir(), "Existing Windows release directory required")
    runtime = []
    for item in bundle["catalog"]["runtime_bindings"]["windows"]:
        path = release / item["entry"]
        reject_link(path)
        require(file_identity(path) == declared_identity(item), "Windows runtime binding differs")
        runtime.append(dict(entry=item["entry"], **file_identity(path)))
    destination = release / PREFIXES["windows"]
    # Include the parent: a linked notices directory must not redirect writes.
    reject_link(destination.parent)
    if destination.exists():
        files = inspect_tree(destination, bundle["files"], complete=False)
        for name in files:
            require(file_identity(destination / name) == bundle["files"][name],
                    "Refusing changed existing destination: " + name)
    else:
        reject_link(destination)
    # All source/runtime/existing-output validation precedes the first mkdir/copy.
    for name, identity in bundle["files"].items():
        target = destination / name
        target.parent.mkdir(parents=True, exist_ok=True)
        if not target.exists():
            with (bundle["root"] / name).open("rb") as src, target.open("xb") as dst:
                shutil.copyfileobj(src, dst, length=1024 * 1024)
        require(file_identity(target) == identity, "Copied bundle byte identity differs")
    return proof(bundle, "windows", bundle["files"], runtime)


def verify_archive(path, platform, manifest=DEFAULT_BUNDLE):
    bundle = load_bundle(manifest)
    prefix = PREFIXES[platform]
    expected = {prefix + name: identity for name, identity in bundle["files"].items()}
    runtime = bundle["catalog"]["runtime_bindings"][platform]
    with zipfile.ZipFile(path) as archive:
        seen, members = set(), {}
        allowed_dirs = directories(expected)
        for member in archive.infolist():
            name = safe_relative(member.filename.rstrip("/") if member.is_dir() else member.filename)
            require(name.casefold() not in seen, "Duplicate/casefold archive entry: " + name)
            seen.add(name.casefold())
            # ZIP Unix symlink type is never a notice/runtime regular file.
            require((member.external_attr >> 16) & 0o170000 != 0o120000,
                    "Archive symlink is not an immutable file: " + name)
            if name.casefold().startswith(prefix.casefold()):
                require((member.is_dir() and name in allowed_dirs)
                        or (not member.is_dir() and name in expected),
                        "Unexpected/aliased packaged bundle entry: " + name)
            if not member.is_dir():
                members[name] = member
        required = dict(expected)
        required.update({item["entry"]: declared_identity(item) for item in runtime})
        for name, identity in required.items():
            require(name in members, "Packaged notice/runtime missing: " + name)
            member = members[name]
            require(member.file_size == identity["bytes"], "Packaged byte length differs: " + name)
            with archive.open(member) as stream:
                require(digest(stream) == identity["sha256"], "Packaged bytes changed: " + name)
    return proof(bundle, platform, expected, runtime)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    source = commands.add_parser("verify-source")
    source.add_argument("--bundle", type=Path, default=DEFAULT_BUNDLE)
    for action, argument in (("copy-windows", "--release-dir"),
                             ("verify-windows-archive", "--archive"), ("verify-apk", "--apk")):
        command = commands.add_parser(action)
        command.add_argument("--bundle", type=Path, default=DEFAULT_BUNDLE)
        command.add_argument(argument, type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.action == "verify-source":
            result = verify_source(args.bundle)
        elif args.action == "copy-windows":
            result = copy_windows(args.release_dir, args.bundle)
        else:
            platform = "android" if args.action == "verify-apk" else "windows"
            result = verify_archive(args.apk if platform == "android" else args.archive, platform, args.bundle)
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0
    except (ValueError, OSError, KeyError, TypeError, zipfile.BadZipFile) as error:
        print(json.dumps({"error": str(error)}, ensure_ascii=False))
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
