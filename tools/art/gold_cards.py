#!/usr/bin/env python3
"""What the gold cards put in the world (COINFALL-GOLD-CARDS section 3): Torn Map's flag, marks and
pits.

Original art, drawn here as small text tiles at the game's world pixel size (32 pixels per unit)
and coloured from palette.toml. Writes the text sheet the loader builds in (the format of
royal_angler.py: `colour` lines, then `pic name width height x y` with (x, y) the bottom left
corner from the spot on the ground it stands on):

    python tools/art/gold_cards.py            # crates/kmp-loader/data/gold_cards.txt
    python tools/art/gold_cards.py --check    # fail if that file is not what this script draws
    python tools/art/gold_cards.py --review F.png [shot.png:x,y:label ...]   # review sheet
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(ROOT, "crates", "kmp-loader", "data", "gold_cards.txt")
sys.path.insert(0, HERE)
from gen_art import load_palette  # noqa: E402
from royal_angler import draw_review, tile, shift  # noqa: E402

# Letters, each ramp dark to light: w W v V wood, b B y Y brass, r R p worn red cloth,
# d D e E the pale cloth of a map (and turned earth), k K dark earth.
LETTERS = {
    "w": ("wood", 0), "W": ("wood", 1), "v": ("wood", 2), "V": ("wood", 3),
    "b": ("brass", 0), "B": ("brass", 1), "y": ("brass", 2), "Y": ("brass", 3),
    "r": ("rag_rust", 0), "R": ("rag_rust", 1), "p": ("rag_rust", 2),
    "d": ("rag_cloth", 0), "D": ("rag_cloth", 1), "e": ("rag_cloth", 2), "E": ("rag_cloth", 3),
    "k": ("rag_grey", 0), "K": ("rag_grey", 1),
}

# A torn strip on a crooked pole, blowing to the right: three drawings.
FLAGS = ["""
.V......
.vRRR...
.vRpRRp.
.WRRRpRR
.vRRpR..
.WrRRRR.
.vrrR.r.
.Wr.....
.v......
.W......
.v......
.W......
.W......
ww......
""", """
.V......
.vRR....
.vRpRRR.
.WRRpRRR
.vRRRpR.
.WrRRRpR
.vrr.Rr.
.Wr.....
.v......
.W......
.v......
.W......
.W......
ww......
""", """
.V......
.vR.....
.vRRRpR.
.WRpRRRR
.vRRpRRR
.WrRRR..
.vr.rRr.
.W......
.v......
.W......
.v......
.W......
.W......
ww......
"""]

# Two charred laths laid crosswise on the ground.
CROSS = """
Ww.....Wv
.vWw.wWv.
..wWwvw..
...wWw...
..wvwWw..
.wWw.wvW.
ww.....ww
"""

# An open hole with the turned earth round it.
PIT = """
...dDDeDDd..
.dDDwwwwDDd.
dDwwkkkkwwDd
DdwkkkkkkwdD
ddDwwkkwwDdd
.dDedDDdeDd.
..dddddddd..
"""

# It bursts open: earth and dust thrown up over the hole, five drawings.
DIG = ["""
....dDd.....
..dDeEeDd...
.dDwwwwwDDd.
dDdwkkwwdDDd
.dDedDDdeDd.
""", """
...D...e....
.e..dEe..D..
..dEEeEEd...
.dDeEEEeDDd.
.DdwwwwwwDd.
dDwwkkkkwwDd
ddDwwkkwwDdd
.dDedDDdeDd.
""", """
.D...e...D..
....E..e....
e..eEEe...D.
..EEeEEEe...
.eEeDDeEEe..
.dDwwwwwwDd.
dDwwkkkkwwDd
DdwkkkkkkwdD
ddDwwkkwwDdd
.dDedDDdeDd.
""", """
e...E....e..
..e....E....
.E..eE....e.
e..E..eE....
..e...D..E..
...d..e.d...
.dDDwwwwDDd.
dDwwkkkkwwDd
DdwkkkkkkwdD
ddDwwkkwwDdd
.dDedDDdeDd.
..dddddddd..
""", """
..e.....e...
E.....e....e
....e.......
............
.e........e.
...dDDeDDd..
.dDDwwwwDDd.
dDwwkkkkwwDd
DdwkkkkkkwdD
ddDwwkkwwDdd
.dDedDDdeDd.
..dddddddd..
"""]


def stands(text, dx=None, dy=0):
    """A tile whose own point is the middle of its foot (or column `dx`), `dy` up."""
    px = tile(text)
    w = max(len(r) for r in text.strip("\n").split("\n"))
    return shift(px, -(w // 2 if dx is None else dx), dy)


def pictures():
    """[(name, {(x, y): letter})]"""
    out = [(f"flag{i}", stands(t, 1)) for i, t in enumerate(FLAGS)]
    # What lies on the ground lies half under the line the hooves stand on.
    out.append(("cross", stands(CROSS, dy=-4)))
    out.append(("pit", stands(PIT, dy=-5)))
    out += [(f"dig{i}", stands(t, dy=-5)) for i, t in enumerate(DIG)]
    return out


def colour(ramps, ch):
    r, i = LETTERS[ch]
    return ramps[r][i]


def sheet(ramps):
    pics = pictures()
    out = ["# Drawn by tools/art/gold_cards.py; do not edit by hand."]
    for ch in sorted({c for _, p in pics for c in p.values()}):
        c = colour(ramps, ch)
        out.append(f"colour {ch} #{c[0]:02x}{c[1]:02x}{c[2]:02x}")
    for name, px in pics:
        x0, y0 = min(x for x, _ in px), min(y for _, y in px)
        w, h = max(x for x, _ in px) - x0 + 1, max(y for _, y in px) - y0 + 1
        out.append(f"pic {name} {w} {h} {x0} {y0}")
        out += ["".join(px.get((x, y), ".") for x in range(x0, x0 + w)) for y in range(y0 + h - 1, y0 - 1, -1)]
    return "\n".join(out) + "\n"


def main():
    ramps = load_palette()
    a = sys.argv[1:]
    if a[:1] == ["--review"]:
        draw_review(a[1], "The gold cards", pictures(), lambda ch: colour(ramps, ch), a[2:])
        return 0
    text = sheet(ramps)
    if a[:1] == ["--check"]:
        have = open(OUT, encoding="utf-8", newline="").read().replace("\r\n", "\n")
        print("PASS" if have == text else "FAIL: run tools/art/gold_cards.py")
        return 0 if have == text else 1
    with open(OUT, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    print(f"{OUT}: {len(pictures())} pictures")
    return 0


if __name__ == "__main__":
    sys.exit(main())
