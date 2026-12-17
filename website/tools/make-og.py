#!/usr/bin/env python3
"""Make the two 1200x630 social preview images (og.png, og-docs.png).

Needs Pillow (`pip install --user pillow`); build.py does not, it copies the
committed PNGs. Run from anywhere:  python website/tools/make-og.py

The logo is scaled by a whole number with nearest-neighbour only, as
assets/logo/README.md requires. Colours come from the app's theme.toml.
"""

import tomllib
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

WEB = Path(__file__).resolve().parents[1]
REPO = WEB.parent
OUT = WEB / "src/landing/assets/img"
P = tomllib.loads((REPO / "crates/app/assets/theme.toml").read_text(encoding="utf-8"))["palette"]
FONTS = REPO / "crates/app/assets/fonts"


def hexc(h):
    return tuple(int(h[i : i + 2], 16) for i in (1, 3, 5))


def make(name, title, line, tag):
    w, h = 1200, 630
    im = Image.new("RGB", (w, h), hexc(P["crust"]))
    d = ImageDraw.Draw(im)
    dot = hexc(P["surface0"])
    for y in range(15, h, 30):
        for x in range(15, w, 30):
            d.point((x, y), fill=dot)
    d.rectangle((0, 0, w - 1, h - 1), outline=hexc(P["surface0"]))
    logo = Image.open(REPO / "assets/logo/logo.png").convert("RGBA")
    scale = 11
    big = logo.resize((32 * scale, 32 * scale), Image.NEAREST)
    im.paste(big, (70, (h - 32 * scale) // 2), big)
    semi = ImageFont.truetype(str(FONTS / "Inter-SemiBold.ttf"), 76)
    reg = ImageFont.truetype(str(FONTS / "Inter-Regular.ttf"), 34)
    mono = ImageFont.truetype(str(FONTS / "JetBrainsMono-Regular.ttf"), 26)
    x = 70 + 32 * scale + 50
    d.text((x, 205), tag, font=mono, fill=hexc(P["mauve"]))
    d.text((x, 250), title, font=semi, fill=hexc(P["text"]))
    y = 352
    for part in line:
        d.text((x, y), part, font=reg, fill=hexc(P["subtext1"]))
        y += 46
    im.save(OUT / name, optimize=True)
    print("wrote", OUT / name)


make("og.png", "Void Editor", ["A fast, native video editor", "for Linux and Windows."], "// free and open source")
make("og-docs.png", "Void Editor docs", ["Install it, cut your first video,", "add captions and export."], "// plain-language help")
