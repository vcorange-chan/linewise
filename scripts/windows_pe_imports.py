"""Read Windows PE imports without loading a DLL or consulting host DLL paths.

The directory layouts follow the installed Windows SDK winnt.h definitions of
IMAGE_OPTIONAL_HEADER[64], IMAGE_IMPORT_DESCRIPTOR and IMAGE_DELAYLOAD_DESCRIPTOR.
This checks normal/delay imports, not computed LoadLibrary calls or a clean OS.
"""

import hashlib
import re
import struct
from pathlib import Path


DEBUG_CRT = re.compile(
    r"^(?:ucrtbased|(?:vcruntime|msvcp|msvcr|concrt|vcomp)\d+(?:_\d+)?d"
    r"|msvcp\d+d_[a-z0-9_]+)\.dll$",
    re.IGNORECASE,
)


class InvalidPE(ValueError):
    pass


def inspect_pe(data):
    """Return normal/delay DLL names from file-backed PE32/PE32+ directories."""
    def unpack(fmt, offset):
        size = struct.calcsize(fmt)
        if offset < 0 or offset + size > len(data):
            raise InvalidPE("truncated PE structure")
        return struct.unpack_from(fmt, data, offset)

    if len(data) < 64 or data[:2] != b"MZ":
        raise InvalidPE("missing DOS header")
    pe = unpack("<I", 60)[0]
    if pe < 64 or data[pe:pe + 4] != b"PE\0\0":
        raise InvalidPE("missing PE signature")
    machine, sections = unpack("<HH", pe + 4)
    optional_size = unpack("<H", pe + 20)[0]
    optional = pe + 24
    if optional + optional_size > len(data):
        raise InvalidPE("truncated optional header")
    magic = unpack("<H", optional)[0]
    if magic == 0x20B:
        directories_offset, count_offset = 112, 108
        image_base = unpack("<Q", optional + 24)[0]
    elif magic == 0x10B:
        directories_offset, count_offset = 96, 92
        image_base = unpack("<I", optional + 28)[0]
    else:
        raise InvalidPE("unsupported optional-header magic")
    if optional_size < directories_offset:
        raise InvalidPE("optional header lacks data directories")
    headers_size = unpack("<I", optional + 60)[0]
    if not 0 < headers_size <= len(data):
        raise InvalidPE("invalid file-backed header size")
    count = unpack("<I", optional + count_offset)[0]
    if count > (optional_size - directories_offset) // 8:
        raise InvalidPE("declared data directories exceed optional header")
    section_table = optional + optional_size
    mappings = []
    for index in range(sections):
        header = section_table + index * 40
        unpack("<40s", header)
        virtual_size, virtual_address, raw_size, raw_offset = unpack("<IIII", header + 8)
        if raw_size and raw_offset + raw_size > len(data):
            raise InvalidPE("section raw bytes extend beyond file")
        mappings.append((virtual_address, virtual_size, raw_size, raw_offset))

    def file_offset(rva, size):
        if rva < 0 or size < 0:
            raise InvalidPE("negative import address")
        if rva < headers_size and rva + size <= headers_size:
            return rva
        for address, virtual_size, raw_size, raw_offset in mappings:
            delta = rva - address
            if 0 <= delta < max(virtual_size, raw_size):
                if delta + size > raw_size:
                    raise InvalidPE("import address is not backed by section bytes")
                return raw_offset + delta
        raise InvalidPE("unmapped import address")

    def dll_name(rva):
        offset = file_offset(rva, 1)
        end = data.find(b"\0", offset)
        if end < 0:
            raise InvalidPE("unterminated import DLL name")
        file_offset(rva, end - offset + 1)
        try:
            name = data[offset:end].decode("ascii")
        except UnicodeDecodeError as error:
            raise InvalidPE("non-ASCII import DLL name") from error
        if not name or any(ord(c) < 32 or ord(c) > 126 for c in name):
            raise InvalidPE("invalid import DLL name")
        return name

    def directory(index, descriptor_size, delayed):
        if count <= index:
            return []
        rva, size = unpack("<II", optional + directories_offset + index * 8)
        if not rva and not size:
            return []
        if not rva or size < descriptor_size:
            raise InvalidPE("incomplete import directory")
        base = file_offset(rva, size)
        names = []
        for cursor in range(0, size - descriptor_size + 1, descriptor_size):
            fields = unpack("<" + "I" * (descriptor_size // 4), base + cursor)
            if not any(fields):
                return names
            if delayed:
                attributes, name_address = fields[:2]
                if attributes & ~1:
                    raise InvalidPE("unknown delay-import attributes")
                name_rva = name_address if attributes & 1 else name_address - image_base
            else:
                name_rva = fields[3]
            names.append(dll_name(name_rva))
        raise InvalidPE("import directory lacks bounded terminator")

    return {
        "machine": machine,
        "optional_header_magic": magic,
        "normal_imports": directory(1, 20, False),
        "delay_imports": directory(13, 32, True),
    }


def inspect_release(release_dir):
    """Inspect every shipped EXE/DLL, including files absent from the manifest."""
    root = Path(release_dir).resolve()
    images, debug = [], []
    for path in sorted(root.rglob("*")):
        if not path.is_file() or path.suffix.lower() not in (".exe", ".dll"):
            continue
        relative = path.relative_to(root).as_posix()
        if not path.resolve().is_relative_to(root):
            raise InvalidPE(f"{relative}: image resolves outside release directory")
        data = path.read_bytes()
        try:
            result = inspect_pe(data)
        except InvalidPE as error:
            raise InvalidPE(f"{relative}: {error}") from error
        if result["machine"] != 0x8664:
            raise InvalidPE(f"{relative}: expected x64 PE machine, got {result['machine']:#x}")
        images.append({"path": relative, "sha256": hashlib.sha256(data).hexdigest(), **result})
        if DEBUG_CRT.fullmatch(path.name):
            debug.append({"image": relative, "kind": "packaged_debug_runtime", "dependency": path.name})
        for kind in ("normal_imports", "delay_imports"):
            for name in result[kind]:
                basename = name.replace("\\", "/").rsplit("/", 1)[-1]
                if DEBUG_CRT.fullmatch(basename):
                    debug.append({"image": relative, "kind": kind, "dependency": name})
    return {"images": images, "debug_crt_dependencies": debug}
