#!/usr/bin/env python3
"""What the gold cards put in the world (COINFALL-GOLD-CARDS section 3): Torn Map's flag, marks and
pits, Penny Sapling's tree from sprout to stump, the "!" over Beaters' deer.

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
    "g": ("weed", 0), "G": ("weed", 1), "h": ("weed", 2),
}

# A torn strip on a crooked pole, blowing to the right: three drawings of the cloth, one pole.
CLOTHS = ["""
.YV..........
.vVRRR.......
..VRRRRRR....
..vRpRRRRRRp.
..WRRpRRRRpRR
..vRRRRRRpRRr
..WrRRRRRRRr.
..vrrRRrRRr..
..W..rr.rRRr.
..v......rr..
""", """
.YV..........
.vVRR........
..VRRRRR..R..
..vRpRRRRRRRR
..WRRpRRRpRRR
..vRRRRRpRRRr
..WrRRRRRRrr.
..vrrrRRRRRr.
..W..rrr.rRR.
..v.......rr.
""", """
.YV..........
.vVRRRR......
..VRRRRRRR...
..vRpRRRRRp..
..WRRpRRRRpR.
..vRRRRRpRRRR
..WrRRRRRRRRr
..vrrRRRrrRRr
..W..rRr..rr.
..v...r......
"""]
POLE = """
..W
..V
.W.
.v.
.W.
.V.
.W.
.v.
.W.
.W.
.V.
.W.
wW.
wwW
"""

# Two charred laths driven crosswise into the turf: the game's grass hides what lies flat.
CROSS = """
WV.........VW
.vW.......Wv.
..WvV...VvW..
...wWv.vWw...
....wWvWw....
.....WvW.....
....WvwWv....
...WvW.wWv...
..wWw...wWw..
..ww.....ww..
"""

# An open hole from the side: the turned earth heaped round its dark mouth.
PIT = """
....dDeDDdeDd....
..dDDwwwwwwwDDd..
.dDwwkkkkkkkwwDd.
dDDDwwkkkkkwwDeDd
dDeDDDwwwwwDDDDdd
ddDDdDDeDDDDdDDDd
.dddDddDDdddDddd.
"""

# It bursts open: earth and dust thrown up over the heap, five drawings.
DIG = ["""
......dDDd.......
....dDDeEDDd.....
..dDDDeDDDeDDd...
.dDeDDdDDDDDdDDd.
""", """
.....D..e..D.....
...e...dE...e....
....dDeEEeDd.....
..dDDeEEEEeDDd...
.dDDwwwwwwwDDDd..
dDeDDwwkkkwwDeDd.
ddDDdDDeDDDDdDDDd
.dddDddDDdddDddd.
""", """
...D....e....D...
.e....E...E....e.
...E..eEEe...D...
..D..eEEEEe.E....
....eEEeDEEEe..e.
..dDeEDDDDDEeDd..
.dDwwkkkkkkkwwDd.
dDDDwwkkkkkwwDeDd
dDeDDDwwwwwDDDDdd
ddDDdDDeDDDDdDDDd
.dddDddDDdddDddd.
""", """
..e....E.....e...
.....e....E....e.
E..E....eE...E...
...e..E....e....E
.e..E...eE...D...
....D..e....e..D.
..d...D...e...d..
....dDeDDdeDd....
..dDDwwwwwwwDDd..
.dDwwkkkkkkkwwDd.
dDDDwwkkkkkwwDeDd
dDeDDDwwwwwDDDDdd
ddDDdDDeDDDDdDDDd
.dddDddDDdddDddd.
""", """
e.......e.......e
....e.......E....
..............e..
.E.....e.........
...........D....e
e..D..........d..
.....d...e.......
....dDeDDdeDd....
..dDDwwwwwwwDDd..
.dDwwkkkkkkkwwDd.
dDDDwwkkkkkwwDeDd
dDeDDDwwwwwDDDDdd
ddDDdDDeDDDDdDDDd
.dddDddDDdddDddd.
"""]

# The tree each morning after the first night. `y` is a coin; leaves g G h, trunk w W v.
SPROUT = """
.h.Gh
.GhG.
..g..
..g..
"""
TREES = ["""
...hG...
.GhGGh..
.gGGyGG.
..gGGg..
.ygWg...
...W....
...w....
..ww....
""", """
....hGh....
..hGGGGh...
.GGyGGGGh..
.gGGGGyGG..
..gGWGGGg..
.hGgWgGGh..
.gyGWgyGg..
..g.Wg.g...
....W......
....W......
....w......
...www.....
""", """
......hGh.....
....hGGGGhh...
...GGyGGGGGh..
..hGGGGGyGGG..
..GGGgGGGGGg..
.hGyGGWGGgGh..
.GGGGgWGyGGG..
.gGGyGWgGGyg..
..gGGgWgGGg...
...ggvWWgg....
......W.......
......W.......
......W.......
.....wW.......
....wwww......
""", """
.......hGhh......
.....hGGGGGhh....
....GGyGGGGGGh...
...hGGGGGyGGGG...
..hGGGgGGGGGyGh..
..GGyGGGWGGGGGg..
.hGGGGGgWGGyGGGh.
.GGGGyGGWgGGGGGG.
.gGyGGGvWWGGyGGg.
..gGGGggWWgGGGg..
...gyGG.Wg.gyg...
....gg..W...g....
........W........
.......vW........
.......vW........
.......vWw.......
......wwWww......
""", """
........hGhh.......
......hGGGGGhh.....
....hGGyGGGGGGhh...
...GGGGGGGyGGGyGG..
..hGyGGgGGGGGGGGGh.
..GGGGGGGWGGyGGGGG.
.hGGGyGGGWgGGGGyGGh
.GGGGGGGgWGGGGGGGGG
.GyGGGyGvWWgGyGGGyG
.gGGGGGggWWWGGGGGGg
..gGyGGg.WvgGGyGGg.
...gGGg..W..gGGGg..
....gyg..W...gyg...
.........W.........
........vW.........
........vW.........
........vWw........
.......wwWww.......
"""]
# Torn off at knee height, a leaf left on the ground.
STRIPPED = """
...V.....
..vW.V...
..vWvW...
..vWWW...
..vWW....
g.vWWw...
.wwWWww.G
"""


# Somebody stands on one side of the deer: a shout, on two beats.
DEER_TOP = 30
SHOUT = """
.www.
wBYBw
wBYBw
wBYBw
wbyBw
.wyw.
.www.
wBYBw
wbyBw
.www.
"""


def tree(text, glint):
    """Dark coins with a light edge; `glint` 0 to 2 lights a third of them, 3 none."""
    px = stands(text)
    # Quieter than the shape above is written in: light only along the crown's upper edge.
    px = {p: {"h": "G", "G": "g", "g": "k"}.get(c, c) for p, c in px.items()}
    for i, at in enumerate(sorted(p for p, c in px.items() if c == "y")):
        px[at] = "Y" if i % 3 == glint else "y"
        below = (at[0], at[1] - 1)
        if px.get(below) in ("G", "g", "k"):
            px[below] = "B"
    return px


def stands(text, dx=None, dy=0):
    """A tile whose own point is the middle of its foot (or column `dx`), `dy` up."""
    px = tile(text)
    w = max(len(r) for r in text.strip("\n").split("\n"))
    return shift(px, -(w // 2 if dx is None else dx), dy)


def pictures():
    """[(name, {(x, y): letter})]"""
    out = [(f"flag{i}", stands(t.rstrip("\n") + POLE, 1)) for i, t in enumerate(CLOTHS)]
    # A row into the ground; the blades of grass in front cover about two.
    out.append(("cross", stands(CROSS, dy=-1)))
    out.append(("pit", stands(PIT, dy=1)))
    out += [(f"dig{i}", stands(t, dy=1)) for i, t in enumerate(DIG)]
    out.append(("tree0", stands(SPROUT)))
    out += [(f"tree{i + 1}_{k}", tree(t, k)) for i, t in enumerate(TREES) for k in range(4)]
    out.append(("stump", stands(STRIPPED)))
    # Over a deer's head.
    out += [(f"deer{i}", stands(SHOUT, dy=DEER_TOP + i)) for i in range(2)]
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
