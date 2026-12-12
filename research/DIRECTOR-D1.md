# DIRECTOR-D1: dump answers for DIFFICULTY.md D1 and the dump half of D4

Static research for the `director` mod (docs/design/DIFFICULTY.md §11, steps D1 and D4). It builds on research/DIFF-LEVERS.md and does not repeat it: read that first for the wave data chain, `DifficultyData`, the 12 `AddEnemies` calls and the enemy field names. This file closes DIFF-LEVERS §8 items 3 and 6, corrects one detail of §1.3, adds the power-reading inputs D4 needs, and lists what only the asset pass or a live probe can answer. Nothing was built or run.

**Labels**
- **CONFIRMED**: seen in the build 27314101 dump (file named), or in the shipped `GameAssembly.dll` bytes where the text says so. That DLL's sha256 matches the 27314101 line in `crates/kmp-loader/data/known_builds.txt`.
- **INFERRED**: follows from confirmed code, but a branch, an argument order or a runtime fact was not traced instruction by instruction.
- **REF-ASSET**: a serialized number from the 2.4.3 reference reading (DIFF-LEVERS conventions). The dump holds code only, so **no asset value in this file is CONFIRMED for 27314101**.

RVAs are from `dump/index/methods.tsv`. Mod code resolves by name.

---

## 1. D1: what the dump settles

### 1.1 The `AddEnemies` rounding helper (closes DIFF-LEVERS §8.3)

- `EnemyManager.AddEnemies` (0x1A55F90) does three things in order (CONFIRMED, `cpp2il-isil-annotated/Assembly-CSharp/EnemyManager.txt`):
  1. evaluates the curve at the day;
  2. multiplies by the float multiplier (a plain multiply thunk);
  3. converts with a helper at 0x1819CB030.
- usym names that helper `BiomeHolder.get_difficultyLevels`, which is wrong: `get_difficultyLevels` has its own body at 0x1E3C4C0. The range 0x19CB030-0x19CB104 is an out-of-line copy whose usym index is mislabelled (CONFIRMED, `index/usym_funcs.tsv`, `index/methods.tsv`).
- **The helper is `Mathf.RoundToInt` (CONFIRMED from the DLL bytes).**
  - Its instruction sequence is the same as `UnityEngine.Mathf.RoundToInt` (0x89688A0). Only the RIP-relative operands differ.
  - Both widen the float to double, call the same rounding routine (0x18000E950), then truncate the already-rounded double to int.
  - `Mathf.FloorToInt` and `Mathf.CeilToInt` call two other routines instead.
  - `System.Math.Round(Double)` (0x63C9A20) is a thin wrapper around that same routine at 0x18000E950.
  - So `count = (int)Math.Round(curve(day) × multiplier)`.
- **Ties go to the even number** (INFERRED: .NET `Math.Round(double)` defaults to banker's rounding, and il2cpp implements it that way; the routine's own instructions were not decoded). So 0.5 → 0, 1.5 → 2, 2.5 → 2, 3.5 → 4.
- Consequences for the director's `AddEnemies` product (INFERRED, arithmetic):
  - A curve value of 1 (one boss) stays 1 for any factor in [0.5, 1.5). At exactly 0.5 it rounds to **0**, and at exactly 1.5 it rounds to 2.
  - A factor of 0.5 removes a lone boss outright. A dial or `Nf` that ever lands on exactly 0.5 × an odd count loses one unit to banker's rounding.
  - The boss remainder in DIFFICULTY.md §3.5 stays needed. Run the remainder roll on the pre-rounding float in the prefix and pass a multiplier that rounds to the chosen integer, for example `(n + 0.25) / curve` rather than a value that lands on a .5 tie.

### 1.2 `GetWaveRampupMultiplier` branches (closes DIFF-LEVERS §8.6, corrects §1.3)

`Director.GetWaveRampupMultiplier(int testDay)` (CONFIRMED, `Director.txt` disassembly) works like this:

1. It returns 1.0 when a campaign exists, `CampaignSaveData.CurrentLand == 0` **and** `reign` (+0x40) `== 0`. There is **no rampup on the first island of the first reign**.
2. Otherwise, if `_firstVisitInReign` (+0xAC) `>= 0` **and** the last key of `rampupCurve` (+0x58) has a time greater than `testDay`, it returns `rampupCurve.Evaluate(testDay)`.
3. Otherwise it returns 1.0.

**Correction to DIFF-LEVERS §1.3:** the method does **not** subtract `_firstVisitInReign`. It evaluates the curve at `testDay` as given and uses `_firstVisitInReign` only as a "has landed" test. The subtraction happens in the callers:
- **Scheduled night waves:** `Director.ScheduleWaveToday` builds `DirectorEvent.SpawnWave(startDay, time, side, wave, targetDay, targetMultiplierDay, crownStealerTargetDay)` with these arguments (INFERRED order; the three getters are CONFIRMED calls right before the call):
  - `targetDay` = `CurrentDayForSpawning` (= `TotalDaysInReign`);
  - `targetMultiplierDay` = `CurrentDaysSinceFirstLandingThisReign` (= `TotalDaysInReign − _firstVisitInReign`, CONFIRMED getter body);
  - `crownStealerTargetDay` = `CurrentIslandDays`.
  
  `DirectorEvent.Execute` then hands these to `EnemyManager.SpawnWave` and `GetEnemies`. The rampup therefore runs on days since landing, as DIFF-LEVERS said, but the place to change it is the event argument or `CurrentDaysSinceFirstLandingThisReign`, not the multiplier method.
- **Other waves:** the two-argument overload `EnemyManager.GetEnemies(Wave, bool)` (0x1A5AA50) is used by `Portal` (defence and proximity waves), `EnemyWaveSpawner` and `SingleUseEnemyWaveSpawner`. It calls the five-argument `GetEnemies` with `CurrentDayForSpawning` twice and `CurrentIslandDays` (CONFIRMED calls; argument order INFERRED). So **portal and event waves pass the reign day as the multiplier day**. Past the curve's last key (REF-ASSET: day 5) that gives 1.0, so these waves get no ease-in after the first days of a reign. Both overloads go through the one five-argument body, so a single `GetEnemies` hook sees every wave.
- **`targetDay` is the reign day, not the island day.** The `Wave` curves are read on `TotalDaysInReign` (INFERRED from the argument order above), and only the stealer curve uses island days. A crew that sails on early meets a later point of the curves on the next island. This matches the "days in reign" pacing in DIFF-LEVERS but is worth stating for the director's `n`.
- **When `_firstVisitInReign` is stamped:** `CampaignSaveData.ApplyRampupDays(sailingIn, newReignForIslandPostLoss, currentCampaignDay, newIsland)`, called from `ApplyToScene`, runs on the host only. It calls `Director.SetIslandLandCampaignDate(currentCampaignDay)`, which writes `_firstVisitInReign`, and then `Director.SetIslandLandDate()` (CONFIRMED calls). Which flag gates which call is INFERRED: landing by boat or on a new island resets the rampup clock, a plain load does not. `_firstVisitInReign` and `_landedOnIslandDay` start at −1 (CONFIRMED `.ctor`) and are saved and loaded through `Director`'s persistence (`ApplyData`, CONFIRMED). Clients get them through `UpdateIslandDateFromNetwork`.

### 1.3 `DifficultyData`, `Wave` curves, rampup curve, enemy stats: what the dump can and cannot give

- **Fields and offsets: no change from DIFF-LEVERS §1.1, §2.1 and §3** (CONFIRMED there, re-checked here for the classes below).
- **Values: none are in the dump.** `DifficultyData` rows, every `Wave` curve, `Director.rampupCurve`, the `LandData` cycle tables, `Director.sailInTime` and all enemy prefab stats are serialized assets. They stay **REF-ASSET (2.4.3)** until re-read.
- The re-read is D1's asset half, and the dump cannot do it. It needs UnityPy (or similar) run on a **copy** of `resources.assets`, `level0` and `level2`, with the game folder untouched, writing a JSON the sim and the director config can load. The list to read:
  - `BiomeHolder._difficultyLevels`;
  - all `Wave` assets (`Holder._allWaves` at 0x118 lists them at runtime);
  - `Director.rampupCurve`, `Director.sailInTime` and `Director.waveAtCastle`;
  - the `LandData` → `SeasonData` → `CycleData` chain per biome;
  - the prefabs behind `EnemyManager.GetPrefab`.
- Enemy stat fields the director's `Instantiate` postfix would write (CONFIRMED offsets, `cpp2il-diffable-cs/.../<Class>.cs`; values REF-ASSET):

| Class | HP | Speed | Damage / other |
|---|---|---|---|
| `Enemy` (base) | `damageable` 0x40 | n/a | `_type` 0x48 (EnemyType), `retreatAtDawn` 0x4D, `usedForWaveSize` 0x4E, `waveType` 0x70, `waveID` 0x74 |
| `Troll` | `Damageable` (prefab); `toughTrollHealth` 0x9C | `walkSpeed` 0xB0, `runSpeed` 0xB4, `lootSpeed` 0xB8, `chargeSpeed` 0xE0 | `hitDamage` 0xD8, `toughTrollWallDamage` 0xA0, `canHaveMask` 0x98 |
| `Boss` | `levelInfos` 0xF8 (`LevelInfo[]`: `hitPoints` +0x1C, `hitDamage` +0x20, `wallHitDamage` +0x24, `hasMask` +0x18, `hasGauntlets` +0x19, `throwForce` +0x10), `level` 0xF0 | `walkSpeed` 0x9C, `retreatSpeed` 0xA0 | `hitDamage` 0xD8, `wallHitDamage` 0xDC, `pukeAmount` 0xAC, `pukeCooldown` 0xA8, `pukePlayerRange` 0xA4 |
| `Squid` | prefab | `moveSpeed` 0xA0 | fly fields (DIFF-LEVERS §3) |
| `Crusher` | prefab | `_walkingSpeed` 0xB8, `_chargingSpeed` 0xA8, `_retreatSpeed` 0xB4 | `_damage` 0xC4, `_damageToWalls` 0xC8 |

The crown stealer's class is not `Stealer` (there is no `Stealer.cs`). DIFF-LEVERS §3 names it "CrownStealer"; its file was not re-checked here.

---

## 2. D4, dump half: what the host reads for power

`P_army` and `P_def` (DIFFICULTY.md §3.3) come from `Kingdom` (at `Managers` +0x58; `Managers.Inst` is a singleton). The full per-unit table, including counts' offsets inside `HashSet` and `List`, is in research/COUNTER.md §1. It is the same data, and the counter mod and the director should share one reader. The power-specific points:

### 2.1 Army sets: when a unit is in or out

- Every unit set is filled from the unit's own `OnEnable` and emptied from its `OnDisable` (CONFIRMED caller attributes in `ilspy-cs/.../Kingdom.cs` for `Add*` / `Remove*`):
  - `_archers` 0x200, `_javelinThrowers` 0x208, `_workers` 0x210, `_knights` 0x218, `_stableKeepers` 0x220, `_farmers` 0x228, `_beggars` 0x230, `_pikemen` 0x2C8, `_berserkers` 0x2D0;
  - plus `_characters` 0x1F8 (every `Character`).
  
  So a set holds the **enabled** instances. A pooled or despawned unit leaves it, and a unit promoted through `Character.ReplaceBy` leaves with its old object and joins with its new one (INFERRED from the enable/disable pairing).
- **Pikemen are complete on the host and absent on clients.** `Pikeman.OnEnable` runs `Fisher.OnEnable`. Then, when `NetworkBigBoss.IsOnline` is true and `HasWorldAuth` is false, it disables its own component and skips `AddPikeman` (CONFIRMED calls and the `set_enabled(false)`; the branch polarity is read from the jump order, so INFERRED but consistent). The host and solo play register every enabled pikeman. A client registers none.
- **Workers:** `Worker.OnEnable` calls `AddWorker` with no authority branch before it (CONFIRMED). A worker crewing a ballista or catapult stays a `Worker` and stays in `_workers` (INFERRED: crewing is a `Workable` job, not a type change). So `_workers.Count` is all builders including siege crews. Telling the crew apart needs the worker's current `Workable` (`Actor<Workable>` base; field not traced).
- **Knights include squires.** A squire is a `Knight` component on a GameObject tagged `"Squire"` (CONFIRMED: `Character.OnEnable` tests `CompareTag("Squire")`; `Knight.OnKnightPromote(Knight squire, Knight newKnight)`). DIFFICULTY counts a squire as a knight, so `_knights.Count` is the right number.
- **No `Kingdom` set exists for** ninjas (`Ninja : Fisher`, only in `_characters` and the fishing tracker), hermits (public `hermits` list at 0x170, not units), bakers or ballistas (CONFIRMED by the field list). The `P_army` table's "ninja 2" needs a `_characters` scan for a `Ninja` component.
- **Archer, knight and javelin count getters lie on clients by design.** `get_ArcherCount`, `get_KnightCount` and `get_JavelinThrowerCount` return the host-sent `_receivedArcherCount` (0x3A8), `_receivedKnightCount` (0x3B0) and `_receivedJavelinThrowerCount` (0x3AC) when `HasWorldAuth` is false, and the set's `Count` otherwise (CONFIRMED). The director is host-only, so it can call the getters or read the sets directly. Same answer.

### 2.2 Defence: walls, towers, siege

- **Walls:** `Kingdom._walls` (0x278, `HashSet<Wall>`, filled from `Wall.Start`), plus `_orderedWalls` (0x320, `Sided<List<Wall>>`, per side, ordered outward). `Wall.level` 0x50 is the tier, and HP is `Wall._damageable` 0x80 (CONFIRMED fields). `Wall.GetTotalMaxHitPoints` folds in `bonusHitPointsMultiplier` 0x48 and the Worker deity (AUG-HOOKS §5). The removal path for `_walls` was not traced.
- **Towers:** `Kingdom._towers` (0x298, `HashSet<Tower>`). `Tower.OnEnable` adds, and `Tower.OnDisable` removes through `Kingdom.DestroyTower(Tower)` (CONFIRMED). `Tower.level` 0x20 is declared `[Range(1, 6)]` (CONFIRMED attribute).
- **Towers have no hit points** (CONFIRMED, closes the "tower HP" open item in AUG-HOOKS §14 and DIFFICULTY §3.3):
  - `Tower` has three instance fields (`level`, the RPC header, an RPC index) and no `Damageable` reference.
  - Its only ways to be destroyed are `IDestructiblePlayerStructure.DestroyPlayerStructure` and `DestroyTower(short)`. The callers of those are player demolition (`Payable.IsDemolishionValid`) and the World-Eating Serpent's structure attack (`WorldEatingSerpent._destructibleStructuresInRange`).
  - Greed pressure on a tower shows up only as damage to its archers.
  - So `P_def`'s "tower 2 per level" is the whole tower term. There is no HP fraction to weigh.
- **Siege:**
  - Catapults are one per side in `Kingdom.catapults` (0x140, `Sided<Catapult>`).
  - Ballistas have no `Kingdom` field. Each registers as a `Workable` (`Ballista.OnEnable` → `Kingdom.AddWork`), so they are reachable only through `workTracker` (0x260) or a scene scan.
  - Both are `Workable` subclasses (CONFIRMED). An unmanned engine is still counted by these sources, so whether to weigh crew is a design choice.
- **Guard slots:** `Kingdom._guardSlots` (0x280). A tower's archers are the archers whose `inGuardSlot` is true (research/AUG-HOOKS.md §15.2). That is a cheap "manned towers" term if the director wants one.

### 2.3 Day inputs the director reads

| Need | Source (CONFIRMED) |
|---|---|
| Reign day `n` (curve day) | `Director.get_TotalDaysInReign` (host: `CampaignSaveData` total game days; client: `_networkDaysInReign` 0xB4) |
| Days since landing (rampup day) | `Director.get_CurrentDaysSinceFirstLandingThisReign` |
| Island day | `Director.get_CurrentIslandDays` (`_islandDays` 0xA8) |
| Dawn edge | `Kingdom.OnDayStart` (research/AUG-HOOKS.md §15.4: fires on island day 1 too; a load never fires it) |
| Day type (regular / boss / recovery) | `Director.GetDayTypeForDay(day)`, used by `EnemyManager.HandleOnDayStart` for the red moon (DIFF-LEVERS §1.2) |

---

## 3. Open (needs the asset pass or a live probe, not more dump reading)

1. Every asset value in §1.3: `DifficultyData` rows, `Wave` curves, `rampupCurve` keys, `LandData` cycles, `sailInTime`, `waveAtCastle`, enemy prefab stats. Use UnityPy on a copy (DIFF-LEVERS §8.1).
2. The il2cpp rounding routine's tie rule: confirm 0.5 → 0 with one decode of 0x18000E950 or one live `call` of `Mathf.RoundToInt(2.5)` through the rig's command channel.
3. Whether a client's `Damageable` death reaches `Portal.HandleOnDeath` (AUG-HOOKS §15.1). It matters only if the director reacts to crumbles client-side.
4. Which flag in `ApplyRampupDays` gates `SetIslandLandCampaignDate` versus `SetIslandLandDate`.
5. The `_walls` removal path, and whether a destroyed wall stays in the set at level 0.
6. Which prefabs carry a `GuardSlot` (are all of them under a `Tower`?).
