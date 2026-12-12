# STEED-PREFABS: what the dump says about steeds, their ids, spit and arrow firing, and critters

ECOSYSTEM step **3a** (dump research for the reskinned steed, mod 3, and the inputs mods 4 and 5 need). Static research only: build 27314101, read from `dump/` (gitignored) with the DUMP.md recipe. The game was not launched. Behaviour is described in our own words; no method body is reproduced.

Labels:
- **CONFIRMED**: seen in the dump: a declared enum value, field, offset or signature (`cpp2il-diffable-cs`), a string literal or a tagged call in the method's annotated ISIL (`cpp2il-isil-annotated`).
- **INFERRED**: reasoned from the order of calls, from field loads whose arithmetic was not traced line by line, from names, or from Unity's documented behaviour.

Each claim names its source file. Short names: **D** = `dump/cpp2il-diffable-cs/DiffableCs/Assembly-CSharp/`, **I** = `dump/cpp2il-isil-annotated/Assembly-CSharp/`, **S** = `dump/ilspy-cs/Assembly-CSharp/` (used only for its `[Calls]` lists, never for bodies).

**What the dump cannot say.** Prefab contents (which children, renderers, sprites, clips and component values a given steed prefab carries) are asset data, not code. The dump only shows which components the code *requires* and which children it *looks up by name*. Sprite, clip and canvas numbers below come from the asset research (`research/SPRITES.md`, `research/SPRITES-ASSETS.md`), not from the dump, and are marked as such. Which prefab carries `SpitSteedAbility` was a live probe; section 9 has the answer (3c).

Corrections to earlier docs, found here:
- `Steed.Awake` collects its abilities with `GetComponents<SteedAbility>`, the non-children lookup (CONFIRMED, I `Steed.txt`); that it runs on the steed's own GameObject is INFERRED (the receiver was not traced). ECO-CONTENT §1.1 had "collected from children, INFERRED".
- `SteedType` has **46 real values** (0-45) plus `INVALID = -1` and `Total = 46`. SPRITES.md §3.1 and SPRITES-CODE.md §1 list 38 names; that was a partial list. CONFIRMED, D `SteedType.cs`.
- The stable's steed lookup is the `Farmhouse` **`SteedGathering` coroutine**, not `Farmhouse.Awake` (ECO-CONTENT §1.1 lists `Farmhouse.Awake` from a `[Calls]` list). CONFIRMED, I `Farmhouse_NestedType__SteedGathering_d__28.txt`.

---

## 1. SteedType values

CONFIRMED, D `SteedType.cs`. 32-bit enum.

| Value | Name | Value | Name | Value | Name |
|---:|---|---:|---|---:|---|
| -1 | INVALID | 15 | Barrier | 31 | Spider |
| 0 | Bear | 16 | Bloodstained | 32 | TheChariotDay |
| 1 | P1Griffin | 17 | P2Wolf | 33 | TheChariotNight |
| 2 | Lizard | 18 | P2Griffin | 34 | Pegasus |
| 3 | Reindeer | 19 | P2Warhorse | 35 | Donkey |
| 4 | Spookyhorse | 20 | P2Stag | 36 | MolossianHound |
| 5 | Stag | 21 | Gullinbursti | 37 | Chimera |
| 6 | Unicorn | 22 | Sleipnir | 38 | RainbowPony |
| 7 | P1Warhorse | 23 | Reindeer_Norselands | 39 | Camel |
| 8 | P1Default | 24 | CatCart | 40 | Crocodile |
| 9 | P2Default | 25 | Kelpie | 41 | LargeBlackCat |
| 10 | HorseStamina | 26 | DayNight | 42 | Scarab |
| 11 | HorseBurst | 27 | P2Kelpie | 43 | Scorpion |
| 12 | HorseFast | 28 | P2Reindeer_Norselands | 44 | ChariotEgypt |
| 13 | P1Wolf | 29 | Hippocampus | 45 | SkeletonHorse |
| 14 | Trap | 30 | Cerberus | 46 | Total |

- `Trap` (14) and `Barrier` (15) are steed types although they read like spit objects; `Barrier` is also a `ManualAttackObject` subclass name (ECO-CONTENT §3). INFERRED that these two are legacy or special entries.
- Prefab paths: `SteedX.GetPrefabPath(SteedType)` holds 46 `Resources` path literals under `Prefabs/Steeds/` (for example `Warhorse P1`, `Warhorse P2`, `Horse Regular`, `Horse Regular P2`, `Lizard`, `Kelpie`, `Kelpie P2`, `Greece/Chimera Greece`, `Egypt/Scarab_Egypt`, `Egypt/Skeleton Horse Stamina Egypt`), plus `Beetle`, `Gamigin` and `Golem`, which have no `SteedType` name of their own, and a fallback message "unassigned steed value, defaulting to horse". CONFIRMED (literals), I `SteedX.txt`. The exact value-to-path pairing is a jump table that was not traced entry by entry; pairing by name is INFERRED. Its only caller is `LoaderPlayer.SetAppearance` (CONFIRMED, I `LoaderPlayer.txt`).

## 2. Every use of `SteedType.Total` (46) and of the last value (45)

`Total` is a compile-time constant, so it appears as the immediate 46 (or 45 as an inclusive switch bound). Search: every method in I whose type file mentions `SteedType` (31 types, list from S), plus every `new T[46]` allocation in all of I. Stack-fill prologues (an immediate 46 used as a repeat count to fill the stack with a debug pattern) were found in `SteedSpawn`, `PayableBorderBanner`, `Kingdom`, `ChallengeData`, `GlobalSaveData` and `Mover`, and `UNetRouter` passes a byte 46 as a string-building argument (INFERRED a `.` character); none of these are uses of `Total`.

| Where | What it does with 46 / 45 | Label, source |
|---|---|---|
| `CampaignSaveData` constructor | allocates `steedStatuses` (offset 0x58) as 46 `SteedStatus` entries and `steedsUsed` (0xE8) as 46 bools | CONFIRMED, I `CampaignSaveData.txt` |
| `CampaignSaveData.VerifyStatusArrayLengths` | resizes `steedStatuses` and a bool array (INFERRED `steedsUsed`, the only 46-bool array) to 46 (also the per-reign `steedStatuses` copies in its reign-info list); the same method resizes hermits to 8, rulers to 32 (0x20), items to 13, quests to 19 and deity statuses to 7 | CONFIRMED (resize calls with 46), I `CampaignSaveData.txt` |
| `CampaignSaveData.GetPlayerSteedType(int player)` | walks types 0 to 45 and returns the first whose status is `Ridden` (3) for that player, else `INVALID` | CONFIRMED (loop bound 46, compare with 3, return -1); "first match" order INFERRED, I `CampaignSaveData.txt`. This is the method ilspy shows with a compare against `Total` (S `CampaignSaveData.cs`) |
| `Farmhouse.<SteedGathering>` coroutine | walks types 0 to 45; for each unlocked one it fetches the prefab with `GetSteedByType`, instantiates it at the stable, registers it under `SteedTypeToCode`'s fixed id, sends `Kingdom.SendFreeSteedSpawn` and calls `SetSteedStatus` | CONFIRMED (loop bound and call list), I `Farmhouse_NestedType__SteedGathering_d__28.txt` |
| `Stats.Init`, `Stats` `ApplyData` and `RetrieveData` | allocate `_steedStats` (0x28) as 46 ints (rides per steed type) | CONFIRMED, I `Stats.txt`, D `Stats.cs` |
| `NetworkPostbox.SteedTypeToCode` | switch with upper bound 45; any other value takes the default branch | CONFIRMED, I `NetworkPostbox.txt` |
| `SteedX.GetPrefabPath` | switch with upper bound 45; default logs and falls back to a horse path | CONFIRMED, I `SteedX.txt` |
| `ProgramDirector.<_Run>` | stores 45 and 46 at offset 0x10 of an object | INFERRED not a `Total` use: 0x10 is the coroutine state field in this dump's iterator classes, so these are state numbers (the method is over the ISIL size limit, DUMP.md) |
| `DebugTools.OnButtonGetRandomIslandStats` | passes 45 to `Stats.SetStat` / `GetStat` | a `Stat` enum value, not a steed type (CONFIRMED call, I `DebugTools.txt`) |

Guards that use the **array length**, not the constant (so they grow with an array but never accept a mod type unless the array grows):
- `CampaignSaveData.IsValidSteedType`: true when 0 <= type < `steedStatuses` length. Called only from `SetSteedStatus` and `SetSteedUsed`. CONFIRMED, I `CampaignSaveData.txt`.
- `Stats.IncrementSteedsRode(SteedType)`: same bounds check against `_steedStats` length before counting. Callers: `Steed` (S `[Calls]`). CONFIRMED, I `Stats.txt`.

**Completeness:** INFERRED complete. A method in a type that never names `SteedType` and compares a loose int with 46 would not be found by this search.

**What this means for a mod `SteedType` (100+):**
- `GetSteedStatus` and `GetSteedUnlocked` index `steedStatuses` with **no** `IsValidSteedType` guard (CONFIRMED, I `CampaignSaveData.txt`), so a mod type reaching them hits the runtime's array bounds check (an exception, INFERRED from IL2CPP array access). The ECOSYSTEM §2.6 prefixes on these methods are required, not optional.
- The stable never gathers a mod steed (loop stops at 45), `GetPlayerSteedType` never returns one, and ride stats are silently skipped. A mod steed that must live in a stable needs its own gathering step.
- `SteedTypeToCode` returns -1 for it, so the fixed-id postfix (ECOSYSTEM §2.5.3) is needed before any `RegisterObject`.

## 3. Callers of SteedTypeToCode, GetSteedStatus, GetSteedByType (and neighbours)

Found by the call tags in I (direct calls), cross-checked against S `[Calls]` lists, and against usym tags for out-of-line copies (none found for these four methods). CONFIRMED unless marked.

**`NetworkPostbox.SteedTypeToCode(SteedType) -> short`** (I `NetworkPostbox.txt`): a jump table over 0-45; out-of-range values return -1. The dump's ISIL shows 44 distinct code constants (912-996, 0x390-0x3E4) plus -1, but not which value takes which branch, because the table itself is data. That table was read from the installed `GameAssembly.dll` (read-only, at the table address the ISIL names; numbers only):

| Value | Type | Code | Value | Type | Code |
|---:|---|---:|---:|---|---:|
| 0 | Bear | 912 | 23 | Reindeer_Norselands | 970 |
| 1 | P1Griffin | 916 | 24 | CatCart | 971 |
| 2 | Lizard | 917 | 25 | Kelpie | 972 |
| 3 | Reindeer | 918 | 26 | DayNight | 973 |
| 4 | Spookyhorse | 919 | 27 | P2Kelpie | -1 |
| 5 | Stag | 913 | 28 | P2Reindeer_Norselands | -1 |
| 6 | Unicorn | 914 | 29 | Hippocampus | 981 |
| 7 | P1Warhorse | 915 | 30 | Cerberus | 982 |
| 8 | P1Default | 923 | 31 | Spider | 989 |
| 9 | P2Default | 924 | 32 | TheChariotDay | 983 |
| 10 | HorseStamina | 930 | 33 | TheChariotNight | 984 |
| 11 | HorseBurst | 931 | 34 | Pegasus | 988 |
| 12 | HorseFast | 932 | 35 | Donkey | 985 |
| 13 | P1Wolf | 940 | 36 | MolossianHound | 987 |
| 14 | Trap | 954 | 37 | Chimera | 986 |
| 15 | Barrier | 959 | 38 | RainbowPony | 996 |
| 16 | Bloodstained | 960 | 39 | Camel | 936 |
| 17 | P2Wolf | 961 | 40 | Crocodile | 947 |
| 18 | P2Griffin | 962 | 41 | LargeBlackCat | 944 |
| 19 | P2Warhorse | 963 | 42 | Scarab | 948 |
| 20 | P2Stag | 965 | 43 | Scorpion | 941 |
| 21 | Gullinbursti | 968 | 44 | ChariotEgypt | 945 |
| 22 | Sleipnir | 969 | 45 | SkeletonHorse | 949 |

- **`P2Kelpie` (27) and `P2Reindeer_Norselands` (28) have no fixed id: they share a branch that returns -1**, the value out-of-range types also get. So a P2 kelpie or P2 Norselands reindeer registered through this method gets id -1 (INFERRED consequence; worth checking against nplayer's steed remap). Unused codes inside 912-996 (for example 920-922, 925-929, 933-935) are not handed out by this method.
- Source for the pairing: not the dump but the 46-entry jump table in the installed `GameAssembly.dll` of build 27314101 (read-only), followed to each branch's constant. CONFIRMED for this build only; mod code must not hard-code it (TARGET.md).



| Caller | Use (INFERRED from neighbouring calls) |
|---|---|
| `SteedSpawn.SpawnSteed(Steed)` | host registers a freshly spawned shrine steed (`RegisterObject`, `CRPCStamp.Setup`, log "Registered steed '{0}' with ID {1}") |
| `SteedSpawn.Pay()` | same id for the steed bought at the shrine |
| `Farmhouse.<SteedGathering>` | id for each steed the stable instantiates |
| `Player.Ride(Steed, bool replace, bool applyToCampaign)` | registers the steed the player now rides (log "Player {0}s new steed '{1}' does not have a CRPCStamp!"); also builds a `PlayerModel` with the steed type |
| `Player.UpdateLocalPlayerModel()` | `PlayerModel` with the steed type |
| `UNetRouter.SendPlayerData()` | `PlayerModel` from `GetPlayerSteedType` (what a joiner is told each player rides) |
| `CampaignSaveData.ApplyCompanions(...)` | registering steeds brought along on a new reign or on sailing in |
| `StagSpawnerHelper.SpawnSteed()` | the stag spawner's steed |
| `DebugTools.SpawnPrefab(...)` | debug spawning of a steed prefab |

The N-player code already hooks this method (`nplayer.rs`, ECOSYSTEM §2.5.4).

**`CampaignSaveData.GetSteedStatus(SteedType) -> SteedStatus`** (no guard, see §2): `CampaignSaveData.ApplyCompanions`, `PegasusAnimationHelper.StartPetrifyInternal`, `StagSpawnerHelper.CheckShouldAllowSecondStag`, `SteedSpawn.get__hasSpawned`.

**`BiomeSpecificAssets.GetSteedByType(SteedType) -> Steed`** (I `BiomeSpecificAssets.txt`): checks `ChallengeData.Current` first (custom challenge steeds, INFERRED), then `objectSteedTypePairs.TryGetValue`, then applies the biome prefab swap (`GetPrefabSwap<Steed>`); on a miss it logs "Couldn't find steed of type: {0} Defaulting to Horse Regular". Callers: `CampaignSaveData.ApplyAppearance`, `Farmhouse.<SteedGathering>`, `Kingdom.RecvFreeSteed`, `Player.OverrideAppearance`.
- `Kingdom.RecvFreeSteed` reads the steed type from the network as **one byte** (`ByteBuffer.ReadByte` before `GetSteedByType`; the pairing of that byte with the type is INFERRED). A mod range of 100-255 fits; above 255 does not.
- `BiomeSpecificAssets.InitializeSteedTypePairs` **clears** `objectSteedTypePairs` and refills it from the `biomeSteeds` list (keyed by each steed's `steedType`). Called from `InitializeAssets`. So a mod entry put only into the dictionary is lost the next time assets initialise; appending the mod template to `biomeSteeds` survives a refill (INFERRED).

**Neighbours** (same method):

| Method | Callers |
|---|---|
| `GetSteedUnlocked` (unlocked = status position at least `Roaming`, INFERRED from compares with 2 and 3) | `Farmhouse.<SteedGathering>`, `Steed.SetMode` |
| `SetSteedStatus` (guarded) | `CampaignSaveData.CheckForSteedlessRuler`, `DebugTools.SpawnPrefab`, `Farmhouse.<SteedGathering>`, `GlobalSaveData.CreateChallengeSaveData`, `Player.Ride`, `StagSpawnerHelper.SpawnSteed`, `SteedSpawn.Pay`, `SteedSpawn.SpawnSteed` |
| `SetSteedUsed` (guarded) | `Steed.SetMode` |
| `GetPlayerSteedType` | `CampaignSaveData.ApplyAppearance`, `CampaignSaveData.CheckForSteedlessRuler`, `GlobalSaveData.CreateChallengeSaveData`, `Loader.GetPlayerOverrideSteed`, `Loader.ShowProgress`, `Loader.UpdatePlayerAvatars`, `Loader.<ShowPlayer>`, `PlayfabAnalytics.EventIslandStarted`, `UNetRouter.SendPlayerData` |

`SteedStatus` = position (`SteedPosition`: GemLocked 0, CoinLocked 1, Roaming 2, Ridden 3, Spawning 4), player, land, hasBeenRidden. `SteedMode` = Free 0, Player 1, Loader 2, Stabled 3. CONFIRMED, D `SteedStatus.cs`, `SteedPosition.cs`, `SteedMode.cs`.

## 4. Steed classes and what they carry

**Classes.** There is one steed class, `Steed : Payable, Persistent.IBehaviour, IAnimReceiver`; nothing derives from it. Behaviour differences come from `SteedAbility` subclasses on the same GameObject (18: BuffUnits, ChargeAttack, ChargeFire, ChargeFly, DayNightRecolor, DayNightSpeed, DropCoins, EmpowerGround, GlideMovement, JumpAttack, Kelpie, PushAttack, RunningAttack, SpeedBoost, Spit, SummonGhost, Wheelie, WolfAttack) and from helper components (`SteedAnimHelper`, `GriffinAnimHelper`, `PegasusAnimationHelper`, `SteedWaveShaderAnimator`, `BiomeSteedAudioSwapper`). CONFIRMED, D (class declarations; no `: Steed` subclass exists).

**Components `Steed.Awake` requires or reads** (CONFIRMED, I `Steed.txt`, by the generic method tags):

| Kind | Component |
|---|---|
| required (the game's `Require.Component<T>` helper) | `SpriteRendererFX`, `Rigidbody2D`, `Persistent`, `Mover`, `FixedTransform`, `Animator`, `AnimationSync` |
| read if present (`GetComponent<T>`) | `PositionSync`, `AudioEventsHelper` |
| abilities | `GetComponents<SteedAbility>()` (non-children; same GameObject INFERRED) → `steedAbilities` (0x400) |
| children by name | `Rider Offset Anchor` → `riderAnchor` (0x468), `Passenger` → `Passenger` property (0x458) |
| child by tag | `PhysicalCollider` → `_physicalCollider` (0x350) |

Pooled spawns and saves also need a `CRPCStamp` (shrine, stable and ride paths log an error without one, CONFIRMED strings in I `SteedSpawn.txt`, `Farmhouse_...SteedGathering...txt`, `Player.txt`).

**Rider visuals.** `Steed.InitializeBiomeSpecificRulers` asks `RiderData` for the current biome's monarch list (`GetBiomeMonarchs`) and, for each `MonarchType`, instantiates `RiderData.GetRiderPrefab(type)` under the rider anchor, sets its local position, records it in `_riderObjectPairs` (0x480) and `_steedRiders` (0x478), and collects each `RiderCrown`'s `SpriteRenderer` into `_crowns` (0x408); it logs "Current Biome Assets have not been Initialized" if the biome assets are missing. `SetActiveRiderVisual(MonarchType)` turns one of those on and the rest off and re-runs the rider's `BiomeSpriteSwapper`. CONFIRMED (calls and literal), I `Steed.txt`; "one on, rest off" INFERRED. So the rider layers are **per steed instance, per biome**, made at `Awake` from `RiderData` (this answers SPRITES §3.1's open "which component assigns rider controllers per steed": `RiderData` prefabs placed by `Steed`).

**Serialized fields a pack may tune** (CONFIRMED names and offsets, D `Steed.cs`): `walkSpeed` 0x170, `runSpeed` 0x174, `forestSpeedMultiplier` 0x178, `walkStaminaRate` 0x17C, `runStaminaRate` 0x180, `glideStaminaRate` 0x184, `standStaminaRate` 0x188, `reserveStamina` 0x18C, `rearingDuration` 0x1A0, `rearingCooldown` 0x1A4, `canEat` 0x1A8, `eatDuration` 0x1B4, `onlyEatsAtNight` 0x1B8, `wellFedDuration` 0x1BC, `tiredDuration` 0x1C0, `attractsDeer` 0x1D4, `wanderRange` 0x1D8. Look fields: `recolorToCoatOfArms` 0x1DC, `coatColor` 0x1E0, `maneColor` 0x1F0, `coatColor2` 0x200, `additionalSpriteRenderers` (array of `SpriteRendererFX`) 0x228, `crownlessRecolourable` 0x308, `hierarchyAnimator` 0x300, `breathPuff` (Animator) 0x2F0, `reins` 0x220, `bannerHolder` 0x310, `cargoHolder` 0x318, `frontFoot` / `backFoot` 0x2E0 / 0x2E8. The steed's type is `steedType` 0x150. Animator parameter hashes are statics `APRear`, `APEat`, `APPuff`, `APSpeed`, `APIsBorn`, `APSpit`, `APManualAttack`.

**Save data.** `Steed.RetrieveData` builds a `SteedData` (steedType 0x10, mode 0x14, plus home position, hasBeenRidden, price per ECO-CONTENT) and reads `CurrentMode`; `ApplyData` reads one back and calls `SetMode`. CONFIRMED (calls), I `Steed.txt`, D `SteedData.cs`.

**Sprites and renderers per prefab (asset research, not the dump).** Warhorse P1: root `SpriteRenderer` with material `Pow-Recolor` and Animator `player_warhorse` (an override of `player_king`); children `Rider Offset Anchor`, `Passenger` (`Placeholder`, `BannerHolder`), `Foot Front`, `Foot Back`, `Puff` (Animator `horse_puff`), `[VFX] ActivateBuff`, particles `Well Fed Sparkles` and `Brake Dust`; components include `BuffUnitsSteedAbility`, `BiomeSpriteSwapper`, `BiomeAnimationSwapper`. Frames 64x64, pivot (0.5, 0), 32 PPU; clips idle 31 keys / 15 drawings, walk 16/8, eat 38/14, gallop 12/12, rearing 13/13. Source: SPRITES-ASSETS.md §4 and SPRITES.md §3.1. The `body_map` and the warhorse frame map (`tools/frame_maps/warhorse.toml`) use these numbers.

## 5. SpitSteedAbility

Signatures and fields (CONFIRMED, D `SpitSteedAbility.cs`; base `SteedAbility` in D `SteedAbility.cs`):
- `SpitSteedAbility : SteedAbility, IRPCable` (it registers RPCs, so it must stay on any clone, ECOSYSTEM §2.5.1).
- Fields: `_spitPrefab` (GameObject) 0x60, `_maxNumberOfSpit` (int) 0x68, `spitOverwriteProtocol` (None 0, Replace 1, Ignore 2) 0x6C, `_spitOffset` (Vector3) 0x70, `_useForce` (bool) 0x7C, `_spitForce` (Vector2) 0x80, `_ignoreAnimation` (bool) 0x88, `_renderersHiddenOnAttack` (SpriteRenderer array) 0x90, then runtime state (`_activeManualAttackObjects`, `_networkSoftSimulator`, `_parentHeaderRef`, two RPC indices).
- Methods: `Activate()` (override), `Deactivate()`, `OnRiderActionStateChanged(old, new)`, protected `OnSpitEnd()`, public `SpawnSpit(Transform pointOfSpawn) -> Transform`, public `ChangeSpitPrefab(GameObject newPrefab, Vector3 spitOffset)`, `DespawnSpitOverMax(int)`, `DespawnAllManualAttackObjects()`, `SendOnSpitEnd` / `RecvOnSpitEnd`, `SendTryHideAttackRenderers` / `RecvTryHideAttackRenderers`, a `CooldownRoutine` coroutine.
- Base `SteedAbility` fields: `_staminaCost` 0x20, `_duration` 0x24, `_controlMovement` 0x28, `_isAutomaticAbility` 0x29, `_blocksPlayerPaymentWhenActive` 0x2A, `_cooldown` 0x2C, `abilitySound` 0x30, `_steed` 0x38, `_rider` 0x40, `_animator` 0x48; public `ManualAttack()`, `ManualAttackDone()`, virtual `OnSetSteedMode`, `SetAnimation(int)`.

Flow (I `SpitSteedAbility.txt`):
- `Activate` runs the base activation; with `_ignoreAnimation` set it calls `OnSpitEnd` and `SendOnSpitEnd` at once, otherwise it sets the spit trigger on the Animator and forwards it to peers (`Steed.PassthroughAnimationSend`). It also plays the ability sound following the steed. CONFIRMED calls; branch reading INFERRED.
- `OnSpitEnd` (also an animation event name on spit clips, e.g. `player_lizard_spit`, `kelpie_special`, per SPRITES.md §3.1) runs only with world authority (`NetworkBigBoss.get_HasWorldAuth`): it trims old spit objects (`DespawnSpitOverMax`), calls `SpawnSpit` with **the ability's own Transform**, or with the clone ruler's Transform when the steed has a `CloneRulerAbilityBehaviour`, records the result as a `ManualAttackObject`, and hides `_renderersHiddenOnAttack`. CONFIRMED calls; "own or clone" INFERRED from the `get_Clone` checks.
- **Spit origin:** `SpawnSpit` takes the given Transform's position, adds `_spitOffset` with its x mirrored by the sign of the Transform's lossy scale (the steed's facing), spawns `_spitPrefab` there, mirrors the spawned object's local scale to the facing, and with `_useForce` pushes it with `_spitForce` and sends the velocity to clients (`Rigidbody2D.AddForce`, `NetworkSoftSimulator.SendVelocity`). CONFIRMED: reads of the position, of the offset field 0x70, of `lossyScale` / `localScale`, of `_useForce` 0x7C and `_spitForce` 0x80, and the two calls. The exact mirroring arithmetic is INFERRED.
- `ChangeSpitPrefab` despawns active spit objects, then writes `_spitPrefab` and `_spitOffset`. CONFIRMED (field writes at 0x60 and 0x70). Callers: `KelpieSteedAbility.SetWinterState` only. `SpawnSpit` callers: `SpitSteedAbility.OnSpitEnd` and `ChargeFireSteedAbility.<AttackRoutine>` (Sleipnir; it holds a `SpitSteedAbility` in `_spit` 0x78). `KelpieSteedAbility` holds one in `_spitAbility` 0xA8. CONFIRMED, I and D.

For mod 4 this means: the "fire origin" of a spit steed is the ability component's Transform plus `_spitOffset`. Moving bullets to a named emit point can be done by setting `_spitOffset` (public setter: `ChangeSpitPrefab`) or by calling `SpawnSpit` with a Transform placed at the emit point (INFERRED; both need the 3c/mod 4 live probe).

## 6. ArrowAttack.FireArrow

Signatures (CONFIRMED, D `ArrowAttack.cs`): `ArrowAttack : ScriptableObject` (asset menu "Kingdom/Data/ArrowData").
- public `FireArrow(GameObject source, GameObject target, bool isPerfectShot, bool forceHighShot = false, bool isBoostedShot = false, bool isJavelinShot = false)`
- public `FireArrow(GameObject source, Vector2 targetPos, bool isPerfectShot, bool forceHighShot = false, bool isBoostedShot = false)`
- private `FireArrowInternal(GameObject source, Vector3 arrowPosition, bool isPerfectShot, Vector2 shootForce)`
- private `BestShot` (three overloads) and `BestShotInternal`; internal `CanHit`; public `CanJavelinHit`; property getters `Range`, `ShotCooldownSeconds`, `PrepShootSound`.
- Fields: `_arrowLength` 0x18 and `_arrowGravity` 0x1C (computed in `OnValidate`), `_arrowPrefab` (Arrow) 0x20, `_shotMagnitude` 0x28, `_boostedShotMagnitude` 0x2C, `_maxLead` 0x30, `_maxForceError` 0x34, `_dropInWaterProbability` 0x38, **`_arrowOriginOffset` (Vector2) 0x3C**, `_shotCooldownSeconds` (FloatRange) 0x44, three sounds.

**How the fire origin is chosen** (I `ArrowAttack.txt`): both public overloads read `source`'s Transform position and the target's position (the target object's Transform, or `targetPos`), take `Math.Sign` of the horizontal difference (which side the target is on), and read `_arrowOriginOffset`'s x and y. The origin is then the source position plus the offset, with the offset's x multiplied by that sign, so the arrow leaves on the side facing the target. They aim with `BestShot` from that origin and hand origin and force to `FireArrowInternal`. CONFIRMED: the two position reads, the `Sign` call, two loads from offset 0x3C (x, then y at +4), the int-to-float conversion and multiply of the sign, the `BestShot` and `FireArrowInternal` calls. The formula as a whole is INFERRED from that sequence.

`FireArrowInternal` spawns the arrow at the given position under `World.gameLayer`, handles perfect shots and drop-in-water, plays the shot sound, applies the force with `Rigidbody2D.AddForce`, and, with world authority and a caught-up client, sends the velocity (`NetworkSoftSimulator.SendVelocity`). CONFIRMED calls. The spawn helper itself is unnamed (pool spawn, INFERRED, as in ECO-CONTENT).

Callers of the public overloads (CONFIRMED): `Archer.FireArrow(int direction, bool perfectShot)`, `JavelinThrower.FireArrow(int, bool, bool)`, `WarriorGhost.FireArrow(int, bool)`, `GreedArcher.OnAnimAttackShoot()`, `GreedTurret.OnAnimAttackShoot()`.

For mod 4: there is **no separate fire-origin Transform**. The origin is `source`'s position plus a per-asset offset, mirrored toward the target. To fire from an emit point, pass a `source` GameObject placed at the emit point with a cloned `ArrowAttack` whose `_arrowOriginOffset` is zero (INFERRED). Only the private `FireArrowInternal` takes a position directly; calling it skips aiming. This replaces the "fire-origin Transform" fallback in ECOSYSTEM mod 4 and SPRITE-STUDIO §2.6 with a concrete plan, still to be proven live.

## 7. Critter fields named in ECOSYSTEM mod 5

CONFIRMED, D `Critter.cs`, `CritterSeasonTypes.cs`, `BiomeSpecificAssets.cs`, `Pool.cs`, `Persistent.cs`; behaviour from I `Critter.txt`.

| Field | Owner, offset | Note |
|---|---|---|
| `walkSpeed` (float) | `Critter` 0x20 | private serialized |
| `recolor` (Gradient) | `Critter` 0x28 | in `Awake`, if the gradient has colour keys, the critter takes a colour from it at a random point (`Gradient.Evaluate` at `Random.Range`); where the colour is applied is INFERRED (its `SpriteRendererFX`) |
| `_yieldCurrencyType` (CurrencyType) | `Critter` 0x40 | on death (`HandleOnDeath`) the critter spawns that currency (`CurrencyManagerExt.SpawnCurrency`), drops it and counts a stat. `CurrencyType`: Coins 0, Gems 1, Crown 2, Skulls 3, Shades 4, Merchandise 5, Candle 6, Egg 7 |
| other fields | `Critter` | `specialSoundEmmiters` 0x30, `specialSoundsFrequencyMinMax` 0x38, `_damageable` 0x48, `_petrifiable` 0x50, `_animator` 0x60, `_animSync` 0x68, `_mover` 0x70, `_habitat` (FloatRange) 0x78, `_spriteFX` 0x88, `_sprite` 0x90 |
| required by `Critter.Awake` | | `Damageable`, `Mover`, `Petrifiable`, `SpriteRendererFX`, `SpriteRenderer` (required); `AnimationSync`, `Animator` (read if present) |
| spawn tables | `BiomeSpecificAssets` | `springCritterTypes` 0x60, `summerCritterTypes` 0x68, `autumnCritterTypes` 0x70, `winterCritterTypes` 0x78, each a `CritterSeasonTypes` (ScriptableObject) with `prefab` (GameObject array) 0x18 and `spawnChance` (int array) 0x20 |
| pool | `Pool` | `prefab` 0x20, `preload` 0x28, `sync` 0x2C, `syncID` (short) 0x2E, `capacity` 0x30, `expendable` 0x34; statics `poolsByPrefab`, `poolsByPersistentPath` |
| save path | `Persistent` | `path` (string) 0x28 |

- `Critter` has no subclasses; `Deer`, `Boar` and other wildlife are separate classes (CONFIRMED, D). A new critter is a clone of a `Critter` prefab.
- `Critter` is not an `IRPCable` (its interfaces are `IAuthorityReq`, `IAnimReceiver`, `IPushable`, `IPetrifiable`), so a critter clone has no CRPC ids of its own to keep stable; pool `syncID` is what must match (CONFIRMED interface list, D).

## 8. Open after 3a (live probes)

- ~~Which steed prefabs carry `SpitSteedAbility`~~: answered live, section 9. No warhorse carries it; the chain gun clones the warhorse (`[base] prefab = "P1Warhorse"`) and fires from mod 4's own code.
- ~~The recolour key rule~~: answered live at the level packs need (which `Steed` colour field paints which part), section 9. Which texel value selects a channel inside the shader is still not decoded; the weapon-layer recolour stays off (decision 24) until mod 4 needs it.
- Whether an `ArrowAttack` clone with a zero origin offset fired from a placed `source` lands bullets on the emit point.
- Whether mod 100+ steed ids survive `Kingdom.RecvFreeSteed`'s one-byte type on a client (content stays single player, so not reached yet).
- How the game registers a P2 kelpie or P2 Norselands reindeer, given `SteedTypeToCode` returns -1 for both (section 3), and whether nplayer's steed remap has to cover them.

## 9. Live probe results (3c, content mod `probe_steeds` / `probe_recolor` / `recolor_test`)

Run run-1797067818 (one solo instance, loader from the 3c worktree; Player.log exception lines 0). Read with the test-only commands in `crates/kmp-loader/src/content.rs`. Prefabs are read through `Resources.Load(SteedX.GetPrefabPath(type))`, so no `Awake` ran on them; abilities through `GetComponentsInChildren(SteedAbility)`.

**Which prefabs carry which ability** (CONFIRMED live; every ability sits on the prefab's root GameObject):

| Ability | Steeds (SteedType names) | `_spitPrefab`, `_spitOffset`, other |
|---|---|---|
| `SpitSteedAbility` | Lizard | "Spit Pool", (2, -0.12, 0) |
| | Trap (beetle) | "Grubs", (-1.8, 0, 0) |
| | Barrier (golem) | "Barrier", (1.5, 0, -0.9) |
| | Sleipnir | "Sleipnir_Sparks", (1.5, 0, 0); together with `ChargeFireSteedAbility` |
| | Kelpie, P2Kelpie | "Kelpie_Wave", (0, 0, -0.9); together with `KelpieSteedAbility` |
| | Spider | "SpiderWeb", (-1.8, 0, 0) |
| | Donkey | "Merchandise", (-0.21875, 1, -1.5), `_ignoreAnimation` true, `_useForce` true; together with `DropCoinsSteedAbility` |
| `BuffUnitsSteedAbility` | P1Warhorse, P2Warhorse, MolossianHound | (no spit) |

So a "warhorse that spits" needs either a spit steed clone showing warhorse frames (the runtime frame remap, not built) or a warhorse clone with its own firing code. Mod 3c ships the second shape for the recolour proof, and `packs/steeds-extra/content/chaingun.toml` now names `P1Warhorse` as its base.

**The warhorse prefab** (CONFIRMED live): prefab "Warhorse P1", path `Prefabs/Steeds/Warhorse P1`; `coatColor` #37271d, `maneColor` #16120f, `coatColor2` #00000000, `recolorToCoatOfArms` true; material "Pow-Recolor", shader `Custom/PowerSprite2`, keywords BLOCKSEMISSIVE_ON RECOLOR_ON ETC1_EXTERNAL_ALPHA PIXELSNAP_ON _SHINY_OFF; idle sprite `player_warhorse_idle_0` (47x36 rect). The shared material's own defaults are `_RecolorA` #ff0000, `_RecolorB` #ecbdbc, `_RecolorC` #0000ff (read in run-1797068962). Other materials seen: Sleipnir uses Pow-Diffuse (no recolour), Kelpie Pow-Emissive-Recolor, Stag and Unicorn Pow-Recolor-TransparentGlow.

Game colours read from other steed prefabs (a palette for packs; CONFIRMED live): P1Default coat #979cab, mane #3b3b52; Reindeer_Norselands coat #dbcab1, mane #a11717, coat2 #8e734c; HorseStamina coat #968b5f; RainbowPony coat #4fa4b8, mane #92e8c0, coat2 #cc2f7b.

**Colour fields to channels to parts** (the rule packs use):
- CONFIRMED (code, `Steed.Awake`): `maneColor` goes to the renderer's `recolorA`, `coatColor` to `recolorB`, `coatColor2` to `recolorC` (`SpriteRendererFX` setters). With `recolorToCoatOfArms`, `Steed.Start` / `SetMode` and `OnCoatOfArmsChanged` overwrite channel A with the coat-of-arms colour.
- CONFIRMED live (ridden warhorse, one channel set to a pure colour at a time with `recolor_test`, screenshots diffed): channel A paints the caparison cloth (196 changed screen pixels), channel B the horse's coat: legs, tail and mane (364 pixels). Channel C changed nothing visible on the warhorse. The armour plates and head keep their own colours.
- INFERRED: the output is multiplicative, key grey times channel colour times biome light. With B pure green, white-key texels gave (5, 198, 11) on screen and #aaaaaa-key texels (5, 135, 11), a ratio of about 0.68 = 0xaa/0xff. The raw texels of the 47x36 rect are greys (#aaaaaa 133, #ffffff 61, #d5d5d5, #eaeaea, ...) and blue-grey armour colours, with 582 part-transparent texels. Which texel property selects channel A versus B inside the shader (alpha, or the ETC1 external alpha texture) is not decoded.
- CONFIRMED live (run-1797068962): a clone whose `Steed` fields were set before `Awake` gets the colours through the game's own path: the renderer's instanced material read `_RecolorA` #a11717, `_RecolorB` #979cab after `Awake`, with `recolorToCoatOfArms` false.

## 10. Arrow attacks and their prefabs (mod 4 probe, run-1797098070, build 27314101, Greece; CONFIRMED live)

| `ArrowAttack` asset | Arrow prefab | Sprite px | Shot speed | Gravity scale | Pool sync id |
|---|---|---|---|---|---|
| `Archer_OakAndBirch_ArrowAttack` | Arrow | 8x4 | 10 | 1 | 2 |
| `Archer_Greece_ArrowAttack`, `Warrior_Ghost_Greece_ArrowAttack` | Sling Bullet | 3x3 | 12 | 1.5 | 102 |
| `Archer_OakAndBirch_FireArrowAttack` | Fire Arrow | 15x3 | 10 | 1 | none loaded |
| `Archer_Greece_FireArrowAttack` | Fire Sling Bullet | 3x3 | 12 | 1.5 | 113 |
| `GreedArcherAttack` | GreedProjectile | 5x5 | 8 | 0.5 | 107 |
| `JavelinThrower_Egypt_JavelinAttack` | Javelin | none | 27 | 1 | none loaded |

- All are loaded whatever the biome, so a pack's `arrow` base works in Greece too. None carries `Persistent`. All hit for 1 except the javelin (14). Arrows use the damage source Arrow (2), the greed one 32768.
- Materials: `Pow-Diffuse`, except GreedProjectile: `Pow-Emissive`. Rigidbody mass 1 on the Arrow.
- The warhorse's `BuffUnitsSteedAbility`: cooldown 20 s, stamina cost 0, duration 0.
- `Rigidbody2D.collisionDetectionMode` has no setter left in this build (stripped).
- A round that meets the kingdom's own intact wall stops there (the game's arrow rule; archers lob over it). 40 rounds into a level 5 wall took none of its 520 hit points.
- A pool made by `PoolManager.CreatePoolFor` is not in the manager's own list (no update, no reset, no status to joiners), and it reuses a cached object only when that object has a network header: an unsynced pool clones every time, so the spent objects must be destroyed (`gun.rs` does).
