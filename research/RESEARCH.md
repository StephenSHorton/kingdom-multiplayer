# Kingdom Two Crowns: 3+ player co-op. Research summary

Target: Steam app 701160, buildid 27257709 (probably patch 2.5.2), Unity 6000.3.8f1, IL2CPP, metadata v39.
This file summarises the other research files. Details, addresses and evidence are in:
[DUMP.md](DUMP.md), [PRIOR-ART.md](PRIOR-ART.md), [OWN-MODS.md](OWN-MODS.md), [NETCODE.md](NETCODE.md), [TWO-PLAYER-ASSUMPTIONS.md](TWO-PLAYER-ASSUMPTIONS.md), [WORLD-STATE.md](WORLD-STATE.md).
Where a file has a "Verification" section, this summary follows the verified version.

Confidence words:
- **Confirmed**: someone read the actual method body (disassembly / ISIL) or a file header.
- **Inferred**: a reading of names, signatures or behaviour that was not proven from code.
- **Unknown**: needs the game running, or a file we have not read.

Nothing in the game folder was changed, and the game was never launched during this research.

---

## 1. Can we dump and hook this build?

**Yes.** A full static dump exists in `dump/`, and the game exposes everything a native mod needs.

**Tools and v39 status**
- Il2CppInspectorRedux 2026.2 reads v39 fine and produced the address map (`metadata.json`), C struct headers and an IDA/Ghidra script. Its C# output crashes.
- Cpp2IL (pre-release.21 and the development branch) reads v39 fine, but its C# output crashes too.
- Both crash on the same thing: properties with neither a getter nor a setter, in `Haglet-Assembly-CSharp-02`. This is Cpp2IL issue #471, which names this exact game. We fixed it with a small local patch to Cpp2IL (`research/tools/cpp2il-e57e5d5-kingdom.patch`). With it we have:
  - C# per type with method addresses, field offsets and a static call graph;
  - the real method bodies as disassembly plus Cpp2IL's intermediate form (ISIL), with call targets named;
  - grep-able address tables (`dump/index/`).
- `il2cpp.usym` (Unity's line-mapping file, shipped with the game) names every native function, including inlined copies that no dumper names. Confirmed on `Player.Start`.
- The metadata is not encrypted or obfuscated. The game's own code has readable names. Only the Rewired input library is name-obfuscated.
- Stock Il2CppDumper rejects v39. Stock BepInEx 6 is likely to hit the same Cpp2IL crash (community patches exist; one mod reports it working on an older build).

**The il2cpp API is exported** (confirmed): `GameAssembly.dll` exports 241 `il2cpp_*` functions under their normal names, including `il2cpp_domain_get`, `il2cpp_class_from_name`, `il2cpp_class_get_method_from_name`, `il2cpp_field_get_offset`, `il2cpp_runtime_invoke`, `il2cpp_thread_attach` and `il2cpp_init`. A native DLL can find any class, method or field by name with `GetProcAddress` plus these calls, then detour the method's native code pointer. One check is needed at runtime: the `MethodInfo` struct layout in our headers is a fallback for a slightly older Unity, so the offset of the code pointer must be checked against a known method before we rely on it.

**Loading our code** (confirmed from the import tables): `KingdomTwoCrowns.exe` imports only `UnityPlayer.dll`, and `UnityPlayer.dll` statically imports both `VERSION.dll` and `WINHTTP.dll`. Either name works as a proxy DLL placed next to the exe. No packer or anti-tamper sections were found in the exe, `UnityPlayer.dll` or `GameAssembly.dll` (only the normal `il2cpp` and `.fptable` sections). Integrity checks done in code were not searched for.

**Risk from game updates**
- The game patches often (2.5.2 shipped the day before these files were dated). The Pharaoh Lands update also moved Unity from 6000.0 to 6000.3, which changed the metadata version and runtime struct layouts.
- Every address in our docs is good for this build only. The mod must find everything by name at runtime and refuse to start multiplayer when a name it needs is missing (a "contract check", as in PITT).
- Names have been fairly stable across 2.4.x to 2.5.x, judging by the prior-art mods that still bind by name.
- A Unity version change can move the `MethodInfo` layout and break our patched Cpp2IL; re-dumping is a scripted job (command lines are in DUMP.md).
- The install has no `BuildInfo.txt`, so the build must be identified another way (a hash of `GameAssembly.dll` / `global-metadata.dat`, or the Steam buildid).

---

## 2. How the existing co-op works

The verdict from NETCODE.md and WORLD-STATE.md, after verification: **hybrid, host-authoritative state sync over the old Steam P2P API. Not lockstep.**

| Point | Confidence |
|---|---|
| **Backend on Steam:** the old `ISteamNetworking` P2P API (`SendP2PPacket`, always the reliable send type) plus a friends-only Steam lobby. No calls to the newer Steam networking APIs. | Confirmed |
| A second transport exists: Unity Transport over UDP (`CustomNetworkConnection`, port 37200), reached through connect-by-IP. Its hosting entry point has no callers, so whether players can ever reach it is unknown. | Confirmed exists / reachability unknown |
| PlayFab Party is stubbed out for networking (used only for accounts, cloud saves, friends, analytics). GOG Galaxy has no networking. Nintendo's is compiled out. | Confirmed |
| **Authority:** the host simulates the whole world: AI, spawning, economy, days, waves, weather. About 345 game types check `NetworkBigBoss.HasWorldAuth` before doing world work. On the client, AI components are switched off. | Confirmed |
| **Each player moves their own monarch.** The client runs its own monarch from local input and streams its position to the host. The host stops simulating that monarch. | Confirmed |
| **The client asks, the host decides** for world-changing actions. For example the host can refuse a payment and the client gets a refund. | Confirmed |
| Raw input crosses the network only while a player is controlling another unit (a ruler or item ability). | Confirmed |
| **Messages:** packets batch several messages, each with a one-byte code (33 codes). Per-object RPCs ("CRPC") carry a 16-bit object id, a function index assigned by registration order, and a packed argument buffer. There are also 56 global "static" RPC codes. Pooled spawns and despawns (coins, enemies, units) are their own messages. | Confirmed |
| **Rates:** messages are polled every 25 ms. Positions are sent only when an object moves more than 0.075 units, at most every 0.1 s (about 10 Hz per moving object). The host clock goes out every 0.5 s. Heartbeat every 1 s, drop after 60 s of silence. | Confirmed |
| **Not deterministic:** at least 437 direct `UnityEngine.Random` call sites in gameplay and no reseeding. Only level layout and cosmetics use a seeded generator, and that seed travels inside the save. Lockstep is not an option. | Confirmed |
| **Join in progress works:** the host freezes game time, saves the current island to JSON, GZips it, and sends it in chunks of up to 512 KB. The client loads it, then gets a catch-up sequence (pools, time, red moon, quests, weather, music, players) and a replay of the last value of each RPC per object. | Confirmed |
| **Handshake:** protocol version must equal 9 and the client's platform must be on the host's allowed list, else the host rejects it. | Confirmed (the list's contents are serialized data: unknown) |
| **Disconnect:** if the client leaves, the host hides its monarch and moves its important currency. No host migration. | Confirmed |
| Whether the client rebuilds the level from the seed or only loads the saved objects. | Unknown |

Two small disagreements between the source files, left open: NETCODE.md says client-allocated object ids start at 15000, WORLD-STATE.md argues 16000 (both agree the host/client boundary is 15000). The number of types implementing `IAuthorityReq` is given as about 50 and as 40 direct implementers; both are lower bounds.

---

## 3. Where "2" lives

Every count below is a **lower bound**: the verification pass found 25 more methods that read `playerTwo` through raw memory offsets, and more player-id comparisons and fixed two-step loops than the first scan. Full rows with addresses are in TWO-PLAYER-ASSUMPTIONS.md.

### 3a. Constants (patch one number, or hook one getter)
- Steam lobby created with max 2 members (`SteamPlatformManager.CreateLobby`). Confirmed. Nothing else in the game sets a member limit.
- `Kingdom._activePlayers = new Player[2]`. Confirmed.
- Fixed `for (i = 0; i < 2; i++)` loops over players or cameras: 6 in `CameraMarshaller` and animation helpers, plus 11 more over the P1/P2 lighting stacks. Each is its own site. Confirmed.
- Arrays of length 2: `HeatHaze.ForCamera`, `CurrencyBagHandler._currentPlayerBags`, `CloudController`, `Stars`, `BoarSpawnGroup.playerRefs`, `CampaignSaveData` dogs, `UNetRouter.SendPlayerData` appearances. Confirmed.
- `DogSpawn.Awake` caps dog spawners at 2. Confirmed.

### 3b. Accessors (hook one method; helps only callers that pass a real player index)
- `Kingdom.GetPlayer(int)`: 0 gives P1, 1 gives P2, anything else null. 35 caller methods, but only about 16 pass a variable; the rest pass literal 0 or 1 or loop to 2.
- `Managers.get_IsP2Active` (37 callers) and `get_IsP2Playing` (3).
- `CameraMarshaller.GetCameraForPlayerID`: any player id other than 1 gets camera 0. A third player (id 2) would take over P1's camera.
- `Kingdom.GetCrownsLeft` (counts at most two crowns) and the lose rule in `Enemy.HandleCrownLoss`.
- `Stats.Increment(p1Stat, p2Stat, id)`: anyone who is not P1 is credited to the P2 stats. Achievements are thresholds on these stats.
- `NetworkBigBoss.IsClientPresent` (115 callers) and `HasClientCaughtUp` (254 callers): single flags meaning "the one client".

### 3c. Structural (paired fields and branches, one site at a time)
- **Player slots:** `Kingdom.playerOne` / `playerTwo`. `Player.SetupAsPlayer` rejects any id other than 0 or 1 and returns, so a third monarch gets no id, camera or input. `UpdatePlayerIDs` assigns every non-P1 player to `playerTwo` (last one wins).
- **Branches:** at least 83 methods compare a player id with 0 or 1, and at least 111 methods (86 by name + 25 by offset) read `playerTwo` or another P2 slot. Most `!= 0` branches already treat any extra player like P2. The `== 1` branches and direct `playerTwo` reads leave P3+ out: island sailing, caves, bosses, crowns, formations following a player, border banners, the herald's "any player in range" check, join/leave.
- **Crowns, teleporters, ghosts:** one dropped-crown slot, one teleporter exit and one hint ghost per P1/P2.
- **Join/leave event:** `Game.P2StateChanged(bool)` with 11 subscribers and no player index.
- **Saves and meta:** the campaign save stores currency, crowns, appearance, challenge rank and dog for exactly two players. Co-op challenge data has only P1/P2 steeds, tiers and ranks.
- **Steeds, dogs, ruler and item abilities:** each has exactly two fixed network ids (P1 and P2). `RulerAbility.ManageObjectOnNetworkUsingPlayerId` has arms for players 0 and 1 only, so P3+ abilities would get no network id.
- **Boat:** departure needs P1, plus P2 when present, aboard.

### 3d. Rendering and UI (needed for local split screen; mostly not for online)
- Split screen is not done with camera viewports. Two cameras render into two textures (`_GameTexture`, `_GameTexture2`), which a screen shader composites. Confirmed (no viewport writes anywhere in the game).
- Per-camera P1/P2 lighting and colour stacks (`Blender`), ambient audio weights, cinematic faders, overlay and fullscreen materials.
- Two coin bags on screen; every purchasable (`Payable`, about 40 subclasses) has separate P1 and P2 highlight and coin-indicator rows.
- Loading screen with two avatars; one remote-player name panel; prompts worded for one joiner.
- Input: `Game.Init` takes Rewired players 0 and 1; one secondary input route; the join prompt only looks for a pad not owned by player 0. The game assumes Rewired player index equals game player id on the host and in local play. How many Rewired players the game defines is unknown (Rewired cannot add players at runtime, per its FAQ).
- Steed prefabs exist only as `... P1` / `... P2` paths, several only as P2.

### 3e. Netcode
- One `INetworkConnection` in `UNetRouter`; a second joiner is refused as "full game".
- The Steam connection talks to one Steam id and drops packets from anyone else.
- Object ids split two ways: host below 15000, "the client" above.
- Fixed ids 900 / 901 for the two monarchs, plus 24 more per-player constants (steeds, dogs, ruler and item abilities). The 900-999 block is full.
- The remote monarch's spawn message (`KINGDOM_SPAWNP2`, static RPC 1003) has no player index; the client always treats the remote as `playerTwo`.
- One catch-up routine and one world-sync routine.
- State a client sends (its monarch's position, payments, knockbacks) reaches only the host. With more than one client, the host would have to relay it.

### What this means
- **Online 3+ probably avoids most of 3d.** Confirmed: an online client's own monarch uses camera 0. Inferred: each machine renders one camera in online play; every caller of the split-camera code found is a local co-op, intro or debug path, but the conditions that keep it off while online were not decoded.
- **The host is the hard side.** A client can keep the vanilla layout (host = P1, me = P2) and only needs to show extra monarchs. The host has several remote monarchs but one `playerTwo` slot, so its world rules (3c) need real changes.

---

## 4. The key fork: extend the game's netcode, build our own, or a hybrid

### Option A: extend the game's own netcode in place
Make `UNetRouter` hold N connections, give each peer its own catch-up state and object-id range, turn every "P2" into "player k" on every machine, and keep the old Steam P2P transport.

- **Built:** N-connection router state and per-connection catch-up; N object-id ranges; N-member lobby; per-player fixed ids; a player index on the spawn message; host relay of client-owned state; generalised P2 code on host and clients.
- **Reused:** everything: the wire format, CRPC, pool sync, world sync, catch-up, Steam lobby and P2P code.
- **Risks:**
  - The changes go deepest here. Router fields and single-client flags are read across hundreds of methods (115 and 254 callers of the two client flags), and clients would need the same structural patches as the host.
  - Isolation from vanilla relies only on the game's protocol number.
  - Testing on one PC needs a non-Steam path. The game's own UDP connection is single-peer and its reachability is unknown.
- **Player experience:**
  - Latency is the same as vanilla for each client. Other clients' monarchs arrive one hop later, through the host.
  - Desync risk is the same as vanilla: one simulator, all sends reliable.
  - Late join uses the game's own path, but its single catch-up state must become per-connection inside the game's own code.
- **Testability:** poor. The transport is the old Steam P2P API, and one Steam account cannot connect to itself (PITT's finding). There is no seam to insert fault injection or a loopback.

### Option B: our own sync layer and transport beside the game (the PITT way)
Leave the game in single-player or 2-player mode and replicate the world ourselves: our own ids, snapshots and deltas for units, coins, buildings, waves and time.

- **Built:** all of the replication the game already has: entity ids for every networked type, spawn/despawn, state for about 345 authority-gated types, AI shut-off on clients, a join snapshot, plus the 3+ work from section 3.
- **Reused:** very little. Possibly the save format as a snapshot.
- **Risks:**
  - The world is not deterministic, so a clean B has to send results for everything. Our replication would also fight the game's own: clients have their AI switched off only through the game's authority flag.
  - It would duplicate a system the game ships and its developers keep patching.
- **Player experience:**
  - **Latency and rates:** whatever we build. We control rates and reliability.
  - **Desync:** high risk. Every replicated type is ours to get right, while the game's own replication and AI shut-off are bypassed.
  - **Late join:** a snapshot of our own, or the save file as PITT did.
  - **Parity with vanilla co-op** means re-covering the sync bugs the developers have fixed across many patches.
- **Testability:** excellent: our own transport, loopback and fault injection under all of it.

PITT needed this because P.I.T.T. had no netcode. Kingdom does, so B rebuilds what already works.

### Option C (hybrid): the game's replication on top, our own session and transport underneath
Keep the game's messages (CRPC, pool spawn and despawn, world sync, catch-up, heartbeat) unchanged as the payload. Replace what sits under `UNetRouter`: lobby, connections, peer table, routing. A Rust layer owns that part. Clients stay close to the vanilla "P2 client". The host gets the N-player changes.

**How it works (design, not yet proven):**
- **Intercept the connection object.** We hook the game's connection object: `SteamNetworkConnection.Send` / `PollMessages`, or the router's send and receive entry points. The game's batched packets become opaque payloads that our transport carries.
  - **The connect bootstrap bypasses that object.** `UNetRouter.RunP2PConnection`, `SteamPlatformManager.OnP2PSessionRequested` and `UNetRouter.AcceptP2PConnection` call Steam's P2P functions directly for the one-byte `STEAM_CONNECT` exchange.
    - So our layer must drive or replace that bootstrap too: for example, call `ConnectToUnetServerForSteam` / `AcceptP2PConnection` ourselves once our own handshake succeeds.
    - The alternative seam is the Steamworks.NET P2P wrappers themselves (about ten call sites).
    - Which of the two is cleaner is decided in M4.
  - On the host, the game keeps believing it has one connection. Our layer fans host traffic out to every caught-up client.
  - Join-time traffic (world sync and catch-up) goes only to the joining peer.
- **Per-peer context on the host.** While the host processes a packet from client k, our layer sets "current peer = k".
  - Messages addressed to P2-specific ids (901, the P2 steed, dog and ability ids) are remapped to player k's ids.
  - Each client's id range (15000 and up) is remapped into a per-peer range, so clients never collide.
  - Candidate technique, unproven: point `Kingdom.playerTwo` at player k's monarch while the host handles client k's messages, so the many raw `playerTwo` reads in receive handlers (payment refunds, unit possession) hit the right monarch.
- **Relay.** Each client's monarch position and its player RPCs are forwarded by the host to the other clients. There they drive extra "puppet" monarchs, using new fixed ids for P3+ (the 900-999 block is full, so a new range).
- **Host world rules.** These get the N-player changes from section 3: `_activePlayers` of N, the `SetupAsPlayer` guard, accessor hooks, crowns, boat, caves, formations and so on.

**Built:**
- the Rust transport, session and lobby;
- the per-peer router: fan-out, per-joiner catch-up, joins one at a time;
- id remapping;
- the relay of client-owned state;
- P3+ monarchs on the host;
- puppet monarchs on clients;
- the world-rule sweep (section 3c, host side first).

**Reused:** the whole replication model, the wire format, world sync and catch-up, authority switching, `PositionSync` interpolation, and every `Send*`/`Recv*` gameplay message.

**Risks:**
- Some per-player data rides inside opaque RPC argument buffers (for example the player id inside a payment). Each such message needs per-function knowledge to remap. The set is finite but has to be enumerated.
- The `playerTwo` swap could fail. If it is unsafe, receive handlers need individual hooks.
- **The hardest problem: a second joiner arriving while others play.**
  - The host has one `host_hasClientCaughtUp` flag and one catch-up routine.
  - The RPC send path (`CRPCHeader.CallMethodRemotely`) chooses between "send now" and "store the latest value for the late-join replay" based on those single-client flags. Which branch leads where is not decoded.
  - With one client caught up and another joining, the game needs both behaviours at once: send to the first, store for the second.
  - Our layer has to supply per-peer answers to `IsClientPresent` / `HasClientCaughtUp` (115 and 254 callers) on the host, and possibly keep its own per-joiner queue. This is the riskiest piece of M5.
- Every join freezes the host's game time for everyone while the island save is built and sent (confirmed vanilla behaviour). With N players this hitch is shared, so joins must be serialised. Moving the save off the freeze is possible later work.
- Game patches can move any of the hooked names. The contract check and build gate handle that by refusing multiplayer, not by crashing.

**Player experience:**
- **Own monarch:** moves locally, with no input lag. That is confirmed vanilla behaviour.
- **World and other players:**
  - The world arrives from the host as in vanilla: reliable, ordered, positions at about 10 Hz per moving object, interpolated.
  - Other clients' monarchs take two hops (client to host to client), so they appear somewhat further behind than the host's monarch does today.
- **Desync:** the risk is the same as vanilla's. The host is the only simulator, and all game traffic stays reliable and ordered (we must keep that guarantee in our transport).
- **Late join:** works through the game's own path, one joiner at a time, with the time freeze described above.

**Testability:**
- **Good, because the transport is ours.** It can have a loopback backend and a `127.0.0.1` UDP backend (bound to localhost only, so no firewall prompts), with fault injection, under the same game code that runs on Steam.
- **Fake clients for players 4..N.** These are Rust processes that speak the game's wire protocol: handshake, world-sync request and chunk acks, catch-up request, client-ready, then a moving monarch position and heartbeats. They don't need a game instance.
  - NETCODE.md documents the framing, the message codes and most message layouts.
  - Some details are not determined statically, so the fake client needs a capture of real traffic first:
    - the compressed position payload, the input bit layout and the P2P channel number;
    - several wire codes that are only inferred from names;
    - CRPC function indices, which are assigned by registration order at runtime.

**Running several real instances on one PC:**
- **Unknown until a launch window.** What we know:
  - `SteamManager.Awake` calls `SteamAPI.RestartAppIfNecessary`. There is no `steam_appid.txt`, so a second copy started by hand would hand itself back to Steam unless `SteamAppId` is set in its environment, as PITT did.
  - `boot.config` has no single-instance line. Unity's own single-instance flag lives in serialized player settings we have not read.
  - One Steam account cannot P2P to itself. Our loopback/UDP backend avoids this.
- **Every instance needs its own save folder, but how to give it one is unknown.** The save location and whether it can be redirected are still to be found.
  - Online clients keep no save of their own (confirmed: they get blank save stubs). That makes client instances the easier part.
  - PlayFab cloud saves exist, so hashing local save files before and after a run (PITT style) does not cover everything. The probe in M1 has to find out what the game writes, and where.
- **RAM per instance is unknown.** Running real instances is a "heavy run" on this PC.

### Recommendation: Option C, the hybrid
1. **The game's replication is already the right model.** It is host-authoritative state sync, which is what PITT converged on, and lockstep is ruled out (confirmed non-determinism). Option B would rebuild it at large cost and then compete with it.
2. **Option A extends that model by editing the game's single-connection plumbing in many places on every machine.** It is also stuck on a transport we can't test on one PC. Option C still has to change what the two client flags mean on the host (115 and 254 callers), and it still needs the host's world-rule changes. But it keeps that work on the host behind one seam (the connection, the router and the connect bootstrap), and it leaves clients close to vanilla.
3. **Option C gives us PITT's testing discipline** (loopback, fault injection, fake clients, transport-limit emulation) without giving up the game's own netcode.
4. **Isolation from vanilla comes cheaply** (section 5), because the session layer is ours.

---

## 5. Recommended stack

### Loader
- **A `version.dll` proxy, written in Rust.** `UnityPlayer.dll` imports `VERSION.dll` (confirmed), so a `version.dll` next to the exe loads first.
  - It forwards every export to the System32 copy, with stubs generated from the real export table (the FC6 `gen_exports.py` method).
  - It detours `il2cpp_init` in `GameAssembly.dll` and does the real work after the runtime is up. This is the K2CML pattern; K2CML ran on 2.4.3 and is unproven on our build.
  - `winhttp.dll` also works. It is what BepInEx/Doorstop use, so choosing `version.dll` avoids clashing with BepInEx users. KingdomEnhanced also uses `version.dll`, so the two can't be installed together without chain-loading.
- **Do not proxy `steam_api64.dll`.** We call it, and FC6 showed that wrapping a vendor SDK DLL brings init-order surprises.
- **The installer follows the FC6/PITT rules.** It refuses to run while the game is running, records every file it writes, and its uninstall removes exactly those files. A Steam "Verify integrity" must leave a working, unmodded game.

### Language: where Rust fits and where it doesn't
- **Rust fits (almost everything):**
  - **Loader and il2cpp bindings:** resolve by name through the exported `il2cpp_*` API, verify the `MethodInfo` layout at startup, attach threads.
  - **Inline hooks:** `retour`, or our own detour plus a length disassembler.
  - **Contract self-check:** a list of class / method / field / parameter-count entries. Any missing entry turns off multiplayer, never the game.
  - **Build gate:** a hash of `GameAssembly.dll` and `global-metadata.dat`, because there is no `BuildInfo.txt`.
  - **Networking:** transport, session, peer table, envelope and validator, id remapping, relay.
  - **Tools:** the fake-client process, the in-process multi-peer test harness, and the log.
  - **Calls into game code:** made through `il2cpp_runtime_invoke` or the resolved native pointers, for example spawning a puppet `Player` by cloning an existing one.
- **Rust does not fit:**
  - **Defining new managed types.** We cannot easily implement a managed interface (such as `INetworkConnection`) or subclass `MonoBehaviour` from Rust. That is why the design hooks the existing `SteamNetworkConnection` / router methods instead of plugging in a new connection class.
  - **New shader and asset content.** A new split-screen composite shader, or new P3/P4 prefabs that are more than runtime clones, need the Unity 6000.3.8f1 editor to build an AssetBundle, which Rust then loads at runtime. Online-only play does not need this.
- **Why not BepInEx / Il2CppInterop (C#):**
  - Its interop generation runs Cpp2IL, which crashes on this game without a patch (issue #471; community forks exist).
  - It ties every user's install to that toolchain's churn.
  - The native route has already been shown on this game by K2CML (Rust) and KingdomEnhanced (C++).
- **Python and PowerShell:** Python for the offline tools (dump index, contract check against `dump/`, overlap check that no game code is in tracked files). PowerShell for install, uninstall and the local test runner.

### Transport and isolation
- **Steam transport:** `ISteamNetworkingMessages` via the flat C API.
  - The game's own `steam_api64.dll` exports it (confirmed: 6 `ISteamNetworkingMessages` and 47 `ISteamNetworkingSockets` flat exports, plus the matchmaking ones). Rust calls it directly, with no Steamworks.NET.
  - One reliable ordered channel carries the game's payloads. The game assumes reliable ordered delivery: every vanilla send is reliable.
  - We can add an unreliable channel later for monarch positions.
- **Our own lobby:** our own friends-only Steam lobby, created with our member cap and tagged with lobby data: a mod id, our protocol version, the game build hash and the mod version.
  - Modded clients join only lobbies with a matching tag. We hook the game's invite and join path so a modded client never enters a vanilla lobby.
- **Our own handshake** before any game traffic: `hello{proto, game_build_hash, mod_version}`, answered by `welcome` or `reject{reason}`.
  - Every message carries a session id and sequence number and passes a whitelist plus size and rate checks.
  - The sender is taken from the connection, never from the message (PITT's validator).
- **Belt and braces:** we also change the game's own `NetworkProtocolVersion` (a static field on `NetworkBigBoss`, 9 in vanilla) to a modded value.
  - Both `SendClientHandshake` and `RecvClientHandshake` read `NetworkBigBoss` statics around the version check. That suggests they read this field, but it is not proven; M1 confirms it.
  - Even if a vanilla game reaches a modded one over the old P2P path, the game's own handshake rejects it as a protocol mismatch.
  - On the host we refuse old-API P2P session requests from anyone who is not in our session.
- **A vanilla friend who accepts an invite to a modded lobby:**
  - Their game joins the lobby, then tries the old P2P connect to the owner.
  - Our host ignores or refuses that request, so they land back in their menu.
  - We should also kick non-modded lobby members. They never complete our handshake, so we can spot them.
  - Cross-play cannot happen on this path: the game's online play is Steam-only (no cross-play found in any patch notes), and we use Steam only.
- **Test backends** under the same interface:
  - in-process loopback with fault injection: latency, jitter, loss, reorder, stalls;
  - UDP bound to `127.0.0.1` for multi-instance runs on one PC.
  - Both must copy the Steam backend's limits (message size, channel count). Not doing that cost PITT its first real two-PC test.

### Split screen vs online-only for players 3+
**Recommend online-only for players 3 and up.** Online play has each machine render one monarch on camera 0 (confirmed for the client; inferred in general), so the camera, render-texture and shader work is not needed.

Local split screen for 3-4 players is a separate, large rendering and input job. It would need:
- **Cameras:** N cameras, cloned at runtime, with the scene's `cameraRefs` array grown. Its length (probably 2) is unknown until a runtime probe.
- **Rendering:**
  - N game textures in `KingdomRenderPipeline`, plus a new composite shader: an asset built in the matching Unity editor and loaded as an AssetBundle. Alternatively, rendering N views into one texture inside the pipeline.
  - N lighting and ambient stacks (`Blender`, `AmbientManager`). That includes the 11 fixed two-step loops over the lighting stacks, plus the 6 over players and cameras.
  - Per-camera heat haze, clouds, stars and overlay materials.
- **UI:** a 3-4 way layout for coin bags, `Payable` indicator rows, the divider and the loader avatars.
- **Input:**
  - N Rewired players. Rewired cannot add players at runtime, so this means extending its serialized setup before it initialises, if the game defines fewer than 4.
  - A per-slot secondary input route and a join prompt for "player k".

A mixed setup (2 local split screen plus online clients) would combine both jobs and is not worth targeting first.

---

## 6. What we reuse, and what prior art taught us

**From Stephen's own mods** (OWN-MODS.md):
- **FC6:**
  - the method: list every place the cap is enforced before patching (that list is section 3);
  - a Rust proxy DLL with generated forwarding stubs, few hooks, a log file and an ini override;
  - a fake stand-in for the real DLL, so the proxy can be tested without the game;
  - an installer that refuses while the game runs and preserves the original.
  - FC6 is still unproven in its own game, so we take its method, not a result.
- **PITT:**
  - commands, events and stable integer ids behind one authority seam;
  - a single module that touches the game, faked in tests;
  - a contract self-check by name;
  - hooks that do nothing unless a session is live;
  - a star topology with the validator (session id, sequence number, whitelist, caps, rate limits, sender from the transport);
  - one path for game start and late join;
  - joins served one at a time and only in safe states;
  - the multi-instance test runner with isolated user folders and save hashing;
  - transport-limit emulation;
  - a "no silent passes" final check;
  - installer bookkeeping, the AI disclosure block, and the overlap checker that keeps game code out of the repo.
  - Lessons we expect to repeat: feedback (sounds, effects) lost on clients, an RTT floor that never decays, host CPU growing with object count, a join snapshot built in one host frame, pause kept local, and a lobby owner change counting as the host leaving.
- **WW:**
  - fake client processes for players beyond the real instances;
  - visual changes accepted only from screenshot pairs;
  - a strict build-hash contract;
  - fuzzing every decoder;
  - a temporary APPDATA in every test.
- **RimWorld:** a warning. Lockstep needs a deterministic game and a whole desync-forensics stack. Kingdom is not deterministic, so we don't go there.

**From prior art** (PRIOR-ART.md; read only, and we build our own):
- **Nobody has shipped more than 2 players in any Kingdom game.** The one repo that claimed to try (`Vader0016/KingdomTwoCrowns-Co-op-Plus`) is empty.
- **K2CML** (Rust, MIT) shows the whole native route on this game:
  - a `version.dll` proxy and an `il2cpp_init` detour;
  - by-name binding checked against metadata, and `retour` hooks;
  - main-thread-only calls, GC handles for kept objects, `catch_unwind` around mod code.
  - It was tested on 2.4.3 (older Unity) and is unproven on our build.
- **KingdomEnhanced** (C++, MinHook) is the only native mod that claims Pharaoh Lands (2.4.6-2.5.1). That is evidence the by-name approach survives the Unity 6000.3 move.
- **KingdomFrp** shows the game's hidden connect-by-IP path and the `INetworkConnection` abstraction. It was never tested on two machines.
- **Other mods:**
  - The C# mods' Harmony targets give a ready list of stable, frequently-hooked names (PRIOR-ART Appendix A).
  - One note from ohmymods: both co-op players must run the same mods or they desync, which confirms the need for our build gate.
- **BepInEx on this game** has needed patched Cpp2IL builds since 2.4.x. That is another reason to stay native.
- **Platform caps are not the limit:** Steam lobbies allow up to 250 members. No peer cap was found for the Steam networking APIs, though the question was not researched.

---

## 7. Open questions for Stephen (decisions only)

1. **Target player count.** Is the goal 4, or "as many as it holds up" (8+)? This sets the size of the id ranges, the relay bandwidth budget, how many fake clients we test with, and whether the per-join time freeze becomes a real problem.
2. **Online-only for players 3+?** The recommendation is yes. Local split screen for 3-4 would be a separate, later track, and it needs Unity-editor-built shader assets. Do you want that track at all?
3. **N-player game rules.** Vanilla only defines these for two players:
   - **Losing.** When is the game lost: when every crown is gone (vanilla co-op rule), or when any crown is gone (vanilla co-op challenge rule)?
   - **The boat.** It needs all present players aboard to sail. Should that stay "all", or become "most" or "any"?
   - **Stats and achievements.** Should P3+ earn them on their own machine through the P2 stat set, the way an online client does today (inferred)?
   - **Dogs, steeds and challenge ranks.** Does each extra player get their own dog and default steed? In co-op challenges, do P3+ get P2's rewards and rank?
4. **Launch windows.** Several facts can only come from the running game: the Rewired player count, the camera count, the networking backend setting, the save folder, whether a second instance starts, and the `MethodInfo` layout. May agents launch the game (muted, isolated save folder) when you are away from the PC? How should they know you are away?
5. **Real Steam test.** The final check needs two Steam accounts that are friends, on two machines (this PC and the Mac, or a friend). Which do you want to use?
6. **Who is it for?** Private, for you and friends, or a public release? A public release means the PITT-style disclosure block and checking the developer's and community's stance on modding and AI-made mods. It also shapes the installer.

---

## 8. Proposed first milestones (named work, no durations)

Each milestone ends with something checkable. M0, M2 and the offline part of M3 need no game launch; M1, M4 and later do.

- **M0: Offline groundwork (no game needed).**
  - Write the contract list: every class, method and field the mod will touch, with parameter counts.
  - Add a Python check that verifies the list against `dump/`.
  - Add the overlap checker, which proves no game code is in tracked files.
  - Generate the `version.dll` export stubs from System32's `version.dll`.
- **M1: Probe loader (first launch window).**
  - A Rust `version.dll` that forwards exports and detours `il2cpp_init`.
  - It runs the contract check at runtime and verifies the `MethodInfo` code-pointer offset against a known method.
  - It logs only and changes nothing. It also records the runtime values:
    - Rewired player count, `cameraRefs` length, `NetworkingBackend` and `allowedMultiplayerPlatforms`;
    - the save folder and the `PositionSync` overrides on the player prefab.
  - In the same window, test whether a second instance starts when `SteamAppId` is set.
- **M2: Transport and session outside the game.**
  - The Rust transport with loopback, localhost UDP and Steam `ISteamNetworkingMessages` backends.
  - Our lobby tags, the handshake, the envelope and validator, and fault injection.
  - An in-process multi-peer test harness.
- **M3: Fake client.**
  - A Rust process that speaks Kingdom's wire protocol (handshake, world-sync request and acks, catch-up, ready, monarch position, heartbeat).
  - Unit tests against the message layouts documented in NETCODE.md.
  - The undetermined parts are filled from a traffic capture taken by the M1/M4 loader in a launch window: the position payload, the inferred codes and the CRPC function indices.
- **M4: Vanilla parity over our transport.**
  - Hook the game's connection send and receive so a normal 2-player session runs over our transport.
  - Drive or replace the `STEAM_CONNECT` bootstrap, which calls Steam P2P directly.
  - Use the localhost backend between two instances on one PC, then Steam.
  - Bump the game's protocol number so modded and vanilla games refuse each other.
- **M5: Host multiplexer.**
  - N connections, with fan-out to caught-up peers and catch-up only for the joiner.
  - Joins one at a time and only in joinable states.
  - Per-peer id remapping and per-peer context on receive.
  - Proven with one real client plus fake clients.
- **M6: Players 3+ on the host.**
  - `_activePlayers` sized N, the `SetupAsPlayer` guard lifted for remote ids, P3+ monarch objects with new fixed ids.
  - Hooks on `GetPlayer`, `IsP2Active`, `GetCameraForPlayerID`, `GetCrownsLeft` and `Stats.Increment`.
  - The `playerTwo` context swap, or per-handler hooks if the swap proves unsafe.
- **M7: Clients see each other.**
  - The host relays each client's monarch position and player RPCs.
  - Clients spawn puppet monarchs for P3+ from a new indexed spawn message.
- **M8: World-rule sweep (host side first).**
  - The section 3c sites in impact order: island sailing and the boat, crowns and the lose rule, caves and portals, payment refunds and payable rows, formations, border banners and the herald, steeds, dogs and abilities, bosses and set pieces.
  - Your answers to question 3 decide the rules.
- **M9: One-PC test with 3+ real instances, plus fake clients beyond that.**
  - Isolated save folders, with real saves hashed before and after.
  - Run through `hearth run --` and only in launch windows.
  - Visual checks by screenshot pairs.
- **M10: Two-machine Steam test, then the installer/uninstaller and release checks.**
