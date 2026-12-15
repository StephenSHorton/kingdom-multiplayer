#!/usr/bin/env python3
"""The Ragged Riders sprites: 1 to 6 seated vagrants behind a monarch (COINFALL-PASS-2 section 4.1).

Original art, drawn here as small text tiles at the game's world pixel size (32 pixels per unit)
and coloured from palette.toml's rag ramps. Writes the text sheet the loader builds in:

    python tools/art/ragged_riders.py            # crates/kmp-loader/data/ragged_riders.txt
    python tools/art/ragged_riders.py --check    # fail if that file is not what this script draws
    python tools/art/ragged_riders.py --review F.png [shot.bmp:x,y:label ...]   # review sheet

The sheet: one `colour` line per letter, `pivot x y` (the seat, from the picture's bottom left),
then six pictures of the same size, one per head count. Everyone faces right, as steeds do.
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(ROOT, "crates", "kmp-loader", "data", "ragged_riders.txt")
sys.path.insert(0, HERE)
from gen_art import load_palette  # noqa: E402

# Tile letters: 1-4 the rags (dark to light), 5-7 the headgear or hair, s/S skin, b the legs.
HOOD = """
..666....
.56776...
.567SS...
.556sS...
..5233...
.123343..
.1233sS..
.1223333.
.11222bb.
..111..bb
"""
BEARD = """
..566....
.56666...
.56SSS...
.55SsS...
..5665...
.1265233.
.123323S.
.1223322.
.11222bb.
..111..bb
"""
SCARF = """
...67....
..6677...
.567SS...
.66sSS...
.6.3443..
.6234443.
..1334SS.
.1233443.
.12233bb.
..112..bb
"""
KID = """
.........
..566....
.5666S...
.56SSS...
..5sS3...
..1233S..
.122333..
.12223bb.
..111..b.
.........
"""

# The rag ramps by picture letter. Cloth from the game's own vagrants and stone greys; hair and
# headgear from their hair and the siege wood.
FIGURES = [
    (HOOD, "rag_cloth", "rag_grey"),
    (BEARD, "rag_grey", "rag_hair"),
    (SCARF, "rag_cloth", "rag_rust"),
    (KID, "rag_rust", "rag_hair"),
    (SCARF, "rag_grey", "rag_cloth"),
    (HOOD, "rag_grey", "rag_rust"),
]
# Where each one's bottom left sits, from the first one's: three on the steed's back, two on
# their shoulders, one on top.
PLACES = [(0, 0), (-7, 0), (-3, 7), (-13, 0), (-10, 7), (-6, 14)]
W, H = 23, 25
SEAT = (18, 0)
# The first one sits this far above the seat point, where a hermit shows (seen on two steeds).
LIFT = 5
BACK_TO_FRONT = [3, 1, 0, 4, 2, 5]


def tile(i, ramps):
    rows = FIGURES[i][0].strip("\n").split("\n")
    cloth, head = ramps[FIGURES[i][1]], ramps[FIGURES[i][2]]
    skin, leg = ramps["rag_skin"], ramps["rag_hair"]
    look = {"1": cloth[0], "2": cloth[1], "3": cloth[2], "4": cloth[-1], "5": head[0], "6": head[1], "7": head[-1],
            "s": skin[0], "S": skin[1], "b": leg[0]}
    return [(x, y, look[ch]) for y, r in enumerate(reversed(rows)) for x, ch in enumerate(r) if ch != "."]


def picture(n, ramps):
    """{(x, y from the bottom): colour} of n riders."""
    px = {}
    for i in BACK_TO_FRONT:
        if i < n:
            ox, oy = PLACES[i]
            for x, y, c in tile(i, ramps):
                p = (SEAT[0] - 4 + ox + x, SEAT[1] + oy + y)
                assert 0 <= p[0] < W and 0 <= p[1] < H, (n, i, p)
                px[p] = c
    return px


def sheet(ramps):
    pics = [picture(n, ramps) for n in range(1, 7)]
    colours = sorted({c for p in pics for c in p.values()})
    name = {c: "abcdefghijklmnopqrstuvwxyz"[i] for i, c in enumerate(colours)}
    out = ["# Drawn by tools/art/ragged_riders.py; do not edit by hand.", f"size {W} {H}", f"pivot {SEAT[0]} {SEAT[1] - LIFT}"]
    out += [f"colour {name[c]} #{c[0]:02x}{c[1]:02x}{c[2]:02x}" for c in colours]
    for n, p in enumerate(pics, 1):
        out.append(f"riders {n}")
        out += ["".join(name[p[(x, y)]] if (x, y) in p else "." for x in range(W)) for y in range(H - 1, -1, -1)]
    return "\n".join(out) + "\n"


def review(path, ramps, shots):
    from PIL import Image, ImageDraw
    bgs = [(0x6a, 0x76, 0x7c), (0x24, 0x2a, 0x3a), (0xc8, 0xc0, 0xa0)]
    z = 8
    w, h = 6 * (W + 3) * z, 3 * (H + 3) * z + 60
    im = Image.new("RGB", (max(w, 980), h + 420 * ((len(shots) + 1) // 2)), (40, 40, 44))
    d = ImageDraw.Draw(im)
    for r, bg in enumerate(bgs):
        for n in range(1, 7):
            ox, oy = (n - 1) * (W + 3) * z, r * (H + 3) * z
            d.rectangle([ox, oy, ox + (W + 2) * z, oy + (H + 2) * z], fill=bg)
            for (x, y), c in picture(n, ramps).items():
                a, b = ox + (x + 1) * z, oy + (H - y) * z
                d.rectangle([a, b, a + z - 1, b + z - 1], fill=c)
                im.putpixel((ox + 2 + x, oy + 30 - y), c)  # 1:1, top left of each cell
    d.text((4, h - 50), "Ragged Riders, 1-6 figures: x8, with 1:1 in each cell's corner; mid, night and bright backgrounds", fill=(230, 230, 230))
    for i, s in enumerate(shots):
        f, at, label = s.rsplit(":", 2)
        x, y = map(int, at.split(","))
        shot = Image.open(f).convert("RGB")
        ox, oy = (i % 2) * 490, h + (i // 2) * 420
        im.paste(shot.crop((x - 60, y - 45, x + 60, y + 45)).resize((480, 360), Image.NEAREST), (ox, oy + 20))
        im.paste(shot.crop((x - 60, y - 45, x + 60, y + 45)), (ox + 358, oy + 22))
        d.text((ox + 4, oy + 4), label + " (x4, 1:1 in the corner)", fill=(230, 230, 230))
    im.save(path)


def main():
    ramps = load_palette()
    text = sheet(ramps)
    if "--review" in sys.argv:
        i = sys.argv.index("--review")
        return review(sys.argv[i + 1], ramps, sys.argv[i + 2:])
    if "--check" in sys.argv:
        have = open(OUT, encoding="ascii", newline="").read().replace("\r\n", "\n")
        print("PASS" if have == text else "FAIL: run tools/art/ragged_riders.py")
        sys.exit(have != text)
    open(OUT, "w", encoding="ascii", newline="\n").write(text)
    print(OUT)


if __name__ == "__main__":
    main()
