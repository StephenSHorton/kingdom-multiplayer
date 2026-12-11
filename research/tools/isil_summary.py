"""Compact summary of ISIL method bodies: calls, field accesses, int compares, strings.
python -I isil_summary.py <isil-annotated type file> <method-name regex> [--full]"""
import sys, re
path, pat = sys.argv[1], re.compile(sys.argv[2])
full = '--full' in sys.argv
txt = open(path, encoding='utf-8', errors='replace').read()
blocks = re.split(r'(?m)^(?=Method: )', txt)
for b in blocks:
    if not b.startswith('Method: '): continue
    head = b.split('\n', 1)[0]
    if not pat.search(head): continue
    print('==', head)
    isil = b.split('\nISIL:', 1)[1] if '\nISIL:' in b else ''
    dis = b.split('\nISIL:', 1)[0]
    out = []
    for l in isil.splitlines():
        l = l.strip()
        if not l or l.endswith('Nop') or re.match(r'^\d+ (Jump|Nop)', l): continue
        if full: out.append(l); continue
        m = re.match(r'^\d+ (\w+) (.*)$', l)
        if not m: continue
        op, rest = m.groups()
        if op == 'Call':
            t = rest.split(',')[0]
            if 'il2cpp_codegen' in t or t.startswith('180005A'): continue
            out.append('CALL ' + t)
        elif op in ('CheckEqual', 'CheckNotEqual', 'Compare', 'CheckLessThan','CheckGreater','CheckLessOrEqual','CheckGreaterOrEqual') :
            if re.search(r', -?(0x)?[0-9A-Fa-f]+$', rest): out.append('CMP ' + rest)
        elif 'this.' in rest or '"' in rest or re.search(r'\w+\.\w+ \(', rest):
            if 'Move' in op: out.append('MOV ' + rest)
    # unresolved calls in disassembly
    for l in dis.splitlines():
        if 'call ' in l and ('usym' in l or 'methodDefinition' in l) and 'Method not found' not in l:
            pass
    for l in dis.splitlines():
        if re.search(r'call 0000000\w+h\s*;\s*usym', l): out.append('DCALL ' + l.split(';',1)[1].strip())
    prev = None
    for o in out:
        if o != prev: print('  ' + o)
        prev = o
