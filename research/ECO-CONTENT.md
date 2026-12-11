# ECO-CONTENT: can mods add steeds, enemies, critters and a villager counter?

Static research only. Nothing was built or launched. Source: `dump/` (game build 27314101, Unity 6000.3.8f1), read through the DUMP.md recipe (`ilspy-cs` for fields and `[Calls]`, `cpp2il-isil-annotated` for real bodies, `index/methods.tsv` to check which engine methods survived stripping). The RVAs below come from `dump/` and only hold for 27314101. Mod code resolves everything by name at runtime (TARGET.md).

Labels: **CONFIRMED** = a declared field, enum, constant or signature, a string literal in the method, or a call in the ISIL/disassembly. **INFERRED** = drawn from names, from ilspy pseudo-bodies, from Unity's documented behaviour, or from the shape of a call list.

---

## 0. Headline

1. **New content has to be runtime clones of existing prefabs, not editor-built AssetBundles.** The managed `UnityEngine.AssetBundle` class was stripped from this build. Only `AssetBundleRequest` / `AssetBundleCreateRequest` / `...UnloadOperation` / `...RecompressOperation` survive in `UnityEngine.AssetBundleModule`, and `methods.tsv` has no `AssetBundle.LoadFromFile` / `LoadAsset` (CONFIRMED in both `dump/` and `dump-27257709/`). Getting that route back means rebuilding a managed wrapper around native icalls. That is reconstruction work and it still needs the matching 6000.3.8f1 editor to build bundles.
2. **Everything a clone-and-reskin pipeline needs is in the build** (CONFIRMED, `methods.tsv`):
   - `Object.Instantiate(Object)` and its overloads, `Object.DontDestroyOnLoad`, `Object.set_hideFlags`, `GameObject.SetActive`, `GameObject.AddComponent(Type)` / `GetComponent(Type)`;
   - `Resources.Load(String[, Type])`, `Resources.LoadAll`;
   - `Texture2D(Int32, Int32)` and the other public ctors, `Texture.set_filterMode`, `Texture2D.Apply`, `SetPixels32`, `Texture.get_isReadable`. **`GetPixels` / `GetPixels32` are stripped**; only `GetPixelBilinear`, `GetRawTextureData<T>` and `ReadPixels` remain, and `Graphics.Blit` is gone too;
   - `Sprite.get_pivot` / `get_rect` / `get_packed` / `get_texture`, `SpriteRenderer.get_sprite`, `Renderer.get/set_sharedMaterial`, `Component.GetComponentsInChildren(Type)` and `GameObject.GetComponentsInChildren(Type, Boolean)`;
   - `ImageConversion.LoadImage(Texture2D, Byte[])` (PNG decode);
   - every `Sprite.Create` overload (including `SecondarySpriteTexture[]`), `Sprite.get_pixelsPerUnit`, `SpriteRenderer.set_sprite`;
   - `AnimatorOverrideController(RuntimeAnimatorController)`, `SetClip`, `ApplyOverrides`.
3. **New sprite animation clips cannot be authored at runtime.** `AnimationClip` keeps only 22 methods: ctor, frameRate, length, flags. There is no `SetCurve` (CONFIRMED absent in both dumps), and Unity never allowed sprite (object-reference) curves outside the editor anyway (INFERRED from Unity docs). New art therefore goes in by **remapping sprites frame by frame on top of an existing clip**, not by building new clips (section 2).
4. **No new managed classes.** The mod is native Rust with no managed-code injection (STATUS.md decision). So new behaviour such as a chain gun or a new enemy AI is native code. It either drives existing components (`ArrowAttack.FireArrow`, `Damageable.ReceiveDamage`, `Scanner`, `Mover`) or hooks existing methods and filters on "is this one of our instances". Writing a class injector in the style of Il2CppInterop's `ClassInjector` would lift this limit; that is a large separate piece of work.
5. **Sync-safe recipe: "vanilla base + data overlay".** A content mod keeps the base prefab's component set (no `IRPCable` added or removed) and changes only sprites, stats and serialized fields on all peers. Then:
   - CRPC function ids stay identical, because `CRPCHeader.RegisterComponents` assigns them by component and registration order;
   - pool `syncID`s are unchanged;
   - saves fall back to the base type when the mod is removed.

   Mod state that the game cannot carry travels on our own kmp-net channel, keyed by the game net id (sections 5 and 6).

---

## 1. How content is defined and spawned

### 1.1 Steeds

- **Type:** `enum SteedType`, with INVALID = -1, Bear = 0 ... SkeletonHorse = 45, Total = 46 (CONFIRMED). Per-player variants are separate values: `P1/P2Griffin`, `P1/P2Warhorse`, `P1/P2Wolf`, `Stag/P2Stag`, `Kelpie/P2Kelpie`, `Reindeer_Norselands/P2Reindeer_Norselands`, `P1Default/P2Default`.
- **Prefab paths:** `SteedX.GetPrefabPath(SteedType)` returns `Resources` paths such as `"Prefabs/Steeds/Warhorse P1"`, `"Prefabs/Steeds/Lizard"`, `"Prefabs/Steeds/Egypt/Scarab_Egypt"` and `"Prefabs/Steeds/Greece/Chimera Greece"` (CONFIRMED string literals). Its callers are `SteedX` and `LoaderPlayer.SetAppearance`, the loading-screen preview, which calls `Resources.Load` (CONFIRMED).
- **Per-biome registry:** `BiomeSpecificAssets : ScriptableObject` (CONFIRMED) has:
  - `List<Steed> biomeSteeds` and `Dictionary<SteedType, Steed> objectSteedTypePairs`, filled by `InitializeSteedTypePairs`;
  - `GetSteedByType(SteedType)`. Callers: `CampaignSaveData.ApplyAppearance`, `Farmhouse.Awake`, `Kingdom.RecvFreeSteed`, `Player.OverrideAppearance` (CONFIRMED via `[Calls]`).

  A mod can insert its own `SteedType` key and prefab into `objectSteedTypePairs` (INFERRED to be enough for lookups; see the save limits in section 6).
- **`Steed : Payable, Persistent.IBehaviour, IAnimReceiver`** (CONFIRMED fields):
  - `steedType` @0x150, `walkSpeed`/`runSpeed` @0x170/0x174, `forestSpeedMultiplier`, stamina rates and `reserveStamina`, `rearing*`, eat settings (`canEat`, `onlyEatsAtNight`, `eatGroundTypes`), `attractsDeer`;
  - `recolorToCoatOfArms`, `coatColor`/`maneColor`/`coatColor2`, `SpriteRendererFX[] additionalSpriteRenderers`, `hierarchyAnimator`;
  - `disableSteedSwitching`, `blockClientPayment`, `SteedAbility[] steedAbilities` @0x400 (collected from children, INFERRED), `riderAnchor`, `List<Rider> _steedRiders`, `Dictionary<MonarchType, GameObject> _riderObjectPairs`.

  Save data is `SteedData{steedType, mode, homePosition, hasBeenRidden, price}` (CONFIRMED).
- **Abilities:** `abstract SteedAbility : MonoBehaviour` (CONFIRMED):
  - fields: `_staminaCost`, `_duration`, `_cooldown`, `_controlMovement`, `_isAutomaticAbility`, `_steed`, `_rider`, `_animator`;
  - methods: virtual `Activate`, abstract `Deactivate`, abstract `OnRiderActionStateChanged(Player.ActionState old, new)`, `ManualAttack()` / `ManualAttackDone()`, `OnSetSteedMode`.

  There are 18 subclasses: BuffUnits, ChargeAttack, ChargeFire, ChargeFly, DayNightRecolor, DayNightSpeed, DropCoins, EmpowerGround, GlideMovement, JumpAttack, Kelpie, PushAttack, RunningAttack, SpeedBoost, Spit, SummonGhost, Wheelie, WolfAttack (CONFIRMED file list).
- **World spawn:** `SteedSpawn : Payable` (the shrine you pay; CONFIRMED) holds `Steed[] steeds`, has `SpawnSteeds()` / `SpawnSteed(Steed prefab)`, and has a `SteedSpawnTrigger`. `SpawnSteed` (CONFIRMED ISIL):
  - calls `CampaignSaveData.SetSteedStatus`;
  - instantiates the prefab, then calls `Steed.OnBirth` and `SetMode`;
  - on the host, calls `NetworkPostbox.SteedTypeToCode(SteedType)` and `RegisterObject(go, code, type)`, then `CRPCStamp.Setup`;
  - logs `"Steed prefab does not have a CRPCStamp!"` and `"Registered steed '{0}' with ID {1}"`.

  So **every steed has a fixed net id derived from its type.**
- **`NetworkPostbox.SteedTypeToCode`** is a jump table over 0..0x2D (= SkeletonHorse); anything above takes the default branch (CONFIRMED). A new steed type needs a postfix that returns a mod-allocated fixed id, or the new steed has to reuse a base type's code.
- **Stables and hermit** (CONFIRMED):
  - `Farmhouse` acts as the stable: `maxNumSteeds = 2`, `stabledSteedCost = 3`, `List<Steed> stabledSteeds`, a `SteedGathering` Haglet coroutine.
  - `Steed.Stable(int newPrice)`, `Steed.AssignToClosestStable` / `GetClosestStableWithRoom`.
  - `StableKeeper` (a unit with tag/tool `StableKeeper` / `StableKeeperTool`) has `AssignToStable(Farmhouse)`.
  - `Hermit.HermitType` = Horse, Horn, Ballista, Baker, Knight, Persephone, Fire, Demolisher.
- **Unlock and selection state** lives in `CampaignSaveData` (CONFIRMED):
  - `SteedStatus[] steedStatuses`, indexed by `SteedType`, with `SteedStatus{position, player, land, hasBeenRidden}`;
  - `GetSteedStatus`, `SetSteedStatus` (guarded by `IsValidSteedType`), `GetSteedUnlocked`, `SetSteedUsed`, `GetPlayerSteedType(int player)`, `SetupDefaultSteed(p1, p2)`;
  - per island, `SteedType[] steedSpawns`.

  `VerifyStatusArrayLengths()` runs `Array.Resize(steedStatuses, 46)`; the same method resizes hermits to 8, rulers to 32 and items to 13 (CONFIRMED). Co-op challenges carry `ChallengeData.p1DefaultSteed` / `p2DefaultSteed` / `customSteeds` and `GetChallengeDefaultSteed(player, biome)` (CONFIRMED).

### 1.2 Greed (enemies)

- **`enum EnemyType`** (CONFIRMED): TrollWeak, TrollMedium, ToughTroll, Ogre, Squid, Boss, KillerBoss, Stealer, BossWithStealer, GauntletBoss, Crusher, Knight, Archer, Object, Lurker. In-game names (INFERRED from names and fields): Troll = greedling (masked = `Troll.MakeToughTroll`), Squid = floater, Boss = breeder, Stealer = crown stealer, Crusher, GreedKnight, GreedArcher, Lurker (climbs trees, `LurkerClimbPositions`).
- **Classes:** `abstract Enemy : MonoBehaviour, Persistent.IBehaviour, IAuthorityReq, IRPCable, ...` with subclasses Troll, Squid, Boss, CrownStealer, Crusher, GreedKnight, GreedArcher, Lurker and AnubisWarriorEnemy (CONFIRMED). `Enemy` fields include `_type`, `loot`, `damageable`, `despawnOnLoad`, `retreatAtDawn`, `usedForWaveSize` and `fightsAlone`.
- **Prefabs:** `EnemyManager` has one serialized field per kind: `trollPrefab`, `squidPrefab`, `bossPrefab`, `bossWithStealerPrefab`, `stealerPrefab`, `crusherPrefab`, `knightPrefab`, `archerPrefab`, `lurkerPrefab`. `GetPrefab(EnemyType)` is a switch that logs `"Unknown Enemy Type: {0}"` (CONFIRMED). Biome variants come through `BiomeData.GetPrefabSwap` / `BiomeSwapData.prefabSwapPool` (INFERRED use).
- **Waves:**
  - `Wave : ScriptableObject` has one `AnimationCurve` per kind over days: `numTrolls`, `numToughTrolls`, `numSquids`, `numBosses`, `numKillerBosses`, `numStealers`, `numBossWithStealers`, `numGauntletBosses`, `numCrushers`, `numKnights`, `numLurkers`, plus `SpawnDuration`, `spawnOnBothSides` and `type`.
  - `EnemyManager.GetEnemies(Wave, targetDay, ...)` turns the curves into `List<EnemyBlueprint>` through `AddEnemies(type, curve, ...)`.
  - `EnemyBlueprint{type, trollRetreatAtDawn, waveID, waveType}.Instantiate(pos, parent)` calls `GetPrefab`, `Troll.MakeToughTroll`, `Damageable.set_hitPoints` and `Boss.SetStartingLevel`.
  - Callers: `Portal.SpawnEnemy`, `EnemyWaveSpawner.SpawnEnemy`, `CaveEnemySpawner.SpawnEnemy`, `CliffPortalState.SpawnEnemy`, `CaveCollapseSequence.SpawnEnemy`, `SimpleSpawner.SpawnAll`.
  - (All CONFIRMED.)
  - Enemies are pooled and reach clients as `PoolSpawn` (WORLD-STATE.md section 4, CONFIRMED there). The spawn call inside `Instantiate` is an unnamed generic helper (INFERRED to be `Pool.SpawnOrInstantiate<T>`).
- **Adding a kind:** `EnemyType`, `Wave` and `GetPrefab` are closed sets, so a new kind cannot simply be appended. The two options:
  - (a) a host-side mod spawner that runs after `EnemyManager.SpawnWave` and spawns modded enemies from a modded synced pool;
  - (b) an `AddEnemies` / `GetEnemies` postfix that adds blueprints of a base type, plus an `EnemyBlueprint.Instantiate` postfix that converts the result.

  Option (a) keeps vanilla wave maths untouched (INFERRED design).

### 1.3 Critters

- `Critter : MonoBehaviour, IAuthorityReq, IAnimReceiver, IPushable, IPetrifiable` (CONFIRMED) has `walkSpeed`, a `Gradient recolor`, `_yieldCurrencyType` (what it drops when hunted), `_damageable`, `_animator`, `_animSync`, `_mover`, `_habitat`, `_spriteFX`, and a `Wander` coroutine. `Deer` is its own class (`IRPCable`) and takes biome colours from `BiomeData.DeerColorsA/B`. Other wildlife has its own classes: `Boar` / `BoarPiglet` / `BoarSpawnGroup`, `GreedBunny`, `Cat`, `Dog`.
- **Spawning** (CONFIRMED):
  - `PopulationController : MonoBehaviour, IAuthorityReq` keeps density, a winter density and `List<GameObject> _population`.
  - `SpawnCreature` calls `GetPrefabToSpawn`, then `Pool.SpawnGO`.
  - With `useBiomeCritters`, `GetPrefabToSpawn` reads `BiomeHolder.Inst` and calls `Util.GetWeightedRandomGameObject` over `BiomeSpecificAssets.spring/summer/autumn/winterCritterTypes`, each a `CritterSeasonTypes{GameObject[] prefab, int[] spawnChance}`.

  **Adding a critter** = append a prefab and a weight to those arrays (host decides; INFERRED to be enough) **and** register its pool as synced with the same `syncID` on every peer (section 5).

### 1.4 Villagers and units

- **Classes** (CONFIRMED): `Beggar` (vagrant), `Peasant` (jobless villager), `Character` (base for every citizen; `Persistent.IBehaviour, IRPCable`), `Archer`, `Worker` (builder; also works the `Ballista` and `Catapult`, which are `Workable`s, so there is no separate "engineer" class), `Farmer`, `Knight`, `Pikeman`, `JavelinThrower`, `Berserker`, `Ninja : Fisher`, `Fisher`, `StableKeeper`, plus `GreedArcher` / `GreedGolem` in the kingdom's sets.
- **Job tags:** the `Character.Professions` static dictionary (its `.cctor` holds these string literals) pairs each job tag with its tool: Archer/Bow, Worker/Hammer, Farmer/Scythe, Knight/Armor, Squire/Shield, Pikeman/Pike, JavelinThrower/Javelin, Ninja/Katana, Berserker/BerserkerTool, BerserkerLeader/BerserkerLeaderTool, StableKeeper/StableKeeperTool (CONFIRMED).
- **Promotion** is by Unity tag: `Character.Promote(string tag)`, and `Holder.GetCharacterByTag` / `tagCharacterPairs` / `charactersList` (CONFIRMED). Unity tags are fixed when the game is built (INFERRED from Unity behaviour), and the game uses tags everywhere (`Scanner.SetTags`, `Require.ChildWithTag`, `Promote`). **A new villager type must reuse an existing tag.**

### 1.5 Pools, prefab ids, biome swaps (shared machinery)

- **Pools** (CONFIRMED):
  - `PoolManager.InitPools` calls `GetBiomePools()`, which loads `Resources.Load("Object Pools/" + BiomeHolder.GetBiomePathByIndex())` as a `BiomeObjectPools{Pool[] biomeObjectPools}`, applies `TrySwapBiomePools`, then `CreateAndInitializePoolsFromCollection`.
  - `CreateAndInitializePoolsFromCollection` fills `cachedSyncIdPoolPairs : Dictionary<int, Pool>` and `cachedNamePoolPairs`, and logs `"Found synced pool with same id! ... critical error"` on duplicates.
  - `Pool` fields: `prefab`, `sync`, `short syncID`, `capacity`, `preload`, `expendable`.
  - Runtime pools come from `PoolManager.CreatePoolFor(GameObject)`, which does `new GameObject` + `Pool.Init` + `SetName` + `Reset`, and from `PoolRequests.requestedPrefabs`.
- **Prefab ids:** `PrefabManager.idPrefabPairs : Dictionary<int, PrefabID>`, `GetPrefabById(int)`, and `PrefabID{int prefabID}`; per-biome extras are in `BiomeSpecificAssets.uniquePrefabMasterCopies` (CONFIRMED). Upgrades send the next prefab as this int over the network (WORLD-STATE.md).
- **Biome swap system:** `BiomeSwapData : ScriptableObject` (CONFIRMED) is a ready-made swap layer:
  - lookup tables: `_spriteSwapDictionary`, `_animSwapDictionary` (RuntimeAnimatorController → `AnimatorOverrideController`), `_prefabSwapDictionary`, `_scriptableObjectSwapDictionary`, `_poolSwapDataDictionary`, `_seasonalSpriteDictionary`;
  - methods: `GetSpriteSwap`, **`SetSpriteSwap(Sprite, Sprite)`** (public), `GetPrefabSwap`, `GetPoolSwap`, `GetSeasonalSpriteSwap`.

  It is reached through `BiomeData.swapData` and `BiomeData.GetAssetSwap<T>` / `GetPrefabSwap<T>`. `BiomeSpriteSwapper` (static sprites, applied on enable) and `BiomeAnimationSwapper` (Animator) use it.
- **Debug spawning already exists:**
  - `DebugTools.SpawnPrefab(GameObject, offset, pos?, isInitialSpawn, short netId)` tries `PoolManager.GetPoolByPrefabName`, then `Pool.SpawnOrInstantiateGO`. For steeds it requires a `CRPCStamp`.
  - `SendDebugSpawn(string prefabName, Vector3, short netId)` sends a static RPC (`ByteBuffer.Write(String/Vector3/Int16)` + `StaticPostbox.CallStaticRPCRemotely`).
  - `RecvDebugSpawn` finds the prefab by name and calls `SpawnPrefab` with the same id.
  - The spawn lists are `Resources` assets `"Prefabs/DebugTools/DebugSpawnablePrefabs"` (+ `Alt`, `Alt2`).
  - (All CONFIRMED.) This is the game's own "spawn a named prefab on both sides under one net id" path. It serves as a template for the debug-controls mod and for non-pooled mod content.

---

## 2. Sprites and animation, and how to add art without the editor

**How rendering works:**
- Units are `SpriteRenderer`s driven by `Animator`s (CONFIRMED fields: `Steed.Animator`, `hierarchyAnimator`, `Critter._animator`, `SteedAnimHelper._animRef`).
- Animation parameters are static hashed ints (`Steed.APRear`, `APSpeed`, `APManualAttack`, ...) that `AnimationSync.SetAndSend*` replicates (CONFIRMED). Clips are therefore sprite-swap keyframe clips inside AnimatorControllers (INFERRED, the standard pixel-art setup).
- `Unity.2D.Animation.Runtime` is present but used only by `RiderCrown` (`SpriteLibrary`, `SpriteLibraryAsset`) (CONFIRMED); there is no bone rigging.
- No `SpriteAtlas` use was found in game code. Sprites may still be atlas-packed at build time (INFERRED, check at runtime with `Sprite.get_packed` / `GetTextureRect`).
- **Palette recolour shader:** `BaseSpriteFX` sets material properties `_RecolorA/_RecolorB/_RecolorC`, `SPOverlay`, `SPAmbientResponse` and `SPOutlineColor` on a shared or instanced material (CONFIRMED statics and string literals).
  - Steeds recolour to the coat of arms (`recolorToCoatOfArms`, `coatColor`, `maneColor`), and `ColorPaletteRandomizer` picks from `_paletteRecollorA/B/C` and syncs the pick by RPC (CONFIRMED).
  - Lighting and day/night colour come from `Blender` states and the ambient response, not from normal maps. No `_NormalMap` / secondary-texture use was found (CONFIRMED absent in game ISIL strings).
- **Biome and season art:** `BiomeSwapData` sprite and animator swap tables, `SeasonalSprite(s)`, `BiomeImageSwapper` (CONFIRMED types).

**No-editor pipeline:**
1. **Clone.** `Object.Instantiate(basePrefab)` once at load, then `SetActive(false)`, `DontDestroyOnLoad`, and `hideFlags` to keep the template out of the scene. Spawn copies from that template, through a pool (section 5).
2. **Load art.** Read the PNG bytes, then `new Texture2D(w, h)`, `ImageConversion.LoadImage`, `filterMode = Point`, and `Sprite.Create(tex, rect, pivot, ppu)`. Copy the pivot and `pixelsPerUnit` from the vanilla sprite being replaced (`Sprite.get_pixelsPerUnit`, `get_pivot`, `get_rect`) so scale and feet line up pixel for pixel (INFERRED requirement).
3. **Replace frames.** Build a map from each vanilla sprite in the base clip to its replacement. After the Animator has written `SpriteRenderer.sprite` each frame, set the replacement. That needs a late tick: the game has `LateUpdate` on `MainCamera`, `AmbientManager`, `HeatHaze`, `OverlayController` and `LightFaker` (CONFIRMED in `methods.tsv`); hook one of them, or use a camera pre-cull hook. The steed keeps the base clip's frame count and timing; more frames are not possible this way, but fewer can repeat one.

   Static sprites can go through `BiomeSwapData.SetSpriteSwap`, which `BiomeSpriteSwapper` applies on enable (INFERRED; only for objects that carry a swapper). `AnimatorOverrideController` can only map existing clips to other existing clips, for example to borrow another steed's gallop (CONFIRMED API, no clip creation).
4. **Stats and behaviour.** Write the serialized fields on the template (for example `Steed.runSpeed`, `Arrow.hitDamage`, `Critter.walkSpeed`) or call public setters. New logic is native code (section 0, point 4).

This pipeline fits the art rules in CLAUDE.md: point filtering, the same pixels-per-unit as the sprite being replaced, and frame-by-frame art on the game's own clip timing. The measured pixel scale belongs in `docs/design/ART.md`, written by whoever first takes it live.

**Hard parts:**
- **Frame-sync remap.** The remap must run after every Animator evaluation and before render on every peer. Per-frame cost is a dictionary lookup per modded renderer (INFERRED cheap).
- **Recolour channels.** For coat-of-arms tinting and palette randomising to work, new PNGs must use the same colour-key convention that `_RecolorA/B/C` expects. `GetPixels32` is stripped and vanilla textures are probably non-readable (check `Texture.get_isReadable`). Find the key by rendering a vanilla sprite and using `RenderTexture.set_active` + `Texture2D.ReadPixels`, by reading a rig screenshot, or by `GetRawTextureData` where a texture is readable (INFERRED).
- **Materials.** Keep the renderer's existing shared material, so that `SpriteRendererFX`, ambient response, red-moon tint and outline still apply. A different material loses all of that (INFERRED).
- **Unity tags and layers** are fixed at build. Reuse the base object's tag and layer (INFERRED).
- **Multi-renderer prefabs.** Steeds have `additionalSpriteRenderers`, crown renderers, rider visuals per `MonarchType` (`_riderObjectPairs`), reins, breath puff and dust. Each needs its own remap entry (CONFIRMED fields).
- **Biome variants.** A clone of a base steed picks up that base's biome and seasonal swaps. Remap after those swaps run, or remove the swapper components from the template (INFERRED).

---

## 3. A "chain-gun steed": what to clone

- **Closest base: a steed with `SpitSteedAbility`** (CONFIRMED):
  - It is a manual-attack ability (`SteedAbility.ManualAttack` / `APManualAttack`) with `_spitPrefab`, `_maxNumberOfSpit`, `_spitOffset`, `_useForce` / `_spitForce` and `_renderersHiddenOnAttack`.
  - **`ChangeSpitPrefab(GameObject, Vector3)` is public.**
  - `SpawnSpit(Transform)` positions the projectile, `Rigidbody2D.AddForce`s it and calls `NetworkSoftSimulator.SendVelocity`.
  - It syncs `SendOnSpitEnd` / `SendTryHideAttackRenderers` through its own RPCs.
  - Projectiles are `ManualAttackObject`s (subclasses `Barrier`, `DamagingArea`, `SpiderWeb`, `Trap`, `Merchandise`).
  - `ChargeFireSteedAbility` (Sleipnir) reuses a `SpitSteedAbility` for its attack routine.

  Which steed prefab carries `SpitSteedAbility` is prefab data, so it is unknown statically. Enumerate `GetComponentsInChildren` at runtime.
- **The gun itself: the archer arrow path** (CONFIRMED):
  - `ArrowAttack : ScriptableObject` holds `_arrowPrefab : Arrow`, `_shotMagnitude`, `_maxLead`, `_maxForceError`, `_shotCooldownSeconds` and `_arrowOriginOffset`. It fires with `FireArrow(GameObject source, GameObject target, bool isPerfectShot, ...)` or `FireArrow(source, Vector2 targetPos, ...)` and aims with `BestShot` (ballistic lead).
  - `FireArrowInternal` spawns the arrow at `World.gameLayer`, applies `AddForce`, and if the host has a caught-up client calls `NetworkSoftSimulator.SendVelocity`.
  - `Arrow` has `hitDamage`, `perfectDamageMultiplier`, `isFireArrow` / `damagePerTick` / `damageTicks`, `canBounce`, `_damageSource`, and `archer` (the shooter). `TryDamage` calls `Damageable.IsDamagedBy(DamageSource)` and then `ReceiveDamage(int, GameObject, DamageSource)` or `ApplyDelayedDamage`.
  - `DamageSource` flags include Arrow, Bolt, PlayerSteed and GreedProjectile.
- **Targeting:** `Scanner(observer, layers, range, maxRate, height, excludeDead)`, `SetTags(params string[])`, `GetClosest` / `GetAll` (max 12 results) (CONFIRMED). `Ballista` shows the pattern: an `_enemyScanner` field (a `Scanner`), `shootRange`, `minRange`, `maxLead`, `angleRange`, `boltPrefab : Bolt`, `Sprite[] reloadFrames`, and synced angle and reload RPCs.
- **Wolf steed:** `WolfAttackSteedAbility` shows melee-kill feedback (`OnEnemyKilledHandler(Damageable)`, `PushablePusher`).
- **Proposed shape** (INFERRED):
  - Clone a spit-capable steed, keep its `SpitSteedAbility` so its RPC set is unchanged, and remap its sprites to the gun mounts.
  - The ability's trigger (`OnRiderActionStateChanged` / `ManualAttack`) starts a native burst loop on the **host**: `Scanner` finds Greed, and `ArrowAttack.FireArrow` from a borrowed archer `ArrowAttack` asset (or a clone with a reskinned bullet `Arrow` pool) fires at a fixed rate. Damage and kills stay host-authoritative through `Damageable`.
  - Clients see the bullets as pool spawns plus soft-sim velocity, exactly like archer arrows.
- **Open:** how a *client* rider's manual-attack press reaches the host. WORLD-STATE.md section 10 lists the dispatch from rider action state to ability as unresolved. Our own kmp-net channel (rider slot → "fire" message to host) avoids that dependency.

---

## 4. Villager counter

**Data sources:**
- **`Kingdom` registries** (CONFIRMED fields):
  - `HashSet`s: `_archers` @0x200, `_javelinThrowers` @0x208, `_workers` @0x210, `_knights` @0x218, `_farmers` @0x228, `_beggars` @0x230, `_greedArchers`, `_greedGolems`, `_pikemen` @0x2C8, `_characters` @0x1F8 (all citizens);
  - `List`s: `_stableKeepers`, `_berserkers`, `_fleetBoats`, `spawnedSteeds`, `hermits`, `dogs`, `cats`.
  - Public getters: `Archers`, `Workers`, `Knights`, `Pikemen`, `JavelinThrowers`, `Berserkers`, `Farmers`, `Beggars`, `GreedArchers`.
  - There is **no peasant set**. Count peasants as the `_characters` entries that carry a `Peasant` component or tag.
- **`Kingdom.get_ArcherCount`** (CONFIRMED disassembly) returns `HasWorldAuth ? _archers.Count : _receivedArcherCount`. The host pushes Archer, JavelinThrower, Knight and FleetBoat counts to clients (`Send/Recv*Count`). This implies the client's own sets are not trusted for those types (INFERRED).
- **`Stats` live counters** (CONFIRMED): unit `OnEnable` calls `Stats.IncrementFriendlyStat` (seen in `Archer`, `Peasant` and `Worker`), and `Stat` has `Beggars`, `Peasants`, `Archers`, `Workers`, `Farmers`, `Knights`, `Pikemen`, `FriendlyCharacters`, ... `Stats.GetInt(Stat)` reads them. Whether these are live counts or lifetime totals is not proven (INFERRED live, because `DecrementFriendlyStat` exists).

**Cheapest reliable read:** on the host, call each `Kingdom` collection getter's `Count` once per second. `il2cpp_runtime_invoke` on the property getter and `ICollection.Count`, or read the HashSet `_count` field directly. The host broadcasts one small "counts" message on our kmp-net channel. Clients show what they receive, because their local sets are not trustworthy (INFERRED). Single player is simply the host path.

**Display options:**
- **(a) Clone a game text object.** The game uses legacy `TextMesh` (world space), uGUI `Text` and TMP `TextMeshProUGUI` through `LocalizedText` (CONFIRMED fields). Cloning an existing HUD `LocalizedText`/TMP object and calling `TMP_Text.set_text` / `TextMesh.set_text` (CONFIRMED present) gives the game's own pixel font, scaling and Blender-controlled colour (`BlenderControlledUIColor`).
- **(b) IMGUI.** `GUI.Label` / `GUI.Box` survive (62 GUI methods), but IMGUI only draws inside an `OnGUI` callback, and the game has no `OnGUI` of its own outside Rewired demos (CONFIRMED). It would mean `AddComponent(Type)` with one of the Rewired demo classes that has `OnGUI` (if it survives) plus a detour on that method. IMGUI also draws with system-style skins and fonts, which breaks the CLAUDE.md art rules.
- **(c) Our own swap-chain overlay.** This is new work (D3D hook) and draws outside the game's look.

**Recommendation: (a).** Icons can come from the unit sprites themselves through `Sprite.Create` from PNGs, or by reusing vanilla sprites.

---

## 5. Multiplayer: keeping content in sync

**Rules from the netcode** (CONFIRMED unless marked):
- **CRPC function ids** are list indices. `CRPCHeader.RegisterComponents(GameObject)` collects the `IRPCable` components, and each one's `BeginRegisteringRPCs` calls `RegisterRPC` in order. **Every peer must therefore have the same `IRPCable` components in the same order on a modded prefab.** Rule: never add or remove `IRPCable` components on content; data-only edits are safe (INFERRED from the mechanism).
- **Pooled spawns** carry `PoolSpawn{poolID (= Pool.syncID), dynSyncID, poolIndex, pos, facing}`. The client resolves them with `PoolManager.GetPoolBySyncID` (`cachedSyncIdPoolPairs`), so a modded synced pool must exist on every peer under the **same `syncID`** before any spawn or catch-up. Pool catch-up (`GetPoolStatuses` → `UpdatePool`) walks pools by id too. The game's syncIDs come from serialized `BiomeObjectPools`; their range is unknown statically. Read every live `syncID` at runtime and pick mod ids from a block that no biome uses (INFERRED requirement).
- **Fixed net ids:** steeds, hermits, players and similar objects use constants 900-999, plus `FixedIDStart = 14000`. The N-player design (N-PLAYER.md section 2.2) takes 800-899 for P3+. Steeds already need per-player ids, and Stephen's 2026-12-11 correction gives P3+ their own special steeds. A new steed type therefore needs a fixed id per player slot, from a block that the content manifest agrees on. It is served by a `SteedTypeToCode` postfix. Candidate block: 700-799, which must be probed free like 800-899 (INFERRED).
- **Instantiated (non-pooled) content:** use the `PayableUpgrade.Pay` / `ShopPlanner.CreateShop` / `DebugTools.SendDebugSpawn` pattern. The host reserves an id (`ReserveNextNetId`), both sides instantiate the same template, and both call `NetworkPostbox.RegisterObject(go, id, type)` (CONFIRMED pattern).
- **Join snapshot:** a joining client rebuilds the world from the island save JSON (`TryPopObjectsToSceneClient` → `TryCreateOrFind`). That path resolves objects by `ObjectData.prefabPath` through `PoolManager.GetPoolByPrefabName`, else the static `IslandSaveData.cachedPrefabs : Dictionary<string, GameObject>` (`TryGetValue`, then `Resources.Load`, then `set_Item`) (CONFIRMED). **A mod can pre-seed `cachedPrefabs` with its own path → template entries**, so that modded paths resolve with no hook (INFERRED: no `Clear` of that dictionary was found in `IslandSaveData`). Use this only for non-pooled templates; pooled content goes through the mod's own `cachedNamePoolPairs` key (section 6.1).

**How a content mod registers** (INFERRED design):
1. Once types are loaded, before the first island load (`PoolManager.Init` / `InitPools` runs on scene load):
   - build templates;
   - create pools with `PoolManager.CreatePoolFor(template)` or by hand (`new GameObject` + `Pool.Init`), set `sync = true` and the manifest `syncID`, and insert them into `cachedSyncIdPoolPairs` / `cachedNamePoolPairs`;
   - add steed types to `BiomeSpecificAssets.objectSteedTypePairs`;
   - add critter prefabs to `CritterSeasonTypes`.

   `InitPools` rebuilds the pool tables after a biome change, so re-apply after every `InitPools` (a postfix).
2. Everything is derived from the manifest in a fixed order, so that every peer builds the same ids.

**"Same mods on every peer":** extend kmp-net `Hello` (it already carries `proto`, `game_build_hash` and `mod_version`) with a **content manifest hash**: sha256 over the sorted list of `(mod id, mod version, content id, syncID / fixed-id assignments, asset hashes)`.
- The host rejects a mismatch with a reason, before any game byte flows. That is the same place where `proto` and the build hash are checked (N-PLAYER.md, isolation).
- Put the hash in the Steam lobby data too (`kmp_content = <first 16 hex>`), next to `kmp_proto` / `kmp_build`, so a mismatched client never connects.
- Client-only mods (the counter display, debug UI) are flagged `client_only` and left out of the hash.
- The content set also changes `NetworkProtocolVersion` indirectly: keep the planned `0x4B4D0000 | proto` value, so a vanilla game never meets modded content (N-PLAYER.md).

---

## 6. Saves

**What saves hold** (CONFIRMED):
- **Island files:** JSON `ObjectData{name, prefabPath, uniqueID, netID, crpcType, componentData2...}` per `Persistent`.
  - `prefabPath` comes from `Persistent.path`, a serialized string that `Object.Instantiate` copies into a clone (INFERRED Unity behaviour).
  - Steeds save `SteedData.steedType` as an int.
- **Campaign:** `steedStatuses[46]`, `steedSpawns[]` per island and the challenge default steeds.

**If the mod is removed:**
- **Custom `prefabPath`** (e.g. `"kmp/chaingun-steed"`): `TryCreateOrFind` logs `"Failed to load prefab at '{0}' for {1}!"` and the object is not created (CONFIRMED string). Whether the rest of the load then continues cleanly is not proven: the loader has a `"Failed to apply persistent data to NULL component"` guard, which suggests yes (INFERRED). The content vanishes.
- **Vanilla `prefabPath` left on the clone:** the object comes back as the base steed or critter. Its component data still holds whatever the mod wrote, for example `SteedData.steedType`. **A `steedType` ≥ 46 is a hazard:** `CampaignSaveData.IsValidSteedType` guards status writes, `SteedTypeToCode` falls to its default branch, and `GetSteedByType` returns nothing.
- **Campaign arrays:** `VerifyStatusArrayLengths` resizes `steedStatuses` to 46 on load (CONFIRMED). Modded entries appended past 46 would be cut off silently. Extending vanilla arrays is unsafe both ways.

**Recommended rule** (INFERRED design): **saves only ever contain vanilla values.** Section 6.1 gives the exact runtime-versus-saved translation.
- Modded objects save as their base prefab and base `SteedType`.
- Mod identity goes in a **sidecar file** next to the save (`<save>.kmp.json`), written when the game saves (`IslandSaveData.TrySaveToStream` postfix) and keyed by `uniqueID`. `uniqueID` is `name-instanceID`, stable inside one save file only, so it must be written in the same save pass.
- A simpler alternative: put a marker in `ObjectData.name`, which `TryCreateOrFind` restores with `Object.set_name` (CONFIRMED call). The mod finds the marker after load and converts the object. Vanilla treats the name as text, apart from `GetID` (INFERRED harmless).
- With the mod removed: steeds become their base steed, critters their base critter, and enemies mostly despawn on load anyway (`Enemy.despawnOnLoad`).
- Join sync uses the same JSON, so the client does the same marker → conversion step. It must finish before the first CRPC on that object; data-only conversion meets that, because it changes no RPC registrations.
- Real saves follow STATUS.md rules: back them up, and rig runs use isolated profiles only.

### 6.1 One identity scheme: runtime identity vs saved identity (chosen design, INFERRED)

Sections 1, 5 and 6 only fit together if the mod keeps two identities and translates between them at fixed points.

**Steeds**
- **Runtime:** the steed has its own `SteedType` value from a mod range (e.g. 100+). That gives it:
  - its own key in `BiomeSpecificAssets.objectSteedTypePairs`;
  - its own fixed net id per player slot, through a `NetworkPostbox.SteedTypeToCode` postfix;
  - its own status kept in the mod sidecar. Prefixes on `CampaignSaveData.GetSteedStatus` / `SetSteedStatus` / `GetSteedUnlocked` / `SetSteedUsed` / `IsValidSteedType` serve mod types from the sidecar and never touch `steedStatuses[46]`.

  Using the base type at runtime instead would make `SteedTypeToCode` hand out the base steed's fixed id and `SetSteedStatus` overwrite the base slot. That collides with a real base steed on the same island.
- **Saved:** translated in a `Steed.RetrieveData` postfix:
  - `SteedData.steedType` is rewritten to the base type;
  - a marker is added to the object's name (`ObjectData.name`).

  On load, a prefix on `IslandSaveData.TryCreateOrFind` sees the marker in its `ObjectData` argument and redirects the spawn to the mod template, then `Steed.ApplyData` restores the mod type. If the mod is gone, the base steed loads under the saved net id. That id comes from the mod's fixed-id block, so it is unused by vanilla; it is INFERRED harmless and needs a probe.

**Pooled content (critters, enemies, bullets)**
- **Runtime:** each mod template gets its own pool with:
  - a **distinct name key** (`kmp:<mod>/<id>`) in `PoolManager.cachedNamePoolPairs`. That is the dictionary `GetPoolByPrefabName` reads (CONFIRMED `TryGetValue` on it);
  - its own manifest `syncID`.

  It must never be registered under the base prefab's path. A clone shares the base's `Persistent.path`, and `Pool` also keeps static `poolsByPrefab` / `poolsByPersistentPath` maps (CONFIRMED fields), so set the clone's `Persistent.path` to the mod key before `Pool.Init`, or the mod pool can shadow the base pool.
- **Saved:** the vanilla base `prefabPath` plus the name marker. The same `TryCreateOrFind` prefix rewrites the path to the mod key when the marker is present, so reloads and joins spawn from the mod pool. The rewrite runs on host and client alike, because join sync uses the same JSON.
- **Rejected alternative:** convert base-pool instances in place, i.e. spawn from the vanilla pool and reskin afterwards. A converted instance that goes back to the base pool would be reused as a vanilla object unless the overlay is reverted on despawn (`Pool.Despawn` / `FastDespawn` hooks). That is the main reason for separate pools.

---

## 7. Open questions (need a live probe)

- Live `Pool.syncID` values per biome, to choose the mod syncID block.
- Which steed prefabs carry `SpitSteedAbility` / `ManualAttack`.
- Each steed's sprite list and `pixelsPerUnit`.
- How a client rider's ability input reaches the host.
- Whether `Kingdom` sets are complete on clients for workers, farmers and pikemen. Only archer, javelin and knight counts are pushed.
- Whether `Stats` friendly counters are live counts or lifetime totals.
- The colour-key convention of the `_RecolorA/B/C` shader.
- Whether `TryPopObjectsToScene` continues cleanly past a failed prefab load.
- Whether 700-799 is free of live net ids after an island load.
- Whether a base steed loaded under a saved mod-block net id (mod removed) behaves normally.
- The key that `Pool.SetName` / `Pool.Init` use for `cachedNamePoolPairs` and `poolsByPersistentPath` (base path or prefab name).
