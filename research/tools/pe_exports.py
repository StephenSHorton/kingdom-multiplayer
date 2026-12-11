"""List PE export names of a DLL (read-only). Usage: python -I pe_exports.py <dll> [filter]"""
import struct, sys
def exports(path):
    with open(path, 'rb') as f:
        d = f.read(4096)
        pe = struct.unpack_from('<I', d, 0x3c)[0]
        nsec = struct.unpack_from('<H', d, pe + 6)[0]
        optsz = struct.unpack_from('<H', d, pe + 20)[0]
        opt = pe + 24
        magic = struct.unpack_from('<H', d, opt)[0]
        dd = opt + (112 if magic == 0x20b else 96)
        exp_rva, exp_sz = struct.unpack_from('<II', d, dd)
        secs = []
        so = opt + optsz
        for i in range(nsec):
            name, vsz, va, rsz, rptr = struct.unpack_from('<8sIIII', d, so + i * 40)
            secs.append((va, max(vsz, rsz), rptr, name.rstrip(b'\0').decode()))
        def r2o(rva):
            for va, sz, rp, _ in secs:
                if va <= rva < va + sz:
                    return rva - va + rp
            raise ValueError(hex(rva))
        def rd(rva, n):
            f.seek(r2o(rva)); return f.read(n)
        hdr = rd(exp_rva, 40)
        nfun, nnames, afun, anames, aords = struct.unpack_from('<IIIII', hdr, 20)
        funcs = struct.unpack('<%dI' % nfun, rd(afun, 4 * nfun))
        names = struct.unpack('<%dI' % nnames, rd(anames, 4 * nnames))
        ords = struct.unpack('<%dH' % nnames, rd(aords, 2 * nnames))
        out = []
        for nr, o in zip(names, ords):
            s = rd(nr, 256).split(b'\0')[0].decode('ascii', 'replace')
            out.append((s, funcs[o]))
        return out, secs
if __name__ == '__main__':
    ex, secs = exports(sys.argv[1])
    flt = sys.argv[2] if len(sys.argv) > 2 else ''
    print('# sections:', [(n, hex(va)) for va, _, _, n in secs])
    print('# total exports:', len(ex))
    for n, rva in sorted(ex):
        if flt in n:
            print('%s\t0x%x' % (n, rva))
