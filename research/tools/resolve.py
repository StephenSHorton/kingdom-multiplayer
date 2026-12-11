"""Resolve GameAssembly addresses to names using dump/index/*.tsv.
  python -I resolve.py <indexdir> 0x181DB44F0 1DB44F0 ...      (VA or RVA; RVA if < 0x180000000)
  python -I resolve.py <indexdir> --annotate <in_dir> <out_dir> (copy text files, appending '  ; name' to lines with addresses)
Order: exact method/api/export -> exact global (TypeInfo/MethodInfo/StringLiteral ptr) -> usym function (method index, file:line, name of the metadata method with that index)."""
import sys, os, re, bisect
BASE = 0x180000000
idx = sys.argv[1]
def load(name):
    with open(os.path.join(idx, name), encoding='utf-8') as f:
        next(f)
        for l in f:
            yield l.rstrip('\n').split('\t')
exact = {}
for p in load('methods.tsv'):
    r = int(p[1], 16)
    if r not in exact:
        exact[r] = '%s %s::%s' % (p[2][:-1] if p[2].endswith('s') else p[2], p[3].split('/')[-1] if p[3] else '', p[4] or p[5])
for p in load('strings.tsv'):
    exact.setdefault(int(p[1], 16), 'StringLiteral "%s"' % p[3][:120])
for p in load('globals.tsv'):
    exact.setdefault(int(p[1], 16), '%s %s' % (p[2], p[4] or p[3]))
ranges = []
for p in load('usym_funcs.tsv'):
    ranges.append((int(p[0], 16), int(p[1], 16), p[3].rsplit('/', 1)[-1], p[4], p[7].split(' | ')[0] if p[7] else '', p[2]))
starts = [r[0] for r in ranges]
def resolve(a):
    r = a - BASE if a >= BASE else a
    if r in exact: return exact[r]
    i = bisect.bisect_right(starts, r) - 1
    if i >= 0:
        s, e, fn, ln, nm, mi = ranges[i]
        if r < e:
            tag = '' if r == s else '+0x%X' % (r - s)
            return 'usym[%s] %s:%s%s%s' % (mi, fn, ln, (' = ' + nm) if nm else '', tag)
    return None
HEX = re.compile(r'\b(?:0x)?(0*1[89][0-9A-Fa-f]{7})h?\b')
if len(sys.argv) > 2 and sys.argv[2] == '--annotate':
    src, dst = sys.argv[3], sys.argv[4]
    n = 0
    for root, _, files in os.walk(src):
        for fn in files:
            ip = os.path.join(root, fn); op = os.path.join(dst, os.path.relpath(ip, src))
            os.makedirs(os.path.dirname(op), exist_ok=True)
            with open(ip, encoding='utf-8', errors='replace') as f, open(op, 'w', encoding='utf-8', newline='\n') as o:
                for line in f:
                    line = line.rstrip('\n'); notes = []
                    for m in HEX.finditer(line):
                        v = int(m.group(1), 16)
                        if 0x180000000 <= v < 0x190000000:
                            x = resolve(v)
                            if x and x not in notes: notes.append(x)
                    o.write(line + ('    ; ' + ' ; '.join(notes) if notes else '') + '\n')
            n += 1
    print('annotated', n, 'files')
else:
    for a in sys.argv[2:]:
        v = int(a, 16)
        print('%s\t%s' % (a, resolve(v)))
