"""Parse il2cpp.usym (Unity 'sym-' v2) and join with methods.tsv.
Usage: python -I usym_index.py <il2cpp.usym> <methods.tsv> <outdir>
Layout (observed): header {char[4] 'sym-'; u32 version=2; u32 lineCount; u32 idStr; u32 osStr; u32 archStr}
then lineCount x {u64 rva; u32 methodIndex; u32 fileStr; u32 line; i32 parent} (24 bytes, sorted by rva; parent always -1 here),
then a NUL-separated string table. methodIndex 0xFFFFFFFF = gap between functions.
methodIndex = global metadata method-definition index (Assembly-CSharp: index = token row - 1, e.g. Player.Start 0x06003371 -> 13168).
CAUTION (verified on Player.Start): the FIRST record of a function (prologue) carries the PREVIOUS method's index/line.
So a function's identity = the dominant index of its records excluding the first one.
Writes usym_funcs.tsv: one row per gap-delimited function:
rva_start rva_end method_index file first_line last_line named_at_start(metadata) name_for_index other_indexes"""
import struct, sys, os, collections
d = open(sys.argv[1], 'rb').read()
magic, ver, cnt, ids, oss, arch = struct.unpack_from('<4sIIIII', d, 0)
assert magic == b'sym-' and ver == 2, (magic, ver)
strtab = d[0x18 + cnt * 24:]
cache = {}
def S(o):
    if o == 0xFFFFFFFF or o >= len(strtab): return ''
    if o not in cache: cache[o] = strtab[o:strtab.index(b'\0', o)].decode('utf-8', 'replace')
    return cache[o]
funcs, cur = [], []
for i in range(cnt):
    rec = struct.unpack_from('<QIIIi', d, 0x18 + i * 24)
    if rec[1] == 0xFFFFFFFF:
        if cur: funcs.append((cur, rec[0]))
        cur = []
    else:
        cur.append(rec)
if cur: funcs.append((cur, cur[-1][0] + 1))
named = {}
for l in open(sys.argv[2], encoding='utf-8'):
    p = l.rstrip('\n').split('\t')
    if p[2] in ('methodDefinitions', 'constructedGenericMethods'):
        named.setdefault(int(p[1], 16), []).append(p[3].split('/')[-1] + '::' + p[4])
rows = []
idx_names = collections.defaultdict(set)
for recs, end in funcs:
    body = recs[1:] or recs
    c = collections.Counter(r[1] for r in body)
    mi = c.most_common(1)[0][0]
    mr = [r for r in body if r[1] == mi]
    others = sorted(set(r[1] for r in recs) - {mi})
    rows.append((recs[0][0], end, mi, S(mr[0][2]), min(r[3] for r in mr), max(r[3] for r in mr), others))
    if recs[0][0] in named and len(named[recs[0][0]]) == 1:
        idx_names[mi].add(named[recs[0][0]][0])
os.makedirs(sys.argv[3], exist_ok=True)
with open(os.path.join(sys.argv[3], 'usym_funcs.tsv'), 'w', encoding='utf-8', newline='\n') as f:
    f.write('rva_start\trva_end\tmethod_index\tfile\tfirst_line\tlast_line\tnamed_at_start\tname_for_index\tother_indexes\n')
    for a, e, mi, fn, l1, l2, oth in rows:
        f.write('0x%X\t0x%X\t%d\t%s\t%d\t%d\t%s\t%s\t%s\n' % (a, e, mi, fn, l1, l2, ' | '.join(named.get(a, [])), ' | '.join(sorted(idx_names.get(mi, ())))[:300], ','.join(map(str, oth[:20]))))
print('id=%s os=%s arch=%s lines=%d functions=%d indexes_with_name=%d' % (S(ids), S(oss), S(arch), cnt, len(rows), len(idx_names)))
