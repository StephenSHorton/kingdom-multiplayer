"""Put the repo's content packs, with their rendered sprites, into a release folder.

    python -I tools/render_packs.py OUT_DIR
    python -I tools/render_packs.py --self-test

For every packs/<id>/ it copies mod.toml, README.md, content/*.toml and src/*.toml byte for byte to
OUT_DIR/<id>/ and renders sprites/<asset>.png from every src spec with tools/art/gen_art.py. The
repo's own packs/*/sprites (gitignored, maybe stale) is never used. Each sheet is rendered twice, in
two processes, and both must give the same bytes: players' packs are compared by hash, so a sheet
that differs from run to run would make every install its own pack. Then validate_packs --strict
runs on the result. OUT_DIR must not exist yet or be empty.
"""
import argparse
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
GEN = os.path.join(HERE, "art", "gen_art.py")


class RenderError(Exception):
    pass


def pack_ids(packs):
    return sorted(d for d in os.listdir(packs) if os.path.isfile(os.path.join(packs, d, "mod.toml")))


def source_files(pack):
    """The pack's own files (no sprites): relative paths with '/'."""
    out = [n for n in ("mod.toml", "README.md") if os.path.isfile(os.path.join(pack, n))]
    for sub in ("content", "src"):
        d = os.path.join(pack, sub)
        if os.path.isdir(d):
            out += [f"{sub}/{n}" for n in sorted(os.listdir(d)) if n.endswith(".toml")]
    return out


def render(spec):
    """One sheet's bytes, from a process of its own."""
    with tempfile.TemporaryDirectory(prefix="kmp-render-") as td:
        out = os.path.join(td, "sheet.png")
        r = subprocess.run([sys.executable, "-I", GEN, spec, "-o", out], capture_output=True, text=True)
        if r.returncode != 0 or not os.path.isfile(out):
            raise RenderError(f"{spec}: gen_art failed: {(r.stderr or r.stdout).strip()[-400:]}")
        with open(out, "rb") as f:
            return f.read()


def stage(packs, out, render_one=render):
    if os.path.isdir(out) and os.listdir(out):
        raise RenderError(f"{out} is not empty")
    ids = pack_ids(packs)
    if not ids:
        raise RenderError(f"no packs under {packs}")
    for pid in ids:
        src, dst = os.path.join(packs, pid), os.path.join(out, pid)
        files = source_files(src)
        for rel in files:
            to = os.path.join(dst, *rel.split("/"))
            os.makedirs(os.path.dirname(to), exist_ok=True)
            shutil.copyfile(os.path.join(src, *rel.split("/")), to)
        for rel in (f for f in files if f.startswith("src/")):
            spec = os.path.join(dst, *rel.split("/"))
            a, b = render_one(spec), render_one(spec)
            if a != b:
                raise RenderError(f"{pid}/{rel}: two renders differ; the sheet is not repeatable")
            to = os.path.join(dst, "sprites", os.path.basename(rel)[:-5] + ".png")
            os.makedirs(os.path.dirname(to), exist_ok=True)
            with open(to, "wb") as f:
                f.write(a)
    r = subprocess.run([sys.executable, "-I", os.path.join(HERE, "validate_packs.py"), "--strict"] + [os.path.join(out, p) for p in ids], capture_output=True, text=True)
    if r.returncode != 0:
        raise RenderError("validate_packs --strict: " + r.stdout.strip() + r.stderr.strip())
    return ids


def self_test():
    packs = os.path.join(ROOT, "packs")
    with tempfile.TemporaryDirectory(prefix="kmp-render-test-") as td:
        for k in ("a", "b"):
            stage(packs, os.path.join(td, k))
        n = 0
        for d, _, names in os.walk(os.path.join(td, "a")):
            for name in names:
                p = os.path.join(d, name)
                q = os.path.join(td, "b", os.path.relpath(p, os.path.join(td, "a")))
                with open(p, "rb") as f, open(q, "rb") as g:
                    assert f.read() == g.read(), p
                n += 1
        assert n, "nothing staged"
        turn = []

        def unsteady(spec):
            turn.append(spec)
            return render(spec) + bytes([len(turn) % 2])

        for out, fn, why in (("c", unsteady, "not repeatable"), ("a", render, "not empty")):
            try:
                stage(packs, os.path.join(td, out), fn)
                raise AssertionError(f"{why}: accepted")
            except RenderError as e:
                assert why in str(e), e
    print("render_packs self-test: ok")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("out", nargs="?")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        self_test()
        return 0
    if not a.out:
        ap.error("give an output folder or --self-test")
    try:
        ids = stage(os.path.join(ROOT, "packs"), os.path.abspath(a.out))
    except RenderError as e:
        print(f"render_packs: {e}", file=sys.stderr)
        return 1
    print(f"packs staged with their sprites: {', '.join(ids)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
