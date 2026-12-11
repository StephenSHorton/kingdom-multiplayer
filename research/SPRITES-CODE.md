# How Kingdom Two Crowns drives sprites and animation (code side)

Source: static dump of build 27314101 (`dump/`, see research/DUMP.md). Read from `ilspy-cs/Assembly-CSharp` (types, fields, `[Calls]` lists) and `cpp2il-isil-annotated` (real call targets). Names only, no RVAs. Nothing in the game folder was touched and the game was not run.

- **CONFIRMED** means it was read directly from type or field declarations, string literals, `[Calls]` attributes or `methodDefinition` call tags in ISIL.
- **INFERRED** means it was reasoned from names, structure or partly decoded ISIL.
- The usym tags on folded helper calls (for example `HeatHaze::get_SpeedScale` inside `ScreenManager.RecomputeScreen`) are false names. They are math or getter stubs and are not cited as callees here.

**The code only gives the parameter contract.** Four things live in assets (AnimatorController, AnimationClip, Sprite and Material in `*.assets`/`*.resS`), not in code: which state plays for which parameter value, clip frame lists and frame rates, sprite rects and pivots, and each sprite's real pixels-per-unit. The asset-side pass has to supply all four.

## 1. Animation system: stock Unity Mecanim (Animator), no custom frame player

- **CONFIRMED.** About 184 game types reference `UnityEngine.Animator`. Units hold a private `Animator _animator` beside `SpriteRenderer _spriteRenderer` and/or `SpriteRendererFX _spriteFX`. They drive it through `Animator.SetTrigger/ResetTrigger/SetBool/SetFloat/SetInteger(int)` with hashes cached in static fields named `AP<Name>` (`Animator.StringToHash` in static constructors). Some types also call `Animator.Play(int)` with state hashes, named `AS<Name>` or `<X>StateHash` (for example `Worker.ASStand`, `Apesh.APIdleStateHash/APDeathStateHash/APChargeUpStateHash`).
- **CONFIRMED.** No custom frame-list sprite animator exists: no type holds a `Sprite[]` plus a frame timer as its animation path. Legacy `UnityEngine.Animation` is used by 1 type only. Sprite frames therefore come from AnimationClips that keyframe `SpriteRenderer.m_Sprite` (INFERRED from the absence of any other path; the asset pass will confirm).
- **CONFIRMED.** 46 types call `SpriteRenderer.set_sprite` directly. These are static or variant swaps, not frame animation: `RandomizeSprite` (random variant + flip, network-synced), `BiomeSpriteSwapper`/`SeasonalSprites` (biome/season swap), `GenderSpriteSelector`, `Troll` (Greed mask from `Sprite[] maskSprites` on a child `SpriteRenderer _mask`), `Crown`, `Droppable` (`_initialSprite`), `FallingVolcanoRock` (`_spawningSprite`/`_nonSpawningSprite`), building parts (`ScaffoldModule`, `AssembledBuildPart`, `BoatPart`, `BackgroundWall`), `Farmland`, `Grass`, `Snow`.
- Helpers (CONFIRMED names): `AnimatorParam` (shared hashes `ControlScheme, Action, Reset, Opened, Variant`), `AnimParamHelper` (inspector-driven param setter), `AnimationX.TriggerAnimationRoutine` (trigger, then wait for the state to end), `RandomizeAnimation` (int `Variation`), `RandomizeAnimatorController` (random pick from `List<RuntimeAnimatorController> options`), `RandomAnimator` (random string trigger on a timer), `AnimatorCullChanger`, `AnimationEventBroadcaster`, `AnimationEventAudioEmitterSpawner`, `AnimationTriggeredVFX` (animation events start `ParticleSystem[]`), `DespawnOnAnimEvent`, `AnimPoolHelper.ReturnToPool` (an animation event despawns pooled one-shots on the host), `FakeAnimationEvent`.
- **Networking (CONFIRMED).** `AnimationSync` (`SetAndSendAnimationTrigger/Bool/Int`) and the `IAnimReceiver.SetAnimation(int animCode)` interface (Steed, Critter, Portal, OilFireArcherTower). Animation state is replicated as parameter hashes, so a debug viewer can drive any entity's Animator by hash.

### Skins = base controller + AnimatorOverrideController (CONFIRMED)
- `Rider` (the monarch sprite): `AnimatorOverrideController _animatorOverrideController` and `AnimationClipOverrides _clipOverrides` (a `List<KeyValuePair<AnimationClip, AnimationClip>>`), `MonarchType riderModel`, `RulerGender rulerGender`, `List<SkinFallback> _perBiomeModelFallbacks` (biome to MonarchType), `RuntimeAnimatorController ghostController`, `SetSpecialAnimation(AnimationClip)` overriding the clip named `"player_king_special"`, `SetAPSpeed(float)`, `SetCrown(CrownPair, Material, Sprite, bool)`. Crowns are separate `RiderCrown` objects, so the crown is its own sprite layer.
- `Player` keeps `RuntimeAnimatorController originalPlayerAnimator` and calls `set_runtimeAnimatorController`. It holds separate renderers `_riderRenderer`, `_steedRenderer`, `_additionalSteedSpriteRenderers[]`, `_crownSprite`, `_torchSprite`. **The monarch and steed are separate sprites with separate Animators.**
- `BiomeSwapData` (ScriptableObject per biome): `animatorSwapPool` (`RuntimeAnimatorController original` to `AnimatorOverrideController swap`), `spriteSwapPool`, `prefabSwapPool`, `poolSwapData`, `seasonalSwaps` (Season to sprite swaps). `BiomeAnimationSwapper` applies it to an Animator. **Biome looks are clip overrides on shared controllers.**
- `GenderAnimatorSelector` (`AnimatorOverrideController[] _femaleAnimators`), `Archer.hunterAnimator`/`soldierAnimator` (controller swap between hunter and soldier), `MiriamRulerAbility`, `Ignitable` and `ChallengeData` also use override controllers.
- MonarchType (CONFIRMED enum): `King, Queen, Prince, Princess, Hooded, Zangetsu, Alfred, Gebel, Miriam, BambooKing/Queen/Hooded, NorselandsKing/Queen/Hooded, GreeceKing/Queen/Hooded, DarkTemplarKing, EloquentQueen, MyceliumMonarch, MinotaurKing, CelestialQueen, TrojanMonarch, Hoodie, DandyKing, DarkQueen, BirdmanKing, EgyptKing/Queen/Mummy`.
- SteedType (CONFIRMED enum): `Bear, P1Griffin, Lizard, Reindeer, Spookyhorse, Stag, Unicorn, P1Warhorse, P1Default, P2Default, HorseStamina, HorseBurst, HorseFast, P1Wolf, Trap, Barrier, Bloodstained, P2Wolf, P2Griffin, P2Warhorse, P2Stag, Gullinbursti, Sleipnir, Reindeer_Norselands, CatCart, Kelpie, DayNight, P2Kelpie, P2Reindeer_Norselands, Hippocampus, Cerberus, Spider, TheChariotDay, TheChariotNight, Pegasus, Donkey, MolossianHound, Chimera`. The P1/P2 split suggests per-player prefab or colour variants (INFERRED).
- Biomes (CONFIRMED `BiomeHolder.Biomes`): `OakAndBirch, Shogun, Deadlands, Norselands, K80sOakAndBirch, Greece, Egypt`.

**For the viewer:** enumerate an entity's base `RuntimeAnimatorController`, then apply each `AnimatorOverrideController` from BiomeSwapData, gender, monarch skin and fallbacks to list every skin's clip set.

## 2. Behaviour state to animator parameter, per entity

Lists are the `StringToHash` literals in each type. Unless marked otherwise, a name is a parameter or a state hash; which state it reaches is decided in the controller asset. Names keep their spaces (`Get Up`, `Look Around`, `Ready 0..3`).

### Movement
**CONFIRMED.** `Mover` holds `List<Animator> _animators` and a static `APSpeed` ("Speed"), and calls `Animator.SetFloat`. Walking, running and galloping are a blend or transition on the float **Speed**, set on every Animator that the Mover registers. `Player.SetActionState` sets the speed through `Mover.SetSpeed(float[, int])` (methodDefinition tags in ISIL). `Rider.SetAPSpeed` mirrors it onto the monarch Animator. Facing is `Mover.facingMode` and a flipped sprite. `SpriteWorldscaleFlipX` flips the SpriteRenderer, and `ParticleFlip` flips particles (INFERRED: X-flip, no separate left/right art).

### Monarch and steed
- `Player.ActionState` (CONFIRMED enum): `Walk, Run, Stand, Eat, Spit, Rear, ManualAttack, Transformed, Immobile, Glide`. `PayState`: `None, Holding, Transaction, Completed, StateKeyDown`.
- `Steed` params (CONFIRMED statics): `APSpeed, APEat, APRear, APSpit, APPuff, APIsBorn, APManualAttack` ("Speed, Eat, Rear, Spit, Puff, IsBorn, ManualAttack"). `Steed.breathPuff` is a separate Animator (breath puff), and `Steed.hierarchyAnimator` is a second Animator. `forwardAnimsToRuler` (INFERRED: copies steed triggers to the Rider's clips).
- Mapping from ActionState to steed triggers (INFERRED, because names match and the tail of `SetActionState` was not decoded): Walk/Run/Stand map to Speed, Eat to `Eat`, Spit to `Spit`, Rear to `Rear`, and ManualAttack to `ManualAttack` (`SteedAbility` also uses `ManualAttack, ManualAttackDone, Spit`).
- `SteedAnimHelper`: `IdleVary` trigger at random intervals between `idleVaryMinTime` and `idleVaryMaxTime` (3-10 s defaults), and `recolorFromParent` (takes recolour from the `SteedSpawn`).
- `SteedSpawn`: `OnSpawnAnimBegin, OnSpawnAnimComplete, OnSteedRide, SetKing, SetQueen`.
- Steed abilities: `JumpAttackSteedAbility` (Special), `KelpieSteedAbility` (TransformSummer/TransformWinter), `BuffUnitsSteedAbility` (ActivateBuff), `CloneRulerAbilityBehaviour` (Eat, Inspire, ManualAttack, Puff, Rear, Speed, Spit), `RulerAbility` (Recover, Special), `GebelRulerAbility` (SpecialReverse).
- `Steed` recolour fields (CONFIRMED): `recolorToCoatOfArms`, `coatColor`, `maneColor`, `coatColor2`, `crownlessRecolourable` (SpriteRendererFX). Effects: `stepDustPrefab` (GameObject), `footSparklesPrefab` (ParticleSystem), `_wellFedVFX` (ParticleSystem), `reins` (GameObject).
- `SteedWaveShaderAnimator`: sets `_WaterOffset` (swimming steeds, done in the shader rather than frames).

### Subjects (CONFIRMED type to names)
Each subject is a unit component beside `Character` on the same object. `Character` holds skin and outfit colours and `Promote/Demote/ReplaceBy(tag)`, which swap the whole prefab (INFERRED), so each profession has its own controller.

| Type (base) | Animator names |
|---|---|
| Beggar (vagrant) | Eat, Stunned |
| Peasant | Bump, Get Up, Ground |
| WarriorPeasant (Peasant) | Attack, Attacking |
| Worker (builder, `Actor<Workable>`) | Speed, ChopTree, Hammer, Push, ShieldWall, Attack, Stunned; Stand is a state hash (`ASStand`) |
| Farmer (`Actor<Forageable>`) | Farm, Forage, Winter, Attack, Attacking |
| Archer | Speed, Prepare, Shoot, ShootPerfect, Attack, UseSpear, UseShield, Idleness; hunter/soldier controller swap |
| JavelinThrower | Speed, Prepare, Shoot, ShootPerfect, Attack, Idleness |
| Knight | Block, Idleness, Land, Rally, Retreat, Slash, Stand |
| Pikeman (Fisher) | Fishing, Look Around, Readiness, Ready 0..3, Thrusting |
| Ninja (Fisher) | Catch, ForceFish, IsFiring, IsFisher, IsHiding, IsInDojo, OnSlash, OnSmokebomb, StartFishing, smoke_in, smoke_out |
| Berserker | Attack, Leap, LeapLand, Rage |
| Hermit | Build, Riding, !Riding, Speed |
| StableKeeper | Attack, ReadyAttack |
| Merchant | OnPayout |
| Ghost (guide) | CanPoint, Direction, Distance, IsCarrying, Speed |
| WarriorGhost / WarriorGhostLeader | archer and knight sets + Spawn, Die |
| ShadufWorker | GreedNearby, IsDraught, SnapWaterToCower |
| Mule | Pack |

### Greed (CONFIRMED type and names; INFERRED common names)
`EnemyType`: `TrollWeak, TrollMedium, ToughTroll, Ogre, Squid, Boss, KillerBoss, Stealer, BossWithStealer, GauntletBoss, Crusher, Knight, Archer, Object, Lurker`. The INFERRED reading is Troll = greedling/masked, Squid = floater, Boss = breeder, Stealer = crown stealer. The string literals have no common names.
- All of them derive from `Enemy` and share its spawn tint `_spawnOverlayColor`, `OnFreeze(duration, Color)` (an overlay colour), and `StartPetrifyInternal/EndPetrifyInternal/CrumbleInternal` (`Petrifiable` shader: `_PetrifyLine`, `_PetrifyLineThickness`, `_PetrifyGrayification`, `_PetrifyUnit`, `_UVRemap`, `_UVRemapTexelsize`).
- `Troll`: Holding (carrying a coin or crown), Charge, Recover, OnPush (`APPushed`), IsIdle. It has a separate mask `SpriteRenderer _mask` with `Sprite[] maskSprites`; losing the mask is a sprite swap. It sets `Animator.speed` and `SpriteRenderer.color`.
- `CrownStealer`: Holding, Charge, Recover, isTouchingGround(False), IsPouncingAtPlayer(False), GoingDown(False).
- `Boss`: Bash, BashLeft, Puke, Throw, InitCrownstealer, ThrowCrownstealer, plus `gauntlet`/`mask` SpriteRenderers and the `_crownStealerSprite` layer.
- `Squid`: Attack, VerticalSpeed (float).
- `Crusher`: Bump, Death, GetUp, Idle, Stunned, Walk, WindUp.
- `Lurker`: Charge, Holding, OnPush, Recover, TreeDown, TreeUp.
- `GreedKnight`: Block, Retreat, Slash. `GreedArcher`/`GreedTurret`: IsAttacking, IsDead, IsStone. `GreedGolem`: Advance, Die, Dizzy, Jump, Retreat. `GreedQueen`: Attack, Bind, Enrage, SkipIntro. `GreedWall`: OnAttack. `AnubisWarriorEnemy`: Block, Die, Holding, Rally, Slash, Spawn, Stand. `Apesh`: Engaged, Shelled, ShellEnter, RearedUp, RearUpStart, RearedUpHit, Attack, AttackStart, Crumble, Speed; states `Apesh_Idle_Egypt`, `Apesh_Death_Egypt`, `Apesh_Charge_Up_Egypt`. `WorldEatingSerpent`: Bite, Charging, Moving, Puking, Recovering, Stunned, Submerged.
- `Portal` (Greed portal): statics APOpen, APOpenAttack ("AttackOpen"), APClose, APDestroy, APAttack. `Damageable` (generic): Die. `Barrier`: Die, Hit. Spawners: `EnemyWaveSpawner`/`CaveEnemySpawner` (Spawn, Die, Health).

### Critters and animals
- `Critter` (generic: rabbits and similar): `Animator` + `AnimationSync` + `Mover` (Speed), `Gradient recolor`, `SpriteRendererFX`. It has no `StringToHash` of its own: its `SetBool` hashes come in through `IAnimReceiver.SetAnimation` (network) and the `Wander` coroutine (unresolved). `CritterSeasonTypes` (ScriptableObject) maps seasons to critter prefabs and spawn chances.
- `Deer`: Eating. `Hind`: Eating, Rear. `Boar`: Bump, Dead, Roar, Run, RunNow, Stunned. `Dog`: Barking, Guarding, Howling, IdleIndex, Jump, Speed, Taken. `Cat`: Catch, Grabbed, Jumping, Play, Sleeping. `BataBull`: Angry, AngryStart, Dead, Graze, LookAtPlayer. `Vulture` (Bird): IdleIndex. `BiomeData` has `dogColors`, `wolfPupColors`, `beggarColors`, `deerColorA/B` (per-biome recolour gradients).

### World objects with useful state sets
`Catapult` (Fire, Ready; `_projectile`, `boulderPrefab`), `OilFireArcherTower` (Shoot), `Chest` (Empty, Open), `Boat`/`FleetBoat` (Jump, Open, IsRowingForward), `Statue` (Activate), `TimeStatue` (Activated, Cracked), `Trap` (Activate, Expire), `Merchandise` (Expire), `River`/`Waterfall` (Frozen), `SnowAnimate` (Winter), `AnimatedByWind` (Wind), `WorkableTree` (Left, Right), `LightningStrike`/`AmbientLightningStrike` (Strike, Variation), `SpiderWeb` (Despawn), plus the puzzle families (`puzzle_*`, Heimdall/Hel/Thor/Loki/Duat). UI uses Animators too (`Menu` In/Out, `Map` Open/Close, `HorizontalArrowKey` Normal/Highlighted/Pressed/Disabled).

## 3. Projectiles and effects

- **Arrow** (CONFIRMED fields and calls): `SpriteRenderer _spriteRenderer` (one sprite), `Rigidbody2D`, `TrailRenderer _trail` (`EnableTrail`, `set_time`, `Clear`; `_notPerfectTrailLength`, `_alwaysDrawTrail`), `ParticleSystem _impactSpawner`, `isFireArrow` (damage ticks), `shouldOrientate`/`_orientToVelocity`, and `Transform.set_eulerAngles`. **Flight is one sprite rotated to the velocity, not frames.** It has a `Splash` hash with `Animator.Play` (`AP_SPLASH`, `SPLASH_OFFSET`), so water impact is an animated splash; it uses `Pool.SpawnGO/Despawn`. Variants: `ArtemisArrow`, `ArrowAttack`.
- **Bolt** (ballista): same pattern. One sprite, `TrailRenderer`, `set_eulerAngles`/`set_rotation`, `Splash` state, pooled. `BoltData` (ScriptableObject): damage 12, maxHits 10, shootForce 20, timeToLiveAfterStuck 2 (serialized defaults).
- **Launchable/Boulder** (catapult shot): `SpriteRenderer` + `RandomizeSprite` (random rock sprite), `PoolSpawner dustSpawner`, `PoolSpawner fragmentsSpawner` (debris prefabs). `VfxDebris`/`SoftDebris`/`Debris` are pixel-snapped through `Dejiggler`.
- **Bomb** (the barrel bomb that workers push): its own `Animator`, `Mover`, `Rigidbody2D`, explosion routine and sounds. **Spit** (steed spit projectile) is a plain MonoBehaviour that is pooled.
- **FallingVolcanoRock**: a sprite swap between `_spawningSprite` and `_nonSpawningSprite`, gradient tints, `TrailRenderer`, and `_dustPrefab`.
- **Fire**: `List<Flame> flamePrefabs`. `Flame` = `ParticleSystem _fireParticle` + `ParticleSystem[] _smokeParticles` (wind via `ForceOverLifetimeModule`). A `_glowSprite` SpriteRenderer, a Unity `Light _light`, and a `_reflection` object; `FlickerInterval` 0.15 s; `BlueFire` variant colours. **Fire is particles plus a glow sprite.** The particle textures are probably pixel sprite sheets (INFERRED; asset pass).
- **Coins/gems**: `Droppable` has an Animator (`Splash`), `SpriteRendererFX`, blink and fade RPCs, and `pauseAnimationWhenFake`. `DroppableCurrency._moveCurve` (an AnimationCurve for the pickup arc). **A spinning coin is an Animator clip.**
- **Portals**: `Portal` has an Animator plus `teleporterRiftPrefab` and `spinner` children.
- **Generic VFX**: `AnimationTriggeredVFX` (an animation event fires ParticleSystems), `OneShotBlendEffectHelper.Play(name)` (named one-shot effects, for example "Blessing Of Anubis"), `BaseSpriteFX` flashes and glows, `SpeedControlledParticleSystem`, `ParticlesByWind`. 58 types use `ParticleSystem`; 34 use DOTween (mostly UI and camera shake).

**For the viewer:** an effect is an Animator clip (impacts, splash, coin, portal), a ParticleSystem (fire, smoke, dust, sparkles) or a TrailRenderer (arrow and bolt streaks). A projectile is one rotated sprite.

## 4. Colour: recolour shader, overlays, ambient light

- **CONFIRMED.** `BaseSpriteFX` (subclasses `SpriteRendererFX` for sprites and `SpriteImageFX` for UI Images) exposes the shader properties `_RecolorA`, `_RecolorB`, `_RecolorC`, `_Overlay` (colour + alpha), `_AmbientResponse` (float) and `_OutlineColor`. It writes them to a per-renderer **instanced material** (`_sharedMaterial`/`_instancedMaterial`, `_deviatesFromSharedMaterial`, `RefreshSharedMaterial/RefreshInstancedMaterial`), not to a MaterialPropertyBlock. Only `LeafRustle` uses a MaterialPropertyBlock. Effects: `FlashOverlay`, `FadeOverlay`, `BlinkOverlay` (10 blinks), `GlowOverlay` (Color or Gradient, fade in 0.5 / out 0.25), `FadeIn/FadeOut/FadeTo`, `LerpColorATo/BTo`.
- **INFERRED.** This is a three-channel palette-key recolour. The sprite art carries key colours or masks, and the shader replaces them with A/B/C. The evidence is `Character` skin/outfit/outfitSecondary colours (`PickSkinColor`, `PickOutfitColor(tag)`, `_outfitGradient`), `ColorPaletteRandomizer._paletteRecollorA/B/C[]`, `Steed.coatColor/maneColor/coatColor2`, and the `BiomeData` colour gradients. The exact masking rule (which source colours map to A/B/C) is in the shader asset and is an open question for the asset pass. No palette texture or LUT appears in the code.
- **CONFIRMED.** Lighting is per-sprite `_AmbientResponse` against a global ambient. `Rendering.InitShaderValues` sets `_CustomAmbientColour`, `_Light_PositionArray`, `_Wind`, `_TreeMovement`, `_LeafRustleMovement`, `_ScreenFade`, `_CurrentZoom`, `_DrawSecond`, `_HorizontalSplit` and `_SkytoSkyCoop`. `LightFaker` pushes up to 100 Unity Lights as `_Light_PositionArray`/`_Light_ColorArray`/`_Lights_numLights`, so fires and torches light sprites in the shader. `PerCameraRenderSettings` overrides `RenderSettings.ambientSkyColor` and `_CustomAmbientColour` per camera, and `Blender` calls `MainCamera.UpdateBlendOverride/EnableColourOverride` (methodDefinition tags).
- **CONFIRMED.** The day/night/weather/season look is `Blender`. It holds stacks of `BlenderState` assets per player (`stackP1/stackP2`). Each state has `ambientColor, additiveColor, hazeColor, fillTop/Bottom, overlayColor/Density, skyTop/BottomColor, water*, sunTint, moonTint, cloud*, fog*, mist*, sandStorm*, heatHaze*, snowSheenColor, treeMovement…`, keyed by `Category`, `PartOfDay`, `Weather` and `Season`. Mod sprites receive this light automatically if they use the game's sprite material (with `_AmbientResponse`).
- **INFERRED.** `PostFX._AddColor` is a fullscreen additive tint. `Petrifiable` and `SummonGhostSteedAbility` (`_FogStrength`) and `ItemBasedRulerAbility` (`_Saturation`) use special materials.

## 5. Pixel scale, camera, render target

- **CONFIRMED** `ScreenManager.PixelsPerUnit = 32f` and `Dejiggler.pixelsPerUnit = 32f`. `Dejiggler.RoundToPixels` snaps positions to 1/32 unit. It is used by Boat, Debris, Farmer, Fisher, FleetBoat, Level, LevelBlock, MainCamera, Payable, PushableStatue, RandomizeSprite, SoftDebris, VfxDebris and Worker. `Mover.PositionEpsilon = 0.0625` (2 px).
- **CONFIRMED** `ScreenManager` serialized defaults: `horizontalUnitsMin/Max = 12/16`, `verticalUnitsMin/Max = 6/7.5`, `verticalUnitsVisible = 6.75`, `LOWEST_MIN_ZOOM = 1`, `HIGHEST_MAX_ZOOM = 96`, `fallBackZoomLevel = 5`, PlayerPrefs key `PreferredZoom`, `mobileRenderPercent = 0.5`. `renderWidth/renderHeight` (512x256 defaults) are **overwritten** with `Screen.width/height` in `RecomputeScreen`, so they are not the game resolution.
- **INFERRED from ISIL** of `RecomputeScreen`: `Zoom` is an **integer** screen-pixels-per-game-pixel factor. MinZoom and MaxZoom come from screen size ÷ (units max/min) ÷ 32. `scaledWidth/scaledHeight = CeilToValidTextureSize(screen ÷ Zoom)` is the game render texture size, and `orthographicSize = scaledHeight ÷ 32 ÷ 2`. At 1920x1080 the vertical range is 6-7.5 units, which is 192-240 game px, giving zoom 4.5-5.6, so about **zoom 5 and a render texture of about 384x216**. The ortho size follows the texture. `CameraMarshaller.OnZoomChanged` publishes `_CurrentZoom`.
- **CONFIRMED** `MainCamera.SetRenderSize(width, height, waterWidth, waterHeight, orthSize)` creates the RenderTextures with `filterMode = Point` (0) and wrap Clamp, except one with `filterMode = Bilinear`, then `Camera.set_orthographicSize`. The bilinear one is the third of four and probably the reflection or heat-haze buffer (INFERRED; the field it is stored to was not resolved). `ScreenManager` blits the screen texture to a `ScreenQuad` mesh, so the whole frame is integer-upscaled pixel art.
- **CONFIRMED** `KingdomRenderPipeline` (custom SRP, `KingdomRenderPipelineAsset`). Shader pass tags: `LightweightForward`, `SRPDefaultUnlit`, `ForwardBase`, `ForwardAdd`, `Emissive`. Separate textures for player one/two game views, interface, menu, final emission, cave transition, fullscreen overlay, water, and heat haze. `CamType` enum, the `ICameraEvents` per-camera hooks, and `Rendering` toggles (`renderLit/Unlit/Forward/Emissive`, `emissionIterations = 4`, `renderReflections`, `renderHeatHaze`). **A mod sprite needs a material whose shader carries one of those pass tags. Reusing the game's own sprite material is safest, because it also brings recolour, ambient and overlay.**
- `OrthoSizer` (1920x1080, 16:9) is a separate helper for fixed-ortho cameras such as menus (INFERRED).

## 6. What this means for the sprite dev environment

1. **Viewer data model.** Each entity is a prefab with N SpriteRenderers (rider, steed, crown, torch, mask, gauntlet, reins, breath puff), each with its own Animator. The inventory comes from assets: for every RuntimeAnimatorController, list its parameters, states, transitions and clips, and for every clip its sprite keyframes and timing. The parameter names above are the vocabulary the code uses, so they label the viewer's state buttons.
2. **Skins.** Expand each base controller through all `AnimatorOverrideController`s: `BiomeSwapData.animatorSwapPool` for all 7 biomes, gender, `Rider` monarch overrides, the `player_king_special` clip, and Archer hunter/soldier.
3. **Colour.** Render previews through the recolour model (A/B/C + overlay + ambient). Until the shader's masking rule is decoded, show raw sprites plus a set-colour preview once it is known. The Blender states give every biome's real ambient colours, which can be sampled for the palette check.
4. **Live mode.** Through the mod platform, the ctl/REST server can drive a live entity by calling `Animator.SetTrigger/SetBool/SetFloat(hash)` or `Animator.Play(stateHash)`, the same path that `AnimationSync`/`IAnimReceiver` already use. It can also set `Mover` Speed and read `Animator.GetCurrentAnimatorStateInfo` for frame-accurate capture at zoom.
5. **New mod sprites.** Draw at 32 px per unit and point-filtered, and animate as AnimationClips on a controller, or an override of a game controller (the cheapest route: reuse the Steed controller with an AnimatorOverrideController so every `Steed` parameter works unchanged). Use the game's sprite material for lighting, and rotate projectiles like Arrow/Bolt, with a TrailRenderer if wanted.

## Open (needs the asset pass)
- The real controller graphs (state names, transitions and conditions per parameter), clip frame counts and sample rates, sprite PPU and pivots, and the recolour shader's mask rule. Also whether particle textures are pixel sheets.
- The tail of `Player.SetActionState` and `Steed.SetAnimation` (ISIL), to confirm the ActionState-to-trigger mapping. The source of Critter's hashes. The field that holds the one bilinear RenderTexture in `MainCamera.SetRenderSize`.
