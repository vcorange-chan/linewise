"""Bounded PE fixtures plus directory checks; no DLL is ever loaded."""

import struct
import tempfile
import unittest
from pathlib import Path

from windows_pe_imports import InvalidPE, inspect_pe, inspect_release


def pe_image(imports=(), delay=(), *, pe32=False, delay_va=False):
    """Small PE fixture with distinct RVAs/file offsets per SDK structure layout.

    This is a format fixture, not runnable code or a substitute for scanning the
    actual compiler-produced candidate and comparing against dumpbin.
    """
    image = bytearray(0x1200)
    image[:2] = b"MZ"
    struct.pack_into("<I", image, 60, 0x80)
    image[0x80:0x84] = b"PE\0\0"
    optional = 0x98
    optional_size = 0xE0 if pe32 else 0xF0
    struct.pack_into("<HH", image, 0x84, 0x14C if pe32 else 0x8664, 1)
    struct.pack_into("<H", image, 0x94, optional_size)
    struct.pack_into("<H", image, optional, 0x10B if pe32 else 0x20B)
    image_base = 0x400000 if pe32 else 0x180000000
    struct.pack_into("<I" if pe32 else "<Q", image, optional + (28 if pe32 else 24), image_base)
    struct.pack_into("<I", image, optional + 56, 0x2000)
    struct.pack_into("<I", image, optional + 60, 0x200)
    struct.pack_into("<I", image, optional + (92 if pe32 else 108), 16)
    directories = optional + (96 if pe32 else 112)
    section = optional + optional_size
    image[section:section + 8] = b".rdata\0\0"
    struct.pack_into("<IIII", image, section + 8, 0x1000, 0x1000, 0x1000, 0x200)

    def names(values, cursor):
        addresses = []
        for value in values:
            raw = value.encode("ascii") + b"\0"
            image[cursor:cursor + len(raw)] = raw
            addresses.append(cursor - 0x200 + 0x1000)
            cursor += len(raw)
        return addresses

    if imports:
        struct.pack_into("<II", image, directories + 8, 0x1000, (len(imports) + 1) * 20)
        for index, rva in enumerate(names(imports, 0x600)):
            struct.pack_into("<IIIII", image, 0x200 + index * 20, 0, 0, 0, rva, 0x1F00)
    if delay:
        struct.pack_into("<II", image, directories + 13 * 8, 0x1200, (len(delay) + 1) * 32)
        for index, rva in enumerate(names(delay, 0xA00)):
            address = rva + image_base if delay_va else rva
            struct.pack_into("<IIIIIIII", image, 0x400 + index * 32,
                             0 if delay_va else 1, address, 0, 0x1F00, 0, 0, 0, 0)
    return bytes(image)


class PeImportTests(unittest.TestCase):
    def test_empty_valid_image_and_release_runtime_imports(self):
        self.assertEqual(inspect_pe(pe_image())["normal_imports"], [])
        names = ["KERNEL32.dll", "MSVCP140.dll", "VCRUNTIME140.dll",
                 "api-ms-win-crt-runtime-l1-1-0.dll"]
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "app.exe").write_bytes(pe_image(names))
            report = inspect_release(tmp)
            self.assertEqual(report["images"][0]["normal_imports"], names)
            self.assertEqual(report["debug_crt_dependencies"], [])

    def test_debug_crt_normal_and_delay_imports_both_reported(self):
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "zlib.dll").write_bytes(pe_image(
                ["VCRUNTIME140D.dll"], ["ucrtbased.dll"]))
            findings = inspect_release(tmp)["debug_crt_dependencies"]
            self.assertEqual({(x["kind"], x["dependency"]) for x in findings}, {
                ("normal_imports", "VCRUNTIME140D.dll"),
                ("delay_imports", "ucrtbased.dll"),
            })

    def test_old_pe32_delay_virtual_address_uses_image_base(self):
        result = inspect_pe(pe_image(delay=["MSVCP140D.dll"], pe32=True, delay_va=True))
        self.assertEqual(result["delay_imports"], ["MSVCP140D.dll"])

    def test_unreferenced_debug_string_is_not_an_import(self):
        data = bytearray(pe_image(["USER32.dll"]))
        literal = b"VCRUNTIME140D.dll\0"
        data[0xE00:0xE00 + len(literal)] = literal
        self.assertEqual(inspect_pe(data)["normal_imports"], ["USER32.dll"])

    def test_declared_import_rva_outside_sections_is_rejected(self):
        data = bytearray(pe_image(["KERNEL32.dll"]))
        struct.pack_into("<I", data, 0x200 + 12, 0xFFFF0000)
        with self.assertRaisesRegex(InvalidPE, "unmapped"):
            inspect_pe(data)

    def test_directory_terminator_cannot_be_read_past_declared_size(self):
        data = bytearray(pe_image(["KERNEL32.dll"]))
        struct.pack_into("<I", data, 0x98 + 112 + 8 + 4, 20)
        with self.assertRaisesRegex(InvalidPE, "terminator"):
            inspect_pe(data)

    def test_unbacked_section_name_and_truncated_header_fail_closed(self):
        data = bytearray(pe_image(["KERNEL32.dll"]))
        struct.pack_into("<I", data, 0x188 + 16, 0x400)
        with self.assertRaisesRegex(InvalidPE, "not backed"):
            inspect_pe(data)
        for broken in (b"MZ" + bytes(66), pe_image()[:180], b"not PE"):
            with self.subTest(length=len(broken)), self.assertRaises(InvalidPE):
                inspect_pe(broken)

    def test_wrong_machine_and_extra_unlisted_images_are_checked(self):
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "app.exe").write_bytes(pe_image())
            Path(tmp, "unlisted.dll").write_bytes(pe_image(pe32=True))
            with self.assertRaisesRegex(InvalidPE, "unlisted.dll: expected x64"):
                inspect_release(tmp)

    def test_packaged_debug_runtime_itself_is_rejected_without_imports(self):
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "VCRUNTIME140_1D.dll").write_bytes(pe_image())
            finding = inspect_release(tmp)["debug_crt_dependencies"]
            self.assertEqual(finding[0]["kind"], "packaged_debug_runtime")


if __name__ == "__main__":
    unittest.main(verbosity=2)
