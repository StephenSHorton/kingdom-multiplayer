# HOOK-MUX: every detour the loader installs today, and which planned mods want the same targets

Input for ECOSYSTEM R3 (docs/design/ECOSYSTEM.md "Hook multiplexer in the core", the R3 row of the core build steps). It answers two questions:
- Part 1: what does `crates/kmp-loader/src` hook today (read from the source at master 0ef5da8)?
- Part 2: which planned mods (ECOSYSTEM, AUGMENTS, DIFFICULTY) want a second hook on one of those targets, or share a new target with another mod?

RVAs come from `dump/index/methods.tsv` (build 27314101), for reference only; the loader resolves by name. Nothing was built or run.

**Labels:** **CONFIRMED** = read in the loader source, or seen in the 27314101 dump. **INFERRED** = a plan reading or a runtime assumption.

---

## 1. Mechanism today (CONFIRMED, `crates/kmp-loader/src/detour/mod.rs`)

- `detour::install_into(target, hook, slot)` relocates the target's first instructions into a trampoline and publishes the trampoline address into `slot` (an `AtomicUsize`) **before** it writes the 5-byte `jmp`. Each hook calls through its own slot (`tramp!` macro).
- `detour::install(target, hook)` is the older form that returns the trampoline. Only the test-profile stubs use it.
- **A second hook on the same target is refused.** `relocate` returns `HookError::AlreadyPatched` when the target already starts with a `jmp rel32`; `install` / `install_into` check the same. There is a unit test for exactly this. So today, two modules hooking one method is a load-time error for the second one, not a silent chain. R3 turns this refusal into a chain owned by the core.
- `detour::remove(&hook)` exists and is used only by the `latehook` proof command.

## 2. Install order and gating (CONFIRMED, `lib.rs`, `coop.rs`)

1. **At GameAssembly.dll map (loader lock):** `il2cpp_init` and `il2cpp_init_utf16` exports (always, when armed in `KingdomTwoCrowns.exe`).
2. **After `il2cpp_init` returns, on the main thread:**
   1. Isolation stubs: `testmode::install`, only for a test profile or second copy. A failure there fails closed.
   2. The co-op seam: `coop::install`, only when the contract fully resolved (`mp`) **and** (`test` or `cfg.coop_hooks`, default true). Inside it, in order:
      - the coop core Steam hooks (all or nothing: one miss fails the seam);
      - the `SteamAPI.Shutdown` hook (optional);
      - `nplayer::install`, which itself runs `install_m5` and `riders::install`;
      - `rules::install` (each rule independently "off" on a miss);
      - `steam_session::install`.
   3. Tick hooks: `install_tick_hooks`, when the layout is OK and either (`tick_hooks` and `mp`) or the pump is wanted. Up to 4 config-named `Class.Method` (`tick_methods`, default `SteamManager.Update`, `Game.Update`, `Menu.Update`). When the pump is wanted, `SteamManager.Update` and `Game.Update` are forced to the front.
3. **On demand:** `latehook` ctl command (installs on a running method, then removes).

## 3. Target list (CONFIRMED)

Image key: **ACS** = Assembly-CSharp.dll, **SW** = com.rlabrecque.steamworks.net.dll (`Steamworks` ns), **PF** = PlayFab.dll, **UCM** = UnityEngine.CoreModule.dll, **GA** = GameAssembly.dll export.

| # | Target | Img | RVA (27314101) | Module (file) | Hook kind | Gate |
|---|---|---|---|---|---|---|
| 1 | `il2cpp_init` | GA | export | lib.rs | wrap | always |
| 2 | `il2cpp_init_utf16` | GA | export | lib.rs | wrap | always |
| 3 | `Application.get_persistentDataPath` | UCM | (UCM) | testmode.rs | replace | test profile |
| 4-10 | `SteamUserStats.SetAchievement`, `StoreStats`, `ResetAllStats` (required); `ClearAchievement`, `IndicateAchievementProgress`, `UpdateAvgRateStat`, `SetStat` (all overloads, optional) | SW | n/a | testmode.rs (`detour::install`) | stub | test profile |
| 11-18 | `PlayFabUnityHttp` and `PlayFabWebRequest`: `MakeApiCall`, `SimpleGetCall`, `SimplePostCall`, `SimplePutCall` | PF | n/a | testmode.rs | replace (fail offline) | test profile |
| 19 | `Unity.Services.Analytics.Internal.Dispatcher.Flush` | Analytics | n/a | testmode.rs | stub | test profile, optional |
| 20-25 | `SteamNetworking.SendP2PPacket`, `IsP2PPacketAvailable`, `ReadP2PPacket`, `GetP2PSessionState`, `AcceptP2PSessionWithUser`, `CloseP2PSessionWithUser` | SW | n/a | coop.rs | transport swap | seam |
| 26-29 | `SteamMatchmaking.GetLobbyOwner`, `GetNumLobbyMembers`, `GetLobbyMemberByIndex`, `LeaveLobby` | SW | n/a | coop.rs | wrap | seam |
| 30 | `SteamNetworkConnection.Send` /3 | ACS | 0x1D3DCF0 | coop.rs | wrap | seam |
| 31 | `SteamAPI.Shutdown` | SW | n/a | coop.rs | pre | seam, optional |
| 32 | `SteamNetworkConnection.Receive` /2 | ACS | 0x1D3DA30 | nplayer.rs | wrap (dispatch context) | seam |
| 33 | `UNetRouter+<SendCatchup>d__.MoveNext` | ACS | nested | nplayer.rs | wrap | seam |
| 34 | `UNetRouter+<SendWorldSyncRoutine>d__.MoveNext` | ACS | nested | nplayer.rs | wrap | seam |
| 35 | `NetworkPostbox.RecvCRPCDynamic` /2 | ACS | 0x1D12C00 | nplayer.rs | wrap | seam |
| 36 | `NetworkPostbox.FinalCatchup` /0 | ACS | 0x1D0FE70 | nplayer.rs | probe (counter) | seam |
| 37 | `NetworkBigBoss.get_IsClientPresent` /0 | ACS | 0x1D0DEB0 | nplayer.rs | replace-when | seam |
| 38 | `NetworkBigBoss.get_HasClientCaughtUp` /0 | ACS | 0x1D0DC70 | nplayer.rs | replace-when | seam |
| 39 | `Game.P2StateChanged` /1 | ACS | 0x1AE4980 | nplayer.rs | skip-when | seam |
| 40 | `UNetRouter.RecvP2SelectSkin` /1 | ACS | 0x1D4F3C0 | nplayer.rs (`install_m5`) | wrap | seam |
| 41 | `NetworkPostbox.RefreshStorage` /0 | ACS | 0x1D12D20 | nplayer.rs | wrap | seam |
| 42 | `Pool.RegisterPoolInstance` /2 | ACS | 0x1E5DE10 | nplayer.rs | wrap | seam |
| 43 | `NetworkPostbox.IsHostNetId` /1 | ACS | 0x1D12410 | nplayer.rs | replace-when | seam |
| 44 | `Pool.FastSpawn` /5 | ACS | 0x1E5A0A0 | nplayer.rs | wrap | seam |
| 45 | `NetworkBigBoss.HandleRecvPoolDespawn` /1 | ACS | 0x1D0B420 | nplayer.rs | wrap | seam |
| 46 | `Wallet.TryToGrabCurrency` /1 | ACS | 0x211DC60 | nplayer.rs | wrap | seam |
| 47 | `UNetRouter.RecvLeaveNow` /1 | ACS | 0x1D4F150 | nplayer.rs | wrap | seam |
| 48 | `UNetRouter.Disconnect` /2 | ACS | 0x1D4AE80 | nplayer.rs | wrap | seam |
| 49 | `Player.UpdatePayState` /3 | ACS | 0x1DDEFC0 | nplayer.rs | wrap | seam |
| 50 | `Player.Ride` /3 | ACS | 0x1DD5CB0 | nplayer.rs | wrap | seam |
| 51 | `NetworkPostbox.SteedTypeToCode` /1 | ACS | 0x1D16300 | nplayer.rs | remap | seam |
| 52 | `CampaignSaveData.ApplyStartPosition` /7 | ACS | 0x1F158E0 | nplayer.rs | post | seam |
| 53 | `Steed.CanPay` /1 | ACS | 0x201E8C0 | nplayer.rs | wrap | seam |
| 54-59 | `LoaderPlayer.Gallop`, `SetAppearance` /3, `FadeIn`, `FadeOut`, `Hide`, `Clean` | ACS | 0x1C63FC0, 0x1C65730, 0x1C63BE0, 0x1C63D60, 0x1C64000, 0x1C63B00 | riders.rs | post | seam |
| 60 | `Kingdom.GetCrownsLeft` /0 | ACS | 0x1BC3E70 | rules.rs | replace-when | seam |
| 61 | `BoatSailPosition.CanPay` /1 | ACS | 0x2279110 | rules.rs | replace-when | seam |
| 62 | `EnemyManager.AddEnemies` /6 | ACS | 0x1A55F90 | rules.rs | pre (multiplier) | seam |
| 63 | `EnemyManager.GetEnemies` /5 | ACS | 0x1A59550 | rules.rs | wrap | seam |
| 64 | `DogSpawn.OnTriggerEnter2D` /1 | ACS | 0x1A3F5B0 | rules.rs | skip-when | seam |
| 65 | `Game.Lose` /1 | ACS | 0x1AE3D90 | rules.rs | wrap | seam |
| 66-69 | `SteamMatchmaking.CreateLobby` /2, `JoinLobby` /1, `InviteUserToLobby` /2; `SteamFriends.ActivateGameOverlayInviteDialog` /1 | SW | n/a | steam_session.rs | wrap | seam |
| 70-74 | `SteamPlatformManager.OnLobbyCreated`, `OnLobbyEntered`, `OnLobbyDataUpdated`, `OnP2PSessionRequested`, `OnP2PSessionFailed` (all /1) | ACS | 0x1FFB610, 0x1FFBAB0, 0x1FFB9C0, 0x1FFC830, 0x1FFC700 | steam_session.rs | wrap | seam |
| 75 | `Menu.SetRemoteUserPanel` /2 | ACS | 0x1CA89B0 | steam_session.rs | wrap | seam |
| 76-79 | tick slots 0-3: default `SteamManager.Update` (0x1FF85C0), `Game.Update` (0x1AEA7E0), `Menu.Update` (0x1CB1340), plus one free slot | ACS | as listed | lib.rs | pre (pump / counters) | tick or pump |
| 80 | any `Class.Method/0` (default `Mover.Update`) | ACS | n/a | coop.rs `latehook` | counter, then removed | ctl command |

The "Hook kind" column is my summary of what each handler does around the trampoline (INFERRED from the handler bodies, not a field in the code).

### 3.1 Native-body checks for these targets (CONFIRMED, dump)

- **No two hooked Assembly-CSharp methods share one native body.** Every RVA in the table above is held by exactly one `methodDefinitions` row, so ICF folding does not make two names one target.
- **No real out-of-line copies.** A usym scan by method name turned up extra ranges for six targets: `EnemyManager.GetEnemies`, `Player.UpdatePayState`, `SteamManager.Update`, `SteamPlatformManager.OnLobbyDataUpdated`, `OnP2PSessionFailed` and `LoaderPlayer.Clean`. All of them are false positives:
  - Most are 31-57-byte helpers that copy a struct or a reference and return. usym files them under the enclosing method's index; they are not copies of the hooked body.
  - The others are rows whose usym name is an ambiguous "A | B" list.
  - The one real second method is the overload `GetEnemies(Wave, bool)` (0x1A5AA50). It calls the hooked five-argument body, so the existing hook sees portal and event waves too (research/DIRECTOR-D1.md §1.2).
- The Steamworks.NET wrapper methods were not checked for folding. STATUS.md already records that the flat `steam_api64` exports are ICF-folded. That is why the loader hooks the managed wrappers instead.

---

## 4. Planned second hooks on the same target

Sources:
- ECOSYSTEM.md (mods 2, 3, 6; `director`; `coinfall`);
- AUGMENTS.md (cards, "Engine services", build steps C0-C12);
- DIFFICULTY.md §2, §5, §7;
- research/AUG-HOOKS.md.

"Owner today" = the module in §3.

| Target | Owner today | Planned additional users (doc) | What they need from the chain |
|---|---|---|---|
| `EnemyManager.AddEnemies` | rules.rs (`Nf_c` multiplier pre) | `director`: the whole capped product `rampup × min(dial × Nf × tier, cap_total)`, plus the boss remainder (DIFFICULTY §2, §7, D5) | **Exclusive arbitration.** DIFFICULTY §7 says one applier: rules applies `Nf_c` only when the director is off. The chain needs a "replace the multiplier" pre that the director owns when loaded, with rules' pre skipped, not two pres multiplying. Coinfall registers nothing here (AUGMENTS "One hook owner"). |
| `EnemyManager.GetEnemies` | rules.rs (wrap) | `director`: post with count-neutral conversions (Route A, DIFFICULTY §2 step "GetEnemies postfix"); logging | Ordered posts: rules first (vanilla counts), then the director's conversion on the finished list. |
| `NetworkPostbox.SteedTypeToCode` | nplayer.rs (slot ≥ 2 default-horse remap) | content mod 3c: modded `SteedType` ids (ECOSYSTEM mod 3, "one mechanism in the multiplexer chain, not two hooks fighting") | One remap chain. The content remap runs first (mod id → base code), then nplayer's per-slot remap on the result, or the reverse; the order must be fixed and tested. |
| `Player.UpdatePayState` | nplayer.rs (puppet input) | coinfall input (AUGMENTS card #33 "Coin Comet"; draft input in AUGMENTS "Input comes through hooks on `Player.UpdateActionState` and `UpdatePayState`") | Pre with "consume input" (skip the trampoline for that frame), ordered after nplayer's routing so it sees the right monarch. |
| `Player.Ride` | nplayer.rs | coinfall steed cards (#28 "Long Stride": reapply stamina on `Player.Ride`); content steeds (3c placement and stats) | Posts only; order-free. |
| `Steed.CanPay` | nplayer.rs | content steeds (custom pay rules for modded steeds, INFERRED from mod 3c) | replace-when; needs a priority rule (nplayer's slot guard must still win). |
| `Wallet.TryToGrabCurrency` | nplayer.rs | income cards (AUG-HOOKS §2 lists it as an income hook point) | Pre / post, order-free. |
| `Pool.FastSpawn`, `Pool.RegisterPoolInstance` | nplayer.rs | ECOSYSTEM mod 6 (modded synced pools for new enemy kinds), mod 5 pooled pipeline | Posts; mod pools must register through the same path nplayer remaps ids in. |
| `Game.Lose` | rules.rs (any-crown loss) | coinfall (end-of-run summary, sidecar flush; INFERRED) | Post only. Must run even when rules changes the outcome. |
| `Kingdom.GetCrownsLeft`, `BoatSailPosition.CanPay` | rules.rs | none planned | — |
| `Game.Update` / `SteamManager.Update` tick slots | lib.rs pump | counter overlay refresh (2a "once per second"), director per-frame bookkeeping, content `LateUpdate` remap (3c, a *different* target: some `LateUpdate`) | The tick slot is already a fan-out point (the pump drains a queue). New per-frame users should register on the core scheduler, not take one of the 4 slots. |

### 4.1 New targets that two planned mods share (no hook today)

| Target | Mods | Notes |
|---|---|---|
| `EnemyBlueprint.Instantiate` (0x1A555F0) | `director` (per-instance stats for elites, DIFFICULTY §5.4), mod 6 / content kinds (recolour, stats) | Posts on one spawn funnel (DIFF-LEVERS §1.4). Order matters if both write HP. |
| `EnemyManager.SpawnWave` (0x1A5F510) | ECOSYSTEM mod 6 spawner ("runs after SpawnWave"), director Route B | Post. |
| `CampaignSaveData.GetDeityStatus` (0x1F18A60) | coinfall blessings (one deity override service with a registry; AUGMENTS "Engine services") | One body, 24 direct callers, no copies (AUG-HOOKS §15.3). One post in the core, with a registry, not per-mod hooks. |
| `Portal.Crumble` (0x1E658B0) **and** `WorldEatingSerpentPortal.Crumble` (0x21804A0) | coinfall (#43, #46, #47, Bounty), director (portal trade, DIFFICULTY §4.5) | The serpent override does not call the base (AUG-HOOKS §15.1). Either hook both, or expose one core "portal crumbled" event fed from `Kingdom.RemovePortal`. |
| `Kingdom.OnLevelLoaded` (0x1BCC540) / `Kingdom.OnDayStart` event | coinfall draft timing (landing, dawn), director (dawn planning), counter (reset) | `OnDayStart` is a C# event: subscribing a delegate needs no detour. A core "dawn" and "level loaded" event bus avoids three hooks. |
| `Player.UpdateActionState` (0x1DDCA00) | coinfall input, any future input mod | Same consume-input contract as `UpdatePayState`. |
| `Director.OnSeasonChange` | coinfall (#13 "Harvest Feast", winter draft), director (season pacing) | Event, so subscribe; no detour. |
| `Game.SetCurrentLand` / `Game.SailAway` | coinfall (island bookkeeping, sidecar), director (reset per island), content (per-island spawns) | Posts. `SetCurrentLand` fires on every level load, not only landings (AUG-HOOKS §15.4). |

### 4.2 What this means for R3's design (INFERRED)

- **One chain per target, owned by the core.** Pre hooks run in priority order and may skip the original. At most one `replace`. Post hooks run in order.
- **`AddEnemies` needs an explicit owner rule,** not just ordering. Whichever of rules / director is the "applier" this session sets the multiplier once. The other's pre is disabled, not stacked.
- **`SteedTypeToCode` is a pipeline,** each stage taking the previous stage's output. That is a different shape from pre / post, so it may want a typed "transform" stage.
- **Events beat detours** where the game already raises a C# event (`OnDayStart`, `OnSeasonChange`, `OnBecameSafe`, …). The core can subscribe once and fan out on its own bus.
- **The R3 test fixture should replay two real collisions:**
  - the director vs rules on `AddEnemies` (exclusive owner);
  - content vs nplayer on `SteedTypeToCode` (pipeline order).
  
  Then one rig re-run of the M5 recipe, as the R3 row says.
