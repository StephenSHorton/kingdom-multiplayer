"""Scripted driver for kmp-rig runs (talks to each instance's ctl port on 127.0.0.1).

Usage: python -I tools/rig/drive.py <scenario> [args...]
  join N [--skin-offset K] [--host-loaded]   newgame on 0..N-1 (1..N-1 with --host-loaded: i0 booted a seeded save), host on 0, serial joins 1..N-1 (docs/TESTING.md)
  cmd I '<json>'             one request, pretty reply
  players                    status.coop.players on every instance (slot, x, coins, model)
  counts                     Player.log/kmp.log line counts of the known trouble lines per instance

The run folder comes from %LOCALAPPDATA%/kingdom-multiplayer/rig/current. Ports are 47100 + i.
Every wait has a deadline; a failed step prints FAIL and exits 1.
"""
import json
import os
import re
import socket
import sys
import time

BASE_PORT = 47100
HOME = os.path.join(os.environ["LOCALAPPDATA"], "kingdom-multiplayer")


def run_dir():
    with open(os.path.join(HOME, "rig", "current"), encoding="utf-8") as f:
        return f.read().strip()


def cmd(i, obj, timeout=30):
    with socket.create_connection(("127.0.0.1", BASE_PORT + i), timeout=timeout) as s:
        s.sendall((json.dumps(obj) + "\n").encode())
        buf = b""
        while not buf.endswith(b"\n"):
            chunk = s.recv(1 << 16)
            if not chunk:
                break
            buf += chunk
    return json.loads(buf.decode("utf-8", "replace"))


def logpath(i, player=False):
    d = os.path.join(run_dir(), f"i{i}")
    return os.path.join(d, "Player.log") if player else os.path.join(d, "home", "logs", "kmp.log")


def count(i, pattern, player=False):
    try:
        with open(logpath(i, player), encoding="utf-8", errors="replace") as f:
            return sum(1 for line in f if re.search(pattern, line))
    except FileNotFoundError:
        return 0


def wait_count(i, pattern, n, player=False, deadline_s=180, what=""):
    end = time.time() + deadline_s
    while time.time() < end:
        if count(i, pattern, player) >= n:
            return True
        time.sleep(1)
    print(f"FAIL: waited {deadline_s}s for {what or pattern} on i{i}")
    return False


def log(msg):
    print(time.strftime("%H:%M:%S"), msg, flush=True)


def join(n, skin_offset=0, host_loaded=False):
    # host_loaded: instance 0 booted into a seeded campaign (a profile with a save), so only the
    # clients start campaigns before joining.
    first = 1 if host_loaded else 0
    for i in range(first, n):
        r = cmd(i, {"cmd": "newgame"})
        log(f"newgame i{i}: {r.get('ok')}")
    for i in range(first, n):
        if not wait_count(i, r"newgame done", 1, deadline_s=240):
            return 1
    log("all campaigns running")
    log(f"host: {cmd(0, {'cmd': 'host', 'port': 47300})}")
    for k in range(1, n):
        before = count(k, r"Successfully caught up to host!", True)
        nd = count(k, r"newgame done")
        cu = count(0, rf"slot {k} caught up")
        log(f"join i{k}: {cmd(k, {'cmd': 'join', 'port': 47300})}")
        if not wait_count(k, r"Successfully caught up to host!", before + 1, True, 300, "catch-up"):
            return 1
        log(f"newgame (skin) i{k}: {cmd(k, {'cmd': 'newgame', 'skin': (k + skin_offset) % 5}).get('ok')}")
        if not wait_count(k, r"newgame done", nd + 1, deadline_s=150, what="skin select done"):
            log(f"i{k}: skin select wait timed out; continuing")
        if not wait_count(0, rf"slot {k} caught up", cu + 1, deadline_s=120, what=f"slot {k} caught up"):
            return 1
        log(f"slot {k} caught up")
    return 0


def players(n):
    for i in range(n):
        try:
            st = cmd(i, {"cmd": "status"})
            ps = st.get("coop", {}).get("players", [])
            print(f"i{i}: " + " ".join(f"{p.get('slot')}:{p.get('x') if p.get('x') is None else round(p['x'], 2)}/c{p.get('coins')}/m{p.get('model')}/s{p.get('steed')}@{p.get('steed_obj')}" for p in ps))
        except OSError as e:
            print(f"i{i}: {e}")


TROUBLE = [
    ("exc", r"Exception:", True),
    ("inpool", r"already in pool", True),
    ("noobj", r"no object with that ID", True),
    ("failcall", r"Failed to call remote", True),
    ("denied", r"Denied incoming", True),
    ("kmpERR", r"ERROR", False),
]


def counts(n):
    for i in range(n):
        print(f"i{i}: " + " ".join(f"{k}={count(i, p, pl)}" for k, p, pl in TROUBLE))


def main():
    a = sys.argv[1:]
    if not a:
        print(__doc__)
        return 2
    if a[0] == "join":
        off = int(a[a.index("--skin-offset") + 1]) if "--skin-offset" in a else 0
        return join(int(a[1]), off, "--host-loaded" in a)
    if a[0] == "cmd":
        print(json.dumps(cmd(int(a[1]), json.loads(a[2]), timeout=60), indent=1))
        return 0
    if a[0] == "players":
        players(int(a[1]) if len(a) > 1 else 4)
        return 0
    if a[0] == "counts":
        counts(int(a[1]) if len(a) > 1 else 4)
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())
