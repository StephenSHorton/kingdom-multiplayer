"""Write an empty frame-sheet template PNG sized from a frame map (docs/design/PACKS.md section 5).

Input is either a frame map (a [frame_map] table: canvas, pivot and one row per state with its
number of drawings, e.g. tools/frame_maps/warhorse.toml) or a Mint spec source from a pack's
src/ (one row per [sequence.<state>], one cell per key, canvas and pivot from [asset]).

Layout: rows in file order, one cell per drawing, each cell the canvas size, transparent, with a
1 px opaque grey gutter around every cell and a single magenta pixel on each cell's pivot (+y up
from the cell's bottom-left). The output is a guide, never art: it is not committed (decision 22)
and must not be shipped. Same input, same bytes.

    python -I tools/gen_steed_sheet.py INPUT.toml -o OUT.png
    python -I tools/gen_steed_sheet.py --self-test

Standard library only (PNG written with zlib).
"""
import argparse
import os
import struct
import sys
import tempfile
import tomllib
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
GUTTER = (128, 128, 128, 255)
PIVOT = (255, 0, 255, 255)
CLEAR = (0, 0, 0, 0)
MAX_SIDE = 4096


class MapError(ValueError):
    pass


def _pair(v, what, positive):
    if not (isinstance(v, list) and len(v) == 2 and all(isinstance(x, int) and not isinstance(x, bool) for x in v)):
        raise MapError(f"{what} must be two whole numbers")
    if positive and min(v) <= 0:
        raise MapError(f"{what} must be positive")
    return v


def frame_map(data):
    """Returns (name, canvas [w, h], pivot [x, y], rows [(state, cells)]) from either input form."""
    if "frame_map" in data:
        fm = data["frame_map"]
        rows = fm.get("rows")
        if not isinstance(rows, dict) or not rows:
            raise MapError("[frame_map.rows] needs at least one state = drawings")
        out = []
        for state, n in rows.items():
            if not isinstance(n, int) or isinstance(n, bool) or n <= 0:
                raise MapError(f"[frame_map.rows] {state} must be a positive whole number")
            out.append((state, n))
        name = fm.get("name", "frame_map")
        canvas = _pair(fm.get("canvas"), "[frame_map] canvas", True)
        pivot = _pair(fm.get("pivot"), "[frame_map] pivot", False)
    elif "asset" in data and "sequence" in data:
        a, seqs = data["asset"], data["sequence"]
        if not isinstance(seqs, dict) or not seqs:
            raise MapError("needs at least one [sequence.<state>]")
        out = []
        for state, sq in seqs.items():
            keys = sq.get("keys") if isinstance(sq, dict) else None
            if not isinstance(keys, list) or not keys:
                raise MapError(f"[sequence.{state}] keys must be a non-empty list")
            out.append((state, len(keys)))
        name = a.get("id", "asset")
        canvas = _pair(a.get("canvas"), "[asset] canvas", True)
        pivot = _pair(a.get("pivot"), "[asset] pivot", False)
    else:
        raise MapError("input needs a [frame_map] table, or [asset] with [sequence.<state>] tables")
    if not (0 <= pivot[0] < canvas[0] and 0 <= pivot[1] < canvas[1]):
        raise MapError("pivot must lie inside the canvas")
    return name, canvas, pivot, out


def layout(canvas, rows):
    cw, ch = canvas
    cols = max(n for _, n in rows)
    w, h = cols * (cw + 1) + 1, len(rows) * (ch + 1) + 1
    if w > MAX_SIDE or h > MAX_SIDE:
        raise MapError(f"sheet {w}x{h} is larger than {MAX_SIDE} px")
    return w, h


def render(canvas, pivot, rows):
    cw, ch = canvas
    w, h = layout(canvas, rows)
    cols = max(m for _, m in rows)
    px = [[CLEAR] * w for _ in range(h)]
    for r, (_, n) in enumerate(rows):
        top = r * (ch + 1)
        for x in range(w):
            px[top][x] = GUTTER
            px[top + ch + 1][x] = GUTTER
        # every column line, including the right edge, also in rows shorter than the widest
        for c in range(cols + 1):
            for y in range(top, top + ch + 2):
                px[y][c * (cw + 1)] = GUTTER
        # cells past this row's count are gutter-filled, so empty slots read as "no drawing"
        for c in range(n, cols):
            for y in range(top + 1, top + ch + 1):
                for x in range(c * (cw + 1) + 1, (c + 1) * (cw + 1)):
                    px[y][x] = GUTTER
        for c in range(n):
            left = c * (cw + 1) + 1
            px[top + ch - pivot[1]][left + pivot[0]] = PIVOT
    return w, h, px


def encode_png(w, h, px):
    raw = b"".join(b"\x00" + bytes(v for p in row for v in p) for row in px)

    def chunk(t, b):
        return struct.pack(">I", len(b)) + t + b + struct.pack(">I", zlib.crc32(t + b))
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9))
            + chunk(b"IEND", b""))


def decode_png(data):
    """Reads back what encode_png writes (filter 0, RGBA8); used by the self-test."""
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    pos, idat, w, h = 8, b"", None, None
    while pos < len(data):
        n, typ = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + n]
        assert zlib.crc32(typ + body) == struct.unpack(">I", data[pos + 8 + n:pos + 12 + n])[0]
        if typ == b"IHDR":
            w, h = struct.unpack(">II", body[:8])
        elif typ == b"IDAT":
            idat += body
        pos += 12 + n
    raw = zlib.decompress(idat)
    stride = w * 4 + 1
    return w, h, [[tuple(raw[y * stride + 1 + x * 4:y * stride + 5 + x * 4]) for x in range(w)] for y in range(h)]


def generate(src, out):
    with open(src, "rb") as f:
        data = tomllib.load(f)
    name, canvas, pivot, rows = frame_map(data)
    w, h, px = render(canvas, pivot, rows)
    png = encode_png(w, h, px)
    with open(out, "wb") as f:
        f.write(png)
    return name, canvas, rows, (w, h)


def self_test():
    checks = []

    def check(label, cond):
        checks.append(cond)
        if not cond:
            print(f"  FAIL {label}")

    warhorse = os.path.join(ROOT, "tools", "frame_maps", "warhorse.toml")
    spec = os.path.join(ROOT, "packs", "steeds-extra", "src", "chaingun_weapon.toml")
    with tempfile.TemporaryDirectory(prefix="kmp-sheet-") as tmp:
        a, b = os.path.join(tmp, "a.png"), os.path.join(tmp, "b.png")
        _, canvas, rows, size = generate(warhorse, a)
        check("warhorse size", size == (15 * 65 + 1, 5 * 65 + 1))
        generate(warhorse, b)
        with open(a, "rb") as f1, open(b, "rb") as f2:
            da = f1.read()
            check("deterministic bytes", da == f2.read())
        w, h, px = decode_png(da)
        check("decoded size", (w, h) == size)
        check("binary alpha only", all(p[3] in (0, 255) for row in px for p in row))
        check("corner is gutter", px[0][0] == GUTTER)
        check("cell interior clear", px[1][1] == CLEAR)
        check("pivot on cell bottom centre", px[64][1 + 32] == PIVOT)
        pivots = sum(1 for row in px for p in row if p == PIVOT)
        check("one pivot per drawing", pivots == 15 + 8 + 14 + 12 + 13)
        # walk has 8 drawings: cell 9 of row 2 is filled with gutter (no drawing)
        check("unused slot filled", px[65 + 10][8 * 65 + 10] == GUTTER)
        # every cell has a full gutter ring: the whole right edge and every column line are
        # opaque in every row, including rows shorter than the widest (walk has 8 of 15)
        check("right edge gutter in every row", all(px[y][w - 1] == GUTTER for y in range(h)))
        check("column lines in short rows",
              all(px[y][c * 65] == GUTTER for y in range(h) for c in range(16)))
        _, canvas, rows, size = generate(spec, a)
        check("spec rows from sequences", [n for _, n in rows] == [1, 4, 4, 4, 2])
        check("spec size", size == (4 * 33 + 1, 5 * 33 + 1))
        for bad, frag in ((b"[frame_map]\ncanvas = [64, 64]\npivot = [32, 0]\n", "rows"),
                          (b"[frame_map]\ncanvas = [64, 64]\npivot = [64, 0]\n[frame_map.rows]\nidle = 1\n", "pivot"),
                          (b"[frame_map]\ncanvas = [0, 64]\npivot = [0, 0]\n[frame_map.rows]\nidle = 1\n", "positive"),
                          (b"[frame_map]\ncanvas = [64, 64]\npivot = [1, 0]\n[frame_map.rows]\nidle = 0\n", "positive"),
                          (b"[other]\nx = 1\n", "needs")):
            p = os.path.join(tmp, "bad.toml")
            with open(p, "wb") as f:
                f.write(bad)
            try:
                generate(p, a)
                check(f"refuses {frag}", False)
            except MapError as e:
                check(f"refuses {frag}", frag in str(e))
    print(f"self-test: {sum(checks)}/{len(checks)} passed")
    return 0 if all(checks) else 1


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("input", nargs="?")
    ap.add_argument("-o", "--out")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args(argv)
    if a.self_test:
        return self_test()
    if not a.input or not a.out:
        ap.error("INPUT and -o OUT are required")
    try:
        name, canvas, rows, (w, h) = generate(a.input, a.out)
    except (OSError, tomllib.TOMLDecodeError, MapError) as e:
        print(f"error: {e}")
        return 1
    print(f"{name}: {w}x{h} px, cell {canvas[0]}x{canvas[1]}, "
          + ", ".join(f"{s} {n}" for s, n in rows) + f" -> {a.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
