"""Review sheet for generated art: our frames next to the game's own sprites, for Stephen.

Writes one PNG (and one GIF per sequence, at the spec's own key timing) showing:
- every frame of the generated sheet at 1:1 and at 4x nearest, one row per sequence, with key
  times;
- crops of rig screenshots (`kmp-rig shot`) at 1:1 and 4x nearest: the generated art in game and
  the game's comparable sprites beside it;
- the palette ramps the art may use, with the sprites each ramp was measured from.

Screenshots hold the game's art, so the output must stay out of git: the default folder is
%LOCALAPPDATA%/kingdom-multiplayer/art-review/, and a path inside the repo is refused.
Scaling is nearest-neighbour only (PIL NEAREST), so every game pixel stays a hard square.

    python -I tools/art/review_sheet.py packs/steeds-extra/src/chaingun_weapon.toml \
        --shot RUN/shot-i0-123.bmp:x,y,w,h:"label" [--shot ...] [--shot-scale 3] [-o OUT.png]
"""
import argparse
import hashlib
import os
import sys
import tomllib

from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)
import gen_art  # noqa: E402

BG = (46, 44, 52, 255)
PANEL = (64, 61, 72, 255)
INK = (232, 228, 220, 255)
DIM = (150, 146, 156, 255)
ZOOM = 4
PAD = 8


def default_dir():
    return os.path.join(os.environ.get("LOCALAPPDATA", os.path.expanduser("~")), "kingdom-multiplayer", "art-review")


def inside_repo(path):
    """True inside this checkout or any git checkout (the main one, another worktree): walk up
    from the output folder looking for `.git`."""
    p = os.path.normcase(os.path.abspath(path))
    r = os.path.normcase(ROOT)
    if p == r or p.startswith(r + os.sep):
        return True
    d = os.path.dirname(os.path.abspath(path))
    while True:
        if os.path.exists(os.path.join(d, ".git")):
            return True
        up = os.path.dirname(d)
        if up == d:
            return False
        d = up


def font():
    # The bitmap font (no anti-aliasing); the review sheet is a tool page, not in-game art.
    f = getattr(ImageFont, "load_default_imagefont", None)
    return f() if f else ImageFont.load_default()


def text(d, xy, s, fill=INK):
    d.fontmode = "1"
    d.text(xy, s, font=font(), fill=fill)


def zoom(img, z):
    return img.resize((img.width * z, img.height * z), Image.NEAREST)


def checker(w, h, a=(58, 55, 64, 255), b=(70, 67, 78, 255), s=4):
    im = Image.new("RGBA", (w, h), a)
    d = ImageDraw.Draw(im)
    for y in range(0, h, s):
        for x in range(0, w, s):
            if (x // s + y // s) % 2:
                d.rectangle([x, y, x + s - 1, y + s - 1], fill=b)
    return im


def parse_shot(arg):
    parts = arg.split(":")
    # a Windows path has a drive colon: re-join the first two pieces
    if len(parts) >= 2 and len(parts[0]) == 1:
        parts = [parts[0] + ":" + parts[1]] + parts[2:]
    if len(parts) < 2:
        raise SystemExit(f"--shot {arg!r}: want PATH:x,y,w,h[:label]")
    path, box = parts[0], parts[1]
    label = ":".join(parts[2:]) if len(parts) > 2 else os.path.basename(path)
    x, y, w, h = (int(v) for v in box.split(","))
    return path, (x, y, w, h), label


def to_game_px(im, scale):
    """A screen crop at `scale` screen px per game px back to one px per game px (NEAREST picks
    one screen px per game px; exact when the crop starts on the game's pixel grid)."""
    if scale <= 1:
        return im
    return im.resize((max(1, im.width // scale), max(1, im.height // scale)), Image.NEAREST)


def frames(spec_path):
    img, cells, ramps = gen_art.render_sheet(spec_path)
    s, canvas, seqs, _ = gen_art.load_spec(spec_path)
    out = []
    for name, q in seqs.items():
        row = []
        for k in range(len(q["keys"])):
            cv = cells[(name, k)]
            im = Image.new("RGBA", (canvas[0], canvas[1]))
            im.putdata([c for line in cv.rows_top_first() for c in line])
            row.append(im)
        out.append((name, q, row))
    return img, out, ramps, s


def write_gifs(out_base, rows):
    paths = []
    for name, q, ims in rows:
        hz = q["tick_hz"]
        keys = q["keys"] + [q["length_ticks"]]
        durs = [max(20, round((keys[i + 1] - keys[i]) * 1000 / hz)) for i in range(len(ims))]
        bg = checker(ims[0].width * ZOOM, ims[0].height * ZOOM)
        fr = []
        for im in ims:
            f = bg.copy()
            z = zoom(im, ZOOM)
            f.alpha_composite(z)
            fr.append(f.convert("RGB"))
        p = f"{out_base}-{name}.gif"
        fr[0].save(p, save_all=True, append_images=fr[1:], duration=durs, loop=0, disposal=1)
        paths.append(p)
    return paths


def build(spec_path, shots, out, shot_scale=1):
    sheet, rows, ramps, spec = frames(spec_path)
    cw, ch = rows[0][2][0].size
    cols = max(len(r[2]) for r in rows)
    # section sizes
    frame_w = PAD + cols * (cw + PAD) + PAD + cols * (cw * ZOOM + PAD)
    frames_h = sum(ch * ZOOM + 24 for _ in rows)
    crops = []
    for path, (x, y, w, h), label in shots:
        im = Image.open(path).convert("RGBA").crop((x, y, x + w, y + h))
        # Shown at the frames' scale: one px per game px, then 4x, like the frame rows above.
        crops.append((to_game_px(im, shot_scale), label, os.path.basename(path), (x, y, w, h)))
    shots_w = max([PAD + c[0].width + PAD + c[0].width * ZOOM + PAD for c in crops] + [0])
    shots_h = sum(c[0].height * ZOOM + 24 for c in crops)
    pal = gen_art.load_palette()
    with open(gen_art.PALETTE, "rb") as f:
        pal_meta = tomllib.load(f)
    pal_h = len(pal) * 22 + 24
    W = max(frame_w, shots_w, 640)
    H = 40 + frames_h + 24 + shots_h + 24 + pal_h + PAD
    page = Image.new("RGBA", (W, H), BG)
    d = ImageDraw.Draw(page)
    spec_sha = hashlib.sha256(open(spec_path, "rb").read()).hexdigest()[:12]
    pal_sha = hashlib.sha256(open(gen_art.PALETTE, "rb").read()).hexdigest()[:12]
    asset = spec["asset"]["id"]
    text(d, (PAD, 6), f"REVIEW  {asset}  canvas {cw}x{ch}  32 ppu  spec {spec_sha}  palette {pal_sha}")
    text(d, (PAD, 20), "frames at 1:1 (left) and 4x nearest (right); in-game crops below; approve or note per sequence", DIM)
    y = 40
    for name, q, ims in rows:
        times = ", ".join(f"{k}" for k in q["keys"])
        text(d, (PAD, y), f"{name}  {'loop' if q['loop'] else 'once'}  {q['tick_hz']} Hz  keys [{times}] / {q['length_ticks']} ticks", DIM)
        yy = y + 12
        x = PAD
        for im in ims:
            page.alpha_composite(checker(cw, ch, s=2), (x, yy))
            page.alpha_composite(im, (x, yy))
            x += cw + PAD
        x = PAD + cols * (cw + PAD) + PAD
        for im in ims:
            z = zoom(im, ZOOM)
            page.alpha_composite(checker(z.width, z.height), (x, yy))
            page.alpha_composite(z, (x, yy))
            x += z.width + PAD
        y += ch * ZOOM + 24
    if shot_scale > 1:
        text(d, (PAD, y), f"IN GAME: kmp-rig shot crops taken at {shot_scale} screen px per game px, shown at 1 px per game px (like the frames) and 4x nearest")
    else:
        text(d, (PAD, y), "IN GAME: kmp-rig shot crops, screen 1:1 and 4x nearest (give --shot-scale N when the camera was N screen px per game px)")
    y += 14
    for im, label, src, box in crops:
        text(d, (PAD, y), f"{label}   [{src} crop {box[0]},{box[1]} {box[2]}x{box[3]}]", DIM)
        yy = y + 12
        page.alpha_composite(im, (PAD, yy))
        page.alpha_composite(zoom(im, ZOOM), (PAD + im.width + PAD, yy))
        y += im.height * ZOOM + 24
    y += 4
    text(d, (PAD, y), "PALETTE RAMPS (dark to light; measured from the game's texels, tools/art/palette.toml)")
    y += 14
    for name, cols_ in pal.items():
        x = PAD
        for c in cols_:
            d.rectangle([x, y, x + 15, y + 15], fill=c)
            x += 18
        src = pal_meta.get("ramp", {}).get(name, {}).get("source", "")
        text(d, (x + 6, y + 3), f"{name}: {src}"[:150], DIM)
        y += 22
    if inside_repo(out):
        raise SystemExit(f"{out}: review sheets hold game screenshots and stay out of the repo")
    os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
    page.save(out)
    gifs = write_gifs(os.path.splitext(out)[0], rows)
    return out, gifs


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("spec")
    ap.add_argument("--shot", action="append", default=[], help="PATH:x,y,w,h[:label] (crop of a kmp-rig shot)")
    ap.add_argument("--shot-scale", type=int, default=1, help="screen px per game px in the shots (3 at the Greece camp): crops are shown at the frames' scale")
    ap.add_argument("-o", "--out")
    a = ap.parse_args()
    asset = os.path.splitext(os.path.basename(a.spec))[0]
    out = a.out or os.path.join(default_dir(), f"{asset}-review.png")
    if inside_repo(out):
        ap.error("the review sheet holds game screenshots: write it outside the repo (default %LOCALAPPDATA%)")
    page, gifs = build(a.spec, [parse_shot(s) for s in a.shot], out, a.shot_scale)
    print(page)
    for g in gifs:
        print(g)
    return 0


if __name__ == "__main__":
    sys.exit(main())
