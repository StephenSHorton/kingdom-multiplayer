# Soak: fake clients against a real host

`crates/kmp-fakeclient` runs fake joining clients with no game process. Each fake speaks our
transport (kmp-net over 127.0.0.1 UDP) and, inside it, the game's own joiner protocol, rebuilt from
our traffic captures (docs/design/CAPTURE-NOTES.md). `tools/soak.ps1` starts one real host instance
through `kmp-rig`, adds N fakes, measures the host, and writes a report. This is how the player cap
(M8) gets set.

## kmp-fakeclient

```
kmp-fakeclient run --host 127.0.0.1:47300 --count N --duration S [--move-pattern sweep|pace|wander|still]
               [--join-timeout S] [--stagger-ms 500] [--report fakes.json] [--sample-s 5]
               [--amp 5] [--speed 2.9] [--pause-ms 2000] [--step-ms 105] [--hb-ms 1050] [--frame-ms 16]
               [--start-x -79] [--no-skin] [--mod-version V] [--build-sha HEX] [--game-proto N] [--name fake]
kmp-fakeclient walk <capture.bin>...     # checks the host-stream parser against real captures
kmp-fakeclient version
```

- `--mod-version` and `--build-sha` must match the host exactly (kmp-net HELLO checks). `--mod-version` is the host's full loader version, `status.build.loader_full` (e.g. `0.2.0-5b0c364a`); the default (the bare crate version) is refused.
  - The defaults are kmp-loader's Cargo version and the GameAssembly sha256 in TARGET.md.
  - `soak.ps1` passes the host's own values from `status.build`.
- `--game-proto` is the protocol version in the game's own handshake (code 40). Since M7 a modded
  host runs `kmp_net::wire::modded_game_proto(9)` = 1263337737 and denies a joiner that sends the
  vanilla 9 ("Denied incoming join due to invalid client protocol version"). That is the default;
  `soak.ps1` passes the host's value from the `protover` command.
- `--duration` is the steady phase. It starts once every fake is ready or failed, or has hit
  `--join-timeout`. All fakes stop together at its end and close their kmp sessions.
- The exit code is 0 only if every fake reached `ready`.
- Output:
  - stdout: phase changes, plus one aggregate sample line every `--sample-s`.
  - `--report`: JSON per fake with phase times, counters, steady-state rates, heartbeat RTT,
    messages in by code, partial walks, puppets and events.

### What one fake does

1. Connects to kmp-net: HELLO, then WELCOME.
   - If the WELCOME peer list holds only the host, the fake is the **first joiner** (slot 1, the
     game's own P2). Otherwise it is a **later joiner** (slot 2+).
2. Sends the bare connect packet (the single byte 0x14, STEAM_CONNECT with no count prefix).
   Then it waits for the host's STEAM_CONNECT.
   - A queued peer waits here until the host admits it.
3. On host 20: handshake 40 (`i32` game protocol, `--game-proto`; `i32 2` platform) plus a heartbeat.
4. On 41: static RPC 1153, then 84 (world sync request).
   - The first joiner sends the 20-byte body that a real first joiner sent; later joiners send it
     empty, as the real third peer did.
5. On a complete 85 (world sync): 42 (catch-up request).
6. On 45 (catch-up complete): static RPC 1056, then the skin select pair 62/62 (first joiner only),
   then 46 (client ready), then static RPC 1028.
   - If 45 is ever hidden behind an unknown message, a later post-catch-up message (60/80/83/87/120)
     stands in for it.
   - With neither, 46 goes out after `--catchup_timeout` (90 s), flagged `catchup_inferred`.
7. Ready. From here the fake:
   - Sends heartbeat 30 (`u32` ms clock) every 1050 ms and echoes each host 30 as 31.
   - Sends its monarch as code 100 on P2's fixed id 901, function 20. The host remaps 901 to the
     peer's slot block.
     - The body is `[u8 flags][i16 x]...`. Flag bit 0 = x, bit 1 = one byte (27/28 seen), bit 3 = a
       facing byte.
     - `x_wire = trunc(x * 32767 / 800)`, checked against host-reported positions.
     - The first message is the full state (`0x0b`). Walking steps every 105 ms carry `0x01` x.
       A stop carries `0x09` x facing.
     - The spawn x comes from the host's static RPC 1003 (`f32`). The default is -79.
   - Answers every kmp `OP_PUPPET` control frame with `OP_READY`, so the host starts relaying other
     players' monarchs to it.
   - Counts code-100 messages for ids 800-899 as relayed traffic.

Patterns:
- `still`: heartbeats only.
- `sweep`: walk ±amp, stop, pause 2 s, walk back. This is close to a person walking about.
- `pace`: like sweep with no pause, so position traffic never stops (worst case).
- `wander`: random short walks.

The batch is flushed every `--frame-ms`, as one packet `[i16 count][messages]`, like the game's
per-poll flush.

### Checked offline

- `tools/build.ps1 test --package kmp-fakeclient` runs 5 tests:
  - Joiner packets byte-equal to captured ones: handshake, 1153 (both bodies), 84, 1056+46, 1028,
    acks, skin select, and the three position forms.
  - The x scale.
  - The walker on every host code.
  - A scripted kmp-net host on the loopback hub. It runs one and then two fakes through the whole
    join and checks:
    - message order (`40 70 84 42 70 62 62 46 70` first joiner, `40 70 84 42 70 46 70` later);
    - heartbeat rate and echoes;
    - READY answer;
    - positions within spawn ±amp at ~105 ms steps;
    - `still` sends only the one full-state message.
- `kmp-fakeclient walk` over **every** recorded `capture.bin` (41 files, M3/M4 runs, ~120k packets
  both ways) walks 100% of packets with no trailing bytes. The only exceptions are the bare connect
  byte, which is identified separately.
  - Host codes covered: 20 30 31 41 43 44 45 50 60 70 80 83 85 87 90 100 110 111 112 120.
  - Lengths:
    - fixed sizes as in CAPTURE-NOTES;
    - 70 = `5 + u16@3`;
    - 90/100 = `6 + u16@4`;
    - 87 = `3 + u16@1`;
    - 85 = `19 + u32@15`;
    - 110 = `[i16 pool][i16 count]` items `[i16][i16 id][u8][i32][i16][u8][u8 n]` + n ×
      (`u16`-prefixed name, `u16`-prefixed data).

## tools/soak.ps1

```
powershell -NoProfile -ExecutionPolicy Bypass -File tools\soak.ps1 -Fakes 2 -Duration 120 [-Pattern sweep]
    [-Port 47360] [-BasePort 47180] [-HostDelay 180] [-Baseline 30] [-After 15] [-SampleSec 5]
    [-MaxPlayers 0] [-Fps 0] [-Dll path] [-FakeArgs "--amp 8"] [-RigAttempts 30] [-ProfilePrefix soak]
```

1. **Snapshot.** Copies `target\release\{version.dll, kmp-rig.exe, kmp-fakeclient.exe}` into
   `%LOCALAPPDATA%\kingdom-multiplayer\soak\soak-<unix>\bin`. It builds nothing, so build first:
   `tools\build.ps1 build --release --package kmp-fakeclient --package kmp-rig`.
2. **Launch.** Runs `kmp-rig launch --count 1 --dll <snapshot> --max-players <M>`.
   - The rig holds the rig mutex, checks the GameAssembly sha, installs the dll under the mutex,
     and mutes and isolates the instance.
   - The script retries while another agent's run holds the mutex.
   - `-ProfilePrefix` (default `soak`) gives the host its own profile (`profiles/soak0`), so it
     starts a fresh campaign even when another agent seeded `rig0` with a save.
   - `-MaxPlayers 0` means `min(12, max(4, Fakes + 1))`; 12 is the hard limit (kmp-rig refuses more). `--max-players` is a kmp-rig option that writes
     `max_players` into the instance's kmp.toml.
3. **Host.** Sends `newgame`, waits for `newgame done`, waits `-HostDelay` s (TESTING.md), sends
   `host`, then waits for `join_available`.
   - It talks to the control port directly over TCP (127.0.0.1:BasePort), not through
     `rig\current`.
   - It refuses to go on if the host's `loader_sha256` is not the snapshot's.
4. **Phases.** Samples every `-SampleSec` through four windows:
   - `baseline`: hosting, no clients;
   - `join`: until every fake is ready;
   - `steady`;
   - `after`: the fakes have closed.
5. **Each sample** records:
   - `ping.ticks`: two tick hooks per frame, so fps = Δticks / 2 / Δt;
   - process CPU time and working set;
   - the main-thread `status` round trip, a hitch indicator;
   - `net.stats` bytes and packets;
   - `np.counters.relayed_msgs` and `routed_pkts`.
6. **Teardown.** Kills the rig run only if `rig\current` is still this run. Then it copies
   `isolation.txt`, `dll.txt`, `Player.log` and `kmp.log`, and reports `game_processes_left`.
7. **Report.** Writes `report.md`, `report.json`, `samples.csv`, `fakes.json`, `fakes.log`,
   `net-final.json` and `status-final.json`.

Limits of the measurement:
- Frame time is an average from the tick counter. The loader has no per-frame histogram.
- With vsync (default `-Fps 0`) the frame rate is capped, so headroom shows as CPU, not fps.
- The host writes `capture.tsv`/`capture.bin` for every packet in test mode. That adds disk I/O
  per packet, so the numbers are slightly pessimistic.
- One PC: the fakes, the host and loopback UDP share the CPU.

## Live runs

### soak-1796991797 (2026-12-11): 1 host + 2 fakes, sweep, 90 s steady

- **Setup.**
  - Loader caaed468 (target\release at the time), rig run `run-1796991797`, `max_players` 4.
  - Default vsync: 144 Hz on this PC.
  - Fresh campaign. `host` came 180 s after `newgame done`.
- **Joins.** Both fakes went through the real host's join path with no game client.
  - fake0: peer 2, slot 1, ready 1.2 s after its connect.
  - fake1: peer 3, slot 2, queued while fake0 joined, admitted as slot 2 (net id 800), ready
    3.0 s after its connect.
  - Each received a ~74.7 KB world sync in one chunk.
  - Host Player.log: "Client connected!" ×2 and "Catchup Complete!" ×2. 0 "Exception:", 0 "unknown
    connection", 0 "non-network activated", 0 "Failed to call remote method".
  - Host np events: `peer 3 (slot 2) caught up; 1 other client(s)`, `peer 2: puppet 800 ready`,
    `peer 3: puppet 800 ready`. The fakes' OP_READY reached the host and relays started.
- **Steady state.** Host np counters at the end:

  | counter | value |
  |---|---|
  | routed_pkts | 2242 |
  | relayed_msgs | 1069 |
  | crpc_remapped | 542 |
  | swapped_dispatch | 765 |
  | route_fallback | 0 |
  | rec_mismatch | 0 |
  | dispatch_exceptions | 0 |
  | invariant_fires | 0 |
  | partial_walks | 2 |
  | relay_held | 1 |

  - `partial_walks` 2 is the known code-40 handshake: kmp-loader's `msg_len` does not know code 40;
    STATUS open item.
  - `relay_held` 1: a relay during the join.
  - kmp: 0 violations, 0 send errors.

| window | s | fps | frame ms | host CPU % of one core | status RTT ms p50/max | host game B/s out / in | relayed msg/s | routed pkt/s |
|---|---|---|---|---|---|---|---|---|
| baseline (hosting, no clients) | 30 | 143.7 | 6.96 | 35 | 3/7 | 0 / 0 | 0 | 0 |
| steady, 2 fakes | 90 | 143.7 | 6.96 | 72 | 4/7 | 675 / 155 | 11.8 | 23.9 |
| after both left | 10 | 143.8 | 6.95 | 92 | 5/5 | 0 / 0 | 0 | 26.1 |

Per fake, steady:

| fake | in B/s | out B/s | msgs in/s | relayed in/s | game heartbeat RTT p50/max (ms) |
|---|---|---|---|---|---|
| fake0 | 437 | 78 | 42.6 | 6.0 | 24/43 |
| fake1 | 426 | 80 | 36.5 | 5.9 | 24/59 |

- Every host heartbeat was echoed.
- Each fake received the other's monarch about 6 msg/s through the host relay. That is the
  `sweep` duty cycle of the ~9.5 msg/s walking rate.
- Partial walks on the fakes: 0.

**Findings for the loader owner (M5), not fixed here:**
1. **Per-peer leave is missing (confirmed live).** Both fakes closed their kmp sessions and the host
   logged `peer 2 left` / `peer 3 left`. Even so:
   - `np.peers` still listed both as admitted and caught up.
   - The router kept `host_hasClientConnected` / `host_hasClientCaughtUp` true.
   - `routed_pkts` kept climbing at about 26/s with no peer connected.
   - Host CPU went up after the leave (92% of one core against 72% with the clients).
2. **Host CPU doubles with two clients** (35% to 72% of one core) while the frame rate stays at the
   vsync cap. In test mode part of that is the per-packet capture writes. `getter_overrides`
   reached 963k in about 2 minutes, which is the flag-getter hooks firing every frame.

### soak-1796992211: not run (rig busy)

- It waited 30 launch attempts (about 35 minutes) while another agent's run held the rig mutex.
- It killed nothing, because `rig\current` named the other run.
- `-RigAttempts` sets how many attempts the script makes.

### soak-1796994361 (2026-12-11): 1 host + 3 fakes, pace, 120 s steady

- **Setup.**
  - Loader e55cf3ff, the M5 build in target\release at the time; it reports the per-peer `leaves`
    counter.
  - Rig run `run-1796994852`, `max_players` 4.
- **Joins.** All three fakes were admitted one after another and reached ready:
  - slot 1: 1.15 s after its connect;
  - slot 2 (net id 800): 3.0 s;
  - slot 3 (net id 810): 4.7 s.
  - Each got a ~74.3 KB world sync and two puppets (the other two fakes), and answered READY:
    `ready_msgs` 6.
  - This is the first live use of slot 3 / the 810 block.
  - Host Player.log: "Client connected!" ×3, "Catchup Complete!" ×3, 0 exceptions / unknown
    connection / non-network activated / failed remote method.
- **Host sees the fakes walk.** Its own `status.players` x for slots 1-3 moved with the fakes'
  `pace` walks, e.g. `1:-82.32 2:-78.81 3:-75.28`, then `1:-77.73 2:-83.45 3:-77.3`.
- **Host np counters:**

  | counter | value |
  |---|---|
  | routed_pkts | 2973 |
  | relayed_msgs | 6823 |
  | crpc_remapped | 2282 |
  | leaves | 3 |
  | route_fallback | 0 |
  | rec_mismatch | 0 |
  | partial_walks | 0 |
  | dispatch_exceptions | 0 |
  | invariant_fires | 0 |
  | id_window_violations | 0 |
  | relay_held | 3 (joins) |

  kmp: 0 violations.
- **After the fakes closed.** The `leaves` counter reached 3, slots 2-3 were gone from
  `status.players`, and `routed_pkts` stopped (0/s in the after window). The M5 build fixes the
  leave gap seen in the first run.
- **Isolation.** 0 save-tree changes, registry restored, audio peak 0, our run's game processes
  left: none.
  - The one KingdomTwoCrowns.exe alive at the end belonged to another agent's run, which started
    right after ours (`rig\current` = run-1796995274).

| window | s | fps | frame ms | host CPU % of one core | status RTT ms p50/max | host game B/s out / in | relayed msg/s | routed pkt/s |
|---|---|---|---|---|---|---|---|---|
| baseline | 30 | 143.8 | 6.95 | 82.5 | 6/8 | 0 / 0 | 0 | 0 |
| steady, 3 fakes pacing | 120 | 143.7 | 6.96 | 71.8 | 5/19 | 939 / 338 | 54.7 | 23.1 |
| after | 10 | 143.8 | 6.95 | 100.5 | 3/7 | 0 / 0 | 0 | 0 |

| fake | slot | in B/s | out B/s | msgs in/s | relayed in/s | heartbeat RTT p50/max (ms) |
|---|---|---|---|---|---|---|
| fake0 | 1 | 594 | 118 | 57.2 | 18.9 | 22/43 |
| fake1 | 2 | 498 | 118 | 47.7 | 18.9 | 24/52 |
| fake2 | 3 | 535 | 117 | 47.7 | 18.8 | 23/43 |

- With `pace`, each fake sends ~9.5 position msg/s without pause. Each receives the other two
  fakes' monarchs at ~18.9 msg/s, so relay fan-out is N·(N−1)·9.5 msg/s on the host (57 at N=3;
  measured 54.7).
- **Per client:**
  - the host sends about 300 B/s of game data (plus relays);
  - each client sends ~118 B/s;
  - one join costs ~75 KB.
- **CPU:** the host's CPU figure swung between windows (82% baseline, 72% steady, 100% after) on a
  PC also running other agents' builds and game instances. It does not separate our load from
  theirs. The frame rate stayed at the 144 Hz vsync cap throughout, and the main-thread `status`
  round trip stayed under 20 ms.
- **For the cap:** 3 clients are nowhere near a limit on traffic or frame rate. The next steps are
  uncapped frames (`-Fps 1000`), to see frame-time headroom, and N up to the id-block
  limit (`MAX_SLOT` 11, ids up to 898) with `-MaxPlayers`.

## Player cap ladder (2026-12-11, build 27314101, merged master with M7)

All runs: one real host through `soak.ps1`, `-Fps 1000` (vsync off, so frame time is not hidden
by the 144 Hz cap), `-Pattern pace` (worst case: every fake walks without pause, ~9.5 position
msg/s each), own profile prefix `soak` (fresh campaign), loader 1dcae0a4... (the merge plus the
hard cap; `max_players` default still 4 in that build, `-MaxPlayers 12` passed). Frame time is the
tick-counter average; compare a run's steady window with its own baseline (CPU and fps moved
between runs with other load on the PC).

**Fix needed first:** since M7 the host's game handshake runs `NetworkProtocolVersion`
1263337737, and the fakes still sent the vanilla 9, so every fake would have been denied. The value
now comes from `kmp_net::wire::modded_game_proto`, shared by kmp-loader and kmp-fakeclient
(`--game-proto`; soak.ps1 passes the host's `protover`).

| run | fakes (players) | baseline frame ms | steady frame ms | change | relayed msg/s | host out / in B/s | ready | errors |
|---|---|---|---|---|---|---|---|---|
| soak-1797015251 | 4 (5) | 1.70 | 2.08 | +22% | 111 | 1169 / 461 | 4/4 | 0 |
| soak-1797015680 | 8 (9) | 1.62 | 2.16 | +33% | 512 | 2134 / 907 | 8/8 | 0 |
| soak-1797016105 | 11 (12) | 1.68 | 2.21 | +32% | 1015 | 3217 / 1258 | 11/11 | 0 |
| soak-1797016548 | 12 (13) | 1.67 | 2.20 | +32% | 1000 | 3095 / 1240 | 11/12 | 12th refused `Full` |
| soak-1797017962 (final build, cap 8) | 7 (8) | 1.78 | 2.35 | +32% | 393 | 2216 / 814 | 7/7 | 0 |

- **Errors** = host Player.log "Exception:", "unknown connection", "non-network activated",
  "Failed to call remote method", plus np `dispatch_exceptions`, `invariant_fires`,
  `id_window_violations`, `route_fallback`, `rec_mismatch`, `partial_walks`, `crpc_dropped`, and kmp
  violations: all 0 in every run. Every fake reached ready, every world sync ~74 KB, joins about
  1.6 s apart, heartbeat RTT p50 20-25 ms.
- Host `send_errors` (5 / 32 / 56 / 47): `UnknownPeer` on relays to peers that had just left, at
  the end when all fakes close at once (the event ring shows them after the `leaving` lines). They
  scale with N because of the leave fan-out. While peers were connected no relay was lost: in
  every run's steady window each fake's relayed-in rate is 98.6-99.4% of the other fakes'
  position-send rate (`fakes.json` `steady`), the same at 4, 8 and 11 fakes (the gap is the window
  edges, not growing with N), and the 12-instance run read host `send_errors` 0 mid-session.
- Relay fan-out is N·(N−1)·9.5 msg/s as predicted (11 fakes: 1045 predicted, 1015 measured). Host
  game traffic at 12 players: ~3.2 KB/s out, ~1.3 KB/s in.
- **Frame time never got near doubling.** It rose ~0.4-0.55 ms (to ~2.2 ms, ~450 fps uncapped) and
  stayed flat from 8 to 11 fakes. No stop condition fired. The binding limit is the id blocks:
  slots 0..11 (`nplayer::MAX_SLOT` 11; ids 800..898), so `MAX_PLAYERS` = 12. The 13-player run
  shows the hard cap working: the 12th fake got kmp `Full` and the other 11 played on.

### soak-1797014608: aborted at launch (my own fault)

- A `tail -f` I ran on `soak.log` locked the file, so the script's first log write after the rig
  launch threw and it tore down. isolation.txt clean (registry restored, audio peak 0, no process
  left). The log writer now ignores write errors.

### Real instances: 12 game processes, one session (run-1797016961)

- Loader 1dcae0a4... (the same build as the ladder: default still 4, `--max-players 12` passed).
  The final build 472b2004... (default 8) ran only the 7-fake confirmation soak.

- `kmp-rig launch --count 12 --fps 30 --max-players 12 --profile-prefix kmpx`, then
  `drive.py join 12`. RAM: 12 instances took ~15 GB private (system free 36 → 28 GB); GPU
  14.4 of 16.3 GB, so the GPU, not RAM, is this PC's limit for more instances.
- All 11 clients joined one after another (~19 s each, "slot k caught up" 1..11 on the host).
- Each instance walked its monarch to its own x (`move`). 20 s later all 12 instances reported all
  12 slots at the same x (within 0.1), each with its own steed object (host type 8, others 9).
- Every instance: 0 exceptions, 0 "already in pool", 0 "no object with that ID", 0 failed remote
  calls, 0 denied, 0 kmp ERROR. Host: `dispatch_exceptions` 0, `invariant_fires` 0,
  `id_window_violations` 0, `route_fallback` 0, `rec_mismatch` 0, `crpc_dropped` 0, send errors 0.
  Host and client 11 held the 30 fps cap.
- isolation.txt: 0 changes, registry restored, audio peak 0.0000, no game process left.
- Not covered at 12: gameplay beyond join + walk (recruit, build, crown loss, boat were proven
  with up to 6 instances in the gaps pass).

### Cap decision

- Hard limit in code: `nplayer::MAX_PLAYERS` = `MAX_SLOT + 1` = 12. kmp.toml values above it are
  clamped with a warning; kmp-rig refuses `--max-players` above 12; `id_window` uses the same
  limit; the Steam lobby member limit and `cap` tag follow the clamped value.
- **Default `max_players` = 8** (`config::DEFAULT_MAX_PLAYERS`, tools/kmp.default.toml). The host
  held 12 with headroom, but 8 keeps a margin under the hard limit while play past 6 players is
  only proven for join + movement. A host can set up to 12.
- Raising the hard limit means more id blocks (another fixed-id range per slot), not a bigger
  number.
