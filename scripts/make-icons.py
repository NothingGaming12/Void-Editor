#!/usr/bin/env python3
"""Generate the crisp app-icon PNGs from the pixel-art logo.

    python3 scripts/make-icons.py          # write assets/logo/png/void-editor-<N>.png
    python3 scripts/make-icons.py --check  # verify the committed files, write nothing

Needs only Python 3 and Pillow (Arch/Artix: `pacman -S python-pillow`; elsewhere
`pip install --user pillow`). Nothing is downloaded.

Rules (see assets/logo/README.md):
- Nearest-neighbour only, never a fractional or smoothing resample: every
  output pixel is a copy of one source pixel, so each file holds only the
  logo's own colours plus transparency (checked below, and by the Rust test
  `logo::tests::generated_icons_hold_only_the_logo_colours`).
- 32 px is the source. 64, 128, 256 and 512 are whole multiples (2x, 4x,
  8x, 16x). 48 centres the 32 px image on a transparent 48 px canvas (1x).
- 16 and 24 cannot hold the 30 x 19 px artwork at 1x, so they take every
  second pixel of the cropped artwork (15 x 10, sampling phase x odd, y even,
  the phase that keeps the ring and the hole readable) centred on the canvas.
  That is a nearest-neighbour 1/2 sample, still only original colours, but it
  drops detail: these two sizes deserve hand-drawn versions (flagged in the
  README).
- The Windows icon (void-editor-windows.ico) is hand-made and deliberately
  smoothed. This script never reads, writes or converts it.
"""

import sys
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
LOGO = ROOT / "assets" / "logo" / "logo.png"
OUT = ROOT / "assets" / "logo" / "png"
SIZES = (16, 24, 32, 48, 64, 128, 256, 512)
TRANSPARENT = (0, 0, 0, 0)


def load():
    im = Image.open(LOGO).convert("RGBA")
    if im.size != (32, 32):
        sys.exit(f"{LOGO} must be 32 x 32 px (it is {im.size[0]} x {im.size[1]})")
    # Normalise fully transparent pixels so the palette check is exact.
    px = [p if p[3] else TRANSPARENT for p in im.getdata()]
    im.putdata(px)
    return im


def palette(im):
    return set(im.getdata())


def scale(im, k):
    return im.resize((im.width * k, im.height * k), Image.NEAREST)


def centred(im, size):
    canvas = Image.new("RGBA", (size, size), TRANSPARENT)
    canvas.paste(im, ((size - im.width) // 2, (size - im.height) // 2))
    return canvas


def half(im):
    """Every second pixel (x odd, y even) of the cropped artwork."""
    art = im.crop(im.getbbox())
    w, h = art.width // 2, (art.height + 1) // 2
    out = Image.new("RGBA", (w, h), TRANSPARENT)
    for y in range(h):
        for x in range(w):
            out.putpixel((x, y), art.getpixel((min(2 * x + 1, art.width - 1), min(2 * y, art.height - 1))))
    return out


def render(im, size):
    if size % 32 == 0:
        return scale(im, size // 32)
    if size > 32:
        return centred(im, size)
    return centred(half(im), size)


def main():
    check = "--check" in sys.argv[1:]
    im = load()
    colours = palette(im)
    bad = False
    for size in SIZES:
        out = render(im, size)
        path = OUT / f"void-editor-{size}.png"
        extra = palette(out) - colours
        assert out.size == (size, size) and not extra, (size, extra)
        if check:
            if not path.exists():
                print(f"missing: {path.relative_to(ROOT)}")
                bad = True
                continue
            have = Image.open(path).convert("RGBA")
            have.putdata([p if p[3] else TRANSPARENT for p in have.getdata()])
            if have.size != out.size or list(have.getdata()) != list(out.getdata()):
                print(f"out of date: {path.relative_to(ROOT)} (run scripts/make-icons.py)")
                bad = True
        else:
            OUT.mkdir(parents=True, exist_ok=True)
            out.save(path, optimize=True)
            print(f"wrote {path.relative_to(ROOT)} ({len(palette(out))} colours incl. transparent)")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
