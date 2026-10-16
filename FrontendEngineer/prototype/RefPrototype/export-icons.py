"""Export the PNG and ICO icon files from the SVG masters in brand/svg.

Edit the SVG masters, never the exported files. Requires Pillow and a
Chromium-based browser (Edge or Chrome) for SVG rendering.

    python -I brand/export-icons.py

Set BRAND_BROWSER to the browser executable when it is not found.
"""
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
from io import BytesIO
from pathlib import Path

from PIL import Image

BRAND = Path(__file__).resolve().parent
SVG = BRAND / "svg"
RENDER = 1024

# Opaque files must not carry an alpha channel (the App Store rejects it).
OPAQUE = {"app-icon.svg", "app-icon-dark.svg", "app-icon-tinted.svg", "android-background.svg"}

JOBS = {
    "app-icon.svg": [("png/app-icon-1024.png", 1024), ("png/play-store-512.png", 512),
                     ("png/pwa-maskable-512.png", 512), ("png/pwa-maskable-192.png", 192),
                     ("png/apple-touch-icon-180.png", 180)],
    "app-icon-rounded.svg": [("png/app-icon-rounded-1024.png", 1024), ("png/pwa-512.png", 512),
                             ("png/pwa-192.png", 192)],
    "app-icon-dark.svg": [("png/app-icon-dark-1024.png", 1024)],
    "app-icon-tinted.svg": [("png/app-icon-tinted-1024.png", 1024)],
    "app-icon-macos.svg": [(f"png/macos/app_icon_{size}.png", size) for size in (16, 32, 64, 128, 256, 512, 1024)],
    "android-foreground.svg": [("png/android-foreground-432.png", 432)],
    "android-background.svg": [("png/android-background-432.png", 432)],
    "android-monochrome.svg": [("png/android-monochrome-432.png", 432)],
    "favicon.svg": [("png/favicon-16.png", 16), ("png/favicon-32.png", 32), ("png/favicon-48.png", 48)],
    "logo-mark.svg": [("png/logo-mark-512.png", 512)],
    "logo-mark-reverse.svg": [("png/logo-mark-reverse-512.png", 512)],
    "logo-mark-mono.svg": [("png/logo-mark-mono-512.png", 512)],
}

# Small Windows sizes use the enlarged favicon mark; large sizes the rounded icon.
ICO = [("favicon.svg", 16), ("favicon.svg", 24), ("favicon.svg", 32),
       ("app-icon-rounded.svg", 48), ("app-icon-rounded.svg", 64),
       ("app-icon-rounded.svg", 128), ("app-icon-rounded.svg", 256)]


def find_browser() -> str:
    candidates = [
        os.environ.get("BRAND_BROWSER", ""),
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        shutil.which("google-chrome") or "",
        shutil.which("chromium") or "",
        shutil.which("microsoft-edge") or "",
    ]
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            return candidate
    sys.exit("No Edge or Chrome found; set BRAND_BROWSER to its executable path.")


def render(name: str, work: Path, browser: str) -> Image.Image:
    """Render svg/<name> at RENDER x RENDER on a transparent background."""
    text = (SVG / name).read_text(encoding="utf-8")
    end = text.index(">")
    head = re.sub(r'\s(width|height)="[^"]*"', "", text[:end])
    source = work / name
    source.write_text(f'{head} width="{RENDER}" height="{RENDER}"{text[end:]}', encoding="utf-8")
    output = work / f"{name}.png"
    # A separate profile per render: a shared one hands the request to a still
    # running instance. On Windows the launcher can exit before the file lands.
    subprocess.run(
        [browser, "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run",
         f"--user-data-dir={work / ('profile-' + name)}", "--default-background-color=00000000",
         f"--window-size={RENDER},{RENDER}", f"--screenshot={output}", source.as_uri()],
        check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=90,
    )
    for _ in range(150):
        if output.is_file() and output.stat().st_size > 0:
            size = output.stat().st_size
            time.sleep(0.3)
            if output.stat().st_size == size:
                break
        time.sleep(0.1)
    else:
        sys.exit(f"{name}: the browser did not write a screenshot")
    image = Image.open(output).convert("RGBA")
    if image.size != (RENDER, RENDER):
        sys.exit(f"{name}: browser rendered {image.size}, expected {RENDER}x{RENDER}")
    corner_alpha = image.getpixel((0, 0))[3]
    if name in OPAQUE and image.getextrema()[3][0] != 255:
        sys.exit(f"{name}: expected a fully opaque render")
    if name not in OPAQUE and corner_alpha != 0:
        sys.exit(f"{name}: expected a transparent corner; the browser ignored the transparent background")
    return image


def sized(image: Image.Image, size: int, opaque: bool) -> Image.Image:
    result = image.resize((size, size), Image.LANCZOS)
    return result.convert("RGB") if opaque else result


def write_ico(images: list[Image.Image], path: Path) -> None:
    blobs = []
    for image in images:
        buffer = BytesIO()
        image.save(buffer, format="PNG", optimize=True)
        blobs.append(buffer.getvalue())
    offset = 6 + 16 * len(blobs)
    directory = b""
    for image, blob in zip(images, blobs):
        width, height = image.size
        directory += struct.pack("<BBBBHHII", width % 256, height % 256, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(struct.pack("<HHH", 0, 1, len(blobs)) + directory + b"".join(blobs))


def main() -> None:
    browser = find_browser()
    work = Path(tempfile.mkdtemp(prefix="brand-export-"))
    try:
        rendered = {name: render(name, work, browser) for name in sorted(set(JOBS) | {n for n, _ in ICO})}
        for name, outputs in JOBS.items():
            for relative, size in outputs:
                target = BRAND / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                sized(rendered[name], size, name in OPAQUE).save(target, optimize=True)
                print(f"{relative}  {size}x{size}")
        write_ico([sized(rendered[name], size, False) for name, size in ICO], BRAND / "windows" / "app_icon.ico")
        print("windows/app_icon.ico  " + ", ".join(str(size) for _, size in ICO))
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
