# What Stephen's earlier multiplayer mods teach this project

Sources (read-only):
- `C:/Users/4step/projects/pitt-multiplayer`: Project P.I.T.T., a Godot 4.7.2 / GDScript game, Steam co-op for up to 10 players.
- `C:/Users/4step/projects/ww-multiplayer-v030`: Wind Waker on Dolphin, with a Go app, a TCP server and injected PowerPC C.
- `C:/Users/4step/projects/fc6-coop`: raising Far Cry 6's 2-player co-op cap, using a Rust proxy DLL.
- `C:/Users/4step/projects/Rimworld-Multiplayer`: Stephen's fork of the lockstep RimWorld MP mod, used here only for the lockstep tradeoff.

Paths below are relative to each repo's root unless written out in full.

## 0. Two kinds of problem

| Repo | Problem | What carries over |
|---|---|---|
| pitt, ww | **Adding** multiplayer to a single-player game. They built their own transport, lobby, sync and late join. | Architecture, protocol, testing and release patterns. |
| fc6 | **Raising a cap** on netcode the game already has. | The method: list every place the cap is enforced, then use a logging proxy before patching anything. |
| RimWorld | Lockstep instead of state sync. | Mainly a warning about what lockstep costs. |

Kingdom Two Crowns already has 2-player co-op, both local split screen and online. So in shape it is the fc6 problem (find where the "2" lives and raise it). But the game's netcode and its split-screen code may assume exactly 2 everywhere (camera, UI, input, player slots). If they do, the work becomes pitt-shaped: our own transport and sync for players 3 and up. Do the fc6-style recon first, then decide.

## 1. Languages and tooling by repo

| Repo | Languages | Notes |
|---|---|---|
| pitt | GDScript (loader and mod), PowerShell (install, tests, release), Python (contract check, overlap check, lints, manifest validation) | The game's own language was required, so this is not Rust. |
| ww | Go (app, server, mod runtime `wwapi`, dev tools `wwdev`), C built with devkitPPC (injected blob and REL), Wails + WebView2 (desktop app), Python (blob build) | Windows and macOS. Reads and writes Dolphin's memory through `ReadProcessMemory` on Windows and `task_for_pid` on macOS. |
| fc6 | **Rust** cdylib (the proxy DLL, plus `fakeorig` and `loadtest` helper crates), Python with `pefile` (generates the export stubs, PE and string scans), PowerShell (install, uninstall, headless Ghidra import) | **Stephen chose Rust for the native proxy DLL case.** |
| RimWorld | C# with Harmony, LiteNetLib (upstream) | .NET 10 on RimWorld 1.7. |

For Kingdom, this points to a Rust native layer (proxy or loader DLL, hooks, transport, lobby), with PowerShell and Python around it for tooling. How managed-side hooks get into IL2CPP code (Rust calling the IL2CPP API, or a BepInEx/MelonLoader-style host) is a separate decision.

## 2. Loader and injection

| Repo | Technique |
|---|---|
| pitt | `override.cfg` `[autoload]` line pointing at an absolute path, which loads `PittAPI` after the game's 20 autoloads and before the menu. Script extensions use `take_over_path`, and these stack. A BLOCKED list refuses autoloads and scripts that are already loaded. See `docs/API-DESIGN.md` §0 facts F1-F4 and §4. |
| ww | The user's own disc is patched with a C blob (core + mp mod) and a REL module. The Go side then talks to the game through a fixed-address "mailbox" in emulated RAM. A strict contract (`wwapi.CheckContract`: game ID, WWMB header ABI/layout, `BlobHash` of the read-only sections) refuses a disc or save state from another build. See `docs/01-architecture.md`, `docs/03-code-injection.md`. |
| fc6 | **Proxy DLL**: rename `bin/upc_r2_loader64.dll` to `upc_r2_loader64_orig.dll` and drop in a Rust cdylib with the same name. `tools/gen_exports.py` reads the real export table with `pefile` and generates `proxy/src/exports.rs`. In it, each of the 89 exports is a naked `jmp [ORIG_x]` trampoline, except the 11 that are hooked in `lib.rs`. `resolve()` fills every slot at `DllMain` attach and logs `unresolved=N`. Settings come from `%LOCALAPPDATA%\fc6coop\override.ini`, and the log goes to `upc_proxy.log`. The hook copies the game's struct and changes only `maxSize`, so the game's own memory is never written. |

Carry-over to Unity IL2CPP:
- The fc6 proxy pattern applies directly: generated trampolines, a few hooks, a log, an ini override, and install/uninstall scripts. Which DLL to stand in for is an open question (§9). Candidates from general Unity-modding knowledge, not from these repos and unverified for this build: `winhttp.dll` / `version.dll` (the BepInEx/Doorstop approach), or a plugin such as `steam_api64.dll`.
- Keep pitt's **contract self-check**, written for IL2CPP. pitt's `loader/core/contract.gd` holds `"feature|target|kind|member"` entries. Any missing member turns off only its feature (`ERR_UNAVAILABLE`), and `tools/contract_check.py` checks the same list against the decomp. For Kingdom, check class, method and field names against `global-metadata.dat` / the IL2CPP API at runtime. This matches TARGET.md's "resolve by name, never hardcode RVAs".
- **Extensions are inert unless a session is live.** In pitt, the first line of every override is the vanilla path. With the mod installed, single-player behaviour must be unchanged (pitt test `H-SP1`).

## 3. API shape: commands, events, stable ids

The core of pitt's PittAPI (README "API reference", `docs/API-DESIGN.md` §6):
- **Commands**: every state change goes through `api.commands`. A command has `register(name, handler, {schema, cheat, authority_only, scope, replicate})` and `execute(...)`, which returns a result object with `{id, ok, value, error, code, done, completed}`. Mods must check `done` or await `completed`. Locally a command finishes at once; in MP it finishes when the host replies, so mod code works unchanged once multiplayer is on. The wire envelope is `{v, id, name, args, mod, origin, t}`. Scope `local` versus `authority` decides whether a client's command runs on the host. Remote envelopes go through `dispatch_remote(env, sender)`, which re-runs every gate and **takes the origin from the transport, never from the payload**.
- **Events**: JSON-safe `{name, payload, seq, t_ms, origin, source}`, with wildcards and priorities. Events emitted while host state is being applied are tagged `source:"net"` (`begin_apply` / `end_apply`), so mods can tell "the host changed it" from "my world changed it".
- **Stable integer ids**: authority-allocated for pooled or spawned objects. Fixtures get key-hashed ids that are identical on every peer. Players get slots 1..999, and the local player is 1.
- **One seam for authority**: `core/authority.gd`. The MP mod installs `MpAuthority` through `api.net.install_authority`, and only one mod may `"provides": ["net"]`.
- **Error isolation**: mod states FAILED or QUARANTINED, `ErrorGuard`, and a per-mod quarantine threshold.
- **One file touches game globals**: `game/game_adapter.gd` is the only file that reads or writes them. It is faked in headless tests (`FakeGameAdapter` extends the real adapter).

ww has a similar mod runtime: `wwapi` with manifest, resolver and supervisor. The multiplayer and co-op features are mods on it, and its docs are `docs/api/00-design.md`..`03-writing-a-mod.md`.

Carry-over: build "KingdomAPI" the same way, with the Rust core owning commands, events, ids, the authority seam and the contract check. Kingdom objects (coins, subjects, buildings, mounts, Greed) need stable ids that both sides agree on. Kingdom's own netcode presumably has an id scheme already, so look for it first.

## 4. Transport and lobby

| | pitt | ww |
|---|---|---|
| Topology | Star. The host relays, and peer ids, slots and names are host facts. | Star. A TCP server on the host (port 25565) relays to everyone. |
| Transport | A `Transport` interface (`net/transport.gd`) with Steam, ENet and Loopback implementations. It uses the raw packet API, with no RPCs and no engine replication, because game node paths are not deterministic and every byte must pass our validator. | TCP with `[type:1][len:2][data]` framing. Each connection has a role: player, co-op, lobby, enemy host, or enemy client. |
| Channels | ch0 reliable control plus the one ordered host-to-client stream; ch1 bulk snapshot; ch2 unreliable avatars and bodies; ch3 reliable world lifecycle. The host flushes state before every command reply (R20). | One TCP stream for each connection role. |
| Framing | Byte 0 is the frame kind (JSON, zstd JSON, binary avatar, snapshot chunk, body frames). Every message carries `sid` (session id), and ch0 carries a `seq`. There is a per-channel whitelist of kinds, size caps, and per-peer rate limits. | Message letters J/H/W/R/P/M/L/D/C/K/Q/O/B/E/X/S. Protocol version and role are in `H`. |
| Handshake | `hello{proto, versions, mods_hash}` is answered by `welcome` or by `reject{version \| mods \| full \| ending \| protocol}`. `mods_hash` = sha256 of the sorted `id@version` of `client_required` mods. | The protocol version goes in the hello (`H`); the server refuses with an `R` reject that carries a code and a reason. The protocol is bumped on each wire change. |
| Lobby | A friends-only Steam lobby (`lobby/steam_lobby_service.gd`) for up to 10 players. There are also `dev_lobby_service` (ENet) and `fake_lobby_service` (tests). Main-menu injection adds a Multiplayer button. | Desktop app lobby (24 members), join codes (Crockford base32 of IPv4:port with a GF(32) check symbol), and a LAN UDP beacon. IPs are redacted on screen. No NAT traversal, so players need port forwarding or Tailscale/Radmin. `docs/10-lobby.md`. |
| Liveness | ping/pong at 2 Hz; 15 s of silence drops the peer. | K/Q heartbeat. |

Carry-over: Kingdom already ships Steamworks.NET, GOG Galaxy and PlayFab Party. If the game's own session layer can be widened, use it. If not, our own Rust transport needs:
- a Steam transport for release (Steam Networking Sockets / lobbies through `steam_api64`);
- a localhost UDP or ENet-like transport for tests;
- an in-process loopback with fault injection.

Copy pitt's validator discipline: sid, seq, whitelist, caps, rate limits, and the origin taken from the transport.

## 5. Sync model

- **pitt, host-authoritative state sync.**
  - MP1 had "shared progression, private physics".
  - MP2 is "one host-simulated world": clients show puppets about 100 ms behind with Hermite interpolation, there is an adaptive per-client byte budget and priority selection, and grabbed objects get predicted ownership handed over.
  - Money and unlocks belong to the host. Client-local money writes are reverted within a frame (a "money clamp").
  - Purchases are re-validated on the host.
  - Docs: `docs/mp/MP-DESIGN.md` §6, `docs/mp/MP2-DESIGN.md`.
- **ww, host-authoritative mirror.**
  - Each player runs their own game. Poses are relayed at about 60 Hz.
  - The host's enemies are the real ones; clients run "mirror" copies, and a hit from any player is applied by the host's own damage code.
  - Co-op progress (flags and switches) is merged by an explicit per-class policy (`docs/08-coop-design.md` §3, §6).
- **RimWorld, lockstep.**
  - Only commands go over the wire, and every game simulates the same thing.
  - The cost is huge determinism and forensics machinery. `CLAUDE.md` §"Time & Desync" covers it: Rand state per tick, checksum "lanes", entity leaf diffs, Rand attribution, off-thread Rand isolation, UI reads that must not fill simulation caches, and join points that save and reload every game.
  - Any per-player divergence is a desync: camera-dependent motes, UI caches, threads.

Recommendation for Kingdom, conditional on a fact not yet known:
- **Which sync model the game's existing 2P online mode uses** (host-authoritative state sync, or input/lockstep) decides it. Raising the cap means extending that model, whichever it is, if it can be widened to N peers. This is in the §9 table.
- **If we have to build our own sync** for players 3 and up, prefer host-authoritative state sync over lockstep. The reasons are pitt's success with it and RimWorld's cost: lockstep needs the whole game to be deterministic and a forensics stack to find every desync. Whether Kingdom's Unity simulation is deterministic is unverified.

## 6. Late join and snapshot

pitt's rule: **one path for Start and late join** (`MP-DESIGN.md` §4.1, §9).
- The host loads first.
- Clients always enter through late join once the host's state is `OPEN`, so there is one code path to test.
- The snapshot is built from the game's own **save collectors** into a fresh dictionary. It never writes the host's save and is never paused.
- The snapshot is JSON, zstd-compressed, checked with sha256, and sent in 32 KB chunks on the bulk channel.
- The client loads it through the game's own load path, into an isolated session save path (`save.isolate`), then sends `ready`. The host answers with full state, which corrects anything that changed during the load.
- Joins are served only in safe states (not during transitions, not at the ending) and one at a time.
- MP2 adds a world snapshot of the live objects, with pools reconciled and a pools_hash check.

Carry-over, as a question: does Kingdom have a save serializer that can produce a join snapshot without writing the host's save, and a load path a client can be pointed at under an isolated save slot? If so, that is the pitt pattern to try first. The game's existing 2P online join may already ship state this way; check the dump.

## 7. Testing N players on one PC

This is the most valuable part to carry over.

pitt (`TESTING.md`, `tools/test-mp-loopback.ps1`):
1. **Headless, in one process.**
   - Host plus 1-3 clients over `net/transport_loopback.gd`, with deterministic latency, jitter, loss, duplication, reordering and stalls.
   - Each peer gets its own fake API and fake game adapter, which extends the real adapter.
   - MP2 gives each peer its own physics world (SubViewport World3D).
   - These suites run on every change. A final `test_zz_no_script_errors` check exists because a script error silently aborts a test and would look like a pass.
2. **Two-process ENet loopback.** **One Steam account cannot P2P to itself**, so on one PC the transport is ENet on 127.0.0.1.
   - Instances get `--pittapi-instance=host|client` and a custom user dir (`PittMP-Dev`).
   - A **T0 gate** aborts the run unless the user dir is the dev one. The real save folder is SHA-256-hashed before and after, and any change fails the run.
   - A flag file arms the in-game test mod. Instances sync through each other's report marks, and `mp_report.json` is written after every step, so a crash still leaves partial results.
   - `-HostLive` / `-ClientLive` put the real shipped build on one side. Steam treats the app as running while one dev instance is up, so the real game starts first, with `SteamAppId` / `SteamGameId` set.
   - `-Clients 2` gives three players.
   - `-LatencyMs -JitterMs -Loss` condition the link.
   - `-SteamLanes 4` makes ENet emulate the real Steam peer's lane limit.
3. **Live in-game suites** (`tools/test-live.ps1`): refuse to run while the game is running, launch it, poll the report, kill the game, and fail if any save file hash changed.
4. **Manual two-PC Steam checklist** (`docs/mp/MANUAL-STEAM-TEST.md`): covers only what one PC cannot (the real Steam data path, friend discovery, invites, bandwidth). It needs two accounts that are friends.

Highest player counts actually exercised in pitt, by tier:
- headless, in one process: host plus 3 clients;
- real instances on one PC: 3 (`-Clients 2`, host plus 2 clients, `docs/mp/MP2-TEST-REPORT.md`);
- real Steam: 2 players on two PCs.

The "9 clients" figures (a review finding and a host-CPU number from an editor build) do not say how they were produced. Nothing in these docs shows the advertised 10-player cap run with 10 real games.

ww (`docs/TESTING.md`):
- `wwdev dolphin2` + `mp-local` run two Dolphins on one PC, each with its own fixture user dir and a temp `APPDATA`.
- Player 3 and up come from `fake-client` / `pose-fake-loop` processes, not from a third real game.
- Visual changes are accepted only on a **screenshot pair**, never on a memory readback.
- There are golden files, fuzz targets for every decoder, and a `check_game_files` guard.
- Never run the app from a test with real settings: point APPDATA/LOCALAPPDATA at a temp dir.

fc6:
- The real Ubisoft DLL can't be loaded outside the game, so `proxy/fakeorig` is a fake sidecar with known behaviour.
- `tools/test_proxy.py` drives the proxy against it (trampolines, hooks, override rewrite, event shim) and greps the log.

Carry-over for Kingdom (more than 2 players on one PC):
- Build the loopback/UDP transport and an in-process multi-peer harness first. Most sync logic can be tested without the game.
- Players 3 and up in early tests should be **fake clients** (a Rust headless peer that speaks the protocol), as in ww. Running 4 real Kingdom instances on one PC depends on whether Steam and Unity allow several instances (open question, §9) and on RAM.
- Copy the isolation gates: a per-instance save/user dir, the real save folder hashed before and after, and an abort if the user dir isn't the dev one.
- Make the test transport emulate the real transport's limits (pitt's lane lesson).
- Note: this session's rules forbid launching the game while Stephen uses the PC. Any live harness must queue for times he is away.

## 8. Release, installer, disclosure

- **Installer** (pitt `tools/install.ps1`, `uninstall.ps1`, `make-release.ps1`):
  - Finds the game through Steam's `libraryfolders.vdf`.
  - Backs up any file it changes with a timestamp, and records every file written in `.install.json` so uninstall removes exactly those.
  - Never touches the game's packs, scripts or saves, and survives Steam "Verify integrity".
  - The release zip has `Install.bat` / `Uninstall.bat`, and no test mods or game files.
- **fc6 install**: refuses while the game runs. It renames the original once, never overwrites an existing sidecar, and logs its hash. Uninstall restores the original, and the launcher's "Verify files" also undoes it.
- **ww**: a desktop app with first-run Setup that patches the user's own disc (the original is never changed). It ships unsigned binaries with SmartScreen/Gatekeeper instructions. Releases come from tags, with release notes files and a bug-report zip.
- **Disclosure rules** (pitt README and `mods/PittMultiplayer/README.md`):
  - "AI-assisted. Written with AI assistance (Anthropic's Claude)."
  - "Unofficial: not affiliated with or endorsed by" the developer.
  - A note not to post the mod in the official community spaces, because that community doesn't accept AI-generated mods.
  - "You need to own the game; this repo contains none of the game's code or asset files."
  - The MIT notice covers only the repo's own code.
  - Kingdom needs the same block. Confirm the developer and publisher (recalled as Raw Fury, not verified here) and their and the community's modding stance.
- **No game code in the repo**:
  - pitt keeps `decomp/` gitignored.
  - `tools/check_game_code_overlap.py` compares every tracked text file against the local decomp. It fails on copied logic (lines of 25+ chars), allows mirrored declarations up to `--max-decl`, and has an allowlist file.
  - ww has `tools/check_game_files`, which blocks Nintendo files by name, extension, magic and zip entries; it also runs on release assets.
  - Kingdom equivalent: an overlap check of tracked files against `dump/` / `decomp/` (Cpp2IL/Il2CppDumper output), plus a game-files guard for asset or DLL leaks.

## 9. Open questions for Kingdom (raised by these repos, not answered by them)

| Question | Why it matters | How to settle it |
|---|---|---|
| Where is the "2" enforced? Possible places: Steam lobby max members, PlayFab Party network size, Galaxy lobby, the game's own player/slot arrays, split-screen camera/UI/input (Rewired player count) | fc6 listed four candidate enforcement points, one confirmed | Search the IL2CPP dump for `maxMembers`, `CreateLobby`, `MaxPlayers`, the player arrays, and Rewired player setup; a logging proxy on `steam_api64.dll` sees `SteamMatchmaking.CreateLobby(type, max)` |
| What sync model does the existing 2P online mode use: host-authoritative state sync, or input/lockstep? | Decides whether we extend the game's model or build our own (§5) | In the dump, look for what goes over the wire: input/command message types and a frame or tick counter (lockstep), or state/transform/entity messages sent from the host (state sync). Also look for seeded random-number usage and desync checks |
| Which online backend does the Steam build actually use: Steamworks P2P/lobbies or PlayFab Party? | Decides what to proxy and what transport to extend | Dump analysis, plus a proxy log of calls at runtime when Stephen allows a launch |
| Can two or more Kingdom instances run on one PC under one Steam account, and can they connect to each other? | pitt: one account cannot P2P to itself, and Steam treats the app as already running | Test when allowed; fallback is our own localhost transport plus fake clients |
| Which DLL to proxy for load-time injection (`winhttp`/`version` Doorstop-style, or `steam_api64`)? | The fc6 pattern needs a DLL the game loads by name | Check the import table of `KingdomTwoCrowns.exe` / `UnityPlayer.dll` / `GameAssembly.dll` |
| Does the game have anti-tamper or integrity checks on its DLLs? | fc6 checked first (Denuvo tolerated injection) | PE scan of the exe and GameAssembly.dll |

## 10. Lessons and bugs likely to recur

1. **Testing over a different transport hides real-transport bugs.** In pitt 0.2.0, every pre-release test ran over ENet. On the first two-PC Steam test, GodotSteam's lane off-by-one sent ch3 on lane 0, where the validator silently dropped it. Clients saw no new objects and none of their interactions reached the host. The fix:
   - map logical channels onto the lanes that exist;
   - make ENet emulate the limit (`-SteamLanes 4`);
   - log the **first drop of each reason** as a WARN, not only into an in-memory ring.

   (`docs/mp/MP2-TEST-REPORT.md` "0.2.1")
2. **Silent passes.** A script error aborts a test without failing it, and a scenario that doesn't compile is skipped silently. pitt added a final no-errors check and fails a run on any `Parse Error` / `Compile Error` in an instance log.
3. **Feedback that is only the operator's.** Game feedback (sounds, particles, screenshake, notifications, achievements) inside a code path that the MP layer blocks on a client gets lost. Other UI showed for everyone when it should not (the workbench bar). pitt built `tools/fx_sink_lint.py`, which flags any blocked override whose game method plays feedback without an fx relay, with an allowlist that must stay current.
4. **Adaptive budget heuristics** (session notes). A min-RTT that never decays pinned the byte budget at its floor for a whole session. Still bodies streamed as much as moving ones until change-gating came in. The client's interpolation blend kept restarting. The fixes were per-peer RTT, budget and client stats in a periodic log line, and a `mp_session_last.json` dump at session end.
5. **Host CPU grows with the object count.** Replication cost on the host plus the game's own physics caused frame drops with about 2000 tracked bodies (session notes). The fixes were sampling in turn and overload shedding. Still open: the join snapshot is built in one host frame per joiner, which everyone feels as a hitch on big worlds; a binary row format and spreading the build over frames are the named next step (`docs/mp/MP2-TEST-REPORT.md` "Remaining blockers"). Kingdom's late-game coin and subject counts make this relevant.
6. **Version lockstep.** `mods_hash` compares `id@version`, so every peer must run the same build, and mismatches are refused in the handshake and greyed out in the join list. ww bumps a protocol number on each wire change and refuses older peers.
7. **Save safety.**
   - Clients never write saves.
   - Sessions use an isolated save path, and the real saves are hashed in every test.
   - The game's own code can unlock saving behind your back (in pitt, the elevator reset `save_locked`), so re-assert the lock every frame.
   - In ww, mod heap blocks that live across a stage change must come from the heap tail, or the game's own contiguity check fails.
8. **The game's own pause and menus.** Pausing must stay local to the player (never pause the shared world). Some game input can't be blocked by filtering events, so erase it from the input map.
9. **Teardown is one idempotent function.** It restores every guard in a fixed order, and it also runs on window close.
10. **Lobby ownership.** If Steam migrates lobby ownership, treat that as the host leaving; there is no host migration.
11. **Rig hygiene** (ww, session notes):
    - Test helpers never use the user's real APPDATA (a test once repointed Stephen's real config at a scratch ISO).
    - Killing helpers by command-line match can kill your own shell.
    - Background test processes get reaped when RAM is short, so launch long-lived ones detached.
12. **fc6 proxy surprises.** The real SDK loader crashes when anything other than the launched game loads it. It fills a dispatch table only in `UPC_Init`, so any export called before init faults. That is why the fake sidecar exists. A Kingdom proxy around `steam_api64.dll` or Galaxy can hit the same kind of thing.
13. **fc6 is unproven.** It is at step zero: the proxy has never run inside the real game, `maxSize` was never observed, and no cap has been raised (`notes/findings.md` "Proxy verification status"). Its value is the method, not a result.

## 11. Short version of what to reuse

- From fc6: a Rust proxy DLL with generated trampolines, few hooks, a log and an ini override; a fake sidecar for testing; an install that refuses while the game runs and preserves the original; and a "where the cap lives" inventory, done before any patching.
- From pitt: commands, events and stable ids behind one authority seam; one adapter file per game boundary, faked in tests; a contract self-check by name; extensions inert outside a session; a star topology with a validator (sid, seq, whitelist, caps, rate limits, origin taken from the transport); one path for Start and late join through the game's own save/load; an in-process loopback harness with fault injection plus multi-process localhost runs with isolation gates; and install/release scripts with the disclosure block and overlap checker.
- From ww: fake clients for players 3 and up; screenshot pairs for visual acceptance; a strict build hash contract; fuzzing for every decoder; join codes or LAN discovery if Steam lobbies are not used; and temp APPDATA in every test.
- From RimWorld: avoid lockstep unless the game is already deterministic. It needs a whole desync-forensics stack to be livable.
