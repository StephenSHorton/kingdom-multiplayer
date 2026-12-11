# Difficulty levers in Kingdom Two Crowns (build 27314101): what exists and what the host can turn

Research for the augment-draft mode (docs/design/AUGMENTS-REQUIREMENTS.md): hard, tiered, and combined with the player-count scaling in `rules.rs` (docs/design/RULES.md §4). Read-only. Nothing was built or launched.

Sibling docs: research/DIFF-THEORY.md (difficulty theory; §1.7 summarises Kingdom's pacing, corrected in §0 below), research/AUG-MECHANICS.md, research/ECO-API.md §1.4 (content ids), research/ECO-OWN-SYSTEMS.md §6.5 (content and saves). research/ECO-CONTENT.md did not exist when this was written. §6 below is the enemy-kind input for it.

**Evidence labels**
- **CONFIRMED**: read from the 27314101 dump. That means field offsets in `cpp2il-diffable-cs`, or call targets and field loads in `cpp2il-isil-annotated`.
- **INFERRED**: follows from confirmed code, but the branch or semantics were not traced instruction by instruction.
- **REF-ASSET**: a number serialized in the game's assets. The dump holds only code, so these come from the reference mod `ref/Furryruby_kingdom-rogue`, which read them with UnityPy from the **2.4.3 build (Unity 6000.0.66f2)**. Files: `docs/调研/难度数据调研.md`, `docs/调研/wave_summary.md`, `docs/调研/v3调研_难度.md`. These numbers are cited as data only. **They have not been re-read for 27314101.** Do that before tuning against them (§8).
- **RECALL**: from playing the game; not checked in the dump.

---

## 0. Corrections to what we already wrote

1. **Knights and Greed archers use the boss multiplier, not the regular one (CONFIRMED).** In `GetEnemies`, the `AddEnemies` calls for `Knight` (11) and `Archer` (12) are passed the boss multiplier. RULES.md §4 files both under "regular", so `rules.rs` gives them the 0.25-per-player factor where the game's own tiers use the boss one. This is harmless but inconsistent. Decide which one is wanted.
2. **Archer count = knight count (CONFIRMED).** Both calls read the same curve, `Wave.numKnights` (+0x60). There is no separate archer curve.
3. **`TrollMedium` and `Ogre` are never produced by `GetEnemies` (CONFIRMED).** No `AddEnemies` call uses type 1 or 3. Their factors in `rules.rs` never apply.
4. **Lurkers spawn only in Egypt (CONFIRMED).** `AddEnemies` forces the count to 0 for `Lurker` (14) unless `CampaignSaveData.BiomeIndex == 6` (`Biomes.Egypt`).
5. **Stealers count on a different day (CONFIRMED).** The `Stealer` curve is evaluated at `daysOnCurrentIsland`. That is the 4th `SpawnWave` argument, filled from `DirectorEvent.crownStealerTargetDay` (+0x40). Every other kind is evaluated at `targetDay`.
6. **DIFF-THEORY §1.7 needs two fixes.** `rampupCurve` lives on `Director` (+0x58), not on `WaveProfile`. And the product "difficulty multiplier × rampup × curve value" is now confirmed (§1.3).

---

## 1. Greed wave generation

### 1.1 Data chain (CONFIRMED types and offsets)

```
LevelConfig.landCycleData / alternateLandCycleData : LandData (ScriptableObject)
  LandData.yearData : List<YearData>
    YearData.{summer,autumn,winter,spring}Data : SeasonData
      SeasonData.season, numCycles, cycleData : List<CycleData>, waveProfile : WaveProfile
        CycleData.timesOfDay : TimesOfDay, numRegularDays, numBossDays, numRecoveryDays
WaveProfile.{regularWave +0x18, bossWave +0x20, recoveryWave +0x28, retaliationWave +0x30} : Wave
Wave (ScriptableObject):
  +0x18 numTrolls        +0x20 numToughTrolls   +0x28 numSquids        +0x30 numBosses
  +0x38 numKillerBosses  +0x40 numStealers      +0x48 numBossWithStealers
  +0x50 numGauntletBosses +0x58 numCrushers     +0x60 numKnights       +0x68 numLurkers
  +0x70 SpawnDuration (default 10)  +0x74 spawnOnBothSides  +0x78 type : WaveType
```

- Each `numX` is an `AnimationCurve` over the island day.
- `WaveType`: None 0, Regular 1, BossWave 2, Recovery 3, Retaliation 4, PortalDefence 5, EventWave 6, PortalProximity 7.
- `EnemyType`: TrollWeak 0, TrollMedium 1, ToughTroll 2, Ogre 3, Squid 4, Boss 5, KillerBoss 6, Stealer 7, BossWithStealer 8, GauntletBoss 9, Crusher 10, Knight 11, Archer 12, Object 13, Lurker 14.

### 1.2 Scheduling (CONFIRMED call lists, INFERRED order)

- `Director.AddCycle(startDay, n)` does the following for each day:
  - It calls `GetDayTypeForDay` (from `LandData`), `PickDays` (from `BiomeData.regularDays/bossDays/recoveryDays`), `GetTimesOfDayForDay` and `GetWaveProfileForDay`.
  - It then calls `AddDay(day, wave, timesOfDay)`, or `AddFirstDayOfSeason` on the first day of a season.
- **One scheduled wave per day.** It is the profile's wave for that day type: regular, boss or recovery.
- `AddDay` does the following:
  - It logs "Adding wave for day".
  - It picks the weather.
  - If `HasWorldAuth` and a client has caught up, it sends the day to clients (`DayToLookupIndices` → static RPC).
  - It adds the dawn, day, evening and night transition events.
  - It calls `AddWaveEvents(wave, waveAtCastle)`.
- `AddWaveEvents` uses `spawnOnBothSides` to choose between the two sides:
  - If it is set, `DirectorEvent.ScheduleWave` is called for both sides.
  - Otherwise one side is picked at random, `Random.value` against 0.5 (the constant at 0x1895337D0 = 0.5).
- `DirectorEvent.Execute` handles two wave event types:
  - `ScheduleWave` calls `Director.ScheduleWaveToday(wave, side, waveArrivalTime)`.
  - `SpawnWave` calls `EnemyManager.SpawnWave(wave, waveTargetDay +0x38, multiplierDay +0x3C, crownStealerTargetDay +0x40, side)`.
- `Director.waveAtCastle` (+0x60) is the in-game hour at which a wave should reach the castle. `EnemyManager.GetWaveTravelTime` works backwards from it.
- **Blood (red) moon** works like this:
  - `EnemyManager.HandleOnDayStart` calls `Director.GetDayTypeForDay(get_CurrentDayForSpawning())`. On a boss day it starts the `StartRedMoon` coroutine (CONFIRMED calls).
  - The red moon is therefore the boss day of the cycle table, and its wave is `WaveProfile.bossWave`.
  - The difficulty setting does not touch red-moon frequency (INFERRED; same as the ref mod's reading).
  - `Director.pauseRedMoonBetween` (FloatRange +0x30) and `get_IsRedMoonPauseTime` can hold time during the red moon.
- REF-ASSET cycle tables (2.4.3). This is the lever that sets how often red moons come:
  - Default land:
    - years 1-4: 14 regular + 1 boss + 1 recovery per season;
    - year 5: 6+1+1 twice per season;
    - years 6-8: 7+1+0 twice;
    - later years: 3-5 day cycles.
  - Dead Lands: every 8 days from year 2.
  - Norse: every 8 days from year 3.
  - Greece: season-dependent (8 to 20 regular days).

### 1.3 Building a wave: `EnemyManager.GetEnemies(Wave, targetDay, multiplierDay, daysOnCurrentIsland, logs)` (CONFIRMED)

1. The base multipliers come from `EnemyManager`'s own fields: `difficultyMultiplier` (+0x14C, "regular"), `difficultyMultiplierBosses` (+0x150) and a crusher multiplier that starts equal to regular.
2. A switch on `wave.type - 4` replaces them from `BiomeHolder.Inst.difficultyLevels[CampaignSaveData.current.difficultyLevel (+0x3C)]`:
   - Retaliation: regular = boss = `retaliationMultiplier` (+0x1C).
   - PortalDefence: regular = boss = `portalDefenseMultiplier` (+0x20).
   - EventWave: regular = boss = `eventMultiplier` (+0x24), and crusher = `difficultyMultiplierBBBCrushers` (+0x18).
   - The block-to-case mapping is INFERRED from jump order. Which fields get read is CONFIRMED.
3. Each of the three multipliers is multiplied by `Director.GetWaveRampupMultiplier(multiplierDay)`. The product is a plain `mulss` thunk at 0x180006410 (CONFIRMED).
4. `AddEnemies(type, curve, day, multiplier, list, ref log)` is called 12 times:

| Curve | EnemyType | Multiplier | Day |
|---|---|---|---|
| numTrolls | TrollWeak 0 | regular | targetDay |
| numToughTrolls | ToughTroll 2 | regular | targetDay |
| numSquids | Squid 4 | regular | targetDay |
| numBosses | Boss 5 | boss | targetDay |
| numGauntletBosses | GauntletBoss 9 | boss | targetDay |
| numKillerBosses | KillerBoss 6 | boss | targetDay |
| numBossWithStealers | BossWithStealer 8 | boss | targetDay |
| numCrushers | Crusher 10 | crusher | targetDay |
| numStealers | Stealer 7 | regular | **daysOnCurrentIsland** |
| numKnights | Knight 11 | **boss** | targetDay |
| numLurkers | Lurker 14 | regular | targetDay (Egypt only) |
| numKnights | Archer 12 | **boss** | targetDay |

5. Inside `AddEnemies`:
   - `count = toInt(curve.Evaluate(day) * multiplier)`. The conversion is a static float→int helper at 0x1819CB030 whose usym name is wrong; the ref mod reads it as RoundToInt. Not traced.
   - The Lurker rule from §0 applies.
   - If `count > 0`, it adds `count` × `new EnemyBlueprint(type, waveID)` and appends "{type} {count}, " to the log.

`GetWaveRampupMultiplier(testDay)` (CONFIRMED loads, INFERRED branches):
- It returns 1.0 (the constant at 0x1895337E0) when there is a campaign with `CurrentLand == 0` and `reign (+0x40) == 0`. Our reading is that this means no rampup on the very first island of the first reign. Verify live.
- Otherwise it takes `d = testDay - _firstVisitInReign (+0xAC)`. It evaluates `Director.rampupCurve` at `d` while `0 ≤ d <` the last key's time, and returns 1.0 after that.
- REF-ASSET: the curve rises from 0.2 on day 0 to 1.0 on day 5. So waves ease in over the first days after landing.

**Rounding matters for scaling.** Our `rules.rs` factor and any augment factor go into the float multiplier, before the conversion to int. When a curve value is 1 (one boss), every factor below about 1.5 gives the same 1 boss. Boss-tier scaling needs either factors of 1.5 or more, or a probabilistic remainder: spawn one more with probability equal to the fraction. The remainder roll must run on the host, inside our prefix.

### 1.4 Spawning (CONFIRMED)

- `EnemyManager.SpawnWave` does the following:
  - It calls `GetEnemies`, `Kingdom.ClosestSpawner(side)` and `Portal.get_canSpawnWave`.
  - With `checkOtherSideIfNoneFound`, it falls back to the other side.
  - It sends a static RPC to clients, then calls `StartRedMoon`/`ClearRedMoon` (WORLD-STATE §3).
- `Portal.SpawnEnemies(ICollection<EnemyBlueprint>, closeAfter = true, spawnDuration = 10)` queues blueprints into `_spawnQueue`, and `Portal.Update` releases them at `_spawnInterval`.
  - So `Wave.SpawnDuration` is the time over which the whole wave leaves the portal. Each enemy is `EnemyBlueprint.Instantiate(pos, parent)`: a pool spawn, replicated to clients as `PoolSpawn`.
- `EnemyBlueprint.Instantiate` is the single funnel for every enemy spawn. Callers: `Portal.SpawnEnemy`, `EnemyWaveSpawner.SpawnEnemy`, `CaveEnemySpawner.SpawnEnemy`, `CliffPortalState.SpawnEnemy`, `CaveCollapseSequence.SpawnEnemy` and `SimpleSpawner.SpawnAll`.
  - Inside it, ToughTroll gets `Troll.MakeToughTroll`, masked trolls get extra hit points, and bosses get `Boss.SetStartingLevel` (REF-ASSET reading; matches the `[Calls]` list).

### 1.5 Other wave sources

| Source | What | Lever |
|---|---|---|
| **Retaliation**. `EnemyManager.PortalDestroyed` queues it, and `Update` (host only, `Manager.HasAuth`) counts down `retaliationDelayHours` (+0x68) and calls `SpawnRetaliation`. | `SpawnRetaliation` calls `Kingdom.BecomeUnsafe` and `get_CurrentRetaliationWave` (the profile's `retaliationWave`). It reads `Stats.GetInt(...)` (INFERRED: portals destroyed, used as the curve day). Then it calls `SpawnWave`. "Darkness" (`StartDarkness`, blender state "Retaliation") pauses time until it is cleared (`ShouldPauseTime` → `Director.PauseTime`, `ClearDarkness` → `ResumeTime`). | `retaliationMultiplier`; `retaliationDelayHours`; the retaliation `Wave` curves. REF-ASSET: default retaliation is 20 trolls at count 0 and 40 tough trolls plus 6 bosses by count 20. |
| **Portal defence.** `Portal.SpawnDefenseWave`, `SpawnProximityWave` and `SpawnBBBWave` use `_defenseWave`, `_proximityWave` and `_bbbDefenseWave`, gated by `defenseSpawnCooldown`, `defenseSpawnDelay` and `defenseTriggerRange`. | They fire when players attack or approach a portal. `Portal.SpawnBehaviour` reads `BBBDefenseCooldown` (DifficultyData +0x3C). | `portalDefenseMultiplier`, `BBBDefenseCooldown`, the defence `Wave`s, and the Portal fields. |
| **Cave nests.** `CaveEnemySpawner.SpawnEnemycluster` | `clusterSize` scaled by `portalDefenseMultiplier` (+0x20, CONFIRMED read). | The same, plus the nest's blueprint type. |
| **Event / hazard spawns.** `AreaGreedRockSpawner` volleys read `eventMultiplier`. `FallingVolcanoRock` reads `eventMultiplier` and `FallingStoneToughTrollChance` (+0x38): a falling stone can hatch a tough troll. `SingleUseEnemyWaveSpawner` and `EnemyWaveSpawner` handle event waves. | Greece and Egypt hazards. | `eventMultiplier`, `FallingStoneToughTrollChance`. |
| **Endless night.** `StartEndlessNight`/`StopEndlessNight`, `isEndlessNight` (+0x124), `endlessNightWaveNum` (+0x148) | Repeated waves while the night is held (INFERRED). Saved in `EnemyManagerData`. | A ready-made "survive the night" escalation hook. |
| **Cliff portal end boss.** `CliffPortalState` with `timeBetweenEndBossSpawns` | Bosses spawn while the cave is being bombed. | `timeBetweenEndBossSpawns`. |
| **Boss puking (the "breeder").** `Boss.Puke` / `ShouldPuke` | The boss throws out `pukeAmount` trolls (`trollPrefab`, `stealerPrefab`) on `pukeCooldown`. | `pukeAmount`, `pukeCooldown`, `throwForce` (Boss fields). |
| **Floaters.** `Squid` | They fly (`flyLift`, `flyDuration`, `flyCooldown`, `baseAltitude`) and carry citizens off (`_victims`, `carryPositions`). | `moveSpeed`, `scanRange`, the fly fields, and the `numSquids` curve. |

---

## 2. The game's own difficulty settings

### 2.1 `DifficultyData` (CONFIRMED fields and readers)

There is one global list, `BiomeHolder._difficultyLevels`, turned into `difficultyLevels : Dictionary<DifficultyLevel, DifficultyData>`. The active level is `CampaignSaveData.difficultyLevel` (+0x3C): Peaceful 0, Easy 1, Normal 2, Hard 3, VeryHard 4. It is sent to clients in `WorldInfoMessage` (WORLD-STATE §6).

| Field (offset) | Read by (CONFIRMED) | Peaceful / Easy / Normal / Hard / VeryHard (REF-ASSET) |
|---|---|---|
| difficultyMultiplier (0x10) | `EnemyManager.Awake` → +0x14C; DebugTools | 0 / 0.75 / 1.0 / 1.35 / 2.0 |
| difficultyMultiplierBosses (0x14) | `EnemyManager.Awake` → +0x150 | 0 / 1.0 / 1.0 / 1.0 / 1.1 |
| difficultyMultiplierBBBCrushers (0x18) | `EnemyManager` (→ +0x154, and GetEnemies EventWave) | 0 / 0 / 0.5 / 1.0 / 1.1 |
| retaliationMultiplier (0x1C) | `GetEnemies` | 0.25 / 0.5 / 1.0 / 1.15 / 1.25 |
| portalDefenseMultiplier (0x20) | `GetEnemies`, `CaveEnemySpawner`, AchievementManager | 0.5 / 0.75 / 1.0 / 1.25 / 1.75 |
| eventMultiplier (0x24) | `GetEnemies`, `AreaGreedRockSpawner`, `FallingVolcanoRock` | 0.25 / 0.5 / 1.0 / 1.15 / 1.25 |
| portalHealthAddition (0x28) | `Portal` | 0 / 0 / 0 / 30 / 60 |
| levelSizeAddition (0x2C) | `LevelLayout` (new islands only) | 0 / 0 / 0 / 16 / 32 |
| maskedTrollHealthAddition (0x30) | `Troll` | 0 / 0 / 0 / 1 / 3 |
| BerryBushCount (0x34) | `World` | 8 / 8 / 7 / 5 / 5 |
| FallingStoneToughTrollChance (0x38) | `FallingVolcanoRock` | 0 / 0.1 / 0.1 / 0.25 / 0.6 |
| BBBDefenseCooldown (0x3C) | `Portal.SpawnBehaviour` | 60 / 70 / 50 / 30 / 28 s |
| difficultyName (0x40), allowAchievements (0x48), difficultyLevel (0x4C) | Menu, SaveDataPanel, AchievementManager | Peaceful turns achievements off |

What the vanilla tiers do and do not change:
- They change **counts** (mostly regular trolls; bosses barely), **portal health**, **masked-troll health**, **map width**, **food**, and the **cooldowns of defence and hazard spawns**.
- They do **not** change:
  - enemy HP in general;
  - enemy damage or speed;
  - how fast the curves ramp (the day axis);
  - red-moon frequency;
  - day length;
  - economy.

Those are the gaps an augment-mode tier system has to fill itself (§4).

### 2.2 Biomes, challenge islands and modes (CONFIRMED enums and fields, REF-ASSET profiles)

- `Biomes`: OakAndBirch 0, Shogun 1, Deadlands 2, Norselands 3, K80sOakAndBirch 4, Greece 5, Egypt 6. Each biome has its own `BiomeData` (day lists, `LevelConfig[]`) and, through `LandData` → `SeasonData.waveProfile`, its own wave profile.
  - REF-ASSET profiles: Default, DeadLands, NorseLands, Greece (vanilla regular and boss waves with its own retaliation), Expo, Anniversary.
- **Dead Lands** is a biome (index 2). Compared with default it has its own Regular/Boss/Retaliation waves, with more tough trolls and squids late, and faster red-moon cycles (§1.2).
- `ChallengeData.ChallengeType`: None 0, SkullIsland 1, PlagueIsland 2, DireIsland 3, TradeRoutes 4, DailyChallengeIsland 5, Rulerversary 6, SpringEdict 7.
- A challenge changes difficulty only through data:
  - its own `LevelConfig[]` / `BiomeLevelConfig[]`, and with them `LandData`, wave profiles, starting coins and income;
  - `optionalBehaviours` (flags: EndlessLands 1, StartWithDog 2, PikemenDoNotFish 4, ArchersDoNotHunt 8, KeepDoorDoesNotClose 16, StartWithWolfPup 32, PikemenAndFarmersCanEmbark 64, CursedCrownIgnoreRank 128, PlayersCanSkipRanksInMp 256, BerriesSpawnWinterCritters 512, ExtraSunny 1024);
  - `zombieMode`;
  - the rank condition lists (Bronze/Silver/Gold/**Cursed**: `ChallengeRank`, with separate MP lists).
- REF-ASSET challenge profiles:
  - **SkullIsland**: regular waves grow by one troll per day from 4. Tough trolls reach 60 by day 100. Boss waves stack squids, bosses, gauntlet bosses and bosses with stealers.
  - **DireIsland**: 50-troll and 50-tough-troll swings, and a blood moon with up to 60 tough trolls.
  - **PlagueIsland**: infected peasants (`Troll.isInfectedCitizen`, peasant troll HP 3/5).
  - **TradeRoutes**: a 319-day axis.
  - The "Cursed" rank is the game's own top-tier precedent for opt-in extra hardness.
- `RandomChallengeGeneration` builds daily challenges from a seed (`challengeSeed`, `dailyChallengeExpireDays`).

---

## 3. Enemy stats (CONFIRMED field names, REF-ASSET values)

All HP is `Damageable` (`initialHitPoints` +0x5C, `_hitPoints` +0x104, `damagedBy` mask +0x50, `useHitPoints`, `isInvulnerableInitially`). The `DamageSource` flags are:
- Troll 1, Arrow 2, BoulderFriendly 4, BoulderEnemy 8, Knight 16, Ogre 32, Bolt 64, PlayerSteed 128, Pike 256;
- Fire 512, Stealer 1024, Boar 2048, Trap 4096, Crusher 8192, Fleet 16384, GreedProjectile 32768, SerpentAttack 65536, Bata 131072, Apesh 262144.

`Damageable` has `OnPreReceiveDamage` (`PreDamageEvent`), `OnReceiveDamage`, `OnDeath` and `ApplyDelayedDamage` (damage over time).

| Kind (class) | HP | Speed fields | Damage / special | REF-ASSET values |
|---|---|---|---|---|
| Troll (greedling), `TrollWeak` | prefab HP | walkSpeed, runSpeed, chargeSpeed, lootSpeed | hitDamage; GrabLoot state (coins, `lootCrownOnly`); masks (`canHaveMask`, `maskedTrollHealthAddition`) | HP 1; walk 2 / run 2.8 / charge 3 / loot 4 |
| Tough troll, `ToughTroll` (Troll + `MakeToughTroll`) | `toughTrollHealth` | same | `toughTrollWallDamage` | HP 7 |
| Squid (floater) | prefab | moveSpeed, fly fields | carries citizens away | HP 22; move 1.3 |
| Boss, KillerBoss, GauntletBoss, BossWithStealer (`Boss`) | `LevelInfo[] levelInfos{hitPoints, hitDamage, wallHitDamage, hasMask, hasGauntlets, throwForce}` with `level` and `SetStartingLevel`, `GetLevelForHitPoints` | walkSpeed, retreatSpeed | puke (breeder): pukeAmount, pukeCooldown; bash; `crownStealerPrefab` | HP 150; walk 0.8 / retreat 2 |
| CrownStealer, `Stealer` | prefab | walkSpeed, runSpeed, jumpSpeed, jumpCooldown | goes for the crown (`lootCrownOnly`), pounces at the player | HP 10; walk 2 / run 5.5 |
| Crusher | prefab | `_walkingSpeed`, `_chargingSpeed`, `_retreatSpeed` | `_damage`, `_damageToWalls`, punt forces | HP 15; walk 2 / charge 5 / retreat 2.8 |
| GreedKnight, `Knight` type (Greece) | prefab | `_walkSpeed`, `_runSpeed`, `_lootCarrySpeed` | `_attackDamage`, block (`_blockDamageThreshold`, `_blockCooldown`) | n/a |
| GreedArcher, `Archer` type | prefab | `_moveSpeed`, `_runSpeed` | `ArrowAttack`, `_shootRange`; joins a `LooseFormation` | n/a |
| Lurker (Egypt) | prefab | the Troll set + tree climbing (`climbHeight`, `treeJumpTime`) | waits in trees | n/a |
| AnubisWarriorEnemy (Egypt quests) | prefab | walk/run | `_attackDamage`, `_blockChance` | n/a |

Theft and crown loss:
- Trolls pick up dropped coins (`Droppable.CurrentEnemyPolicy`, `enemyClaimer`, `_thiefRef`).
- A monarch who is hit drops a coin, or the crown when they have no coins (RECALL).
- `Enemy.HandleCrownLoss` decides a loss (RULES.md §1).

Mover:
- The fields are `_moveSpeed`, `_multiplier` and `_goalSpeed`, set with `SetGoal*`, `SetSpeed` and `SetSpeedMultiplier(mult, timeout)`.
- The timeout resets the multiplier, and several systems write it.

---

## 4. Other levers: portals, time, seasons, economy

**Portals (CONFIRMED fields).**
- `Portal.Type`: Regular, Cliff, Dock. `Portal.State`: Open, Closed, Crumbled, Rebuilding, Passable, Destroyed.
- HP: `Damageable` plus `portalHealthAddition`.
- Rebuild: `rebuildDays`, `chunkRebuildTime`, `RebuildSequence`.
- Self-defence: `canAttack`, `attackCooldown`, `attackRange`, `hitDamage`.
- Destroying a portal sets off three things:
  - `PortalDestroyed` (stats, retaliation queue);
  - `Kingdom.IsLandClearFromPortals`;
  - land completion (`isAffectingLandCompletion`).

**Day length (CONFIRMED).**
- `Director.secondsPerInGameHour` (+0x20) is saved in `DirectorData`.
- `ClockSpeedModifier` (+0x154), set via `AdjustTime(clockSpeed)`; the ghost steed and DebugTools use it.
- `TimesOfDay` sets dawn, day, evening and night starts and ends per cycle.
- `EGYPT_TIME_DAY_SHORTENING = 8` together with `ShouldBeShortDay` (Egypt plus `QuestType.SpringEdict` step) gives short days.
- The host streams the time to clients (static RPC 1025, `RecvHostTime`).

**Seasons (CONFIRMED).**
- Seasons come from the `LandData` tables. `Director.OnSeasonChange` and `OnWinterEnd` fire on season changes, and `LevelConfig.seasonChangeDays` is set per level.
- `World.IsWinter` is read by Farmland, Farmer, Farmhouse, Grass, River, Waterfall, WorkableTree, PopulationController and KelpieSteedAbility.
- In winter, farms stop, critters thin out and rivers freeze (REF-ASSET and RECALL).

**Economy (CONFIRMED fields).**
- `LevelConfig`: `startingCoins`, `startingGems`, `incomeMultiplier` (no reader was found by name; open), `freeBoatParts`.
- `Farmland`: `coinYield`, `farmPoints`, `_empowerExtraCoins`.
- `Merchant`: `numCoins`, `supplyTimeInHours`.
- `Deer.numCoinsDropped`.
- `Chest.currencyAmount`.
- `Wallet`: `payTaxesAbove`, `TotalCapacity`.
- `DifficultyData.BerryBushCount`.

---

## 5. What the host can scale at runtime, and co-op safety

The host is the only simulator:
- `EnemyManager.Update` starts with `Manager.HasAuth`.
- Enemy AI is switched off on clients.
- Enemies, coins and units reach clients as `PoolSpawn`/`PoolDespawn` plus CRPCs (WORLD-STATE §3, §4, §7).

So a lever is co-op safe when it changes **what the host decides** and the result reaches clients through channels that already exist. A lever that changes **how something looks** on clients needs our own replication.

| Lever | Runtime hook (host) | Co-op | Notes |
|---|---|---|---|
| Per-kind counts | prefix `AddEnemies` (already in `rules.rs`): scale `multiplier` | Safe | The tier, augment and N-player factors multiply here. Mind the rounding (§1.3). |
| Curve speed (how fast a wave grows) | prefix `AddEnemies`: scale `targetDay` (`int`, 3rd arg) | Safe | This makes waves "older" than the calendar. It is the cleanest "difficulty keeps rising" dial. Many curves fall after day 160-250, so cap the day. |
| Stealer pressure | the same, on the `Stealer` call's day (it is `daysOnCurrentIsland`) | Safe | |
| Retaliation / portal defence / event sizes | write `DifficultyData` fields on the active level, or extend our prefix to `GetEnemies` with `wave.type` | Safe | `rules.rs` already scales these through `AddEnemies`. Separate factors per wave type would need `wave.type`, which a `GetEnemies` wrapper can stash. |
| Extra waves | call `EnemyManager.SpawnWave(wave, targetDay, multiplierDay, daysOnIsland, side)` or `SpawnWaveImmediate` | Safe (vanilla sends the RPC) | `wavespawn` in ctl already does this. |
| Red-moon frequency | postfix `Director.GetDayTypeForDay` / `LandData.GetDayTypeForDay`, or a cloned `LandData` | **Check** | The client gets each day by `RecvDaySelection` (day indices). Whether the client works out the season or day type from its own `LandData` is open. A host-only table change may show a red moon on the host only. Verify before shipping. |
| Spawn pacing | `Portal.SpawnEnemies` `spawnDuration` arg (prefix), not the shared `Wave.SpawnDuration` asset | Safe | A shorter duration means a denser burst. |
| Enemy HP | postfix `EnemyBlueprint.Instantiate`: `Damageable.set_hitPoints(hp + k)` or `× f` | Safe (host decides deaths) | Do not touch `initialHitPoints`: it is pooled and would compound. `syncHP` exists; a client HP bar, if any, may show vanilla. |
| Enemy damage taken / dealt | `Damageable.OnPreReceiveDamage` or a prefix on `Damageable.ReceiveDamage` (filter by `DamageSource` or the damager's `Enemy`) | Safe | Covers armour and wall-breaking without new prefabs. |
| Enemy speed | prefix `Mover.SetGoal*` / `SetSpeed` for enemy movers, or per-instance class fields after Instantiate (restore on despawn) | Safe (positions replicate through `PositionSync`) | |
| Boss tier | `Boss.SetStartingLevel(n)` after Instantiate | Safe (INFERRED: visuals such as the mask and gauntlets must replicate) | This is the game's own elite ladder. |
| Portal HP / rebuild | `portalHealthAddition`, `rebuildDays`, defence cooldowns | Safe | `portalHealthAddition` is read when the portal sets up, so change it before the island loads. |
| Day length | `secondsPerInGameHour` / `AdjustTime` | Safe (host streams time) | Shorter days mean less daytime economy per wave. This is a strong dial. |
| Economy | prefix and postfix on `Farmland.ReceiveFarming`, `Deer.HandleOnDeath`, `Merchant.DropCurrency`; `LevelConfig.startingCoins` | Safe (coins are pooled) | Use it to squeeze income instead of only adding enemies. |
| Map width / berry bushes | `levelSizeAddition`, `BerryBushCount` | New islands only | A tier picked at the start of the run. |
| `CampaignSaveData.difficultyLevel` | not recommended | Unsafe for saves | It writes into the save, achievements and the menu. Override the values, not the level. |

**One multiplier pipeline.** Inside the one `AddEnemies` prefix, `effective = vanilla multiplier (DifficultyData × rampup) × player-count factor (rules.rs) × tier factor × run-progress factor`. Because one prefix owns the whole product, a cap applies to all of it. Today `max_multiplier` caps only the N-player factor. RULES.md §4 has no key for spawn interval, income or a separate blood-moon factor; this table shows where each would go.

---

## 6. Adding or varying enemy kinds

These are the options, ordered from safest to riskiest.

**A. Modify an existing kind after spawn (no new prefab).**
- Hook: postfix `EnemyBlueprint.Instantiate`, on the host. Roll a modifier and change that instance:
  - HP (`set_hitPoints`);
  - speeds;
  - `hitDamage` / `_damageToWalls`;
  - `damagedBy` mask;
  - scale and tint;
  - a death hook (`Damageable.OnDeath`).
- Keep a side table `{instance → modifier}` and clear it on pool despawn. Do not leave changed fields on pooled objects.
- Co-op:
  - Behaviour is host-side, so it is safe.
  - **Visual identity is not replicated.** A tint, a size or an aura needs a small mod message keyed by the enemy's dyn net id (`PoolSpawn.dynSyncID`), sent next to the pool spawn and applied on each client.
  - A late joiner needs the same in catch-up.
- Saves: enemies on an island at save time come back vanilla unless a sidecar keyed as in ECO-API §1.4 restores them. Waves are mostly gone by day, so it is acceptable to let modifiers lapse on reload.

Archetypes built on vanilla machinery:

| Archetype | Built from |
|---|---|
| Armoured | +HP; or a `ReceiveDamage` prefix that ignores the first N hits or non-perfect arrows. Vanilla precedent: tough troll and masks. |
| Fast / runner | ×speed on Troll walk/run/charge. Precedent: CrownStealer run 5.5. |
| Ranged | spawn `Archer` blueprints outside Greece, if `GetPrefab(Archer)` is non-null there (open: the prefab fields sit on the level2 `EnemyManager`, so they are probably shared across biomes). Or give trolls a thrown `GreedProjectile`. |
| Splitting | on death, `new EnemyBlueprint(TrollWeak, waveID).Instantiate(pos)` × N. Precedent: the boss puke and its `trollPrefab`. |
| Shielded | the GreedKnight block (`_blockDamageThreshold`). Or a pre-damage hook that blocks frontal arrows while an escort lives. Precedent: `Damageable.IsInBlockingFormation`. |
| Wall-breaker | ×`toughTrollWallDamage` / `_damageToWalls`; Crusher-like charge. |
| Coin-thief | Troll with `lootCrownOnly = false`, high `lootSpeed`/`lootRange`, retreats once it holds loot. Precedent: GrabLoot. A good "economy pressure" kind. |
| Floater variant | Squid with more carry slots or faster `flyCooldown`. |
| Breeder variant | Boss with higher `pukeAmount` / lower `pukeCooldown`, or a small troll that hatches greedlings. Precedent: `FallingStoneToughTrollChance` hatching. |
| Elite / champion | Bosses: `SetStartingLevel` (vanilla `LevelInfo` ladder: HP, hit and wall damage, mask, gauntlets). Others: 1-3 modifiers rolled from this table, shown by a tint. The roll rate scales with tier and run progress. |

**B. Clone a prefab into a new pool (new kind with its own look).**
- `Object.Instantiate(GetPrefab(type))`, change serialized fields and sprites, then register a **synced pool** (`Pool.prefab`, `sync`, `syncID`) on every peer in the same order.
- Pool sync ids must agree across peers. Assign them from the content registry the way ECO-API §1.4 does for prefab ids, gated by the join `mods_hash`.
- Then spawn it with our own spawn call, through `Pool.FastSpawn`, not `EnemyBlueprint`. `EnemyBlueprint.Instantiate` goes through `GetPrefab(EnemyType)`, which knows only the 9 prefab fields.
- Open: whether `PoolManager` accepts pools added after start, and how `GetPoolBySyncID` handles an unknown id on a client without the mod. The join gate must stop that case.

**C. New `EnemyType` values.**
- `GetPrefab` is a switch over the 9 fields, and `EnemyBlueprint` is saved and passed as the enum.
- Unknown values hit the default branch (result not traced) and possibly save data.
- Not recommended. Use A for behaviour and B for looks, and keep `EnemyType` vanilla underneath. The blueprint carries a base type, and our side table carries the variant.

**Wave composition with new kinds.**
- Do not add `AnimationCurve`s to `Wave`; the asset is shared.
- Take the list `GetEnemies` returns (a postfix, host only) and:
  - **replace** a share of the `TrollWeak`/`ToughTroll` blueprints with variant-tagged ones, so they spend the same count budget;
  - or **append** extras under a per-night "threat budget".
- The ref mod uses the same replace trick for cave nests (it swaps `blueprint.type` around `Instantiate` and swaps it back).

---

## 7. Notes for the tier design (inputs, not a design)

- The vanilla tiers already make a vector of dials (§2.1). VeryHard is about ×2 regular counts, ×1.1 bosses, +60 portal HP and a wider map. That is the "already hard" baseline an augment run should start from: the run starts at VeryHard values, overridden in memory and never written to `difficultyLevel`.
- The dials vanilla leaves free, and so free for tiers:
  - curve day speed (`targetDay` ×);
  - enemy HP, damage and speed;
  - elite rate;
  - red-moon frequency (once the co-op check passes);
  - day length;
  - income squeeze.
- Player power from augments grows the economy and the army. Matching threat therefore has two separate levers:
  - **volume**: counts and curve speed;
  - **quality**: elites, new kinds, HP and armour.

  Volume alone is soft against walls and archers (RECALL). Quality kinds such as the wall-breaker, the coin-thief and the floater go after what the player has built, so they answer augment power directly.
- Every runtime hook above sits on the host, where `rules.rs` already sits. Visual modifiers and red-moon tables are the two places where clients need our own replication.

## 8. Open checks (ordered by what blocks design)

1. Re-read the asset values for 27314101: `DifficultyData` in level0 `BiomeHolder`, the `Wave` curves, the `Director.rampupCurve` in level2, the `LandData` cycle tables, and the enemy prefab stats. Use UnityPy on a **copy** of `resources.assets`/`level0`/`level2`; the game folder stays untouched. REF-ASSET is from 2.4.3.
2. Find out whether clients derive the day type and season from their own `LandData` or only from `RecvDaySelection`. This blocks host-only red-moon frequency.
3. Find out what `AddEnemies` uses to turn the float into an int (round, floor or ceil), and so whether a probabilistic remainder is needed.
4. Find out whether `GetPrefab(Archer/Knight/Crusher/Lurker)` is non-null outside its home biome. Ranged and crusher variants everywhere depend on it.
5. Find out how the client handles a pool spawn of an unknown pool id, and whether `PoolManager` takes pools registered late. This blocks option B.
6. Settle the `GetWaveRampupMultiplier` branches (first island and first reign returning 1.0?).
7. Decide on Knight and Archer under `rules.rs`'s "regular" or the game's "boss" multiplier (§0.1).
