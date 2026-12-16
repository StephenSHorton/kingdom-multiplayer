#!/usr/bin/env python3
"""The Royal Angler's drawings (COINFALL-GOLD-CARDS section 2.13): rod, bobber, ripples, the
shadow, the catches and the splash.

Original art, drawn here as small text tiles at the game's world pixel size (32 pixels per unit)
and coloured from palette.toml. Writes the text sheet the loader builds in:

    python tools/art/royal_angler.py            # crates/kmp-loader/data/royal_angler.txt
    python tools/art/royal_angler.py --check    # fail if that file is not what this script draws
    python tools/art/royal_angler.py --review F.png [shot.png:x,y:label ...]   # review sheet

The sheet: one `colour` line per letter, then pictures: `pic name width height x y`, where (x, y)
is the bottom left corner from the picture's own point (the hand for a rod, the bobber's
waterline for what floats, the middle for a catch), and for a rod `tip x y`, its end from the
hand. Everyone faces right, as steeds do; the loader mirrors the rest.
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(ROOT, "crates", "kmp-loader", "data", "royal_angler.txt")
sys.path.insert(0, HERE)
from gen_art import load_palette  # noqa: E402

# Letters: w W v V wood dark to light, b B y Y brass dark to light, r R c bobber red, red, cream,
# a A * water dark to light, g G h weed dark to light, n shadow, m/M grey, s S leather.
LETTERS = {
    "w": ("wood", 0), "W": ("wood", 1), "v": ("wood", 2), "V": ("wood", 3),
    "b": ("brass", 0), "B": ("brass", 1), "y": ("brass", 2), "Y": ("brass", 3),
    "r": ("float", 0), "R": ("float", 1), "c": ("float", 2),
    "a": ("water", 0), "A": ("water", 1), "*": ("water", 2),
    "g": ("weed", 0), "G": ("weed", 1), "h": ("weed", 2),
    "n": ("iron", 0), "N": ("iron", 1), "m": ("rag_grey", 1), "M": ("rag_grey", 3),
}

# Rods by their bend: whole-pixel points from the hand to the tip.
RODS = {
    # at rest, a little bowed by the line
    "rod_rest": [(0, 0), (5, 5), (10, 9), (14, 11), (18, 12)],
    # the cast: back over the shoulder, up, forward, settling
    "rod_cast0": [(0, 0), (-3, 6), (-8, 11), (-14, 13)],
    "rod_cast1": [(0, 0), (0, 7), (-1, 13), (-4, 18)],
    "rod_cast2": [(0, 0), (7, 4), (13, 6), (19, 5)],
    "rod_cast3": [(0, 0), (6, 4), (12, 8), (18, 10)],
    # the pull: the tip goes down with the bite, then the rod is hauled up
    "rod_pull0": [(0, 0), (5, 5), (10, 8), (14, 8), (17, 6)],
    "rod_pull1": [(0, 0), (4, 6), (8, 11), (12, 13), (16, 12)],
    "rod_pull2": [(0, 0), (2, 7), (4, 13), (7, 17), (11, 19)],
}

BOBBER = ["""
.R.
RRR
ccc
""", """
.R.
RRr
.c.
"""]

SPLASH = ["""
..*.*..
.*.*.*.
..***..
""", """
*...*...*
..*...*..
.*..*..*.
...***...
""", """
.*.......*.
...*...*...
...........
*..a...a..*
"""]

# The small one waits for the boot, the long one is the pike, the glint is the purse's brass.
SHADOWS = {
    "shadow1": ["""
n.nnn..
nnNNNnn
n.nnn..
""", """
..nnn..
nnNNNnn
nnnnn..
"""],
    "shadow2": ["""
n....nnnnn...
nnnnnnnnNNNnn
.nnnnnnnnnnn.
n....nn......
""", """
.....nnnnn...
nnnnnnnnNNNnn
nnnnnnnnnnnn.
n....nn......
"""],
    "shadow3": ["""
n....nnnnn...
nnnnnnBYnnnnn
.nnnnnnnnnnn.
n....nn......
""", """
.....nnnnn...
nnnnnnYBnnnnn
nnnnnnnnnnnn.
n....nn......
"""],
}

# The ordinary catch, by pull number: a minnow, a tangle of weed, an old glove.
MINNOW = """
..AA..
a****.
.a**n*
a.AA..
"""
WEED = """
.h..G.
G.hG..
.GgGh.
g.Gg.G
..g.g.
"""
GLOVE = """
.W.v.V
.vWvvV
W.vvvv
vvvvv.
.ccmc.
"""
BOOT = ["""
.wWvv..
.mmmm..
.WvvV..
.WvvV..
.WvvvV.
WvvvvvV
wwwwwww
""", """
wWvvvmm
wvvvvVm
wvvvvvmY
wvv....
wvV....
ww.....
""", """
wWvvvmm
wvvvvVm
wvvvvvm.
wvv....Y
wvV.....
ww.....B
""", """
wWvvvmm
wvvvvVm
wvvvvvmY
wvv....y
wvV.....
ww....Y.
"""]
PIKE = ["""
..g.....GG....
Gg.ggGGGGGGG..
gGGGhGhGhGGnG.
.gGccccccccGGG
Gg..ccccccc...
g.....G..G....
""", """
..g.....GG...G
Gg.ggGGGGGGG.G
gGGGhGhGhGGnGY
.gGcccccccccy.
Gg..ccccccc.cG
g.....G..G....
""", """
..g.....GG...G.Y
Gg.ggGGGGGGG.Gy.
gGGGhGhGhGGnG..Y
.gGcccccccccY.y.
Gg..ccccccc.cG..
g.....G..G......
""", """
..g.....GG...G..
Gg.ggGGGGGGG.G.Y
gGGGhGhGhGGnGy..
.gGccccccccc..YB
Gg..ccccccc.cG.y
g.....G..G......
"""]
PURSE = ["""
...wYyYw...
....bBb....
...wWvWw...
..wWvvvWw..
.wWvvVVvWw.
.WvvVVVVvW.
wWvvVVVvvWw
wWvvvvvvvWw
.wWvvvvvWw.
..wwWWWww..
""", """
....YyY....
..YyYYyYY..
...wBbBw...
..wWvvvWwy.
.wWvvVVvWw.
.WvvVVVVvW.
wWvvVVVvvWw
wWvvvvvvvWw
.wWvvvvvWw.
..wwWWWww..
""", """
..Y.YyY.Y..
.yYYyYYyYYy
Y..wBbBw.Y.
..wWvvvWw.Y
YwWvvVVvWwy
.WvvVVVVvW.
wWvvVVVvvWw
wWvvvvvvvWw
.wWvvvvvWw.
..wwWWWww..
""", """
.Y.YyYyY.Y.
Y.yYYyYYy.y
.y.wBbBw.Y.
Y.wWvvvWwy.
.wWvvVVvWwY
yWvvVVVVvWy
wWvvVVVvvWw
wWvvvvvvvWw
.wWvvvvvWw.
..wwWWWww..
"""]


def line(a, b):
    (x0, y0), (x1, y1) = a, b
    n = max(abs(x1 - x0), abs(y1 - y0), 1)
    return [(round(x0 + (x1 - x0) * i / n), round(y0 + (y1 - y0) * i / n)) for i in range(n + 1)]


def rod(points):
    """{(x, y): letter}: a thick cork butt with a brass reel, then a thin taper to the tip."""
    path = []
    for a, b in zip(points, points[1:]):
        path += [p for p in line(a, b) if p not in path]
    n = len(path)
    px = {}
    for i, (x, y) in enumerate(path):
        px[(x, y)] = "v" if i * 3 < n else "V" if i * 4 < n * 3 else "M"
    # the butt: two pixels thick behind the hand, dark below
    (x0, y0), (x1, y1) = path[0], path[min(4, n - 1)]
    sx = (x1 > x0) - (x1 < x0)
    for i in range(1, 4):
        px[(x0 - sx * i, y0 - (i if sx else i))] = "w" if i == 3 else "W"
    for (x, y) in path[:4]:
        px.setdefault((x, y - 1), "w")
    # the reel, brass: two pixels under the rod just ahead of the hand, one lit; a ring higher up
    rx, ry = path[min(3, n - 1)]
    px[(rx, ry - 1)] = "Y"
    px[(rx + 1, ry - 1)] = "B"
    k = path[n * 3 // 5]
    px[k] = "y"
    return px


def tile(text):
    rows = text.strip("\n").split("\n")
    w = max(len(r) for r in rows)
    return {(x, y): ch for y, r in enumerate(reversed(rows)) for x, ch in enumerate(r.ljust(w, ".")) if ch != "."}


def shift(px, dx, dy):
    return {(x + dx, y + dy): c for (x, y), c in px.items()}


def centred(text):
    px = tile(text)
    w, h = max(x for x, _ in px) + 1, max(y for _, y in px) + 1
    return shift(px, -(w // 2), -(h // 2))


# Ripple rings on water seen from the bank: flat, 5, 11 and 17 wide, with two clear pixels between
# them (nearer ones ran together into a mesh). Right halves; the left is the mirror.
RINGS = [
    [(2, 0), (1, -1), (0, -1)],
    [(5, 0), (4, -1), (3, -2), (2, -2), (4, 1), (3, 2)],
    [(8, 0), (8, 1), (7, -1), (6, -2), (5, -3), (4, -3), (0, -4), (1, -4), (6, 2), (5, 3)],
]


def ripples(rings, frame):
    """The light runs outward over the rings, one a drawing; the outer ones break where it left."""
    px = {}
    for r in range(rings):
        lit = (r - frame) % 3
        for i, (x, y) in enumerate(RINGS[r]):
            if r and lit == 2 and i % 3 == 2:
                continue
            for q in ((x, y), (-x, y)):
                px[q] = "*Aa"[lit]
    return px


def pictures():
    """[(name, {(x, y): letter}, tip or None)]"""
    out = [(n, rod(p), p[-1]) for n, p in RODS.items()]
    out += [(f"bobber{i}", shift(tile(t), -1, -1), None) for i, t in enumerate(BOBBER)]
    out += [(f"ripple{r}_{f}", ripples(r, f), None) for r in (1, 2, 3) for f in range(3)]
    for n, v in SHADOWS.items():
        out += [(f"{n}_{i}", shift(centred(t), 0, 0), None) for i, t in enumerate(v)]
    for i, t in enumerate(SPLASH):
        px = tile(t)
        out.append((f"splash{i}", shift(px, -(max(x for x, _ in px) // 2), 0), None))
    out += [("catch1", centred(MINNOW), None), ("catch2", centred(WEED), None), ("catch3", centred(GLOVE), None)]
    for n, v in (("catch4", BOOT), ("catch5", PIKE), ("catch6", PURSE)):
        first = centred(v[0])
        x0, y0 = min(x for x, _ in first), min(y for _, y in first)
        out.append((n, first, None))
        out += [(f"{n}_{i}", shift(tile(t), x0, y0), None) for i, t in enumerate(v[1:])]
    return out


def colour(ramps, ch):
    r, i = LETTERS[ch]
    return ramps[r][i]


def sheet(ramps):
    pics = pictures()
    used = sorted({c for _, p, _ in pics for c in p.values()} | {"M"})
    out = ["# Drawn by tools/art/royal_angler.py; do not edit by hand."]
    for ch in used:
        c = colour(ramps, ch)
        out.append(f"colour {ch} #{c[0]:02x}{c[1]:02x}{c[2]:02x}")
    for name, px, tip in pics:
        x0, y0 = min(x for x, _ in px), min(y for _, y in px)
        w, h = max(x for x, _ in px) - x0 + 1, max(y for _, y in px) - y0 + 1
        out.append(f"pic {name} {w} {h} {x0} {y0}")
        if tip:
            out.append(f"tip {tip[0]} {tip[1]}")
        out += ["".join(px.get((x, y), ".") for x in range(x0, x0 + w)) for y in range(y0 + h - 1, y0 - 1, -1)]
    return "\n".join(out) + "\n"


def fall(tip, end):
    """The line, as the loader draws it: from the rod's tip it hangs, then runs out to the bobber."""
    (x0, y0), (x1, y1) = tip, end
    cx, cy = x0 + (x1 - x0) * 0.2, y1 + (y0 - y1) * 0.3
    pts = []
    n = 40
    for i in range(n + 1):
        t = i / n
        p = (round((1 - t) ** 2 * x0 + 2 * t * (1 - t) * cx + t * t * x1), round((1 - t) ** 2 * y0 + 2 * t * (1 - t) * cy + t * t * y1))
        if not pts:
            pts.append(p)
        else:
            pts += line(pts[-1], p)[1:]
    return pts


def review(path, ramps, shots):
    draw_review(path, "Royal Angler", [p[:2] for p in pictures()], lambda ch: colour(ramps, ch), shots)


def draw_review(path, title, pics, colour_of, shots):
    """Every drawing on three grounds, then crops of rig shots (`file:x,y:label`) at x3 and 1:1."""
    from PIL import Image, ImageDraw
    z, pad = 7, 10
    W = 1500
    bgs = [(0x4a, 0x52, 0x46), (0x16, 0x1c, 0x28), (0x9a, 0xa0, 0x88)]
    im = Image.new("RGB", (W, 4000), (36, 36, 40))
    d = ImageDraw.Draw(im)
    top = 24
    for r, bg in enumerate(bgs):
        x, y, tall = pad, top, 0
        for name, px in pics:
            x0, y0 = min(a for a, _ in px), min(b for _, b in px)
            w, h = max(a for a, _ in px) - x0 + 1, max(b for _, b in px) - y0 + 1
            zz = z if r == 0 else 4
            if x + (w + 2) * zz > W - pad:
                x, y, tall = pad, y + tall + 14, 0
            d.rectangle([x, y, x + (w + 2) * zz, y + (h + 2) * zz], fill=bg)
            for (a, b), ch in px.items():
                c = colour_of(ch)
                ox, oy = x + (a - x0 + 1) * zz, y + (h - (b - y0)) * zz
                d.rectangle([ox, oy, ox + zz - 1, oy + zz - 1], fill=c)
            x += (w + 2) * zz + 6
            tall = max(tall, (h + 2) * zz)
        top = y + tall + 24
    d.text((pad, 6), title + ": every drawing x7 on a day ground, x4 at night and on a bright one", fill=(230, 230, 230))
    for i, s in enumerate(shots):
        f, at, label = s.rsplit(":", 2)
        x, y = map(int, at.split(","))
        shot = Image.open(f).convert("RGB")
        ox, oy = (i % 2) * 750, top + (i // 2) * 560
        im.paste(shot.crop((x - 120, y - 88, x + 120, y + 88)).resize((720, 528), Image.NEAREST), (ox, oy + 20))
        im.paste(shot.crop((x - 60, y - 44, x + 60, y + 44)), (ox + 600, oy + 20))
        d.text((ox + 4, oy + 4), label + " (x3, with the same place at 1:1 in the corner)", fill=(230, 230, 230))
    im.crop((0, 0, W, top + 560 * ((len(shots) + 1) // 2))).save(path)


def main():
    ramps = load_palette()
    text = sheet(ramps)
    if "--review" in sys.argv:
        i = sys.argv.index("--review")
        return review(sys.argv[i + 1], ramps, sys.argv[i + 2:])
    if "--check" in sys.argv:
        have = open(OUT, encoding="ascii", newline="").read().replace("\r\n", "\n")
        print("PASS" if have == text else "FAIL: run tools/art/royal_angler.py")
        sys.exit(have != text)
    open(OUT, "w", encoding="ascii", newline="\n").write(text)
    print(OUT)


if __name__ == "__main__":
    main()
