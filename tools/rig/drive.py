"""Scripted driver for kmp-rig runs (talks to each instance's ctl port on 127.0.0.1).

Usage: python -I tools/rig/drive.py <scenario> [args...]
  join N [--skin-offset K] [--host-loaded]   newgame on 0..N-1 (1..N-1 with --host-loaded: i0 booted a seeded save), host on 0, serial joins 1..N-1 (docs/TESTING.md)
  cmd I '<json>'             one request, pretty reply
  players                    status.coop.players on every instance (slot, x, coins, model)
  counts                     Player.log/kmp.log line counts of the known trouble lines per instance
  twopc                      two copies per PC on one rig (docs/design/TWO-COPIES-PER-PC.md): launch with
                             --count 4 --second-copy 1,3 --local-ports 47391,47391,47392,47392; i0 hosts
                             (local copy port 47391), i1 auto-joins it, i2 joins over the "link" port 47300 and
                             forwards i3, which auto-joins i2; each joiner gets its skin select
  twopc-play                 after twopc, quickly (before night 1's wave takes crowns): recruit by the forwarded
                             copy i3, i3 leaves and auto-rejoins, any-crown game over (host crownloss slot 1
                             drop + steal after a wavespawn) reaching all 4, then i2 leaves and the host drops i3 with it
  twopc --direct 4           the same plus i4, a first copy that joins the host's link port (5-copy mixed run:
                             --count 5 --second-copy 1,3 --local-ports 47391,47391,47392,47392,0); twopc-play
                             --direct 4 then checks all 5
  churn [--direct 4] [--prefix P]  after twopc: i2 (relay) leaves while i3 is mid-admission, both rejoin (slots
                             reused), i2 is killed while i3 is mid-admission, then a forced any-crown game over on
                             the rest; P = the run's --profile-prefix (names in the host's join lines)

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


def twopc(host_port=47300, direct=()):
    # i1 and i3 (second copies) start their own campaign at the biome select and auto-join.
    # `direct`: more first copies (i4, ...) that join the host's link port like a second PC.
    firsts = (0, 2) + tuple(direct)
    joiners = (1, 2, 3) + tuple(direct)
    for i in firsts:
        log(f"newgame i{i}: {cmd(i, {'cmd': 'newgame'}).get('ok')}")
    for i in firsts:
        if not wait_count(i, r"newgame done", 1, deadline_s=240):
            return 1
    log("first copies' campaigns running; i1 and i3 start theirs and auto-join on their own")
    log(f"host i0: {cmd(0, {'cmd': 'host', 'port': host_port})}")
    end = time.time() + 120
    while time.time() < end and not cmd(0, {"cmd": "status"}).get("coop", {}).get("join_available"):
        time.sleep(2)
    log(f"join i2 (forwards i3): {cmd(2, {'cmd': 'join', 'port': host_port})}")
    for k in direct:
        log(f"join i{k} (direct, like another PC): {cmd(k, {'cmd': 'join', 'port': host_port})}")
    skinned = set()
    end = time.time() + 600
    while time.time() < end:
        for k in joiners:
            if k not in skinned and count(k, r"Successfully caught up to host!", True) >= 1:
                skinned.add(k)
                log(f"i{k} caught up; skin select: {cmd(k, {'cmd': 'newgame', 'skin': k % 5}).get('ok')}")
        # Each joiner: its own campaign's newgame plus the joiner skin select (a select the game
        # already closed by itself ends as "gave up"; the skin is still checked in `players`).
        done = [k for k in joiners if count(k, r"newgame (done|gave up)") >= 2]
        slots = count(0, r"slot \d+ caught up")
        if len(done) == len(joiners) and slots >= len(joiners):
            log(f"all {len(joiners) + 1} in (host 'slot k caught up' lines: {slots})")
            return 0
        time.sleep(2)
    print(f"FAIL: joins incomplete (skinned {sorted(skinned)}, host caught-up lines {count(0, r'slot \d+ caught up')})")
    return 1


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


def slot_of(i, k, key):
    for p in cmd(i, {"cmd": "status"}).get("coop", {}).get("players", []):
        if p.get("slot") == k:
            return p.get(key)
    return None


def census(n=4):
    return [(cmd(i, {"cmd": "objects", "class": "Beggar"}).get("count"), cmd(i, {"cmd": "objects", "class": "Peasant"}).get("count")) for i in range(n)]


def my_slot(i):
    return cmd(i, {"cmd": "net"}).get("np", {}).get("my_slot")


def twopc_play(n=4):
    ok = True
    s3 = my_slot(3)
    log(f"forwarded copy i3 has slot {s3}")
    # 1. Recruit by the forwarded copy: camp coins at x -14..-19, then drop riding past
    #    the vagrants near x -6.
    before = census(n)
    log(f"census before (Beggar, Peasant) per instance: {before}")
    cmd(3, {"cmd": "move", "x": -20})
    end = time.time() + 40
    while time.time() < end and (slot_of(3, s3, "coins") or 0) < 3:
        time.sleep(1)
    log(f"i3 wallet after the coin pile: {slot_of(3, s3, 'coins')}")
    cmd(3, {"cmd": "move", "x": 0})
    drops = 0
    end = time.time() + 30
    while time.time() < end:
        x = slot_of(3, s3, "x") or -99
        if x > -8.5 and drops < 2:
            log(f"drop at x {x:.2f}: {cmd(3, {'cmd': 'drop'})}")
            drops += 1
            time.sleep(0.4)
        if x > -1:
            break
        time.sleep(0.25)
    time.sleep(6)
    after = census(n)
    wallets = [slot_of(i, s3, "coins") for i in range(n)]
    log(f"census after: {after}; slot 3 wallet per instance: {wallets}")
    if not (len(set(after)) == 1 and after[0][1] > before[0][1] and len(set(wallets)) == 1):
        print(f"FAIL: recruit by the forwarded copy not seen the same on all {n}")
        ok = False
    # 2. The forwarded copy leaves, then auto-rejoins through its relay.
    host_caught = count(0, r"slot \d+ caught up")
    i3_caught = count(3, r"Successfully caught up to host!", True)
    log(f"i3 leave: {cmd(3, {'cmd': 'leave'})}")
    if not wait_count(0, r"forward: sub-peer \d+ of conn \d+ closed by its relay", 1, deadline_s=30, what="host sees the forwarded copy leave"):
        ok = False
    # The host's "slot 3 caught up" comes after the joiner's skin select, so pick the skin as soon
    # as i3's game says it caught up.
    if not wait_count(3, r"Successfully caught up to host!", i3_caught + 1, player=True, deadline_s=240, what="forwarded copy caught up again"):
        return 1
    log(f"forwarded copy caught up again; skin select: {cmd(3, {'cmd': 'newgame', 'skin': 3}).get('ok')}")
    if not wait_count(0, r"slot \d+ caught up", host_caught + 1, deadline_s=60, what="host: forwarded copy's slot caught up again"):
        return 1
    time.sleep(3)
    for i in range(n):
        print(f"  i{i}: " + " ".join(f"{p['slot']}:{p['x']:.2f}/m{p['model']}" for p in cmd(i, {"cmd": "status"})["coop"]["players"] if p.get("x") is not None))
    # 2b. Every copy moves its own monarch (short moves near camp); all 4 must agree on every x.
    for i, x in ((0, -9.0), (1, -5.0), (2, -10.0), (3, -3.0), (4, -7.0))[:n]:
        cmd(i, {"cmd": "move", "x": x})
    time.sleep(6)
    rows = [{p["slot"]: p["x"] for p in cmd(i, {"cmd": "status"})["coop"]["players"] if p.get("x") is not None} for i in range(n)]
    if any(len(r) != n for r in rows):
        print(f"FAIL: not every instance sees {n} monarchs: {rows}")
        return 1
    spread = max(max(r[k] for r in rows) - min(r[k] for r in rows) for k in range(n))
    log(f"after moves, slot x per instance: {rows}; max spread {spread:.3f}")
    if spread > 0.5:
        print("FAIL: positions disagree after moves")
        ok = False
    # 3. Any-crown game over: slot 1's crown dropped and stolen on the host.
    # steal needs a live enemy to carry the crown off.
    log(f"wavespawn: {cmd(0, {'cmd': 'wavespawn'}, timeout=60).get('ok')}")
    time.sleep(3)
    log(f"crownloss drop: {cmd(0, {'cmd': 'crownloss', 'slot': 1, 'phase': 'drop'})}")
    time.sleep(1)
    log(f"crownloss steal: {cmd(0, {'cmd': 'crownloss', 'slot': 1, 'phase': 'steal'})}")
    end = time.time() + 30
    lost = []
    while time.time() < end:
        lost = [cmd(i, {"cmd": "rules"}).get("has_lost") for i in range(n)]
        if all(lost):
            break
        time.sleep(1)
    log(f"has_lost per instance: {lost}")
    ok = ok and all(lost)
    # 4. Client copy 1 (the relay) leaves: the host drops it and its forwarded copy at once.
    left = count(0, r"peer \d+ left")
    log(f"i2 leave: {cmd(2, {'cmd': 'leave'})}")
    if not wait_count(0, r"peer \d+ left", left + 2, deadline_s=30, what="host drops relay + forwarded copy"):
        ok = False
    if count(0, r"closed with its link") < 1:
        print("FAIL: no 'closed with its link' line on the host")
        ok = False
    return 0 if ok else 1


def inst_pid(i):
    with open(os.path.join(run_dir(), "state.txt"), encoding="utf-8") as f:
        for line in f:
            p = line.rstrip("\n").split("\t")
            if p[0] == "inst" and int(p[1]) == i:
                return int(p[2])
    return None


def host_lines(pattern):
    try:
        with open(logpath(0), encoding="utf-8", errors="replace") as f:
            return [m for m in (re.search(pattern, line) for line in f) if m]
    except FileNotFoundError:
        return []


def host_health(want_slots, why):
    """Host view after a churn step: kmp peers, game slots, joins idle, no sub-peer left over,
    joinable. Waits up to 60 s for the host to settle."""
    end = time.time() + 60
    while True:
        net = cmd(0, {"cmd": "net"})
        st = cmd(0, {"cmd": "status"})
        np = net.get("np", {})
        slots = sorted(p["slot"] for p in np.get("peers", []))
        kmp = sorted(p["peer"] for p in net.get("peers", []))
        subs = net.get("local", {}).get("sub_peers", [])
        ja = st.get("coop", {}).get("join_available")
        ok = len(slots) == want_slots and len(kmp) == want_slots and np.get("joining") is None and np.get("admit_queue") == 0 and ja is True
        if ok or time.time() > end:
            log(f"host after {why}: kmp peers {kmp}, game slots {slots}, joining {np.get('joining')}, admit_queue {np.get('admit_queue')}, sub_peers {subs}, local_peers {net.get('local', {}).get('local_peers')}, join_available {ja}")
            if not ok:
                print(f"FAIL: host not clean after {why} (want {want_slots} slots)")
            return ok, slots, subs
        time.sleep(2)


def go_mid_admission(name, joins_before, deadline_s=240):
    """Waits for `name`'s next kmp join on the host, its OP_GO and its Server_HandleOnConnect,
    and returns its peer id while its catch-up is still running (None on timeout)."""
    end = time.time() + deadline_s
    while time.time() < end:
        js = host_lines(rf"coop: peer (\d+) joined \({re.escape(name)},")
        if len(js) > joins_before:
            p = js[-1].group(1)
            if host_lines(rf"np: peer {p} slot \d+: Server_HandleOnConnect"):
                if host_lines(rf"np: peer {p} slot \d+ caught up"):
                    print(f"FAIL: peer {p} ({name}) already caught up; missed the admission window")
                    return None
                return int(p)
        time.sleep(0.25)
    print(f"FAIL: no admission of {name} within {deadline_s}s")
    return None


def rejoin_first_copy(k, port=47300):
    """A first copy that left joins the host again (its game is back in its own campaign)."""
    caught = count(k, r"Successfully caught up to host!", True)
    end = time.time() + 120
    r = {}
    while time.time() < end:
        r = cmd(k, {"cmd": "join", "port": port})
        if r.get("ok", True) and "error" not in r:
            break
        time.sleep(5)
    log(f"i{k} join again: {r}")
    if not wait_count(k, r"Successfully caught up to host!", caught + 1, True, 300, f"i{k} caught up again"):
        return False
    nd = count(k, r"newgame (done|gave up)")
    log(f"i{k} caught up again; skin select: {cmd(k, {'cmd': 'newgame', 'skin': k % 5}).get('ok')}")
    wait_count(k, r"newgame (done|gave up)", nd + 1, deadline_s=150, what="skin select")
    return True


def churn(n, prefix):
    """Relay (i2) leaving and being hard-killed while its forwarded copy (i3) is mid-admission.
    Run right after `twopc` (n = 4, or 5 with `--direct 4`)."""
    ok = True
    exc0 = count(0, r"Exception:", True)
    name3 = f"{prefix}3"
    # A. i3 leaves; when its auto-rejoin is mid-admission, i2 (its relay) leaves.
    joins3 = len(host_lines(rf"coop: peer (\d+) joined \({re.escape(name3)},"))
    log(f"A. i3 leave: {cmd(3, {'cmd': 'leave'})}")
    p = go_mid_admission(name3, joins3)
    if p is None:
        return 1
    time.sleep(2)
    left = count(0, r"coop: peer \d+ left")
    link = count(0, r"closed with its link")
    mid = not host_lines(rf"np: peer {p} slot \d+ caught up")
    log(f"A. i3 is peer {p}, admitted, catch-up running={mid}: i2 leave now: {cmd(2, {'cmd': 'leave'})}")
    if not wait_count(0, r"coop: peer \d+ left", left + 2, deadline_s=30, what="host drops relay + mid-admission copy"):
        ok = False
    log(f"A. host 'closed with its link' lines: {count(0, r'closed with its link') - link} new")
    h, _, subs = host_health(n - 3, "relay left mid-admission")
    ok = ok and h and not subs
    # B. Both come back: i2 joins again, i3 auto-joins through it; slots must be reused, not leaked.
    if not rejoin_first_copy(2):
        return 1
    joins3 = len(host_lines(rf"coop: peer (\d+) joined \({re.escape(name3)},"))
    if not wait_count(3, r"Successfully caught up to host!", count(3, r"Successfully caught up to host!", True) + 1, True, 300, "i3 caught up through the rejoined relay"):
        return 1
    log(f"B. i3 caught up again; skin select: {cmd(3, {'cmd': 'newgame', 'skin': 3}).get('ok')}")
    time.sleep(8)
    h, slots, subs = host_health(n - 1, "both rejoined")
    ok = ok and h and len(subs) == 1
    if slots != list(range(1, n)):
        print(f"FAIL: slots after rejoin are {slots}, want {list(range(1, n))} (leak?)")
        ok = False
    for i, x in ((0, -9.0), (1, -5.0), (2, -10.0), (3, -3.0), (4, -7.0))[:n]:
        cmd(i, {"cmd": "move", "x": x})
    time.sleep(6)
    rows = [{p["slot"]: p["x"] for p in cmd(i, {"cmd": "status"})["coop"]["players"] if p.get("x") is not None} for i in range(n)]
    spread = max(max(r[k] for r in rows) - min(r[k] for r in rows) for k in range(n)) if all(len(r) == n for r in rows) else 99
    log(f"B. after rejoin + moves, slot x per instance: {rows}; max spread {spread:.3f}")
    ok = ok and spread <= 0.5
    # C. i3 leaves again; mid-admission, i2's process is killed (no close packet: host must time out).
    joins3 = len(host_lines(rf"coop: peer (\d+) joined \({re.escape(name3)},"))
    log(f"C. i3 leave: {cmd(3, {'cmd': 'leave'})}")
    p = go_mid_admission(name3, joins3)
    if p is None:
        return 1
    time.sleep(2)
    left = count(0, r"coop: peer \d+ left")
    pid = inst_pid(2)
    mid = not host_lines(rf"np: peer {p} slot \d+ caught up")
    log(f"C. i3 is peer {p}, catch-up running={mid}: taskkill i2 pid {pid}")
    os.system(f"taskkill /F /PID {pid} >NUL 2>&1")
    t0 = time.time()
    if not wait_count(0, r"coop: peer \d+ left", left + 2, deadline_s=90, what="host drops killed relay + its copy"):
        ok = False
    log(f"C. host dropped both after {time.time() - t0:.1f}s")
    h, _, subs = host_health(n - 3, "relay killed mid-admission")
    ok = ok and h and not subs
    rest = [i for i in range(n) if i not in (2, 3)]
    for i in rest:
        cmd(i, {"cmd": "move", "x": -6.0 - i})
    time.sleep(6)
    rows = [{p["slot"]: p["x"] for p in cmd(i, {"cmd": "status"})["coop"]["players"] if p.get("x") is not None} for i in rest]
    keys = set(rows[0])
    spread = max(max(r[k] for r in rows) - min(r[k] for r in rows) for k in keys) if all(set(r) == keys for r in rows) else 99
    log(f"C. remaining copies {rest} after moves: {rows}; max spread {spread:.3f}")
    ok = ok and spread <= 0.5
    # D. Any-crown game over on what is left (forced): i1's crown dropped and stolen on the host.
    s1 = my_slot(1)
    log(f"D. wavespawn: {cmd(0, {'cmd': 'wavespawn'}, timeout=60).get('ok')}")
    time.sleep(3)
    log(f"D. crownloss drop slot {s1}: {cmd(0, {'cmd': 'crownloss', 'slot': s1, 'phase': 'drop'})}")
    time.sleep(1)
    log(f"D. crownloss steal slot {s1}: {cmd(0, {'cmd': 'crownloss', 'slot': s1, 'phase': 'steal'})}")
    end = time.time() + 30
    lost = []
    while time.time() < end:
        lost = [cmd(i, {"cmd": "rules"}).get("has_lost") for i in rest]
        if all(lost):
            break
        time.sleep(1)
    log(f"D. has_lost on {rest}: {lost}")
    ok = ok and all(lost)
    log(f"host Player.log exceptions during churn: {count(0, r'Exception:', True) - exc0}")
    return 0 if ok else 1


def main():
    a = sys.argv[1:]
    if not a:
        print(__doc__)
        return 2
    if a[0] == "join":
        off = int(a[a.index("--skin-offset") + 1]) if "--skin-offset" in a else 0
        return join(int(a[1]), off, "--host-loaded" in a)
    direct = tuple(int(x) for x in a[a.index("--direct") + 1].split(",")) if "--direct" in a else ()
    if a[0] == "twopc":
        return twopc(direct=direct)
    if a[0] == "twopc-play":
        return twopc_play(4 + len(direct))
    if a[0] == "churn":
        return churn(4 + len(direct), a[a.index("--prefix") + 1] if "--prefix" in a else "twopc")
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
