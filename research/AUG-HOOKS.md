# AUG-HOOKS: what an augment card can change in Kingdom Two Crowns, and where

Static research from the dump for the augment-draft mod (an original Kingdom mode in the draft-a-card genre; mechanics research is in `research/AUG-MECHANICS.md`, the requirements in `docs/design/AUGMENTS-REQUIREMENTS.md`). This file lists **hook points only**. It names no mod and designs no cards. Nothing was built or run.

## 0. Conventions

- **Build.** Every RVA here was looked up in `dump/index/methods.tsv` (buildid **27314101**, the current pin). Do not mix them with RVAs in WORLD-STATE.md / RESEARCH.md: those come from 27257709, and several differ (for example `Wallet.AddCurrency` is now 0x21172C0, `PayableUpgrade.Pay` 0x1DA6C20, `Kingdom.GetPlayer` 0x1BC64E0). Mod code resolves by name anyway (TARGET.md). Field offsets come from metadata (`cpp2il-diffable-cs`).
- **Labels.**
  - CONFIRMED: the field or method exists with that signature, or the ISIL call list / field access shows the stated link.
  - INFERRED: the claim that writing a value changes behaviour, where the reader of that value was not seen, plus anything read off names.
- **Where a knob lives** (column "Lives"):
  - **SO** = a ScriptableObject asset (`ArrowAttack`, `BuffData`, `Wave`, `WaveProfile`, `TimesOfDay`, `Day`). It is shared by every user for the whole process. A write changes all of them until the process exits, so it must be undone on campaign exit or a reload.
  - **Inst** = a field on a live component. Promotion (`Character.ReplaceBy`), pooling and upgrades (`PayableUpgrade.Pay` instantiates a new prefab) create fresh objects, so a per-instance write has to be reapplied on spawn (OnEnable / Awake hooks or a sweep).
  - **Prefab** = the same field on the prefab that `Holder.GetCharacterByTag` / `Holder.wallPrefabs` / `Holder.towerPrefabs` hand out. Writing it reaches every later spawn, but also persists for the process like an SO.
  - **const** = baked into code (`Wallet.PLAYER_COIN_SPEED_MODIFIER`, `CurrencyBag.OVERFLOW_LIMIT = 300`, `Payable.MAX_COIN_PRICE = 16`, `Pikeman.DEFAULT_PIKE_USES = 30`). Only a hook on the reader changes it.
- **Apply side** (column "Side"):
  - **H** = host only. Unit AI runs only with world authority: `Archer/Beggar.HandleAuthorityChange` turns the behaviour off on clients (WORLD-STATE section 3), and `EnemyManager.Update`, `Director` scheduling, recruit (`Beggar.HandleOnPickupPlayerCurrency` checks `HasWorldAuth`) and `Kingdom.SpawnStartingCurrency` are host-gated.
  - **O** = the owner's machine. Each monarch, its steed and its wallet are driven by the machine that owns that player (`Player.hasLocalAuthority` 0x220; stamina is drained in `Player.UpdateActionState`).
  - **All** = every peer must apply it the same way. Examples: payable prices (the paying client counts coins against the price it sees), and anything read in code paths that run on every peer (`Kingdom.Update` day flip).
- **Save column.** "vanilla" means a `*Data` class or `CampaignSaveData` persists the value. A card that writes it contaminates the vanilla save, so it must be applied as a hook or be reverted before the game saves. Section 5 covers sidecars.
- **Hook caveat (STATUS M1).** Small getters (`get_Range`, `get_Stamina`, `GetPlayerPrice`, `get_Price`) may be called through out-of-line copies that a detour on `methodPointer` misses. Prefer field writes. Where a hook is listed, its coverage is **unverified** until the callers are checked against usym (DUMP.md) or proven live.
- **Composition.** `rules.rs` already detours `EnemyManager.AddEnemies` (0x1A55F90) and `EnemyManager.GetEnemies` (0x1A59550) for the player-count wave factor. Card or difficulty-tier wave changes must go through the same hook (one multiplier chain, ECO-API section 2 "hook multiplexer"), not a second detour.

## 1. The monarch and the steed (per-player cards)

| Knob | Where (offset) | Lives | Side | Save | Label / notes |
|---|---|---|---|---|---|
| Walk / run speed | `Steed.walkSpeed` 0x170, `runSpeed` 0x174, `forestSpeedMultiplier` 0x178 | Inst (the ridden steed) | O | no (SteedData has no speed) | Fields CONFIRMED. That the monarch's speed comes from these is INFERRED (`Player` has no own speed field; `Player.currentSpeed` is a getter). Swapping steeds (`Player.Ride` 0x1DD5CB0) brings a new Steed, so reapply on `Ride`. |
| Stamina drain | `Steed.walkStaminaRate` 0x17C, `runStaminaRate` 0x180, `glideStaminaRate` 0x184, `standStaminaRate` 0x188, `reserveStamina` 0x18C, `reserveProbability` 0x190 | Inst | O | no | CONFIRMED that `Player.UpdateActionState` (0x1DDCA00) calls `Steed.get_Stamina` / `set_Stamina` (0x202A620) with `Time.deltaTime`. Which rate field it reads is INFERRED. `Player.DebugInfiniteStamina` (static bool) exists: a debug switch that may already do "never tire" (its reader was not traced). |
| Tired / recovery | `Steed.tiredDuration` 0x1C0, `TiredTime`, `BecomeTired()` 0x201E640, `get_IsTired` 0x2029C80; `Player.get_IsTired` 0x1DE27C0 calls `Steed.get_IsTired` | Inst | O | no | CONFIRMED (call list). `Player.TryToGallop` refuses when `Steed.get_IsTired`. |
| Eating / well fed | `canEat` 0x1A8, `eatDelay` 0x1AC, `eatFullStaminaDelay` 0x1B0, `eatDuration` 0x1B4, `onlyEatsAtNight` 0x1B8, `wellFedDuration` 0x1BC, `eatGroundTypes` 0x1D0; `Steed.Update` (0x20292F0) only counts `WellFedTimer` down | Inst | O | no | CONFIRMED fields and Update body. |
| Rear / charge | `rearingDuration` 0x1A0, `rearingCooldown` 0x1A4; `Player._rearingTimer` 0x1F0 | Inst | O | no | CONFIRMED fields. |
| Steed ability cooldown and cost | `SteedAbility._staminaCost` 0x20, `_duration` 0x24, `_cooldown` 0x2C, `_nextActivationTime` 0x54; `Steed.steedAbilities[]` 0x400; `SteedAbility.Activate` 0x20171A0, `get_IsAbilityReady` 0x20182F0 | Inst (components on the steed) | O | no | CONFIRMED fields. Subclasses: `SpeedBoost`, `BuffUnits` (`_buffData` 0x60, `_activationRange` 0x78), `DropCoins` (`_numCoinsDropped` 0x60), `DayNightSpeed` (`_dawnSpeed`..`_redMoonSpeed` 0x60-0x70), `ChargeAttack`, `ChargeFire`, `ChargeFly`, `DayNightRecolor`, `EmpowerGround`, `GlideMovement`, `JumpAttack`, `Kelpie`, `PushAttack`, `RunningAttack`, `Spit`, `SummonGhost`, `Wheelie`, `WolfAttack` (19 files). An "ability twice as often" or "ability costs no stamina" card is a field write. Granting a steed a *second* ability means adding a component (`GameObject.AddComponent` of an existing ability type) and appending to `steedAbilities`: INFERRED to work, untested. |
| Steed type and price | `Steed.steedType` 0x150; `SteedData.price` 0x20; `Steed.Pay` 0x2024650; `Farmhouse.stabledSteedCost` 0x50, `maxNumSteeds` 0x4C | Inst / vanilla save | All (pay) | **vanilla** (`SteedData`, `CampaignSaveData.steedStatuses`, `steedsUsed[]`) | CONFIRMED. Unlocking a special steed for free touches campaign unlock state, so do it through a hook on pay or price, not by writing `steedStatuses`. |
| Coin capacity | `Wallet.TotalCapacity` 0x54 (default 1000, set in `.ctor`) | Inst (one Wallet per Player) | O | no | CONFIRMED readers: `Wallet.SetCurrency` (clamp), `TryToGrabCurrency` and `SuckCurrency` (compare). The visible bag limit is separate: `CurrencyBag.OVERFLOW_LIMIT = 300` is a const, the bag tier is `CampaignSaveData.unlockedCurrencyBagType` (vanilla save), and overflow goes through `CurrencyBag.CurrencyFell` / `Player.CoinFellFromBag`. Which of these caps the monarch in practice is INFERRED; check live before a "bigger purse" card. `Player.overflowCoinsWaterProbability` 0x50 is the chance an overflowing coin falls in water. |
| Coin throw rate | `Player.timeBetweenCoins` 0x40, `timeBeforeTransaction` 0x48, `timeBeforeCancel` 0x4C | Inst | O | no | CONFIRMED fields; "pay faster" card. |
| Monarch damage / crown | `Player.damageable`, `Player.LoseCrown`, `Player.Immobilize` 0x1DCE6C0, `Player.ApplyRemoteKnockback` | Inst | O (+ host lose rule) | no | CONFIRMED signatures. Any-crown-loss rule is `rules.rs` (`Kingdom.GetCrownsLeft`). A "one free hit" card would hook `Player.LoseCrown`; it interacts with the M6 lose rule. |
| Item of power cooldown | `ItemOfPower._itemCooldown` 0x20, `_nextActivationTime` 0x78; `Player.equippedItemOfPower` | Inst | O | **vanilla** (`itemOfPowerStatuses`) | CONFIRMED fields. |

## 2. Coins and gems (income)

| Source | Where | Lives | Side | Save | Label / notes |
|---|---|---|---|---|---|
| Spawn coins or gems on the ground (a reward primitive) | `CurrencyManagerExt.SpawnCurrency(CurrencyType, Vector3, Quaternion, Transform)` 0x19D1250; used by `Kingdom.SpawnStartingCurrency(fresh, overrideCoins?, overrideGems?, centerOnCastle)` 0x1BD7380, which first checks `NetworkBigBoss.get_HasWorldAuth` | — | H | coins on the ground are saved as objects | CONFIRMED call list. Coins are pooled `DroppableCurrency`, so host spawns reach clients as `PoolSpawn` (WORLD-STATE section 4; INFERRED for this path). The safest way to pay out a "gift" card. |
| Wallet direct | `Wallet.AddCurrency` 0x21172C0 (calls `GetCurrency` + `SetCurrency` 0x211BD20), `RemoveCurrency` 0x211B730; `Player.SendWalletCurrencyCount` 0x1DD7CB0 | Inst | O | no | CONFIRMED. Writing another player's wallet from the host is not how the game syncs wallets; prefer spawning coins next to the monarch. |
| Taxes into the wallet | `Wallet.payTaxesAbove` 0x28, `PayTaxes` coroutine 0x211A640, `TryToPayTaxes` 0x211E060; `TowerTaxPayer` | Inst | H (unit wallets) | no | CONFIRMED signatures; how a unit's wallet pays coins to the monarch is INFERRED. |
| Farms | `Farmland.coinYield` 0x24, `yieldCurrencyType` 0x28, `farmPoints` 0x20, `decayInterval` 0x2C, `_empowerFarmPoints` 0x6C, `_empowerExtraCoins` 0x70; `ReceiveFarming` 0x1A8BE90, `DropCoins` 0x1A8B260, `EmpowerFarmland` 0x1A8B2F0 | Inst (prefab `Holder.farmlandPrefab`) | H | Farmland persists | CONFIRMED. `EmpowerFarmland` is an existing "empowered field" state: a card can call it. |
| Farm size | `Farmhouse.maxFarmlands` 0x24, `farmerStatueExtraFarmlands` 0x28; `CurrentMaxFarmlands` 0x1A87240 reads `GetDeityStatus(Farmer)` | Inst | H | no | CONFIRMED (ISIL: deity arg 3 = Farmer). |
| Farmer speed | `Farmer._farmTime` 0x3C, `_forageTime` 0x40; `GetModifiedWorkTime(float)` 0x1A813B0 | Inst | H | no | CONFIRMED fields. GetModifiedWorkTime has no outgoing calls (reads fields, probably the buff work modifier: INFERRED). |
| Berry bushes | `ForageableBush.coinYield` 0x38 (IntRange), `berryRespawnInterval` 0x70, `hpRange` 0x44; `DifficultyData.BerryBushCount` 0x34 | Inst / SO-like | H | bushes persist | CONFIRMED fields. |
| Banker | `Banker.dailyInterest` 0x34, `maxInterest` 0x38, `playerMaxCoins` 0x3C, `payoutPortion` 0x30, `payoutInterval` 0x40, `operatingHoursPerBiome` 0x48, `_stashedCoins` 0xB0; `WaitToPayout(Player, float)` 0x1E29E00; Banker subscribes to `Kingdom.OnDayStart` | Inst | H | **vanilla** (`BankerData.stashedCoins`) | CONFIRMED fields and subscription. Interest applied at dawn is INFERRED from the subscription. Do not write `_stashedCoins` directly (saved); change the rate fields. |
| Merchant | `Merchant.numCoins` 0x140, `currencyType` 0x144, `supplyTimeInHours` 0x148; `Merchant.Pay` 0x1CCEEB0; `MerchantSpawner._hasSpawned` 0x20; `Kingdom.RecvMerchantState` | Inst | H | MerchantSpawner persists | CONFIRMED fields. |
| Chests | `Chest.currencyAmount` 0x20, `isFixedAmount` 0x24, `currencyType` 0x38, `timeBetweenSpawns` 0x3C; `Chest.Fill(int)` 0x2466A90 | Inst | H | **vanilla** (`ChestData.coins`) | CONFIRMED. `Fill` refills a chest (animator + enable). |
| Gem chest | `PayableGemChest.infiniteGems` 0x140, `_gemsStored` 0x144, `SetupWithGems(int)`; `Kingdom._numStolenGems` 0xB8, `CampaignSaveData.storedGems` | Inst | H | **vanilla** | CONFIRMED. |
| Hunting | `Deer.numCoinsDropped` 0x20, `_yieldCurrencyType` 0x24; `Critter._yieldCurrencyType` 0x40; `Boar.killReward` 0xEC, `rewardCurrencyType` 0xF4 | Inst | H | no | CONFIRMED fields. |
| Fishing | `Fish.yieldCurrencyType` 0x38, `Fish.OnJobFinish(Fisher)`; `Fisher` is an abstract `Actor<Fisher, Fishable>` (`borderHuntRange`, `walkSpeed`) | Inst | H | ? | CONFIRMED fields; yield amount not found (section 9). |
| Gem trader / Greed loot | `GreedGemTrader`, `GreedBuybackTrader`, `Enemy.loot` 0x38 | Inst | H | ? | Signatures only. |

## 3. Units

All unit AI runs on the host (Side H). Promotion replaces the GameObject (`Character.Promote(tag)` 0x2462670 / `Promote(tool)` 0x2462B30, then `ReplaceBy`), so per-instance changes must be reapplied on spawn. The cleanest points are each class's `OnEnable`, or a post on `Character.Promote`.

| Unit | Knobs (offset) | Lives | Label / notes |
|---|---|---|---|
| Archer | `shootRange` 0x5C, `towerShootRange` 0x64, `fleeRange` 0x60, `shootCooldownTime` 0x4C, `shootCooldownWithKnightTime` 0x58, `shootPrepTime` 0x48, `min/maxAttempts` 0x40/0x44, `perfectArrowProbability` 0x78, `walkSpeed` 0x90, `runSpeed` 0x94, `coinPickupRange` 0x98, `_cooldownReduction` 0x1B0, melee `_meleeDamage` 0x26C, `_meleeCooldown` 0x268 | Inst | CONFIRMED fields. Shots go through `ArrowAttack.FireArrow` 0x1BF4BD0; the `Shoot` coroutine and `PlayerShoot` (0x19B3C90) read `GetDeityStatus(Archer)` (CONFIRMED, deity arg 0). |
| Arrow attack (shared) | `ArrowAttack._shotCooldownSeconds` 0x44 (FloatRange), `_shotMagnitude` 0x28, `_boostedShotMagnitude` 0x2C, `_maxLead` 0x30, `_maxForceError` 0x34, `_dropInWaterProbability` 0x38, `_arrowPrefab` 0x20; `get_ShotCooldownSeconds` 0x1BF6550 (calls `FloatRange.Random`), `get_Range` 0x1BF63F0 | **SO** | CONFIRMED. One asset per archer kind (`Archer._arrowAttack` 0x30, `_fireArrowAttack` 0x38). Writes are global and must be restored. |
| Arrow damage | `Arrow.hitDamage` 0x24, `perfectDamageMultiplier` 0x28, `isFireArrow` 0x2E, `damagePerTick` 0x30, `damageTicks` 0x34, `canBounce` 0x2D; `Arrow.TryDamage` 0x1BF9860 calls `Damageable.ReceiveDamage` / `ApplyDelayedDamage` | Prefab + pooled instances (`Arrow.OnEnable` 0x1BF8D70) | CONFIRMED. Simplest: write the fields in a post on `Arrow.OnEnable`, or hook `TryDamage`. Fire arrows (`isFireArrow` plus damage ticks) already exist, so a "fire arrows" card is a flag flip. |
| Knight | `_attackDamage` 0x54, `_portalDamage` 0x58, `_slashCooldown` 0x48, `_slashRange` 0x78, `_awarenessRange` 0x5C, `_attackCooldownReduction` 0x64, `_fireAttacks` 0x68, `_maxArchers` 0xB0, `_numAdditionalChargeFollowers` 0xA0, `_statueBuffSlashCooldown` 0x4C, `_statueBuffMaxCoins` 0x50; `Knight.ActivateStatueBuff` 0x1C20430 | Inst | CONFIRMED fields. **Knight durability is coins, not hit points:** `Knight.HandleOnReceiveDamage` calls `Mover.Pause` and `Wallet.set_CanGrabCoins` but not a HP write, and `ActivateStatueBuff` writes the knight wallet's `TotalCapacity` (0x54). Armour = coins held, capacity = max coins (INFERRED from those two call lists). `Knight.OnEnable` 0x1C28E00 reads `GetDeityStatus(Knight)` (CONFIRMED, arg 2). |
| Pikeman | `DEFAULT_PIKE_USES = 30` (const), `_statueBuffActive`; `Pikeman.ActivateStatueBuff` 0x1DC1BE0; `Kingdom.maxPikemenPerWall` 0x58 | Inst / const | CONFIRMED. Other pikeman stats were not listed here; `PikemanData` holds the saved part. |
| Builder (Worker) | `workTime` 0x38, `workSpeedMultiplier` 0x44, `walkSpeed` 0x30, `runSpeed` 0x34, `fleeRange` 0x3C, `attackDamage` 0x140, `attackCooldown` 0x134, `canAttack` 0x12C; `GetWorkTime` 0x214D0A0 | Inst | CONFIRMED fields. `GetWorkTime` has no calls (pure field math). `BuffType.WorkersWorkFaster` / `BuffData.WorkModifier` is the game's own speed-up. |
| Farmer | section 2 rows; `_attackDamage` 0x108, `_canAttack` 0xFC | Inst | CONFIRMED. |
| Vagrant / camp | `Beggar.walkSpeed` 0x20, `coinSpotRange` 0x28, `timeToCamp` 0x2C, `settler` 0x34; `BeggarCamp.maxBeggars` 0x20, `spawnInterval` 0x24, `hungerInterval` 0x28 | Inst | CONFIRMED. More vagrants = `maxBeggars` + `spawnInterval`. |
| Citizen house | `CitizenHousePayable._cooldownOfSpawning` 0x140, `_spawnUnit` 0x150 | Inst | CONFIRMED. |
| Others with a `Buffable` | `Berserker`, `Ninja`, `JavelinThrower` (`Shoot`, `ShouldShootEnemy`, `TryMeeleDamage`, `PlayerShoot` read `GetDeityStatus(Javelin)`), `Catapult`, `Hermit` | Inst | CONFIRMED. |
| Any unit HP | `Damageable.initialHitPoints` 0x5C, `_hitPoints` 0x104, `useHitPoints` 0x58, `_isInvulnerable` 0x100, `syncHP` 0xC8; `ReceiveDamage` 0x19D5F80 / 0x19D6030, `Reset` 0x19D7890 | Inst | CONFIRMED fields. `Damageable` is shared by units, buildings, portals and enemies, so a hook on `ReceiveDamage` needs a filter on the owner type. |

## 4. Prices and recruitment

| Knob | Where | Side | Label / notes |
|---|---|---|---|
| Any payable's price | `Payable.price` 0x20, `priceIncrease` 0x24, `_currency` 0x28, `MAX_COIN_PRICE = 16` / `MIN = 1` (consts); `get_Price` 0x1D7B570, `GetPlayerPrice(Player)` 0x1D75ED0 (calls only `IsDemolishionValid`), `UpdateCurrency(type, price)` 0x1D7ACA0 | **All** | CONFIRMED. `GetPlayerPrice` takes the player, so a per-player discount is possible there (hook coverage unverified). The paying client fills coins against the price it sees and the pay goes out as an RPC (WORLD-STATE section 2), so every peer must apply the same price or payments desync. Writing `price` changes saved state for payables whose Data saves it (SteedData.price). |
| Building upgrades | `PayableUpgrade.nextPrefab` 0x150, `cooldown` 0x160, `requiresStoneTech` 0x15A, `requiresIronTech` 0x15B, `statToIncrement`; `Pay` 0x1DA6C20; `UpgradeNow()` | All | CONFIRMED. `UpgradeNow` is an existing "upgrade for free" entry point (body not read). |
| Shops (bow, hammer, scythe, pike) | `PayableShop.maxItems` 0x160, `itemPrefab` 0x148, `_limitedNumItems` 0x19C; `Pay` 0x1D9E4A0, `Resupply`, `ScheduleResupply(int)`, `LimitNumberOfItems(int)` | All (price) / H (items) | CONFIRMED. |
| Recruit a vagrant | `Beggar.HandleOnPickupPlayerCurrency` 0x1E2EEE0 (host only: `HasWorldAuth`, then `Stats.Increment` + `Character.Promote`) | H | CONFIRMED. A recruit costs one thrown coin; "free recruit" or "recruits arrive with a tool" cards hook here (post: call `Promote(tool)` again). |
| Bombs | `PayableBombPurchase.bombPrefab` 0x148; `Pay` 0x1D6A5B0; `Bomb.perWorkerRollSpeed` 0x140, `playerPushRange` 0x14C | All / H | CONFIRMED. |
| Hermit unlock | `Hermit.Pay` 0x1B82760, `Hermit.Build` 0x1B7EE80 | All | CONFIRMED; status saved in `CampaignSaveData.hermitStatuses` (**vanilla**). |

## 5. Walls, towers, siege

| Knob | Where | Lives | Side | Label / notes |
|---|---|---|---|---|
| Wall HP | `Wall.bonusHitPointsMultiplier` 0x48, `repairRate` 0x40, `repairRateAboveMax` 0x44, `minimumIntactHitPoints` 0x4C, `level` 0x50; `GetTotalMaxHitPoints` 0x21149A0 reads `GetDeityStatus(Worker)`; wall `Damageable` | Inst / `Holder.wallPrefabs` 0xD0, `hornWallPrefabs` 0xD8 | H | CONFIRMED (deity arg 1 = Worker). `Wall.InvunerableWalls` (static) and `UpdateInvunerable` coroutine exist: a "walls immune for N seconds" card is a flag plus `UpdateInvunerableState`. |
| Tower | `Tower.level` 0x20 only; towers are `Holder.towerPrefabs` 0xE8 with a `PayableUpgrade` chain | Prefab | H | CONFIRMED that Tower holds almost no stats; HP and cost live on the prefab's components (not traced, section 9). |
| Ballista | `shootRange` 0x48, `minRange` 0x4C, `reloadWork` 0x5C, `pitchSpeed` 0xB0, `boltPrefab` 0x68 | Inst | H | CONFIRMED. |
| Catapult | `crankRate` 0x50, `crankRateIncrease` 0x84, `scanRange` 0x58, `_speedPerWorker` 0x78, `_fireAttacks` 0x165, `queuedOilBarrels` 0x160; `Catapult.Fire` 0x242BD80; has a `Buffable` | Inst | H | CONFIRMED. |
| Oil / fire towers | `OilFireArcherTower._attackRange` 0x44, `_fireArrow` 0x48; `FireTower`; `Trap` | Inst | H | Signatures only. |
| Shield walls | `Kingdom.shieldWalls`, `PayableShield` | Inst | H | Signatures only. |

## 6. Greed: waves, portals, blood moons, difficulty

| Knob | Where | Lives | Side | Label / notes |
|---|---|---|---|---|
| Wave composition | `Wave` SO: `AnimationCurve numTrolls` 0x18, `numToughTrolls` 0x20, `numSquids` 0x28, `numBosses` 0x30, `numKillerBosses` 0x38, `numStealers` 0x40, `numBossWithStealers` 0x48, `numGauntletBosses` 0x50, `numCrushers` 0x58, `numKnights` 0x60, `numLurkers` 0x68, `SpawnDuration` 0x70, `spawnOnBothSides` 0x74, `type` 0x78 | **SO** | H | CONFIRMED. Never write the curves: change counts in the existing `AddEnemies` hook (per `EnemyType`, the curve and a `multiplier` arrive as args). |
| Wave building | `EnemyManager.GetEnemies(Wave, targetDay, multiplierDay, days, log)` 0x1A59550 → `AddEnemies(type, curve, day, mult, list, ref log)` 0x1A55F90 (calls `AnimationCurve.Evaluate`, reads `BiomeHolder.difficultyLevels` and `CampaignSaveData.BiomeIndex`, builds `EnemyBlueprint(type, waveID)`) | — | H | CONFIRMED; already hooked by `rules.rs`. Blueprints are `EnemyBlueprint{type 0x10, trollRetreatAtDawn 0x14, waveID 0x18, waveType 0x1C}`, so a card can also append blueprints of a chosen type (new enemy types from the content pipeline would enter here). |
| Difficulty multipliers | `EnemyManager.difficultyMultiplier` 0x14C, `difficultyMultiplierBosses` 0x150, `difficultyMultiplierBBBCrushers` 0x154; `DifficultyData` (per `DifficultyLevel`, via `BiomeHolder.difficultyLevels`): `difficultyMultiplier`, `...Bosses`, `...BBBCrushers`, `retaliationMultiplier` 0x1C, `portalDefenseMultiplier` 0x20, `eventMultiplier` 0x24, `portalHealthAddition` 0x28, `levelSizeAddition` 0x2C, `maskedTrollHealthAddition` 0x30, `BerryBushCount` 0x34, `FallingStoneToughTrollChance` 0x38, `BBBDefenseCooldown` 0x3C | Inst / shared data | H | CONFIRMED fields. **The game already has a tiered difficulty table**: the natural base for "higher tiers" in AUGMENTS-REQUIREMENTS.md. Which field each wave path reads was not traced beyond `AddEnemies` (INFERRED). `CampaignSaveData.difficultyLevel` 0x3C is **vanilla**-saved. |
| Ramp-up | `Director.GetWaveRampupMultiplier(int day)` 0x1A1DF60 (`CampaignSaveData.CurrentLand` + an `AnimationCurve.Evaluate`); `Director.GetWaveProfileForDay` → `WaveProfile{regularWave 0x18, bossWave 0x20, recoveryWave 0x28, retaliationWave 0x30}` | SO | H | CONFIRMED call list. A clean hook for "pressure grows with augments taken". |
| Wave timing | `Director.AddCycle(startDay, n)` 0x1A193D0 (PickDays, `GetDayTypeForDay`, `AddDay`, `AddFirstDayOfSeason`), `AddWaveEvents(Wave, timeAtCastle)` 0x1A1B580, `ScheduleWaveToday(Wave, Side, arrival)` 0x1A21DC0, `waveAtCastle` 0x60, `regularDays` / `bossDays` / `recoveryDays` 0x40/0x48/0x50; `DirectorEvent.Type` {PlayTrack, PushBlenderState, SpawnWave, OpenPortal, ScheduleWave, StartSeason} | Inst | H | CONFIRMED. `ScheduleWaveToday` is a ready "send an extra wave today" call (a curse card, or the price of a strong card). Day selection reaches clients through `RecvDaySelection` 0x1A216E0, so host-side changes to the schedule sync through the game's own path (CONFIRMED that path exists; INFERRED that edits ride it). |
| Spawning | `EnemyManager.SpawnWave(Wave, targetDay, multiplierDay, days, Side, checkOther)` 0x1A5F510 (calls `GetEnemies`, `Kingdom.ClosestSpawner`, `Portal.get_canSpawnWave` 0x1E6D080, `Kingdom.get_SpawningEnabled`, sends a static RPC when a client is caught up, then `StartRedMoon` / `ClearRedMoon`) | — | H | CONFIRMED. |
| Blood (red) moon | `EnemyManager.StartRedMoon()` coroutine 0x1A600A0, `ClearRedMoon` 0x1A58C70, `isRedMoon`, `redMoon` BlenderState 0x90, `OnRedMoonStart` Action 0xC0; `Director.pauseRedMoonBetween` 0x30, `IsRedMoonPauseTime`; `EnemyManagerData.isRedMoon` | Inst | H (+RPC) | CONFIRMED that SpawnWave decides it (calls `ContainsEnemyType`, then StartRedMoon / ClearRedMoon). The exact rule (probably "the wave contains a boss type") is INFERRED. `OnRedMoonStart` is subscribable for "during a blood moon, ..." cards (`DayNightSpeedSteedAbility.OnRedMoonStart` already does this). |
| Retaliation / darkness | `retaliationDelayHours` 0x68, `_retaliationsQueued` 0xF4, `isDarkness`, `endlessNightWaveNum` 0x148 | Inst | H | CONFIRMED fields; saved in `EnemyManagerData` (**vanilla**). |
| Portals | `Portal.defenseSpawnCooldown` 0x50, `defenseSpawnDelay` 0x54, `defenseTriggerRange` 0x5C, `_proximityWave` 0x68, `_defenseWave` 0x70, `rebuildDays` 0x80, `chunkRebuildTime` 0x84, `canAttack` 0xE0, `attackCooldown` 0xE4, `hitDamage` 0xF0, `_spawnInterval` 0x13C, `Portal.DebugDisableSpawns` (static); `Open(bool holdOpen)` 0x1E68D30, `SpawnEnemy(EnemyBlueprint)` 0x1E6B710, `Crumble`; `EnemyManager.OpenPortal(Side)` 0x1A5CA50 | Inst | H | CONFIRMED. `PortalData.spawnQueue` / `rebuildTimeRemaining` are **vanilla**-saved. A "portals rebuild slower" card is `rebuildDays`. |
| Wave movement | `Enemy.GetWaveSpeedMultiplier(...)`, `EnemyManager.WAVE_CENTER_SPEED = 2` (const) | — | H | Signatures only. |

## 7. Day, night, seasons, time

| Knob | Where | Side | Save | Label / notes |
|---|---|---|---|---|
| Day length | `Director.secondsPerInGameHour` 0x20, `ClockSpeedModifier` (backing 0x154; `get` 0x1A26420, `set` 0x1A275E0), `AdjustTime(float clockSpeed)` 0x1A1B890 (calls Pause/ResumeTime and `set_ClockSpeedModifier`), `AdvanceTime(hours)` 0x1A1BA20, `AdvanceTimeTo`, `PauseTime` 0x1A1F740 / `ResumeTime` 0x1A21D90, `_timeStoppers` 0x148 | H (host advances time and sends it as static RPC 1025; WORLD-STATE section 2) | **vanilla** (`DirectorData.secondsPerInGameHour`, `clockSpeedModifier`) | CONFIRMED. `ClockSpeedModifier` is the game's own lever (the tutorial ghost uses `GhostHintData.clockSpeedModifier` / `gameSpeedModifier`). Set and clear it around saves, or reapply after load. |
| Phase boundaries | `TimesOfDay` SO: `dawnStart` 0x18 .. `nightEnd` 0x34; `Director.dayStart` 0x24, `dayEnd` 0x28; `GetTimesOfDayForDay` | H (time) / All (phase is computed from time on every peer) | SO | CONFIRMED. Longer nights = SO write (restore). |
| Seasons | `Director.OnStartSeason(Season)` 0x1A1F5E0, `OnSeasonChange` event (`add_` 0x1A26180), `_currentSeason` 0x170, `GetSeasonFromDay`; `World.currentSeason` 0x128, `IsWinter`; `Season` flags {Summer 1, Autumn 2, Winter 4, Spring 8} | H schedules, All observe | **vanilla** (`WorldData.season`) | CONFIRMED. Winter matters for food: `PopulationController.CanSpawnWinterCritters` reads `GetDeityStatus(Farmer)` (CONFIRMED). |
| Game speed | `World.SetTimeScale(float, bool local)` 0x215BC00, `World.SendTimescale` / `RecvTimescale` | H → All | no | CONFIRMED; the game already syncs a timescale. Useful to slow time while a draft is open (section 4 of the UI list). |

## 8. Existing blessing systems we can reuse

1. **Statue blessings: one central check.**
   - `CampaignSaveData.GetDeityStatus(Statue.Deity, CampaignSaveData = null)` (static, **0x1F18A60**) is what gameplay reads.
   - Deity values: Archer 0, Worker 1, Knight 2, Farmer 3, Time 4, Pike 5, Javelin 6. DeityStatus values: GemLocked 0, CoinLocked 1, Activated 2.
   - Readers, CONFIRMED with the deity argument from ISIL:
     - Archer (0): `Archer.Shoot` coroutine and `Archer.PlayerShoot`.
     - Worker (1): `Wall.GetTotalMaxHitPoints`.
     - Knight (2): `Knight.OnEnable`.
     - Farmer (3): `Farmhouse.CurrentMaxFarmlands`, `Farmhouse.Update`, `PopulationController.CanSpawnWinterCritters`.
     - Javelin (6): `JavelinThrower` (Shoot, ShouldShootEnemy, TryMeeleDamage, PlayerShoot).
     - Pike (5): `Pikeman.OnEnable`.
     - Also: `WarriorGhost`, `WarriorGhostLeader.OnEnable`, `TimedStatue.OnDayStart`, `SaveIconPanel`.
   - **A blessing card is a postfix on this one static method that answers Activated for a deity.** The vanilla save is not touched (`deityStatuses` and `StatueExpirationDay[]` stay as they are).
   - Caveats:
     - The hook must apply on every peer that runs the reader. Unit AI is host-only, so mostly H. `Farmhouse.Update` and the UI may run everywhere.
     - It is a static utility called from many sites: check usym for out-of-line copies.
     - Readers that run only at `OnEnable` (Knight, Pikeman) need `Kingdom.ActivateStatueBuffForCollection(Deity)` **0x1BB8650**, which calls `Knight.ActivateStatueBuff` / `Pikeman.ActivateStatueBuff` over `Kingdom.get_Knights` / `get_Pikemen` (CONFIRMED), to update units that already exist.
     - Expiry is `Kingdom.CheckDeityExpiration` 0x1BBD810 → `SetDeityStatus` 0x1F1BD60. It writes the save, so our blessings must not go through it.
     - `Deity` is a fixed 7-value enum, so this covers only those families.
2. **Timed buffs (`BuffData` + `Buffable`).**
   - `BuffData` SO fields: `ID` 0x18, `BuffType` 0x1C, `EffectDuration` 0x20, `OverlayColor` 0x24, `AttackCooldownReduction` 0x40, `SpeedModifer` 0x44, `WorkModifier` 0x48, `HpIncrease` 0x4C.
   - `BuffType` values: AttackCooldownReduction, FireAttacks, MovementSpeed, DamageInvulnerability, WorkersWorkFaster, HpIncrease.
   - Assets load from `Resources/Data/BuffData` through `BuffDataStorage.GetBuffData(int id)` 0x2294BC0.
   - `Buffable.ActivateBuff(BuffData)` 0x22951E0 starts `ExpireBuffRoutine(type)`, so every buff is **timed**. Receivers (`IBuffReceiver`): Archer, Knight, Worker, Farmer, Pikeman, Berserker, Catapult, Hermit and others.
   - Existing callers: `BuffUnitsSteedAbility.Activate`, `Formation.AddBuffToUnits` / `Recruit`, `ZangetsuRulerAbility`, the Hermit buff RPCs.
   - Reuse: clone an existing asset (`Object.Instantiate`) and set `EffectDuration` and the modifiers. Never edit the shared asset. Apply on the host; clients get the visuals through the owners' own RPCs (e.g. `Hermit.SendHermitBuff(int buffId)` sends the **ID**, so a cloned asset with a new ID would not resolve on clients: INFERRED risk).
   - Risks:
     - `Buffable.IsBuffActive(BuffType)` and `TryDeactivateBuff(BuffType)` suggest one active buff per type, so ours and the steed or formation buffs would overwrite each other.
     - `Formation.RemoveFormationBuffs` can strip ours.
     - "Permanent" means re-activating before expiry.
3. **Steed abilities** (section 1) are the game's per-player active-ability system.
4. **Hermits** (`HermitType` Horse, Horn, Ballista, Baker, Knight, Persephone, Fire, Demolisher) unlock building upgrades through `PayableUpgrade.passengerUpgrades` (`RequireTagUpgrade[]` 0x168) and `IsLockedForPassenger`. A card could unlock a hermit's upgrade without the hermit by hooking `IsLocked` (`Payable.IsLocked` 0x1D76700; the PayableUpgrade override exists). This is INFERRED.
5. **Other pay-for-a-boon objects:** `TimeStatue` (`_daysRemaining` 0x168, subscribes `Kingdom.OnDayEnd`), `TimedStatue` (`OnDayStart`), `AnubisStatue`, `BunnyStatue`, `MtOlympusStatue`, `UnlockNewRulerStatue`, `PayableCrownStatue`. `MasonShrine` is only a `Start()`. Their bodies were not read. Treat them as presentation precedents (pay at a monument, get a boon), not as APIs.

## 9. When to draft: day and night events

| Event | Where | Fires on | Label |
|---|---|---|---|
| **Dawn (day start)** | `Kingdom.OnDayStart` (Action, field 0x20; `add_OnDayStart` 0x1BDCD70). `Kingdom.Update` (0x1BDB780) compares `Director.get_IsDaytime` with `Kingdom.isDaytime`. On the flip to day it calls `set_isDaytime`, `Castle.RingBell`, `InterfaceOverlay.StartDayCounterShow(int)` (the "day N" banner), `CheckBecomeSafe`, then loads field 0x20 and invokes it. Night is the mirror: `BecomeUnsafe`, then field 0x28 (`OnDayEnd`). | **Every peer**: no `HasWorldAuth` in the call list, and it runs off replicated time | CONFIRMED (ISIL field loads and calls; the invoke target is ICF-folded, so "it is `Action.Invoke`" is INFERRED). Existing subscribers: Banker, Castle, EnemyManager, Fire, GreedGolem, TimedStatue, AnubisStatue(+Spawner), AutoLightRegister, SetDuatActivation. **Because it fires on every peer, the draft must be decided on the host** (roll the offer, send it) and never rolled per peer. |
| Day phase | `Director.OnDayPhaseChange(DayPhase)` (`add_` 0x1A25EE0) from `SendDayPhaseChangeEvent` 0x1A22E80 (`TimesOfDay.GetDayPhase`); `DayPhase` {Dawn, Day, Evening, Night}; `Director.lastDayPhaseTriggered` 0x108 | Every peer (INFERRED from the subscribers) | CONFIRMED signatures. Subscribers: the DayNight steed abilities, `LightDayNightChange`, `HeimdallPuzzlePillar`. Gives an "evening" slot (offer before night). |
| Calendar day flip | `Director.OnDayFlip` (`add_` 0x1A25D90); only `EnemyManager.Init` subscribes | Host schedules days (`AddCycle`) | CONFIRMED. |
| Season start | `Director.OnSeasonChange(Season)`, `OnWinterEnd` | — | CONFIRMED signatures. |
| Other edges | `Kingdom.OnCastleBuilt`, `OnBecameSafe` / `OnBecameUnsafe`, `OnBordersChanged`; `EnemyManager.OnRedMoonStart`; `Game.SailAway` 0x1AE6460 / `Game.SetCurrentLand`; `Statue.Pay` 0x1FF6520; `PayableUpgrade.OnPayableUpgraded` | various | CONFIRMED signatures. These can trigger milestone drafts (a new island, the first stone wall, a portal destroyed). |

Day counting for "every N days": `Director.TotalDaysInReign`, `CurrentIslandDays`, `CurrentSeasonDay` (getters, CONFIRMED).

## 10. Showing the choice (presentation options, ranked by feasibility)

1. **In-world offers built from existing objects.** Kingdom's only verbs are move and pay, and `Payable` already does per-player selection and paying (`Select(Player)` 0x1D79000, `TransactionStarted(Player)` 0x1D7ABE0, `PerformPay` 0x1D77630, per-player highlight and coin indicators, `GetPlayerPrice(Player)`). Each player picks by walking to an offer and paying, which also works in co-op without menus.
   - Text: `InfoText` (`SetLocalizationKey(string)`, `Hide`, `ShowRoutine`), `TextMesh` labels as `GhostHintObjectText` uses them, or the tutorial ghost (`Ghost` + `GhostHintData` with `PlayerNotPresentHintlocIdHint` etc., `clockSpeedModifier`, `gameSpeedModifier`).
   - Cost: a new payable in the world needs a net id and registration (`NetworkPostbox.RegisterObject`; `PayableUpgrade.Pay` and `ShopPlanner.CreateShop` show the pattern), and a save-safe removal. Reusing an existing payable that is already there (the statue, a shrine) by overriding its `CanPay` / `Pay` avoids spawning.
   - Localized text goes through `LocalizedText` keys, so our strings need either raw `TextMesh.text` writes or a key hook.
2. **Our own overlay** (ECO-API section 2 "UI overlay": Canvas + UnityEngine.UI built through il2cpp, the game's pixel font).
   - Each machine draws its own player's cards, and the choice is sent to the host.
   - Input: hook `Player.UpdateActionState(direction, ...)` 0x1DDCA00 and `UpdatePayState(payKey, payKeyDown, usingTouch)` 0x1DDEFC0 while a draft is open. These are the monarch's own per-frame input entry points (CONFIRMED signatures). Left and right move between cards, and holding pay picks one. `Player.SetInputRouting(bool, IUnitController, IUnitControllable)` 0x1DD8E80 is the game's input-tunnel switch, but it needs a managed `IUnitControllable`, which Rust cannot create.
   - Freeze the monarch: `Player.Immobilize(float)`.
3. **Existing game UI.**
   - `InterfaceOverlay.AddNotification(text1, text2, Action onClick, bool allowInMenu)` 0x1BA2200 queues a two-line notification popup (caller seen: `PlayfabManager`). Good for announcing a teammate's pick.
   - `InterfaceOverlay.StartDayCounterShow(int)` 0x1BA4190 is the dawn banner, so a draft can sit right after it.
   - `GenericButtonsModal` (N text lines + N buttons, returns the index; its only caller is `PlayFabFriendsListScreen`) and `Menu.ShowGenericDialog` (OK / Cancel) are Haglet-generic coroutine APIs (`IHagletReturn<HagletValue<int>, string[], string[], int, int>`). They are hard to drive from Rust, and whether that modal exists in the gameplay scene is unknown.
   - The pause menu is `Game.CheckForPause` → `Game.TryShowMenu(int, bool)`; `Menu` panels are Haglet coroutines too.
   - Use these for text only, not for the picker.
Every option must meet the repo art rule (CLAUDE.md): the game's pixel scale, point filtering, its pixel font and palette, and the game's own UI or sprite parts reused at runtime where possible. This favours option 1 (the game's own objects and TextMesh labels) and an overlay built from the game's sprites over a generic uGUI panel.

4. **Slowing the game while choosing.** `World.SetTimeScale` (synced) or `Director.AdjustTime` / `PauseTime`. In co-op a pause hits everyone, so prefer a short slow-down or no pause at a safe moment (dawn is after the night's attack).

## 11. Saves: storing picked augments

- **Game save shape** (WORLD-STATE section 5): `GlobalSaveData` (`campaigns`, `_currentCampaign` 0x38, `_currentChallenge` 0x3C, `filename` static) → `CampaignSaveData` (`reign` 0x40, `realStartDateTime` 0x1D4, `currentLand` 0x100, `currentReign` / `previousReigns`, `difficultyLevel`, `carryForward`, `StatueExpirationDay[]`, `deityStatuses`) → `IslandSaveData` (JSON + GZip per island). `CampaignSaveData.get_current` 0x1F26200.
- **Sidecar key.** Use campaign index + `realStartDateTime` (to tell a reused slot from the same campaign) + `reign`. A new reign after a crown loss resets a run, so picks should reset per reign unless a card says otherwise. Use `currentLand` if picks are per island. Challenge runs use `challengeId` / `_currentChallenge`.
- **When to write.**
  - Write when the game writes: `Filer.OnFileSaved` / `OnFileDeleted` (static delegates on `Filer`), `Filer.SaveAsync` 0x1F4EEA0 / `Filer.Save` 0x1F4F240, or `GlobalSaveData.SaveGame`.
  - Delete with the campaign: `GlobalSaveData.TryDeleteCampaign` / `CreateNewCampaign` (new campaign = clear).
  - Writes are host-only; clients never write.
- **Where.**
  - Keep the sidecar out of `Release/`. Steam Auto-Cloud syncs `LocalLow/noio/KingdomTwoCrowns/Release` (STATUS). ECO-API section 2 proposes `<save dir>/kmp/<mod>/`; if `<save dir>` is `Release/`, the sidecar would sync to the cloud as an unknown file. Decide this explicitly (a mod data dir under `%LOCALAPPDATA%/kingdom-multiplayer/` keyed as above is the conservative choice).
  - Test runs already redirect `persistentDataPath` to profiles (`testmode`).
- **Do not persist card effects in vanilla fields.** Every effect should be re-derived from the sidecar after load, as hooks or reapplied field writes, so that removing the mod leaves a clean save. Watch the fields marked **vanilla** above: `DirectorData` time fields, `SteedData.price`, `deityStatuses`, `BankerData`, `ChestData`, `EnemyManagerData`, `PortalData`, `difficultyLevel`. If a field write is unavoidable, revert it before `Filer.Save` and reapply after.

## 12. Co-op implications

- **Host authority.**
  - The host rolls every offer (seeded RNG of its own, never `UnityEngine.Random`, which the game's world RNG uses).
  - The host validates and records each pick and sends the result to all peers.
  - Clients send only "player slot X picked offer k".
- **Per-player and kingdom-wide cards apply on different machines.**
  - Monarch, steed, wallet and item cards apply on the owner's machine (O). The host still records them, and the owner applies them when it receives the host's confirmation. For a puppet monarch (P3+ via nplayer), the "owner" is whichever machine nplayer treats as the driver.
  - Kingdom-wide unit, wave and economy cards apply on the host (H). Their results replicate through the game's own paths: units' state, `PoolSpawn` coins, `RecvDaySelection`, wave RPCs.
  - Price cards and anything read on every peer (the deity check where clients run the reader, phase or UI) must be applied identically on all peers (All). They ride the same confirmation message.
- **Sync channel.** Use kmp-net mod kinds (ECO-API section 2: `MOD_RELIABLE` on BULK, not GAME). Picks and offers are small reliable messages. The full pick list must ride join catch-up: the host sends it before or with the world, as ECO-API section 2 says for sidecars.
- **Who drafts.** The draft is triggered by the host's own `Kingdom.OnDayStart` (it fires on every peer, see section 9). Per-player drafts open one picker per slot. Kingdom-wide drafts need a rule (host decides, vote, or rotate the drafting slot by day). That is a design decision, not a hook question.
- **Player count.** Wave scaling already multiplies by player count (`rules.rs`). Card-driven difficulty (AUGMENTS-REQUIREMENTS.md) must multiply into the same `AddEnemies` factor and respect `max_multiplier`.

## 13. Risks found while mapping

- ScriptableObject writes (`ArrowAttack`, `Wave`, `TimesOfDay`, `BuffData`) are process-global and survive a return to the menu. Keep an undo list.
- One buff per `BuffType` per unit (INFERRED from the `Buffable` API) means our buffs can clobber or be clobbered by steed and formation buffs.
- Promotion and upgrades replace objects. Per-instance writes need reapplication hooks on `OnEnable` / `Promote` / `PayableUpgrade.OnPayableUpgraded`.
- Small getters may be inlined or out-of-line, so hooks on them are unverified until tested.
- The `GetDeityStatus` postfix changes behaviour that the game also shows in its UI (`SaveIconPanel`), so the save-slot panel may show statues as active.

## 14. Not determined (open)

- Fishing yield amount and the fisher's job (only `Fish.yieldCurrencyType` and `Fish.OnJobFinish` were seen).
- Tower HP and the tower and wall cost chain: these live on prefab components (`Damageable`, `PayableUpgrade.price`) that were not enumerated per level.
- The exact blood-moon rule inside `SpawnWave` (which enemy type triggers `StartRedMoon`).
- Which `DifficultyData` fields each path reads (only `AddEnemies` → `BiomeHolder.difficultyLevels` was seen).
- The monarch's real coin cap: `Wallet.TotalCapacity` vs. the bag tier `unlockedCurrencyBagType` vs. `OVERFLOW_LIMIT`.
- Whether `Player.DebugInfiniteStamina`, `Wallet.InfiniteMoney` and `Wall.InvunerableWalls` (static debug flags) are still read in this release build.
- Whether `GenericButtonsModal` is present in the gameplay scene.
- Whether `Payable.GetPlayerPrice` is the price every pay path uses, and whether clients count against it.
- The bodies of `PayableUpgrade.UpgradeNow`, `TimedStatue`, `AnubisStatue` blessing and `MasonShrine`.

## 15. C0 checks (AUGMENTS.md build step C0)

Dump-only answers to the four C0 questions. Same labels as §0: **CONFIRMED** = seen in the 27314101 dump (file named), **INFERRED** = follows from it but a branch, an asset value or a runtime fact was not seen. RVAs are from `dump/index/methods.tsv` (build 27314101). Where a claim was read from the shipped `GameAssembly.dll` bytes rather than the dump, it says so; that file's sha256 matches the 27314101 line in `crates/kmp-loader/data/known_builds.txt`.

### 15.1 Who calls `Portal.Crumble`

- `Portal.Crumble(short nextObjectNetId)` (0x1E658B0) is **virtual**: it is slot 22 of `Portal`'s vtable, next to `SpawnEnemies` in slot 23 (CONFIRMED, `inspector/cpp/appdata/il2cpp-types.h`, `Portal__VTable`). Its metadata caller count is 0 because every call goes through the vtable (CONFIRMED, `ilspy-cs/Assembly-CSharp/Portal.cs` attributes).
- The vtable call sites were found by scanning the annotated ISIL for the one-short-argument virtual-invoke thunk used with slot 22. That scan covers one thunk and one slot only; a caller using a different invoke helper would be missed. It found three sites (CONFIRMED, `cpp2il-isil-annotated/Assembly-CSharp/Portal.txt`, `WorldEatingSerpent.txt`):
  1. `Portal.HandleOnDeath(GameObject killer)`: the portal's own death handler. After it refreshes the nearby payable trees, it calls `Crumble(-1)`, then `EnemyManager.PortalDestroyed(this)` (the retaliation queue). `HandleOnDeath` has no authority check of its own (CONFIRMED: no `HasWorldAuth` in its call list).
  2. `Portal.RecvCrumble()`: the client-side RPC handler. It reads one short (the next net id) and calls `Crumble(id)` (CONFIRMED). This is how a client's portal crumbles.
  3. `WorldEatingSerpent.OnDefeatedCallback()`: the serpent boss's defeat calls slot 22 with a short argument (CONFIRMED). The object it calls on is the serpent's portal (INFERRED from the field read; not traced).
- Inside `Crumble` (CONFIRMED call list): camera shake, debris, sounds, `Kingdom.RemovePortal`, `CampaignSaveData.ReignInfo.UpdateCurrentLandInfo`. Only when `NetworkBigBoss.HasWorldAuth` does it register the replacement object and send `SendCrumble(netId)` to clients. So a post-hook on `Portal.Crumble` fires **once on the host (from `HandleOnDeath`) and once on each client (from `RecvCrumble`)** (INFERRED from the two paths; whether a client's own `Damageable` can also reach `HandleOnDeath` was not traced). A host-only effect (Gem Hound's gem) must gate on `HasWorldAuth` inside the hook.
- **`WorldEatingSerpentPortal.Crumble` (0x21804A0) is a full override that does not call the base** (CONFIRMED: it has no call to 0x1E658B0; it does its own `set_state`, `Kingdom.RemovePortal` and `UpdateCurrentLandInfo`). A hook on `Portal.Crumble` therefore misses serpent portals. Hook both targets, or hook `Kingdom.RemovePortal` (0x1BD3130), which both bodies call.
- **A save load does not call `Crumble`.** `Portal.Persistent.IBehaviour.ApplyData` calls `SetCrumbleState()` (CONFIRMED caller attribute), which sets the crumbled visuals directly. Portals already destroyed in a loaded save fire no Crumble hook, which is what a "portal destroyed" draft trigger wants.

### 15.2 How a tower archer is identified

- An `Archer` has two guard-slot fields (CONFIRMED, `cpp2il-diffable-cs/.../Archer.cs`):
  - `_guardSlot` at 0x1D8 (`GuardSlot`). `SetGuardSlot(slot)` writes it and calls `GuardSlot.AssignArcher` (CONFIRMED). It means the archer has been given a slot, whether it is standing in it or still walking to it.
  - `<inGuardSlot>k__BackingField` at 0x1E0 (bool, getter `inGuardSlot`). `EnterGuardSlot` sets it to true after `AssignArcher`; `ExitGuardSlot` sets it to false (CONFIRMED: both call `set_inGuardSlot`, usym 776 at 0x181996C00). `ExitGuardSlot` also turns the archer back into a hunter and re-enables three `damagedBy` flags.
- `SetGuardSlot` copies `towerShootRange` (0x64) into the enemy scanner's `range` and `rangeBehind` (CONFIRMED, `Archer.txt`). This is the only reader of `towerShootRange` in `Archer`. **So a write to `towerShootRange` reaches an archer only the next time it is given a slot** (INFERRED: card #2 "Tall Watch" must also write `_enemyScanner` range on archers already in a slot).
- `Archer.GoToTower` is a behaviour state constant (4) next to the other state flags (CONFIRMED). It marks an archer on its way, not one in the tower.
- **Rule for "tower archer": `inGuardSlot == true`** (CONFIRMED meaning). Add "and the slot belongs to a `Tower`" if non-tower slots matter. Code alone cannot show which prefabs carry a `GuardSlot`:
  - `GuardSlot` registers itself into `Kingdom._guardSlots` (0x280) from `GuardSlot.Start`, and again from `ExitArcher` (CONFIRMED caller attributes). It is removed in `OnDestroy`.
  - `TowerTaxPayer._guardSlots` (0x20) and `OilFireArcherTower._fakeArcherGuardSlot` (0xF0) reference slots (CONFIRMED fields).
  - That every slot sits under a tower is INFERRED. Check with `GetComponentInParent<Tower>` on the slot's GameObject, or one live `kmp-rig` probe.
- `Kingdom.occupyTowerDistance` (0x5C) and `GuardSlot.useOccupyTowerDistance` (0x32) are tower-occupation knobs (CONFIRMED fields, readers not traced).

### 15.3 Out-of-line copies of `GetDeityStatus`

- `CampaignSaveData.GetDeityStatus(Statue.Deity, CampaignSaveData)` has **one native body**, at 0x1F18A60 (CONFIRMED, `index/usym_funcs.tsv`). No other usym range carries its method index (16280) as the dominant index. The one near-match, `GetSteedStatus`, is the known first-record artefact (DUMP.md pitfall).
- All callers call that address directly: 24 call sites, matching the metadata `CallerCount` of 24 (CONFIRMED, annotated ISIL plus `ilspy-cs/.../CampaignSaveData.cs`). By method:
  - `Archer.PlayerShoot`, `Archer+<Shoot>d__225.MoveNext`;
  - `JavelinThrower.ShouldShootEnemy`, `.PlayerShoot`, `.TryMeeleDamage`, `JavelinThrower+<Shoot>d__164.MoveNext`;
  - `Knight.OnEnable`, `Pikeman.OnEnable`, `WarriorGhostLeader.OnEnable`;
  - `Farmhouse.Update`, `Farmhouse.CurrentMaxFarmlands`;
  - `Wall.GetTotalMaxHitPoints`;
  - `PopulationController.CanSpawnWinterCritters`;
  - `Statue.get_deityStatus`, `TimedStatue.OnDayStart`;
  - `WarriorGhost+<Shoot>d__83.MoveNext`;
  - `DebugTools` ×2;
  - `SaveIconPanel.RefreshForSlot` ×6 (the save-slot UI).
- **One detour on 0x1F18A60 catches every reader.** The "Deity override service" in AUGMENTS.md needs no second target.
- Timing caveat (CONFIRMED readers, INFERRED effect): `Knight`, `Pikeman` and `WarriorGhostLeader` read the status only in `OnEnable`. A status that changes mid-island reaches those units only when they are next enabled. That is why `Kingdom.ActivateStatueBuffForCollection` must also be called, as AUGMENTS already plans.

### 15.4 The `SetCurrentLand` / first-dawn edge

- **`Game.SetCurrentLand(int)` (0x1AE78B0) marks a level load, not a landing.** It has three call sites (CONFIRMED by VA in the annotated ISIL):
  - two in `ProgramDirector+<_Run>d__30.MoveNext` (the boot/scene state machine);
  - one in `IslandSaveData.LoadWorldFromHostStream` (client world load).
- It sets `currentLand`, picks the biome's `LevelConfig` and handles challenge configs (CONFIRMED call list). It runs again when a save is loaded mid-island, so a "landing" trigger keyed on it alone would re-fire on every load.
- **`Kingdom.OnDayStart` is a night-to-day edge inside `Kingdom.Update`** (CONFIRMED, `Kingdom.txt`). When `Director.IsDaytime` is true and the kingdom's own `isDaytime` flag (0x368) is false, `Update`:
  - sets the flag;
  - calls `ShopPlanner.OnBorderUpdate`;
  - if `Director.CurrentIslandDays > 1` **and** `TotalDaysInReign > 1`, rings the castle bell, plays the wave-defeated sound and shows the day counter;
  - always calls `CheckBecomeSafe` and then invokes `OnDayStart`.
  
  Both "> 1" tests jump to the `CheckBecomeSafe` call. This was confirmed by reading the jump target in the shipped DLL bytes, which resolve to `CheckBecomeSafe` (0x181BBD040). So **`OnDayStart` also fires on island day 1**, just without the bell and the counter.
- **Level load seeds the flag, so loading never raises `OnDayStart`.** `Kingdom.OnLevelLoaded` sets `isDaytime` from `Director.IsDaytime` (CONFIRMED). A save loaded at noon fires no dawn edge until the next real dawn.
- **The new-island case hinges on an asset value.** `Director.Init` starts the clock at `sailInTime`, a serialized float, and sets `_islandDays = 1` (CONFIRMED). If `sailInTime` falls before `dayStart`, the first dawn on a new island is a real edge on island day 1. If it falls after, the island opens in daylight and the first `OnDayStart` is the following dawn. The value is in the scene or prefab, not in the dump (open: one live probe, or the UnityPy asset pass in research/DIRECTOR-D1.md).
- **Recommended trigger for the opening pick** (INFERRED, robust to both cases):
  - Post-hook `Kingdom.OnLevelLoaded`. If this is a new island (`Director.CurrentIslandDays == 1`, `_landedOnIslandDay` / `CampaignSaveData` "new island" state) and `isDaytime` is already true, treat the load as the dawn.
  - Otherwise wait for the first `OnDayStart` with `CurrentIslandDays == 1`.
  - Either way, record "opening pick done for land L, reign R" in the sidecar, so a reload never repeats it.
  - Related: `CampaignSaveData.ApplyRampupDays(sailingIn, newReignForIslandPostLoss, currentCampaignDay, newIsland)` is where the host stamps the landing day into `Director` (`SetIslandLandCampaignDate`, then `SetIslandLandDate`), from `ApplyToScene` (CONFIRMED calls; which flag gates which call is INFERRED). A post-hook there is a second "we just landed" signal that a mid-island load does not give, provided the `sailingIn` / `newIsland` arguments are read in the hook.

## 16. Read live while building Coinfall (2026-12-12, seeded Greece campaign, day 158)
- Vanilla values: `Steed.runStaminaRate` -0.05, `walkStaminaRate` +0.10, `standStaminaRate` +0.15 (drain negative, recovery positive); `Arrow.canBounce` true and `hitDamage` 1 on the kingdom's arrows; `Wall.bonusHitPointsMultiplier` 1.3; `Archer.towerShootRange` 8.25, `fleeRange` 6; `Farmland.coinYield` 6; `Farmhouse.maxFarmlands` 4; `BeggarCamp.spawnInterval` 120, `maxBeggars` 2; `Portal.rebuildDays` 0 on all four portals.
- No field we write is in a class's `*Data`; the game resets them with absolute values only (`Archer._cooldownReduction` and `Worker.workSpeedMultiplier` on buff end and enable).
- `UpdateActionState` and `UpdatePayState` are called from `Player.ReceiveInput`, only while the game gives the monarch the keys: in the opening of a fresh campaign they are never called and the interface canvas does not show.
- CONFIRMED live: `CurrencyManagerExt.SpawnCurrency` above the monarch (picked up), `Farmland.EmpowerFarmland(true)`, `Arrow.OnEnable` for per-arrow writes. Hooked but not seen firing: `Portal.Crumble`, blood moon edges, season edges.
- **A field write is not always an effect.** Every field Coinfall writes was checked for its readers in the ISIL. `Archer.shootRange`, `Archer.coinPickupRange`, `Beggar.coinSpotRange` and `Knight._awarenessRange` are read in `Awake` only, into a `Scanner` whose `range` and `rangeBehind` the unit then uses: the scanner's copy must move too. `Wall.bonusHitPointsMultiplier` is read by `GetTotalMaxHitPoints` only while `GetDeityStatus(Worker)` is Activated; otherwise the method returns `Damageable.initialHitPoints`.
- `Knight`'s save stores the size of its live follower list (`additionalFollowers`), not `_numAdditionalChargeFollowers`.
