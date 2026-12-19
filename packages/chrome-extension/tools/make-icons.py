#!/usr/bin/env python3
"""Regenerates the toolbar icons in packages/chrome-extension/icons/ from the HQ app icon.

Three states, four sizes each (16, 32, 48, 128):
  connected     the HQ mark in full colour
  paused        the mark drained of colour, with an amber pause badge
  disconnected  the mark drained further, with a red slashed badge

The source is the app icon the web app ships, so the palette is the app's palette by construction.
Usage: make-icons.py [source.png]     (needs Pillow; run from anywhere)
With --preview <path> it also writes a contact sheet for review (not committed).
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageOps

ROOT = Path(__file__).resolve().parents[3]
DEFAULT_SOURCE = ROOT / "apps/hq-web/public/icons/hq-icon-512.png"
OUT = Path(__file__).resolve().parents[1] / "icons"
SIZES = (16, 32, 48, 128)
WORK = 512
TILE_BG = (10, 10, 15)
AMBER = (245, 165, 36)
RED = (240, 84, 84)


def rounded_mask(size, radius):
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, size - 1, size - 1), radius=radius, fill=255)
    return mask


def drained(img, keep):
    """Grey the mark and pull it toward the tile colour; `keep` is how much of it stays."""
    grey = ImageOps.grayscale(img).convert("RGB")
    return Image.blend(Image.new("RGB", img.size, TILE_BG), grey, keep)


def badge(canvas, colour, kind):
    """A round badge in the lower right corner, drawn on the 512 working canvas."""
    d = ImageDraw.Draw(canvas)
    r = 112
    cx, cy = WORK - r - 6, WORK - r - 6
    d.ellipse((cx - r - 22, cy - r - 22, cx + r + 22, cy + r + 22), fill=TILE_BG)  # gap ring
    d.ellipse((cx - r, cy - r, cx + r, cy + r), fill=colour)
    ink = TILE_BG if kind == "pause" else (255, 255, 255)
    if kind == "pause":
        w, h, gap = 34, 110, 26
        for dx in (-(gap // 2 + w), gap // 2):
            d.rounded_rectangle((cx + dx, cy - h // 2, cx + dx + w, cy + h // 2), radius=8, fill=ink)
    else:
        d.line((cx - 60, cy + 60, cx + 60, cy - 60), fill=ink, width=34)
        d.ellipse((cx - 52, cy - 52, cx + 52, cy + 52), outline=ink, width=26)


def compose(source, state):
    base = source.convert("RGB").resize((WORK, WORK), Image.LANCZOS)
    if state == "paused":
        base = drained(base, 0.7)
        badge(base, AMBER, "pause")
    elif state == "disconnected":
        base = drained(base, 0.5)
        badge(base, RED, "slash")
    tile = Image.new("RGBA", (WORK, WORK), (0, 0, 0, 0))
    tile.paste(base, (0, 0), rounded_mask(WORK, 112))
    return tile


def main():
    argv = sys.argv[1:]
    preview_path = None
    if "--preview" in argv:
        i = argv.index("--preview")
        preview_path = Path(argv[i + 1])
        del argv[i : i + 2]
    source = Image.open(argv[0] if argv else DEFAULT_SOURCE)
    OUT.mkdir(exist_ok=True)
    states = {}
    for state in ("connected", "paused", "disconnected"):
        big = compose(source, state)
        states[state] = big
        for size in SIZES:
            big.resize((size, size), Image.LANCZOS).save(OUT / f"{state}-{size}.png", optimize=True)
    if preview_path:
        preview(states, preview_path)


def preview(states, path):
    """A contact sheet: each state at 128, 48, 32 and 16 px on a light and a dark toolbar, plus a
    16 and 32 px close-up with the pixels enlarged so the small sizes can be judged."""
    cols = [("connected", "Connected"), ("paused", "Paused"), ("disconnected", "Not connected")]
    sheet = Image.new("RGB", (1200, 620), (246, 246, 248))
    d = ImageDraw.Draw(sheet)
    for ci, (state, label) in enumerate(cols):
        x0 = 24 + ci * 392
        d.text((x0, 20), label, fill=(30, 30, 35))
        big = states[state]
        for bi, bg in enumerate(((255, 255, 255), (32, 33, 36))):
            y0 = 44 + bi * 288
            d.rectangle((x0, y0, x0 + 368, y0 + 272), fill=bg)
            x = x0 + 16
            for size in (128, 48, 32, 16):
                im = big.resize((size, size), Image.LANCZOS)
                sheet.paste(im, (x, y0 + 16), im)
                x += size + 20
            x = x0 + 16
            for size, zoom in ((32, 4), (16, 8)):
                im = big.resize((size, size), Image.LANCZOS).resize((size * zoom, size * zoom), Image.NEAREST)
                sheet.paste(im, (x, y0 + 144), im)
                x += size * zoom + 24
    sheet.save(path)


if __name__ == "__main__":
    main()
