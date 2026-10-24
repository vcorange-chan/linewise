"""Sync committed brand exports to client resources (development only).

Run: python scripts/sync-brand-icons.py [--check]
Requires Pillow, just like brand/export-icons.py; clients never invoke this.
"""
import argparse
from io import BytesIO
from pathlib import Path
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
BRAND = ROOT / "brand"
APP = ROOT / "apps/linewise_app"
RES = APP / "android/app/src/main/res"


def outputs():
    yield APP / "windows/runner/resources/app_icon.ico", (BRAND / "windows/app_icon.ico").read_bytes()
    yield APP / "assets/brand/logo-mark.png", (BRAND / "png/logo-mark-reverse-512.png").read_bytes()
    with Image.open(BRAND / "png/app-icon-1024.png") as source:
        for density, size in (("mdpi", 48), ("hdpi", 72), ("xhdpi", 96), ("xxhdpi", 144), ("xxxhdpi", 192)):
            buffer = BytesIO()
            source.resize((size, size), Image.Resampling.LANCZOS).save(buffer, format="PNG", optimize=True)
            yield RES / f"mipmap-{density}/ic_launcher.png", buffer.getvalue()
    for layer in ("foreground", "background", "monochrome"):
        yield RES / f"drawable-xxxhdpi/linewise_{layer}.png", (BRAND / f"png/android-{layer}-432.png").read_bytes()
    for version in (26, 33):
        mono = '    <monochrome android:drawable="@drawable/linewise_monochrome" />\n' if version == 33 else ""
        xml = ('<?xml version="1.0" encoding="utf-8"?>\n'
               '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
               '    <background android:drawable="@drawable/linewise_background" />\n'
               '    <foreground android:drawable="@drawable/linewise_foreground" />\n'
               + mono + '</adaptive-icon>\n')
        yield RES / f"mipmap-anydpi-v{version}/ic_launcher.xml", xml.encode("utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="check resources without writing")
    args = parser.parse_args()
    mismatches = []
    count = 0
    for path, data in outputs():
        count += 1
        if args.check:
            if not path.is_file() or path.read_bytes() != data:
                mismatches.append(str(path.relative_to(ROOT)))
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
    if mismatches:
        raise SystemExit("Brand resources need syncing: " + ", ".join(mismatches))
    print(f"Brand resources {'checked' if args.check else 'updated'}: {count}")


if __name__ == "__main__":
    main()
