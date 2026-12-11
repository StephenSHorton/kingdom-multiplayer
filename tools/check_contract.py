"""Offline check of crates/kmp-loader/data/contract.txt against the local dump (dump/ is gitignored).

Usage: python -I tools/check_contract.py
Exit 1 if a required entry is missing; warns when name+param count is ambiguous (overloads),
because il2cpp_class_get_method_from_name returns the first match.
"""
import pathlib, re, sys, collections

root = pathlib.Path(__file__).resolve().parent.parent
contract = root / 'crates' / 'kmp-loader' / 'data' / 'contract.txt'
import os
# KMP_DUMP: a dump/ folder elsewhere (a git worktree has none of its own).
dump = pathlib.Path(os.environ['KMP_DUMP']) if os.environ.get('KMP_DUMP') else root / 'dump'
methods_tsv = dump / 'index' / 'methods.tsv'
ilspy = dump / 'ilspy-cs'

def argc(sig):
    inner = sig[sig.index('(') + 1:sig.rindex(')')].strip()
    if not inner:
        return 0
    depth, n = 0, 1
    for ch in inner:
        if ch == '[': depth += 1
        elif ch == ']': depth -= 1
        elif ch == ',' and depth == 0: n += 1
    return n

def mname(sig):
    head = sig[:sig.index('(')]
    return head.split(' ')[-1]

# group -> name -> [argc...]
methods = collections.defaultdict(lambda: collections.defaultdict(list))
with open(methods_tsv, encoding='utf-8') as f:
    next(f)
    for line in f:
        p = line.rstrip('\n').split('\t')
        if len(p) < 5 or p[2] != 'methodDefinitions' or '(' not in p[4]:
            continue
        methods[p[3]][mname(p[4])].append(argc(p[4]))

def class_file(image, ns, cls):
    asm = image[:-4] if image.endswith('.dll') else image
    sub = pathlib.Path(*ns.split('.')) if ns != '-' else pathlib.Path()
    return ilspy / asm / sub / (cls + '.cs')

bad = warn = ok = 0
for ln, raw in enumerate(contract.read_text(encoding='utf-8').splitlines(), 1):
    line = raw.split('#', 1)[0].strip()
    if not line:
        continue
    t = line.split()
    kind, req, image, ns, cls = t[:5]
    group = image + '/' + ('' if ns == '-' else ns.replace('.', '/') + '/') + cls
    label = ' '.join(t)
    found, note = False, ''
    if kind == 'class':
        found = class_file(image, ns, cls).exists() or group in methods
    elif kind == 'method':
        name, n = t[5], int(t[6])
        counts = methods.get(group, {}).get(name, [])
        found = n in counts
        if counts.count(n) > 1:
            note = f'AMBIGUOUS: {counts.count(n)} overloads with {n} params'
    elif kind == 'field':
        cf = class_file(image, ns, cls)
        if cf.exists():
            found = re.search(r'^\s*(public|private|protected|internal)[^(=]*\b' + re.escape(t[5]) + r'\s*(;|=)', cf.read_text(encoding='utf-8', errors='replace'), re.M) is not None
    else:
        note = 'unknown kind'
    if not found:
        print(('MISSING ' if req == 'req' else 'missing(opt) ') + label)
        bad += req == 'req'
    elif note:
        print('WARN ' + label + ' -- ' + note); warn += 1
    else:
        ok += 1
print(f'contract: {ok} ok, {warn} warnings, {bad} required missing')
sys.exit(1 if bad else 0)
