"""Guard: no game-derived code in tracked files.

The game's code is not ours to publish. This compares every tracked text file against the
local, gitignored decompiler output (dump/ilspy-cs, dump/cpp2il-diffable-cs and the
cpp2il disassembly/ISIL dumps dump/cpp2il-isil, dump/cpp2il-isil-annotated; --no-isil skips
those) and fails when a file shares a run of consecutive code lines
with the game. Names alone are fine (we resolve classes/methods/fields by name), so lines
that are only declarations/signatures count separately with a much higher limit.

It also checks that dump/, dump-27257709/ (the previous build's dump), ref/, tools-dl/ (and decomp/,
target/, dist/) are gitignored
and that git tracks nothing under them.

    python -I tools/check_game_code_overlap.py [--verbose] [--no-isil] [--self-test]

Exit 0 = PASSED. A missing dump/ is a failure (nothing to compare against) unless
--allow-missing-dump is given.
"""
import argparse
import os
import re
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# KMP_DUMP: a dump/ folder elsewhere (a git worktree has none of its own).
DUMP = os.environ.get("KMP_DUMP") or os.path.join(ROOT, "dump")
CORPORA = [("ilspy-cs", (".cs",)), ("cpp2il-diffable-cs", (".cs",))]
ISIL = [("cpp2il-isil", (".txt",)), ("cpp2il-isil-annotated", (".txt",))]
MUST_IGNORE = ["dump", "dump-27257709", "ref", "tools-dl", "decomp", "target", "dist"]
TEXT_EXT = (".rs", ".md", ".py", ".ps1", ".toml", ".txt", ".cs", ".json", ".tsv", ".bat",
            ".patch", ".yml", ".yaml", ".c", ".h", ".cpp", ".lock")
SKIP_FILES = {"tools/check_game_code_overlap.py"}

MIN_LEN = 16          # shorter normalised lines never count
MIN_RUN = 3           # this many consecutive shared code lines = copied code
MAX_DECL_RUN = 25     # consecutive shared declaration-only lines (a pasted class outline)
LONG_LINE = 90        # a single shared code line this long is reported (not a failure)

WS = re.compile(r"\s+")
# Declaration/signature-only lines: modifiers + type + name, ending in ; or { } or ) or {.
DECL = re.compile(
    r"^(\[.*\]\s*)?((public|private|protected|internal|static|readonly|const|virtual|override|"
    r"abstract|sealed|extern|unsafe|new|partial|async|event|implicit|explicit|operator)\s+)+"
    r"[^=;{}]*?(;|\{\s*\}|\)|\{|\{\s*get;.*\})?(\s*//.*)?$")
DECL2 = re.compile(r"^(class|struct|enum|interface|namespace|using)\b|^//|^\[[A-Za-z].*\]$|"
                   r"^[\w.<>,\[\] ]+\s+\w+\s*(\(.*\))?\s*(;|\{\s*\}|\{\s*get;.*\})(\s*//.*)?$|"
                   r"^(get|set)\s*\{\s*\}")


def norm(line):
    s = line.strip()
    # markdown/comment wrappers around quoted code
    s = re.sub(r"^(> ?|[-*] |\d+\.\s|//+ ?|#+ |-- )", "", s).strip().strip("`").strip()
    return WS.sub(" ", s)


def significant(s):
    return len(s) >= MIN_LEN and re.search(r"[A-Za-z]", s) is not None


def is_decl(s):
    return bool(DECL.match(s) or DECL2.match(s))


def corpus_files(include_isil):
    sets = list(CORPORA) + (ISIL if include_isil else [])
    for sub, exts in sets:
        base = os.path.join(DUMP, sub)
        if not os.path.isdir(base):
            continue
        for dp, _dn, fns in os.walk(base):
            for fn in fns:
                if fn.endswith(exts):
                    yield os.path.join(dp, fn)


def game_lines(include_isil):
    lines = set()
    n = 0
    for f in corpus_files(include_isil):
        n += 1
        with open(f, encoding="utf-8", errors="ignore") as fh:
            for line in fh:
                s = norm(line)
                if significant(s):
                    lines.add(hash(s))
    return lines, n


def scan_lines(lines, game):
    """Returns (code_runs, decl_runs, long_lines). Runs are lists of (lineno, text)."""
    code_runs, decl_runs, longs = [], [], []
    run = []

    def flush():
        if run:
            code = [x for x in run if not x[2]]
            if len(code) >= MIN_RUN:
                code_runs.append([(n, s) for n, s, _ in run])
            elif len(run) >= MAX_DECL_RUN:
                decl_runs.append([(n, s) for n, s, _ in run])
        run.clear()

    for i, raw in enumerate(lines):
        s = norm(raw)
        if not significant(s):
            continue  # blank / brace / short lines neither extend nor break a run
        if hash(s) in game:
            d = is_decl(s)
            run.append((i + 1, s, d))
            if not d and len(s) >= LONG_LINE:
                longs.append((i + 1, s))
        else:
            flush()
    flush()
    return code_runs, decl_runs, longs


def tracked_files():
    out = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, text=True, check=True).stdout
    return [p for p in out.split("\0") if p]


def check_ignored():
    bad = []
    for d in MUST_IGNORE:
        r = subprocess.run(["git", "check-ignore", "-q", d + "/"], cwd=ROOT)
        if r.returncode != 0:
            bad.append(f"{d}/ is not gitignored")
    tracked = subprocess.run(["git", "ls-files", "--"] + [d + "/" for d in MUST_IGNORE],
                             cwd=ROOT, capture_output=True, text=True).stdout.split()
    for t in tracked:
        bad.append(f"tracked file inside an ignored folder: {t}")
    return bad


def self_test(game):
    """Proves the scan can fail: a real multi-line body pulled from the dump at runtime (never
    stored in a tracked file) must FAIL, and a names-only file must PASS."""
    snippet = None
    for f in corpus_files(False):
        if "ilspy-cs" not in f:
            continue
        with open(f, encoding="utf-8", errors="ignore") as fh:
            lines = fh.readlines()
        run = []
        for line in lines:
            s = norm(line)
            if significant(s) and not is_decl(s):
                run.append(line)
                if len(run) >= 5:
                    snippet = run
                    break
            elif significant(s):
                run = []
        if snippet:
            break
    if not snippet:
        print("self-test: no code body found in dump/ilspy-cs")
        return False
    with tempfile.TemporaryDirectory() as td:
        p = os.path.join(td, "copied.md")
        with open(p, "w", encoding="utf-8") as fh:
            fh.write("# notes\n\n```csharp\n" + "".join(snippet) + "```\n")
        with open(p, encoding="utf-8") as fh:
            code, _decl, _long = scan_lines(fh.readlines(), game)
    names_only = ["Kingdom.playerOne 0x80, playerTwo 0x88\n", "UNetRouter.connection\n",
                  "hook Player.Update and Game.Update by name\n"]
    code2, decl2, _ = scan_lines(names_only, game)
    ok = bool(code) and not code2 and not decl2
    print(f"self-test: copied body -> {'FAIL (good)' if code else 'PASS (BAD)'}; "
          f"names-only -> {'PASS (good)' if not code2 and not decl2 else 'FAIL (BAD)'}")
    return ok


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--verbose", action="store_true")
    ap.add_argument("--no-isil", action="store_true", help="skip dump/cpp2il-isil(-annotated) (faster)")
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--allow-missing-dump", action="store_true")
    args = ap.parse_args()

    problems = check_ignored()
    for p in problems:
        print(f"FAIL {p}")

    if not os.path.isdir(DUMP):
        print("dump/ not found: nothing to compare against")
        return 0 if (args.allow_missing_dump and not problems) else 1
    game, nfiles = game_lines(not args.no_isil)
    if nfiles == 0:
        print("dump/ holds no decompiler output (ilspy-cs / cpp2il-diffable-cs)")
        return 1
    print(f"game corpus: {nfiles} files, {len(game)} distinct code lines")

    if args.self_test and not self_test(game):
        problems.append("self-test")

    bad = 0
    scanned = 0
    for rel in tracked_files():
        if rel in SKIP_FILES or not rel.lower().endswith(TEXT_EXT):
            continue
        path = os.path.join(ROOT, rel)
        if not os.path.isfile(path):
            continue
        scanned += 1
        with open(path, encoding="utf-8", errors="ignore") as fh:
            code, decl, longs = scan_lines(fh.readlines(), game)
        if code or decl:
            bad += 1
            print(f"FAIL {rel}: {len(code)} shared code run(s), {len(decl)} long declaration run(s)")
            for r in (code + decl)[: None if args.verbose else 3]:
                print(f"     lines {r[0][0]}-{r[-1][0]} ({len(r)} lines): {r[0][1][:100]}")
        elif longs and args.verbose:
            for n, s in longs:
                print(f"note {rel}:{n} single shared line: {s[:100]}")
    print(f"scanned {scanned} tracked text files")
    failed = bad or problems
    print(f"{'FAILED' if failed else 'PASSED'}: {bad} file(s) with shared game code, {len(problems)} other problem(s)")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
