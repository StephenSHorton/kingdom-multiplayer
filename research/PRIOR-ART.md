# Prior art: Kingdom Two Crowns modding, co-op internals, IL2CPP tooling

Researched 2026-12-10 against our target: Steam build 27257709, Unity 6000.3.8f1, IL2CPP metadata v39. The game files are dated Dec 9, the same day Steam news posted **Pharaoh Lands patch 2.5.2**, so the build is probably 2.5.2. That is a date match only; no source states it.

This file is for reading only. We learn the game's internals from other people's work, and we do not depend on their code. Clones are in `ref/<owner>_<repo>/`, which is gitignored. They are shallow sparse clones holding only source and docs, with no binaries, and none were built or run.

The mechanical identifier dump is in `ref/_identifier-index.txt`. It holds every Harmony target and type-only patch in the C# refs, every K2CML Rust binding as `Class.member`, and the method and field name strings from the C++ refs (without their owning class).

It does **not** cover direct member accesses in the C# mods (for example `router.isHost`, `boss.joinAvailable`, `hasLocalAuthority`), where most network names came from, or the names in ZeoNG129's docs. Those are curated by hand in sections 2.2 to 2.4.

`ref/Furryruby_kingdom-rogue/dumps/{core,find,more}.txt` is a UTF-16 member dump of game classes that the modder committed (build unknown). It is handy for cross-checking.

**Evidence levels used below:**
- **[src]**: I read it in cloned source.
- **[news]**: from the official Steam news feed (`ISteamNews/GetNewsForApp`, app 701160).
- **[web]**: from a search summary only.
- **[inference]**: my reading of the evidence, for the analysts to confirm in `dump/`.

## 0. Facts that matter most

1. **Nobody has shipped >2 players.** These searches found no mod, attempt or discussion that adds a third player to any Kingdom game (GitHub, Nexus via search, ModDB, Steam forums).
   - `Vader0016/KingdomTwoCrowns-Co-op-Plus` ("expanding Co-op functionality") is an **empty repo**.
   - The closest prior art is `HNXowo/KingdomFrp`, which does 2-player direct-IP/LAN co-op through the game's own hidden transport.
   - Kingdom III: Rising Realms (2027) is also 2-player [web].
2. **The game's netcode is home-made and host-authoritative.** The names below are all [src], but the model itself is [inference].
   - Root: `NetworkBigBoss`, with `HasWorldAuth` (false only on an online client), `IsOnline`, `IsClientPresent`, `HasClientCaughtUp`, `joinAvailable`, `Server_OnStart`, `Server_OnClientCaughtUp`, `Server_OnClientDisconnected` and `Client_OnCaughtUp`.
   - Transport router: `UNetRouter`.
   - Custom RPC layer:
     - `CRPCHeader` is carried as `parentHeaderRef` on most gameplay objects. `BeginRegisteringRPCs(CRPCHeader)` exists.
     - The object registry is `NetworkPostbox.RegisterObject(GameObject, CRPCType)`, with `CRPCType.SemiStatic = 2` for objects placed at run time.
     - Gameplay RPCs come in `SendX`/`RecvX` pairs, for example `CitizenHousePayable.SendSpawnVisualPeasant` with `RecvSpawnPeasant`, and `Player.SendWalletCurrencyCount`.
   - Remote input goes through `Player.SendInputViaTunnel` and `Player.RecvInput`. Local input enters at `Player.IControllable_ReceiveInput(Rewired.Player)`.
   - Joining is a snapshot plus "caught up" handshake (`Client_OnCaughtUp`, `host_OnClientCaughtUp`).
   - Taken together this reads as **host simulates the world and clients send input, receive RPC/state, and catch up on join**. It does not read as lockstep [inference].
   - The devs' own notes agree with a message-based model [news]: "Our networking now uses less additional data to identify messages… optimization heuristics on our most common message types… Steam specific optimizations to better utilize the Steam P2P networking API" (Dev Update - Multiplayer Fixes, 2025-02-07).
3. **The two-player limit is baked in as P1/P2 throughout the code** (section 2.3). The network side looks single-client too:
   - `UNetRouter.host_hasClientConnected` is a single bool.
   - boyl's code comment says the game explicitly binds the online client to `kingdom.playerTwo`. That is a modder's comment in `GameActions.cs`, not game code we have seen.
   - abevol's `GetPlayer(HasWorldAuth ? 0 : 1)` idiom fits it.
4. **A Rust native loader already exists for this exact game: K2CML** (`Yume-13/K2CML`, MIT). It shows the Rust approach works:
   - a `version.dll` proxy
   - a detour on `il2cpp_init`
   - classes, methods and fields resolved by name through the IL2CPP runtime API and checked against metadata
   - `retour` inline hooks
   - typed safe wrappers

   It is pinned to 2.4.3 (rev 23537). 2.4.3 was a small UI patch on top of 2.4.2, and 2.4.2 ran Unity 6000.0.66f2, so 2.4.3 was most likely also on Unity 6000.0 [inference]. Pharaoh Lands (2.4.6+) moved to 6000.3.8f1. Whether K2CML runs on our build is **unverified**.
5. **BepInEx on this game is fragile, and has been since before Pharaoh Lands.**
   - On Pharaoh Lands (Unity 6000.3.8f1, metadata v39), BepInEx 6.0.0-be.793's Cpp2IL interop generation can throw a `NullReferenceException` in `Il2CppPropertyDefinition.get_RawPropertyType()` (SergentPapaye).
   - abevol (2.4.x: be.753 + patched Cpp2IL + patched Il2CppInterop) and boyl (2.4.2: be.788 + patched `LibCpp2IL`/`Cpp2IL.Core`) already shipped patched runtimes.
   - BetterInteractions reports plain be.793 working on build 27119675 (6000.3.8f1), so it may depend on the machine or build.
   - The native route (K2CML style, or KingdomEnhanced's C++ `version.dll`) avoids that whole chain.
6. **Our build has no `BuildInfo.txt` in the game root.** KingdomFrp gates on `Revision: 23537` from it, and K2CML reads it to log the build. On our install KingdomFrp would refuse to load, and K2CML would not know the build.

## 1. Existing mods and tooling

| Repo (cloned to `ref/`) | Kind | Tested build | What we learn |
|---|---|---|---|
| [Yume-13/K2CML](https://github.com/Yume-13/K2CML) | **Rust** native loader + SDK + 7 mods | 2.4.3 r23537 | The whole architecture we would build (see 3.3). Typed bindings for `NetworkBigBoss`, `NetworkPostbox`, `CRPCHeader`, `Player`, `Kingdom`, `Wallet`, `Payable`, `Director`, `Managers` and Rewired. `docs/how-it-works.md` is a must-read. |
| [HNXowo/KingdomFrp](https://github.com/HNXowo/KingdomFrp) | BepInEx IL2CPP, **direct-IP/LAN 2p co-op** + frp UDP relay | 2.4.3 r23537; README: "not tested on two machines" | How the hidden direct-connect path works (2.2). |
| [abevol/KingdomMod](https://github.com/abevol/KingdomMod) (archived) → [abevol/RoyalRegalia](https://github.com/abevol/RoyalRegalia) | BepInEx 6 IL2CPP + Mono: OverlayMap, StaminaBar, DevTools, BetterPayableUpgrade | be.753 + patched Cpp2IL and Il2CppInterop (2.4.x). On Pharaoh Lands with be.793 + the SergentPapaye Cpp2IL fix: StaminaBar works, OverlayMap only with a separate patch (reported 2026-12-02). | The best-known mod set. Harmony targets: `CurrencyBag.Init`, `Game.Init`, `Game.P2StateChanged`, `IslandSaveData.Save`, `LevelLayout.Generate`, `NetworkBigBoss.Client_OnCaughtUp`, `Player.SetupAsPlayer`, `ProgramDirector.Run`, plus Unity `Debug`/`TextGenerator`. Co-op aware: `PlayerId.P1/P2`, `Managers.COOP_ENABLED`, `ProgramDirector.IsClient`, `NetworkBigBoss.Server_OnClientCaughtUp/Server_OnClientDisconnected`, `Game.P2StateChanged`. RoyalRegalia's source is not public (the repo holds only a readme and keys). |
| [abevol/KTC-ModDevLibs](https://github.com/abevol/KTC-ModDevLibs) | compile-time reference assemblies (game-derived) | n/a | Not cloned. It holds game-derived assemblies and we generate our own. |
| [Zaykus/KingdomEnhanced](https://github.com/Zaykus/KingdomEnhanced) (continuation of abevol/KTC-mod) | **native C++** `version.dll`, MinHook, ImGui, IL2CPP C API | **claims v2.4.6 – v2.5.1 incl. Pharaoh Lands** | The only native source that claims our engine version (6000.3.8f1). Resolves everything through `il2cpp_class_from_name`, `il2cpp_class_get_methods`, `il2cpp_runtime_invoke` and similar. Its comments give `Game.State` flag values (2.3). |
| [ZeoNG129/KingdomTwoCrowns-Trainer](https://github.com/ZeoNG129/KingdomTwoCrowns-Trainer) | C++ injected DLL + MinHook; `docs/analysis_*.md` (economy, units/mounts, buildings/crown) | 2.4.2, Unity 6000.0.66f2 | Field-layout docs with `CRPCHeader parentHeaderRef` on many classes and `Kingdom.droppedP1Crown/droppedP2Crown`. **All RVAs and offsets there are for 2.4.2 and are stale**; use the names only. |
| [gunboy086/KingdomTwoCrowns-StandaloneMod](https://github.com/gunboy086/KingdomTwoCrowns-StandaloneMod) | C++ `version.dll`, MinHook, `il2cpp_init` hook | unstated | A second native proxy example. |
| [Furryruby/kingdom-rogue](https://github.com/Furryruby/kingdom-rogue) | BepInEx IL2CPP roguelike | 2.4.x | Rewired pad ownership across `ReInput.players.AllPlayers` (local co-op moves a pad from Player0 to Player1), and `DifficultyManager.CoopNow`. |
| [boyl/kingdom-advisor](https://github.com/boyl/kingdom-advisor) | BepInEx HUD; ships patched be.788 (`LibCpp2IL.dll` + `Cpp2IL.Core.dll`) | 2.4.2 / 6000.0.66f2 | Online-client handling (`Game.State.NetworkClientPlaying` uses a client-scene read path), `hasLocalAuthority`, and the `IControllable_ReceiveInput(Rewired.Player)` signature. |
| [RUnknown/BetterInteractions](https://github.com/RUnknown/BetterInteractions), [RUnknown/ModShared](https://github.com/RUnknown/ModShared) | BepInEx 6 plugin | **Steam build 27119675 / Unity 6000.3.8f1 / be.793** | Evidence that BepInEx be.793 can run on Pharaoh Lands. Uses `Payable._coinIndicatorsP1/_coinIndicatorsP2`. |
| [SergentPapaye/KTC-PharaohLands-BepInEx-Fix](https://github.com/SergentPapaye/KTC-PharaohLands-BepInEx-Fix) | Cpp2IL patch | Pharaoh Lands, 6000.3.8f1, be.793 (dbc82f0), Cpp2IL 558ddd9 | The precise BepInEx breakage on our engine (fact 5). |
| [FredApps/KingdomMod](https://github.com/FredApps/KingdomMod) | **MelonLoader** platform + C# SDK + in-game console | unstated | Evidence that MelonLoader is used on this game. `GameState.IsCoopActive => Managers.IsP2Active`. |
| [collop1/KTC-Archipelago](https://github.com/collop1/KTC-Archipelago), [banalanaja/ktcarchipelago](https://github.com/banalanaja/ktcarchipelago) | BepInEx Archipelago clients | 2.4.x | Input gating on `Player.SendInputViaTunnel`, `Player.RecvInput`, `Game.TriggerCoopPrompt` and `Game.TriggerCoopEndPrompt`. |
| [ClosedFlux/KingdomTwoCrowns-FreeTravel](https://github.com/ClosedFlux/KingdomTwoCrowns-FreeTravel), [JamGoLtroN/Portal-Placement-Preview](https://github.com/JamGoLtroN/Portal-Placement-Preview), [baisiqi6/ohmymods](https://github.com/baisiqi6/ohmymods), [abevol/KTC-mod](https://github.com/abevol/KTC-mod) | BepInEx IL2CPP | 2.4.x | Mostly economy and world tweaks. ohmymods notes: "both co-op players must install the same mod or they desync", and that cross-biome spawns need `Holder` registration plus a sync pool, or `Pool.Spawn` crashes or desyncs online. |

**Not useful or suspicious:** several "trainer" repos ship only compiled releases (for example `Moolmool114/...`, `ficksj/...`, `FaceBiomancer/...`), along with SIGFAI "takeover" spam repos. Do not download their binaries.

**Other sources:**
- Nexus has abevol's mods plus TwitchChat, DevTools and others; the Nexus listing page itself returned HTTP 403, so it was only seen through search.
- ModDB/IndieDB have old file-replacement mods.
- No Thunderstore community was found (search only).
- abevol's Discord: https://discord.gg/McKKWcfzGD. Official Kingdom Discord: https://discord.gg/zndghPS2Qw.

## 2. Co-op internals as seen through the prior art

### 2.1 How official online co-op works

- **PC online co-op is Steam-only, invite-based, with no matchmaking** [web]: Esc → Multiplayer → "Allow Online Joining", then invite through Steam. GOG has no online play [web]. No cross-play announcement was found [web + news].
- **Transport on Steam is Steam P2P networking** [news, 2025-02-07]. The shipped `PartyWin32.dll`/`PartyXboxLiveWin32.dll` (PlayFab Party) are presumably for the Xbox/GDK build, and the `Galaxy64.dll` presence on Steam is unexplained [inference]. A "Session is full" error was fixed on Xbox in March 2022 [web].
- **Many patch notes describe state-sync bugs, which fits host-authority plus replication** [news]:
  - "client would see multiple instances of shops" (2.3, 2025-10)
  - "client's coins stuck mid-air when making a payment" and "currency disappear from client's coin bag when sailing away" (2.1.3)
  - "improved the multiplayer syncing of … trees and bushes" (2.0)
  - "Fixed several issues that could appear in online multiplayer with high latency" (1.1.16, 2022-05)
  - Pharaoh Lands 2.4.7, 2.5.0 and 2.5.1 each fix MP bugs (idols disappearing when swapped, a stuck load after paying gems at Set, the Hathor altar)
  - A Feb 2025 public beta cut traffic by up to 40% and raised the connection timeout.
  - "Sometimes players would have different weather effects in online co-op" (Dead Lands hotfix, 2020-05). Some presentation systems seem to run locally on each machine rather than being replicated [inference].
  - 1.0.2 (2019-02) mentions a host "Joinable state" toggle and clients "accepting an invite from a host player".
  - Never Alone (2021-04-20) added Challenge Islands co-op "via local or online multiplayer".
  - The whole announcement feed (198 items, 2018-11 to 2026-12) has **no cross-play announcement**.
- `Game.State` is a flags enum. From KingdomEnhanced comments on the current build line [src]: `Playing = 2`, `Menu = 4`, `SailingAway = 32`, `NetworkClientPlaying = 64`, `WaitingForP2 = 2048`, `SelectingP2Appearance = 4096`. Mods treat `Playing | NetworkClientPlaying` as "in game".

### 2.2 The hidden direct-IP path (KingdomFrp, read in full) [src]

| Step | Calls |
|---|---|
| Find the router | `NetworkBigBoss.UNetRouter` (static) and `NetworkBigBoss.Instance`. Router fields: `isHost`, `isClient`, `host_hasClientConnected`, `connection` (`INetworkConnection`), `intendedDisconnect`, `Disconnect(?, bool)`, `ConnectToIP(string, int)`. |
| Host | Construct `new CustomNetworkConnection(ushort port, string addr, bool isHost)`, which wraps a `_driver` with `.Listening`. This looks like Unity Transport `NetworkDriver` [inference]. Then set `router.connection = socket`, set `router.isHost = true` and call `boss.Server_OnStart()`. Gate on `boss.joinAvailable`. Default UDP port 37200 is KingdomFrp's choice, not the game's. |
| Join | Fill the game's own hidden UI field `Menu.rootNetConnectUI_ConnectIP` and call `Menu.OnButtonDirectConnect()`. The game then calls `UNetRouter.ConnectToIP`. KingdomFrp prefix-patches it, and the `CustomNetworkConnection` constructor, to swap the port. `Menu.IsNetworkingPanelOpen()` exists. |

This means the game ships a **transport abstraction (`INetworkConnection`) with at least a raw-UDP implementation beside Steam P2P**. That is the natural place to slot in our own transport [inference].

### 2.3 Two-player assumptions found in prior art (each one is a 3+ player work item)

| Area | Identifier(s) | Source |
|---|---|---|
| Player slots | `Kingdom.playerOne`, `Kingdom.playerTwo`; `Kingdom.GetPlayer(int)`; `Player.playerId` (0/1); enum `PlayerId.P1/P2` | K2CML, boyl, abevol, Zaykus |
| Who is "me" | `GetPlayer(NetworkBigBoss.HasWorldAuth ? 0 : 1)`: the online client is always P2; `Player.hasLocalAuthority` | abevol, boyl |
| Co-op flags | `Managers.COOP_ENABLED`, `Managers.IsP2Active`, `get_IsP2Playing` (class not recorded in ZeoNG129's docs), `ProgramDirector.IsClient`, `NetworkBigBoss.IsClientPresent` | abevol, K2CML, FredApps, Zaykus |
| Join/leave flow | `Game.State.WaitingForP2`, `Game.State.SelectingP2Appearance`, `Game.P2StateChanged`, `OnP2JoinLeaveHandler(bool)`, `Game.TriggerCoopPrompt/TriggerCoopEndPrompt`, `Player.SetupAsPlayer`, `Player.SetupPlayerModel` | Zaykus, ZeoNG129 docs, abevol, archipelago |
| Network | `UNetRouter.host_hasClientConnected` (single bool); `Server_OnClientCaughtUp/Server_OnClientDisconnected` (one client) | KingdomFrp, abevol |
| Payables / UI | `Payable._coinIndicatorsP1/_coinIndicatorsP2`, `PayableTree.selectedByP2`, `Payable._interactingPlayer` | RUnknown, Zaykus, K2CML |
| Crown | `Kingdom.droppedP1Crown/droppedP2Crown` | ZeoNG129 docs |
| Split screen | `DividerInterface` (static `Inst`), `InterfaceCamera`, `CurrencyBag.CachedInterfaceCam`; overlays anchor at 0.5 for P1/P2 halves | K2CML overflow-bank, abevol |
| Mount save data | `SteedStatus { position, player:int, land, hasBeenRidden }` in `CampaignSaveData.steedStatuses` | K2CML mounts-anywhere |
| Monarch choice | per-player `MonarchType` `Player._model`, `RiderData`, P1/P2 appearance in FredApps | K2CML, FredApps |
| Challenges | `bronze/silver/goldTierConditionsMultiplayerP2` (challenge data) and `challengeRankP2` | FredApps ChallengeDumper, kingdom-rogue dumps |

### 2.4 Other gameplay classes and methods named by prior art (what they do)

Abridged. The complete list is in `ref/_identifier-index.txt`.

- **Roots:**
  - `Managers` (static `_Inst`/`Inst`; fields `kingdom`, `director`, `game`, `world`, `enemies`; `OnLevelLoaded(bool)`)
  - `Game` / `GameManager` (`state`, `Update`, `Init`, `Lose`, `CheckForPause`, `SetCurrentLand`, `get_currentLand`)
  - `ProgramDirector.Run`
  - `Director` (time and seasons: `Update`, `_currentTime`, `dayStart`, `_islandDays`, `get_TotalDaysInReign`, `GetDayTypeForDay`, `get_CurrentSeason`, `AdjustTime`, `GetWaveRampupMultiplier`)
  - `World` (`get_gameLayer`)
  - `Kingdom` (`banker`, `<castle>k__BackingField`, `steedSpawns`, `spawnedSteeds`, `boatSailPosition`, `SetMinimumTechAge`)
- **Player:**
  - `Player`: `Update`, `Start`, `UpdatePayState(bool,bool,bool)`, `UpdateActionState`, `_payState`, `<selectedPayable>k__BackingField`, `<wallet>k__BackingField`, `TryDropCurrency`, `CoinFellFromBag`, `Ride`, `PickUpPassenger`, `LoseCrown`, `set_hasCrown`, `set_model`, `set_equippedItemOfPower`, `_steed`, `_riderFx`, `_torchFx`
  - `Steed` / `Rider` (mount and animation)
  - `Wallet` (`AddCurrency`, `RemoveCurrency`, `SetCurrency`, `FastSetCurrency`, `TotalCapacity`, `get_Coins`)
  - `CurrencyBag`
- **Economy and building:**
  - `Payable` (`CanPay(Player)`, `PerformPay`, `FakePay`, `_currency`)
  - `PayableUpgrade`, `PayableShop`, `PayableTree`, `PayableBlocker`
  - `CitizenHousePayable` (`SpawnPeasant`, `SendSpawnVisualPeasant`)
  - `ConstructionBuildingComponent`, `Scaffolding`, `Statue.Pay`, `SteedSpawn.Pay/SpawnSteed`, `Merchant.Pay`, `Cabin.Pay`, `Banker`
- **AI:** `Character.Promote`, `Worker.AssignJob/SetCurrentWork`, `Peasant`, `Beggar`, `BeggarCamp`, `Knight`, `Archer`, `EnemyManager.SpawnWave`, `Portal` (`state`, `Crumble`), `Damageable.ReceiveDamage`, `StateMachine.GoToState`.
- **Pooling and spawning:** `Pool`, `PoolManager`, `Holder`, `PrefabManager`/`PrefabID`, `BiomeHolder` (`get_Inst`, `get_curBiomeAssets`).
- **Save:** `CampaignSaveData` (`get_current`, `reign`, `currentLand`, `ApplyToScene`), `IslandSaveData.Save`, `GlobalSaveData`.
- **Level gen:** `Level.GenerateInternal`, `LevelLayout.Generate`.
- **UI:** `Menu` (`_Inst`, `UpdateMenuStatus`, `OnEnable`, `islandDayCounter`, `revisionNumber`).

## 3. Unity 6 IL2CPP modding state of the art

### 3.1 BepInEx 6 bleeding edge (IL2CPP)

- Builds are at https://builds.bepinex.dev/projects/bepinex_be. The latest is **#793** (2026-11-05, `dbc82f0`).
- Relevant history:
  - #755 (2026-03-07): "Improved support for IL2CPP metadata v23-106 (Unity 6+)"
  - #777: Il2CppInterop 1.5.3
  - #779 → #785: a Cpp2IL bump was reverted to development.1452 because of regressions
  - #790: Doorstop 4.6.0

  I read only the first third of that page.
- Stable BepInEx is still 5.4.23.x, which is Mono only.
- On Pharaoh Lands, be.793 detects v39, but **Cpp2IL interop generation can NRE**. The community fix skips the bad property definitions (SergentPapaye). BetterInteractions reports be.793 working on build 27119675.
- [Il2CppInterop](https://github.com/BepInEx/Il2CppInterop) v1.6.0 was released 2026-12-06. Its release notes are empty, so it is unknown whether it touches v39.

### 3.2 MelonLoader

- [LavaGang/MelonLoader](https://github.com/LavaGang/MelonLoader) v0.7.3 (2026-05-14) includes "Unity 6000+" fixes (AssetBundle and ImageConversion managers) and Il2CppInterop 1.5.1-ci.
- FredApps/KingdomMod uses it on this game.
- **Metadata v39 / 6000.3.8f1 support is unverified.** MelonLoader also runs Cpp2IL, so it is likely to hit the same NRE [inference].

### 3.3 Native, no managed runtime (the K2CML / KingdomEnhanced route)

**K2CML** (Rust, read `docs/how-it-works.md`):

1. `version.dll` proxy. It forwards every export to System32.
2. In `DllMain`, file I/O only. It watches for `GameAssembly.dll` and detours its `il2cpp_init` and `il2cpp_init_utf16` exports.
3. Inside that detour, after the runtime starts, it resolves the IL2CPP C API exports.
4. It binds by namespace, class, method name, parameter count and parameter types, checking static versus instance, return type and struct layout. A failed binding disables only that mod.
5. One `retour` inline detour per `MethodInfo::methodPointer`, with compile-time typed thunks. It refuses shared generic bodies and hidden-pointer returns.
6. Calls go through `il2cpp_runtime_invoke`. References are written with the GC write barrier, and objects kept across frames are held through GC handles.
7. Main-thread-only access, and `catch_unwind` around mod code.
8. Per-frame events come from hooking `Game.Update`, `NetworkBigBoss.Update` or `Director.Update`, plus `Managers.OnLevelLoaded(bool)`.

Crates: `retour` (inline detours), `windows-sys`, `libudis86-sys` (length disassembler).

**KingdomEnhanced / ZeoNG129 / gunboy086** take the same approach in C++ with MinHook and the IL2CPP C API (`il2cpp_domain_get`, `il2cpp_class_from_name`, `il2cpp_class_get_method_from_name`, `il2cpp_field_static_get_value`, `il2cpp_thread_attach`, `il2cpp_runtime_invoke`). KingdomEnhanced claims it works on 2.4.6–2.5.1.

**Rust crates** (crates.io, 2026-12):

| Crate | What | Notes |
|---|---|---|
| `retour` 0.3.1 | inline detours | Used by K2CML. |
| `minhook` 0.9.0, `min_hook_rs` 2.2.1 | MinHook wrapper / Rust port | |
| `ilhook` 2.3.0 | x64 inline hook | |
| `detour` 0.11.1 | detour library | Updated 2026-11. |
| `il2cpp-bridge-rs` 0.1.4 | runtime introspection, method invoke (Win x64 listed) | [repo](https://github.com/Batchhh/il2cpp-bridge-rs) |
| `il2cpp_rs` 0.1.3 | IL2CPP C API facade, Windows | [repo](https://github.com/ElCapor/il2cpp_rs) |
| `il2cpp_dumper` 8.5.0 | offline dumper claiming **v39 / Unity 6** variable-width indices | [repo](https://github.com/rodroidmods/il2cpp-dumper-rs) |
| `il2dump` 0.2.1 | portable Il2CppDumper port | |
| `steamworks` | Steamworks bindings | Docs confirm the 250 lobby cap. |

**Offline dumpers:**
- Stock [Il2CppDumper](https://github.com/Perfare/Il2CppDumper) 6.7.46 rejects metadata v39 (issue #892).
- Forks claim v39: `xy0-dev/Il2cppDumper_v39` (updated 2026-11-23), and `roytu/Il2CppDumper` branch v39 [web, unverified].
- [Cpp2IL](https://github.com/SamboyCoding/Cpp2IL) handles v39 but has the property NRE described above.

**Doorstop:** [UnityDoorstop](https://github.com/NeighTools/UnityDoorstop) 4.6.0 (2026-10-19) is what BepInEx uses, through a `winhttp.dll` proxy.

**Takeaway for "prefer Rust" [inference]:** K2CML has already shown a Rust `version.dll` + `il2cpp_init` detour + name-based binding stack on this game (2.4.3). Nothing in it depends on Cpp2IL or interop generation, which is the part that breaks on Pharaoh Lands. Whether its by-name resolution works on 6000.3.8f1 still has to be verified on our build. Building our own loader on the same pattern keeps everything in-house and avoids the BepInEx/Cpp2IL churn.

## 4. Rewired, Steam and PlayFab caps

- **Rewired:** Players are defined in the Rewired Editor and stored as serialized data on the Rewired Input Manager. The [FAQ](https://guavaman.com/projects/rewired/docs/FAQ.html) says **you cannot create new Players at runtime**: "The majority of data stored in the Rewired Input Manager is totally static at runtime". Live Player instances can be changed through scripting.
  - Prior art shows the game using `ReInput.players.GetPlayer(id)`, `AllPlayers`/`allPlayerCount`, per-player `controllers.maps`, and moving a pad from Player0 to Player1 on local join. It also appears to use `assignJoysticksToPlayingPlayersOnly` (kingdom-rogue comment).
  - **Open for the analysts:** how many Rewired Players the game's Input Manager defines, and whether the serialized `UserData` can be extended before Rewired initialises (for example by hooking the InputManager's `Awake`) [inference].
  - Remote players need no Rewired Player at all if we feed their input at `Player.RecvInput` or `IControllable_ReceiveInput` [inference].
- **Steam lobbies:** `ISteamMatchmaking::CreateLobby(type, cMaxMembers)`, where `cMaxMembers ≤ 250` ([docs](https://partner.steamgames.com/doc/api/ISteamMatchmaking)). We need our own data channel, not lobby members. Steam's P2P APIs (`ISteamNetworkingSockets`/`Messages`) are per-connection. I found no documented peer cap, but did not research that question.
- **PlayFab Party:** up to **128 devices per network since SDK 1.10.9** (2025-03-11). It was 32 before that, and older REST docs still say 32 ([party features](https://learn.microsoft.com/gaming/playfab/multiplayer/networking/party-features), [release notes](https://learn.microsoft.com/gaming/playfab/multiplayer/networking/release-notes)). The version of the shipped `PartyWin32.dll` is unknown, and it is likely the Xbox/GDK path anyway.

## 5. Open questions handed to the analysts (confirm in `dump/`)

1. What is the `INetworkConnection` interface, and which implementations exist (Steam P2P, raw UDP `CustomNetworkConnection`, PlayFab, Galaxy)? Is one connection per client baked into `UNetRouter`?
2. Is the `CRPCHeader`/`NetworkPostbox` RPC addressing per-object only, or does it carry a player or peer id? How is the target chosen (host→client broadcast versus to a specific peer)?
3. What exactly goes into the join snapshot (`Client_OnCaughtUp`)?
4. How is `Player.SendInputViaTunnel`'s input packet shaped, and how does the host map it to `playerTwo`?
5. How many Rewired Players are defined, and where does `Managers.COOP_ENABLED` come from?
6. Do the split-screen camera and `DividerInterface` layout assume halves?
7. K2CML on 6000.3.8f1: do the `il2cpp_init` export names and runtime API exports still match on our `GameAssembly.dll`?

## Sources

- Steam news API for app 701160 (patch notes 2.0 → 2.5.2): https://api.steampowered.com/ISteamNews/GetNewsForApp/v2/?appid=701160
  - Dev Update - Multiplayer Fixes (2025-02-07): https://steamstore-a.akamaihd.net/news/externalpost/steam_community_announcements/1790848102657378
  - Patch 2.1.2 (2025-02-19): https://steamstore-a.akamaihd.net/news/externalpost/steam_community_announcements/1792116353161628
  - Pharaoh Lands 2.5.2 (2026-12-09): https://steamstore-a.akamaihd.net/news/externalpost/steam_community_announcements/1851729137110907
  - Never Alone (2021-04-20): https://steamstore-a.akamaihd.net/news/externalpost/steam_community_announcements/4570566565009270041
- Online co-op how-to and GOG (search summaries): https://co-optimus.com/game/6405/pc/kingdom-two-crowns.html, https://steamcommunity.com/app/701160/discussions/0/5383485319901694986
- Kingdom III co-op: https://www.gematsu.com/2026/08/kingdom-iii-rising-realms-announced-for-ps5-xbox-series-switch-2-and-pc
- BepInEx builds: https://builds.bepinex.dev/projects/bepinex_be
- Il2CppDumper v39 issue: https://github.com/Perfare/il2cppDumper/issues/892
- Rewired FAQ: https://guavaman.com/projects/rewired/docs/FAQ.html
- Steam lobbies: https://partner.steamgames.com/doc/api/ISteamMatchmaking
- PlayFab Party: https://learn.microsoft.com/gaming/playfab/multiplayer/networking/party-features
- All repos are linked in the table in section 1.

## Appendix A: game methods hooked by C# mods (Harmony targets, all refs)

Also hooked by them: Rewired `Player.GetButton*`/`GetAxis*`/`GetAnyButton*`/`GetNegativeButton*`, and Unity `Input.*`/`Debug.*`.

`ArtemisArrow.DamageAffectedEnemies`, `BagCurrency.ResetVisuals`, `Banker.Awake`, `Banker.DropOff`, `Banker.FinaliseEmerge`, `Banker.HandleOnDayStart`, `Banker.Hide`, `Banker.OpenCastleDoor`, `Banker.Payout`, `Banker.ShouldHide`, `Banker.Update`, `Beggar.HandleOnPickupPlayerCurrency`, `BiomeHolder.Awake`, `BiomeSelect.ShowBiomeSelect`, `Boar.Init`, `BoarSpawnGroup.ResetBoarTrigger`, `BoatSailPosition.CanPay`, `Cabin.Pay`, `CampaignSaveData.ApplyCarryForwardCurrency`, `Character.Promote`, `Chest.OnTriggerStay2D`, `Chest.ReceiveOpenCall`, `CitizenHousePayable.Pay`, `ConstructionBuildingComponent.ForceComplete`, `ConstructionBuildingComponent.IncrementBuild`, `ConstructionBuildingComponent.InitializeBuild`, `ConstructionBuildingComponent.OnDestroy`, `Crown.AssignDroppedCrown`, `Crown.set_heldByFoe`, `CurrencyBag.Awake`, `CurrencyBag.Init`, `CurrencyBag.SpawnCurrency`, `CurrencyBagHandler.ChangeCurrencyBag`, `CurrencyBagHandler.OnGameStartHandler`, `CurrencyBagHandler.SetCurrencyBag`, `CurrencyManagerExt.CanDropInWater`, `Damageable.HitFlash`, `Damageable.ReceiveDamage`, `Damageable.ReceiveFatalDamage`, `Director.AdjustTime`, `Director.GetNextDaySeason`, `Director.GetSeasonFromDay`, `Director.GetWaveRampupMultiplier`, `Director.OnLevelLoaded`, `Director.get_CurrentSeason`, `Director.get_IsRedMoonPauseTime`, `Director.set_CurrentSeason`, `DogSpawn.FreeDog`, `Droppable.DropInWater`, `Droppable.OnDisable`, `Droppable.OnEnable`, `DroppableCurrency.OnEnable`, `EnemyManager.SpawnWave`, `EraUpgradeBuilding.Start`, `FriendlyTroll.IsTargetValid`, `FriendlyTroll.ShouldRevertToTroll`, `Game.CheckForPause`, `Game.Init`, `Game.Lose`, `Game.P2StateChanged`, `Game.SetCurrentLand`, `Game.TriggerCoopEndPrompt`, `Game.TriggerCoopPrompt`, `HelsHead.TriggerItemAbility`, `Hermit.Build`, `IslandSaveData.Save`, `Kingdom.SetMinimumTechAge`, `Level.GenerateInternal`, `LevelLayout.Generate`, `Map.TrySelectLand`, `MapLand.SetUnlocked`, `Menu.UpdateMenuStatus`, `Merchant.Pay`, `NetworkBigBoss.Client_OnCaughtUp`, `Payable.PerformPay`, `PayableShop.CreateItem`, `PayableSidedShop.Awake`, `PayableTree.CanPay`, `PayableTree.CanSelect`, `PayableTree.UpdateSelectableStatus`, `PayableUpgrade.Awake`, `PayableUpgrade.IsLocked`, `Player.CoinFellFromBag`, `Player.IControllable_ReceiveInput`, `Player.LoseCrown`, `Player.PickUpPassenger`, `Player.RecvInput`, `Player.Ride`, `Player.SendInputViaTunnel`, `Player.SetupAsPlayer`, `Player.Start`, `Player.Update`, `Player.UpdateActionState`, `Player.UpdatePayState`, `Player.set_equippedItemOfPower`, `Player.set_hasCrown`, `Player.set_model`, `Portal.Crumble`, `Portal.state(set)`, `ProgramDirector.Run`, `ShopPlanner.InitializeShopTypePrefabPairs`, `StateMachine.GoToAndUpdate`, `StateMachine.GoToState`, `Statue.CanPay`, `Statue.Pay`, `Steed.Eat`, `Steed.Update`, `SteedSpawn.Pay`, `ThorItem.TriggerItemAbility`, `Troll.PickupLoot`, `UIMainMap.SelectLand`, `UIMainMapLand.SelectButton`, `UNetRouter.ConnectToIP`, `UnlockNewRulerStatue.Pay`, `Wallet.AddCurrency`, `Wallet.FastSetCurrency`, `Wallet.RemoveCurrency`, `Wallet.SetCurrency`, `Wharf.LaunchBoat`, `WorkableTree.CollapseTree`, `WorkableTree.OnJobFinish`, `Worker.AssignJob`, `Worker.IsAvailable`, `Worker.SetCurrentWork`

Classes patched with `[HarmonyPatch(typeof(X))]` (member given per method): `Banker`, `Beach`, `Beggar`, `BeggarCamp`, `BoarSpawnGroup`, `Boat`, `BoatSummoningBell`, `Bomb`, `Cabin`, `Campfire`, `Castle`, `Character`, `Chest`, `CitizenHousePayable`, `Critter`, `CurrencyBag`, `Deer`, `DogSpawn`, `EnemyManager`, `Farmhouse`, `HermesShade`, `HermesStaff`, `Holder`, `Kingdom`, `Knight`, `MerchantSpawner`, `Mover`, `NpcShieldUser`, `Payable`, `PayableBlocker`, `Peasant`, `PersephoneCage`, `Player`, `PlayerCargo`, `Pool`, `PoolManager`, `Portal`, `River`, `Scaffolding`, `ShopPlanner`, `TeleporterExit`, `TeleporterRift`, `WarriorPeasant`, `Wharf`, `WorkableBuilding`, `Worker`, `World`, `WorldEatingSerpentWeakPoint`
