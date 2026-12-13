# N-player design: M4 to M6 (static plan)

Target: Steam buildid 27257709 (Unity 6000.3.8f1, IL2CPP, metadata v39). This plan was built from the static dump alone; the game was not launched for it. RVAs are for this build only and are given only as a lookup aid. The mod resolves every class, method and field **by name** at runtime and adds each one to `crates/kmp-loader/data/contract.txt` before using it.

Inputs: [RESEARCH.md](../../research/RESEARCH.md) (option C), [NETCODE.md](../../research/NETCODE.md), [TWO-PLAYER-ASSUMPTIONS.md](../../research/TWO-PLAYER-ASSUMPTIONS.md) (row ids such as A5 and B2 below point there), [WORLD-STATE.md](../../research/WORLD-STATE.md), [PROTOCOL.md](../PROTOCOL.md).

Tags:
- **CONFIRMED**: read in this pass from the method's disassembly or ISIL in `dump/cpp2il-isil-annotated`, or counted mechanically from it. Inherited rows keep the tag their research file gave them.
- **INFERRED**: taken from names, signatures, call lists or design reasoning, and not proven from code.
- **OPEN**: not decidable statically. Each one names the M4 probe that settles it.

"Hook" below means one of our own detours on the method's `methodPointer` (M1 mechanism). "Prefix" runs before the original, "postfix" after it, and "replace" means the original is not called. Every hook body runs inside `catch_unwind` and fails safe: on any error it calls the original unchanged and, where that is unsafe, turns N-mode off for the session. The game must never crash because of us.

N-mode is active only on a modded host with at least one modded peer in the session. Before that, every hook below is a pass-through.

---

## 0. Summary of the plan

- **Host only, apart from puppets.** Clients keep the vanilla client layout: host = `playerOne`, me = `playerTwo`. They gain two things: puppet monarchs for the other players (M5), and the id and payload view our host gives them (§3).
- **The game keeps one connection and one set of router flags. Our layer owns who those flags describe.** On the host:
  - the two flag getters answer per peer, from our peer table (§1);
  - the three "send or capture" sites run a capture pass for a mid-join peer even while other peers are caught up;
  - joins are serialized through the game's own join flow, under a **join scope** for that peer.
- **Per-peer context while processing peer k's packets.** We swap `Kingdom.playerTwo` and `NetworkBigBoss.p2Model` to player k for the duration of the synchronous dispatch. We also apply a per-peer **involution** to net ids and player ids (swap slot 1 with slot k) in both directions (§2).
- **Every remote monarch on the host is "P2-class".** It carries `playerId = 1` and is tracked by our own slot table. That keeps P3+ out of P1's camera and input paths (A5, C3) and makes every `playerId != 0` site treat them like P2. The P2 slot fields that hold one value per player (dropped crown, teleporter exit) get per-slot side tables (§3, §4).
- **Rules (M6):**
  - Any crown lost loses: one hook on `Kingdom.GetCrownsLeft`.
  - All aboard to sail: a postfix on `BoatSailPosition.CanPay` plus moving P3+ with the boat.
  - Dog: host only. Steeds: every player gets their own, special steeds included (correction 2026-12-11).
  - Difficulty: scale the wave multiplier inside `EnemyManager.AddEnemies`.

---

## 1. Host per-peer state (M4)

### 1.1 What the flags really are (decoded)

| Item | Finding | Tag |
|---|---|---|
| `NetworkBigBoss.get_IsClientPresent()` (RVA 0x1D0F250, 0 params) | Returns `activeNetRouter != null ? activeNetRouter.IsClientPresent() : false`. | CONFIRMED |
| `NetworkBigBoss.get_HasClientCaughtUp()` (0x1D0F010, 0 params) | Returns `activeNetRouter != null ? activeNetRouter.HasClientCaughtUp() : false`. | CONFIRMED |
| `UNetRouter.IsClientPresent()` (0x1D4D730) | `isHost (+0x20) ? host_hasClientConnected (+0x21) : false`. | CONFIRMED |
| `UNetRouter.HasClientCaughtUp()` (0x1D4D4A0) | `isHost ? host_hasClientCaughtUp (+0x22) : client_hasCaughtUp (+0x24)`. | CONFIRMED |
| Direct callers | 131 calls from 115 methods for `IsClientPresent`; 267 calls from 254 methods for `HasClientCaughtUp`. Every one of them calls the methodDefinition address. No usym-named out-of-line copy exists (checked the same way as M1's caveat), and the `[CallerCount]` values match. The router-level pair has 4 direct callers: the two `NetworkBigBoss` getters, `UNetRouter.UpdateHeartBeat` and `UNetRouter.GetRTT`. | CONFIRMED |
| Raw writers of the router flags | `+0x21 = 1` in `Server_HandleOnConnect`, which also **reads** it raw for the "full game" reject. `+0x22 = 1` in `UNetRouter+<SendCatchup>d__98.MoveNext`, after the client-ready wait, right before `Server_OnClientCaughtUp`. `+0x22 = 0` in `UNetRouter.SendWorldInfo`. Both are cleared in `Server_HandleOnDisconnect`, `Disconnect`, `ResetRouterState` and `PostCustomDisconnectHandler`. | CONFIRMED |

**Decision: hook the two `NetworkBigBoss` getters.** Two detours cover all 398 call sites. Leave the raw router fields with vanilla meaning: "the connection exists, and the peer currently in the join slot".

Getter answer on the host, in N-mode:
- **Inside a join scope for peer j** (§1.4): `present = 1`, and `caughtUp = flags(j)`, which is false until j's catch-up completes. That gives vanilla single-client behaviour for everything the join flow runs.
- **Inside a capture override** (§1.2): `present = 1`, `caughtUp = 0`.
- **Otherwise:** `present = any peer joined`, `caughtUp = any peer caught up`.

On clients the getters are pass-through.

`UNetRouter.UpdateHeartBeat` and `GetRTT` read the raw `+0x21`. We keep `+0x21 = 1` while at least one peer is joined, so the game's heartbeat keeps going out (broadcast, §2.5). We clear it only for the length of the `Server_HandleOnConnect` call that admits the next joiner (§1.4).

### 1.2 `CRPCHeader.CallMethodRemotely(int functionID)`: send vs store (decoded from the disassembly)

RVA 0x1CFD6C0, 1 param plus `this`. 311 direct callers, no copies (CONFIRMED). The control flow, read from block targets, in words:
- **Send branch.** On a client (no world authority), or when `HasClientCaughtUp` is true, the method checks `CheckFunctionID`, calls `NetworkPostbox.CrossCallCRPC(headerType, NetID, id)` and returns.
- **Store branch.** On a host with nobody caught up, when `IsClientPresent` is true, `HasClientCaughtUp` is false and `CheckFunctionID` passes, it calls `NetworkPostbox.OverwriteFinalGrab(headerType, NetID, id)`, which captures the call for late-join replay.
- **Neither.** On a host with no client at all, nothing is sent or stored.

CONFIRMED. The block offsets are +0x70 (caught-up test), +0x9A (send block), +0x14B (present test), +0x175 (second caught-up test) and +0x1D4 (`OverwriteFinalGrab`).

- `headerType` is read at `this+0x30`.
- `OverwriteFinalGrab` copies the argument bytes with `ByteBuffer.Finalise()`. It allocates `byte[index]` and copies `internalBuffer[0..index]` without resetting `index`, so it reads the static `ByteBuffer` non-destructively (INFERRED from the visible part of `Finalise`).

The same pattern holds in **`NetworkPostbox.SendPoolSpawn(PoolSpawn)`** (0x1D17790) and **`SendPoolDespawn(PoolDespawn)`** (0x1D175A0) (CONFIRMED):
- block 1: `HasWorldAuth && IsClientPresent && HasClientCaughtUp` → `UNetRouter.SendPoolSpawn/Despawn`;
- block 2: `HasWorldAuth && IsClientPresent && !HasClientCaughtUp` → add to `_poolSpawnCapture` (+0x40) or `_poolDespawnCapture` (+0x48).

`StaticPostbox.CallStaticRPCRemotely(short)` (0x1D231E0) has **no** capture branch. It sends when `!HasWorldAuth || IsClientPresent`, so static RPCs go to a present client even before it is caught up (CONFIRMED).

**Consequence:** the game captures "late-join state" only while exactly one client exists and is not caught up. With peer A caught up and peer B joining, the global answer "caught up" makes the game send to A and capture nothing for B.

**Plan: a double pass at the three capture sites.** Hook `CallMethodRemotely`, `SendPoolSpawn` and `SendPoolDespawn` with this logic (host, N-mode only):

1. If a peer j is mid-join (state Joining, §1.4) and `HasWorldAuth`: call the original once under a **capture override**, where the getters return `present=1, caughtUp=0`. Only the store branch can run, so it captures for j.
2. Then call the original normally. Under the global answer it sends to the caught-up peers (fan-out, §2.5).

The capture pass goes first, so the `ByteBuffer` contents are untouched for the send pass. If no peer is mid-join, run the original once. The capture override is a thread-local flag read by our getter hooks; everything runs on the main thread (INFERRED).

### 1.3 Replay of the captures (partly OPEN)

- The capture sets are `_dynamicFinalGrabCapture` (+0x30), `_semiStatFinalGrabCapture` (+0x38), `_poolSpawnCapture` (+0x40) and `_poolDespawnCapture` (+0x48). Only `Initialise` and `RefreshStorage` clear them (CONFIRMED by every reference to those fields).
- `RefreshStorage` has 8 direct calls in 5 methods (CONFIRMED): `Level.GenerateCurrentConfig`, `IslandSaveData.LoadWorldFromHostStream`, `NetworkBigBoss.Client_OnDisconnected`, `NetworkPostbox.Initialise` and `ProgramDirector+<_Run>d__30.MoveNext`. So on the host the captures pile up until the next level generation or island change.
- The replay coroutines are `NetworkPostbox.CatchupFinalGrabs` and `CatchupPoolSpawns`. They resend through `CrossCallCRPC` and `UNetRouter.SendPoolSpawn/Despawn`, and both are started only by `NetworkPostbox.FinalCatchup()` (0x1D11560).
- **`FinalCatchup` has no direct caller, no out-of-line copy and no MethodInfo-pointer global.** OPEN: the replay may be dead code, or it may be started through a path the static scan does not see.
  - M4 probe: log entry to `FinalCatchup` and `NetworkPostbox+<FinalCatchup>d__141.MoveNext` (0x1D28610) during a vanilla 2-player join over our transport.
  - If they never run, the joiner's state comes only from the island save (world sync), the catch-up sequence and live traffic after caught-up. The capture double pass is then harmless and unneeded.
  - If they do run, the replay runs inside the joiner's join scope, so it goes to the joiner only (§2.5). Captures from before this join (an earlier joiner, or play before anyone joined) would then replay stale. The plan adds: when a peer enters Joining, clear the four capture collections by calling `Clear` on each through `il2cpp_runtime_invoke`. Not `RefreshStorage`: it also resets the id counters.
- The catch-up wait itself is CONFIRMED. `SendCatchup` sends a final `NullMessage`, then waits on `Wait.Until(...) | Wait.For(timeout)`. `RecvClientReady` (code 46) triggers `catchupRoutine`. On timeout it calls `UNetRouter.Disconnect` (see §1.5). On success it calls `SendEmblemData`, sets `+0x22 = 1`, then `Server_OnClientCaughtUp` and `SendCurrentRegionInfo`.

### 1.4 Peer table, serialized joins, join scope

Per peer: `{slot (1..cap-1), steam/our id, state ∈ Queued|Joining|CaughtUp|Leaving, present, caught_up, appearance bytes, id window (§2.3)}`. Slot 1 = the real `playerTwo` object; slots ≥ 2 = our P3+ objects (§3).

**Joins run one at a time.** A peer moves Queued → Joining only when all of these hold:
- no other peer is Joining;
- `NetworkBigBoss.joinAvailable` is true (the vanilla unjoinable-segment gate behind `RejectClient(4)`);
- the player cap allows it.

For the peer in the join slot (peer j):

1. **Admit.** For j ≥ 2 the game's connection object already exists. Do not call `AcceptP2PConnection`: it would replace `UNetRouter.connection`. Instead:
   - set raw `+0x21 = 0` (wbarrier-free bool write);
   - call `UNetRouter.Server_HandleOnConnect()` (0x1D55AD0, 0 params) under join scope j;
   - restore `+0x21 = 1`.

   `Server_HandleOnConnect` sets `+0x21 = 1`, calls `PrepareHostConnection`, which re-registers the handlers through `Dictionary.set_Item` and so is idempotent (CONFIRMED), then calls `NetworkBigBoss.Server_OnClientConnected` (under the swap it acts on Pk, §2.1).

   For j = 1 with no other peer, this is exactly the vanilla path through M3's connect seam.
2. **Handshake / world sync / catch-up.** Every inbound packet from j is dispatched under ctx j plus join scope j. Every frame's `MoveNext` of these coroutines is wrapped in join scope j:
   - `UNetRouter+<SendWorldSyncRoutine>d__61`, the coroutine that sets `Time.timeScale = 0` and streams the island save;
   - `UNetRouter+<SendCatchup>d__98` (contains `CatchupPlayers`, which spawns the remote monarch with static RPC 1003);
   - `NetworkPostbox+<FinalCatchup>d__141`, `<CatchupFinalGrabs>d__142` and `<CatchupPoolSpawns>d__143`.

   Wrap each with a MoveNext hook that sets the scope and swap on entry and restores them on exit.
3. **Caught up.** When `+0x22` goes to 1 inside `SendCatchup` (postfix on its MoveNext sees the edge), mark j CaughtUp, then:
   - send j its puppet spawns;
   - send every other caught-up peer a puppet spawn for j (§3.3);
   - leave the join slot.

   `Server_OnClientCaughtUp` runs inside that MoveNext under the swap. Its `Game.P2StateChanged(true)` is redirected for j ≥ 2 (§3.2).

**Island change re-syncs every client.**
- CONFIRMED: `UNetRouter.SendWorldInfo` (0x1D55710, 0 params) has exactly 2 callers:
  - `UNetRouter.RecvClientHandshake`: the handshake path, already under join scope j.
  - `NetworkBigBoss.SendWorldInfo`: called only from `ProgramDirector+<_Run>d__30.MoveNext`. This is the island path, and no join scope is active there.
- CONFIRMED: it clears `+0x22` and sends `WorldInfoMessage`. INFERRED: each client then requests world sync (84) and catch-up (42) again.
- CONFIRMED: `UNetRouter.NotifyLandChanged` (0x1D4D830) is called only from `NetworkBigBoss.NotifyLandChange`, which is called only from `ProgramDirector+<_Run>`. It sends a `NullMessage` when `IsClientPresent`.
- **Hook:** a prefix on `NetworkBigBoss.SendWorldInfo` (the island caller only). It marks every peer `caught_up = false` and puts it in state Queued(resync). It then runs the original under a **broadcast-to-joined** scope, so `WorldInfoMessage` reaches every peer. `NotifyLandChanged` is broadcast to joined peers the same way; it needs no per-peer state. The handshake caller is left to join scope.
- The peers' world-sync and catch-up requests are then served one at a time through the join slot.
- The world save is rebuilt for each world-sync request (vanilla). If that proves slow, a later change can reuse one save for all peers.
- This feeds the cap (§6).

### 1.5 Single-client teardown paths on the host (each needs a per-peer hook)

| Site | Vanilla effect | N-mode hook | Tag |
|---|---|---|---|
| `UNetRouter.RejectClient(int)` (0x1D52D00, 1 param; called from `Server_HandleOnConnect` and `RecvClientHandshake`, 4 sites) | `SendLeaveNowAndDisconnect(connection, reason)` kills the one connection. | **Replace** when join scope j and j is not the only peer: send `LEAVE_NOW(reason)` to j only, then drop j in our session. | CONFIRMED callers, INFERRED effect |
| `UNetRouter.Disconnect(Action, bool)` (0x1D4CAA0, 2 params) called from the `SendCatchup` timeout | Ends the session for everyone. | Prefix: if join scope j and other peers are joined, drop j only and skip the original. | CONFIRMED caller |
| `Disconnect` from `UNetRouter.UpdateHeartBeat` (heartbeat timeout, 60 s) | Same. | The game's single "last heartbeat" timer is fed by any peer's ack. Our transport owns per-peer liveness (PROTOCOL §5). Prefix on `UpdateHeartBeat`: in N-mode, refresh `lastHeartBeatRecvTime` (+0x54) while any peer is alive. | CONFIRMED caller, INFERRED sufficiency |
| `Disconnect` from `SteamPlatformManager.OnLobbyChatUpdate` | A lobby member change disconnects (polarity not decoded). | In N-mode the lobby is ours (§7). Prefix: translate to "drop that member's peer", and skip the original unless it is the host leaving. | INFERRED |
| `UNetRouter.RecvLeaveNow` (0x1D50D70, handler for code 22) | Leave the session. | Under ctx k on the host: drop k only. Client side unchanged. | INFERRED |
| `UNetRouter.Server_HandleOnDisconnect()` (0x1D55CE0) | Clears both flags, stops the catch-up and world-sync routines, `NotifyClientLeft`, `Server_OnClientDisconnected` (acts on `playerTwo`). | Called only when the **last** peer leaves. Other leaves run our per-peer leave (§3.5). | CONFIRMED effects |

### 1.6 Callers of the two flags, grouped by behaviour

Appendix A lists every caller, sorted into these groups by a name rule. The grouping is INFERRED; the per-group counts are exact for that rule.

The grouping is INFERRED, from method names plus whether the method also calls a send primitive (`CallMethodRemotely`, `CallStaticRPCRemotely`, `UNetRouter.Send*`, `PositionSync.Send*`). The counts are CONFIRMED (§1.1). Under the plan every group gets the answer from §1.1 automatically. The table shows that this answer is right for each group.

| Group | Members (examples; full lists come from `dump/cpp2il-isil-annotated` by the method in §1.1) | Right answer in N-mode | Covered by |
|---|---|---|---|
| **G1 send gating (host)**: "is there anyone to send to" | ~190 `Send*`/`Set*` methods, e.g. `Damageable.SendHP`, `AnimationSync.SetAndSend*`, `Kingdom.Send*Count`, `Director.SendCurrentTime`, `Game.Send*ToClient`, `PositionSync.Update/SendFullPos`, `EnemyManager.SpawnWave/StartRedMoon/StartDarkness`, `QuestManager.Set*`, `CurrencyBagHandler.SendUpdateCurrencyBag`, `Wallet.SetCurrency/SuckCurrency` | any caught up / any present | getter hook |
| **G2 capture sites** | `CRPCHeader.CallMethodRemotely`, `NetworkPostbox.SendPoolSpawn/SendPoolDespawn` | send to caught-up peers **and** capture for the joiner | double pass (§1.2) |
| **G3 pool/registry bookkeeping** | `Pool.AttemptSpawnSync/Despawn/DespawnOrDestroy/DoUpdate/FastDespawn/SpawnGO`, `NetworkPostbox.RegisterObject`, `PoolManager.OnNetChange`, `IslandSaveData+ObjectData..ctor` | any | getter hook |
| **G4 "is P2 here" gameplay** | `Managers.get_IsP2Active` / `get_IsP2Playing` (41 + their callers), `CurrencyBagHandler.OnP2JoinLeaveHandler`, `Kingdom.CheckCrownsAfterCoop`, `CampaignSaveData.ApplyStartPosition`, `DogSpawn.OnTriggerEnter2D`, `ChallengeManager.PerformRankUp` | any present (P2-class players exist) | getter hook. Rules that need "all players" get their own hook (§4). |
| **G5 join flow** | `UNetRouter.SendWorldInfo`, `Game.SetClientConnectingFinished`, `ProgramDirector+<_Run>`, `UNetRouter.NotifyLandChanged` | the joiner's own flags | join scope (§1.4) |
| **G6 client-side waits** | `Archer+<WaitForCatchupAndSyncGuardSlot>`, `PlayerCargoCollector`, `QuestCompletedEnablerMP`, `QuestStepEnabler`, `SphinxPuzzleController` `WaitForCatchupThen*` lambdas, `Menu+<_ShowTwoPlayersRequiredPrompt>` | client value (unchanged) | pass-through on clients |
| **G7 UI / platform** | `Menu.Update/UpdateMenuStatus/_Show*Panel`, `LoginScreens`, `PlayFab*Screen`, `RichPresence`, `SteamPlatformManager.OnGameOverlayActivated`, `Game.get_playingOrInMenuWithClient`, `DebugTools` | any present | getter hook (cosmetic) |
| **G8 enemy and unit behaviour that sends** | `CrownStealer.*`, `Lurker.*`, `Troll.*`, `WarriorGhost*`, `GreedQueen*`, `Merchant*`, `Damageable.ReceiveDamage` | any | getter hook |

---

## 2. Per-peer context while processing client k's packets (M4/M5)

### 2.1 The `playerTwo` swap

While the host dispatches one inbound packet from peer k (k ≥ 2), set:
- `Kingdom.playerTwo` (+0x88) = Pk;
- `NetworkBigBoss.p2Model` (+0xA8) = Pk's `PlayerModel`;

and restore both afterwards. Peer 1 needs no swap. Writes go through `il2cpp_gc_wbarrier_set_field` (exported, RVA 0x1744170; CONFIRMED export). The dispatch is a call to `SteamNetworkConnection.Receive(byte[], int)` (0x1D3D650, the batch decoder that dispatches through `_handlers`; CONFIRMED) or whatever M3 settles as the inbound seam.

Two safeguards:
- Make that call through `il2cpp_runtime_invoke` with an exception out-parameter. A managed exception thrown by a handler then comes back to us as an object, and the swap is always restored. M1 notes that an exception unwinding through a detour frame is still unexercised, so the dispatch must never rely on unwinding through our frame.
- A per-tick check in the `Game.Update` hook: if `playerTwo` is not the real P2 outside a dispatch, log, restore it, and turn N-mode off.

The swap covers **synchronous** work only. The handler sets, from the dump:
- 304 CRPC handlers, from every `NetworkPostbox+DynAction` constructor site that feeds `CRPCHeader.RegisterRPC`;
- 54 static-RPC handlers, from every `StaticPostbox+StaticRPC` constructor;
- the `UNetRouter` message handlers registered in `PrepareConnection`, `PrepareHostConnection` and `PrepareClientConnection`.

Handlers whose bodies read a player slot, call `GetPlayer` / `IsP2Active`, or start a coroutine or haglet are listed below. CONFIRMED by scan. The scan covers named field reads, `[kingdom+0x88]` raw reads after the managers getter, and the named calls.

Limits of the scan:
- It covers the handler's **direct body only**; callees are not followed.
- The 4 handlers in namespaced files (`Rulers.ItemBasedRulerAbility`, `AssembledBuildProject.*`) were scanned separately. The only hit was `AssembledBuildProject.ReceiveAssemblePartCall`, which starts a coroutine.
- The 42 `UNetRouter` / `NetworkBigBoss` `Recv*`, `Server_*` and `Client_*` methods were scanned as well. `Server_OnClientConnected`, `Server_OnClientDisconnected` and `Client_OnDisconnected` read the P2 slot; that is the design in §1.4 and §3.6. `RecvCatchupRequest` starts the catch-up coroutine, which §1.4 wraps.
- The lambda handlers (`Player`, `Ghost`, `WorkableWharf`, `GhostHintObjectText` `<BeginRegisteringRPCs>b__*`) are among the 304 and had no hit.

| Handler | Reads | Runs on host for client input? | Swap covers it? |
|---|---|---|---|
| `Payable.RecvPay` | `playerTwo`, `playerOne`, raw +0x88 | yes (payment request; the host can deny) | **Yes** for the host branch. Its **deny reply** must go to the origin peer only: the client branch refunds that machine's own `playerTwo` wallet, so a broadcast would refund every client (§2.5). |
| `Payable.RecvTransactionStarted` | `GetPlayer(id)` | yes | yes: `GetPlayer(1)` reads +0x88 (A3 CONFIRMED) |
| `Payable.RecvPayState` | raw +0x88 | host → client (INFERRED) | n/a on host. Client side: the payload player id needs per-recipient rewriting (§2.4). |
| `Player.RecvCrowned` | `playerOne`, `playerTwo`, `IsP2Active`, `playerId` | INFERRED both ways | Host: yes. Client: puppets need §3.3 handling. |
| `*.RecvControllerRequest` (Archer, Beggar, Berserker, Boar, Enemy, Farmer, JavelinThrower, Knight, WarriorPeasant, Worker) | `GetPlayer(id)` | yes | yes |
| `*.RecvCameraFocusRequest` (same 9 types) | `IsP2Active` | yes | yes (any present) |
| `Hermit.RecvHermitRide` | `GetPlayer(id)`, then starts `Hermit.DelayedMount(int)` (0x1B7F270, 1 param) | yes | **No, for the deferred part.** `<DelayedMount>d__72.MoveNext` calls `GetPlayer` later, outside the swap. Fix: hook `Hermit.DelayedMount` and record `{returned enumerator → k}`, then swap around that enumerator's `MoveNext`. Generic name: "context-carrying coroutine". |
| `SerpentLevelTrojanHorse.ReceivePlayerEnteredCall` | `GetPlayer(id)`, starts `OnPlayerInsideRoutine` (which calls `GetPlayer` and `SendSecondaryInputTo`) | yes | Deferred part not covered: same fix as above. INFERRED that it starts the routine. |
| `Banker.ReceiveHideState`, `Chest.ReceiveCompleteCall`, `FireTower.RecvFire`, `PersephoneCage.ReceiveFreePersephoneVisualUpdates`, `SimpleHint.RecvHint`, `EnemyManager.RecvRedMoonStart` | start coroutines | host → client (INFERRED) | n/a |
| `Director.RecvCameraTargetOverride` (static) | `playerTwo` | host → client | n/a on host. On clients it targets the local camera. Leave it. |
| `Kingdom.RecvSpawnP2` (static 1003) | `playerTwo` | host → joining client only | n/a on host. It must reach **only** the joiner (join scope). |
| `UNetRouter.RecvP2SelectSkin` / `RecvP2ApperanceReroll` / `RecvPlayerData` → `NetworkBigBoss.HandleRecvPlayerData` (`model.playerId == 0`) | `p2Model`, `CampaignSaveData` P2 appearance fields | yes (join) | The swap covers `p2Model`, but these also write **`CampaignSaveData.player2Appearance`**, the real P2's saved look. For k ≥ 2: prefix-replace, store the message bytes in the peer's table, and apply the look to Pk (§3.4). |

Where the swap fails, by kind:
- **Deferred work:** the `DelayedMount` and `OnPlayerInsideRoutine` rows above.
- **Code that needs the real P2 and player k together:** rules like the boat check are not inside inbound dispatch, so the swap is never active there. §4 hooks them directly.
- **A reference stored during the swap and compared later:** for example `Payable.interactingPlayer` set to Pk. This is correct by design, because Pk is a real object.

### 2.2 Fixed-id remap (900-999 P2 ids → player k's block)

- The monarchs are registered as `RegisterObject(go, 900/901, CRPCType 1)` in `Kingdom.SetupPlayerIDs` (CONFIRMED).
- `NetworkPostbox` defines 101 short constants: 900-999 plus `FixedIDStart = 14000`. No constant lies below 900 (CONFIRMED). `NextSemiStaticID` / `NextDynamicID` start at 1000.
- **New block for P3+: 800-899**, INFERRED free. The M4 probe must assert that no live `SemiStaticObjects` / `DynamicObjects` key lies in 700-899 after an island load.

Slot s ≥ 2 uses `base(s) = 800 + 10·(s-2)`:

| Offset | Object | P2 id it mirrors |
|---|---|---|
| +0 | monarch | `Player2ID` 901 |
| +1 | default horse | `P2DefaultHorseID` 924 |
| +2..+5 | ruler abilities | 955-958 |
| +6 | item-based ruler ability | `P2ItemBasedRulerAbilityID` 967 |
| +7 | Heimdal item | `P2HeimdalItemID` 977 |
| +8 | Loki item | `P2LokiItemID` 979 |
| +9 | reserved | none |

P3+ have no dog id (no dog). Steeds: superseded by Stephen's correction 2026-12-11 (every player gets their own steed, special steeds included), so P3+ need special-steed ids after all; open work, see §3.5.

**Per-peer involution `σ_k`:** swap slot 1's block with slot k's block. Ids outside the two blocks are unchanged.
- Inbound from k: `id_host = σ_k(id_wire)`.
- Outbound to k: `id_wire = σ_k(id_host)`.

So client k keeps believing its own monarch is 901, and sees the real P2 as the puppet in block `base(k)`. Peer 1 has `σ_1 = id`. Applied to:
- the CRPC header `objectID` (int16) of codes 90 and 100;
- the ids inside reclamation calls (function 255: `hostNetID`, `clientNetID`);
- the payload ids of §2.4.

### 2.3 Client dynamic ids (15000+)

- `IsHostNetId(id) = id < 15000` (CONFIRMED). A client seeds its counters with 1000 + 15000 = 16000 in `RefreshStorage` (WORLD-STATE).
- `GetNextID(type)` returns the counter (`NextSemiStaticID` +0x18 / `NextDynamicID` +0x28). `ReserveNextNetId` increments until the id is free in the dictionary. Neither wraps or checks for overflow (CONFIRMED for the visible logic).
- All clients run our mod. **Plan:** a postfix on `NetworkPostbox.RefreshStorage` on modded clients reseeds both counters to the start of the client's own window:
  - window W = ⌊(32767 − 16000) / (cap − 1)⌋;
  - window start = `16000 + (slot−1)·W`.

  That gives W = 5589 at cap 4 and 2395 at cap 8. Every island load runs `LoadWorldFromHostStream → RefreshStorage`, which resets the window (CONFIRMED caller).
- The host validates every inbound id ≥ 15000 against the sender's window. An id outside the window gets a dynamic translation entry `(peer, wire id) ↔ host id`, allocated from a spare range and freed on despawn or reclamation, and is logged. This covers a client whose usage outgrows W.
- Outbound CRPCs about objects in peer k's window go only to k. Those objects exist only on k and the host until `HandleHostReclamation` re-keys them (INFERRED), so other peers drop them.
- OPEN: how many client-range ids a client allocates per island. M4 capture counts them, and the count sets W.

### 2.4 Player ids inside payloads

Function ids are assigned at runtime by registration order. Hook `CRPCHeader.RegisterRPC(NetworkPostbox+DynAction)` (0x1CFF2A0, 1 param, 306 callers) on both sides. Record, per header, `functionID → DynAction.method` name, read through the delegate's `method` field and `il2cpp_method_get_name`. That gives a registry keyed by `"Type.Method"` that both machines agree on.

Senders that write a player id into the CRPC arguments (CONFIRMED by scan; a lower bound):
- the `SendControllerRequest(int)` and `SendCameraFocusRequest(int)` pairs of Archer, Beggar, Berserker, Boar, Enemy, Farmer, JavelinThrower, Knight, WarriorPeasant and Worker;
- `Crown.SendAssignDroppedCrown(int)`;
- `Hermit.SendOnHermitRide(int)`;
- `Payable.SendInteractingPlayer(int)` and `Payable.TransactionComplete`;
- `Payable.SendTransactionStarted` (NETCODE);
- `SerpentLevelTrojanHorse.SendPlayerEnteredCall(int)`;
- `TeleporterExit.DoTeleport`.

For each one, the receive handler's first `ByteBuffer.ReadInt` position gives the offset. The registry lists `(handler name, byte offset)`.

Rewrite rules:
- **Outbound** to peer j: player id 1 → j, j → 1. Ids are host ids: 0 = host, 1 = P2-class. Host-side P3+ carry `playerId = 1` (§3.1), so an outbound id 1 sent while the host's origin context is k ≥ 2 means "player k" and becomes `σ_j(k)`.
- **Inbound** from k: the client wrote its own id 1. Leave it as 1. Under the swap, `GetPlayer(1)` returns Pk.

OPEN: static RPCs whose payloads carry player ids or net ids. The 54 static handlers are enumerated; the M4 capture marks which payloads vary with the player.

**Built for payments (2026-12-12, nplayer.rs `h_recvpay`).** `Payable.RecvPay` asks for and answers a payment; on an approval every copy runs `Pay` for the payer, and for a steed that is the payer's `Ride`. The payer is the game's player number, 1 for every client, so every other client took the payment for its own: seen live (run-1797127144), player 2's purchase put the third player's own monarch on the steed on player 3's screen, and the third player's purchase did the same to player 2. A denied payment would have been paid back to every client.
- The host writes `100 + slot` into the request before the game reads it. The game treats every number but -1 and 0 as "its client", and its answer carries the number along to everyone. No rewriting per recipient is needed.
- The payer reads it as 1 again. Another client runs the message with the payer's puppet as `Kingdom.playerTwo` (put back when the call ends), so the purchase happens to the puppet: the same steed object as on the host, by the game's own `Ride`.
- This covers every payable, not only steeds. The other senders in the list above still say 1.

**A horse somebody got off (same date).** For the next purchase the steed left behind must be the same object on every copy:
- A client in a slot >= 2 loads player 2's world, so its own horse had the net id of player 2's horse. Once, when the host has counted it caught up (the host's second HELLO, after the skin select, which gives the monarch a new horse), it takes the slot's own horse id (the client reads it as 924), and player 2's puppet gets the one it had, whichever puppet comes first. A steed it buys later keeps the world's id. The id is moved with the game's `NetworkPostbox.HandleHostReclamation` (`np::rename`): taking an object out and registering it again leaves it unregistered, because its parts keep the old header.
- A clone's horse keeps its `Persistent` now (the game switches it off on a ridden steed, so it is still not saved): `Steed.SetMode` threw without it when somebody else got on that horse.
- On the host, the horse a Pk gets off sends its position from then on; a client reports that horse's id READY once its puppet is off it, so the host's messages about it come through.
- When a slot >= 2 player leaves, a steed of the world it had paid for stays in the world, and the horse it started on goes (its id is the slot's), unless somebody rides it.
- A monarch's `PayablePlayer` keeps a list of renderers to light up; a clone's was made with its first horse in it and threw on the host once that horse was gone. It is refilled after each `Ride` of a clone.

### 2.4b The `playerId = 1` ambiguity outside dispatch

The swap and the origin context exist only during inbound dispatch. Two cases fall outside it.

**Host-originated sends.** `Payable.TransactionComplete`, `TeleporterExit.DoTeleport`, `Payable.SendInteractingPlayer`, `Crown.SendAssignDroppedCrown` and similar senders can fire from the host's own simulation.
- Rule: the payload rewrite never uses context. It resolves the slot from the **`Player` object at the sender**, then writes `σ_j(slot)` for each recipient j.
- A prefix on each sender in the §2.4 list records the call's `Player → slot`, taken from our side table.
- Senders that take only an `int` resolve it through the calling object's stored player reference, for example `Payable.interactingPlayer`.
- Where no object is reachable, the sender is logged and the message is broadcast with id 1 unchanged (P2's view). The M4 capture lists these senders.

**Stored ids resolved later.** `Kingdom.GetPlayer` has 49 direct calls in 35 methods (CONFIRMED).
- Callers besides the §2.1 handlers and the two deferred routines there:
  - `AmbientRegion.GetWeight`;
  - `Bomb.IsPlayerPresent`, `NumPlayersinFront`, `UpdateState`;
  - `BombablePortal+<DropStones>d__55` and `+<IntoCaveRoutine>d__63`;
  - `CameraMarshaller.ResetTargetForAllPlayers` and `ShakeForAllPlayers`;
  - `ChariotAnimationHelper.OnAnimShake` and `PegasusAnimationHelper.OnAnimShake`;
  - `CrownStealer.ShouldRetreat`;
  - `DebugTools.*` (4);
  - `Game+<SaveGameWithFailurePromptRoutine>d__126`;
  - `HeatHaze.CalculateSpeedScale`;
  - `HermesDock.TrySpawnMissingShades`;
  - `InfoText.SetPosition`;
  - `Payable.RefreshIndicatorPositions`.
- INFERRED from the names: these loop over ids 0 and 1 ("for all players"). So they never see P3+; nothing is misrouted to P2.
- Gameplay gaps for M6:
  - `Bomb.*`: P3+ do not count as near a bomb;
  - `BombablePortal` cave entry: P3+ are not moved into the cave;
  - `CrownStealer.ShouldRetreat`: only P1/P2 crowns are considered.

  Fix each with a postfix that also checks `_activePlayers[2..]`. The camera, ambience and UI callers need nothing, because they are per machine.
- INFERRED from the list: no non-handler caller stores an id and later resolves it through `GetPlayer(1)`.

### 2.5 Send routing on the host

Every outbound game message gets one scope:

| Scope | When | Recipients |
|---|---|---|
| **Joiner** | Any send during join scope j: handshake ack, world info, world sync chunks, catch-up steps, static 1003 from `CatchupPlayers`, final-grab and pool replay | j only |
| **Reply** | Sends during ctx k whose function is on the reply list. The first entry is `Payable.RecvPay`'s deny; the list is extended from the M4 capture. | k only |
| **Relay** | Inbound CRPCs from k whose remapped objectID is in k's own block (monarch, horse, abilities and items), plus position updates for them | all other caught-up peers, each through its own σ |
| **Broadcast** | Everything else: world CRPCs, pool spawn/despawn, static RPCs, heartbeats | CRPC, pool and position traffic: caught-up peers. Static RPCs: joined peers, because vanilla sends them to a present but not yet caught-up client too (§1.2). |

Each recipient gets its own copy, rewritten with its σ and its payload rules. kmp-net already provides `CaughtUp`, `CaughtUpExcept(p)`, `Joined` and `One(p)` targets (PROTOCOL §6).

---

## 3. Player objects for P3+ (M5)

### 3.1 Host: creating Pk

Facts (CONFIRMED unless tagged):
- `Kingdom.SetupPlayerIDs()` (0x1BD5C50) and `UpdatePlayerIDs()` (0x1BDAA90) both call `GameObject.FindGameObjectsWithTag("Player")`. They assign `playerId == 0` → `playerOne` and `== 1` → `playerTwo` (last one wins), then call `SetupAsPlayer(0/1)`.
  - `SetupPlayerIDs` also registers 900/901.
  - Callers: `Kingdom.OnLevelLoaded` → `SetupPlayerIDs`; `Kingdom.HandleAuthorityChange` → `UpdatePlayerIDs`.
- `Player.SetupAsPlayer(int)` (0x1DD8A20) rejects ids other than 0 and 1 (A5). Its id-1 arm also routes secondary input and targets `GetCameraForPlayerID(1)`, which is camera 1 on the host.
- `Kingdom._activePlayers` (+0xD0): `new Player[2]` in the constructor. `OnLevelLoaded` stores `playerOne` at [0], and `playerTwo` at [1] when the `Managers` co-op static is set. `HandleOnP2JoinLeave(bool)` stores `playerTwo` or null at [1]. `get_ActivePlayers` filters nulls.
- About 40 types use the "Player" tag for trigger and collision checks (enemies, portals, droppables, triggers). So **P3+ clones must keep the tag** or the world will ignore them.
- `Player` lifecycle is light: `Awake` (crown and skin setup), `OnEnable`/`OnDisable` (`Game.OnLose` add/remove), `Start` (two event subscriptions, `get_hasCrown`, `IsP2Active`, `Damageable.set_invulnerable`).

Pk must exist before its admission runs `Server_OnClientConnected` under the swap (§1.4). So Pk is created twice:
- at admission of slot s, right before `Server_HandleOnConnect`, if a level is loaded;
- again for every joined slot, in a postfix on `Kingdom.OnLevelLoaded` (0x1BCBC20), because the island load may rebuild the scene (OPEN, §4.2).

Steps, on the host, in N-mode, for slot s ≥ 2:

1. `UnityEngine.Object.Instantiate(Object)` on `kingdom.playerTwo.gameObject`. Clone `playerTwo` on **both** host and clients, so the component order matches and `RegisterRPC` function ids line up (INFERRED: same prefab).
2. **Destroy the clone's `Persistent` component at once**, so the clone is never written into the island save or the world-sync stream. INFERRED: `IslandSaveData` collects `Persistent` components. M4 probe: save in a test profile with a clone present and diff the save.
3. Write `playerId` (+0x2A4) = 1 directly. Do **not** call `SetupAsPlayer`. Name the object `"Player {s+1}"`.
4. `NetworkPostbox.RegisterObject(clone, base(s), 1)` (0x1D14CF0, 3 params).
5. Grow `_activePlayers` to `cap` (a new `Player[cap]` via `il2cpp_array_new`, entries copied, stored with a wbarrier), and set [s] = Pk.
6. Remote state, the same as `Server_OnClientConnected` does for P2:
   - `PositionSync.SetLocalSyncState(false, true)`;
   - `hasLocalAuthority (+0x220) = false`;
   - hide the wallet bag.

   The simplest way is to run `NetworkBigBoss.Server_OnClientConnected` (0x1D0D750, 0 params) under the swap for slot s during admission (§1.4). Under the swap it acts on Pk (CONFIRMED body acts only on `playerTwo`).

**Prefix and postfix on `SetupPlayerIDs` / `UpdatePlayerIDs`:** set every clone's tag to `"Untagged"` before the call and back to `"Player"` after. Without this they would reassign `playerTwo` to a clone and register 901 on it (CONFIRMED selection logic).

**Why `playerId = 1` for every remote monarch on the host:**
- With ids 2+, the `SetupAsPlayer` guard rejects them.
- `GetCameraForPlayerID(2)` returns **camera 0**, so P3 would take over the host's own camera (C3 CONFIRMED).
- Every `!= 0` site (payables, `AssumeControl`, damage) would need individual handling.

With `playerId = 1`, P3+ behave as P2 everywhere the game branches on the id. The cost is that every P1/P2 "slot" field keyed by id collides. Those get per-slot side tables, keyed by our `Player → slot` map:

| P2 slot | Collision | Fix | Milestone |
|---|---|---|---|
| `Kingdom.droppedP2Crown` (+0xE8) via `Crown.AssignDroppedCrown(int)` (0x24B7080, 4 callers) | P2's and Pk's dropped crowns share one slot | Prefix: if `crown.owningPlayer` (backing field on `Crown`) is Pk with k ≥ 2, store in `droppedCrown[k]`, skip the slot write, and still send `SendAssignDroppedCrown` with the rewritten id. `GetDroppedCrown(int)` (0x1BC38B0), `GetNearestDroppedCrown` and `Player+<PickupCrown>d__268` consult the table for Pk. The despawn routines that clear the slot by name (Troll, Lurker, GreedKnight, CrownStealer, AnubisWarriorEnemy) are covered by the any-crown rule (§4.1): losing any crown ends the run. | M6 |
| `Kingdom.teleExitP2` / `TeleporterExit.SetPlayer` | one exit slot | side table; INFERRED low impact | M6 |
| `Kingdom.playerTwoGhost` | hint ghost | P3+ get no ghost hints | none |
| `Payable` P2 highlight and indicator rows (E2) | P2..PN share the P2 row **on the host screen only** | accepted: cosmetic, host only | none |
| `Blender` P2 stack, `AmbientManager` P2 weights | camera 1 only, which is inactive online (INFERRED) | none | none |
| `Stats.Increment(p1, p2, id)` (F5) | P3+ actions credit the host's P2 stats | accepted. Clients earn their own stats locally (INFERRED vanilla). | none |

### 3.1b What joiner k loads as its own monarch (OPEN)

- The world-sync stream is the host's island save (`IslandSaveData`; CONFIRMED in WORLD-STATE).
- Pk has no `Persistent` component, so the stream carries the **real P2's** player record.
- Client k applies that record to its own `playerTwo` through `Player`'s `Persistent.IBehaviour.ApplyData`, which branches on `playerId` and re-registers 901 (A6).
- Without a fix, client k starts with P2's position, wallet and crown state.

**Plan (INFERRED; needs the probe).** The save for k is built under join scope k, inside `<SendWorldSyncRoutine>d__61.MoveNext`, so the swap already makes `playerTwo` = Pk there.
- If the save collector reads players through `playerTwo`, the swap covers it.
- If it reads them through the `Persistent` registry instead, give Pk a temporary `Persistent` and take the real P2's out of the registry while the save is built, then restore both.

M4 probe: dump the player records in a world-sync stream built under the swap, and check which object each one came from.

Until the probe runs this stays OPEN. Fallback: after client k applies the save, send k a kmp control message with Pk's position, wallet counts and crown state, which the client applies to its own `playerTwo`.

### 3.2 Join and leave events for slot ≥ 2

- `Game.P2StateChanged(bool)` (0x1AE4970, 3 callers) fires the single P2 join/leave event. Subscribers (A12): `Kingdom.HandleOnP2JoinLeave`, `Wallet.OnP2JoinLeaveHandler`, `CurrencyBagHandler.OnP2JoinLeaveHandler`, `PlayerCargoCarrier`, `TimePlayedTracker`, `Dog`, `EgyptHeraldCharacter.HandlePlayerTwoJoinLeave`, `HeimdalItem.OnP2JoinLeave`, `ItemBasedRulerAbility.OnP2JoinLeave`, `Precipitation`, `StagSpawnerHelper`.
- For slot ≥ 2, `Kingdom.HandleOnP2JoinLeave` would write Pk into `_activePlayers[1]` (CONFIRMED store), and on leave would null out the real P2.
- Prefix-replace `P2StateChanged` when the current slot context is ≥ 2. Instead run our per-slot join:
  - `_activePlayers[k] = Pk`;
  - call `Kingdom.SendArcherCount` / `SendKnightCount` / `SendFleetBoatCount`, as `HandleOnP2JoinLeave` does;
  - initialise Pk's wallet.

  The other subscribers are P2 cosmetics or P2 companions, and P3+ have no companions (INFERRED).

### 3.3 Clients: puppet monarchs

A new kmp-net control message, `PUPPET_SPAWN{slot_view, id_block_base, appearance bytes, x}`, is sent by the host when a peer reaches CaughtUp, in two directions:
- to every other caught-up client, describing the new peer;
- to the new peer, one for each existing player other than the host and itself. In the new peer's view, the real P2 is `base(k)` through σ_k.

On the client, the puppet setup:
1. Clone `kingdom.playerTwo.gameObject`, the same source as the host (§3.1).
2. Destroy its `Persistent` component.
3. Write `playerId = view slot` (2+). On a client a puppet must never be "1", which is the local monarch; puppets are inert, so they need no P2-class treatment.
4. Do not call `SetupAsPlayer`: no camera, no input.
5. `RegisterObject(clone, id_block_base, 1)`.
6. `PositionSync.SetLocalSyncState(false, true)` and `hasLocalAuthority = false`.
7. Do not tag it untagged on clients. INFERRED: clients do not run world triggers, because world simulation is gated by `HasWorldAuth`.

Puppets move by the relayed `PositionSync` CRPCs addressed to their id (relay scope, §2.5), interpolated by the game's own receiver (`PositionSync.ReceivePositionUpdate`). Player CRPCs (stamina, eat, sparkle, rear, knockback, crowned) act on `this` and so drive the puppet.

`Player.RecvCrowned` reads `playerOne`/`playerTwo` by `playerId` (CONFIRMED reads). For a puppet (playerId ≥ 2) it falls through. OPEN: what it does then. M5 test: drop and pick up a P3 crown and watch the puppet on a third client.

`PUPPET_DESPAWN{slot_view}` on leave: `SetActive(false)`, then `Destroy` after a grace period.

### 3.4 Appearance

- Vanilla carries looks through `UNetRouter.SendPlayerData` (a `PlayerAppearance[2]`), `INITIAL_CONNECT_PLAYER_MODEL` (43), `REQUEST_PLAYER_REROLL` (61) and `SELECT_PLAYER_SKIN` (62). They land in `NetworkBigBoss.p1Model`/`p2Model` and in the `CampaignSaveData` P1/P2 appearance fields (F1, F3, F4).
- For k ≥ 2 the host stores k's 43/62 payloads in the peer table. It applies them to Pk by calling the game's own appearance path on Pk while `p2Model` is swapped. INFERRED target: `Player.SetupPlayerModel` / `RecolorPlayerWithContentDependencies(int, MonarchType, …)`, the latter static with 8 params. The host keeps `CampaignSaveData.player2Appearance` untouched.
- The bytes ride in `PUPPET_SPAWN` to other clients, which apply them to the puppet the same way.
- Reroll during join (`AllowPlayerReroll` 60) works through join scope.
- OPEN: which call applies a `PlayerModel` to a `Player` object. M5 reads `HandleRecvPlayerData`'s callees.

### 3.5 Steeds and dog

**SUPERSEDED for steeds (Stephen's correction 2026-12-11, STATUS.md):** every player gets their own steed like vanilla 2-player mode, special steeds included, for P3+ too. Only the dog stays host-only. The steed parts below are the old plan and must be redone; the dog part still holds.


- **Default mount for P3+.**
  - `NetworkPostbox.SteedTypeToCode(SteedType)` (0x1D179F0, 1 param, 9 callers) maps `P1Default` → 923 and `P2Default` → 924 (CONFIRMED constants). `Player.Ride(Steed, bool, bool)` (0x1DD54B0, 4 callers) calls it.
  - Host plan: on Pk creation, clone `playerTwo`'s current default steed, or instantiate the same prefab. INFERRED path `Prefabs/Steeds/Horse Regular P2` (G1).
  - Then call `Pk.Ride(steed, true, false)`. `applyToCampaign = false` keeps P3+ out of the campaign save.
  - `Player.Ride` is hooked with a "riding player" context. A `SteedTypeToCode` postfix returns `base(k)+1` instead of 924 when that context is Pk.
  - Clients get the steed through the normal registration and relay. INFERRED: the steed's `PositionSync` is a separate object in the relay set.
- **Special steeds.** `SteedType` has per-player variants: `P1/P2Griffin`, `P1/P2Warhorse`, `P1/P2Wolf`, `Stag/P2Stag`, `Kelpie/P2Kelpie`, `Reindeer_Norselands/P2Reindeer_Norselands` (CONFIRMED enum).
  - P3+ never receive one: they only ever get the default.
  - For P2 (a client), the literal reading of the rule is host only. Hook `ChallengeData.GetChallengeDefaultSteed(int player, int biome)` (0x2449610, 2 params, 2 callers): return `P2Default` for `player != 0`.
  - The P2 spawners stay as-is until confirmed: `StagSpawnerHelper.SpawnSteed`, `Farmhouse+<SteedGathering>`, `SteedSpawn` P2 variants.
  - World steeds bought at stables (Bear, Unicorn and others) are shared world objects and stay open to everyone.
- **Dog.**
  - `Dog.SetupDog(int)` uses `DogID1` 922 / `DogID2` 964 (CONFIRMED). `DogSpawn.Awake` caps the spawners at 2. `DogSpawn.OnTriggerEnter2D` (0x1A3F5B0) reads `playerTwo` (B list).
  - Rule: a prefix on `DogSpawn.OnTriggerEnter2D` ignores any player other than `playerOne`. P3+ never get a dog id.
- **Decision for Stephen (not blocking):** does "host only" also remove vanilla P2's dog and special steed, or only P3+'s? The plan implements host only for everyone, behind `rules.extras_host_only = true`. Set it to false to keep vanilla P2.

### 3.6 Leave of peer k ≥ 2 (`kmp` per-peer leave; replaces the vanilla path)

Our routine, under the swap for k:
1. On Pk, the same calls `Server_OnClientDisconnected` makes (CONFIRMED list): `CancelTransaction`, `DropFloatingCurrency`, `DumpPassenger`, `SetActive(false)`.
2. Reset the `DroppableCurrency` that k owned.
3. `Wallet.TransferImportantCurrencies` for Pk's wallet, which moves important currencies to P1 or drops them (I6).
4. `_activePlayers[k] = null`, and remove the dropped-crown table entry.
5. **Do not** call `CheckCrownsAfterCoop` (it is P2-slot logic) or `P2StateChanged(false)`.
6. Despawn Pk's steed.
7. `PUPPET_DESPAWN` to the others.
8. Free k's id windows.

The last peer leaving runs the vanilla `Server_HandleOnDisconnect`.

---

## 4. Rules (M6)

### 4.1 Lose when any crown is lost

The lose rule is `Enemy.HandleCrownLoss(Damageable, Crown, IUnitController)` (0x1A635E0, 3 params). It is called from the crown-carrying despawn routines (10 direct calls). The game is lost when any of these holds (B2 CONFIRMED; call order re-read here):
- **(a)** not in an MP challenge and `GetCrownsLeft() == 0`;
- **(b)** `ChallengeData.InMpChallenge` and `GetCrownsLeft() <= 1`, which is the co-op challenge "either crown" rule;
- **(c)** `!IsP2Active && !playerOne.hasCrown`.

The outcome (cave loss, `LossReload` or `Game.Lose`) is chosen after the condition, the same way for (a), (b) and (c).

`Kingdom.GetCrownsLeft()` (0x1BC3550, 0 params) has exactly 2 direct calls, both in `HandleCrownLoss` (CONFIRMED), and no copies.

**Plan: replace `GetCrownsLeft` in N-mode with `any_lost ? 0 : N`.** Here `any_lost` means some active player has no crown and their crown is not lying on the ground un-held (`!hasCrown && (dropped == null || dropped.heldByFoe)`), checked over all slots with the §3.1 table. The result:
- branch (a) loses exactly when any crown is lost (0 == 0);
- branch (b), the co-op challenge path, loses on the same condition (0 ≤ 1), so challenges behave the same.

This reuses the game's own rule path and outcome selection. It does not force `get_InMpChallenge` (24 callers), which also changes challenge rewards and conditions elsewhere. CONFIRMED structure, INFERRED `heldByFoe` semantics (the B1 reading).

Game over reaches the clients through `Game.SendLoseToClient` (broadcast). The co-op game-over text (`Texts.gameOverCoop`) stays.

### 4.2 All players must be aboard to sail

`BoatSailPosition.CanPay(Player)` (0x2278500, 1 param). It overrides `Payable.CanPay`, so callers reach it through the vtable and the body hook catches every call. The usym table gives the same merged name record for 0x2278420, 0x2278500 and 0x2279090. `methods.tsv` names 0x2278500 `CanPay` and the other two `BoatSailRoutine(Player)` and `HintRoutine()`, so there is no second copy (CONFIRMED). The method does the following (CONFIRMED reads):
1. checks the base `Payable.CanPay`;
2. measures P1's distance to the sail position against `playerPayDistance`;
3. if `IsP2Active`, measures `playerTwo`'s distance;
4. combines the two (INFERRED: both must be within range; the combine block is only partly decoded).

**Plan: postfix.** If the result is true and N-mode is on, also require every slot ≥ 2 player in `_activePlayers` to be within `playerPayDistance` of the sail position. Otherwise return false. The `p1Hint`/`p2Hint` hint objects are not extended; P3+ get no hint arrow.

Moving P3+ with the boat:
- `Boat.SailAway(Player)` (0x2059270), `BoatSailPosition+<BoatSailRoutine>d__18.MoveNext` and `Game.SailAway(SailAwayGroup, int?)` read P1/P2 by name (TWO-PLAYER-ASSUMPTIONS Appendix B).
- On the new island, `CampaignSaveData.ApplyStartPosition(Player p1, Player p2, Boat, WreckPlaceholder, bool, bool, bool)` (0x1F150D0, 7 params) places the two monarchs. Pk objects are rebuilt on every `Kingdom.OnLevelLoaded` (§3.1).
- So: postfix `ApplyStartPosition` and place each Pk at P2's position plus a small offset. INFERRED that the scene reload drops the old clones.
- OPEN: whether `Player` objects survive the island load (`DontDestroyOnLoad`) or are rebuilt. M4 probe: log the instance ids from `FindGameObjectsWithTag("Player")` before and after a sail in a test profile.

### 4.3 Crown and game-over generalisation

Beyond §4.1 and §3.1:
- `Kingdom.CheckCrownsAfterCoop` / `CheckCrownsAtLaunch` keep P2-only behaviour. Per-peer leave does not call them (§3.6).
- Every enemy despawn routine that clears `droppedP1Crown`/`droppedP2Crown` by name also ends the game under §4.1, so it needs no change.
- `Player.LoseCrown` / `RecvCrowned` keep their P2-class behaviour for P3+.

### 4.4 Camera stays per machine

- CONFIRMED: an online client's own monarch uses camera 0 (C3). Host P3+ with `playerId = 1` map to camera 1, which stays inactive in online play (INFERRED, C5).
- Puppets never touch a camera.
- No `StartSplitCameras` path is reached online (INFERRED, research summary point 3).
- `Director.RecvCameraTargetOverride` (crown-loss cinematic) targets each client's own camera.

---

## 5. Difficulty scaling (M6)

What the dump shows (CONFIRMED):
- `EnemyManager.Awake` (0x1A56470) copies `difficultyMultiplier` (+0x14C), `difficultyMultiplierBosses` and `difficultyMultiplierBBBCrushers` from the current `DifficultyData`. That is `BiomeHolder.difficultyLevels[CampaignSaveData.current.difficultyLevel]`. `DifficultyData` also carries `retaliationMultiplier`, `portalDefenseMultiplier` and `eventMultiplier`.
- Spawning goes through `EnemyManager.GetEnemies(Wave, int targetDay, int multiplierDay, int daysOnCurrentIsland, bool logs)`. It builds a per-category multiplier from those fields, the `DifficultyData` values and `Director.GetWaveRampupMultiplier(multiplierDay)`. Then it calls **`EnemyManager.AddEnemies(EnemyType, AnimationCurve, int day, float multiplier, List<EnemyBlueprint>, ref string)`** (0x1A55F90, 6 params, 12 direct calls, no copies) once per enemy category. The categories are trolls, tough trolls, squids, bosses, gauntlet bosses, killer bosses, bosses with stealers, crushers, stealers, knights (twice) and lurkers.
- `AddEnemies` evaluates the curve at the day, combines the result with `multiplier` through a helper (INFERRED: a rounding multiply), and adds that many `EnemyBlueprint`s.
- Neither `GetEnemies` nor `AddEnemies` calls `IsP2Active` or reads any player count. So **vanilla co-op does not scale waves with players** (CONFIRMED by call list).
- The other levers: `Wave.SpawnDuration` (the spawn interval, a serialized field per wave), red moon (`EnemyManager.StartRedMoon`, chosen by wave type in `SpawnWave`), and `Director.AddWaveEvents`.

**Plan: a prefix on `AddEnemies`** that multiplies the `multiplier` argument (5th position, after `this`, so it is passed on the stack under the x64 ABI) by a factor for the enemy category.

- Hooking at this point leaves the `Awake`-copied fields and the save untouched. The fields are not saved (INFERRED), and `Awake` re-copies them.
- The factor applies only on the host (`HasWorldAuth`).
- It uses the current joined-player count, read when the wave is built. A join or leave takes effect from the next wave.

Proposed formula, with N = joined players including the host and `e = max(0, N − baseline)`:

| Category (`EnemyType` arg) | Factor | Default |
|---|---|---|
| Regular: trolls, tough trolls, squids, knights, lurkers | `min(1 + wave_per_extra_player · e, max_multiplier)` | 0.25 per extra player |
| Bosses, gauntlet, killer bosses, crushers | `min(1 + boss_per_extra_player · e, max_multiplier)` | 0.15 per extra player |
| Crown stealers and bosses-with-stealers | `1 + stealer_per_extra_player · e` | **0.0**. Any-crown loss already makes each extra crown a new way to lose, so stealers are not scaled by default. |

Not scaled in the first cut: `SpawnDuration`, red-moon frequency, portal defense, retaliation and event multipliers. They are listed as later knobs.

Config, in the host's `kmp.toml`:
```toml
[difficulty]
enabled = true
baseline_players = 2          # vanilla co-op is the reference
wave_per_extra_player = 0.25
boss_per_extra_player = 0.15
stealer_per_extra_player = 0.0
max_multiplier = 2.0
```
At N = 4 this gives regular waves ×1.5 and bosses ×1.3.

**Economy (INFERRED; no change by default):**
- Wallets are per `Player`, so they scale.
- Kingdom income (farms, fishing, banker, taxes) does not grow with players. More players share the same coin flow and buy in parallel.
- Default: no income change.
- Optional knobs:
  - `[economy] start_coins_extra_players`: coins put in Pk's wallet on creation through `Wallet.SetCurrency`. Default = the same as vanilla P2's join state, read from P2 at join time.
  - `[economy] income_multiplier = 1.0`: reserved, no hook planned until play testing asks for it.

---

## 6. Player cap

| Limit | Value | Tag |
|---|---|---|
| Fixed-id block 800-899 | 10 slots, so P3..P12: **12 players**. It can extend to 700-799 if the probe shows that range unused. | INFERRED free |
| Client id windows (§2.3) | W = 16767 / (cap−1), e.g. 2395 ids per client per island at cap 8. Fallback translation beyond that. | INFERRED usage, OPEN rate |
| Steam lobby | Up to 250 members (Steam limit, PRIOR-ART). Ours is set with `SetLobbyMemberLimit(cap)`. | INFERRED |
| Relay load | Each moving monarch (and steed) sends ≤ 10 Hz position CRPCs (CONFIRMED change gate: 0.075 units, 0.1 s). The host forwards each client's to N−2 others, so the host sends about 10·(N−1)·(N−2) relayed messages/s at full movement: 420/s at N = 8, 1100/s at N = 12. Each is small, a CRPC of a few dozen bytes (INFERRED). All game traffic stays reliable and ordered. | CONFIRMED rate, INFERRED size |
| Join freeze | Every world sync sets the host's `Time.timeScale = 0` while the island save is built and streamed (CONFIRMED). Joins are serialized (§1.4), so k joins mean k freezes, and **every island change re-syncs all N−1 clients in turn** (§1.4). The freeze length per client is OPEN until the M4 capture measures save size and stream time. | CONFIRMED freeze, OPEN length |
| Host simulation | More monarchs mean more trigger contacts and more units following players. INFERRED small next to the world. | INFERRED |

**Config:** `max_players = 8` (default set by the soak, docs/SOAK.md "Player cap ladder"; it was 4 until then). The hard ceiling enforced by code is the fixed-id slot count (12).

**Soak test (M8, through the rig):**
- **Setup:** 1 real host instance, 1 real client instance, plus fake clients (kmp-net processes speaking the game wire from the M3 capture: handshake, world sync, catch-up, ready, then a scripted monarch walking and paying).
- **Ramp:** players 4 → 6 → 8 → 12. At each step:
  - 10 minutes of play including one night wave;
  - one island sail, which re-syncs every client;
  - one join and one leave mid-day.
- **Record:** host frame time p50/p99, the length of each `timeScale = 0` window, our relay queue depth and send-failure count, per-peer RTT, managed heap and process memory, Player.log error lines, and the desync checks (puppet position error, wallet totals on host vs client).
- **Pass criteria for a cap value:**
  - host p99 frame time under 2× the 2-player baseline;
  - every freeze window shorter than the vanilla 2-player join freeze × 1.5;
  - zero send failures;
  - no new Player.log errors.

  The highest step that passes becomes the default `max_players`.

---

## 7. Isolation from vanilla (M7, with M4 parts)

- **Protocol version.**
  - CONFIRMED: `NetworkBigBoss.NetworkProtocolVersion` is the first static field (offset 0 of the class statics). Both `UNetRouter.SendClientHandshake` (puts it in `ClientInfoMessage`) and `RecvClientHandshake` (compares `clientNetworkProtocolVersion` with it and rejects with code 2) read it.
  - Plan: at init, on modded machines in N-mode, write `0x4B4D0000 | our_proto` there instead of 9. A vanilla client reaching a modded host, or the reverse, fails the game's own handshake.
- **Our Steam lobby.**
  - Postfix on `SteamPlatformManager.OnLobbyCreated(LobbyCreated_t)` (0x1FFAE00). Through the flat API it calls `SetLobbyMemberLimit(lobby, max_players)` and `SetLobbyData` with:
    - `kmp_mod = "kingdom-multiplayer"`;
    - `kmp_proto = <n>`;
    - `kmp_build = <first 16 hex of GameAssembly sha256>`;
    - `kmp_ver = <mod version>`.
  - The vanilla `CreateLobby(FriendsOnly, 2)` (0x1FF8AF0) stays as is, and the limit is raised after creation. CONFIRMED that no `SetLobbyMemberLimit` exists in the game, so nothing resets it.
- **Joining.**
  - Prefix on `SteamPlatformManager.OnLobbyEntered(LobbyEnter_t)` (0x1FFB2A0): on a modded client, read the lobby data. If `kmp_proto` or `kmp_build` is missing or different, `LeaveLobby`, log the reason and skip the original, so no connection is attempted.
  - A modded host sees vanilla members who never complete our handshake (PROTOCOL §3). It ignores them; Steam lobbies have no kick.
- **Refusing vanilla P2P.**
  - Replace `SteamPlatformManager.OnP2PSessionRequested(P2PSessionRequest_t)` (0x1FFC020) in N-mode: never `AcceptP2PSessionWithUser`, and log the requester. Our transport is `ISteamNetworkingMessages` (PROTOCOL §1), so the old API is never needed.
  - The old-API `STEAM_CONNECT` bootstrap is replaced by our session join (M3/M7 decision).
- **Belt and braces:** our own handshake rejects a mismatched `proto` or `game_build_hash` before any game byte flows (PROTOCOL §3).

---

## 8. Hook list (all resolved by name; contract entries to add)

Detour targets, each with its param count (excluding `this`) and the direct-call count vs `[CallerCount]`; the counts are CONFIRMED.

A usym check for out-of-line copies was done for these targets, and each has one copy: `CallMethodRemotely`, both flag getters, `GetPlayer`, `GetCrownsLeft`, `SendPoolDespawn`, `AddEnemies`, `P2StateChanged`, `AssignDroppedCrown`, `BoatSailPosition.CanPay` and `IsP2Active`. The other targets are unchecked. M4 repeats the usym check for each target before its hook lands (the M1 caveat).

| Target | Params | Calls / CallerCount | Use | Milestone |
|---|---|---|---|---|
| `NetworkBigBoss.get_IsClientPresent` | 0 | 131 / 131 | per-peer answer | M4 |
| `NetworkBigBoss.get_HasClientCaughtUp` | 0 | 267 / 267 | per-peer answer | M4 |
| `CRPCHeader.CallMethodRemotely` | 1 | 311 / 311 | capture double pass | M4 |
| `NetworkPostbox.SendPoolSpawn` | 1 | 2 / 2 | capture double pass | M4 |
| `NetworkPostbox.SendPoolDespawn` | 1 | 3 / 3 | capture double pass | M4 |
| `UNetRouter.Server_HandleOnConnect` | 0 | 0 / 0 (event) | admission under join scope | M4 |
| `UNetRouter.RejectClient` | 1 | 4 / 4 | per-peer reject | M4 |
| `UNetRouter.Disconnect` | 2 | 5 / 5 | per-peer drop | M4 |
| `UNetRouter.UpdateHeartBeat` | 0 | 1 / 1 | keep timer fed | M4 |
| `UNetRouter.RecvLeaveNow` | 1 | 0 / 0 (handler) | per-peer drop | M4 |
| `UNetRouter+<SendCatchup>d__98.MoveNext`, `+<SendWorldSyncRoutine>d__61.MoveNext`, `NetworkPostbox+<FinalCatchup>d__141 / <CatchupFinalGrabs>d__142 / <CatchupPoolSpawns>d__143 .MoveNext` | 0 | coroutines | join scope + swap; caught-up edge | M4 |
| `NetworkPostbox.FinalCatchup` | 0 | 0 / 0 | probe only (§1.3) | M4 |
| `NetworkBigBoss.SendWorldInfo`, `UNetRouter.NotifyLandChanged` | 0 / 0 | 1 / 1 each | island re-sync: broadcast and reset peers (§1.4) | M4 |
| `SteamNetworkConnection.Receive` (or M3's seam) | 2 | 2 / 2 | ctx k + swap around dispatch | M4 |
| `CRPCHeader.RegisterRPC` | 1 | 306 / 306 | function-name registry | M4 |
| `Kingdom.OnLevelLoaded` | 0 | event | create Pk | M5 |
| `Kingdom.SetupPlayerIDs` / `UpdatePlayerIDs` | 0 | 1 / 1 each | untag clones around the call | M5 |
| `Game.P2StateChanged` | 1 | 3 / 3 | slot ≥ 2 join/leave | M5 |
| `NetworkPostbox.RefreshStorage` | 0 | 8 / 8 (5 methods) | client id window reseed | M5 |
| `NetworkPostbox.SteedTypeToCode` + `Player.Ride` | 1 / 3 | 9 / 9, 4 / 4 | Pk default horse id | M5 |
| `Hermit.DelayedMount` (+ its MoveNext), `SerpentLevelTrojanHorse.OnPlayerInsideRoutine` (+ MoveNext) | 1 / 0 | 1 / 1 | context-carrying coroutines | M5 |
| `Kingdom.GetCrownsLeft` | 0 | 2 / 2 | any-crown loss | M6 |
| `Crown.AssignDroppedCrown`, `Kingdom.GetDroppedCrown` | 1 / 1 | 4 / 4 | per-slot dropped crown | M6 |
| `BoatSailPosition.CanPay` | 1 | virtual | all aboard | M6 |
| `CampaignSaveData.ApplyStartPosition` | 7 | 1 / 1 | place Pk on the new island | M6 |
| `DogSpawn.OnTriggerEnter2D`, `ChallengeData.GetChallengeDefaultSteed` | 1 / 2 | engine / 2 | host-only extras | M6 |
| `EnemyManager.AddEnemies` | 6 | 12 / 12 | difficulty | M6 |
| `SteamPlatformManager.OnLobbyCreated` / `OnLobbyEntered` / `OnP2PSessionRequested` | 1 each | callbacks | isolation | M7 (proto write in M4) |

Fields written directly:
- `Kingdom.playerTwo` (+0x88), `NetworkBigBoss.p2Model` (+0xA8) and `Kingdom._activePlayers` (+0xD0), all with a wbarrier;
- `UNetRouter.host_hasClientConnected` (+0x21), `UNetRouter.lastHeartBeatRecvTime` (+0x54);
- `Player.playerId` (+0x2A4), `Player.hasLocalAuthority` (+0x220);
- `NetworkPostbox.NextSemiStaticID` (+0x18) / `NextDynamicID` (+0x28);
- the `NetworkBigBoss.NetworkProtocolVersion` static.

Every offset is read through `il2cpp_field_get_offset` at runtime. The numbers above are only the expected values, which the layout self-check compares against.

---

## 9. M4 probes that settle the OPEN items

1. Do `FinalCatchup` and its children run during a vanilla join? (§1.3)
2. Are the ids 700-899 unused after an island load? (§2.2)
3. Client-range id allocation rate per island (§2.3), and which static-RPC payloads vary with the player (§2.4).
4. Is a clone of `playerTwo` with its `Persistent` destroyed absent from a saved island? (§3.1)
5. Do `Player` objects survive a sail, or are they rebuilt? (§4.2)
6. Which call applies a `PlayerModel` to a `Player`? (§3.4)
7. World-sync freeze length and save size per join (§6).
8. The reply list (§2.5), filled from a 2-player capture: host sends made during client-input dispatch whose client handler touches `playerTwo`.
9. Which object the world-sync save's player record comes from when the save is built under the swap. (§3.1b)
10. The usym copy check for each §8 target not yet checked.

---

## 10. M4 as built (crates/kmp-loader/src/nplayer.rs, proven live 2026-12-11)

The playerTwo swap held up live; no per-handler hooks were needed.

- One game connection. `SteamNetworkConnection` keeps targeting the first peer's synthetic id G. On the host, `ReadP2PPacket` reports every peer as G and stores the real peer in `LAST_READ_PEER`. The `Receive(byte[], int)` detour re-dispatches through `il2cpp_runtime_invoke`, with a bypass flag, inside a context frame (peer, slot, join). For slot >= 2 the frame swaps `Kingdom.playerTwo` to that slot's Pk (written with the GC write barrier) and restores it on leave. An invariant check in `tick_host` puts the real P2 back if a swap ever leaks (0 fires so far).
- Ids. `RecvCRPCDynamic` maps a slot's ids with the involution sigma. It swaps the P2 block {901, 924, 955-958, 967, 977, 979} with base(slot) = 800 + 10*(slot-2), up to slot 11. A client's message for an id in another player's block is dropped.
- Outbound. `SteamNetworkConnection.Send` records each message with a scope:
  - Only: sent under a slot frame, so it goes to that peer only.
  - Bcast: sent outside any frame.
  - All.

  `SendP2PPacket` splits each batch per recipient. It rewrites ids with sigma for that recipient and holds a puppet id until the client reports it READY. A recipient is a peer that is caught up, or the peer currently joining.
- Flags. The `IsClientPresent` / `HasClientCaughtUp` getters answer "any peer caught up" outside a join frame. Inside the join frame they answer for the joiner. `host_hasClientConnected` is cleared around the second and later `Server_HandleOnConnect` calls, then restored, so the game's full-game reject never fires. `Game.P2StateChanged` is skipped under a slot >= 2 swap.
- Joins are serialized: one joiner at a time, admitted only once someone is caught up and `joinAvailable` is true. The joiner gets the game's `[1,0,20]` connect reply. Then `Server_HandleOnConnect` runs under the join frame and swap. Catch-up is detected when the `SendCatchup` coroutine's MoveNext returns with raw `host_hasClientCaughtUp` set; this is checked only when no frame is open.
- Pk and puppets. Both are `Object.Instantiate(playerTwo.gameObject)`, followed by these steps:
  - The `Persistent` components are destroyed (`DestroyImmediate`), so the clone stays out of the world-sync stream and the island save. Without this, the world sync serialized Pk and `Player.GetAppearance` threw (probe §9.4: yes, it must be done).
  - `Player._steed` is pointed at the cloned child horse. The field is not serialized, so `Instantiate` leaves it null. A null `_steed` gave an NRE every frame in `Player.Update`, `OverrideActionState` and the coat-of-arms handler.
  - `hasLocalAuthority` is set false.
  - Every `PositionSync` in the clone gets `SetLocalSyncState(false, true)`.
  - `RegisterObject(clone, id, 1)` registers the clone, and its child horse is registered as id+1. The host's Pk uses player id 1. A client's puppet uses 2 + slot, never 0 or 1.
- Control channel (game channel byte 0xFE):
  - HELLO(slot): host to joiner.
  - PUPPET(slot, id, x): host to every caught-up peer.
  - READY(id): client to host.

  A client relays its own-block code-100 messages; the host re-sends them to every other caught-up peer, rewritten for each recipient.
- Probes answered:
  - §9.1: `FinalCatchup` had 0 calls in every 3-instance run.
  - §9.4: a clone with `Persistent` destroyed is absent from the world sync (`GetAppearance` NRE gone).
  - Ids 800-801 were free on a fresh island: `GetObjectFromID(800)` was the clone after registration and 901 was unchanged.
- Not built yet:
  - The p2Model swap. A skin select (code 62) from slot >= 2 runs against the real P2.
  - Client dynamic-id windows (§2.3).
  - Per-peer leave and teardown.
  - Reply scopes beyond the heartbeat ack (§2.5).
  - Per-slot save records: the joiner loads P2's record (§3.1b).
  - The joiner's ProgramDirector stays `JoiningGame`, as in M3.

---

## Appendix A. Every caller of the two flag getters

The call counts come from a direct-call scan of every method in `dump/cpp2il-isil-annotated`. The grouping is by a name rule and is INFERRED. Names are as in the dump, with `_NestedType__` shown as `+`.

### `HasClientCaughtUp`: 254 methods
- **G2 capture sites** (3): `CRPCHeader.CallMethodRemotely`, `NetworkPostbox.SendPoolDespawn`, `NetworkPostbox.SendPoolSpawn`
- **G5 join flow** (2): `IslandSaveData_NestedType_ObjectData..ctor`, `ProgramDirector+_Run_d__30.MoveNext`
- **G6 client-side waits** (8): `Archer+WaitForCatchupAndSyncGuardSlot_d__242.MoveNext`, `Menu+_ShowTwoPlayersRequiredPrompt_d__330.MoveNext`, `Menu+_c.<_ShowTwoPlayersRequiredPrompt>b__330_0`, `Menu+_c.<_ShowTwoPlayersRequiredPrompt>b__330_1`, `PlayerCargoCollector+_c.<WaitForCatchupThenApplyState>b__24_0`, `QuestCompletedEnablerMP+_c.<WaitForCatchupThenUpdateVisuals>b__10_0`, `QuestStepEnabler+_c.<WaitForCatchupThenUpdateVisuals>b__8_0`, `SphinxPuzzleController+_c.<WaitForCatchupThenRefresh>b__21_0`
- **G7 UI / platform / achievements** (4): `AchievementManager.ForceCheckAchievements`, `AchievementManager.HandleOnStatChanged`, `DebugTools.GetNetworkStatusText`, `Menu+_ShowMainPanel_d__262.MoveNext`
- **G1 send gating** (107): `AnimationSync.SetAndSendAnimationBool`, `AnimationSync.SetAndSendAnimationFloat`, `AnimationSync.SetAndSendAnimationInt`, `AnimationSync.SetAndSendAnimationTrigger`, `AnimationSync.SetAndSendAnimatorSpeed`, `Apesh.SendShellHitSound`, `Apesh.SendStateUpdate`, `ArtemisCage.SendState`, `AssembledBuildProject.SendAssemblePartCall`, `Banker.SendColours`, `BataBull.SendStateUpdate`, `Boar.SendCameraShake`, `BunnyStatue.SendDropBunnyCargo`, `BunnyStatue.SendSpawnGreedBunny`, `BunnyStatue.SendSpawnParticles`, `BunnyStatue.SendState`, `BunnyStatue.SendUpdateProgress`, `BunnyTholos.SendState`, `BunnyTholos.SendTriggerCompletionEffects`, `CavePortalQuestReward.SendSpawnItem`, `ColorPaletteRandomizer.SendRandomizedColor`, `ConstructionBuildingComponent.SendConstructionCompleteRPC`, `Crusher.SendCameraShake`, `CurrencyBagHandler.SendUpdateCurrencyBag`, `CurrencyJar.SendDestroySelf`, `Damageable.SendHP`, `Damageable.SendHitSound`, `Damageable.SendInvulnerableState`, `DesertBreathWind.SendBeginEnding`, `DirectionSync.SendDirection`, `Director.SendCurrentTime`, `EggMound.SendDropEgg`, `EggMound.SendState`, `EggRegistration.SendActivate`, `EggRegistration.SendDeactivate`, `Embarkee.SendDisembarkCall`, `Embarkee.SendEmbarkCall`, `EventCrownManager.SendSelectCrown`, `EventCrownManager.SendUnlockCrown`, `FakeCurrencySpawn.SendHideFakeCurrency`, `FleetBoat.SendCurrentState`, `FleetBoat.SendUpdateParentLayer`, `Game.SendGreedDefeatToClient`, `Game.SendLandChangeToClient`, `Game.SendLoseToClient`, `Game.SendMapSync`, `Game.SendSailAwayToClient`, `Game.SendTimeUpToClient`, `GiantGoldenAppleTree.SendSpawnEnemyWave`, `GiantGoldenAppleTree.SendState`, `GreedBunny.SendUpdateRecoveryStage`, `GreedGolem.SendDropArmor`, `GreedGolem.SendDropGoldNugget`, `GreedGolem.SendState`, `GreedGolem.SendUnmarkForMining`, `GreedQueen.SendActivateBindings`, `GreedQueen.SendBindQueen`, `HephaestusForge.SendStateUpdate`, `HermesDock.SendSpawnEnemyWave`, `Hermit.SendHermitColours`, `Hermit.SendHermitStolen`, `Hind.SendFade`, `Hind.SendPlayBrokenHeartParticles`, `Hind.SendUpdateHeartParticles`, `IdolCollector.SendStateUpdate`, `Ignitable.SendBurningState`, `Kingdom.SendArcherCount`, `Kingdom.SendFleetBoatCount`, `Kingdom.SendJavelinThrowerCount`, `Kingdom.SendKnightCount`, `LokiStaff.SendTransformTarget`, `NetworkPostbox.RegisterObject`, `PayableBorderBanner.SendCanRecruit`, `PayableBorderBanner.SendIsRecruitSafe`, `PayableFishingRod.SendPlayFailedAttemptAudio`, `PayableFishingRod.SendState`, `PayableShield.SendShieldState`, `PayableShop.NotifyDroppableCollected`, `PayableTree.SendIsSelectable`, `PersephoneCage.SendFreePersephoneVisualUpdates`, `PersephoneCage.SendSpawnPersephone`, `PersephoneCage.SendState`, `PersephoneCage.SendTryUpdateAttackBlender`, `PersephoneCage.SendUpdateGreedThreatSound`, `PersephoneCage.SendUpdateSnowTornado`, `Player.SendWalletCurrencyCount`, `PlayerCargoCollector.SendStateUpdate`, `Pool.AttemptSpawnSync`, `PositionSync.SendFullPos`, `PositionSync.Update`, `PushableStatue.SendPlayCutscene`, `RandomizeSprite.SendRandomize`, `SerpentLevelTrojanHorse.SendSetFSMStateCall`, `SetMaskBreathSpawner.SendSpawnBreath`, `Shipyard.SendCurrentState`, `Shipyard.SendDestroyWorkable`, `Shipyard.SendSpawnWorkable`, `ShopPlanner.NotifyShopPlaced`, `SimpleHint.SendHint`, `SpitSteedAbility.SendTryHideAttackRenderers`, `TreeFlowers.SendVisibilityPercentage`, `World.NotifyBoarBushSpawned`, `WorldEatingSerpent.SendPlayMusicTrack`, `WorldEatingSerpent.SendPlaySound`, `WorldEatingSerpent.SendSetWaterBubblesStateCall`, `WorldEatingSerpent.SendTogglePlayerColliderCall`, `WorldEatingSerpentWeakPoint.SendUpdatePositionCall`
- **G3 pool / registry** (2): `Pool.DespawnOrDestroy`, `Pool.SpawnGO`
- **G8 other local logic (gates behaviour that ends in a send or a client-specific branch)** (128): `AnubisWarriorEnemy+DespawnRoutine_d__96.MoveNext`, `AquaticPopulationController+SpawningRoutine_d__8.MoveNext`, `Archer.EnterGuardSlot`, `Archer.ExitGuardSlot`, `Archer.SetGuardSlotClient`, `ArrowAttack.FireArrowInternal`, `Ballista.OnJobFinish`, `Ballista.TrackTarget`, `Banker.EndHideState`, `Banker.StartHideState`, `BataAnubisBlendActivation+_c.<InitRoutine>b__18_0`, `BataBull.HandleOnReceiveDamage`, `Boar.HandleOnDeath`, `BoarSpawnGroup.OnDestroy`, `BoatSailPosition.BoatArrived`, `Bolt.Launch`, `BombablePortal.SpitOutHermits`, `Boss.ChangeLevel`, `Boss+Bash_d__100.MoveNext`, `Boss+Puke_d__104.MoveNext`, `Boss+ThrowStealer_d__102.MoveNext`, `Boss+Throw_d__101.MoveNext`, `Cabin.Pay`, `Castle.CloseDoor`, `Castle.OpenDoor`, `Castle.SetStash`, `Catapult.CreateProjectile`, `Catapult.OnJobFinish`, `Catapult.QueueOilBarrel`, `Catapult.ReleaseProjectileFromAnimation`, `Catapult.SetState`, `Character.UpgradeTransitionFX`, `Character.set_outfitColor`, `Character.set_outfitSecondaryColor`, `Character.set_skinColor`, `Chest+SpillCurrency_d__26.MoveNext`, `CliffPortalState.ChangeState`, `CliffPortalState.OnEnterCave`, `Crown.OnDisable`, `Crown.set_heldByFoe`, `Deer+FollowPlayer_d__49.MoveNext`, `Director.AddDay`, `Droppable.Drop`, `DroppableShield.Start`, `EnemyManager.ClearDarkness`, `EnemyManager.ClearRedMoon`, `EnemyManager.SpawnWave`, `EnemyManager.StartDarkness`, `EnemyManager+StartRedMoon_d__122.MoveNext`, `Farmer+Behaviour_d__105.MoveNext`, `Farmland.SetDecayedFrame`, `Farmland.SetFrame`, `Farmland.SetRendererState`, `FireTower.CreateProjectile`, `FireTower.OnJobFinish`, `FireTower.ReleaseProjectile`, `FixedTransform.Fix`, `ForageableBush.ClearBerries`, `ForageableBush.ResetBerries`, `Forest.UpdateRegion`, `GenderSelector.SetGender`, `Grass.set_Stage`, `GreedBuybackTrader.OnPayHandler`, `HermesDock.Init`, `Hermit.HandleOnPickedUp`, `Hermit.Ride`, `Hermit+Building_d__67.MoveNext`, `Hermit+DelayedMount_d__72.MoveNext`, `Hermit+GetOnBoat_d__64.MoveNext`, `Hermit+Halt_d__66.MoveNext`, `Kingdom.CalculateBorderOnSide`, `Kingdom.set_IronBuildingUnlocked`, `Kingdom.set_StoneBuildingUnlocked`, `Lurker+DespawnRoutine_d__134.MoveNext`, `Merchant+Leave_d__59.MoveNext`, `Merchant+ReadyToDrop_d__51.MoveNext`, `Ninja.ThrowStar`, `Ninja+_doFishingAction_d__94.MoveNext`, `Ninja+_doPostFishing_d__97.MoveNext`, `Ninja+_onFishingFinished_d__99.MoveNext`, `OilFireArcherTower.OnJobCancel`, `OilFireArcherTower.OnJobStart`, `OilFireArcherTower.ShootArrow`, `OilFireArcherTower.ThrowFlask`, `OilFireArcherTower.UpdateDirection`, `Payable.ForceReselectPlayers`, `Payable.TransactionStarted`, `PayableBorder.set_payableOverride`, `PayableBush.ResetPayStatus`, `PayableGemGuard.OnGemCountChanged`, `PayableGemGuard.set_isSafe`, `PayableGemGuard+DelayLidClose_d__28.MoveNext`, `PayableShield.MakeAvailable`, `PayableShield.set_status`, `PayableShop.AddItem`, `PayableWorkshop.Pay`, `PersephoneCage+FreePersephoneVisualUpdates_d__54.MoveNext`, `Player.ApplyRemoteKnockback`, `Player.LoseCrown`, `Player.OnReceiveDamageHandler`, `Player.PickUpPassenger`, `Player.Rear`, `PlayerCargoCollector.DelayedInit`, `Player+PickupCrown_d__268.MoveNext`, `PopulationController.Update`, `QuestCompletedEnablerMP.InitialUpdateVisuals`, `QuestManager.LockQuestKeyword`, `QuestManager.SetQuestCompleted`, `QuestManager.SetQuestStep`, `QuestManager.UnlockQuestKeyword`, `QuestStepEnabler.InitialUpdateVisuals`, `SerpentLevelTrojanHorse.ReceiveCallToActionCall`, `SetDuatActivation+_c.<InitRoutine>b__21_0`, `ShopPlanner.AttemptPlaceShop`, `ShopPlanner+_c.<DespawnShop>b__57_0`, `SphinxPuzzleController.InitialRefresh`, `SpilledOilPool.Ignite`, `Steed.OnBirthFinished`, `Steed.SetMode`, `Steed.Stable`, `Steed.Start`, `TeleporterExit.DoTeleport`, `TowerKnight.OnShieldStatusChanged`, `Troll+DespawnRoutine_d__128.MoveNext`, `Wallet.SetCurrency`, `Wallet.SuckCurrency`, `WorkableTree.CollapseTree`, `World.Update`

### `IsClientPresent`: 115 methods
- **G2 capture sites** (3): `CRPCHeader.CallMethodRemotely`, `NetworkPostbox.SendPoolDespawn`, `NetworkPostbox.SendPoolSpawn`
- **G5 join flow** (5): `Game.SetClientConnectingFinished`, `IslandSaveData_NestedType_ObjectData..ctor`, `ProgramDirector+_Run_d__30.MoveNext`, `UNetRouter.NotifyLandChanged`, `UNetRouter.SendWorldInfo`
- **G6 client-side waits** (5): `Menu+_ShowTwoPlayersRequiredPrompt_d__330.MoveNext`, `Menu+_c.<_ShowTwoPlayersRequiredPrompt>b__330_0`, `Menu+_c.<_ShowTwoPlayersRequiredPrompt>b__330_1`, `TwoPlayersRequiredPrompt+_ShowTwoPlayersRequiredPrompt_d__12.MoveNext`, `TwoPlayersRequiredPrompt+_c.<_ShowTwoPlayersRequiredPrompt>b__12_0`
- **G7 UI / platform / achievements** (13): `DebugTools.GetNetworkStatusText`, `Game.get_playingOrInMenuWithClient`, `LoginScreens.UpdateMenuButtonAvaliability`, `Menu.Update`, `Menu.UpdateMenuStatus`, `Menu+_ShowBlazonEditor_d__386.MoveNext`, `Menu+_ShowMainPanel_d__262.MoveNext`, `Menu+_ShowOptionsPanel_d__288.MoveNext`, `Menu+_ShowSaveFailurePrompt_d__355.MoveNext`, `PlayFabFriendsListScreen+ShowFriendsListScreen_d__32.MoveNext`, `PlayFabInvitePopup+ShowInvitePopup_d__11.MoveNext`, `RichPresence.SetRichPresence`, `SteamPlatformManager.OnGameOverlayActivated`
- **G4 is-P2-here gameplay** (7): `CampaignSaveData.ApplyStartPosition`, `ChallengeManager.PerformRankUp`, `CurrencyBagHandler.OnP2JoinLeaveHandler`, `DogSpawn.OnTriggerEnter2D`, `Kingdom.CheckCrownsAfterCoop`, `Managers.get_IsP2Active`, `Managers.get_IsP2Playing`
- **G1 send gating** (22): `Archer.SendOccupyGuardSlot`, `ConstructionBuildingComponent.SendIncrementBuildRPC`, `Damageable.SendHitFlash`, `Director.SendCurrentTime`, `Droppable.SendPolicyRPC`, `FishTrophies.SendActivateTrophy`, `Game.SendGreedDefeatToClient`, `Game.SendLandChangeToClient`, `Game.SendLoseToClient`, `Game.SendMapSync`, `Game.SendSailAwayToClient`, `Game.SendTimeUpToClient`, `Ghost.SendNewHint`, `Ghost.SendPlayer`, `GhostHintObjectText.SendMain`, `HermesDock.SendShadeSpawned`, `ItemBasedRulerAbility.SendSetItem`, `LokiStaff.SendTransformTarget`, `Lurker.SetSyncedBool`, `Merchant.SendCanPay`, `PositionSync.Update`, `ShopPlanner.SendPlaceShop`
- **G3 pool / registry** (4): `Pool.Despawn`, `Pool.DoUpdate`, `Pool.FastDespawn`, `PoolManager.OnNetChange`
- **G8 other local logic (gates behaviour that ends in a send or a client-specific branch)** (56): `AnubisWarriorEnemy.HandleOnDeath`, `AnubisWarriorEnemy+Behaviour_d__81.MoveNext`, `AquaticPopulationController+SpawningRoutine_d__8.MoveNext`, `Archer.ConvertToHunter`, `Archer.ConvertToSoldier`, `Arrow.HitObject`, `Banker.OnEnable`, `BeggarCamp.OnDestroy`, `CaveEnemySpawner.HandleOnDeath`, `CaveEnemySpawner.SpawnEnemy`, `Character.Promote`, `Character.set_outfitColor`, `Character.set_outfitSecondaryColor`, `Character.set_skinColor`, `CrownStealer.PickupLoot`, `CrownStealer.SetGoingDown`, `CrownStealer.SetPouncingAtPlayer`, `CrownStealer.SetTouchingGround`, `CrownStealer+Behaviour_d__87.MoveNext`, `Damageable.ReceiveDamage`, `FireTower.OnPayHandler`, `Forest.UpdateRegion`, `GenderSelector.SetGender`, `GreedQueen.OnAnimAttack`, `GreedQueen+AttackRoutine_d__58.MoveNext`, `HermesDock.Init`, `ItemOfPowerReward.RewardItemToPlayer`, `JavelinThrower.SetHasJavelin`, `LokiPuzzle.SetPuzzleState`, `Lurker.Jump`, `Lurker.OnPush`, `Lurker.PickupLoot`, `Lurker.Recover`, `MerchantSpawner.OnDestroy`, `Merchant+GoToCastle_d__50.MoveNext`, `Merchant+WaitForPayment_d__53.MoveNext`, `OilFlask.HitObject`, `PayableCrownStatue+DefeatGreedRoutine_d__15.MoveNext`, `Player.SetActionState`, `PlayfabManager.UpdateOnlineStatus`, `PopulationController.Update`, `ShopPlanner.AttemptPlaceShop`, `ShopPlanner+_c.<DespawnShop>b__57_0`, `StaticPostbox.CallStaticRPCRemotely`, `Troll.Jump`, `Troll.PickupLoot`, `Troll.Recover`, `Wallet.SetCurrency`, `Wallet.SuckCurrency`, `WarriorGhost.OnDisable`, `WarriorGhost.RemoveFromKnight`, `WarriorGhost.SetKnight`, `WarriorGhostLeader.Block`, `WarriorGhostLeader+SlashSingleTarget_d__83.MoveNext`, `WarriorGhostLeader+Slash_d__82.MoveNext`, `WorkableWharf.OnJobFinish`

## 11. What a joiner misses, and the gate that keeps it (12-12)

Two ways an object never reached a joiner, both closed in `nplayer.rs`:

1. **Spawned or removed between its snapshot and its catch-up (host side).**
   - The snapshot is the world sync (85) plus the pool catch-up (110). After it the game announces nothing to a client that has not caught up: `Pool.AttemptSpawnSync` and `CRPCHeader.CallMethodRemotely` ask `HasClientCaughtUp` first, and the spawns `NetworkPostbox` keeps for later wait for `FinalCatchup`, which never runs (section 1.3).
   - The first joiner lost every such spawn. A later joiner's were sent to the others only, and a spawn made inside the joiner's own join scope went to nobody.
   - Now, while that gap is open (`GAP_OPEN`), the spawn, the despawn and the object's own state messages are sent in a world scope (`WorldSend`). `NpNet::gap_take` keeps them in order for the joiner and the others get them at once. At the catch-up edge the joiner gets them first, each spawn behind a despawn of its id (the snapshot may hold it).
   - State messages about objects the snapshot already holds are not kept (`counters.join_gap_passed` counts them): the host is paused and repeats them every frame.
2. **Behind a message that threw (both sides).** `SteamNetworkConnection.Receive` runs a whole packet in one call, so one managed exception cost every message after it. `dispatch_all` reads the game's reader position after an exception and runs Receive again on the rest. Counters: `packets_resumed`, `messages_lost` (an unknown message code hides where the next message starts).

## 12. When the host takes players (12-13, `joinable.rs`)

- `NetworkBigBoss.joinAvailable` is written only by `EnterUnjoinableSegment` / `ExitUnjoinableSegment`. The loader logs each call with its caller (`status.coop.joinable.log`).
- `Game._Run` closes the game on its first step (level load and opening) and opens it where Playing starts. `ProgramDirector` reports RunningGame about 1.2 s before that step, so a host started in between was closed again until the player moved. The host now opens the game itself in that one case, once the level is loaded and while nobody is in the session.
- No joiner is let in while the level loads, whatever the flag says.
- A joiner that waits 20 s for a closed host is refused with `NotAccepting` and a word (`loading`, `cave`, `sailing`, `lost`, `leaving`); kmp-net turns the word into the sentence shown in the game's dialog.
