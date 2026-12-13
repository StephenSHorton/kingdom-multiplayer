"""Scripted driver for kmp-rig runs (talks to each instance's ctl port on 127.0.0.1).

Usage: python -I tools/rig/drive.py <scenario> [args...]
  join N [--skin-offset K] [--host-loaded]   newgame on 0..N-1 (1..N-1 with --host-loaded: i0 booted a seeded save), host on 0, serial joins 1..N-1 (docs/TESTING.md)
  packs N [--hosted]         host sends its content packs (launch with --packs 0:<worktree>/packs/steeds-extra,
                             no KMP_PACKS): newgame on 0..N-1, host on 0; i1 joins once per content.pack_tamper
                             mode (flip, oversize, badfile, escape) and must be refused each time; then tamper
                             off and serial joins 1..N-1, each checked for the downloaded pack (PACKS.md section 8)
  refusals [K] [--host-loaded]  a joiner refused K times (default 5), then a matching join: launch --count 3
                             --stamp 2:other. i2 hosts on 47301 as the mismatched host, i1 joins it K times in one
                             process, then joins i0 and must pass its skin select at once; with --host-loaded (i0
                             booted a saved campaign with a P2 look) it must be told at once that there is none.
                             The other ending fails
  rejoin                     after join 3 on a fresh host: i1 then i2 leave and join again; slot 2 must get its
                             skin select again (slot 1 keeps the look in the host's campaign)
  cmd I '<json>'             one request, pretty reply
  players                    status.coop.players on every instance (slot, x, coins, model)
  counts                     Player.log/kmp.log line counts of the known trouble lines per instance
  steeds N                   the pack steeds every instance shows per slot (content.packs co_op), side by side;
                             exits 1 when they differ from the host's (docs/TESTING.md "Pack steeds in co-op")
  grant SLOT TYPE N          debug.grant_steed for SLOT on the host, then waits until all N show it
  coinfall N                 the Coinfall table on every instance side by side (hands per slot, kingdom writs,
                             vote, open screens); exits 1 when hands or kingdom differ from the host's
  twopc                      two copies per PC on one rig (docs/design/TWO-COPIES-PER-PC.md): launch with
                             --count 4 --second-copy 1,3 --local-ports 47391,47391,47392,47392; i0 hosts
                             (local copy port 47391), i1 auto-joins it, i2 joins over the "link" port 47300 and
                             forwards i3, which auto-joins i2; each joiner gets its skin select
  twopc-play                 after twopc, quickly (before night 1's wave takes crowns): recruit by the forwarded
                             copy i3, i3 leaves and auto-rejoins, any-crown game over (host crownloss slot 1
                             drop + steal after a wavespawn) reaching all 4, then i2 leaves and the host drops i3 with it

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


def owner():
    """The same text kmp-rig writes into <run>/owner (main.rs owner_of)."""
    o = os.environ.get("KMP_RIG_OWNER", "").strip()
    root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    return o or root.replace("\\", "/").rstrip("/").lower()


def check_owner():
    try:
        with open(os.path.join(run_dir(), "owner"), encoding="utf-8") as f:
            o = f.read().strip()
    except FileNotFoundError:
        return
    if o and o != owner():
        print(f"REFUSED: {run_dir()} belongs to {o}, not to {owner()}. It is another agent's game: wait for it to end.")
        sys.exit(4)


def cmd(i, obj, timeout=30):
    check_owner()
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
    # A fresh campaign can turn itself unjoinable just after "newgame done" (seen on master too):
    # a host that started before that stays unjoinable.
    time.sleep(5)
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


def refusals(times, host_loaded=False):
    for i in range(1 if host_loaded else 0, 3):
        log(f"newgame i{i}: {cmd(i, {'cmd': 'newgame'}).get('ok')}")
    for i in range(1 if host_loaded else 0, 3):
        if not wait_count(i, r"newgame done", 1, deadline_s=240):
            return 1
    # Seen once (STATUS run-1797098166, cause not confirmed): two hosts that hosted about 0.5 s after
    # their fresh campaign started stayed unjoinable. Wait a little so this scenario does not meet it.
    time.sleep(10)
    log(f"host i0: {cmd(0, {'cmd': 'host', 'port': 47300})}")
    log(f"host i2 (the other build): {cmd(2, {'cmd': 'host', 'port': 47301})}")
    for k in range(times):
        before = count(1, r"join refused by the host")
        cmd(1, {"cmd": "join", "port": 47301})
        if not wait_count(1, r"join refused by the host", before + 1, deadline_s=60, what=f"refusal {k + 1}"):
            return 1
        log(f"refusal {k + 1} of {times}")
        time.sleep(2)
    caught = count(1, r"Successfully caught up to host!", True)
    done = count(1, r"newgame done")
    log(f"join i1 -> i0: {cmd(1, {'cmd': 'join', 'port': 47300})}")
    if not wait_count(1, r"Successfully caught up to host!", caught + 1, True, 120, "catch-up"):
        return 1
    t0 = time.time()
    log(f"caught up; newgame (skin) i1: {cmd(1, {'cmd': 'newgame', 'skin': 1}).get('ok')}")
    if not wait_count(1, r"newgame done", done + 1, deadline_s=30, what="skin select done"):
        return 1
    with open(logpath(1), encoding="utf-8", errors="replace") as f:
        last = [line.strip() for line in f if "newgame done" in line][-1]
    log(f"skin select over {time.time() - t0:.1f} s after the catch-up: {last}")
    want = "offers this joiner no skin select" if host_loaded else "joiner skin select closed"
    if want not in last:
        print(f"FAIL: expected '{want}'" + ("" if host_loaded else " (a reused profile boots i0 into its saved campaign: use a new --profile-prefix, or --host-loaded)"))
        return 1
    return 0 if wait_count(0, r"slot 1 caught up", 1, deadline_s=60, what="slot 1 caught up") else 1


def rejoin():
    # The last client to leave is slot 2: its look must be forgotten too, or the next player in
    # slot 2 gets no skin select and wears it.
    for k in (1, 2):
        left = count(0, rf"\(slot Some\({k}\)\) leaving")
        log(f"leave i{k}: {cmd(k, {'cmd': 'leave'}).get('ok')}")
        if not wait_count(0, rf"\(slot Some\({k}\)\) leaving", left + 1, deadline_s=60, what=f"slot {k} left"):
            return 1
    time.sleep(8)
    for k, want in ((1, "offers this joiner no skin select"), (2, "joiner skin select closed")):
        if cmd(k, {"cmd": "status"}).get("state") != "RunningGame":
            nd = count(k, r"newgame done")
            log(f"newgame i{k}: {cmd(k, {'cmd': 'newgame'}).get('ok')}")
            if not wait_count(k, r"newgame done", nd + 1, deadline_s=120):
                return 1
        caught = count(k, r"Successfully caught up to host!", True)
        nd = count(k, r"newgame done")
        log(f"join i{k}: {cmd(k, {'cmd': 'join', 'port': 47300})}")
        if not wait_count(k, r"Successfully caught up to host!", caught + 1, True, 120, "catch-up"):
            return 1
        log(f"newgame (skin) i{k}: {cmd(k, {'cmd': 'newgame', 'skin': k + 1}).get('ok')}")
        if not wait_count(k, r"newgame done", nd + 1, deadline_s=30, what="skin select done"):
            return 1
        with open(logpath(k), encoding="utf-8", errors="replace") as f:
            last = [line.strip() for line in f if "newgame done" in line][-1]
        log(f"i{k}: {last}")
        if want not in last:
            print(f"FAIL: slot {k}: expected '{want}'")
            return 1
        if not wait_count(0, rf"slot {k} caught up", 2, deadline_s=60, what=f"slot {k} caught up again"):
            return 1
    return 0


def packs_of(i):
    return cmd(i, {"cmd": "status"}).get("coop", {}).get("packs") or {}


def packs(n, hosted=False):
    if not hosted:
        for i in range(n):
            log(f"newgame i{i}: {cmd(i, {'cmd': 'newgame'}).get('ok')}")
        for i in range(n):
            if not wait_count(i, r"newgame done", 1, deadline_s=240):
                return 1
    for i in range(n):
        log(f"i{i} installed packs: {json.dumps(cmd(i, {'cmd': 'content.packs'}).get('packs'))}")
    if not hosted:
        log(f"host: {cmd(0, {'cmd': 'host', 'port': 47300})}")
    offers = packs_of(0).get("offers", [])
    log(f"host offers: {json.dumps(offers)}")
    if not offers:
        print("FAIL: the host offers no pack (launch with --packs 0:<pack folder>)")
        return 1
    ok = True
    for mode in ("flip", "oversize", "badfile", "escape"):
        log(f"tamper {mode}: {cmd(0, {'cmd': 'content.pack_tamper', 'mode': mode})}")
        before = count(1, r"join refused by the host")
        log(f"join i1: {cmd(1, {'cmd': 'join', 'port': 47300})}")
        if not wait_count(1, r"join refused by the host", before + 1, deadline_s=60, what=f"refusal ({mode})"):
            log(f"i1 packs: {json.dumps(packs_of(1))}")
            return 1
        refused = cmd(0, {"cmd": "status"}).get("coop", {}).get("mods", {}).get("refused", [])
        log(f"{mode}: host refused[0] {json.dumps(refused[0] if refused else None)}")
        if not refused or not any("pack" in x for x in refused[0].get("only_host", [])):
            print(f"FAIL: {mode}: no pack refusal on the host")
            ok = False
        time.sleep(2)
    log(f"tamper off: {cmd(0, {'cmd': 'content.pack_tamper', 'mode': 'off'})}")
    for k in range(1, n):
        before = count(k, r"Successfully caught up to host!", True)
        nd = count(k, r"newgame done")
        cu = count(0, rf"slot {k} caught up")
        log(f"join i{k}: {cmd(k, {'cmd': 'join', 'port': 47300})}")
        if not wait_count(k, r"Successfully caught up to host!", before + 1, True, 300, "catch-up"):
            log(f"i{k} packs: {json.dumps(packs_of(k))}")
            return 1
        pk = packs_of(k)
        log(f"i{k} packs after the join: {json.dumps(pk)}")
        got = {p.get("id"): p.get("hash") for p in pk.get("packs", [])}
        if pk.get("state") != "ready" or any(got.get(o["id"]) != o["hash"] for o in offers):
            print(f"FAIL: i{k} does not run the host's packs")
            ok = False
        log(f"newgame (skin) i{k}: {cmd(k, {'cmd': 'newgame', 'skin': k % 5}).get('ok')}")
        if not wait_count(k, r"newgame done", nd + 1, deadline_s=150, what="skin select done"):
            log(f"i{k}: skin select wait timed out; continuing")
        if not wait_count(0, rf"slot {k} caught up", cu + 1, deadline_s=120, what=f"slot {k} caught up"):
            return 1
        log(f"slot {k} caught up")
    log(f"host packs: {json.dumps(packs_of(0))}")
    for k in range(1, n):
        log(f"i{k} content.packs session_packs: {json.dumps(cmd(k, {'cmd': 'content.packs'}).get('session_packs'))}")
    return 0 if ok else 1


def twopc(host_port=47300):
    # i1 and i3 (second copies) start their own campaign at the biome select and auto-join.
    for i in (0, 2):
        log(f"newgame i{i}: {cmd(i, {'cmd': 'newgame'}).get('ok')}")
    for i in (0, 2):
        if not wait_count(i, r"newgame done", 1, deadline_s=240):
            return 1
    log("first copies' campaigns running; i1 and i3 start theirs and auto-join on their own")
    log(f"host i0: {cmd(0, {'cmd': 'host', 'port': host_port})}")
    end = time.time() + 120
    while time.time() < end and not cmd(0, {"cmd": "status"}).get("coop", {}).get("join_available"):
        time.sleep(2)
    log(f"join i2 (forwards i3): {cmd(2, {'cmd': 'join', 'port': host_port})}")
    skinned = set()
    end = time.time() + 600
    while time.time() < end:
        for k in (1, 2, 3):
            if k not in skinned and count(k, r"Successfully caught up to host!", True) >= 1:
                skinned.add(k)
                log(f"i{k} caught up; skin select: {cmd(k, {'cmd': 'newgame', 'skin': k}).get('ok')}")
        # Each joiner: its own campaign's newgame plus the joiner skin select (a select the game
        # already closed by itself ends as "gave up"; the skin is still checked in `players`).
        done = [k for k in (1, 2, 3) if count(k, r"newgame (done|gave up)") >= 2]
        slots = count(0, r"slot \d+ caught up")
        if len(done) == 3 and slots >= 3:
            log(f"all four in (host 'slot k caught up' lines: {slots})")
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


def coinfall(n):
    bad = 0
    host = None
    for i in range(n):
        s = cmd(i, {"cmd": "coinfall"})
        host = host or s
        same = (s.get("hands"), s.get("kingdom")) == (host.get("hands"), host.get("kingdom"))
        bad += not same
        screens = ["{id}:{owner}".format(**x) for x in s.get("screens") or []]
        print(f"i{i} {s.get('role')} slot {s.get('slot')} active {s.get('active')} {s.get('why_inactive') or ''}{'' if same else ' DIFFERS from the host'}")
        print(f"   hands {json.dumps(s.get('hands'))} kingdom {json.dumps(s.get('kingdom'))}")
        print(f"   screens {screens} front {s.get('front')} vote {json.dumps(s.get('vote'))} answers {json.dumps((s.get('table') or {}).get('answers'))}")
    return 1 if bad else 0


def steed_rows(i):
    """slot -> (pack/key or the vanilla type, net id) as instance i shows it."""
    co = cmd(i, {"cmd": "content.packs"}).get("co_op", {})
    return {s["slot"]: (s.get("id") or s.get("type"), s.get("net_id")) for s in co.get("steeds", [])}, co


def steeds(n, quiet=False):
    """Pack steeds must agree everywhere; vanilla types only for slots the host enforces."""
    host, _ = steed_rows(0)
    ok = True
    for i in range(n):
        rows, co = steed_rows(i)
        enforced = {r["slot"] for r in co.get("host_table", []) if r.get("enforce")}
        for slot, (what, net) in host.items():
            have = rows.get(slot, (None, None))
            pack = isinstance(what, str) or isinstance(have[0], str)
            if (pack or slot in enforced) and (have[0] != what or (isinstance(what, str) and have[1] != net)):
                ok = False
        if not quiet:
            print(f"i{i}: " + " ".join(f"{s}:{w}@{net}" for s, (w, net) in sorted(rows.items())) + f"  swaps={co.get('swaps')} errors={co.get('errors')} {co.get('last_error') or ''}")
    if not quiet:
        print("steeds: all agree" if ok else "FAIL: steeds differ from the host's")
    return 0 if ok else 1


def grant(slot, ty, n):
    r = cmd(0, {"cmd": "debug.grant_steed", "type": ty, "slot": slot})
    log(f"grant_steed {ty} to slot {slot}: {json.dumps(r)}")
    end = time.time() + 15
    while r.get("ok") and time.time() < end and steeds(n, quiet=True):
        time.sleep(0.5)
    return steeds(n) if r.get("ok") else 1


def slot_of(i, k, key):
    for p in cmd(i, {"cmd": "status"}).get("coop", {}).get("players", []):
        if p.get("slot") == k:
            return p.get(key)
    return None


def census():
    return [(cmd(i, {"cmd": "objects", "class": "Beggar"}).get("count"), cmd(i, {"cmd": "objects", "class": "Peasant"}).get("count")) for i in range(4)]


def twopc_play():
    ok = True
    # 1. Recruit by the forwarded copy (slot 3): camp coins at x -14..-19, then drop riding past
    #    the vagrants near x -6.
    before = census()
    log(f"census before (Beggar, Peasant) per instance: {before}")
    cmd(3, {"cmd": "move", "x": -20})
    end = time.time() + 40
    while time.time() < end and (slot_of(3, 3, "coins") or 0) < 3:
        time.sleep(1)
    log(f"i3 wallet after the coin pile: {slot_of(3, 3, 'coins')}")
    cmd(3, {"cmd": "move", "x": 0})
    drops = 0
    end = time.time() + 30
    while time.time() < end:
        x = slot_of(3, 3, "x") or -99
        if x > -8.5 and drops < 2:
            log(f"drop at x {x:.2f}: {cmd(3, {'cmd': 'drop'})}")
            drops += 1
            time.sleep(0.4)
        if x > -1:
            break
        time.sleep(0.25)
    time.sleep(6)
    after = census()
    wallets = [slot_of(i, 3, "coins") for i in range(4)]
    log(f"census after: {after}; slot 3 wallet per instance: {wallets}")
    if not (len(set(after)) == 1 and after[0][1] > before[0][1] and len(set(wallets)) == 1):
        print("FAIL: recruit by the forwarded copy not seen the same on all 4")
        ok = False
    # 2. The forwarded copy leaves, then auto-rejoins through its relay.
    host_caught = count(0, r"slot 3 caught up")
    i3_caught = count(3, r"Successfully caught up to host!", True)
    log(f"i3 leave: {cmd(3, {'cmd': 'leave'})}")
    if not wait_count(0, r"forward: sub-peer \d+ of conn \d+ closed by its relay", 1, deadline_s=30, what="host sees the forwarded copy leave"):
        ok = False
    # The host's "slot 3 caught up" comes after the joiner's skin select, so pick the skin as soon
    # as i3's game says it caught up.
    if not wait_count(3, r"Successfully caught up to host!", i3_caught + 1, player=True, deadline_s=240, what="forwarded copy caught up again"):
        return 1
    log(f"forwarded copy caught up again; skin select: {cmd(3, {'cmd': 'newgame', 'skin': 3}).get('ok')}")
    if not wait_count(0, r"slot 3 caught up", host_caught + 1, deadline_s=60, what="host: slot 3 caught up again"):
        return 1
    time.sleep(3)
    for i in range(4):
        print(f"  i{i}: " + " ".join(f"{p['slot']}:{p['x']:.2f}/m{p['model']}" for p in cmd(i, {"cmd": "status"})["coop"]["players"] if p.get("x") is not None))
    # 2b. Every copy moves its own monarch (short moves near camp); all 4 must agree on every x.
    for i, x in ((0, -9.0), (1, -5.0), (2, -10.0), (3, -3.0)):
        cmd(i, {"cmd": "move", "x": x})
    time.sleep(6)
    rows = [{p["slot"]: p["x"] for p in cmd(i, {"cmd": "status"})["coop"]["players"] if p.get("x") is not None} for i in range(4)]
    spread = max(max(r[k] for r in rows) - min(r[k] for r in rows) for k in range(4))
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
        lost = [cmd(i, {"cmd": "rules"}).get("has_lost") for i in range(4)]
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


def main():
    a = sys.argv[1:]
    if not a:
        print(__doc__)
        return 2
    if a[0] == "join":
        off = int(a[a.index("--skin-offset") + 1]) if "--skin-offset" in a else 0
        return join(int(a[1]), off, "--host-loaded" in a)
    if a[0] == "twopc":
        return twopc()
    if a[0] == "packs":
        return packs(int(a[1]), "--hosted" in a)
    if a[0] == "rejoin":
        return rejoin()
    if a[0] == "refusals":
        return refusals(int(a[1]) if len(a) > 1 and a[1].isdigit() else 5, "--host-loaded" in a)
    if a[0] == "steeds":
        end = time.time() + 5
        while time.time() < end and steeds(int(a[1]), quiet=True):
            time.sleep(0.5)
        return steeds(int(a[1]))
    if a[0] == "coinfall":
        return coinfall(int(a[1]))
    if a[0] == "grant":
        return grant(int(a[1]), a[2], int(a[3]))
    if a[0] == "twopc-play":
        return twopc_play()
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
