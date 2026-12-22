#!/usr/bin/env python3
"""Make every platform icon from the handuFORGE icon package (ADR-0057).

The source is the package the owner supplied, kept unchanged in
branding/handuforge/. The largest image in it is 512 x 512, so:

- sizes up to 512 are scaled down from it (Lanczos), except that the
  package's own 16, 32, 48 (favicon.ico), 180 and 192 images are used as
  they are at those sizes, because they were drawn for them;
- the two 1024 x 1024 slots (macOS and iOS) are scaled UP from 512. They
  are only used by the App Store and Finder's largest views, neither of
  which is a supported target yet; replace them when a 1024 master exists.

Run from the repository root:  python3 scripts/brand/make_icons.py
It needs Pillow (a development tool only; nothing here ships).
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "branding" / "handuforge"
APP = ROOT / "apps" / "desktop"
APP_ID = "com.handu.handuforge"
# The navigation colour of the dark theme: the background of iOS icons
# (which must be opaque) and of the Android adaptive icon.
BACKGROUND = (0x0B, 0x12, 0x20, 0xFF)


def load(name: str) -> Image.Image:
    return Image.open(SRC / name).convert("RGBA")


MASTER = load("android-chrome-512x512.png")
EXACT = {
    16: load("favicon-16x16.png"),
    32: load("favicon-32x32.png"),
    180: load("apple-touch-icon.png"),
    192: load("android-chrome-192x192.png"),
}
with Image.open(SRC / "favicon.ico") as ico:
    ico.size = (48, 48)
    EXACT[48] = ico.convert("RGBA")


def icon(size: int) -> Image.Image:
    if size in EXACT:
        return EXACT[size].copy()
    if size == 512:
        return MASTER.copy()
    return MASTER.resize((size, size), Image.Resampling.LANCZOS)


def save(img: Image.Image, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    img.save(path, optimize=True)
    print(f"{path.relative_to(ROOT)}  {img.size[0]}x{img.size[1]}")


def opaque(img: Image.Image) -> Image.Image:
    bg = Image.new("RGBA", img.size, BACKGROUND)
    bg.alpha_composite(img)
    return bg.convert("RGB")


def main() -> int:
    # In-app brand mark (title bar, splash, about) and the Linux window icon.
    for size in (64, 128, 512):
        save(icon(size), APP / "assets" / "brand" / f"handuforge-{size}.png")

    # Linux: hicolor theme icons named after the application id, which is
    # also the desktop entry's name and the window's Wayland app_id.
    hicolor = ROOT / "scripts" / "package" / "assets" / "icons"
    for size in (16, 32, 48, 64, 128, 256, 512):
        save(icon(size), hicolor / f"{size}x{size}" / f"{APP_ID}.png")

    # Windows: one .ico with every size Explorer and the taskbar ask for.
    ico_sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    ico_path = APP / "windows" / "runner" / "resources" / "app_icon.ico"
    icon(256).save(ico_path, format="ICO", sizes=[(s, s) for s in ico_sizes], append_images=[icon(s) for s in ico_sizes])
    print(f"{ico_path.relative_to(ROOT)}  {ico_sizes}")

    # macOS app icon set (alpha allowed).
    mac = APP / "macos" / "Runner" / "Assets.xcassets" / "AppIcon.appiconset"
    for size in (16, 32, 64, 128, 256, 512):
        save(icon(size), mac / f"app_icon_{size}.png")
    save(MASTER.resize((1024, 1024), Image.Resampling.LANCZOS), mac / "app_icon_1024.png")

    # iOS app icon set: opaque, as Apple requires.
    ios = APP / "ios" / "Runner" / "Assets.xcassets" / "AppIcon.appiconset"
    contents = json.loads((ios / "Contents.json").read_text())
    for entry in contents["images"]:
        points = float(entry["size"].split("x")[0])
        scale = int(entry["scale"].rstrip("x"))
        px = round(points * scale)
        img = MASTER.resize((1024, 1024), Image.Resampling.LANCZOS) if px == 1024 else icon(px)
        save(opaque(img), ios / entry["filename"])

    # Android: legacy launcher icons and an adaptive icon (API 26+), whose
    # foreground keeps the shield inside the 66 dp safe zone of 108 dp.
    res = APP / "android" / "app" / "src" / "main" / "res"
    densities = {"mdpi": 1.0, "hdpi": 1.5, "xhdpi": 2.0, "xxhdpi": 3.0, "xxxhdpi": 4.0}
    for name, factor in densities.items():
        save(icon(round(48 * factor)), res / f"mipmap-{name}" / "ic_launcher.png")
        canvas = round(108 * factor)
        art = round(66 * factor)
        fg = Image.new("RGBA", (canvas, canvas), (0, 0, 0, 0))
        fg.alpha_composite(icon(art), ((canvas - art) // 2, (canvas - art) // 2))
        save(fg, res / f"mipmap-{name}" / "ic_launcher_foreground.png")
    adaptive = res / "mipmap-anydpi-v26" / "ic_launcher.xml"
    adaptive.parent.mkdir(parents=True, exist_ok=True)
    adaptive.write_text(
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
        '    <background android:drawable="@color/ic_launcher_background" />\n'
        '    <foreground android:drawable="@mipmap/ic_launcher_foreground" />\n'
        "</adaptive-icon>\n"
    )
    colors = res / "values" / "ic_launcher_background.xml"
    colors.write_text(
        '<?xml version="1.0" encoding="utf-8"?>\n'
        "<resources>\n"
        '    <color name="ic_launcher_background">#%02X%02X%02X</color>\n' % BACKGROUND[:3] + "</resources>\n"
    )
    print(f"{adaptive.relative_to(ROOT)}\n{colors.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
