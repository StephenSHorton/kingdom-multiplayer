"""Compare two local dumps (research/DUMP.md layout) of two game builds. Read-only; prints identifiers only.

Usage: python -I build_diff.py <old_dump> <new_dump> <contract.txt> [--focus Class,Class,...]

Reports:
  1. diffable-cs files added/removed/changed (all 107 assemblies), with member-level changes after
     masking compiler-generated numbering (d__N, b__N, DisplayClassN, <>9__N).
  2. Game-assembly method bodies (cpp2il-isil-annotated) whose code changed, addresses, usym indexes
     and source line numbers masked. A body that only moved is not listed.
  3. For every contract class: changed/added/removed methods and field offset changes.
  4. Methods named in --focus classes (default: network, player, kingdom, steed, boat, wave) that changed.
"""
import os, re, sys, collections

old, new, contract = sys.argv[1], sys.argv[2], sys.argv[3]
focus_arg = None
if '--focus' in sys.argv:
    focus_arg = sys.argv[sys.argv.index('--focus') + 1].split(',')

GEN = re.compile(r'((?:d__|b__|DisplayClass|<>9__|__)\d+)(_\d+)?')
def mask_gen(s):
    return re.sub(r'(d__|b__|DisplayClass|<>9__)\d+(_\d+)?', r'\1N', s)

def files(root):
    out = {}
    for r, _, fs in os.walk(root):
        for f in fs:
            p = os.path.join(r, f)
            out[os.path.relpath(p, root).replace('\\', '/')] = p
    return out

def read(p):
    with open(p, encoding='utf-8', errors='replace') as f:
        return f.read()

# ---------------------------------------------------------------- 1. diffable-cs
def diffable(root):
    return files(os.path.join(root, 'cpp2il-diffable-cs', 'DiffableCs'))

def norm_members(text):
    return [mask_gen(l.strip()) for l in text.splitlines() if l.strip() and l.strip() not in ('{', '}')]

do, dn = diffable(old), diffable(new)
print('# 1. diffable-cs')
masked_old = collections.defaultdict(list)
for k in do:
    masked_old[mask_gen(k)].append(k)
masked_new = collections.defaultdict(list)
for k in dn:
    masked_new[mask_gen(k)].append(k)
for k in sorted(set(masked_old) - set(masked_new)):
    print('REMOVED FILE', k)
for k in sorted(set(masked_new) - set(masked_old)):
    print('ADDED FILE', k)
for k in sorted(set(do) & set(dn)):
    a, b = read(do[k]), read(dn[k])
    if a == b:
        continue
    ma, mb = norm_members(a), norm_members(b)
    ca, cb = collections.Counter(ma), collections.Counter(mb)
    rem = list((ca - cb).elements()); add = list((cb - ca).elements())
    print('CHANGED FILE', k, '(only compiler-generated numbering)' if not rem and not add else '')
    for l in rem:
        print('   -', l)
    for l in add:
        print('   +', l)

# ---------------------------------------------------------------- 2. ISIL bodies
ADDR = re.compile(r'\b(?:0x)?0*1[89][0-9A-Fa-f]{7}h?\b')
RVA = re.compile(r'\b(?:0x)?[0-9A-Fa-f]{6,8}h?\b(?=\]|\s*\+|\s*$|h)')
JMP = re.compile(r'\s*j[a-z]+\s')
DEC = re.compile(r'\b6\d{9}\b')  # ISIL prints some addresses in decimal
def dec_addr(m):
    return 'ADDR' if 0x180000000 <= int(m.group(0)) < 0x190000000 else m.group(0)
def norm_body(lines):
    # Disassembly only (the ISIL below it re-derives the same code and adds analysis noise); usym tags
    # dropped (their names for out-of-line targets and line numbers drift between builds), named tags
    # (string literals, TypeInfo/MethodInfo globals, methods) kept.
    out = []
    dis = []
    for l in lines:
        if l.startswith('ISIL:'):
            break
        code, _, tags = l.partition(';')
        keep = [t.strip() for t in tags.split(';') if t.strip() and not t.strip().startswith('usym')] if tags else []
        dis.append(code.rstrip() + ('    ; ' + ' ; '.join(keep) if keep else ''))
    while dis and dis[-1].strip() in ('', 'int 3'):
        dis.pop()
    for l in dis:
        l = ADDR.sub('ADDR', l)
        l = DEC.sub(dec_addr, l)
        l = RVA.sub('RVA', l)  # jump-table and data RVAs
        if JMP.match(l):
            l = l.split(';', 1)[0]  # branch targets: usym tag of a target inside the body is noise
        l = re.sub(r'usym\[\d+\]', 'usym', l)
        l = re.sub(r'\.cs:\d+', '.cs', l)
        l = re.sub(r'\+0x[0-9A-F]+', '+off', l)
        out.append(mask_gen(l))
    return out

def methods_of(path):
    res = collections.OrderedDict(); cur = None; buf = []; seen = collections.Counter()
    for line in read(path).splitlines():
        if line.startswith('Method: '):
            if cur:
                res[cur] = buf
            sig = mask_gen(line[8:].strip()); seen[sig] += 1
            cur = sig if seen[sig] == 1 else f'{sig} #{seen[sig]}'; buf = []
        elif cur:
            buf.append(line)
    if cur:
        res[cur] = buf
    return res

io_, in_ = files(os.path.join(old, 'cpp2il-isil-annotated')), files(os.path.join(new, 'cpp2il-isil-annotated'))
io_m = {mask_gen(k): v for k, v in io_.items()}
in_m = {mask_gen(k): v for k, v in in_.items()}
changed_methods = collections.defaultdict(list)  # type file -> [(status, sig)]
print('\n# 2. method bodies (game assemblies)')
for k in sorted(set(io_m) | set(in_m)):
    if k not in io_m:
        print('NEW TYPE FILE', k); continue
    if k not in in_m:
        print('GONE TYPE FILE', k); continue
    a, b = methods_of(io_m[k]), methods_of(in_m[k])
    for sig in a:
        if sig not in b:
            changed_methods[k].append(('removed', sig))
        elif norm_body(a[sig]) != norm_body(b[sig]):
            changed_methods[k].append(('body', sig))
    for sig in b:
        if sig not in a:
            changed_methods[k].append(('added', sig))
# usym function size + source line span per (type, method name), to tell real edits from dump
# artifacts (Cpp2IL cuts a method's disassembly at a different place in each build).
import bisect
def usym_sizes(root):
    funcs = []
    with open(os.path.join(root, 'index', 'usym_funcs.tsv'), encoding='utf-8') as f:
        next(f)
        for l in f:
            p = l.rstrip('\n').split('\t')
            funcs.append((int(p[0], 16), int(p[1], 16), p[4], p[5]))
    funcs.sort(); starts = [x[0] for x in funcs]
    out = collections.defaultdict(set)
    with open(os.path.join(root, 'index', 'methods.tsv'), encoding='utf-8') as f:
        next(f)
        for l in f:
            p = l.rstrip('\n').split('\t')
            if len(p) < 5 or p[2] != 'methodDefinitions' or '(' not in p[4]:
                continue
            r = int(p[1], 16); i = bisect.bisect_right(starts, r) - 1
            if i >= 0 and funcs[i][0] <= r < funcs[i][1]:
                s0, e0, fl, ll = funcs[i]
                typ = p[3].split('/')[-1]
                name = p[4][:p[4].index('(')].split(' ')[-1]
                out[(typ, name)].add((e0 - s0, r - s0, int(ll) - int(fl)))
    return out
us_o, us_n = usym_sizes(old), usym_sizes(new)
def same_size(k, sig):
    typ = os.path.basename(k)[:-4].replace('_NestedType_', '+')
    name = sig[:sig.index('(')].split(' ')[-1]
    a, b = us_o.get((typ, name)), us_n.get((typ, name))
    return a is not None and a == b
for k in sorted(changed_methods):
    for st, sig in changed_methods[k]:
        tag = '  [usym size+lines equal: likely dump artifact, check by hand]' if st == 'body' and same_size(k, sig) else ''
        print(f'{st.upper():8} {k} :: {sig}{tag}')

# ---------------------------------------------------------------- 3. contract classes
print('\n# 3. contract classes')
classes = collections.OrderedDict()
for raw in read(contract).splitlines():
    t = raw.split('#', 1)[0].split()
    if len(t) >= 5:
        img = t[2][:-4] if t[2].endswith('.dll') else t[2]
        ns = '' if t[3] == '-' else t[3].replace('.', '/') + '/'
        classes[(img, ns + t[4])] = None
FIELD = re.compile(r'^\s*(?:public|private|protected|internal)[^(]*?\b([\w<>]+)\s*(?:=[^;]*)?;\s*//Field offset: (0x[0-9A-F]+)', re.M)
def fields(p):
    return {m.group(1): m.group(2) for m in FIELD.finditer(read(p))} if p else {}
hits = 0
for (img, cls) in classes:
    rel = f'{img}/{cls}.cs'
    fo, fn = fields(do.get(rel)), fields(dn.get(rel))
    notes = []
    if rel not in dn:
        notes.append('class file MISSING in new dump')
    for f in sorted(set(fo) | set(fn)):
        if fo.get(f) != fn.get(f):
            notes.append(f'field {f}: {fo.get(f)} -> {fn.get(f)}')
    isil_key = f'{img}/{cls.split("/")[-1]}.txt'
    for st, sig in changed_methods.get(isil_key, []):
        notes.append(f'method {st}: {sig}')
    if notes:
        hits += 1
        print(f'{img} {cls}:')
        for n in notes:
            print('   ', n)
print(f'contract classes with changes: {hits} of {len(classes)}')

# ---------------------------------------------------------------- 4. focus
print('\n# 4. focus classes (name match)')
pat = re.compile('|'.join(focus_arg) if focus_arg else r'Network|CRPC|RPC|Postbox|Router|Sync|Player|Kingdom|Steed|Boat|Wave|Spawn|Enemy|Game\.txt|Campaign|Crown|Dog|Monarch|Pool|Lobby|Steam', re.I)
for k in sorted(changed_methods):
    if pat.search(k):
        for st, sig in changed_methods[k]:
            print(f'{st.upper():8} {k} :: {sig}')
