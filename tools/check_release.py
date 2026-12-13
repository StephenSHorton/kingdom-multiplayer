"""Check what is inside a release zip before anyone gets it.

    python -I tools/check_release.py dist/kingdom-multiplayer-<version>.zip
    python -I tools/check_release.py --self-test

Run by tools/release.ps1 on every zip it makes. A zip passes only when:
- it holds exactly the files a release has, all in one folder named like the zip;
- SHA256SUMS.txt lists every file with its right hash;
- the version is the same in the zip name, the VERSION file and the dll; a test build
  (<x.y.z>-test<n>) says so in all three and carries TEST-VERSION.md and its helper, and a public
  build carries none of that;
- the content packs are this repo's packs, byte for byte, and every sprite is exactly what
  tools/art/gen_art.py draws from the spec in the same zip: none missing, none stale, none added.
  Those are the only images, so no game art can be in there;
- no debug port is on: ctl_port is 0 in every .toml, and no script turns the port or a test profile on;
- no private text (this PC's user name, computer name, user folders, repo folder, mail addresses)
  is in any file, the dll included (as ASCII and as UTF-16).
"""
import argparse
import getpass
import hashlib
import io
import os
import platform
import re
import subprocess
import sys
import tempfile
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)
import render_packs  # noqa: E402

PREFIX = "kingdom-multiplayer-"
FILES = {"version.dll", "Install.bat", "Uninstall.bat", "Start second copy.bat", "README.md", "LICENSE", "VERSION", "SHA256SUMS.txt",
         "tools/install.ps1", "tools/uninstall.ps1", "tools/second-copy.ps1", "tools/common.ps1", "tools/kmp.default.toml"}
TEST_FILES = {"TEST-VERSION.md", "Give test steed.bat", "tools/give-steed.ps1"}
VERSION_RE = re.compile(r"\d+\.\d+\.\d+(-test\d+)?")
TEST_MARK = re.compile(rb"\d+\.\d+\.\d+-test\d+")
IMAGES = {b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR": "a PNG image", b"DDS \x7c\0\0\0": "a DDS image", b"UnityFS\0": "a Unity asset bundle", b"\xff\xd8\xff\xe0": "a JPEG image"}
DEBUG_ON = [re.compile(rb"^[ \t]*ctl_port[ \t]*=(?![ \t]*0[ \t\r]*(?:#.*)?$)", re.M),
            re.compile(rb"(?i)\bset\s+\"?KMP_(CTL_PORT|TEST_PROFILE|CTL_TOKEN)\s*="),
            re.compile(rb"(?i)\$env:KMP_(CTL_PORT|TEST_PROFILE|CTL_TOKEN)\s*=")]
USER_PATH = re.compile(rb"(?i)[a-z]:[\\/]{1,2}users[\\/]{1,2}(?!public)[a-z0-9._ -]+")
MAIL = re.compile(rb"(?i)[a-z0-9._%+-]{2,}@[a-z0-9-]{2,}\.(?:com|net|org|dev|io|me|co)\b")


def private_words():
    words = {getpass.getuser(), platform.node(), ROOT, ROOT.replace("\\", "/"), os.path.basename(ROOT), os.path.expanduser("~")}
    # A name of three letters or a folder called like the project would be found everywhere.
    return sorted(w for w in words if len(w) > 3 and w.lower() not in ("user", "admin", "kingdom-multiplayer"))


def check(data, zip_name, words, packs_dir=None, redraw=True):
    """The problems of a zip's bytes; empty = good."""
    bad = []
    stem = zip_name[:-4] if zip_name.endswith(".zip") else zip_name
    version = stem[len(PREFIX):] if stem.startswith(PREFIX) else ""
    if not VERSION_RE.fullmatch(version):
        return [f"zip name {zip_name}: want {PREFIX}<x.y.z>[-test<n>].zip"]
    test = "-test" in version
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        names = [i.filename for i in z.infolist()]
        files = {}
        for n in names:
            if not n.startswith(stem + "/") or ".." in n.split("/") or "\\" in n:
                bad.append(f"{n}: not inside {stem}/")
            elif n.endswith("/"):
                bad.append(f"{n}: a folder entry")
            else:
                files[n[len(stem) + 1:]] = z.read(n)
    if len(names) != len(set(names)):
        bad.append("a file is in the zip twice")

    want = FILES | (TEST_FILES if test else set())
    packs_dir = packs_dir or os.path.join(ROOT, "packs")
    sheets = {}
    for pid in render_packs.pack_ids(packs_dir):
        for rel in render_packs.source_files(os.path.join(packs_dir, pid)):
            name = f"packs/{pid}/{rel}"
            want.add(name)
            with open(os.path.join(packs_dir, pid, *rel.split("/")), "rb") as f:
                if name in files and files[name] != f.read():
                    bad.append(f"{name}: differs from the repo")
            if rel.startswith("src/"):
                sheets[f"packs/{pid}/sprites/{rel[4:-5]}.png"] = name
    want |= set(sheets)
    bad += [f"{n}: missing" for n in sorted(want - set(files))]
    bad += [f"{n}: not part of a release" for n in sorted(set(files) - want)]

    if redraw:
        for sheet, spec in sheets.items():
            if sheet in files and spec in files:
                with tempfile.TemporaryDirectory(prefix="kmp-check-") as td:
                    p = os.path.join(td, os.path.basename(spec))
                    with open(p, "wb") as f:
                        f.write(files[spec])
                    if render_packs.render(p) != files[sheet]:
                        bad.append(f"{sheet}: not what its spec draws (stale, or not made by tools/art/gen_art.py)")
        with tempfile.TemporaryDirectory(prefix="kmp-check-") as td:
            dirs = set()
            for n, b in files.items():
                parts = n.split("/")
                if parts[0] == "packs" and len(parts) > 2:
                    p = os.path.join(td, *parts[1:])
                    os.makedirs(os.path.dirname(p), exist_ok=True)
                    dirs.add(os.path.join(td, parts[1]))
                    with open(p, "wb") as f:
                        f.write(b)
            r = subprocess.run([sys.executable, "-I", os.path.join(HERE, "validate_packs.py"), "--strict"] + sorted(dirs), capture_output=True, text=True)
            if r.returncode != 0:
                bad.append("validate_packs --strict: " + r.stdout.strip())

    sums = {}
    for line in files.get("SHA256SUMS.txt", b"").decode("utf-8", "replace").splitlines():
        h, _, n = line.partition("  ")
        sums[n] = h
    for n, b in files.items():
        if n != "SHA256SUMS.txt" and sums.pop(n, None) != hashlib.sha256(b).hexdigest():
            bad.append(f"{n}: wrong or no line in SHA256SUMS.txt")
    bad += [f"{n}: in SHA256SUMS.txt only" for n in sums]

    if files.get("VERSION", b"").decode("utf-8", "replace").strip() != version:
        bad.append(f"VERSION says {files.get('VERSION', b'')!r}, the zip name {version}")
    dll = files.get("version.dll", b"")
    marks = {m.decode() for m in TEST_MARK.findall(dll)}
    if test and marks != {version}:
        bad.append(f"version.dll: test marks {sorted(marks)}, want only {version}")
    if not test and (marks or version.encode() not in dll):
        bad.append(f"version.dll: not a public {version} build (test marks {sorted(marks)})")

    for n, b in files.items():
        if n not in sheets:
            bad += [f"{n}: holds {what}" for magic, what in IMAGES.items() if magic in b]
        if n.endswith((".toml", ".ps1", ".bat")):
            bad += [f"{n}: turns a debug port or test profile on: {m.group(0).decode('ascii', 'replace').strip()}" for rx in DEBUG_ON for m in rx.finditer(b)]
        # UTF-16 text reads as ASCII once its zero bytes are gone.
        for how, text in (("", b), (" (UTF-16)", b.replace(b"\0", b""))):
            low = text.lower()
            found = {w for w in words if w.lower().encode() in low}
            found |= {m.group(0).decode("ascii", "replace") for m in USER_PATH.finditer(text)}
            if n != "version.dll" or not how:
                found |= {m.group(0).decode("ascii", "replace") for m in MAIL.finditer(text)}
            if found:
                bad.append(f"{n}{how}: private text {sorted(found)[:4]}")
                break
    return bad


def self_test():
    with tempfile.TemporaryDirectory(prefix="kmp-relcheck-") as td:
        render_packs.stage(os.path.join(ROOT, "packs"), os.path.join(td, "packs"))
        packs = {}
        for d, _, names in os.walk(os.path.join(td, "packs")):
            for n in names:
                p = os.path.join(d, n)
                with open(p, "rb") as f:
                    packs[os.path.relpath(p, td).replace("\\", "/")] = f.read()

    def build(version, extra=None, drop=(), sums=True):
        files = {n: b"x" for n in FILES - {"SHA256SUMS.txt"}}
        files |= packs
        files["VERSION"] = version.encode() + b"\r\n"
        files["version.dll"] = b"MZ ctl_port = 47100 " + version.encode() + b"\0"
        files["tools/kmp.default.toml"] = b"# ctl_port\r\nctl_port = 0\r\n"
        if "-test" in version:
            files |= {n: b"x" for n in TEST_FILES}
        files |= extra or {}
        for n in drop:
            del files[n]
        if sums:
            files["SHA256SUMS.txt"] = "".join(f"{hashlib.sha256(b).hexdigest()}  {n}\r\n" for n, b in files.items()).encode()
        out = io.BytesIO()
        with zipfile.ZipFile(out, "w") as z:
            for n, b in files.items():
                z.writestr(f"{PREFIX}{version}/{n}", b)
        return out.getvalue()

    words = ["somebody", "SOME-PC"]
    sheet = next(n for n in packs if n.endswith(".png"))
    spec = sheet.replace("/sprites/", "/src/")[:-4] + ".toml"
    t, p = "9.8.7-test3", "9.8.7"
    cases = [
        ("a good test zip", t, {}, None),
        ("a good public zip", p, {}, None),
        ("a missing sprite", t, {"drop": (sheet,)}, "missing"),
        ("a stale sprite", t, {"extra": {sheet: packs[sheet][:-1] + b"\0"}}, "not what its spec draws"),
        ("a changed spec", t, {"extra": {spec: packs[spec] + b"\n# more\n"}}, "differs from the repo"),
        ("an extra image", t, {"extra": {"packs/steeds-extra/sprites/arrow.png": packs[sheet]}}, "not part of a release"),
        ("an image in the dll", t, {"extra": {"version.dll": b"MZ " + t.encode() + packs[sheet]}}, "a PNG image"),
        ("a debug port", t, {"extra": {"tools/kmp.default.toml": b"ctl_port = 47100\r\n"}}, "debug port"),
        ("a debug port in a script", t, {"extra": {"tools/install.ps1": b"$env:KMP_CTL_PORT = '1'"}}, "debug port"),
        ("a user folder", t, {"extra": {"version.dll": b"MZ " + t.encode() + b" C:\\Users\\jo\\x.pdb"}}, "private text"),
        ("a user name in UTF-16", t, {"extra": {"version.dll": b"MZ " + t.encode() + "SomeBody".encode("utf-16-le")}}, "private text"),
        ("a mail address", t, {"extra": {"README.md": b"write to jo.doe@example.com"}}, "private text"),
        ("a public dll in a test zip", t, {"extra": {"version.dll": b"MZ 9.8.7"}}, "test marks"),
        ("a test dll in a public zip", p, {"extra": {"version.dll": b"MZ 9.8.7-test3"}}, "not a public"),
        ("the test page in a public zip", p, {"extra": {"TEST-VERSION.md": b"x"}}, "not part of a release"),
        ("another VERSION", t, {"extra": {"VERSION": b"9.8.7"}}, "VERSION says"),
        ("a wrong checksum", t, {"extra": {"SHA256SUMS.txt": b"0  version.dll"}, "sums": False}, "SHA256SUMS"),
    ]
    for name, version, kw, why in cases:
        got = check(build(version, **kw), f"{PREFIX}{version}.zip", words)
        ok = not got if why is None else any(why in g for g in got)
        assert ok, f"{name}: {got}"
    assert check(build(t), f"{PREFIX}{p}.zip", words), "a test zip renamed to a public one"
    print(f"check_release self-test: ok ({len(cases) + 1} cases)")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("zip", nargs="?")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        self_test()
        return 0
    if not a.zip:
        ap.error("give a zip or --self-test")
    with open(a.zip, "rb") as f:
        data = f.read()
    bad = check(data, os.path.basename(a.zip), private_words())
    for b in bad:
        print(f"  FAIL {b}")
    print(f"check_release: {os.path.basename(a.zip)}: {'%d problem(s)' % len(bad) if bad else 'ok'}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
