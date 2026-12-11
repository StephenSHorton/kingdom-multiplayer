# WORLD-STATE: how Kingdom Two Crowns simulates, identifies, saves and syncs its world

Build: Steam buildid 27257709, GameAssembly.dll (IL2CPP, metadata v39). RVAs are for this build only (RVA = VA - 0x180000000). The mod must resolve every name at runtime.
Sources: `dump/ilspy-cs/Assembly-CSharp` (fields, offsets, signatures, `[Calls]`/`[CalledBy]`), `dump/cpp2il-isil-annotated/Assembly-CSharp` (real bodies), `dump/index/*.tsv` and `research/tools/resolve.py` for addresses. See `research/DUMP.md`.

Labels:
- **CONFIRMED**: read in ISIL or disassembly, or a declared field, constant or signature.
- **INFERRED**: from names, from ilspy pseudo-bodies (which are approximations), or from the shape of a call list.

---

## 0. Headline

1. **The game already has a host-authoritative world-replication layer** for its 2-player online co-op. The N-player mod should extend that layer, not replace it. (CONFIRMED, sections 3-6.)
   - The host owns the simulation: `NetworkBigBoss.HasWorldAuth`.
   - AI components are disabled on the client: `IAuthorityReq.HandleAuthorityChange` sets `Behaviour.enabled = hasAuth`.
   - Entities are identified by 16-bit net ids (`NetworkPostbox`, `CRPCHeader`).
   - Pooled spawns and despawns are replicated as `PoolSpawn`/`PoolDespawn` messages.
   - Per-object RPCs go through `CRPC` (Static / SemiStatic / Dynamic).
   - A joining client gets a **full-state snapshot that is the island save file itself**. `IslandSaveData.TrySaveToStream` produces JSON, which is GZip'd, chunked as `WorldSyncMessage`, then loaded by `LoadWorldFromHostStream` and `TryPopObjectsToSceneClient`. A catch-up phase follows: pools, time and date, red moon, quests, weather and music, players.
2. **The 2-player limit is in the data model**, not only in the transport:
   - `Player.SetupAsPlayer` rejects `id > 1`.
   - `Kingdom._activePlayers` is allocated as `new Player[2]`. `UpdatePlayerIDs` assigns every non-P1 "Player"-tagged object to `playerTwo`.
   - `Kingdom.playerOne` / `playerTwo`, `droppedP1Crown` / `P2Crown`, `teleExitP1` / `P2` and `mainGhost` / `playerTwoGhost` are all paired fields.
   - Fixed net ids exist per player (`Player1ID = 900`, `Player2ID = 901`, P1/P2 steed, dog and ruler-ability ids).
   - `RecvPay` refunds a denied payment to `playerTwo` specifically.
   - `CampaignSaveData` stores `player1Appearance` / `player2Appearance`, `challengeRankP2` and `dog2Status`.
   - Net-id space has exactly two ranges: host `< 15000`, client `>= 15000` (`IsHostNetId`).
3. **Gameplay is not deterministic.**
   - About 437 direct `UnityEngine.Random.Range` / `get_value` call sites exist in Assembly-CSharp, and no game code calls `Random.InitState` or `set_state`.
   - Only level layout uses a seeded RNG (`CountedRandom`, a wrapper over `System.Random`), and it logs "Sync check" values so host and client can compare.
   - A lockstep design is therefore not viable. State replication (what the game already does) is the right model.

---

## 1. Managers and the update loop

| Claim | Evidence | Label |
|---|---|---|
| `Managers : SingletonMonoBehaviour<Managers>` is the hub. Its fields are `world`, `director`, `enemies` (EnemyManager), `kingdom`, `currency`, `payables`, `pools` (PoolManager), `prefabs`, `shopPlanner`, `game`, `holder`, `stats`, `jobPriorities`, `dropManager` (DroppableRegistrar), `embarkableManager`, `eventCrownManager`, `blender`, `ambient`, `caveHelper`, `moveBlockers` and others, plus `List<Manager> managers` and `Level _level`. | `Managers.cs` fields; `Managers.Awake` RVA 0x1C90480 | CONFIRMED |
| Static flags: `COOP_ENABLED`, `TABLET_COOP_ENABLED`, `IS_COOP_SKY_2_SKY`. `IsP2Active` (0x1C91290) = a Managers static bool (local P2), else `NetworkBigBoss.get_IsOnline` and (`get_IsClientPresent`, or not `get_HasWorldAuth`). `IsP2Playing` = local P2 or `NetworkBigBoss.IsClientPresent`. | `Managers.cs`; `get_IsP2Active` disassembly (calls 0x181D0F340 IsOnline, 0x181D0F250 IsClientPresent, 0x181D0F100 HasWorldAuth) | CONFIRMED for `IsP2Active` (disassembly); `IsP2Playing` body INFERRED from ilspy |
| `Manager` (abstract MonoBehaviour) has `Init()`, `OnLevelLoaded()` and `protected bool HasAuth()`. Every manager ticks in its own Unity `Update()`; there is no central fixed-step tick. | `Manager.cs`; `Director.Update`, `EnemyManager.Update`, `World.Update`, `Kingdom.Update`, `PoolManager.Update` exist separately | CONFIRMED (signatures); "no central tick" INFERRED |
| `EnemyManager.Update` (0x1A61580) begins with `Manager.HasAuth` and only then spawns retaliation, opens portals (`Random.get_value`), moves waves and calls `CheckDanger`. | ISIL call list | CONFIRMED |
| Top-level game flow is `ProgramDirector` (static) with a Haglet coroutine `_Run(RunSignal)` (0x2160C30) and `Signal(RunSignal)`. Per-scene flow is `Game._Run`. | `ProgramDirector.cs`, `Game.cs` | CONFIRMED (signatures) |
| AI and behaviours are coroutines (`Archer.Behaviour`, `Beggar.Behaviour` and others, run as `IEnumerator<Routine.Yield>` through Coatsink's Haglet). The `*_Server` classes in `Haglet-Assembly-CSharp-02` implement `HagletDynamicSupport.IServer` (`SetPC`, `SetPCToGoto`, `IteratorFieldsInfo`). They are reflection helpers that read and set a coroutine's program counter and fields, **not network servers**. | `Beggar--Behaviour-d__60_Server.cs` | CONFIRMED (type shape); purpose INFERRED |

## 2. Kingdom simulation: who is where

**`Kingdom : Manager, Persistent.IBehaviour, IAuthorityReq`** (`Kingdom.cs`) holds every registry. All of the following are CONFIRMED fields:
- Units: `HashSet<Archer>`, `Worker` (builders), `Farmer`, `Knight`, `Beggar` (vagrants), `Pikeman`, `JavelinThrower`, `GreedArcher`, `GreedGolem`, `Character`; `List<Berserker>`, `StableKeeper`, `FleetBoat`, `HermesShade`.
- Buildings: `Wall`, `Tower`, `Portal`, `Farmland`, `Farmhouse`, `Chest` (gem chests), `GuardSlot`, `PayableShield`, `PayableTree`.
- Companions and boat: `List<Steed> spawnedSteeds`, `List<Hermit> hermits`, `dogs`, `cats`, `boat`, `wharf`, `lighthouse`, `banker`, `statue`, `cabin`, `castle`.
- Border state: `Sided<float> border` and `borderIntact`, `outerWall`, `shieldWalls`, `catapults`, `closestPortal`.
- Job trackers: `ActorTracker<Worker, Workable>`, `<Farmer, Forageable>` and `<Fisher, Fishable>`, plus `JobAssigner _jobAssigner`.
- Players: **`Player playerOne`, `Player playerTwo`, `Player[] _activePlayers`, `Crown droppedP1Crown` / `droppedP2Crown`, `TeleporterExit teleExitP1` / `teleExitP2`, `Ghost mainGhost` / `playerTwoGhost`.**

Registration pattern: each entity calls `Kingdom.AddX` / `RemoveX` in OnEnable/OnDisable, and the matching Distribute/Reassign methods run (`DistributeArchers`, `DistributeWorkers`, `ReassignWork`, `ReassignFarms` and so on). For a sync layer, these registries are the authoritative entity lists to enumerate on the host. (CONFIRMED signatures; INFERRED call sites.)

Player lookups that AI and payables use (all CONFIRMED signatures):
- `GetNearestPlayer(float)`, `GetNearestPlayerWithCrown`, `GetNearestUntransformedPlayer`, `GetNearestPlayerOrCrown`, `GetRightmostPlayer`, `GetPlayer(int)` (0x1BC5BC0), `GetGhost(bool playerTwo)`, `GetDroppedCrown(int)`.
- `SetupPlayerIDs` / `UpdatePlayerIDs` (0x1BDAA90). `Kingdom.HandleAuthorityChange` (0x1BC7510) only calls `UpdatePlayerIDs` (CONFIRMED).
- **How the two player slots are filled (CONFIRMED, ISIL):**
  - `Kingdom..ctor` allocates `_activePlayers` (offset 0xD0) as `new Player[2]`, a fixed size.
  - `Kingdom.OnLevelLoaded` calls `FindGameObjectsWithTag("Player")` and `SetupPlayerIDs`. It then stores `playerOne` in `_activePlayers[0]`, and stores `playerTwo` in `[1]` only after a `Managers` static check (the P2-active test).
  - `UpdatePlayerIDs` collects every GameObject tagged "Player" into a local `Player[]`. For each one that is not `playerOne`, it writes `this.playerTwo` (offset 0x88; `playerOne` is at 0x80) and calls `Player.SetupAsPlayer(playerTwo, 1)`.
  - A third tagged Player would therefore overwrite `playerTwo`, and the last one found wins.
  - `get_ActivePlayers` is `Enumerable.Where(_activePlayers, p => p != null)`. Callers that use it (e.g. `PushableStatue.IsAnyPlayerInRange`, `GetNearestPlayer`, `GetRightmostPlayer`) would scale if the array grew. Callers that read `playerOne` / `playerTwo` directly would not.
  - `Kingdom.HandleOnP2JoinLeave(bool)` subscribes to `Game.OnP2JoinLeaveDelegate`, a single P2 join/leave event.

Client-side mirrors pushed by the host (CONFIRMED signatures, INFERRED role):
- Unit counts: `SendArcherCount` / `RecvArcherCount`, `...JavelinThrowerCount`, `...KnightCount`, `...FleetBoatCount`.
- Other events: `SendTechState` / `RecvTechState`, `RecvMerchantState`, `RecvHermit`, `RecvDog`, `RecvSpawnP2`, `RecvSpawnShip`, `SendFreeSteedSpawn` / `RecvFreeSteed`, `RecvDespawnPseudodyn`.

### Citizens: recruit and promotion
- **Recruit:** `Beggar.HandleOnPickupPlayerCurrency(DroppableCurrency)` (0x1E2E6E0) checks `NetworkBigBoss.get_HasWorldAuth`, then calls `Stats.Increment` and `Character.Promote`. Only the host turns a vagrant into a peasant. (CONFIRMED, ISIL.)
- **Job change:** `Peasant.HandleToolPickup(DroppableTool)` leads to `Character.Promote(tool)`, which calls `Promote(string tag)` (0x2461A60), which calls `GetNewPromotionTag`, `Knight.GrabShield`, `Pikeman.GrabPike` and `Ninja.SendSide`. `Character.ReplaceBy(string newTag)` swaps the GameObject for the new class prefab (`Holder.GetCharacterByTag`), so a promotion is a despawn of the old object plus a spawn of a new one with a new net id. (CONFIRMED call list for Promote; replace semantics INFERRED from names.)
- **Inspire / buffs:** `Character.SendInspire`; the `IBuffReceiver` interface. (CONFIRMED signatures.)

### Buildings and upgrades
- `Payable` (abstract) is the base for anything a player can pay: `PayableUpgrade`, `PayableShop`, `PayableShield`, `PayableBush`, `PayableTree`, `PayableBoat`, `PayableTeleporter`, `PayableGemChest`, `PayableBorder`, `Steed`, `Hermit`, `Merchant` and about 30 others (`ls Payable*.cs`). Fields: `price`, `priceIncrease`, `_currency`; per-player UI is in `_highlightObjectsP1` / `P2` and `_coinIndicatorsP1` / `P2`. (CONFIRMED.)
- **`PayableUpgrade.Pay` (0x1DA6420)**, CONFIRMED by ISIL calls:
  - calls `GetUpgradePrefab` and `BiomeData.GetAssetSwap`, then `Object.Instantiate` (not the pool);
  - calls `NetworkPostbox.RegisterObject` to give the new building a net id;
  - calls `Object.Destroy` / `SetActive` on the old one, or the `DemolishBuilding` coroutine.
  - The net id for the new object is the `Payable.nextObjectNetId` that the payer reserved (`ReserveNextNetId(CRPCType 2)`) and sent inside the pay RPC. Both sides therefore instantiate the same prefab under the same id.
- **Shops:** `ShopPlanner.QueueNewShopForPlacement` leads to `AttemptPlaceShop`, then `CreateShop` (0x1FA1120: `Level.GetLayer`, Instantiate, `NetworkPostbox.RegisterObject`, `NotifyShopPlaced`), then `SendPlaceShop(type, pos, netID)` (0x1FA7660). `SendPlaceShop` is a static RPC sent only when `HasWorldAuth && IsClientPresent`. (CONFIRMED.)
- **Walls and towers:** `Wall : Workable, IRPCable, IDestructiblePlayerStructure`; `Tower : IRPCable`. Builders work on them through `Workable` / `Doable<Worker>`. (CONFIRMED declarations.)

### Coins, gems and wallets
- `Wallet : MonoBehaviour, Persistent.IBehaviour, IRPCable` (one per Player). Fields: `CurrencyMap<int> _currencyAmount`, `TotalCapacity = 1000`, `CurrencyBag`.
- Wallet methods: `AddCurrency` (0x21166B0), `RemoveCurrency`, `DropCurrency(type, PickUpPolicy, ...)` (0x2117370; uses `Random.Range` for the throw), `TryToGrabCurrency` (0x211D050), `SuckCurrency` / `SendSuckCurrency`, and `OnP2JoinLeaveHandler`, which moves important currencies between players. (CONFIRMED.)
- Coins in the world are `DroppableCurrency : Droppable (IRPCable, INetSpawnable, Persistent.IBehaviour)`. They are pooled, so their spawns and despawns travel as `PoolSpawn` / `PoolDespawn` (section 4). `Droppable.SetFake(bool, receivedOverNet)` and `SendFakeChanged` point to client-predicted "fake" coins that the host later confirms or removes. `Droppable.TryFriendlyClaim` lets a unit reserve a coin. (CONFIRMED signatures; prediction semantics INFERRED.)
- `CurrencyManager : Manager` only maps `CurrencyType` to prefab and config. It holds no balances. (CONFIRMED.)
- The kingdom's gems are tracked separately: `Kingdom._numStolenGems`, `CampaignSaveData.storedGems` / `numStolenGems`. (CONFIRMED fields.)

### Day/night, seasons, Greed waves
- `Director : Manager, Persistent.IBehaviour`. CONFIRMED fields:
  - `secondsPerInGameHour`, `_currentTime`, `_currentYear`, `_islandDays`, `_networkDaysInReign`;
  - `regularDays` / `bossDays` / `recoveryDays : List<Day>`, `List<DirectorEvent> _events`, `inGameTimers`, `_timeStoppers`;
  - `_receivedTimeTarget` / `_receivedTimeTime`, used for client time smoothing.
- **`Director.Update` (0x1A24A40), CONFIRMED by ISIL:**
  - On the host (`HasWorldAuth`), it advances time and calls `SendCurrentTime` (0x1A22D00).
  - `SendCurrentTime` returns early unless `IsClientPresent && HasClientCaughtUp`, then writes the float to static RPC **1025**.
  - Update also runs `UpdateTimers`, `SendDayPhaseChangeEvent` and `UpdateCelestials`.
  - On a new day the host calls `AddCycle` (0x1A193D0) to schedule days and waves.
  - It then executes `DirectorEvent`s whose date has passed.
- **Day schedule is random and host-chosen:**
  - `PickDays` (0x1A20620) picks from day lists. Its ISIL shows sort calls that are probably mislabelled RNG shuffles, plus `AudioManager.ShuffleMusicRandomValues`.
  - `AddWaveEvents` (0x1A1B580) calls `Random.get_value`, then `DirectorEvent.ScheduleWave` and `AddEvent`.
  - The client gets each day through `RecvDaySelection` (0x1A216E0: int day, two bytes turned into a `Day` by `ManagerExtraction.LookupIndicesToDay`, and two shorts), then calls `AddClientsideDay`.
  - Time arrives through `RecvHostTime` (0x1A21860). Date catch-up uses `UpdateDateTimeFromNetwork(KingdomDateTime)` and `ExtractIslandDateTimes`; `KingdomDateTime` = {currentYear, currentDay, currentTime}.
  - (CONFIRMED.)
- **Waves:**
  - `EnemyManager.SpawnWave(Wave, targetDay, multiplierDay, daysOnCurrentIsland, Side, ...)` (0x1A5F510) calls `GetEnemies`, `Kingdom.ClosestSpawner` and `Portal.get_canSpawnWave`.
  - If the host has a caught-up client, SpawnWave sends a static RPC, then calls `StartRedMoon` or `ClearRedMoon`.
  - Individual Greed enemies are pooled objects, so they reach the client as `PoolSpawn`.
  - Red moon, darkness and crown stealer have their own `Recv*` handlers.
  - (CONFIRMED.)
- **Seasons and weather:**
  - `World.currentSeason`, `seasonTransitionPercentages`, `World.RecvWindTarget`, `World.SendTimescale` / `RecvTimescale`.
  - Weather and music come from `Director.ExtractQueuedWeatherEvents` / `ExtractQueuedTrackEvents` and are caught up on join.
  - (CONFIRMED signatures.)

### World, islands, biomes, boats
- **`World : Manager, Persistent.IBehaviour`:**
  - Forests, grass, foliage, bridges, berry bushes (`SpawnBerryBush` 0x215B0D0), boar bushes (`SendBoarBushSpawn` 0x215ADD0, `RecvSpawnBoarBush`), teleporters and wind.
  - `WorldData` saves `season`, `seasonTarget`, `cachedSeed`, `nextSpawnPostfix` and `hasSpawnedBoarThisSeason`.
  - `World.ApplyData` calls `Level.OverwriteCachedLevelSeed`, so the level seed comes back from the save.
  - (CONFIRMED.)
- **`Level`:**
  - `GenerateCurrentConfig(seed)` (0x1C39680) calls `ClearLevel` and `NetworkPostbox.RefreshStorage` (which resets all net ids), then generates.
  - `GenerateInternal(config, seed)` (0x1C39B80) logs "Generating with seed {0}" and builds the layout from `CountedRandom` (`get_cachedCurrentLayoutRandom`) and `Randomizer.RandomizeChildren(root, CountedRandom)`.
  - It also logs `"Rand] Sync check: {0} @ Pre-FullRandom"` / `"@ Post-FullRandom"`.
  - (CONFIRMED.)
- **Islands:**
  - `CampaignSaveData` holds `List<IslandSaveData> _islands`, `currentLand`, `furthestUnlockedLand`, `maxIslands`, `biomeIndex`, `securedIslands[]`, `visitedIslands`, `reign`, `currentReign` / `previousReigns`, `CarryForward carryForward` (units, coins and gems that sail with you) and `storedGems`.
  - `Game.SailAway(SailAwayGroup, islandIndex?)` (0x1AE6450), `Game.SetCurrentLand` (0x1AE78A0) and `Boat.SailAway(Player)` (0x2059270) drive the transitions.
  - Clients follow through `SendSailAwayToClient` / `Recv_ClientsideSailAway`, `SendLandChangeToClient` / `Recv_ClientsideLandChange`, `UNetRouter.NotifyLandChanged`, `SendLoseToClient`, `SendGreedDefeatToClient` and `SendTimeUpToClient`.
  - (CONFIRMED signatures.)
- **Boat:** `Boat : Persistent.IBehaviour, IAuthorityReq, IPosSyncSpeedListener, IEmbarkableOwner` with embark and disembark positions. It has a fixed net id (`BoatID = 925`). (CONFIRMED.)

## 3. Authority model (what runs where)

| Claim | Evidence | Label |
|---|---|---|
| `IAuthorityReq { HandleAuthorityChange(bool); RegisterWithNetworkBoss(); DeregisterWithNetworkBoss(); }` has 40 direct implementers. Among them: Beggar, Peasant, Worker, Archer, Farmer, Knight, Enemy, Portal, Boat, Merchant, Kingdom, PositionSync. | `IAuthorityReq.cs`; grep of direct declarations (a lower bound) | CONFIRMED |
| On a client, AI MonoBehaviours are switched off. `Archer.HandleAuthorityChange` (0x19AF830) and `Beggar.HandleAuthorityChange` (0x1E2E6A0) call `Behaviour.set_enabled(this, newAuthorityState)`; `Portal` sets it to 1 or 0. | ISIL | CONFIRMED |
| `NetworkPostbox.AlterAuthState(bool)` plus the static `AuthorityDependentObjects` list broadcast authority changes. | `NetworkPostbox.cs` | CONFIRMED (signature); broadcast INFERRED |
| Client entity motion comes from `PositionSync` (send thresholds, interpolation with `stampedTargetPos`, `pastDiffs`), `NetworkSoftSimulator` (rigidbody velocity), `DirectionSync`, `AnimationSync` and `ParentSync`. | field lists | CONFIRMED (fields); behaviour INFERRED |
| **Each monarch is owned by its own machine.** `Player.hasLocalAuthority` sits at offset 0x220. `SetupAsPlayer(int id)` (0x1DD8A20) logs "Invalid player ID passed to player initialisation! Expect 0 or 1" for other ids, writes `playerId` at **offset 0x2A4**, and branches on `HasWorldAuth`. Local/offline: camera from `CameraMarshaller.GetCameraForPlayerID(id)`, input from `Game.SendInputTo` (P1) or `Game.SendSecondaryInputTo` (P2). Online: the local player gets `CameraMarshaller.GetCamera(0)` and `Game.SendInputTo`; the remote one gets `hasLocalAuthority = false`. | ISIL of `SetupAsPlayer` | CONFIRMED (ISIL); which id is local on each side follows from the branch, INFERRED |
| `Player.SendInputViaTunnel` calls `SendInput(short)`, and `RecvInput` reads one short. This is a packed-input channel used when a player drives another unit (`IUnitControllable`, e.g. `Beggar.AssumeControl(int playerId, ...)`), not for the monarch itself. | ISIL call lists; purpose from names | CONFIRMED (packing); purpose INFERRED |

## 4. Entity identity: net ids, pools, persistent ids

### Net ids (`NetworkPostbox`, `CRPCHeader`)
- `CRPCType { Dynamic = 1, SemiStatic }`; "Static" RPCs are id-less codes on `StaticPostbox`. (CONFIRMED.)
- Every networked GameObject gets a `CRPCHeader` holding:
  - `int netID`, `referencedGO`, `List<NetworkPostbox.DynAction> RemoteMethodList` (index = the `byte functionID`), `List<IRPCable> rpcComponents`, and `CRPCStamp`.
- Lookup tables are `NetworkPostbox.SemiStaticObjects` / `DynamicObjects : Dictionary<short, CRPCHeader>` plus the reverse maps `MasterDynCRPCHLookup` / `MasterSemiCRPCHLookup`. (CONFIRMED.)
- **Id ranges (CONFIRMED by disassembly and constants):**
  - **900-999:** fixed singleton ids, in `NetworkPostbox` constants. Examples:
    - `Player1ID 900`, `Player2ID 901`, `MerchantID 902`, `BankerID 903`;
    - hermits 905-909 and 933, `BoatID 925`, shields 926-929, borders 934-935, bombs 938-939, `DayNightID 973`, `GreedQueenID 991`;
    - **per-player pairs:** `SteedP1WarhorseID 915` / `SteedP2WarhorseID 963`, `P1DefaultHorseID 923` / `P2DefaultHorseID 924`, `DogID1 922` / `DogID2 964`, `SteedP1WolfID 940` / `SteedP2WolfID 961`, `SteedGriffinID 916` / `SteedP2GriffinID 962`, `SteedStagID 913` / `SteedP2StagID 965`, P1 ruler abilities 950-953 / P2 955-958, `P1ItemBasedRulerAbilityID 966` / `P2... 967`, `P1HeimdalItemID 976` / `P2 977`, `P1LokiItemID 978` / `P2 979`.
    - There is no slot for a third player.
  - **1000 and up:** host-allocated. `RefreshStorage` (0x1D14410) sets `NextSemiStaticID` / `NextDynamicID` to 1000 when `HasWorldAuth`. Otherwise it sets them to 1000 offset by `ClientIDOffset = 15000`; the disassembly combines the constants 0x3E8 and 0x3A98 through helper 0x1800032B0. The same helper is the `i + 1` loop increment in `Kingdom.UpdatePlayerIDs`, so it is an add, and **the client starts at 16000**. (The add is CONFIRMED by that second use site. The helper itself is not named in the index.)
  - **`FixedIDStart = 14000`:** a second fixed block. `RegisterObject(obj, NetID, type)` compares against 14000 and 15000.
  - **`IsHostNetId(id)` (0x1D13B00) = `id < 15000`.** This is CONFIRMED from `cmp eax,3A98h; jge`.
  - Ids are `short`, so each side has a finite budget (host about 13 000, client about 16 700).
- **Reclamation:** when a client creates an object first (e.g. a predicted coin), it uses a client-range id. The host then remaps it: `HandleHostReclamation(type, hostNetID, clientNetID)` (0x1D12420), `ReceiveNetIDOverride`, `ReclamationCache`, `RECLAMATION_FUNCTION_INDEX = 255`. (CONFIRMED signatures and constant; flow INFERRED.)
- `ReserveNextNetId(type)` (0x1D173D0) increments the counter until the id is free in the dictionary. (CONFIRMED.)

**N-player consequence:** two id spaces (host and "the" client) and fixed per-player id pairs. A third peer has no range of its own, and its client-range ids would collide with the second peer's. A host-authoritative N-player layer must do one of the following:
- (a) forbid non-host id allocation, so all spawns go through the host;
- (b) split the `>= 15000` space per peer;
- (c) remap ids per peer in our own transport.

It also needs fresh fixed ids for players 3+ (Player, default steed, dog, ruler-ability and item ids).

### Pools
- `PoolManager : Manager` keeps `cachedSyncIdPoolPairs : Dictionary<int, Pool>` and `cachedNamePoolPairs`. `Pool` has `prefab`, `bool sync`, `short syncID`, `capacity` and `_cache` / `_activeCache`. (CONFIRMED.)
- **Spawn (host), CONFIRMED by ISIL:**
  1. `Pool.FastSpawn(pos, rot, parent, netID = -1, syncReceipt)` (0x1E598A0) calls `FastClone`, `NetworkPostbox.GetNextID` and `IsHostNetId`, then `AttemptSpawnSync` (0x1E56250).
  2. `AttemptSpawnSync` calls `RegisterPoolInstance`, which calls `NetworkPostbox.RegisterObject` (dynamic).
  3. If `IsOnline && HasWorldAuth && HasClientCaughtUp`, it builds `PoolSpawn{poolID, dynSyncID, poolIndex, posX, posY, posZ, facingRight}` and calls `NetworkPostbox.SendPoolSpawn`.
  4. It then calls `PositionSync.SetSyncAndRemote`.
- **Client side:** `UNetRouter.RecvPoolSpawn` (0x1D514A0) leads to `PoolManager.SpawnObjectFromNetwork` (0x1E54700), which calls `GetPoolBySyncID` and `FastSpawn(..., netID)`. Remote spawns call `INetSpawnable.OnRemoteSpawn`. (CONFIRMED signatures; the chain is from `[Calls]`.)
- **Despawn:** `Pool.Despawn(clone, syncDespawn = true)` calls `NetworkPostbox.SendPoolDespawn(PoolDespawn{dynSyncID})` when online with world auth. On the receiving side, `PoolManager.DespawnObjectFromNetwork` (0x1E52F50) handles it. `FastDespawn` (0x1E585B0) deregisters the id. (CONFIRMED.)
- **Catch-up:**
  - `PoolManager.GetPoolStatuses` (0x1E532C0) returns `PoolStatus{poolID, PoolItemStatus[]{itemIndex, dynSyncID, itemActive, pos, facingRight, IRPCData[] componentData}}`.
  - `UNetRouter.SendPoolCatchup` (0x1D549E0) sends that, and `RecvPoolCatchup` leads to `PoolManager.UpdatePool`.
  - Each `IRPCData` is {typeName, byte[] data}, produced by the component's `IRPCable.GetSerializationData`.
  - (CONFIRMED.)
- Non-pooled spawns (building upgrades, shops) use `Object.Instantiate` plus `NetworkPostbox.RegisterObject` with an id agreed in advance through an RPC (section 2). (CONFIRMED.)

### Persistent ids (saves)
- `Persistent : MonoBehaviour` fields: `persistObject`, `path` (prefab path), `mode : PersistMode {CreateObject, RestoreExisting}`, `linkOrder`, `cachedHierarchyPath`, `cachedPersistentParent`, `decayHint` and `decayResistanceDays`. (CONFIRMED.)
- `Persistent.IBehaviour { object RetrieveData(); void ApplyData(object); }` has 150 direct implementers; there are 70 `*SaveData` types. (CONFIRMED; the counts are lower bounds.)
- **`IslandSaveData.GetID(Persistent)` (0x1F55C80)** returns `string.Format("{0}-{1}", name, gameObject.GetInstanceID())`, cached in `idsByObject` / `objectsByID`. The id is **process-local**: instance ids differ between host and client. It is stable only inside one save file and must not be used as a cross-machine id. (CONFIRMED.)
- `ObjectData` (one per persisted object) holds:
  - `name`, `parentObject` (a `PersistentLink` holding the linked object's uniqueID), `hierarchyPath`, `prefabPath`, `uniqueID`, `mode`, `createOrder`, `linkOrder`;
  - decay fields;
  - **`netID`, `crpcType`**;
  - `localPosition`, `localScale` and `List<ComponentData{name, type, data}> componentData2`.
- The `ObjectData(Persistent, useNetworkData)` ctor reads `NetworkPostbox.GetHeaderFromObject(...).NetID`, so **saves carry net ids**. With `useNetworkData` it serializes each `IRPCable` through `ByteBuffer` into `IRPCData`, then into JSON. It logs "Invalid use of ObjectData in multiplayer" if it runs while a client is present but not caught up. (CONFIRMED, ISIL.)
- **`TryCreateOrFind(ObjectData)` (0x1F58C30)**, CONFIRMED by ISIL:
  - For `CreateObject`, it calls `PoolManager.GetPoolByPrefabName(prefabPath)` then `Pool.FastSpawn`, or loads the prefab.
  - For `RestoreExisting`, it calls `GameObject.Find` / `Transform.Find` on the hierarchy path, defaulting to `Level/GameLayer/`.
  - It then calls **`NetworkPostbox.RegisterObject(obj, savedNetID, type)`** and logs "Got object {0} with netID {1} already registered to {2}" on a clash.
- `PrefabID { int prefabID }`: `PrefabManager.InitializePrefabMasterCopies` fills `Dictionary<int, PrefabID> idPrefabPairs`, and `PrefabManager.GetPrefabById(int)` looks a prefab up. Its game callers in ISIL are `PayableUpgrade.SetNextPrefab(int prefabId)` and the `CRPCData(netID, prefabID, data)` constructor. So upgrades over the network name their next prefab by this int id, not by path. (CONFIRMED.) The save file instead uses `prefabPath` strings (see above).
- `PersistentId { int _persistentId }`: `PersistentMultiRouter.Awake` collects `PersistentId` children into `Dictionary<int, List<Persistent.IBehaviour>>`, and `RetrieveData` / `ApplyData` route save data to sub-objects by that id. It is a local id inside one saved object (a multi-part prefab), not a world-wide id. (CONFIRMED for the Awake collection and `get_Id` call; routing in Retrieve/Apply INFERRED from names.)
- `World._nextSpawnPostfix` (saved as `WorldData.nextSpawnPostfix`) is used in `World.ImproveCharacterNameReadability` and saved and loaded through `World.RetrieveData` / `ApplyData`. Most likely it is a counter appended to spawned character names, which keeps `{name}` unique. (CONFIRMED usage sites; purpose INFERRED.)

## 5. Save/load (the "full game state" definition)

| Layer | Type / methods | Content | Label |
|---|---|---|---|
| Global | `GlobalSaveData` | unlocks, challenges, current campaign; strings `LoadingGlobalSaveData`, `systemGlobalSaveDataTitle` | CONFIRMED (names) |
| Campaign | `CampaignSaveData` (`ApplyToScene` 0x1F161D0) | islands list, reign, deity / hermit / steed / ruler / item statuses, quests, dogs (`dogStatus`, `dog2Status`), coat of arms, **`player1Appearance` / `player2Appearance`**, `challengeRank` / `challengeRankP2`, carry-forward, stored gems, difficulty, play time. `ApplyToScene` calls `ApplyAppearance(p1, p2, ...)`, `ApplyStartPosition(p1, p2, ...)`, `ApplyInventory(kingdom, p1, p2, ...)` and `ApplyCarryForwardCurrency(p1, p2)`, all with two-player signatures. | CONFIRMED |
| Island | `IslandSaveData` | `biome`, `land`, `_levelEdges`, `playTimeDays`, `lastPlayedTimeDays`, `List<ObjectData> objects`, `savedWithRevisions`. Files are `island-v{0}-c{1}-l{2}` (challenge variant `island-v{0}-ch{1}-l{2}`). | CONFIRMED |
| Format | `TrySaveToStream` (0x1F5EA90) | Enumerates registered `Persistent`s, filtered by `ShouldPersist`, into `ObjectData`, then **`JsonUtility.ToJson`**, then UTF-8 bytes, then GZip. `CreateFromStream` (0x1F55090) is a StreamReader followed by `JsonUtility.FromJson<IslandSaveData>`. | CONFIRMED |
| Decay | `DistributeDecay`, `ApplyDecay`, `IDecayable` | When you return to an island after days away, buildings decay. The client path skips decay. | CONFIRMED (signatures; skip from the TryPop call lists) |

**Load paths, CONFIRMED by ISIL call lists:**
- **Host / single player:** `TryPopObjectsToScene` (0x1F5CC80) runs `Level.ClearLevel`, insertion-sorts objects by create and link order, calls `ApplyDecay`, then `TryCreateOrFind`, and finally applies component JSON through `JsonUtility.FromJson`, which leads to `IBehaviour.ApplyData`.
- **Client:** `TryPopObjectsToSceneClient` (0x1F5B020) runs `ClearLevel`, then `TryCreateOrFind` without decay, then for each component `ByteBuffer` and `IRPCData` back into the `IRPCable` (`DeserializeFromData`).

## 6. Join / catch-up sequence (existing protocol)

All signatures CONFIRMED in `UNetRouter`; ordering from `[Calls]` and ISIL.
1. Handshake: `SendClientHandshake` / `RecvClientHandshake`, then `RecvClientHandshakeAck`.
2. `SendWorldInfo` (0x1D55710): calls `SendPlayerData` and sends `WorldInfoMessage{biomeIndex, difficulty, challengeIndex, customChallengeOptions}`. On the client, `RecvWorldInfo` (0x1D51CC0) sets the biome and challenge and calls `ProgramDirector.Signal`, which loads the scene.
3. Client `RequestWorldSync`; host `RecvRequestWorldSync`, then `SendWorldSync` (0x1D55A60), then `SendWorldSyncRoutine`. The routine logs "Sending world sync to client...", **sets `Time.timeScale`** (pauses the host), calls `IslandSaveData.TrySaveToStream`, and sends `WorldSyncMessage{dataTotalNumBytes, dataStartIndex, dataNumBytes, data}` chunks.
4. Client `RecvWorldSyncNext` (0x1D52240): reassembles, runs `GZipStream`, then `IslandSaveData.LoadWorldFromHostStream` (0x1F56600), which runs `CreateFromStream`, `NetworkPostbox.RefreshStorage`, `CampaignSaveData.SetIsland` / `set_CurrentLand`, `Game.SetCurrentLand` and `TryPopObjectsToSceneClient`. The client then restores `Time.timeScale`, calls `RequestCatchup` and runs `Managers.OnLevelLoaded`.
5. Host `SendCatchup` (0x1D53730) runs, in order:
   - `CatchupPlayers`;
   - pool statuses, via `SendPoolCatchup` per pool;
   - `SendEmblemData`, `SendTimedateCatchup`, `SendIslandTimedateCatchup`, `SendRedMoonCatchup`, `SendChallengeRankUpMessage`;
   - `Blender.WriteBlenderState` and `QuestManager.SendQuestCatchup`;
   - weather and music queues;
   - `SendAllowPlayerReroll`, then `NetworkBigBoss.Server_OnClientCaughtUp`.
   - `NetworkPostbox.FinalCatchup` / `CatchupFinalGrabs` / `CatchupPoolSpawns` replay CRPCs and spawns that the host captured during the sync (`_dynamicFinalGrabCapture`, `_poolSpawnCapture`).
6. Steady state:
   - CRPC traffic: `StaticCRPC(short rpcCode)`, `SemiStaticCRPC(short objectID, byte functionID)`, `DynamicCRPC(short objectID, byte functionID)`;
   - pool spawn and despawn messages;
   - heartbeat (1 s interval, 60 s timeout).

`UNetRouter` holds one `INetworkConnection connection` and single-peer flags (`host_hasClientConnected`, `host_hasClientCaughtUp`, `client_hasCaughtUp`). Every "send if client present" guard above is a single-client gate. (CONFIRMED fields.)

## 7. Player-world interaction points (the hooks for N players)

| Action | Entry point (RVA) | Network path today | Label |
|---|---|---|---|
| Choose target | `Player.SelectPayable` / `Payable.Select(Player)` (0x1D7A800) / `Deselect` | `Payable.SendInteractingPlayer(int playerId)`, `RecvPayState` | CONFIRMED signatures |
| Feed coins | `Player.UpdatePayState(payKey, payKeyDown, usingTouch)` (0x1DDE7C0), `AddCurrencyToSelectedPayable` (0x1DC8900), `SetPayState`, `CancelTransaction` | `Payable.SendTransactionStarted` / `RecvTransactionStarted` | CONFIRMED signatures |
| Complete payment | `Payable.TransactionComplete` (0x1D7BDA0) | Reserves `nextObjectNetId` (`ReserveNextNetId(2)`), writes `[player.playerId @+0x2A4, ..., nextObjectNetId, byte]` to `ByteBuffer`, then `CRPCHeader.CallMethodRemotely(_payRPCIndex)`. If `HasWorldAuth` it calls `PerformPay` (0x1D78E30) locally. | CONFIRMED |
| Host validates client pay | `Payable.RecvPay` (0x1D796E0) | Reads int, int, short, byte. If the host rejects: "Denying client (player {0}) payment for {1}", replies with id 65535 / code 2, and the client then calls **`playerTwo.wallet.AddCurrency(Currency, price)`** as a refund. It sets `interactingPlayer` from `playerOne` / `playerTwo` by id. If accepted: `ReserveNextNetId`, echo, `PerformPay`. | CONFIRMED |
| Effect of payment | abstract `Payable.Pay()`, e.g. `PayableUpgrade.Pay` (0x1DA6420) | Instantiate and `RegisterObject` with the agreed id | CONFIRMED |
| Drop coin | `Player.TryDropCurrency` (0x1DDBE90), then `Wallet.DropCurrency` (0x2117370; `Random.Range` force), which makes a pooled coin; `Player.autoDropCoins` | pool spawn, `Droppable.SendFakeChanged` | CONFIRMED call lists |
| Pick up coin | `Player.TryPickupCoin` (0x1DDBFB0), `Wallet.TryToGrabCurrency` (0x211D050), `SuckCurrency` | `Wallet.SendSuckCurrency` / `ReceiveSuckCoinRPC`, `Player.SendWalletCurrencyCount` / `RecvWalletCurrencyCount` | CONFIRMED signatures |
| Recruit vagrant | coin lands near a Beggar, then `Beggar.HandleOnPickupPlayerCurrency` | host only (`HasWorldAuth`), `Character.Promote` | CONFIRMED |
| Crown | `Player.LoseCrown` (0x1DCE170), `PickupCrown`, `AttemptCrownCollect`; `Kingdom.droppedP1Crown` / `P2Crown` | `SendCrowned` / `RecvCrowned` | CONFIRMED signatures |
| Mount and steed abilities | `Player.Ride(Steed)`, `Steed` (is a `Payable`); 18 `*SteedAbility` subclasses (DropCoins, ChargeAttack, Spit, SummonGhost, ...). `SteedAbility.Activate` (0x2016990) sets `Mover` speed or pause and calls `Player.CancelTransaction`. Activation goes through `OnRiderActionStateChanged`. | ability CRPCs via `IRPCable`; fixed steed ids per player | CONFIRMED (Activate body); trigger INFERRED |
| Hermit passenger | `Player.PickUpPassenger(Hermit)` / `DumpPassenger(forceNetworkSync)` | — | CONFIRMED signatures |
| Damage / knockback | `Player.OnReceiveDamageHandler`, `SendCurrencyDroppedFromDamage`, `ApplyRemoteKnockback` / `RecvKnockback` | CRPC | CONFIRMED signatures |
| Horn / guard position | `Kingdom.TryHornCall` | — | CONFIRMED signature |
| Board boat / sail | `Boat.SailAway(Player interactingPlayer)`, `Game.SailAway` | `SendSailAwayToClient` | CONFIRMED signatures |

## 8. RNG and determinism

- About 333 `Random.Range` and 104 `Random.get_value` call sites in Assembly-CSharp ISIL (name-resolved only, so a lower bound). Heaviest users: `Troll`, `World`, `Lurker`, `Player`, `Character`, `BombablePortal`, `Boat`, `Kingdom`, `Farmer`, `Boss`, the `Archer` / `JavelinThrower` shoot coroutines, `EnemyManager`, `Director.AddWaveEvents` and `Wallet.DropCurrency`. (CONFIRMED.)
- No calls to `UnityEngine.Random.InitState` (VA 0x18897B5F0), `set_state` (0x18897B920) or `Unity.Mathematics.Random.InitState` (0x1882650A0) were found in the game ISIL. Nothing reseeds the global RNG by name. (CONFIRMED for name/VA-resolved calls; the absence of indirect calls is not proven.)
- The seeded RNG is `CountedRandom{seed, System.Random sysRand, count}` with `Next` / `RandomFloat`. It is used only in `Level`, `LevelLayout`, `RandomChallengeGeneration` and the `Randomize*` cosmetic helpers, so layout and cosmetics are reproducible from `Level.seed` / `WorldData.cachedSeed`. (CONFIRMED.)
- **Conclusion:** gameplay (AI, combat, waves, coin physics, days) is not deterministic. Clients must receive results, not inputs, which is the current design. A new N-player layer should keep the host as the only simulator. On clients it should replicate pool spawns and despawns, CRPC calls, positions, the director and day stream, and per-player wallets. (INFERRED design conclusion from CONFIRMED facts.)

## 9. Summary table: where an N-player layer hooks

| System | Host-side hook (authoritative) | Existing message(s) to fan out to N clients | Two-player assumptions to lift |
|---|---|---|---|
| Join snapshot | `IslandSaveData.TrySaveToStream`, `UNetRouter.SendWorldSyncRoutine` | `WorldInfoMessage`, `WorldSyncMessage` chunks, catch-up set (section 6) | single `connection`; `host_hasClientCaughtUp`; host pauses `timeScale` for each join |
| Entity ids | `NetworkPostbox.RegisterObject`, `ReserveNextNetId`, `RefreshStorage` | id fields in every CRPC / pool message | `IsHostNetId` = `<15000`, a single client range; fixed ids 900-999 with P1/P2 pairs |
| Pooled spawns (coins, enemies, units) | `Pool.AttemptSpawnSync`, `Pool.Despawn` | `PoolSpawn`, `PoolDespawn`, `PoolStatus` | send gated on the single `HasClientCaughtUp` |
| Instantiated spawns (buildings, shops) | `PayableUpgrade.Pay`, `ShopPlanner.CreateShop` | pay CRPC with `nextObjectNetId`; static RPC from `SendPlaceShop` | — |
| Payments | `Payable.RecvPay` (host validation) | pay CRPC, `SendInteractingPlayer`, `SendTransactionStarted` | refund to `playerTwo`; P1/P2 indicator and highlight lists in `Payable` |
| Wallets | `Wallet.AddCurrency` / `RemoveCurrency` | `SendWalletCurrencyCount`, `SendSuckCurrency` | `Wallet.OnP2JoinLeaveHandler` |
| Players | `Player.SetupAsPlayer`, `Kingdom.SetupPlayerIDs` / `UpdatePlayerIDs` | player CRPCs (stamina, sparkle, crowned, knockback, input tunnel); `SendPlayerData` | `id > 1` rejected; `Kingdom.playerOne` / `playerTwo`; about 52 ISIL files read `.playerTwo` and about 56 read `.playerOne`; 34 call `Managers.get_IsP2Active` / `get_IsP2Playing`; 26 call `Kingdom.GetPlayer` (all lower bounds) |
| Time / days / waves | `Director.Update`, `AddCycle`, `EnemyManager.SpawnWave` | static RPC 1025 (time), `RecvDaySelection`, red moon / darkness RPCs, `DateTimeSyncMessage` | none seen (global state) |
| Kingdom aggregates | `Kingdom.Distribute*` | `Send*Count`, `SendTechState`, merchant / hermit / dog RPCs | `DogID1` / `DogID2`, `dog2Status` |
| Saves | `IslandSaveData.Save`, `CampaignSaveData` | — (host only) | `player1Appearance` / `player2Appearance`, `challengeRankP2`, `ApplyStartPosition(p1, p2)` and the other `Apply*(p1, p2)` methods |
| Island travel | `Game.SailAway`, `Game.SetCurrentLand` | `SendSailAwayToClient`, `NotifyLandChanged`, `SendMapSync` | `CarryForward` currency split into p1 / p2 |

## 10. Not determined (open questions)

- How the Steed rider action-state change dispatches to `SteedAbility.Activate`: through virtual calls, not resolved.
- The full content of `Player.RecvInput` (it calls unresolved helpers 0x1800459D0 / 0x180045960), and whether the input tunnel is ever used for the monarch.
- Whether a client also runs `Level.GenerateInternal` from the synced seed before `TryPopObjectsToSceneClient`. The "Rand] Sync check" log suggests both sides generate, but the call order on the client was not traced.
- The static-RPC code table beyond 1025 (time). The `StaticPostbox` code-to-handler map was not enumerated.
- Indirect RNG seeding through reflection or delegates. Only direct and named calls were checked.
- Local input only has two routes (`Game.SendInputTo` / `SendSecondaryInputTo`) and cameras are fetched per player id; a third local or remote monarch needs a new input route and camera choice. How `Game` binds Rewired players to those routes was not traced.
- Prior-art clone `ref/Vader0016_KingdomTwoCrowns-Co-op-Plus` was empty when checked; no third-party claims are used here.
