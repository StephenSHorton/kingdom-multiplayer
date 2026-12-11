# Every place Kingdom Two Crowns assumes exactly two players

Target: Steam buildid 27257709 (Unity 6000.3.8f1, IL2CPP, metadata v39). RVAs are valid only for this build (RVA = VA - 0x180000000). The mod must resolve everything by name at runtime.

Sources:
- `dump/cpp2il-isil-annotated` (method bodies) and `dump/ilspy-cs` (fields, `[Address]`, `[Calls]`).
- `dump/index/methods.tsv` (RVAs).
- Scans written for this note:
  - every ISIL line that names a two-player identifier;
  - every `il2cpp_array_new` with a constant length of 2;
  - every `playerId`/`cameraId` compared with 0 or 1;
  - every direct call to the accessors in Appendix A, including the usym-named inline copies.
- The network-layer rows repeat [NETCODE.md](NETCODE.md) §10 and [WORLD-STATE.md](WORLD-STATE.md) and keep their tags. They are not re-derived here.

Tags:
- **CONFIRMED**: the method body (ISIL or disassembly) was read and shows the behaviour described.
- **INFERRED**: based on field or method names, signatures, or serialized data that static analysis cannot see.

Effort classes (no time estimates; the class names the work):
- **K**: a constant. Patch one immediate, or hook a getter to return a different number.
- **A**: one accessor. Hook or replace one method, and every caller picks up the change.
- **S**: structural. Paired P1/P2 fields or `playerId != 0` branches spread across many methods. Each site needs its own hook, or a slot remap (see "Strategy notes").
- **X**: content. Needs new assets: prefabs, materials, shader code or localized strings.

## Summary

1. **The two-player cap sits in five layers.**
   - **Lobby/transport**: a lobby of 2, a single connection and a single "client" (NETCODE §10).
   - **Player slots**: `Kingdom.playerOne` / `playerTwo` and a `Player[2]`. `SetupAsPlayer` rejects ids above 1.
   - **Gameplay**: 83 methods branch on `playerId == 0` versus "anything else". The game-over rule counts two crowns.
   - **Presentation**: two cameras, two render textures composited by a shader, P1/P2 Blender/ambient stacks, two currency bags, and P1/P2 highlight and coin indicators on every `Payable`.
   - **Persistence/meta**: `CampaignSaveData` P1/P2 fields, P1_/P2_ `Stat` pairs that drive achievements, and P1/P2 challenge ranks and tier conditions.
2. **Most gameplay code reaches the second player through a handful of accessors.**
   - The accessors: `Kingdom.GetPlayer(int)`, `Managers.get_IsP2Active`, `CameraMarshaller.GetCameraForPlayerID`, `Game.SendSecondaryInputTo`, `Stats.Increment(p1, p2, id)` and `Kingdom.GetCrownsLeft`.
   - Together they have more than 120 direct callers (Appendix A).
   - A hook helps only callers that pass a real player index. Callers that pass a literal or loop to a fixed 2 gain nothing from it:
     - `Kingdom.GetPlayer`: 11 literal `0`, 10 literal `1`, 6 `for i < 2` loops; about 16 pass a variable, mostly a player id received over the network.
     - `GetCamera`: 48 literal `0`, 11 literal `1`.
   - So the hooks cover the variable-index callers (class A). The literal and fixed-loop callers, and the `playerId != 0` branch family, are class S, one site at a time.
3. **Online N-player and local N-player split-screen are different amounts of work.**
   - CONFIRMED (row C3): `GetCameraForPlayerID` returns camera 0 for an online client's own monarch.
   - INFERRED: in online play each machine renders only its own monarch with one camera. Every caller of `StartSplitCameras` found is a local-coop or intro/debug path (`Menu.HandleCoopToggle`, `Game.AbortIntroAndTutorial`, `IntroSequence`, `MainCamera.LateUpdate`, `TimeStatue`, `DebugTools`), but the conditions that keep them off while online were not decoded.
   - So **online-only 3+ players does not need the camera, render-texture or split-screen shader work**. Local 3+ split-screen does, and that part is class X (a new composite shader).
4. **Things that already scale.**
   - Each `Player` owns its own `Wallet`, `_camera`, `_steed`, `_inputChannel` and `hasLocalAuthority` (fields on `Player`, CONFIRMED by ilspy field list).
   - `Kingdom.get_ActivePlayers` and its users (`GetNearestPlayer*`, `GetRightmostPlayer`, `PushableStatue`) iterate over the array (WORLD-STATE).
   - These work for P3+ once `_activePlayers` is bigger and P3+ are registered in it.

## A. Player slots and identity

| # | Site | RVA | What it does | Status | Class | Notes for N |
|---|---|---|---|---|---|---|
| A1 | `Kingdom._activePlayers = new Player[2]` in `Kingdom..ctor` | 0x1BDB720 | Fixed-size active-player array. | CONFIRMED (`il2cpp_array_new(Player[], 2)` stored to `_activePlayers`) | K | Allocate N in a ctor/OnLevelLoaded hook; `get_ActivePlayers` filters nulls. |
| A2 | `Kingdom.playerOne` (+0x80) / `playerTwo` (+0x88) | fields | The two monarch slots. 86 methods in 55 types read a P2 slot by name (Appendix B; DebugTools excluded). | CONFIRMED (field refs in ISIL) | S | Add a side table `players[2..N-1]`. Every direct `playerTwo` read needs review (Appendix B). |
| A3 | `Kingdom.GetPlayer(int)` | 0x1BC5BC0 | `0 -> playerOne`; `1 -> playerTwo` only if `Managers` static coop flag or `NetworkBigBoss.IsOnline`; otherwise `null`. | CONFIRMED (disasm: `cmp id,0`/`cmp id,1`, `[this+80h]`/`[this+88h]`) | A (variable callers) / S (literal callers) | 35 caller methods. Arguments: 11 literal `0`, 10 literal `1`, 6 loops bounded `< 2` (see C14), about 16 variable (mostly `RecvControllerRequest` with a network player id). Hook to index a player list. |
| A4 | `Kingdom.SetupPlayerIDs` / `UpdatePlayerIDs` | 0x1BD5C50 / 0x1BDAA90 | `SetupPlayerIDs` registers the monarchs with fixed net ids 900 and 901 (`NetworkPostbox.RegisterObject(go, 900/901)`). `UpdatePlayerIDs` assigns every non-P1 "Player"-tagged object to `playerTwo`, so the last one found wins. | CONFIRMED (ISIL `RegisterObject ..., 900` / `901` in SetupPlayerIDs; UpdatePlayerIDs per WORLD-STATE) | S | Needs net ids for P3+ (the 900-999 block is full, NETCODE §5), and an id per tagged Player instead of "the other one". |
| A5 | `Player.SetupAsPlayer(int id)` | 0x1DD8A20 | If `id == -1` or `id > 1`, logs "Invalid player ID passed to player initialisation! Expect 0 or 1, received {0}" and **returns**: the jump after the log goes to `+0x7DD`, the epilogue. Otherwise it writes `playerId` (+0x2A4), calls `GetCameraForPlayerID(id).SetTarget`, then branches on `id == 0`: `Game.SendInputTo` (primary), else `Game.SendSecondaryInputTo` (secondary). Further `id == 0` / `id == 1` branches set `hasLocalAuthority` and `SetActive`. Names the object "Player {0}". | CONFIRMED (ISIL + disasm jump target) | S | P3+ are rejected outright: no playerId, camera or input. Even with the guard removed, any id other than 0 takes P2's secondary-input route, and `GetCameraForPlayerID(2)` returns camera 0, so P3 would **retarget P1's camera** (see C3). |
| A6 | `Player.Persistent.IBehaviour.ApplyData` | see ilspy | Save restore branches `playerId == 0` / `!= 0`, and re-registers net id 901 (`mov [rsp+68h],385h`). | CONFIRMED (constant 0x385 in body; playerId compares) | S | Per-player save record needed (see section F). |
| A7 | `Player.SetupPlayerModel`, `UpdateLocalPlayerModel`, `GetAppearance`, `RecolorPlayerWithContentDependencies` | 0x1DD9230, 0x1DDE140, 0x1DCC9A0, 0x1DD3F20 | Pick P1 or P2 appearance/colour by `playerId == 0/1`. `SetupPlayerModel` allocates `SpriteRendererFX[2]`. | CONFIRMED (playerId compares in ISIL) | S + X | P3+ need an appearance source and P3/P4 tint variants. |
| A8 | `Player.Update`, `Player.Start`, `UpdateActionState`, `CanEquipCursedCrown`, `LoseCrown`, `RecvCrowned` | 0x1DDFE10, 0x1DDAE10, -, 0x1DCA650, 0x1DCE170, 0x1DD4640 | Per-frame and crown logic branching on `playerId != 0` / `!= 1`. `Start`, `LoseCrown` and `RecvCrowned` also call `IsP2Active`. | CONFIRMED (compares + calls) | S | `!= 0` sites treat P3+ as P2. Usually harmless; `!= 1` sites exclude P3+. |
| A9 | `Managers.get_IsP2Active` | 0x1C91290 | Static coop flag (local P2), or `IsOnline && (IsClientPresent || !HasWorldAuth)`. Read as "is there a second monarch". | CONFIRMED (ISIL branch order: flag set gives true; `!IsOnline` gives false; `IsClientPresent` gives true; else `!HasWorldAuth`) | A | 37 callers. For N, add "player k active". Most callers use it to decide whether to also handle `playerTwo`. |
| A10 | `Managers.get_IsP2Playing` | 0x1C91380 | Static coop flag or `IsClientPresent`. | CONFIRMED | A | 3 callers: `Steed.SetMode`, `TimePlayedTracker.GetGameplayMode`, `Wallet.UpdateCurrencyStats`. |
| A11 | `Managers.COOP_ENABLED`, `TABLET_COOP_ENABLED`, `IS_COOP_SKY_2_SKY` | static fields | Local co-op on/off flags. Read by `GetPlayer`, `GetCameraForPlayerID` and `InactiveInputDetector.Update`. | CONFIRMED (fields; the static-flag read in those three bodies) | S | A boolean, not a count. Local N needs a count or a per-slot mask. |
| A12 | `Game.OnP2JoinLeaveDelegate` / `Game.P2StateChanged(bool)` | 0x1AE4970 | Single "P2 joined/left" event. Subscribers: `Kingdom.HandleOnP2JoinLeave` (0x1BC75F0), `Wallet.OnP2JoinLeaveHandler` (0x21194A0), `CurrencyBagHandler.OnP2JoinLeaveHandler` (0x19CDA30), `PlayerCargoCarrier`, `TimePlayedTracker`, `Dog`, `EgyptHeraldCharacter.HandlePlayerTwoJoinLeave` (0x1A4A010), `HeimdalItem.OnP2JoinLeave` (0x1F27470), `ItemBasedRulerAbility.OnP2JoinLeave`, `Precipitation`, `StagSpawnerHelper`. | CONFIRMED (delegate add/remove in each listed Awake/OnEnable; 3 callers of P2StateChanged: `Server_OnClientCaughtUp`, `Server_OnClientDisconnected`, `Menu.HandleCoopToggle` path) | S | The bool carries no player index. For P3+ either reuse it with a "player k" side channel, or give each subscriber a per-player handler. |
| A13 | `Kingdom.GetGhost(bool playerTwo)`, `Kingdom.mainGhost` / `playerTwoGhost`, `Ghost.IsPlayerTwoGhost`, `Ghost.SendPlayer(bool playerOne)` (0x1B1F420), `GhostData.isPlayerTwo`, `GhostHintTrigger.useP2Ghost`, `Ghost.TriggerSort.playerTwoOnly`, `Ghost` names "Ghost P1"/"Ghost P2" | 0x1BC3950, 0x1B1E8F0 (`RegisterWithKingdom`) | The tutorial/hint ghost exists once per player, and "which player" is a bool. | CONFIRMED (field refs, string literals) | S | Ghost hints for P3+: reuse P2's ghost or skip. Lower priority. |
| A14 | `IUnitControllable.AssumeControl(int playerId, ...)` on Beggar, Archer, Knight, Worker, Farmer, Boar, Berserker, Troll, Lurker, Boss, CrownStealer, Crusher, Squid, AnubisWarriorEnemy, WarriorPeasant | e.g. `Beggar.AssumeControl` 0x1E2CF50 | Unit possession (ruler/item abilities) branches `playerId != 0`. `RecvControllerRequest` calls `Kingdom.GetPlayer`. `RecvCameraFocusRequest` checks `IsP2Active`. | CONFIRMED (compares + calls) | S (small) | `!= 0` already lumps P3+ with P2. Works once `GetPlayer` and cameras do. |

## B. Game over and crowns

| # | Site | RVA | What it does | Status | Class | Notes for N |
|---|---|---|---|---|---|---|
| B1 | `Kingdom.GetCrownsLeft()` | 0x1BC3550 | Counts at most 2: playerOne has a crown, or `droppedP1Crown` (+0xE0) exists and is not `heldByFoe`; the same for playerTwo / `droppedP2Crown` (+0xE8). | CONFIRMED (disasm) | A | Hook it to iterate all players and dropped crowns. Only caller: `Enemy.HandleCrownLoss`. |
| B2 | **Lose rule**: `Enemy.HandleCrownLoss` | 0x1A635E0 | If not `Game.HasLost`, the game is lost when any of these holds: (a) not an MP challenge and `GetCrownsLeft() == 0`; (b) an MP challenge (`ChallengeData.InMpChallenge`, 0x244A910) and `GetCrownsLeft() <= 1`, so either crown lost loses; (c) `!IsP2Active` and `!playerOne.hasCrown`. The lose path passes a `Damageable` state check (usym names the callee `get_isDead`; polarity not decoded). It then runs `CaveHelper.LoseInCave` when in a cave sequence; else `Game.LossReload` when `Kingdom.GreedQueen` is null; else `Game.Lose(false)` (0x1AE3D80). | CONFIRMED for (a)-(c) and the three outcomes (ISIL control flow, block targets followed in order); the `isDead` gate is INFERRED | A | With B1 hooked, (a) becomes "all crowns lost". Decide (b) for N: "any crown lost" means `< N`. |
| B3 | `Kingdom.droppedP1Crown` / `droppedP2Crown`, `GetDroppedCrown(int)` (0x1BC38B0), `GetNearestDroppedCrown` (0x1BC4840), `Crown.AssignDroppedCrown(int)` (0x24B7080), `Crown.OnDisable` | fields / methods | One dropped-crown slot per player. Enemies that carry a crown off in their despawn routines (`Troll`, `Lurker`, `GreedKnight`, `CrownStealer`, `AnubisWarriorEnemy`) clear P1/P2 slots by name. `Player.CleanUpPartialCrownPickup` (0x1DCA8A0) and `Player+<PickupCrown>d__268` branch `playerId == 0/1`. | CONFIRMED (field refs; compares) | S | Needs a dropped-crown slot per extra player. Every `droppedP2Crown` reader needs a generalized lookup. |
| B4 | `Kingdom.CheckCrownsAfterCoop` / `CheckCrownsAtLaunch` | 0x1BBC7F0 / 0x1BBCD50 | Runs when coop ends (local toggle off, or client disconnect) and at launch; reads `playerOne`, `playerTwo`, `droppedP1Crown` and `droppedP2Crown`, then calls `CameraMarshaller.RefreshCamTargets`. Callers: `CheckCrownsAtLaunch`, `Menu.HandleCoopToggle`, `NetworkBigBoss.Server_OnClientDisconnected`. | CONFIRMED (callers, field refs); INFERRED that it hands P2's crown state to P1 | S | Per-player leave needs "crown of leaving player k" handling. |
| B5 | `CampaignSaveData.crownedP1` / `crownedP2` | fields | Saved crown state, one per player. | INFERRED (fields only) | S | See section F. |
| B6 | `InterfaceOverlay.StartFullscreenResultNotification` uses `Texts.gameOverCoop` | - | Coop-specific game-over text. | CONFIRMED (string field ref) | none | Text only. |

## C. Cameras, split-screen and rendering (local split-screen only, except C3)

| # | Site | RVA | What it does | Status | Class | Notes for N |
|---|---|---|---|---|---|---|
| C1 | `CameraMarshaller.cameraRefs : MainCamera[]`, `GetCamera(int id)` | 0x2296C80 | Bounds-checked index into `cameraRefs` ("Attempting to access a camera with an out of bounds ID"). 71 direct callers. | CONFIRMED (ISIL) | X | The array length comes from the scene (serialized): INFERRED to be 2. Extra cameras must be cloned at runtime. |
| C2 | `MainCamera.cameraId`; `MainCamera.Awake/Start/SetRenderSize` branch `cameraId == 0` | - | Camera 0 is special: render size, setup. | CONFIRMED (compares) | S | - |
| C3 | `CameraMarshaller.GetCameraForPlayerID(int)` | 0x2296BA0 | `playerID == 1 && (coop flag \|\| HasWorldAuth)` gives camera 1; **anything else gives camera 0**. The online client's own P2 therefore uses camera 0. On the host, P2 is bound to the inactive camera 1. | CONFIRMED (ISIL) | A | 20 callers, including `SetupAsPlayer`. P3+ must not fall through to camera 0. For online-only N, return camera 1 (or a dummy) for every remote player on the host and camera 0 for the local one. |
| C4 | `Game._secondCamera` / `_secondCameraComponent` (set in `Game.Init` 0x1AE2F80 from `GetCamera(1)`) | - | A cached handle on the second camera, used by touch tap routing (`Game.TapStarted` 0x1AE8B70). | CONFIRMED | S | Touch/tablet only. |
| C5 | `CameraMarshaller.StartSplitCameras(bool bypassFadeOut)` / `<SplitCameras>d__35.MoveNext` / `<MergeCameras>d__37` | 0x22996F0 | Split: enables the second camera, `Shader.SetGlobalInt("_DrawSecond", 1)`, `DividerInterface.ShowDivider` (0x20A9B90), `InterfaceCamera.OnCamerasSplit`, `ScreenManager.RecomputeScreen`, notifies `ISPlitscreenListener`s, `TouchControls.SetCoopActive`. **No `Camera.rect`/`pixelRect` write anywhere** in CameraMarshaller, MainCamera or KingdomRenderPipeline. | CONFIRMED (calls; absence by grep) | X | The split is not done with viewports, so it cannot be extended to N by setting rects. |
| C6 | `KingdomRenderPipeline`: `playerOneGameTextureName` / `playerTwoGameTextureName` (`"_GameTexture"`, `"_GameTexture2"`), `_gameTextureShaderIds = new int[2]`, `_renderTargets = RenderTargetIdentifier[2]`, `CamType {PlayerOneCam, PlayerTwoCam, InterfaceCam, ...}`, `GetCamType` (0x197D3D0), `RenderMainCam` (0x1981350; reads `camerasCurrentlySplit`, `coopSwapPlayers`), `GetTreeMovement`/`GetLeafRustleMovement(cameraId)` | - | Each camera renders to its own game texture. A screen shader composites the two, driven by `_DrawSecond`, `_HorizontalSplit` and `_SkytoSkyCoop` (`Rendering.InitShaderValues`). | CONFIRMED (string literals; `int[2]` and `RenderTargetIdentifier[2]` allocations in the ctor; `SetRenderTarget(..., _renderTargets)`; CamType enum; cameraId compares). INFERRED: which field holds the `int[2]`, and the shader's composite math (shader asset not read) | X | Local 3-4 split needs N game textures plus a new composite shader (or render all N into one texture with viewports inside the pipeline). |
| C7 | `Rendering.fullscreenEffectsMaterialPlayerOne/Two`, `overlayMaterialP1/P2`; `OverlayController._materialP1/_materialP2` | - | Per-camera fullscreen effect and overlay materials. | CONFIRMED (field refs in Awake/LateUpdate) | X | One material instance per extra camera. |
| C8 | `HeatHaze.ForCamera = new HeatHaze[2]` (static) | `.cctor` | One heat-haze instance per camera. | CONFIRMED (array alloc) | K | - |
| C9 | `Blender.stackP1/stackP2`, `stateP1/stateP2`, `addStateTimeP1/P2`, `AddStateP1/P2`, `BlendP1State`/`BlendP2State` (0x20478F0/0x2047FB0), `AddState(int playerId, ...)` (0x2046C50), `RemoveBlendState(index, player)`, `ReadBlenderState`/`WriteBlenderState`; `BlenderData.statesP1/P2`; `BlenderColorReference`/`BlenderFloatReference.GetValue(blendID)` | - | Lighting, colour-grade and weather "blend" stacks, one per camera/player. About 30 callers push to both P1 and P2 (EnemyManager red moon, cinematics, GreedQueen, HermesDock, PersephoneCage, SetDuatActivation and others). Network catch-up writes only `stackP1` (`WriteBlenderState`). | CONFIRMED (field refs) | S | For online N, each peer needs only its local stack (P1 on the client already). For local N it needs N stacks. |
| C10 | `AmbientManager._weightsP1/_weightsP2`, `_p1WeightUpdated/_p2...`; `AmbientRegion._weightP1/_weightP2`, `GetWeight(int cameraId)` (0x1971F70) | - | Ambient audio weights per camera. | CONFIRMED | S | Local N only. |
| C11 | `CinematicManager.p1BlendFaderWeights/p2...`, `CinematicSequence_CrownLoss.p1CaveFader/p2CaveFader` | - | Cinematic fades per camera. | CONFIRMED (field refs) / INFERRED for the crown-loss pair | S | - |
| C12 | `MultiplayerCameraState {Inactive, Independent, Shared}` on `MainCamera._currentState`; `SplitscreenPositionModifier`, `Payable.repositionInSplitScreen`, `CurrencyBag.firstBagPosX/secondBagPosX`, `DividerInterface.Awake` (`IsSplitOrientationHorizontal`) | - | Shared vs independent camera state and UI repositioning for a 2-way split (horizontal or vertical). | CONFIRMED (enum; listener registration) | S | A 3-4 way layout needs new positions. |
| C13 | `AudioEmitter.TransposeAudioPosition` | 0x1BFE210 | Reads playerOne's and playerTwo's positions and compares two distances to move a sound source for the single listener. | CONFIRMED (field refs, one distance compare); INFERRED: "nearest of the two" | S | For online N, the local player only. |
| C14 | `CameraMarshaller.SetTargetForAllPlayers`, `ResetTargetForAllPlayers` (0x22982E0), `ShakeForAllPlayers` (0x2298DF0); `ChariotAnimationHelper.OnAnimShake`, `PegasusAnimationHelper.OnAnimShake`; `CaveCollapseSequence+<CollapseSequence>d__12` | - | `for (i = 0; i < 2; i++)` over players and cameras (`GetPlayer(i)` / `GetCameraForPlayerID(i)`). | CONFIRMED (`CheckGreaterOrEqual i, 2` exits the loop) | K per site | A3 does not fix these: the bound is a literal 2 in each method. `Payable.RefreshIndicatorPositions` has a similar `> 1` bound. |

## D. Input (Rewired) and local join flow

| # | Site | RVA | What it does | Status | Class | Notes for N |
|---|---|---|---|---|---|---|
| D1 | `Game.Init` | 0x1AE2F80 | `ReInput.players.GetPlayer(0)` (primary) and `GetPlayer(1)`, stored in `_secondRewired`. | CONFIRMED (ISIL) | S | One extra Rewired slot is hardcoded. |
| D2 | `Game._secondaryControllable`, `Game.SendSecondaryInputTo(IControllable)` (0x1AE75A0), `Game.Update` (0x1AEA7D0), `Game.IsPlayerControllable` (0x1AE3A60: `playerId == 1` / `!= 0`), `Game.ShortTap` (0x1AE7CB0) | - | A single secondary input route: Rewired player 1 drives one `IControllable`. 11 callers re-route it (teleporters, boats, `BombablePortal`, `SerpentLevelTrojanHorse`, `Menu.HandleCoopToggle`, `Player.SetupAsPlayer`, `Game.ResetInput`). | CONFIRMED | S | Needs an array of (Rewired player, controllable) pairs. Each caller re-targets "the secondary" and must name a slot. |
| D3 | Rewired player count | serialized | `Rewired.InputManager` data in the scene/prefab. | INFERRED (not visible statically) | X | If it holds only 2 players (plus System), a 3rd `GetPlayer(2)` returns null. Read the asset or probe at runtime. |
| D4 | `InactiveInputDetector.Update` | 0x1B8FDA0 | Watches `ReInput.controllers.Joysticks` for a joystick not owned by Rewired player 0 with recent axis input, then calls `Game.TriggerCoopPrompt` (the "player 2 wants to join" prompt). Also checks `Menu.CoopAllowed`, `IsOnline` and `ChallengeData.Current`. | CONFIRMED (calls) | S | Join for P3+ needs "not owned by players 0..k". |
| D5 | `InactiveInputDetector.PostCoopPrompt` / `PostCoopEndPrompt` / `OnControllerDisconnected` | 0x1B8F960 / 0x1B8F4A0 / 0x1B8F2A0 | Assign or release the detected joystick between Rewired players 0 and 1. A disconnect calls `TriggerCoopEndPrompt`. | CONFIRMED (calls `GetPlayer(0/1)`, `Menu.HandleCoopToggle`) | S | - |
| D6 | `Menu.HandleCoopToggle(bool)` | 0x1C9EB90 | Local coop on: move `playerTwo` to P1's position, `SendSecondaryInputTo(playerTwo)`, `StartSplitCameras`, `PlayfabAnalytics.EventCoopStarted`. Off: `playerTwo.CancelTransaction`/`DropFloatingCurrency`/`DumpPassenger`, `Payable.Deselect(playerTwo)`, `SendSecondaryInputTo(null)`, `CheckCrownsAfterCoop`, `StartMergeCameras`. | CONFIRMED (ISIL) | S | Join/leave per slot. |
| D7 | `Game.TriggerCoopPrompt` / `TriggerCoopEndPrompt` / `_AskCoopPrompt` / `_AskCoopEndPrompt`; `Menu.ShowCoopPrompt` / `ShowCoopEndPrompt` / `ShowTwoPlayersRequiredPrompt` / `TwoPlayersRequiredPrompt`; `Menu.coopAllowed`, `splitScreenCoopButton`, `coopSwapPlayers`; `Texts.menuCoop*`, `menuTwoPlayersRequired` | 0x1AE9E00 / 0x1AE9C90 | Yes/no prompts for one joiner; a "two players required" gate for co-op challenges. | CONFIRMED (calls) | S + X | New wording or prompts for "player k". |
| D8 | `Loader._rewiredP2`, `loaderPlayerP1/P2`, `allowP1Randomize/allowP2Randomize`, `P1CoopXPos`/`P1SingleplayerXPos`, `ShowProgress` (0x1C681C0), `UpdatePlayerAvatars` (0x1C689F0) | - | The loading screen shows one or two monarch avatars and lets each reroll their look. | CONFIRMED (field refs; `GetPlayer(0/1)`) | S + X | - |
| D9 | `TouchControls._touchHandlerPlayer1/2`, `_coopRectPlayer1/2`, `UpdateCoopTouchHandlers` (0x207B480); `TouchPlayerHandler` `PlayerId == 0/1` | - | Tablet two-player touch halves. | CONFIRMED | n/a | Mobile only; ignore on PC. |
| D10 | `RulerAbility.UpdateControllerInput` | - | `ReInput.players.GetPlayer(0)` plus an indexed `GetPlayer(...)`. | CONFIRMED (calls) | A | The index source was not decoded. |
| D11 | `Menu.GetActiveButtonDown`, `EitherControllerMoved`, `SetActivePlayer`, `ToggleMenuInputLayout` | - | Menu input from Rewired players 0 and 1 ("either controller"). | CONFIRMED (`GetPlayer(0)` x6, `GetPlayer(1)` x3 in Menu) | S | - |

## E. HUD and per-player UI on world objects

| # | Site | RVA | What it does | Status | Class | Notes for N |
|---|---|---|---|---|---|---|
| E1 | `CurrencyBagHandler._currentPlayerBags = new CurrencyBag[2]`; `_regularBags`, `_hermesBags`, `_BigEgyptsBags`, `_eggBaskets` (serialized arrays); `OnCamerasSplit` (0x19CD150) | - | One coin bag per player on screen; layout constants `COIN_BAG_SPLIT_HORI_HEIGHT_TOP/BOTTOM`. | CONFIRMED (alloc + field) | K + X | For online N, the local bag only. For local N, bag prefabs per slot. |
| E2 | `Payable`: `_highlightObjectsP1/P2`, `_coinIndicatorsP1/P2`, `selectedByP1/P2`, `playerOneSubscriped/playerTwoSubscriped`, `_currencyIndicatorHeight = new float[2]`, `coopIndicatorOffset`; `Select` (0x1D7A800), `Deselect` (0x1D74210), `AddCurrencyIndicators` (0x1D72940), `FindHighlightObjects` (0x1D748C0), `GetIndicatorOffset` (0x1D77190), `GetIndicatorTransform`, `RepositionCurrencyIndicators`, `ForceReselectPlayers` (0x1D760F0), `<FadeSelection>d__104` | - | Every payable (about 40 subclasses) keeps two selection states and two coin-indicator rows. All branch `playerId == 0` vs `!= 0`. | CONFIRMED (ISIL compares in Select: `player.playerId != 0` x5) | S | The central per-player UI cost. Options: map remote players onto the P2 row (on the host P3 and P2 would then share it), or add a per-player dictionary. On an online client only the local player's row is drawn. |
| E3 | `PayableUpgrade.spawnedLockIndicatorP1/P2`, `OnSelect` (0x1DA5EC0) / `OnDeselect`; `PayableComponent.OnSelect` (`playerId <= 0`); `PayableBorderBanner.OnPayHandler`; `PayablePlayer.Pay`; `CurrencyIndicator.Init(payable, playerId, index)` | - | Same P1/P2 split in subclasses. | CONFIRMED | S | - |
| E4 | `Hermit.Update`/`ShouldHalt`/`<Halt>` read `selectedByP1`/`selectedByP2`; `Hermit.SetPlayer` (0x1B83BD0, `playerId != 0`) | - | Hermit reacts to either player's selection. | CONFIRMED | S | - |
| E5 | `BoatSailPosition.p1Hint/p2Hint`, `CanPay` (0x2278500), `Pay`, `<HintRoutine>`, `<BoatSailRoutine>` | - | The boat departure needs each active player aboard (P1, plus P2 when `IsP2Active`). | CONFIRMED (field refs + IsP2Active) | S | For N, "all active players aboard" is a gameplay rule decision. |
| E6 | `FlagUnitFormationShower.SetPlayerSubscription`, `InfoText.SetPosition`/`Update`, `PillarOfTheDead.IsLocalPlayerInPageRange`, `Menu.SetRemoteUserPanel(local, remote)` (0x1CA8180) | - | UI tied to playerOne/playerTwo or to one remote name. | CONFIRMED (refs) | S | `SetRemoteUserPanel` has a single remote slot (NETCODE §10). |

## F. Save data, appearance, challenges, stats and achievements

| # | Site | RVA | What it does | Status | Class | Notes for N |
|---|---|---|---|---|---|---|
| F1 | `CampaignSaveData.currencyP1/currencyP2`, `crownedP1/crownedP2` (inside the carry-forward record), `player1Appearance/player2Appearance`, `player1SelectedAppearance/player2SelectedAppearance`, `challengeRankP2`, `dogStatus`/`dog2Status` (`get_dogs` 0x1F25C00 allocates `DogStatus[2]`) | fields | The campaign save keeps exactly two players' carried currency, crowns, looks and dogs. | CONFIRMED (fields; `DogStatus[2]` alloc) | S | For a mod: keep P3+ data in our own side file keyed by slot. The vanilla save keeps P1/P2, so the format stays compatible. |
| F2 | `CampaignSaveData.ApplyToScene` (0x1F161D0), `ApplyAppearance(Player p1, Player p2, ...)` (0x1F0D690), `ApplyStartPosition(Player p1, Player p2, ...)`, `UpdatePlayerAppearancesAndReign(int playerId)` (0x1F228D0), `PopulateCarryForward` (0x1F192C0), `SetPlayerAppearance` (`playerId == 0`), `SpawnNearP1<T>` (used by `TryApplyDog`, `TryApplyHermit`, `SpawnCarryForwardUnits`) | - | Restore and capture take two explicit players. Carry-forward units spawn near P1. | CONFIRMED (signatures + field refs) | S | Hook after `ApplyToScene` to place P3+. |
| F3 | `RandomizePlayerOneAppearance` / `RandomizePlayerTwoAppearance` (callers: `BiomeSelect.MoveScreenVertical`, `GlobalSaveData.CreateChallengeSaveData`, `Loader`, `UNetRouter.RecvP2ApperanceReroll`, `DebugTools`, `ProgramDirector._Run`) | - | Two appearance slots. | CONFIRMED (calls) | S | - |
| F4 | `UNetRouter.SendPlayerData` (0x1D540A0) allocates `PlayerAppearance[2]`; `NetworkBigBoss.p1Model/p2Model`, `HandleRecvPlayerData` (0x1D0C5D0, `model.playerId == 0`); `SendP2SelectSkin` (0x1D53F90) / `RequestP2ApperanceReroll` (0x1D53090) | - | Appearance sync sends both players' looks as a 2-array. | CONFIRMED (alloc; compare) | S | Wire format change, or our own message for P3+. |
| F5 | `Stats.Increment(Stat p1Stat, Stat p2Stat, int playerId)` (0x1FF20C0) and `SetStat(Stat, Stat, float, int)` (0x1FF47D0) | - | Credits `p1Stat` when `playerId == kingdom.playerOne.playerId` (reads +0x2A4), else `p2Stat`. 12 + 2 callers (walls, shops, shields, borders, wharf, items, wolf steed ability, boat, cliff portal). `Stat` has 19 `P1_*` and 28 `P2_*` members plus `CurrentHermitP1/P2`, `ChallengeRankP1`, `SailedAwayTimesCoop`. | CONFIRMED (disasm compare of playerId vs playerOne.playerId) | A | P3+ are credited to the P2 stats by default. INFERRED: an online client's own monarch is P2, so the client already earns through the P2 stats. That path would carry over to P3+ clients. Decide whether P3+ count toward the host's P2 stats. |
| F6 | Achievements: `AchievementManager.achievements[]` → `Achievement.requirements : List<AchievementRequirement{Stat stat, StatComparison, float val}>` | - | Achievements are stat thresholds, so their P1/P2-ness comes from F5. | CONFIRMED (field shapes) | none beyond F5 | `AchievementManager` also reads `HasClientCaughtUp` (2 methods), INFERRED to forward unlocks to the client. |
| F7 | `ChallengeData.p1DefaultSteed/p2DefaultSteed : SteedType[]`, `GetChallengeDefaultSteed(int player, int biome)` (0x2449610, `player != 0`); `bronze/silver/goldTierConditionsMultiplayerP1/P2`, `cursedTierConditionsMultiplayer`; `ChallengeRankData.multiplayerRankP1/P2`; `ChallengeHolder.crownMaterialP1/P2`; `ChallengeManager.PerformRankUp(int player)` (0x244EA30), `UpdateHighestChallengeRank`, `GetHighestRankForChallenge`; `ChallengeRankUpMessage(rankP1, rankP2)` | - | Co-op challenges define rewards, steeds and ranks for exactly P1 and P2. | CONFIRMED (fields, compares, message ctor) | S + X | The challenge data assets have no P3 entries. Reuse P2's. |
| F8 | `TimePlayedTracker.GameplayMode {SinglePlayer, LocalCoop, OnlineCoop}`, `GetGameplayMode` (0x2071F90) | - | Play-time category. | CONFIRMED (enum; IsP2Playing call) | none | Cosmetic. |
| F9 | `PlayfabAnalytics.EventCoopStarted` (0x1DF5D50), `EventChallengeStarted` | - | Analytics "coop" flag. | CONFIRMED (calls) | none | Leave as is. |

## G. Steeds, dogs, abilities and items

| # | Site | RVA | What it does | Status | Class | Notes for N |
|---|---|---|---|---|---|---|
| G1 | `SteedX.GetPrefabPath(SteedType)` | 0x201CAA0 | Returns `Prefabs/Steeds/<name> P1` or `... P2` (Warhorse, Wolf, Griffin, Stag, Kelpie, Reindeer_norselands, Horse Regular). | CONFIRMED (string literals) | X | There are no P3+ steed prefabs. Clone the P2 prefab at runtime, with a tint or as-is. |
| G2 | Net ids per steed: `P1DefaultHorseID 923` / `P2DefaultHorseID 924`, `SteedP1WarhorseID 915` / `SteedP2WarhorseID 963`, wolf, griffin, stag pairs; `DogID1 922` / `DogID2 964` | consts | Fixed net ids exist only for two owners. | CONFIRMED (NETCODE §5) | S | New id range for P3+ (NETCODE §11). |
| G3 | `Steed.SetMode(SteedMode, Player rider)` (0x2025E40): `rider.playerId == 0/1`, calls `IsP2Playing`; `Steed.Stable` (0x2028530): selects/deselects for `[kingdom+80]` (P1) and `playerTwo` | - | Stable/claim UI and mode handling per rider. | CONFIRMED | S | Steed ownership itself is per `Player._steed` (scales). |
| G4 | `Farmhouse+<SteedGathering>`, `StagSpawnerHelper.HandleOnP2JoinLeave`, `DogSpawn.OnTriggerEnter2D` (playerTwo), `Dog.UpdateTargetPlayer` (0x1A2F550, playerOne), `Lurker`/`Troll` `PickupDog` (playerOne) | - | Spawning a second steed or dog for P2; the dog follows P1 or the nearest crowned player. | CONFIRMED (refs) | S | - |
| G5 | `RulerAbility.playerOneAbilityNetID/playerTwoAbilityNetID` (and the Alfred, Gebel, Miriam, Zangetsu, ItemBased variants); `HeimdalItem.GetRpcId(int playerId)` (0x1F26FD0), `LokiStaff.GetRpcId` (0x1F2CEC0), both `playerId != 0`; `ItemBasedRulerAbility.OnP2JoinLeave` | - | Ruler and item abilities have two fixed net ids, chosen by `playerId != 0`. | CONFIRMED (compares; fields) | S | Fixed ids 950-979 (NETCODE §5) need a P3+ scheme. |
| G6 | `TeleporterExit`: `Kingdom.teleExitP1/teleExitP2`, `Initialize` (0x2030800), `SetPlayer` (0x2032840), `DoTeleport`, `FadeOutAndDestroy`, `OnDestroy` | - | One teleporter exit slot per player. | CONFIRMED | S | - |

## H. Level and boss scripts that name playerOne/playerTwo

All CONFIRMED by ISIL field references (Appendix B). Each handles "P1, and P2 if present", so P3+ would be ignored, not broken: they are left out of cut-scenes, are not teleported, and so on. Class S, one site at a time. Highest impact:
- **Island transitions:** `Boat.SailAway` (0x2059270), `BoatSailPosition`, `LevelTransitionPositionOverride.OnGameStartHandler`, `WreckPlaceholder.MovePlayer`, `IntroSequence+<IntroEnding>`, `Game.AbortIntroAndTutorial` (0x1AE1360), `Game.StartRemoteGame`.
  - Players not moved here would be left on the old island.
- **Caves and portals:** `CliffPortalState.ExitCave` / `DetonatingState` / `TraversalState`, `BombablePortal+<IntoCaveRoutine>` / `<DropStones>`, `CaveHelper.get_CurrentlyBombingPortal`.
- **Bosses and set pieces:** `GreedQueen._cachedP1/_cachedP2` / `OnAnimAttack` / `<AttackRoutine>`, `HermesDock` (P1/P2 shade purge), `PersephoneCage`, `SerpentLevelTrojanHorse.otherPlayer`, `TimeStatue+<FallingDebrisRoutine>`, `PlayerGreedRockSpawner+<FallingRocksRoutine>`, `Apesh.PlayerHasFlailOfAnubis`, `OsirisIsisAltar+<CheckOsirisCargo>`, `SphinxPuzzleController.TryRecoverMissingCargo`, `PillarOfTheDead`, `IdolCollector.OnBuilt`, `HephaestusForge.OnBuilt`, `BunnyStatue.PurgeEggsFromIsland`, `EgyptHeraldCharacter`, `Statue.Pay`, `PayableTree.Pay`, `PayableUpgrade.Pay`.
- **Spawn helpers:** `BoarSpawnGroup.playerRefs = new Player[2]` (`.ctor`, CONFIRMED alloc).
- **Damage:** `Damageable.IsDamagedBy` (0x19D5730; checks `playerOne`, `playerTwo` and `playerId != 0`).

## I. Network layer (from NETCODE §10 and WORLD-STATE; tags carried over)

| # | Site | RVA | What it does | Status | Class |
|---|---|---|---|---|---|
| I1 | `SteamPlatformManager.CreateLobby` → `SteamMatchmaking.CreateLobby(FriendsOnly, 2)` | 0x1FF8AF0 | **Lobby max members = 2.** | CONFIRMED (`mov edx,2`) | K |
| I2 | `UNetRouter.Server_HandleOnConnect`: `host_hasClientConnected` → `RejectClient(1)` "attempted to join a full game" | 0x1D55AD0 | Second joiner is refused. | CONFIRMED | S |
| I3 | `UNetRouter.connection` (single `INetworkConnection`), `host_hasClientConnected`, `host_hasClientCaughtUp`, one catch-up and world-sync routine; `SteamNetworkConnection._targetID` drops other senders | fields / 0x1D3D320 | One peer. | CONFIRMED | S |
| I4 | `NetworkBigBoss.get_IsClientPresent` (115 callers) / `get_HasClientCaughtUp` (254 callers) | 0x1D0F250 / - | Single bools meaning "the client". Callers use them for "is anyone to send to" (send gating, `PositionSync`, `Pool` spawn sync) and "is P2 there" (`IsP2Active`, menus). | CONFIRMED (counts from Appendix-A-style scan) | A (one getter each), with caveats: "caught up" must mean "every client caught up" for gating sends. A late joiner still catching up needs its own per-connection queue (NETCODE §11). |
| I5 | Net-id ranges: host < 15000, client >= 15000 (`IsHostNetId` 0x1D13B00) | - | Two id owners. | CONFIRMED | S |
| I6 | `NetworkBigBoss.Server_OnClientConnected` / `Server_OnClientDisconnected` act on `kingdom.playerTwo` | 0x1D0D750 / 0x1D0DC70 | Join/leave are hardwired to P2. Leave also runs `Wallet.TransferImportantCurrencies` (0x211CA60: P2's important currencies go to P1 or are dropped, per `CurrencyOnClientDisconnectHandling`) through `OnP2JoinLeave`. | CONFIRMED | S |
| I7 | `StaticPostbox.Codes.KINGDOM_SPAWNP2 = 1003`, `Kingdom.RecvSpawnP2` (0x1BD0A30) | - | Spawn message for P2 only. | CONFIRMED (const; RecvSpawnP2 name) | S |

## Strategy notes (what the table implies, not a plan)

- **Two kinds of site.**
  - **Accessor sites (class A):** A3, A9, A10, B1, C3, F5 and I4. Hook these first: one detour each. Callers that pass a variable player index follow; callers with literal indices or fixed `< 2` loops (C14) do not.
  - **Branch sites (class S):** 83 methods compare `playerId` with 0 or 1 (Appendix C), and 86 read `playerTwo` or another P2 slot by name (Appendix B) (Appendices B and C).
    - Many are already "P2 or later" (`!= 0`), so they work for P3+ wherever "behave like P2" is acceptable: payable selection rows, `AssumeControl`, item net ids (with a fix for the id clash).
    - The rest are `== 1` or read `playerTwo` by name. Those leave P3+ out of transitions, cut-scenes, crowns and join/leave.
- **Option: a slot remap for online N.**
  - Each client keeps the vanilla layout: local = P2 on the client, host = P1. It sees one or more extra remote monarchs as plain `Player` objects outside `playerOne`/`playerTwo`, so most client-side two-player code keeps working.
  - The host is the hard side. It has N-1 remote monarchs but only one `playerTwo` slot. Sites in sections B, E, H and I need real generalization there.
  - INFERRED: this is likely the smaller path to online 3-4 players. It confines the changes to the host's world rules plus the network layer.
- **Local 3-4 split-screen** adds all of sections C and D, including class X work (cameras, game textures, composite shader, bag and indicator layout, Rewired players).

## Not determined statically

- The Rewired player count in the serialized `InputManager` (D3).
- The length of `CameraMarshaller.cameraRefs` and the camera objects in the scene (C1); INFERRED to be 2.
- The composite shader's math for `_GameTexture`/`_GameTexture2`, `_DrawSecond`, `_HorizontalSplit` and `_SkytoSkyCoop` (C6). It lives in a shader asset that was not read.
- Whether P2-suffixed prefabs exist for every steed type: P1 paths exist only for Warhorse, Wolf and Griffin; the others have P2 only (G1). Also the contents of the `ChallengeData` P1/P2 arrays (F7).
- Whether online play can ever reach `StartSplitCameras` (summary point 3).

## Coverage and blind spots

- **What the scans cover.** ISIL of all three game assemblies. Plus direct call targets in the disassembly, which includes the methods over 32 KB that have no ISIL: `ProgramDirector+<_Run>d__30.MoveNext` calls `IsClientPresent`, `HasClientCaughtUp`, `Menu.HandleCoopToggle` and both `Randomize*Appearance`; `Farmer+<Behaviour>d__105` calls `HasClientCaughtUp`. Field reads inside those large methods (for example `playerTwo`) are **not** covered, because they appear only as raw offsets.
- **Field reads through raw offsets are missed by name scans.** Example: `Steed.Stable` reads P1 as `[kingdom+80h]`. Both the `playerOne` and `playerTwo` counts are therefore lower bounds: `Steed.Stable` shows raw-offset reads next to named ones.
- **Calls through delegates, interfaces and virtuals are not in Appendix A.**
- **`playerId` compares** were matched only where ISIL names the operand (`.playerId`, the `playerId`/`id`/`cameraId` parameter). A compare against a temp loaded from `+0x2A4` without a name is missed.
- **The Rewired assembly** (obfuscated) and Rewired's demo scripts inside Assembly-CSharp (e.g. `EightPlayersExample`, `PressStartToJoinExample`) were excluded. They are library code, not game assumptions.

## Appendix A: callers of the two-player accessors

Direct calls found in the disassembly (named by Cpp2IL or by usym), deduplicated per method. This is a lower bound: calls through delegates, interfaces or virtuals are not counted.

- `Managers.get_IsP2Active` (0x1C91290), 37 methods: Apesh.PlayerHasFlailOfAnubis, Archer.RecvCameraFocusRequest, Beggar.RecvCameraFocusRequest, Berserker.RecvCameraFocusRequest, Boar.RecvCameraFocusRequest, Boat.SailAway, BoatSailPosition+_BoatSailRoutine_d__18.MoveNext, BoatSailPosition+_HintRoutine_d__16.MoveNext, BoatSailPosition.CanPay, CampaignSaveData.ApplyAppearance, CampaignSaveData.ApplyStartPosition, ChallengeMenu+_ShowDetailsRoutine_d__76.MoveNext, ChallengeMenu.UpdateDetailButtons, ChangeItemOfPowerShop.CanPay, ChangeRulerShop.CanPay, DebugTools.GetPlayersInvunerable, DebugTools.OnButtonNextAvailableRuler, Enemy.HandleCrownLoss, Farmer.RecvCameraFocusRequest, JavelinThrower.RecvCameraFocusRequest, Knight.RecvCameraFocusRequest, LevelTransitionPositionOverride.OnGameStartHandler, Loader+__ShowPlayer_d__99.MoveNext, Loader.ShowProgress, Loader.UpdatePlayerAvatars, MiriamRulerAbility.OnEnable, PayableUpgrade.Pay, PillarOfTheDead.IsLocalPlayerInPageRange, Player.LoseCrown, Player.RecvCrowned, Player.Start, PlayerGreedRockSpawner+_FallingRocksRoutine_d__17.MoveNext, Statue.Pay, TimeStatue+_FallingDebrisRoutine_d__37.MoveNext, Wallet.OnLevelLoadedHandler, WarriorPeasant.RecvCameraFocusRequest, Worker.RecvCameraFocusRequest

- `Managers.get_IsP2Playing` (0x1C91380), 3 methods: Steed.SetMode, TimePlayedTracker.TimePlayedTracker+GameplayMode GetGameplayMode, Wallet.UpdateCurrencyStats

- `Kingdom.GetPlayer(int)` (0x1BC5BC0), 35 methods: AmbientRegion.GetWeight, Archer.RecvControllerRequest, Beggar.RecvControllerRequest, Berserker.RecvControllerRequest, Boar.RecvControllerRequest, Bomb.IsPlayerPresent, Bomb.NumPlayersinFront, Bomb.UpdateState, BombablePortal+_DropStones_d__55.MoveNext, BombablePortal+_IntoCaveRoutine_d__63.MoveNext, CameraMarshaller.ResetTargetForAllPlayers, CameraMarshaller.ShakeForAllPlayers, ChariotAnimationHelper.OnAnimShake, CrownStealer.ShouldRetreat, DebugTools.GetPlayersInvunerable, DebugTools.OnButtonGiveItemOfPower, DebugTools.OnButtonInvulnerableRulers, DebugTools.OnButtonNextItemOfPower, Enemy.RecvControllerRequest, Farmer.RecvControllerRequest, Game+_SaveGameWithFailurePromptRoutine_d__126.MoveNext, HeatHaze.CalculateSpeedScale, HermesDock.TrySpawnMissingShades, Hermit+_DelayedMount_d__72.MoveNext, Hermit.RecvHermitRide, InfoText.SetPosition, JavelinThrower.RecvControllerRequest, Knight.RecvControllerRequest, Payable.RecvTransactionStarted, Payable.RefreshIndicatorPositions, PegasusAnimationHelper.OnAnimShake, SerpentLevelTrojanHorse+_OnPlayerInsideRoutine_d__52.MoveNext, SerpentLevelTrojanHorse.ReceivePlayerEnteredCall, WarriorPeasant.RecvControllerRequest, Worker.RecvControllerRequest

- `CameraMarshaller.GetCameraForPlayerID` (0x2296BA0), 20 methods: CameraMarshaller.ResetTargetForAllPlayers, CameraMarshaller.SetTargetForAllPlayers, CameraMarshaller.ShakeForAllPlayers, ChargeFlySteedAbility+_FlyRoutine_d__11.MoveNext, ChariotAnimationHelper.OnAnimShake, CloudController.SetRandomPosition, CloudController.UpdateClouds, DebugTools.OnButtonControlLastSpawn, DebugTools.ReleaseLastControlledUnit, Director.RecvCameraTargetOverride, Enemy.RecvCameraFocusRequest, LokiStaff.ResetCamera, LokiStaff.TakeControlOfUnit, ParallaxPosition.GetParallaxPositionForPlayer, PegasusAnimationHelper.OnAnimShake, Player+_PickupCrown_d__268.MoveNext, Player.LoseCrown, Player.SetupAsPlayer, Telescope+_ScopeRoutine_d__7.MoveNext, ThunderstormController.GetSpawnXPosition

- `Game.SendSecondaryInputTo` (0x1AE75A0), 11 methods: Boat.SailAway, BombablePortal+_IntoCaveRoutine_d__63.MoveNext, Game+_SaveGameWithFailurePromptRoutine_d__126.MoveNext, Game+__AskCoopEndPrompt_d__132.MoveNext, Game.ResetInput, Menu.HandleCoopToggle, Player.SetupAsPlayer, SerpentLevelTrojanHorse+_OnPlayerInsideRoutine_d__52.MoveNext, TeleporterExit.AbortTeleport, TeleporterExit.DoTeleport, TeleporterExit.SetPlayer

- `Kingdom.GetGhost(bool)` (0x1BC3950), 2 methods: GhostHintObjectText+_TryRegisterWithGhost_d__19.MoveNext, GhostHintTrigger+_Behaviour_d__16.MoveNext

- `Game.P2StateChanged` (0x1AE4970), 3 methods: Menu.HandleCoopToggle, NetworkBigBoss.Server_OnClientCaughtUp, NetworkBigBoss.Server_OnClientDisconnected

- `Stats.Increment(Stat p1, Stat p2, int)` (0x1FF20C0), 12 methods: Boat.SailAway, CliffPortalState.ChangeState, ItemOfPower.IncrementPerItemUsedStat, ItemOfPower.TriggerItemAbility, PayableBorder.Pay, PayableShield.Pay, PayableShop.Pay, PayableUpgrade.Pay, TimeStatue.Pay, Wall.HandleOnPayableUpgrade, Wharf.Pay, WolfAttackSteedAbility.OnEnemyKilledHandler

- `Stats.SetStat(Stat p1, Stat p2, float, int)` (0x1FF47D0), 2 methods: Hermit.Dismount, ItemOfPower.OnEnable

- `Kingdom.CheckCrownsAfterCoop` (0x1BBC7F0), 3 methods: Kingdom.CheckCrownsAtLaunch, Menu.HandleCoopToggle, NetworkBigBoss.Server_OnClientDisconnected

- `Blender.AddState(int playerId, ...)`, 4 methods: BataAnubisBlendActivation.FadeIn, BunnyStatue.OnLevelLoadedHandler, OneShotBlendEffectHelper.FadeIn, PersephoneCage.OnLevelLoadedHandler


## Appendix B: methods that read a P2 slot by name

Methods whose ISIL reads `Kingdom.playerTwo`, `droppedP2Crown`, `teleExitP2` or `playerTwoGhost` (DebugTools and Rewired excluded). Grouped by type.

- AnubisWarriorEnemy+_DespawnRoutine_d__96: MoveNext
- Apesh: PlayerHasFlailOfAnubis
- AudioEmitter: TransposeAudioPosition
- Blender: ShouldLightsBeOn
- Boat: SailAway
- BoatSailPosition: CanPay, Pay
- BoatSailPosition+_BoatSailRoutine_d__18: MoveNext
- BoatSailPosition+_HintRoutine_d__16: MoveNext
- BombablePortal+_DropStones_d__55: MoveNext
- BombablePortal+_IntoCaveRoutine_d__63: MoveNext
- BunnyStatue: PurgeEggsFromIsland
- CampaignSaveData: ApplyToScene, PopulateCarryForward, UpdatePlayerAppearancesAndReign
- CliffPortalState: DetonatingState, ExitCave, TraversalState
- Crown: OnDisable
- CrownStealer+_DespawnRoutine_d__88: MoveNext
- Damageable: IsDamagedBy
- Director: RecvCameraTargetOverride
- DogSpawn: OnTriggerEnter2D
- EgyptHeraldCharacter: OnDisable, OnEnable
- Enemy: HandleCrownLoss
- Farmhouse+_SteedGathering_d__28: MoveNext
- FlagUnitFormationShower: SetPlayerSubscription
- Game: AbortIntroAndTutorial, StartRemoteGame, TryShowMenu
- Ghost: DeserializeFromData, RegisterWithKingdom, SetCoinDropRestriction
- GhostHintObjectText+_TryRegisterWithGhost_d__19: MoveNext
- GhostHintTrigger: IsPlayerCloseEnough
- GreedKnight+_DespawnRoutine_d__68: MoveNext
- GreedQueen+_AttackRoutine_d__58: MoveNext
- HephaestusForge: OnBuilt
- HermesDock: PurgeShadesFromBag, TryFixCorruptQuestState
- IdolCollector: OnBuilt
- IntroSequence+_IntroEnding_d__21: MoveNext
- ItemBasedRulerAbility: OnP2JoinLeave
- Kingdom: CheckCrownsAfterCoop, CheckCrownsAtLaunch, GetCrownsLeft, GetDroppedCrown, GetGhost, GetNearestDroppedCrown, GetPlayer, OnLevelLoaded, Persistent.IBehaviour.ApplyData, Persistent.IBehaviour.RetrieveData, SetupPlayerIDs, UpdatePlayerAvatars, UpdatePlayerIDs
- LevelTransitionPositionOverride: OnGameStartHandler
- Lurker+_DespawnRoutine_d__134: MoveNext
- Menu: HandleCoopToggle
- NetworkBigBoss: Client_OnDisconnected, Server_OnClientConnected, Server_OnClientDisconnected
- OsirisIsisAltar+_CheckOsirisCargo_d__9: MoveNext
- Payable: ForceReselectPlayers, OnDisable, RecvPay
- PayableTree: Pay
- PayableUpgrade: Pay
- PillarOfTheDead: IsLocalPlayerInPageRange
- PillarOfTheDead+_CheckLastPageOfDead_d__42: MoveNext
- Player: CleanUpPartialCrownPickup, LoseCrown, RecvCrowned
- Player+_PickupCrown_d__268: MoveNext
- PlayerGreedRockSpawner+_FallingRocksRoutine_d__17: MoveNext
- SphinxPuzzleController: TryRecoverMissingCargo
- Stats: SetStat
- Statue: Pay
- Steed: Stable
- TeleporterExit: FadeOutAndDestroy, Initialize, OnDestroy
- TimeStatue+_FallingDebrisRoutine_d__37: MoveNext
- Troll+_DespawnRoutine_d__128: MoveNext
- Wallet: TransferImportantCurrencies

Total: 86 methods in 55 types.

## Appendix C: methods that compare a player id with 0 or 1

From the ISIL compare scan (operand named `playerId`, `PlayerId`, `playerID`, `cameraId`, `player` or `id`). Rewired excluded; obvious false positives (`Bool`, `Generic`1`, `Embarkable`, `Hermit+State`) removed.

- AmbientManager.SetRegionWeight: `== 0`
- AmbientRegion.GetWeight: `== 0`
- AnubisWarriorEnemy.AssumeControl: `!= 0`
- Beggar.AssumeControl: `!= 0`
- Berserker.IUnitControllable.AssumeControl: `!= 0`
- Blender.AddState: `!= 0`
- Blender.FindState: `!= 0`
- Blender.RemoveBlendState: `== 0`, `== 1`
- Boar.IUnitControllable.AssumeControl: `!= 0`
- Boss.AssumeControl: `!= 0`
- CameraMarshaller.GetCamera: `>= 0`
- CameraMarshaller.GetCameraForPlayerID: `== 1`
- CampaignSaveData.CanUpgradeToRank: `!= 0`
- CampaignSaveData.SetPlayerAppearance: `== 0`
- CampaignSaveData.SetPlayerAppearance: `== 0`
- ChallengeData.GetChallengeDefaultSteed: `!= 0`
- ChallengeManager.GetHighestRankForChallenge: `!= 0`
- ChallengeManager.PerformRankUp: `== 0`
- ChallengeManager.UpdateHighestChallengeRank: `== 0`, `!= 0`
- Crown.AssignDroppedCrown: `== 0`
- CrownStealer.IUnitControllable.AssumeControl: `!= 0`
- Crusher.IUnitControllable.AssumeControl: `!= 0`
- CurrencyIndicator.Init: `!= 0`
- Damageable.IsDamagedBy: `!= 0`
- Farmer.IUnitControllable.AssumeControl: `!= 0`
- Game.IsPlayerControllable: `== 0`, `== 1`, `!= 0`
- Game.ShortTap: `== 0`
- HeimdalItem.GetRpcId: `!= 0`
- Hermit.SetPlayer: `!= 0`
- Kingdom.GetDroppedCrown: `== 0`, `== 1`
- Kingdom.GetPlayer: `!= 0`, `!= 1`
- KingdomRenderPipeline.GetCamType: `!= 0`
- KingdomRenderPipeline.GetLeafRustleMovement: `!= 0`
- KingdomRenderPipeline.GetTreeMovement: `!= 0`
- Knight.IUnitControllable.AssumeControl: `!= 0`
- LokiStaff.GetRpcId: `!= 0`
- LokiStaff.RevertToRuler: `!= 0`
- Lurker.AssumeControl: `!= 0`
- MainCamera.Awake: `== 0`
- MainCamera.SetRenderSize: `== 0`
- MainCamera.Start: `== 0`
- NetworkBigBoss.HandleRecvPlayerData: `== 0`
- Payable.AddCurrencyIndicators: `== 0`
- Payable.Deselect: `== 0`, `!= 0`
- Payable.FindHighlightObjects: `== 0`, `== 1`, `!= 0`
- Payable.ForceReselectPlayers: `!= 0`
- Payable.RepositionCurrencyIndicators: `!= 0`
- Payable.Select: `== 0`, `!= 0`
- Payable.GetIndicatorTransform: `!= 0`
- Payable.GetIndicatorOffset: `!= 0`
- Payable+_FadeSelection_d__104.MoveNext: `!= 0`
- PayableBorderBanner.OnPayHandler: `!= 0`
- PayableComponent.OnSelect: `<= 0`
- PayablePlayer.Pay: `!= 0`
- PayableUpgrade.OnDeselect: `== 0`, `== 1`
- PayableUpgrade.OnSelect: `== 0`
- Player.GetAppearance: `!= 0`
- Player.CanEquipCursedCrown: `!= 0`
- Player.CleanUpPartialCrownPickup: `== 0`, `== 1`
- Player.LoseCrown: `!= 0`
- Player.Persistent.IBehaviour.ApplyData: `== 0`, `!= 0`
- Player.RecolorPlayerWithContentDependencies: `== 1`
- Player.RecvCrowned: `!= 0`
- Player.SetupAsPlayer: `== 0`, `== 1`, `> 1`
- Player.SetupPlayerModel: `== 0`, `== 1`, `!= 0`
- Player.Start: `!= 0`
- Player.Update: `!= 0`, `!= 1`
- Player.UpdateActionState: `!= 0`
- Player.UpdateLocalPlayerModel: `== 0`
- Player+_PickupCrown_d__268.MoveNext: `== 0`, `== 1`
- PlayerCargoCarrier.Awake: `== 0`
- Squid.IUnitControllable.AssumeControl: `!= 0`
- Steed.SetMode: `== 0`, `== 1`, `!= 0`
- TeleporterExit.DoTeleport: `== 0`
- TeleporterExit.Initialize: `!= 0`
- TeleporterExit.SetPlayer: `== 0`
- TouchPlayerHandler.IsVerticalSwipeDown: `== 0`, `< 0`, `<= 0`, `<= 1`, `!= 0`, `!= 1`
- TouchPlayerHandler.IsVerticalSwipeUp: `== 0`, `< 0`, `<= 0`, `<= 1`, `!= 0`, `!= 1`
- TouchPlayerHandler.OnInputSourceUpdate: `!= 0`, `!= 1`
- TouchPlayerHandler.UpdateVisuals: `!= 0`, `!= 1`
- Troll.AssumeControl: `!= 0`
- WarriorPeasant.AssumeControl: `!= 0`
- Worker.IUnitControllable.AssumeControl: `!= 0`

Total: 83 methods.


## Verification

An adversarial re-check against `dump/cpp2il-isil-annotated`, `dump/ilspy-cs` and `dump/index`. Scans are listed with their patterns and blind spots. None of the CONFIRMED rows re-read below was refuted. Most changes are additions: the original appendices undercount.

### Re-read and holding

| Row | Re-check |
|---|---|
| A3 `Kingdom.GetPlayer` | ISIL: `playerId != 0` / `!= 1` arms. 1 returns `playerTwo` only after the `Managers` static flag or `NetworkBigBoss.get_IsOnline`. |
| A5 `Player.SetupAsPlayer` | ISIL: `id != -1`, `id > 1` -> `LogErrorFormat("Invalid player ID ... Expect 0 or 1 ...")`, then `this.playerId = id`; `id == 0` -> `SendInputTo`, else `SendSecondaryInputTo`; further `== 0`/`== 1` arms. |
| A9 `Managers.get_IsP2Active` | ISIL order: static flag, `IsOnline`, `IsClientPresent`, `HasWorldAuth`. |
| B2 `Enemy.HandleCrownLoss` | ISIL: `get_HasLost`; `!InMpChallenge && GetCrownsLeft() == 0`; `InMpChallenge && GetCrownsLeft() > 1` (else lose); `IsP2Active` then playerOne check. Matches (a)-(c). |
| C3 `CameraMarshaller.GetCameraForPlayerID` | ISIL: `playerID == 1` -> static flag or `HasWorldAuth` -> camera 1; else camera 0. |
| C5 no viewport split | The only viewport call in the game is `SetViewport` in `KingdomRenderPipeline.RenderHeatHaze`. |
| C14 fixed `< 2` loops | Confirmed in all six listed methods, including `ChariotAnimationHelper.OnAnimShake`/`PegasusAnimationHelper.OnAnimShake`, where the counter is a `Nullable<int>` compared with 2. |
| I1 lobby of 2 | `mov edx,2` before `SteamMatchmaking.CreateLobby`. No `SetLobbyMemberLimit` anywhere. |
| I2, I5 | `Server_HandleOnConnect` -> `RejectClient(1)`; `IsHostNetId` `cmp eax,3A98h`. |

### Downgraded / corrected

- **D10 `RulerAbility.UpdateControllerInput`: the index source is decoded now, and the class changes.** The method checks, in order:
  - `player.hasLocalAuthority` (+0x220) false: no controller.
  - `!HasWorldAuth` (online client): Rewired player 0.
  - otherwise: `ReInput.players.GetPlayer(player.playerId)` (+0x2A4).
  - So the game assumes **Rewired player index == game `playerId`** on the host and in local play. Remote monarchs on the host are skipped by the `hasLocalAuthority` check, so online N is unaffected. Local N needs Rewired players 0..N-1 (ties to D3).
  - The class is S for local only; nothing to do for online.
- **Appendix B is a substantial undercount.** It said so ("lower bound"), but the size of the gap was unknown; it is measured below.
- **Appendix C is an undercount for the same reason.** Details below.
- **C9 has more literal-2 loops than C14 lists.** Details below.

### Newly found (missed) assumptions

**1. Raw-offset `playerTwo` reads (Appendix B additions).**
- Scan: inside one method, the return value of `SingletonMonoBehaviour<Managers>.get_Inst` -> `[+0x58]` (`Managers.kingdom`, FieldOffset 0x58) -> `[+0x88]` (`Kingdom.playerTwo`, FieldOffset 0x88), traced through ISIL variables. Rewired and DebugTools are excluded.
- Result: 27 methods outside DebugTools. **25 of them never name `playerTwo` in ISIL** and are missing from Appendix B. Spot-checked bodies: `Portal`, `Payable.UpdateCurrency`, `Archer`, `Player.Start`, `UNetRouter.CatchupPlayers`, `EgyptHeraldCharacter.IsAnyPlayerWithinRange`, `Formation`.
- The 25 methods:
  - **Unit possession:** the `AssumeControl` of Archer, Beggar, Berserker, Farmer, JavelinThrower, Knight, WarriorPeasant and Worker. They read `playerTwo.wallet` (usym `Player::get_wallet`).
  - **Payables:**
    - `Payable.UpdateCurrency`: re-selects or deselects `playerTwo` after a price change.
    - `Payable.RecvPayState`.
    - `PayableBorderBanner.IsThisBorderBannerActive`.
    - `Portal.IsBBBActiveOnThisSide`: `playerTwo.IsFormationActive` / `GetFormationSide`.
    - `EgyptHeraldCharacter.IsBannerTakenOnThisSide`.
  - **Proximity and follow:**
    - `EgyptHeraldCharacter.IsAnyPlayerWithinRange`: reads only playerOne and playerTwo, despite the name.
    - `Formation.GetCurrentFollowTransform`: formations follow P1 or P2.
    - `Ghost.UpdateTrackedPlayer`.
  - **Join/leave and setup:**
    - `EgyptHeraldCharacter.HandlePlayerTwoJoinLeave`, `PlayerCargoCarrier.OnP2JoinLeaveHandler`, `Player.Start`, `Game.ResetInput`.
    - `CameraMarshaller.RefreshCamTarget(int camIndex)`.
    - `CampaignSaveData.ApplyCarryForward`.
    - `Crown.AssignDroppedCrown`.
  - **Network:** `Kingdom.RecvSpawnP2` and `UNetRouter.CatchupPlayers` (NETCODE Verification).
- Blind spot: this catches only the `Managers.Inst.kingdom` path. Reads through a cached `Kingdom` field or a parameter are still missed, as are methods over 32 KB with no ISIL. The real count is higher.
- Impact for online N: `Formation`, `Portal`/border-banner and the herald's "any player in range" checks are world rules on the host. P3+ would be invisible to them. Payable re-selection and `AssumeControl` wallet reads go straight to `playerTwo`. All are class S.

**2. Raw `+0x2A4` (`Player.playerId`) compares (Appendix C additions).** Scan: `Check* [vX +2A4], 0|1|2`.
- Base confirmed as a `Player`:
  - `CurrencyBag.SetPlayer`: `== 0`, `== 1` (via `CurrencyBag.get_player`).
  - `Kingdom.SetupPlayerIDs`: `0`, `1`.
  - `MiriamRulerAbility.OnEnable`: `== 1` (via `RulerAbility.get_player`).
  - `RulerAbility.ManageObjectOnNetworkUsingPlayerId`: `== -1`, `== 0`, `== 1`. It picks the P1 or P2 ability net ID, and no other arm is visible (NETCODE Verification). P3+ abilities likely get no net ID.
  - `RulerAbility.UpdateControllerInput`: `!= -1`, plus the index (D10).
  - `TeleporterExit.AbortTeleport`: `== 0` (base `TeleporterExit._player`, FieldOffset 0xB8).
- PLAUSIBLE: `Crown.SetCrownSprite` (`!= 0`) and `Enemy.HandleCrownLoss` (`!= 0`, `== 0`). The base comes from an ICF-folded getter at 0x181997830, which usym misnames, so the type is not proven.
  - If it is a `Player`, then `HandleCrownLoss` branches per player id on top of the crown-count rule in B2.

**3. More fixed `for (i = 0; i < 2; i++)` loops, over the P1/P2 Blender stacks (extends C9/C14).**
- Scan: any `Check{GreaterOrEqual,LessThan,...} v, 2` where `v` is passed to `Blender.*`, `GetPlayer`, `GetCamera*`, `AmbientRegion.GetWeight`, `GetDroppedCrown`, `Stats.*` or Rewired `GetPlayer`.
- Found:
  - `EnemyManager.StartDarkness`, `ClearDarkness`, `ClearRedMoon`, `EnemyManager+<StartRedMoon>d__122.MoveNext`
  - `BataAnubisBlendActivation.FadeIn`/`FadeOut`
  - `OneShotBlendEffectHelper.FadeIn`/`FadeOut`
  - `BunnyStatue.OnLevelLoadedHandler`, `PersephoneCage.OnLevelLoadedHandler`
  - `SetDuatActivation.FadeOut`
- Read in full: `StartDarkness` does `FindState(darkness, i)`, then `i == 0` -> `AddStateP1`, else `AddStateP2`.
- Class K per site. Local split only (stack index = camera). Online N is unaffected while each peer keeps its local stack at index 0.

**4. More per-camera arrays of 2 (extends C8).**
- Scan: `il2cpp_array_new(T[], 2)`.
- `CloudController..ctor`: `cachedPlayerCameraTransforms = Transform[2]` and `controllerRelativePosX = float[2]`. Used with `GetCameraForPlayerID`.
- `Stars.Awake`: `_particleSystems = ParticleSystem[2]`, with `GetCamera`.
- `DogSpawn.Awake` caps dog spawners at 2: "Added more than 2 dogspawners, this is bad!", `dogIndex` clamped to 1. This pairs with `DogID1`/`DogID2` (extends G4).
- Local split only, except `DogSpawn`, which matters for any N if each monarch should get a dog.
- Other length-2 allocations were screened and are not player-related: `UnitTypes[]` in Archer/Knight/Worker, `Catapult[]`, `KingdomDateTime[]`/weather in Director, `Vector3[]` in Shipyard, `PlayerPrefsX`, Haglet internals.

**5. Rewired `GetPlayer` sites missing from section D.**
- `GlideMovementSteedAbility.OnSetSteedMode`: variable index. INFERRED to be `rider.playerId`, the same pattern as D10.
- `BiomeSelect+<ReadInputRoutine>d__111`: `playerIdOverride` variable, plus a literal 0.
- `ChallengeMenu.Init`, `CursorSystem.Start` and `TwoPlayersRequiredPrompt.Init`: all literal 0.
- `MapTimelineMenu+<BaseShowRoutine>d__76` and `Engagement+<_Show>d__42`: argument not decoded.
- Only the glide ability matters for gameplay, and only in local N.

**6. Strings that point at single-P2 logic** (attributed with the file name):
- "Waiting for p2 to join.." and "Waiting for p2 to select apperance.." in `Game+<_Run>d__124.MoveNext`, next to `TwoPlayersRequiredPrompt` and `Loader`.
  - A single-joiner wait, probably for MP challenges and the loader avatar reroll (D7/D8).
  - Gate conditions not decoded: ISIL is truncated for this method.
- "Couldn't find hermit '{0}'s owner P2, so they're roaming now" in `CampaignSaveData.ApplyAppearance`. Hermits carry a P1/P2 owner in the save (extends F2).
- "DETECTED A STEEDLESS PLAYER 2: GIVING DEFAULT" in `CampaignSaveData.CheckForSteedlessRuler` and `GlobalSaveData.CreateChallengeSaveData` (extends F1/G3).

**7. `Server_OnClientConnected` also hides `playerTwo`'s currency bag** (`Wallet.SetCurrencyBagVisible(false)`) on the host. This extends I6.

### Searched and found nothing new

- The identifiers `maxPlayers`, `MaxPlayers`, `MaxMembers`, `playerCount`, `PlayerCount`, `numPlayers` do not exist in game code. The only member cap is the literal 2 in `CreateLobby` (I1).
- `IsAnyPlayerAhead`/`IsAnyPlayerInRange` (`PushableStatue`) iterate `get_ActivePlayers` and already scale.
- The `Coop`/`Splitscreen`/`P2` declarations not named verbatim in this file are covered by existing rows under their P1/P2 shorthand: `Menu` coop prompts, `Texts.condition*CoopChallenge`, `NetworkPostbox.P2*` ability IDs, `Payable._coinIndicatorsP2`.

### Not re-checked (status carried over, not verified by this pass)

- B1 `GetCrownsLeft`, F5 `Stats.Increment`, A1, A4 `UpdatePlayerIDs`, A6, A7, A12 subscriber list, C6, C9-C11, E1-E6, F1-F4, F7, G1-G6, section H.
- The caller counts in Appendix A (37/35/20/...) and the I4 counts (115/254). They were not re-derived. A quick count of `[Calls]` per *file* (64 files for `IsClientPresent`) measures something different and is not a contradiction.
