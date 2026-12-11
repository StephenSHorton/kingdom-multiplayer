"""Disassemble a range of GameAssembly.dll with names (for functions the ISIL dump left out).

Usage: python -I research/tools/disasm.py <GameAssembly.dll> <dump/index> <rva> <length> [--grep REGEX]

Call/jump targets are named from index/methods.tsv (exact) or index/usym_funcs.tsv (containing
function); RIP-relative memory operands from index/globals.tsv and index/strings.tsv.
Needs the `capstone` Python package. Output is for reading only; it holds game code, so write
it under dump/ (gitignored), never into tracked files.
"""
import bisect
import re
import struct
import sys

import capstone

BASE = 0x180000000


def text_map(pe):
    off = struct.unpack_from("<I", pe, 0x3C)[0]
    nsec = struct.unpack_from("<H", pe, off + 6)[0]
    opt = struct.unpack_from("<H", pe, off + 20)[0]
    st = off + 24 + opt
    out = []
    for i in range(nsec):
        s = st + 40 * i
        vsize, va, rsize, raw = struct.unpack_from("<IIII", pe, s + 8)
        out.append((va, vsize, raw, rsize))
    return out


def rva_to_off(secs, rva):
    for va, vsize, raw, rsize in secs:
        if va <= rva < va + max(vsize, rsize):
            return raw + rva - va
    raise SystemExit(f"rva 0x{rva:X} not in a section")


def load_tsv(path, kcol, ncols):
    d = {}
    with open(path, encoding="utf-8", errors="replace") as f:
        next(f)
        for line in f:
            c = line.rstrip("\n").split("\t")
            try:
                k = int(c[kcol], 16)
            except (ValueError, IndexError):
                continue
            name = " ".join(c[i] for i in ncols if i < len(c) and c[i])
            d.setdefault(k, name[:160])
    return d


def main():
    a = sys.argv[1:]
    if len(a) < 4:
        print(__doc__)
        return 2
    dll, index, rva, length = a[0], a[1], int(a[2], 16), int(a[3], 16)
    pat = re.compile(a[a.index("--grep") + 1]) if "--grep" in a else None
    pe = open(dll, "rb").read()
    secs = text_map(pe)
    meth = load_tsv(f"{index}/methods.tsv", 1, [3, 4])
    glob = load_tsv(f"{index}/globals.tsv", 1, [2, 4])
    strs = load_tsv(f"{index}/strings.tsv", 1, [3])
    us = []
    with open(f"{index}/usym_funcs.tsv", encoding="utf-8", errors="replace") as f:
        next(f)
        for line in f:
            c = line.rstrip("\n").split("\t")
            try:
                us.append((int(c[0], 16), int(c[1], 16), (c[7] or c[6]).split(" | ")[0][:120], c[4]))
            except (ValueError, IndexError):
                pass
    us.sort()
    starts = [u[0] for u in us]

    def name(t):
        if t in meth:
            return meth[t]
        i = bisect.bisect_right(starts, t) - 1
        if i >= 0 and us[i][0] <= t < us[i][1]:
            return f"usym {us[i][2]} +0x{t - us[i][0]:X}"
        return None

    off = rva_to_off(secs, rva)
    md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
    md.detail = False
    for ins in md.disasm(pe[off:off + length], rva):
        note = ""
        m = re.search(r"0x([0-9a-f]+)$", ins.op_str)
        if ins.mnemonic in ("call", "jmp") and m:
            n = name(int(m.group(1), 16))
            if n:
                note = n
        m2 = re.search(r"\[rip ([+-]) 0x([0-9a-f]+)\]", ins.op_str)
        if m2:
            disp = int(m2.group(2), 16) * (1 if m2.group(1) == "+" else -1)
            t = ins.address + ins.size + disp
            n = glob.get(t) or (("str " + strs[t]) if t in strs else None)
            note = n or f"rva 0x{t:X}"
        line = f"{ins.address:09X}  {ins.mnemonic:6} {ins.op_str}" + (f"    ; {note}" if note else "")
        if pat is None or pat.search(line):
            print(line)
    return 0


if __name__ == "__main__":
    sys.exit(main())
