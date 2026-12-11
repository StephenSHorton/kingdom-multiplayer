# SPRITES: how Kingdom Two Crowns' sprites, animations and behaviour states fit together

Status: research, 2026-12-11, build 27314101 (Unity 6000.3.8f1). Merges `research/SPRITES-CODE.md` (code side, from `dump/`) and `research/SPRITES-ASSETS.md` (asset side, from the game files), plus a new census of every controller and clip. The game folder was only read; the game was not launched. **This file holds names and numbers only, never art.**

Labels:
- **CONFIRMED**: read from type or field declarations, string literals, call tags (code), or decoded asset data.
- **CENSUS**: decoded by the census script below over `resources.assets` + `sharedassets0.assets` (3,065 of the game's 3,070 clips, 345 of 347 controllers, all 423 overrides; `sharedassets2` was not loaded). Decoded, so CONFIRMED in kind, but by one exploration script.
- **INFERRED**: reasoned from names, structure or partial decoding.

Census tooling (exploration only, not shipped, all gitignored): `tools-dl/sprites-explore/census.py` (writes `extract/census/anim.json`) and `q.py` (prints controllers by name regex; the cited set is in `extract/census/q-cited.txt`). Logic grown from `ent.py`. Fixes over `ent.py`: cross-file clip PPtrs are resolved through the controller file's externals (not "first clip with that pathID in either file"), and frame keys are counted **per sprite curve**, including the initial key, and distinct sprites are counted by the Sprite each key points at. Checked against the hand-verified numbers: `archer_idle` 10/10, `player_warhorse_gallop` 12/12, `player_warhorse_idle` 31/15, `troll_recover` 5/4.

How to read the clip columns below: `rate` = `m_SampleRate` (not the frame rate), `len` = clip length, `k/d` = sprite keys / distinct sprites on each sprite curve (`a+b+c` when one clip drives several renderers; **d is the number of drawings a reskin needs**), `L` = loops, `tr` = Transform bindings (anchors moved per frame). A key is one frame change; held frames are long gaps between keys. Sprites repeat inside many clips (for example `player_warhorse_idle`: 31 keys over 15 distinct sprites).

---

## 1. The model in one page

```
entity prefab
  +- SpriteRenderer (root) + Animator(controller or override)      <- body
  +- child SpriteRenderers, each with its own Animator if animated  <- rider, item back/front,
  |                                                                    crown, mask, gauntlet,
  |                                                                    breath puff, buff VFX
  +- child Transforms moved by clip curves (Rider Offset Anchor, Passenger, Foot Front/Back, Head)
  +- ParticleSystems (dust, sparkles, fire, smoke), TrailRenderers (arrow, bolt streaks)

behaviour code  --Animator.SetFloat/SetBool/SetTrigger(hash)-->  controller
controller: 1 layer (almost always), states -> one clip each (single-leaf blend tree), transitions on params
clip: PPtr curve on SpriteRenderer.m_Sprite -> list of Sprites; Transform curves; animation events
override: same state machine, (original clip -> replacement clip) pairs   <- biome, gender, skin, steed
sprite: 32 PPU, pivot mostly (0.5, 0), fixed canvas per entity, packed in an atlas page (RGBA32, Point, 1 mip)
material: Custom/PowerSprite2 variants (Pow-Recolor, Pow-Diffuse, Pow-Diffuse-Outline, ...)
light: per-sprite _AmbientResponse against Blender's ambient + LightFaker point lights
```

- **Stock Mecanim, no custom frame player** (CONFIRMED). About 184 types hold an `Animator`; parameters are cached hashes in statics named `AP<Name>`; some code calls `Animator.Play(stateHash)`.
- **Direct `SpriteRenderer.set_sprite`** in 46 types is for static swaps only (random variant, biome/season swap, gender, Greed mask, crown, building parts), never frame animation (CONFIRMED).
- **Movement is the float `Speed`** on every Animator a `Mover` registers. Walk/run/gallop are transitions on Speed thresholds. Facing is an X-flip, so there is no separate left/right art (CONFIRMED fields, INFERRED flip-only).
- **Networking replicates parameter hashes** (`AnimationSync`, `IAnimReceiver.SetAnimation`), so any tool can drive an entity by the same hashes (CONFIRMED).
- **Identity**: sprite names are not unique (2,920 duplicated names). Key every sprite and clip by `(file, pathID)` (CONFIRMED).

## 2. Numbers that every sprite obeys

| Fact | Value | Source |
|---|---|---|
| Pixels per unit | **32** (47,742 of 47,910 sprites); outliers 64 (63), 100 (34), UI | CONFIRMED assets; `ScreenManager.PixelsPerUnit = 32`, `Dejiggler.pixelsPerUnit = 32` in code |
| Position snap | 1/32 unit (`Dejiggler.RoundToPixels`); `Mover.PositionEpsilon` = 2 px | CONFIRMED |
| Camera zoom | integer screen px per game px; about **5** at 1920x1080, render texture about **384x216** | INFERRED from `RecomputeScreen` ISIL |
| Final frame | point-filtered render textures, blitted to a screen quad (one bilinear RT, probably reflection or heat haze) | CONFIRMED / INFERRED |
| Atlas pages | 33 atlases, all RGBA32, Point, 1 mip, Rectangle packing; 841 entries flipped H/V/180 | CONFIRMED |
| Pivot | (0.5, 0) for 35,668 sprites (feet at bottom centre) | CONFIRMED |
| Canvas sizes | 32x32 villagers and Greedlings; 64x64 and up for monarchs and steeds; common: 64x64 (7,477), 32x32 (6,986), 80x80 (3,788), 96x80 (3,546) | CONFIRMED |
| Clip sample rates | 12 (763 clips), 8 (515), 10 (475), 6 (431), 60 (273), 30 (135), 4 (100) | CONFIRMED |
| Real frame time | from key times, not the rate: gallop keys every 1/15 s at rate 30; idles hold frames for seconds | CONFIRMED |

`docs/design/ART.md` does not exist yet. It is to be written from the first live measurement (ECOSYSTEM step 3c); the numbers above are its static half.

## 3. Entity families: states -> clips -> frames

### 3.1 Steeds and monarchs (`player_king` and friends)

**Base controller `player_king`** (sharedassets0; CENSUS). Params: `Speed` F, `Eat` T, `Rear` T, `Spit` T, `ManualAttack` T, `Special` T.

| State | Base clip | rate | len | k/d | Notes |
|---|---|---:|---:|---|---|
| Stand | `player_king_idle` | 12 | 5.917 s | 26/16, L, tr3 | long holds |
| Walk | `player_king_walk` | 10 | 1.6 s | 16/8, L, tr3 | Speed > 0.01 |
| Run | `player_king_gallop` | 30 | 0.767 s | 12/12, L, tr3 | Speed > 2.5 |
| Eat | `player_king_eat` | 12 | 4.083 s | 37/14, L | |
| Rearing | `player_king_rearing` | 30 | 0.8 s | 13/13, L, tr3 | |
| `player_king_spit` | `player_king_spit` | 30 | 1.0 s | **no sprite curve** | empty slot, filled by each steed's override |
| Special | `player_king_special` | 60 | 1.0 s | **no sprite curve** | empty slot; `Rider.SetSpecialAnimation` overrides it |

- **89 overrides** of `player_king` (CENSUS) cover every steed and monarch body: warhorse, horse, stronghorse, bear, griffin (incl. skull island), lizard, stag, unicorn, darkunicorn, reindeer, wolf, spookyhorse, sleipnir, cerberus, chimera, pegasus, spider, donkey, molossian hound, camel, chariot, skeleton horse, crocodile, scarab, scorpion, beetle, gamigin, golem, sami, rainbowpony, blackcat, bmx bike/rider, plus monarch bodies (`player_king_*`, `player_queen*`, `player_armour_*`, `player_*_egypt`), mostly with biome variants (`_bamboo`, `_deadlands`, `_greece`, `_egypt`, `_norselands`).
- **Steeds with their own controllers** (more states than the base; CENSUS): `kelpie` (14 states: summer and frozen sets of idle/walk/run/eat/rearing/special plus two transforms; params add `TransformSummer`, `TransformWinter`), `player_hippocampus` (9 states: adds `ManualAttackDone`, `NoRider`, `boost`, `startWalking`), `player_boar_norselands` (Spit -> `player_boar_special_norselands`, 23/23), `player_daynighthorse_norselands` (two sprite curves per clip: horse + second layer), `catcart_norselands`, `Leashed Stamina Horse`.
- **Warhorse clip numbers** (`player_warhorse`, oak&birch; CENSUS + SPRITES-ASSETS): idle 12 Hz 6.5 s 31/15 (event `OnAnimStandStart`); walk 10 Hz 1.6 s 16/8; eat 12 Hz 3.75 s 38/14; gallop 30 Hz 0.767 s 12/12 (every 1/15 s) with 4 Transform bindings (Foot Back, Foot Front, Passenger, Rider Offset Anchor) and events `OnAnimGallopStart`, `OnAnimBackFootImpact` 0.033 s, `OnAnimFrontFootImpact` 0.333 s; rearing 30 Hz 0.8 s 13/13. Canvas 64x64, pivot (0.5, 0). **Drawings for a full warhorse-based reskin: 15 + 8 + 14 + 12 + 13 = 62**, plus whatever the fire slot's donor needs.
- **Spit/attack donors** (the "fire" slot; CENSUS):

  | Clip | rate | len | k/d | tr | Events |
  |---|---:|---:|---|---:|---|
  | `player_lizard_spit` | 12 | 1.25 s | 15/15, L | 2 | `OnSpitEnd` |
  | `Camel_Spit_Egypt` | 12 | 1.0 s | 12/12 | 2 | `PlaySpitAudio` |
  | `player_griffin_spit` | 30 | 1.6 s | 26/25 + 26/25, L | 3 | `OnAnimPushAttack` |
  | `player_wolf_spit` | 10 | 2.7 s | 27/27 | 4 | `OnWolfAttack`, `OnWolfAttackEnd`, `OnWolfAttackStopEnd/Mid`, `PlayAudioWithIndex3D` |
  | `player_boar_special_norselands` | 12 | 1.917 s | 23/23 | 2 | `EmpowerDust`, `EmpowerGround`, `PlayAudioWithIndex` |
  | `kelpie_special` | 12 | 1.5 s | 14/14 | 2 | `OnSpitEnd`, `PlayAudioWithIndex` |
  | `player_cerberus_special` | 10 | 1.3 s | 13/13, L | 4 | `OnAnimWalkStart` |
  | `player_chimera_special` | 11 | 0.909 s | 9/9, L | 4 | `OnAnimGallopStart` |
  | `player_hippocampus_boost` | 10 | 0.8 s | 8/8, L | 2 | `ManualAttackDone`, `OnAnimWalkStart` |
  | `player_cerberus_spit` / `player_donkey_spit` | | | 1/1 / none | | near-empty |

  A donor must fit on more than frame count: its **events need receivers** on the clone (the wolf events call into the wolf ability) and its **Transform bindings need matching child paths** (CRC32 of the path).

- **Mounted monarch = several sprites** (CONFIRMED): steed, rider body, item back, item front, crown (`RiderCrown`, its own layer through `SpriteLibrary`), torch. Rider frames sit in the `rulers` atlas (16,339 sprites, 1,178 name groups: body x item (staff, flail, book, sceptre, shield, bow, hammer) x front/back x steed action). Each layer plays the `player_king` state set and sits on the steed's `Rider Offset Anchor` curve. **Open:** which component assigns rider controllers per steed (MonoBehaviour data).
- **Steed attachments** (CONFIRMED, warhorse prefab): `Puff` child with controller `horse_puff` (one state `Puff`, 12 Hz 1.5 s 9/8), `[VFX] ActivateBuff` (controller `ActivateBuff`, clip `activateBuff` 33 Hz 0.576 s, two sprite curves 4/4 + 5/5, sprites `inspire_effect_*`), particles `Well Fed Sparkles` and `Brake Dust`, `reins`.
- **Steed colour** (CONFIRMED fields): `coatColor`, `maneColor`, `coatColor2`, `recolorToCoatOfArms`, `crownlessRecolourable`; per-biome sets via overrides; `PlayerHierarchyAnimator` (`IsCrownless`: `player_greed_transform_in/out`, 8 Hz 7/7).
- Enums (CONFIRMED): `SteedType` (38 values incl. P1/P2 pairs), `MonarchType` (33 values), `Player.ActionState` (`Walk, Run, Stand, Eat, Spit, Rear, ManualAttack, Transformed, Immobile, Glide`). ActionState -> trigger mapping is INFERRED by name.

### 3.2 Subjects (villagers)

All 32x32, pivot (0.5, 0), atlas `characters`; biome and gender versions are overrides (CENSUS). Profession changes swap the whole prefab (INFERRED).

| Controller | Params | States -> clip (rate, len, k/d) |
|---|---|---|
| `beggar` | Speed, Stun, Stunned, Eat | Stand `beggar_idle` (6, 8.167 s, 9/5 L); Walk (5, 1.2 s, 6/6); Run (8, 0.75 s, 6/6); Stunned `beggar_duck` (8, 0.375 s, 3/3); Eat (6, 4.167 s, 23/4); Die (6, 2.333 s, 10/9) |
| `peasant` | Speed, Bump, Ground, Get Up | Stand (6, 6.5 s, 16/6); Walk (7, 0.857 s, 6/6); Run (8, 0.75 s, 6/6); Bumped `peasant_stunned` (1/1); Get Up (6, 0.667 s, 4/4); Ground (1/1) |
| `worker` | Speed, Stunned, Push, Hammer | Stand (8, 6.875 s, 15/6); Walk (6, 1.0 s, 6/6); Run (7, 0.857 s, 6/6); Hammer (12, 1.0 s, 8/7); Push (4, 1.5 s, 6/6); Stunned (1/1) |
| `farmer` | Speed, Winter, Farm, Forage | 11 states: Stand (6, 5.167 s, 9/7), Walk (6/6), Run (6/6), Farm `farmer_work` (6, 5.833 s, 16/10), forage set (idle 7/7, walk, run, work 19/19, loop 8/8, putaway 6/6 both ways) |
| `archer` | Speed, Shoot, ShootPerfect, Idleness, Prepare, Die, Spawn | Stand `archer_idle` (6, 1.667 s, 10/10 L); Walk (6, 1.0 s, 6/6); Run (8, 0.75 s, 6/6, footstep events); Prepare `archer_shoot_prep` (8, 0.5 s, 4/4); Shoot (8, 0.625 s, 5/5); Ghost Die (18/18), Spawn (15/15) (Norselands ghost clips). 15 overrides (biome, gender, soldier). |
| `knight` | Speed, Slash, Retreat, Rally, PowerSlash, Land, Idleness, Die, Spawn, Block | Stand (6, 6.667 s, 14/8); Walk (6/6); Run (6/6); Slash (30, 0.633 s, 8/7); Retreat (4, 1.5 s, 6/6); Block (1/1); Rally (8, 0.875 s, 5/5); PowerSlash `knight_charge` (2/1); Land (8, 0.375 s, 3/3); Die `greed_knight_die` (7, 2.714 s, 19/19); 19 overrides |
| `pikeman` | Speed, Look Around, Readiness (int), Thrusting, Fishing | 21 states: Ready 0-3 / Readying / Unreadying by `Readiness` (1-3 keys each), Walk/Run per readiness (6/6), Thrusting (10, 0.7 s, 5/4), Look Around (7/7), Fishing (10, 4.7 s, 30/30) |
| `ninja` | OnSlash, OnSmokebomb, Speed, IsHiding, IsFiring, IsFisher, StartFishing, Catch, IsInDojo, ForceFish | 17 states: idle (7/7), walk, run (6/6), slash (20, 0.95 s, 10/10), block, hide (3/2), run_throw (6/6), smoke, fisher set (throw 15/15, catch 28/28), transitions (2/2) |
| `berserker_norselands` | Speed, Attack, Rage, Leap, LeapLand | Stand (11/8), Walk (8/8), Run (8/8), Slash (10, 1.0 s, 9/8), Rally (8/8), Leap (3/3), Leap Land (5/5) |
| `hermit_ballista` (21 overrides) | Speed, Build, Riding | Idle (8, 3.875 s, 14/6), Walk (6/6), Ride (1/1), Build (3/2) |
| `ghost` (guide) | Speed, Direction, Distance, CanPoint, IsCarrying | idle, gesture, gesture_away, point (8 Hz, 0.75 s, 6/6 each) |
| `JavelinThrower`, other `hermit_*`, `banker`, `merchant`, `mule`, `squire_norselands`, `stable_keeper_norselands`, `citizen_*` | | in the census, not tabled here |

Code-side names that the controllers above answer to are in SPRITES-CODE.md section 2 (for example `Worker.ASStand`, `Pikeman` `Ready 0..3`).

### 3.3 Greed

| Controller | Params | States -> clip (rate, len, k/d) |
|---|---|---|
| `troll` (Greedling) | Speed, Holding, Die, Charge, Recover, OnPush | Stand (4, 1.0 s, 4/4 L); Walk (9, 0.667 s, 6/6 L, `TrollFootstep`); Holding Walk (12, 0.5 s, 6/6 L); Charge (10, 0.4 s, 4/4); Recover (10, 1.3 s, 5/4, first frame held 0.6 s); Die (9, 1.0 s, 9/9). Every clip moves `Head` (hats follow). Mask is a separate renderer with `Sprite[] maskSprites` (static swap). Overrides `troll_ignited`; `troll_peasant` own controller + 5 overrides. |
| `troll_Lurker` | troll set + TreeUp, TreeDown | Stand (12, 0.833 s, 10/10), Charge (6/4), adds Climb Tree Up/Down (12, 0.5 s, 6/6), Tree Idle (12, 3.0 s, 36/36) |
| `CrownStealer` | Speed, Holding, Die, Charge, Recover, SeesCrown, isTouchingGround, InstantRecover, GoingDown, IsPouncingAtPlayer | Stand (10, 1.2 s, 12/12); Walk (15, 0.533 s, 8/8); jump (10, 0.4 s, 4/4); jump up/down (1/1 each); Recover `crown_stealer_cooldown` (30, 1.0 s, 12/12); Die (10, 3.0 s, 30/30) |
| `boss` (breeder) | Die, Speed, Puke, Throw, Bash, BashLeft, ThrowCrownstealer | Stand (4, 1.0 s, **4/4 x3**: three renderers, INFERRED body, mask, gauntlet); Walk (6, 1.0 s, 6/6 x4); Bash right (15 Hz) / left (5 Hz) (7/7 x3); Puke (6, 1.5 s, 9/9 x3); Throw (6, 2.0 s, 10/9 x3); ThrowCrownstealer (4+3+4+4); Die (6, 4.667 s, 28/28). 9 overrides (ignited, party, ...). |
| `squid` (floater) | Die, Attack, Speed, VerticalSpeed | Move (8, 1.0 s, 8/8 L); Attack (12, 0.75 s, 9/9); Die (16, 3.125 s, 14/13); Dive In (4/4) / Out (3/3) |
| `greed_archer` | Speed, IsStone, IsAttacking, IsDead | Stand (6/6), Walk (6/6), Run (16 Hz, 6/6), Prepare (5/4), Shoot (6, 0.667 s, 4/4), Close (2/2), death (12, 1.167 s, 14/14), stoned (1/1). Loose 96x64 sheets, not atlased. |
| `greed_crusher_norselands` | Walk, WindUp, Bump, GetUp, Death, Speed, Stunned, Idle | Idle, Walk, Charge (18 Hz), BackUp, WindUp (8/8 each); Bump, Stunned, GetUp (4/4); Death (10, 2.1 s, 13/12) |
| `greed_golem` | Advance, Jump, Retreat, Die, Speed, Dizzy | Inactive, Advancing (8/8 x3), Jumping (11/11 x3), Die, Dizzy, Lying Down, Getting Up, Retreating; three renderers and 8-17 Transform bindings per clip (a puppet of parts) |
| `GreedQueen` | Attack, Bind, Enrage, SkipIntro (bools) | Intro (10 Hz, 13.2 s, 132/12), Attack (8 sprite curves), Idle (7), Bind (4), Enrage (10); 13 Transform bindings: a multi-part puppet |
| `Greed Ruler` | Vanish | Idle (8, 0.75 s, 6/6), Vanish (8, 4.0 s, 32/32 + 2/2) |
| Others | | `anubis_warrior`, `apesh`/`Apesh_Egypt`, `serpent_head` (16 states), `GreedWall`, `greed_bunny_01`, `portal_crypt`, `goo` (Greed goo spin, 15 Hz, 11/10) |

Shared Greed visuals (CONFIRMED): `Pow-Diffuse-Outline` material with keywords `GREEDFACE_ON`, `OUTLINE_ON`; spawn tint, freeze overlay colour, petrify shader parameters.

**Portal** (`portal`; CENSUS): Closed_Idle (1/1), Open (8 Hz, 1.5 s, 10 sprite curves: 11/11 + nine 12/4), Idle (8, 2.0 s, 16/16 + 16/16), Close (like Open), Destroy (16, 1.688 s, 19/19), permanent destroy (7, 7.571 s, 53/53), beach attack/attack_open (10 curves, 20 keys each).

### 3.4 Critters and animals (atlas `wildlife`)

| Controller | States -> clip (rate, len, k/d) |
|---|---|
| `bunny` (rabbit; 11 overrides) | Stand (1/1), Walk (16, 0.625 s, 10/10), Die/Spawn `bunny_dead` (1/1) |
| `deer` (4 overrides) | Stand `deer_look` (4, 4.25 s, 5/3), Walk (14, 1.071 s, 8/8), Run (25, 0.68 s, 8/8), Eat (6, 6.333 s, 21/5), eat_short (11/4), Die/Spawn (20, 0.5 s, 8/8) |
| `boar` (9 overrides incl. `_fire` sets per biome) | Appear `boar_jump` (12, 1.417 s, 17/17), Run (12, 0.5 s, 6/6), Bump (5/5), Stunned (4/4), Roar (12, 2.417 s, 29/29), Dead (12, 1.167 s, 14/14) |
| `dog` (6 overrides) | 12 states: 3 idles by `IdleIndex` (29/8, 13/13, 14/14), Walk/Run (12 Hz, 6/6), Jump (1/1), Howl (6/6), Guard (5/5), Taken (16/4), Bark (10/4), Walk & Bark, Run & Bark |
| `cat_norselands` | idle (12, 8.583 s, 50/25), walk (8/8), run (20 Hz, 12/12), coin (14/8), catch (21/20), Jumping (8/8), Grabbed (3/2), sleep (9/8) |
| `bird` / `gull` / `vulture_egypt` | Peck (`bird_idle` 3 Hz, 6.333 s, 6/4), Fly (`bird_fly` 30 Hz, 0.3 s, 6/6), gull Get Ready |
| `golden_hind`, `fish`, `boar_piglet`, `greed_bunny_01`, `BataBull` | in the census, not tabled here |

`Critter` (generic) gets its bool hashes through `IAnimReceiver.SetAnimation`, so its live parameter source is not in its own statics (CONFIRMED absence). Per-biome recolour gradients in `BiomeData` (`dogColors`, `wolfPupColors`, `beggarColors`, `deerColorA/B`).

## 4. Projectiles

Projectiles are **one sprite turned by code to its velocity**, not frame animation, except where noted (CONFIRMED).

| Projectile | Render | Notes |
|---|---|---|
| Arrow | one sprite `arrow` **8x4**, pivot (0.5, 0.5), atlas `objects`, `Pow-Diffuse`; TrailRenderer; no Animator | `Arrow.shouldOrientate`; impact prefabs `Arrow Hits Ground/Wall/Water`; water splash is an Animator state (`AP_SPLASH`) |
| Fire Arrow | own controller **`fire_arrow`** (and `Fire Arrow`): one state, 60 Hz rate, 0.25 s, 4/4, loop | the only animated flying projectile found **by a clip-name search** (`bolt`, `arrow`, `boulder`, `rock`, `projectile`); the obvious donor for anything that animates in flight (a missile's exhaust) |
| Ghost Arrow, ArtemisArrow | arrow variants | |
| Bolt (ballista) | one sprite + TrailRenderer, rotated; `BoltData` damage 12, maxHits 10, shootForce 20 | `Ballista` has `Sprite[] reloadFrames` (code-driven frames) |
| Boulder (catapult) | one random rock sprite (`RandomizeSprite`), dust + fragment spawners | Catapult arm: `catapult_fire` is **Transform-only** (60 Hz rate, 2.133 s, one Transform binding with about 130 key times, no sprite curve), with events `ReleaseProjectileFromAnimation`, `ArmImpactFromAnimation`, `FiringDoneFromAnimation`. So the game moves this part by curve, not by frames (INFERRED: the arm's rotation). |
| Bomb (pushed barrel) | own controller `bomb`: ready (8 Hz, 9/9), flickering highlight (30 Hz, 10/8 + 16/8), damaged 1-3 (1/1 each), damaged_explosion (14 Hz, 2.071 s, 17/16) | |
| Spit (steed) | pooled MonoBehaviour, `ManualAttackObject` subclasses (`Barrier`, `DamagingArea`, `SpiderWeb`, `Trap`, `Merchandise`) | `SpitSteedAbility.ChangeSpitPrefab` is public |
| FallingVolcanoRock | sprite swap spawning/non-spawning, gradient tint, TrailRenderer, dust | |
| Greed projectiles | `DamageSource.GreedProjectile`; boss puke/throw are body clips | prefab sprites not surveyed yet |

## 5. Effects

Three kinds (CONFIRMED): **Animator clips** (impacts, splashes, coins, portals, buffs), **ParticleSystems** (1,739 in the files: fire, smoke, dust, sparkles), **TrailRenderers** (arrow and bolt streaks).

| Effect | Controller -> clip (rate, len, k/d) |
|---|---|
| Explosions | `oil_barrel` Explode `oil_barrel_explosion` (10, 0.4 s, 4/4), Loop (7, 1.0 s, 7/7), Fade (8, 1.25 s, 7/6); `greek_fire_explosion` (10, 0.4 s, 4/4); `bomb_damaged_explosion` (14, 2.071 s, 17/16) |
| Smoke | `Smokebomb`: smokebomb_in (8, 1.25 s, 10/10, event `ReturnToPool`), smokebomb_out (8, 1.375 s, 11/11); `horse_puff` (12, 1.5 s, 9/8) |
| Dust / landing | `griffin_spawn_crash_dust` (20, 1.5 s, 18/18) |
| Water | `splash_mid` (10, 0.9 s, 9/9), `stream_splash`, `waterfall_splashes` |
| Lightning | `effect_lightning_strike`: 3 variations by int `Variation` (12 Hz, about 1.2 s, 14/13 each) |
| Buffs | `ActivateBuff`/`Inspire` (`inspire_effect_*`), `BlessingofAnubis`, `AngerofAnubis` |
| Coins | `coin`: coin_spin (12, 0.917 s, 9/8 L), stationary (1/1); per-biome overrides |
| Fire | `Flame` = fire ParticleSystem + smoke ParticleSystems + glow sprite + Unity Light (lit through `LightFaker`), flicker 0.15 s, BlueFire variant. Particle textures being pixel sheets is INFERRED. |
| Debris | `VfxDebris`/`SoftDebris`/`Debris`, pixel-snapped by `Dejiggler` |

Animation events wire effects and sound into clips: `PlayAudioWithIndex` (262), `PlayRunningFootstepSound` (143), `StartAbilityOnCooldownIndicator` (111), `OnAnimUseItem` (108), `OnAnimGallopStart` (70), foot impacts (55 each), `OnSpitEnd` (11), `ReturnToPool`. A new sprite set that rides a vanilla clip keeps them.

## 6. Variants: biome, gender, skin

- **Override controllers carry the variants** (CENSUS): `player_king` 89, `hermit_ballista` 21, `knight` 19, `archer` 15, `ghost` 14, `bunny` 11, `castle` 10, `boar`/`boss`/`chest`/`coin` 9, `farmer`/`worker` 8, `beggar` 7, `dog`/`peasant` 6.
- **What picks an override is MonoBehaviour data** (CONFIRMED types): `BiomeSwapData.animatorSwapPool` (via `BiomeAnimationSwapper`), `spriteSwapPool` (via `BiomeSpriteSwapper`), `seasonalSwaps`, `GenderAnimatorSelector._femaleAnimators`, `Rider` override pairs and `_perBiomeModelFallbacks`, `Archer.hunterAnimator`/`soldierAnimator`. Typetrees are stripped, so this wiring is **not readable from disk yet**; it is the main thing a live read must supply.
- Biomes: `OakAndBirch, Shogun, Deadlands, Norselands, K80sOakAndBirch, Greece, Egypt`. Steed atlases are per biome (`steeds-oak&birch`, `-bamboo`, `-deadlands`, `-norselands`, `-greece`, `-egypt`, `-common`), with the same frame names in each.

## 7. Palette and lighting

- **No palette texture or LUT is used by the code** (CONFIRMED absence in code; the assets were not searched for one). The game's palette is whatever colours its sprites use. A "game palette" for our tools therefore has to be **computed**: colour sets per atlas or entity family, taken from the pixels on the user's own install.
- **Recolour** (`Pow-Recolor`, `RECOLOR_ON`): `_RecolorA/B/C` set per renderer by `BaseSpriteFX` (instanced material). A three-channel key recolour is INFERRED; **which source colours map to A/B/C is undecoded** (shader asset, or a live read). Raw atlas pixels therefore do **not** match the in-game look of archers, steeds and monarchs.
- **Overlays**: `_Overlay` (flash, fade, blink, glow), `_OutlineColor` (Greed), petrify, freeze, spawn tint (CONFIRMED properties).
- **Light**: `_AmbientResponse` per sprite against a global ambient from `Blender` states (keyed by category, part of day, weather, season; colours `ambientColor`, `additiveColor`, `hazeColor`, `fillTop/Bottom`, `overlayColor`, `sunTint`, `moonTint`, ...), plus up to 100 point lights from `LightFaker`. Mod sprites get all of this for free **if they keep the game's sprite material** (CONFIRMED properties, INFERRED behaviour).
- So a sprite's on-screen colour = atlas pixel -> recolour (A/B/C) -> overlay -> ambient x response + point lights -> point-filtered upscale.

## 8. What is decodable where

| Data | From disk (own reader) | Only live |
|---|---|---|
| Atlas pages, sprite rects, offsets, flips, pivots, PPU | yes (verified with UnityPy) | |
| Clips: sprite keys, timing, Transform curves, events | yes (streamed-clip decoder verified) | runtime `AnimationClip` has no curve access |
| Controllers: params, states, transitions, conditions | yes (`m_TOS` names present) | |
| Override pairs | yes | |
| Prefab trees, renderer/Animator/material per child, CRC32 paths | yes | |
| Which override/sprite swap a biome, gender, monarch or steed uses | no (MonoBehaviour, stripped typetrees) | yes: live objects through our il2cpp bindings |
| Recolour values per renderer, Blender ambient per biome/time | no (MonoBehaviour / material instances) | yes |
| Particle look, trails, lit colours | partly (ParticleSystem module data is big and engine-side) | yes, as rendered frames |

Runtime reads available in build 27314101 (CONFIRMED in `dump/index/methods.tsv`): `Animator.SetTrigger`, `Play`, `GetCurrentAnimatorStateInfo`, `Update`, `set_speed`, `get_parameters`, `get/set_runtimeAnimatorController`, `Rebind`; `AnimatorStateInfo.get_shortNameHash`, `get_normalizedTime`; `AnimatorOverrideController.GetOverrides`; `SpriteRenderer.get/set_sprite`; `Sprite.get_rect`, `get_textureRect`, `get_pivot`; `Texture2D.ReadPixels`, `RenderTexture.set_active`, `GetTemporary`; `Graphics.CopyTexture`; `ImageConversion.EncodeToPNG`; `Resources.FindObjectsOfTypeAll`; `ParticleSystem.Simulate`/`Play`. `Texture2D.GetRawTextureData<T>` survives as a generic (works only on CPU-readable textures). **Not found:** `Texture2D.GetPixels32`/`GetPixel`, `Graphics.Blit`, `Camera.Render`, `AnimationClip.SampleAnimation`/`get_events`, `RuntimeAnimatorController.get_animationClips`.
- **Pixels**: a GPU read-back route exists in principle (`Graphics.CopyTexture` or drawing a sprite into a RenderTexture, then `RenderTexture.set_active` + `Texture2D.ReadPixels` + `EncodeToPNG`); untested, and atlas textures are probably not CPU-readable.
- **Clip keyframes and state graphs cannot be read at runtime** in this build (no curve or clip-list access); only the current state and sprite can be observed.
- So disk is the source for art, clips and graphs; the live side adds wiring, current state and rendered frames.

## 9. Open items

- MonoBehaviour wiring: `BiomeSwapData`, `GenderAnimatorSelector`, `Rider` overrides and rider-layer assignment per steed (live read, or typetrees generated from `dump/cpp2il-dll-il-recovery`).
- Recolour key rule of `Pow-Recolor` (ECOSYSTEM step 3a live read).
- Whether sprites use partial alpha anywhere (needed for the art check: binary alpha or not). Measurable from disk.
- Particle textures: pixel sheets or not; per-effect particle settings.
- Greed projectile prefabs; `Player.SetActionState` / `Steed.SetAnimation` tails (ActionState -> trigger).
- `sharedassets2.assets` (5 clips) not in the census.
