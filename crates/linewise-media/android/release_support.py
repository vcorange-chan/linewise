"""Shared media notice, native input and public-signature checks for packaging.

This tool never signs an APK, reads a private key or downloads a model/runtime.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import zipfile

WHISPER_PIN = "d1be6fde11ac6e0407606b4e42fe72d34add8037"
MODULE = Path(__file__).resolve().parent
WORKSPACE = MODULE.parents[2]
NOTICE = MODULE / "licenses/whisper.cpp-LICENSE.txt"
WINDOWS_NOTICE = "notices/linewise-media/whisper.cpp-LICENSE.txt"
APK_NOTICE = "assets/whisper.cpp-LICENSE.txt"
# Exact canonical LF bytes committed to Git (.gitattributes); packages must
# contain these same bytes, without accepting newline-normalized substitutes.
NOTICE_SHA256 = "94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d"
# Exact members of Microsoft's pinned onnxruntime-android:1.22.0 AAR.
# This is a separate runtime identity; it never changes the Whisper recipe.
ORT_AAR_SHA256 = "04a4617a9c797cf49225595e45b5546081cb34c86ac817581141577d3b7dbfe2"
ORT_AAR_URL = "https://repo.maven.apache.org/maven2/com/microsoft/onnxruntime/onnxruntime-android/1.22.0/onnxruntime-android-1.22.0.aar"
ORT_NATIVE_SHA256 = {
    "arm64-v8a": {
        "libonnxruntime.so": "999ecfdb5b5a13e4097487773b6d71ce8a075408a237daab072e8f5e817bd78e",
        "libonnxruntime4j_jni.so": "5614bd018cca9031c4dbcfc2a3bece42fae52861a92ff09c4bd2491bd93ac758",
    },
    "x86_64": {
        "libonnxruntime.so": "e3e67500ac56271802355bad3a46dcfcb90ce6392d9c4793b5a2c48da0d2a4e9",
        "libonnxruntime4j_jni.so": "bc96f7f9245dbf66110dccab9394c9283188ce28c4ad6d8ba3dc1ded842b9324",
    },
}
ORT_NOTICE_SHA256 = {
    "LICENSE.txt": "2f07c72751aed99790b8a4869cf2311df85a860b22ded05fa22803587a48922c",
    "ThirdPartyNotices.txt": "e9e90971a8e75a9a8ac0c6412e29c1202d079998389915aa485f46c816c3b4cc",
}
ORT_NOTICE_ROOT = MODULE / "licenses/onnxruntime-1.22.0"
CTC_RESOLVER_SOURCE = WORKSPACE / "apps/linewise_app/android/app/src/main/kotlin/dev/linewise/linewise_app/NativeMediaChannel.kt"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def adapter_inputs(abi, overlay_metadata=None):
    """Exact local translation/build inputs, never inferred from an old binary."""
    if abi not in {"x86_64", "arm64-v8a"}:
        raise ValueError("Unsupported local speech ABI")
    paths = [MODULE / name for name in (
        "src/main/cpp/local_whisper.cpp", "src/main/cpp/native_response.hpp", "src/main/cpp/native_publish.hpp", "src/main/cpp/native_session.hpp",
        "CMakeLists.txt", "build_whisper.py",
    )]
    paths.append(MODULE.parent / "native-whisper/shared_engine.hpp")
    if overlay_metadata is not None:
        if not isinstance(overlay_metadata, dict) or overlay_metadata.get("id") != "decoder-init-batch32-v1":
            raise ValueError("Unknown explicit decoder overlay identity")
        build = WORKSPACE / "target" / ("whisper-android-" + ("x64" if abi == "x86_64" else abi))
        generated = build / "linewise-overlay/whisper.cpp"
        companion = generated.with_suffix(".json")
        if json.loads(companion.read_text(encoding="utf-8")) != overlay_metadata:
            raise ValueError("Decoder overlay proof differs from the build input")
        paths += [MODULE / "prepare_decoder_overlay.py", MODULE / "patches/decoder-init-batch32-v1.patch", generated, companion]
    sources = {}
    for path in paths:
        if not path.is_file() or not path.resolve().is_relative_to(WORKSPACE.resolve()):
            raise ValueError("Required adapter source is missing or outside the workspace")
        sources[path.relative_to(WORKSPACE).as_posix()] = digest(path)
    return {"version": 1, "sources": sources, "decoder_init_overlay": overlay_metadata}


def confirm_adapter_inputs(expected, abi, overlay_metadata=None):
    if not isinstance(expected, dict) or type(expected.get("version")) is not int or expected.get("version") != 1 or expected != adapter_inputs(abi, overlay_metadata):
        raise ValueError("Local speech adapter inputs changed during build; refusing publication")


def notice_bytes():
    content = NOTICE.read_bytes()
    if hashlib.sha256(content).hexdigest() != NOTICE_SHA256:
        raise ValueError("Media notice changed from the pinned reviewed license")
    return content


def local_speech_inputs(abis, allow_experiment=False):
    inputs = []
    for abi in abis:
        if abi not in {"x86_64", "arm64-v8a"}:
            raise ValueError("Unsupported local speech ABI")
        library = WORKSPACE / "target/media-android-jniLibs" / abi / "liblinewise_whisper.so"
        if not library.is_file() or not library.with_suffix(".json").is_file():
            raise ValueError("Explicitly build the local speech ABI first: " + abi)
        metadata = json.loads(library.with_suffix(".json").read_text(encoding="utf-8"))
        if metadata.get("abi") != abi or metadata.get("whisper_commit") != WHISPER_PIN or metadata.get("bytes") != library.stat().st_size or digest(library) != metadata.get("sha256"):
            raise ValueError("Local speech library does not match the pinned build identity: " + abi)
        if not allow_experiment and metadata.get("decoder_init_overlay") is not None:
            raise ValueError("Release must not silently include an experimental initializer")
        if "decoder_init_overlay" not in metadata or "adapter_inputs" not in metadata:
            raise ValueError("Local speech adapter source identity is missing or stale; explicitly rebuild: " + abi)
        confirm_adapter_inputs(metadata["adapter_inputs"], abi, metadata["decoder_init_overlay"])
        inputs.append(metadata)
    return inputs


def verify_notice_archive(path, entry):
    expected = notice_bytes()
    with zipfile.ZipFile(path) as archive:
        if archive.namelist().count(entry) != 1 or archive.getinfo(entry).file_size != len(expected) or archive.read(entry) != expected:
            raise ValueError("Packaged media notice is missing, duplicated or changed: " + entry)
    return {"entry": entry, "sha256": hashlib.sha256(expected).hexdigest(), "bytes": len(expected)}


def verify_apk_media(apk, abis):
    inputs = local_speech_inputs(abis)
    notice = verify_notice_archive(apk, APK_NOTICE)
    with zipfile.ZipFile(apk) as archive:
        for metadata in inputs:
            entry = "lib/" + metadata["abi"] + "/liblinewise_whisper.so"
            if archive.namelist().count(entry) != 1 or archive.getinfo(entry).file_size != metadata["bytes"] or hashlib.sha256(archive.read(entry)).hexdigest() != metadata["sha256"]:
                raise ValueError("Packaged speech library differs from the default pinned input: " + metadata["abi"])
    return {"notice": notice, "packaged_native_inputs": inputs}


def ctc_resolver_pin_binding():
    """Ensure the package gate and the actual app resolver accept the same bytes."""
    text = CTC_RESOLVER_SOURCE.read_text(encoding="utf-8")
    blocks = re.findall(
        r'check\(sha\s+in\s+setOf\((.*?)\)\)\s*\{\s*"ctc_runtime_bundle_hash_mismatch"', text, re.S)
    pins = re.findall(r'"([a-f0-9]{64})"', blocks[0]) if len(blocks) == 1 else []
    expected = {values["libonnxruntime.so"] for values in ORT_NATIVE_SHA256.values()}
    if len(pins) != len(expected) or set(pins) != expected:
        raise ValueError("CTC resolver and official ORT package runtime pins differ")
    return {"path": str(CTC_RESOLVER_SOURCE.resolve()), "sha256": digest(CTC_RESOLVER_SOURCE),
            "accepted_runtime_sha256": sorted(expected)}


def verify_apk_ctc(apk, abis):
    """Stream exact official ORT members/notices; no SDK, model or JNI call."""
    abis = list(dict.fromkeys(abis))
    if not abis or any(abi not in ORT_NATIVE_SHA256 for abi in abis):
        raise ValueError("Explicit supported CTC runtime ABIs required")
    resolver = ctc_resolver_pin_binding()
    native, notices = [], []
    with zipfile.ZipFile(apk) as archive:
        names = archive.namelist()
        for abi in abis:
            for library, expected in ORT_NATIVE_SHA256[abi].items():
                entry = "lib/" + abi + "/" + library
                if names.count(entry) != 1:
                    raise ValueError("Packaged CTC runtime member missing or duplicated: " + entry)
                with archive.open(entry) as stream:
                    actual = hashlib.file_digest(stream, "sha256").hexdigest()
                if actual != expected:
                    raise ValueError("Packaged CTC runtime differs from the official pinned AAR member: " + entry)
                native.append({"abi": abi, "entry": entry, "bytes": archive.getinfo(entry).file_size,
                               "sha256": actual})
        for name, expected_hash in ORT_NOTICE_SHA256.items():
            source = ORT_NOTICE_ROOT / name
            expected = source.read_bytes()
            if hashlib.sha256(expected).hexdigest() != expected_hash:
                raise ValueError("CTC runtime source notice differs from the pinned original: " + name)
            entry = "assets/onnxruntime-1.22.0/" + name
            if names.count(entry) != 1 or archive.getinfo(entry).file_size != len(expected) or archive.read(entry) != expected:
                raise ValueError("Packaged CTC runtime notice missing, duplicated or changed: " + entry)
            notices.append({"entry": entry, "bytes": len(expected), "sha256": expected_hash,
                            "source": str(source.resolve())})
    return {"runtime": "onnxruntime-android", "version": "1.22.0", "verified_abis": abis,
            "official_aar": {"url": ORT_AAR_URL, "sha256": ORT_AAR_SHA256},
            "resolver_binding": resolver, "native_members": native, "notices": notices,
            "scope": "Exact packaged byte identity and notice gate only; no runtime, model, device or legal approval."}


def copy_windows_notice(directory):
    if not directory.is_dir():
        raise ValueError("Existing Windows release directory required")
    root = directory.resolve()
    destination = root / WINDOWS_NOTICE
    if not destination.resolve().is_relative_to(root):
        raise ValueError("Packaged notice must stay inside the release directory")
    expected = notice_bytes()
    if destination.exists() and destination.read_bytes() != expected:
        raise ValueError("Refusing to overwrite a changed packaged notice")
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_bytes(expected)
    if destination.read_bytes() != expected:
        raise ValueError("Packaged Windows notice checksum mismatch")
    return {"entry": WINDOWS_NOTICE, "sha256": digest(destination), "bytes": destination.stat().st_size}


def public_signature(apk, sdk, java_home, expected_certificate=None):
    tools = sorted((sdk / "build-tools").iterdir(), key=lambda path: tuple(map(int, re.findall(r"\d+", path.name))))
    tools = [path for path in tools if (path / ("apksigner.bat" if os.name == "nt" else "apksigner")).is_file()]
    if not tools:
        raise ValueError("Installed SDK apksigner required for public signature inspection")
    signer = tools[-1] / ("apksigner.bat" if os.name == "nt" else "apksigner")
    environment = dict(os.environ, JAVA_HOME=str(java_home.resolve()))
    result = subprocess.run([str(signer), "verify", "--verbose", "--print-certs", str(apk.resolve())], env=environment, capture_output=True, check=True)
    certificate_digests = re.findall(rb"(?:Signer #\d+|V[1-4](?:\.\d+)? Signer):? certificate SHA-256 digest: ([a-fA-F0-9]{64})", result.stdout)
    if not certificate_digests:
        raise ValueError("APK signature verifier did not return a public certificate identity")
    certificates = [value.decode("ascii").lower() for value in certificate_digests]
    debug = b"CN=Android Debug" in result.stdout
    expected = expected_certificate.lower().replace(":", "") if expected_certificate else None
    if expected and (not re.fullmatch(r"[a-f0-9]{64}", expected) or expected not in certificates):
        raise ValueError("APK signer does not match the explicitly expected public certificate")
    return {"signature_verified": True, "certificate_sha256": certificates, "debug_signing_certificate": debug, "distribution_identity_confirmed": bool(expected and not debug)}, result.stdout


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="action", required=True)
    windows = commands.add_parser("copy-windows-notice")
    windows.add_argument("--directory", type=Path, required=True)
    windows_zip = commands.add_parser("verify-windows-archive")
    windows_zip.add_argument("--archive", type=Path, required=True)
    android = commands.add_parser("verify-apk-notice")
    android.add_argument("--apk", type=Path, required=True)
    apk_media = commands.add_parser("verify-apk-media")
    apk_media.add_argument("--apk", type=Path, required=True)
    apk_media.add_argument("--abi", choices=["x86_64", "arm64-v8a"], action="append", required=True)
    apk_ctc = commands.add_parser("verify-apk-ctc")
    apk_ctc.add_argument("--apk", type=Path, required=True)
    apk_ctc.add_argument("--abi", choices=["x86_64", "arm64-v8a"], action="append", required=True)
    native = commands.add_parser("check-jni-inputs")
    native.add_argument("--abi", choices=["x86_64", "arm64-v8a"], action="append", required=True)
    signing = commands.add_parser("check-apk-signature")
    signing.add_argument("--apk", type=Path, required=True)
    signing.add_argument("--sdk", type=Path, required=True)
    signing.add_argument("--java-home", type=Path, required=True)
    signing.add_argument("--expected-certificate-sha256")
    args = parser.parse_args()
    if args.action == "copy-windows-notice":
        proof = copy_windows_notice(args.directory)
    elif args.action == "verify-windows-archive":
        proof = verify_notice_archive(args.archive, WINDOWS_NOTICE)
    elif args.action == "verify-apk-notice":
        proof = verify_notice_archive(args.apk, APK_NOTICE)
    elif args.action == "verify-apk-media":
        proof = verify_apk_media(args.apk, list(dict.fromkeys(args.abi)))
    elif args.action == "verify-apk-ctc":
        proof = verify_apk_ctc(args.apk, args.abi)
    elif args.action == "check-jni-inputs":
        proof = {"native_inputs": local_speech_inputs(list(dict.fromkeys(args.abi)))}
    else:
        proof, _ = public_signature(args.apk, args.sdk, args.java_home, args.expected_certificate_sha256)
    print(json.dumps(proof, indent=2))


if __name__ == "__main__":
    main()
