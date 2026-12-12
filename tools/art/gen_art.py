"""Generated pixel art for Crownkit packs (docs/design/STYLE-BIBLE.md).

Renders a pack's weapon-layer, projectile or effect spec (`packs/<pack>/src/<asset>.toml`) into
the sprite sheet the content mod draws (`packs/<pack>/sprites/<asset>.png`, gitignored, decision 22):

- the art is text: `[parts.<name>]` (our own primitives: box, barrel, drum, post, band, tracer,
  spark) and per-sequence key tables `[rig.<sequence>]` (spin phase, recoil, heat, muzzle flash,
  vent puff, muzzle smoke, tracer trail length, spark stage);
- every colour is a ramp step from `tools/art/palette.toml`, whose values were measured from the
  game's own sprites at runtime (`content.sprite_colors`); nothing is copied from the game's art;
- one game pixel = one sheet pixel (32 ppu), integer sizes, no anti-aliasing (alpha 0 or 255),
  no smoothing: drawing is whole-pixel fills only; PIL is used only to write the file;
- the layout is gen_steed_sheet.py's: one row per sequence in file order, one cell per key,
  1 px clear gutters, sized cols x (w + 1) + 1 by rows x (h + 1) + 1;
- deterministic: same spec and palette, same bytes.

    python -I tools/art/gen_art.py packs/steeds-extra/src/chaingun_weapon.toml [-o OUT.png]
    python -I tools/art/gen_art.py --self-test

This is the generator that exists before Mint (SPRITE-STUDIO.md): it reads the spec tables Mint
will own (`parts`, `palette`, `rig`) and writes the sheet Mint's `pack_export` will write.
"""
import argparse
import hashlib
import io
import os
import sys
import tempfile
import tomllib

from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
PALETTE = os.path.join(HERE, "palette.toml")
CLEAR = (0, 0, 0, 0)


class ArtError(ValueError):
    pass


def hex_rgb(s):
    if not (isinstance(s, str) and len(s) == 7 and s[0] == "#"):
        raise ArtError(f"colour {s!r} is not #rrggbb")
    return tuple(int(s[i:i + 2], 16) for i in (1, 3, 5)) + (255,)


def load_palette(path=PALETTE):
    with open(path, "rb") as f:
        data = tomllib.load(f)
    ramps = {}
    for name, r in data.get("ramp", {}).items():
        cols = r.get("colours")
        if not (isinstance(cols, list) and cols):
            raise ArtError(f"[ramp.{name}] needs colours (dark to light)")
        ramps[name] = [hex_rgb(c) for c in cols]
    if not ramps:
        raise ArtError("palette has no [ramp.*]")
    return ramps


class Canvas:
    """A w x h grid, +x right, +y up from the bottom-left (spec coordinates)."""

    def __init__(self, w, h):
        self.w, self.h = w, h
        self.px = [[CLEAR] * w for _ in range(h)]

    def set(self, x, y, c):
        if 0 <= x < self.w and 0 <= y < self.h:
            self.px[y][x] = c

    def get(self, x, y):
        if 0 <= x < self.w and 0 <= y < self.h:
            return self.px[y][x]
        return CLEAR

    def rows_top_first(self):
        return list(reversed(self.px))


def step(ramp, i):
    return ramp[max(0, min(len(ramp) - 1, i))]


# ------------------------------------------------------------------ primitives (our own drawing)
# Shading rule (STYLE-BIBLE): light from the top; the top row of a form is its ramp's light step,
# the bottom row and the back (left) column its dark step, the body the middle steps. No
# separate outline colour: a form's edge is its own darkest step, as in the game's props.

def draw_box(cv, x, y, w, h, ramp):
    n = len(ramp)
    for yy in range(y, y + h):
        for xx in range(x, x + w):
            if yy == y + h - 1:
                i = n - 1 if xx not in (x, x + w - 1) else n - 2
            elif yy == y or xx == x:
                i = 0
            elif xx == x + w - 1:
                i = 1
            else:
                i = n - 2 if yy >= y + h - 2 else max(1, n - 3)
            cv.set(xx, yy, step(ramp, i))


def draw_band(cv, x, y, w, h, ramp):
    """A strap or ring across a form: light top pixel, dark bottom pixel, one middle step."""
    n = len(ramp)
    for yy in range(y, y + h):
        for xx in range(x, x + w):
            i = n - 1 if yy == y + h - 1 else (0 if yy == y else n - 2)
            cv.set(xx, yy, step(ramp, i))


def draw_barrel(cv, x, y, length, ramp, lit):
    """One gun barrel seen from the side: 2 px tall, `lit` = its top row catches the light."""
    n = len(ramp)
    for xx in range(x, x + length):
        cv.set(xx, y + 1, step(ramp, n - 1 if lit else n - 3))
        cv.set(xx, y, step(ramp, 1 if lit else 0))


def draw_drum(cv, x, y, w, h, ramp):
    """A round magazine seen from the side: a box with its four corners cut (whole pixels)."""
    draw_box(cv, x, y, w, h, ramp)
    for cx, cy in ((x, y), (x + w - 1, y), (x, y + h - 1), (x + w - 1, y + h - 1)):
        cv.set(cx, cy, CLEAR)


def draw_post(cv, x, y, w, h, ramp):
    """A pintle post: dark back column, light front column."""
    n = len(ramp)
    for yy in range(y, y + h):
        for xx in range(x, x + w):
            cv.set(xx, yy, step(ramp, 0 if xx == x else n - 2))


def draw_flash(cv, x, y, ramp, size):
    """Muzzle flash at a point (+x forward): a hard-edged star, size 1..3, hottest step inside."""
    n = len(ramp)
    pts = {1: [(0, 0, n - 1), (1, 0, n - 2)],
           2: [(0, 0, n - 1), (1, 0, n - 1), (2, 0, n - 2), (1, 1, n - 3), (1, -1, n - 3)],
           3: [(0, 0, n - 1), (1, 0, n - 1), (2, 0, n - 2), (3, 0, n - 3), (1, 1, n - 2), (1, -1, n - 2), (2, 2, n - 3), (2, -2, n - 3)]}
    for dx, dy, i in pts[size]:
        cv.set(x + dx, y + dy, step(ramp, i))


def draw_puff(cv, x, y, ramp, stage):
    """Vent smoke, frame by frame: stage 1 a small puff, 2 a larger one risen 2 px, 3 thinning."""
    n = len(ramp)
    shapes = {1: [(0, 0, n - 1), (1, 0, n - 2), (0, 1, n - 2)],
              2: [(0, 2, n - 1), (1, 2, n - 1), (-1, 2, n - 2), (0, 3, n - 2), (1, 3, n - 2), (0, 1, n - 3)],
              3: [(0, 4, n - 3), (2, 4, n - 3), (1, 5, n - 3)]}
    for dx, dy, i in shapes[stage]:
        cv.set(x + dx, y + dy, step(ramp, i))


def draw_tracer(cv, x, y, w, ramps, ramp, trail):
    """A bullet flying +x, 2 px tall: a 2 px slug in `ramp` at the front end of the rect, then
    `trail` px of hard-edged glow behind it, hottest at the slug; the lower row is 2 px shorter."""
    metal, glow = ramps[ramp], ramps["flash"]
    for i in range(2):
        cv.set(x + w - 1 - i, y + 1, step(metal, len(metal) - 1))
        cv.set(x + w - 1 - i, y, step(metal, 1))
    for i in range(min(trail, w - 2)):
        c = step(glow, len(glow) - 1 - i // 2)
        cv.set(x + w - 3 - i, y + 1, c)
        if i < trail - 2:
            cv.set(x + w - 3 - i, y, step(glow, len(glow) - 2 - i // 2))


def draw_spark(cv, x, y, ramps, ramp, stage):
    """A bullet's impact, frame by frame: 1 a hot core, 2 four thrown embers, 3 a wisp of smoke."""
    hot, smoke = ramps[ramp], ramps["smoke"]
    n = len(hot)
    shapes = {1: [(0, 0, hot[n - 1]), (1, 0, hot[n - 1]), (0, 1, hot[n - 1]), (1, 1, hot[n - 2]),
                  (-1, 0, hot[n - 2]), (0, -1, hot[n - 2]), (2, 1, hot[n - 3]), (0, 2, hot[n - 3])],
              2: [(-2, 2, hot[n - 2]), (2, 2, hot[n - 2]), (-2, -1, hot[n - 3]), (2, -1, hot[n - 3]),
                  (0, 1, hot[n - 2]), (0, 0, hot[n - 3])],
              3: [(0, 1, smoke[-1]), (1, 1, smoke[-2]), (0, 2, smoke[-2]), (1, 3, smoke[0])]}
    if stage not in shapes:
        raise ArtError(f"spark stage {stage} is not 1, 2 or 3")
    for dx, dy, c in shapes[stage]:
        cv.set(x + dx, y + dy, c)


# ------------------------------------------------------------------ spec

def _pair(v, what):
    if not (isinstance(v, list) and len(v) == 2 and all(isinstance(x, int) and not isinstance(x, bool) for x in v)):
        raise ArtError(f"{what} must be two whole numbers")
    return v


def _rect(v, what):
    if not (isinstance(v, list) and len(v) == 4 and all(isinstance(x, int) and not isinstance(x, bool) for x in v)):
        raise ArtError(f"{what} must be [x, y, w, h] whole numbers")
    return v


SHAPES = ("box", "band", "barrel", "drum", "post", "tracer", "spark")
KINDS = ("weapon_layer", "projectile", "effect")


def load_spec(path):
    with open(path, "rb") as f:
        s = tomllib.load(f)
    a = s.get("asset", {})
    if a.get("kind") not in KINDS:
        raise ArtError(f"only {', '.join(KINDS)} specs are rendered so far")
    if a.get("ppu") != 32:
        raise ArtError("ppu must be 32")
    canvas = _pair(a.get("canvas"), "[asset] canvas")
    seqs = s.get("sequence")
    if not isinstance(seqs, dict) or not seqs:
        raise ArtError("no [sequence.*]")
    parts = s.get("parts")
    if not isinstance(parts, dict) or not parts:
        raise ArtError("no [parts.*]: nothing to draw")
    for name, p in parts.items():
        if p.get("shape") not in SHAPES:
            raise ArtError(f"[parts.{name}] shape must be one of {', '.join(SHAPES)}")
        _rect(p.get("rect"), f"[parts.{name}] rect")
        if not isinstance(p.get("ramp"), str):
            raise ArtError(f"[parts.{name}] ramp missing")
    return s, canvas, seqs, parts


def rig_value(rig, seq, field, key, default):
    v = rig.get(seq, {}).get(field)
    if v is None:
        return default
    if not isinstance(v, list) or len(v) <= key:
        raise ArtError(f"[rig.{seq}] {field} needs one value per key")
    return v[key]


def render_key(s, canvas, parts, ramps, seq, key):
    """One cell: every part in `z` order with the key's rig values applied."""
    w, h = canvas
    cv = Canvas(w, h)
    rig = s.get("rig", {})
    emits = s.get("emit", {})
    spin = rig_value(rig, seq, "spin", key, 0)
    recoil = rig_value(rig, seq, "recoil", key, 0)
    heat = rig_value(rig, seq, "heat", key, 0)
    flash = rig_value(rig, seq, "flash", key, 0)
    puff = rig_value(rig, seq, "puff", key, 0)
    smoke = rig_value(rig, seq, "smoke", key, 0)
    trail = rig_value(rig, seq, "trail", key, 0)
    spark = rig_value(rig, seq, "spark", key, 0)
    emit_name = s["sequence"][seq].get("emit", [""] * 99)[key]

    def ramp_of(name, hot):
        if name not in ramps:
            raise ArtError(f"ramp '{name}' is not in the palette")
        r = ramps[name]
        # Heat, frame by frame: 1 = the light step glows, 2 = the whole form takes the heat ramp.
        if hot and heat == 1:
            return r[:-1] + [ramps["heat"][-1]]
        if hot and heat >= 2:
            return ramps["heat"]
        return r

    order = sorted(parts.items(), key=lambda kv: (kv[1].get("z", 0), kv[0]))
    for name, p in order:
        x, y, pw, ph = p["rect"]
        hot = bool(p.get("heats", False))
        r = ramp_of(p["ramp"], hot)
        if p.get("recoils"):
            x -= recoil
        sh = p["shape"]
        if sh == "box":
            draw_box(cv, x, y, pw, ph, r)
        elif sh == "band":
            draw_band(cv, x, y, pw, ph, r)
        elif sh == "drum":
            draw_drum(cv, x, y, pw, ph, r)
        elif sh == "post":
            draw_post(cv, x, y, pw, ph, r)
        elif sh == "barrel":
            # A barrel cluster turns: the lit barrel moves down one place per spin step.
            count = p.get("count", 1)
            lit_at = spin % max(1, count)
            for b in range(count):
                draw_barrel(cv, x, y + ph - 2 - 2 * b, pw, r, lit=(b == lit_at))
        elif sh == "tracer":
            draw_tracer(cv, x, y, pw, ramps, p["ramp"], trail)
        elif sh == "spark" and spark:
            draw_spark(cv, x, y, ramps, p["ramp"], spark)
    if flash and emit_name:
        e = emits.get(emit_name)
        if e is None:
            raise ArtError(f"[sequence.{seq}] emits '{emit_name}' with no [emit.{emit_name}]")
        part = parts.get(e["part"])
        if part is None:
            raise ArtError(f"[emit.{emit_name}] part '{e['part']}' is not drawn")
        px, py = part["rect"][0] - (recoil if part.get("recoils") else 0), part["rect"][1]
        draw_flash(cv, px + e["at"][0], py + e["at"][1], ramps["flash"], flash)
    # Smoke off the housing vent (overheat) and off the hot barrel tip (after a burst).
    for stage, point, what in ((puff, "vent", "puff"), (smoke, "muzzle_l", "smoke")):
        if not stage:
            continue
        e = emits.get(point)
        if e is None:
            raise ArtError(f"{what} needs [emit.{point}]")
        part = parts[e["part"]]
        draw_puff(cv, part["rect"][0] + e["at"][0], part["rect"][1] + e["at"][1], ramps["smoke"], stage)
    return cv


def render_sheet(spec_path, palette_path=PALETTE):
    s, canvas, seqs, parts = load_spec(spec_path)
    ramps = load_palette(palette_path)
    w, h = canvas
    cols = max(len(q["keys"]) for q in seqs.values())
    W, H = cols * (w + 1) + 1, len(seqs) * (h + 1) + 1
    img = Image.new("RGBA", (W, H), CLEAR)
    pix = img.load()
    cells = {}
    for row, (name, q) in enumerate(seqs.items()):
        for k in range(len(q["keys"])):
            cv = render_key(s, canvas, parts, ramps, name, k)
            x0, y0 = 1 + k * (w + 1), 1 + row * (h + 1)
            for yy, line in enumerate(cv.rows_top_first()):
                for xx, c in enumerate(line):
                    pix[x0 + xx, y0 + yy] = c
            cells[(name, k)] = cv
    return img, cells, ramps


def png_bytes(img):
    buf = io.BytesIO()
    img.save(buf, format="PNG", optimize=False, compress_level=9)
    return buf.getvalue()


def check(img, ramps):
    """The art rules a sheet must pass: binary alpha, palette colours only."""
    allowed = {c for r in ramps.values() for c in r}
    bad = set()
    for c in (img.get_flattened_data() if hasattr(img, "get_flattened_data") else img.getdata()):
        if c[3] not in (0, 255):
            raise ArtError(f"partial alpha {c}")
        if c[3] == 255 and c not in allowed:
            bad.add(c)
    if bad:
        raise ArtError(f"off-palette colours: {sorted(bad)[:5]}")


def default_out(spec_path):
    src = os.path.dirname(os.path.abspath(spec_path))
    pack = os.path.dirname(src)
    asset = os.path.splitext(os.path.basename(spec_path))[0]
    return os.path.join(pack, "sprites", asset + ".png")


def generate(spec_path, out=None, palette_path=PALETTE):
    img, _, ramps = render_sheet(spec_path, palette_path)
    check(img, ramps)
    out = out or default_out(spec_path)
    os.makedirs(os.path.dirname(out), exist_ok=True)
    data = png_bytes(img)
    with open(out, "wb") as f:
        f.write(data)
    return out, img.size, hashlib.sha256(data).hexdigest()


def self_test():
    spec = os.path.join(ROOT, "packs", "steeds-extra", "src", "chaingun_weapon.toml")
    with tempfile.TemporaryDirectory() as td:
        a, size, h1 = generate(spec, os.path.join(td, "a.png"))
        b, _, h2 = generate(spec, os.path.join(td, "b.png"))
        assert h1 == h2, "same spec, same bytes"
        img = Image.open(a)
        assert img.mode == "RGBA"
        check(img.convert("RGBA"), load_palette())
        s, canvas, seqs, _ = load_spec(spec)
        cols = max(len(q["keys"]) for q in seqs.values())
        assert size == (cols * (canvas[0] + 1) + 1, len(seqs) * (canvas[1] + 1) + 1), size
        # gutters are clear
        px = img.load()
        assert all(px[x, 0][3] == 0 for x in range(size[0]))
        assert all(px[0, y][3] == 0 for y in range(size[1]))
        # the fire keys that emit differ from rest (flash drawn), rest is not empty
        _, cells, _ = render_sheet(spec)
        rest = cells[("rest", 0)].px
        assert any(c[3] for line in rest for c in line), "rest is empty"
        assert cells[("fire", 0)].px != rest, "fire key 0 shows no flash or recoil"
        # the bullet and its impact render, every key differs from the one before and fits
        for asset in ("chaingun_bullet", "chaingun_impact"):
            path = os.path.join(ROOT, "packs", "steeds-extra", "src", asset + ".toml")
            _, _, d1 = generate(path, os.path.join(td, asset + ".png"))
            _, _, d2 = generate(path, os.path.join(td, asset + "2.png"))
            assert d1 == d2, asset
            _, cs, _ = render_sheet(path)
            keys = [c.px for c in cs.values()]
            assert all(any(c[3] for line in k for c in line) for k in keys), f"{asset}: an empty key"
            assert all(a != b for a, b in zip(keys, keys[1:])), f"{asset}: two equal keys in a row"
        # an off-palette colour is refused
        bad = Image.new("RGBA", (1, 1), (1, 2, 3, 255))
        try:
            check(bad, load_palette())
            raise AssertionError("off-palette colour passed")
        except ArtError:
            pass
        # the pack validator accepts the rendered sheet
        sys.path.insert(0, os.path.join(ROOT, "tools"))
        import validate_packs  # noqa: E402
        w, h, ctype, depth, _ = validate_packs.read_png(a)
        assert (w, h, ctype, depth) == (size[0], size[1], 6, 8), (w, h, ctype, depth)
    print("gen_art self-test: ok")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("spec", nargs="?")
    ap.add_argument("-o", "--out")
    ap.add_argument("--palette", default=PALETTE)
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        self_test()
        return 0
    if not a.spec:
        ap.error("give a spec or --self-test")
    out, size, digest = generate(a.spec, a.out, a.palette)
    print(f"{out}: {size[0]}x{size[1]} sha256 {digest}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
