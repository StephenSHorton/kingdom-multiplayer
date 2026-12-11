"""Find direct callers of functions in GameAssembly.dll by scanning executable sections.

Usage: python -I research/tools/find_callers.py <GameAssembly.dll> <dump/index> <rva> [<rva> ...]

Scans every executable section for `E8 rel32` (call) and `E9 rel32` (jmp) whose target is one of
the given RVAs, and also for 8-byte absolute pointers (VA) to them anywhere in the file (method
pointer tables, MethodInfo). Each hit is named with the containing usym function
(index/usym_funcs.tsv). Disassembly-free, so false positives are possible (an E8 byte inside
another instruction): a hit is a lead, check it in the annotated ISIL / raw bytes.
"""
import bisect
import os
import struct
import sys

BASE = 0x180000000


def sections(pe):
    off = struct.unpack_from("<I", pe, 0x3C)[0]
    nsec = struct.unpack_from("<H", pe, off + 6)[0]
    opt = struct.unpack_from("<H", pe, off + 20)[0]
    st = off + 24 + opt
    out = []
    for i in range(nsec):
        s = st + 40 * i
        name = pe[s:s + 8].rstrip(b"\0").decode("ascii", "replace")
        vsize, va, rsize, raw = struct.unpack_from("<IIII", pe, s + 8)
        ch = struct.unpack_from("<I", pe, s + 36)[0]
        out.append((name, va, vsize, raw, rsize, ch))
    return out


def load_usym(index):
    rows = []
    p = os.path.join(index, "usym_funcs.tsv")
    with open(p, encoding="utf-8", errors="replace") as f:
        next(f)
        for line in f:
            c = line.rstrip("\n").split("\t")
            try:
                a, b = int(c[0], 16), int(c[1], 16)
            except (ValueError, IndexError):
                continue
            name = c[7] or c[6] or "?"
            rows.append((a, b, name, c[4]))
    rows.sort()
    return rows


def name_of(rows, starts, rva):
    i = bisect.bisect_right(starts, rva) - 1
    if i >= 0 and rows[i][0] <= rva < rows[i][1]:
        return f"{rows[i][2]} (line {rows[i][3]}) +0x{rva - rows[i][0]:X}"
    return "?"


def main():
    if len(sys.argv) < 4:
        print(__doc__)
        return 2
    dll, index = sys.argv[1], sys.argv[2]
    targets = {int(x, 16) for x in sys.argv[3:]}
    pe = open(dll, "rb").read()
    rows = load_usym(index)
    starts = [r[0] for r in rows]
    secs = sections(pe)
    for name, va, vsize, raw, rsize, ch in secs:
        if not ch & 0x20000000:
            continue
        data = pe[raw:raw + min(vsize, rsize)]
        i = data.find(b"\xE8")
        n = len(data) - 5
        while 0 <= i <= n:
            rel = struct.unpack_from("<i", data, i + 1)[0]
            src = va + i
            tgt = src + 5 + rel
            if tgt in targets:
                print(f"call  0x{tgt:X} <- 0x{src:X} {name_of(rows, starts, src)}")
            i = data.find(b"\xE8", i + 1)
        i = data.find(b"\xE9")
        while 0 <= i <= n:
            rel = struct.unpack_from("<i", data, i + 1)[0]
            src = va + i
            tgt = src + 5 + rel
            if tgt in targets:
                print(f"jmp   0x{tgt:X} <- 0x{src:X} {name_of(rows, starts, src)}")
            i = data.find(b"\xE9", i + 1)
    for t in targets:
        needle = struct.pack("<Q", BASE + t)
        j = pe.find(needle)
        while j >= 0:
            sec = next((s for s in secs if s[3] <= j < s[3] + s[4]), None)
            where = f"{sec[0]} rva 0x{sec[1] + j - sec[3]:X}" if sec else f"file 0x{j:X}"
            print(f"ptr   0x{t:X} at {where}")
            j = pe.find(needle, j + 1)
    return 0


if __name__ == "__main__":
    sys.exit(main())
