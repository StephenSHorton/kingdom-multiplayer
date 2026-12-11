"""Build grep-able TSV address indexes from Il2CppInspectorRedux metadata.json.
Usage: python -I build_index.py <metadata.json> <outdir>
Image base 0x180000000 (RVA = VA - base)."""
import json, sys, os
BASE = 0x180000000
src, out = sys.argv[1], sys.argv[2]
os.makedirs(out, exist_ok=True)
am = json.load(open(src, encoding='utf-8'))['addressMap']
def esc(s):
    return (s or '').replace('\\', '\\\\').replace('\t', '\\t').replace('\r', '\\r').replace('\n', '\\n')
def va(x):
    return int(x, 16)
rows = []
for kind in ('methodDefinitions', 'constructedGenericMethods', 'methodInvokers', 'apis', 'exports'):
    for e in am.get(kind, []):
        v = va(e['virtualAddress'])
        rows.append((v, kind, e.get('group', ''), e.get('dotNetSignature', ''), e.get('signature', e.get('name', ''))))
rows.sort()
with open(os.path.join(out, 'methods.tsv'), 'w', encoding='utf-8', newline='\n') as f:
    f.write('va\trva\tkind\tgroup\tdotnet_signature\tc_signature\n')
    for v, k, g, d, c in rows:
        f.write('0x%X\t0x%X\t%s\t%s\t%s\t%s\n' % (v, v - BASE, k, esc(g), esc(d), esc(c)))
with open(os.path.join(out, 'strings.tsv'), 'w', encoding='utf-8', newline='\n') as f:
    f.write('va\trva\tname\tstring\n')
    for e in sorted(am.get('stringLiterals', []), key=lambda e: va(e['virtualAddress'])):
        v = va(e['virtualAddress'])
        f.write('0x%X\t0x%X\t%s\t%s\n' % (v, v - BASE, e['name'], esc(e.get('string'))))
with open(os.path.join(out, 'globals.tsv'), 'w', encoding='utf-8', newline='\n') as f:
    f.write('va\trva\tkind\tname\tdotnet\textra\n')
    g = []
    for kind in ('typeInfoPointers', 'typeRefPointers', 'methodInfoPointers', 'typeMetadata', 'arrayMetadata', 'fields', 'fieldRvas'):
        for e in am.get(kind, []):
            g.append((va(e['virtualAddress']), kind, e.get('name', ''), e.get('dotNetType', e.get('dotNetSignature', e.get('type', ''))), e.get('methodAddress', e.get('value', ''))))
    for v, k, n, d, x in sorted(g):
        f.write('0x%X\t0x%X\t%s\t%s\t%s\t%s\n' % (v, v - BASE, k, esc(n), esc(d), esc(str(x))))
print(len(rows), 'methods;', len(am.get('stringLiterals', [])), 'strings;', len(g), 'globals')
