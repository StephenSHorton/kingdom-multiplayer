# Sprite data in Kingdom Two Crowns: how it is stored

Status: research, 2026-12-11, buildid 27314101 (Unity 6000.3.8f1, Windows x64). The game folder was only read. The game was not launched. This file holds structure and numbers only, no art.

Purpose: the groundwork for a sprite workbench. The workbench should show every sprite state of every entity (steeds, monarchs, villagers, Greed, critters, projectiles, effects) and let us put together new sprites for mods.

## Exploration tooling (not shipped)

- Tool: **UnityPy 1.25.4**, installed in an isolated venv at `tools-dl/unitypy-venv`.
  - It reads 6000.3.8f1 (SerializedFile v22) with no patches.
  - The engine classes load from UnityPy's built-in type templates, because the game's typetrees are stripped.
- Scripts: `tools-dl/sprites-explore/*.py` (gitignored). Each takes the `KingdomTwoCrowns_Data` path as its first argument.
  - `inv.py`: per-file inventory.
  - `tex.py`: textures and atlases.
  - `stats.py`: global census. Its output is in `stats.out`.
  - `ent.py`: one controller, override or clip, including the streamed-key decoder.
  - `pref.py`: prefab tree with CRC32 path hashes.
  - `spr.py`: sprite rect, atlas and texture data.
  - `verify.py`: atlas flags and curve storage.
  - `mb.py` and `ms.py`: MonoBehaviour script names, read raw.
- Samples: a few decoded frames (archer, Greedling, warhorse gallop, arrow) and one atlas page are in `extract/samples/`. `extract/` is gitignored (commit 939950e).
- Quirks in UnityPy:
  - **AnimatorController** reads only through `read_typetree()`, after unwrapping the `OffsetPtr` `{data: ...}` wrappers.
  - **AnimationClip** curve data reads the same way.
  - **MonoBehaviour** `read()` fails because the game's typetrees are stripped. The `m_Script` PPtr can still be read raw: an int32 fileID and an int64 pathID at byte 16 of the object.
  - `Sprite.image` returns the **trimmed** texture rect, not the full `m_Rect` canvas.

## 1. Files and counts

All files are SerializedFile **format 22**, Unity `6000.3.8f1`, platform 19 (StandaloneWindows64). **Typetrees are stripped** (`EnableTypeTree = false`) in every file. There are no AssetBundles and no Addressables.

| File | Objects | What matters for sprites |
|---|---:|---|
| `sharedassets0.assets` (+ `.resS` 413 MB) | 37,970 | 31,865 Sprites, 12 SpriteAtlases (incl. `characters`, `greed`, `rulers`, `steeds-oak&birch`, `objects`, `ui`), 109 Texture2D, 215 clips, 46 controllers |
| `resources.assets` (+ `.resS` 682 MB) | 152,457 | 16,044 Sprites, 21 SpriteAtlases (biome steeds, buildings, environment, `wildlife`, `effects`, `serpent`, `queen`), 511 Texture2D, 2,850 clips, 299 controllers, 416 override controllers, 25,408 GameObjects (the `Resources/` prefabs) |
| `level0`-`level6` | 1k-23k each | Scene objects. 9.4k SpriteRenderers and 1.1k Animators in all. No Sprite or Texture objects of their own. |
| `sharedassets2.assets` | 163 | 1 texture, 1 sprite, 5 clips |
| `sharedassets1/3-6.assets`, `globalgamemanagers*` | small | `globalgamemanagers.assets` holds the 3,358 MonoScripts (class names) |
| `resources.resource` (1.4 GB), `sharedassets*.resource` | | Streamed audio (3,652 AudioClips). No art. |

Totals over all files:

| Type | Count |
|---|---:|
| Sprite | 47,910 (43,724 distinct names; 2,920 names are shared by more than one Sprite) |
| SpriteAtlas | 33 (no variants, each tag = name) |
| Texture2D | 622 (50 are atlas pages named `sactx-<page>-<W>x<H>-<format>-<atlas>-<hash>`; 572 are loose) |
| AnimationClip | 3,070 (3,000 distinct names) |
| AnimatorController | 347 |
| AnimatorOverrideController | 423 |
| SpriteRenderer | 24,899 |
| Animator | 2,939 |
| ParticleSystem | 1,739 (some effects are particles, not sprite animation) |

**Sprite identity:** names are not unique. For example, `archer_idle_0` exists three times: once for the archer, once for the female archer and once as the Greed Archer frame. `player_warhorse_gallop_0` exists once per biome atlas. Clips reference sprites by `(fileID, pathID)`. Our tool must key every sprite by **(file, pathID)**, never by name.

## 2. Textures and atlases

- **Pixels per unit:** 47,742 of 47,910 sprites use **32 PPU**. The outliers are 64 PPU (63), 100 PPU (34) and a few UI and odd values.
  - 32 PPU is the number for `docs/design/ART.md`: one game pixel is 1/32 world unit.
- **Atlas pages:** all are `RGBA32` (format 4), uncompressed, **Point filter**, and have **1 mip**.
  - Sizes run from 1024² to 4096² (e.g. `characters` 2×2048², `greed` 2048² + 1024², `rulers` 4 pages).
  - The only exception is `ui_bilinear`: DXT5, bilinear, 2 pages.
- **Loose textures** (572):
  - 484 are RGBA32 with point filter.
  - The rest are fonts (Alpha8: `*_TMP Atlas`, Noto SDF), controller glyph sheets (DXT5 bilinear, `KeyboardMouse`, `PlayStationControllers`), one BC7 `noiseTexture`, and a handful of RGB24 or DXT1 textures.
  - Format numbers map through UnityPy's `TextureFormat`: 1 Alpha8, 3 RGB24, 4 RGBA32, 10 DXT1, 12 DXT5, 25 BC7.
  - Every texture that matters for gameplay sprites is raw RGBA32. **No block decompression is needed** for sprites.
- **Where the pixels are:** pixel data is in `<file>.resS`, located by `m_StreamData` (offset and size). Rows run bottom-up (Unity texture origin is bottom-left).
- **Sprites by atlas:**

  | Atlas | Sprites |
  |---|---:|
  | `rulers` | 16,339 |
  | `characters` | 7,999 |
  | `greed` | 1,965 |
  | `wildlife` | 1,549 |
  | `steeds-greece` | 1,438 |
  | `steeds-norselands` | 1,281 |
  | `steeds-oak&birch` | 1,223 |
  | `steeds-egypt` | 1,044 |
  | `steeds-bamboo` | 1,036 |
  | `steeds-deadlands` | 1,019 |
  | `ui` | 1,001 |
  | `objects` | 742 |
  | `effects` | 454 |
  | `steeds-common` | 244 |
  | `queen` | 102 |
  | **Not atlased** | 1,348 |

  The rest are buildings and environment per biome, `cave`, `serpent` and `clouds`.
- **Not-atlased sprites** (1,348) are cut from 379 loose **grid sprite sheets**. Examples: `greed_archer_idle` 96×64 (3×2 cells of 32²), `gift_open`, `Monument_Giant_Bonfire_*`, `bmx_*`, `rainbow_pony_*`. For these, `m_RD.texture` points at the sheet and `m_Rect` is the cell.

### Atlas render data (decoded from the `SpriteAtlas.m_RenderDataMap` entries)

- The Sprite has `m_SpriteAtlas` set and `m_RD.texture = null`. The real data is the atlas entry keyed by `m_RenderDataKey`:
  - the page `texture`;
  - `textureRect` and `textureRectOffset`;
  - `uvTransform`;
  - `settingsRaw`;
  - the mesh (vertices and indices).
- **`settingsRaw` across 46,562 entries.** The bits are packed, packingMode, rotation (4 bits) and meshType.

  | packed | packingMode | rotation | meshType | Entries |
  |---|---|---|---|---:|
  | 1 | 1 = Rectangle | 0 | 1 = Tight | 44,636 |
  | 1 | 1 = Rectangle | 0 | 0 = FullRect | 1,085 |
  | 1 | 1 = Rectangle | 1 = FlipHorizontal | any | 779 |
  | 1 | 1 = Rectangle | 2 = FlipVertical | any | 56 |
  | 1 | 1 = Rectangle | 3 = Rotate180 | any | 6 |

  - Packing is always **Rectangle**, so each sprite owns an exclusive rectangle on its page and needs no polygon masking.
  - **841 entries are flipped or rotated.** Our blitter must undo flip H, flip V and 180°. Rotate90 does not occur.
- **The rects are fractional:** 40,561 of 46,562 `textureRect`s have fractional edges, like the ±0.076 px that comes from the tight-mesh outline.
  - Integer pixel bounds: `x0 = floor(x)`, `y0 = floor(y)`, `x1 = ceil(x + w)`, `y1 = ceil(y + h)`.
  - The padding around each rect is transparent, so rounding outward is safe.
  - The mesh is not needed to cut a frame.
- **Frame reconstruction recipe:**
  1. Make a canvas of `m_Rect.width × m_Rect.height` (e.g. 32×32 or 64×64).
  2. Blit the integer texture rect at `textureRectOffset` (floored) inside it, after un-flipping.
  3. Flip rows for top-down image formats.
  4. Place the canvas at `pivot × rect size`.

  Examples:
  - `archer_shoot_0`: rect 32×32, trimmed to about 22×22 at offset (3, 0), pivot (0.5, 0).
  - `player_warhorse_gallop_0`: rect 64×64, trimmed to 58×37 at offset (0, 0), pivot (0.5, 0).

  Skipping the offset makes animations jitter, because every frame is trimmed differently.
- **Frame canvases:** most frames sit in a fixed canvas per entity, with the pivot at bottom-centre (0.5, 0) for 35,668 sprites. Common canvas sizes:

  | Canvas | Sprites |
  |---|---:|
  | 64×64 | 7,477 |
  | 32×32 | 6,986 |
  | 80×80 | 3,788 |
  | 96×80 | 3,546 |
  | 96×64 | 1,236 |
  | 156×84 | 986 |

  Villagers and Greedlings are 32², monarchs and steeds 64² and up.

## 3. Animation data

### Clips (3,070)

- **Sprite frames** are a PPtr curve on `SpriteRenderer.m_Sprite`: generic binding `typeID 212`, `isPPtrCurve = 1`, customType 23. There are 4,454 such bindings in 3,070 clips.
  - Some clips drive several renderers (one sprite curve each, told apart by path hash), so the frame mapping must be read **per curve**.
  - `pptrCurveMapping` is the list of sprite PPtrs.
  - The key *value* is an index into that list.
- **Key storage:** keys sit in `m_MuscleClip.m_Clip.m_StreamedClip.data`, which is a uint32 array read as frames:
  - `float time`, then `uint32 count`;
  - then `count × (uint32 curveIndex, float coeff[4])`. For a PPtr curve, `coeff[3]` is the mapping index.
  - The first frame is at time −FLT_MAX (initial values). The real keys follow it.
  - `m_StreamedClip.curveCount` came back as 0 even when keys were present, so do not trust it. Decode until the data runs out.
  - The dense clip is unused (curve count 0 everywhere).
  - About 290 sprite-curve clips also carry a non-empty `m_ConstantClip`. By Unity's layout these are curves that never change (single-frame poses, static offsets).
  - Curve index order is streamed, then dense, then constant (Unity convention). I verified the streamed part only.
- **Sample rate is not frame rate.** `m_SampleRate` counts:

  | Rate | Clips |
  |---:|---:|
  | 12 | 763 |
  | 8 | 515 |
  | 10 | 475 |
  | 6 | 431 |
  | 60 | 273 |
  | 30 | 135 |
  | 4 | 100 |

  Real frame timing comes from the key times:
  - warhorse gallop: rate 30, keys every 0.0667 s (about 15 fps);
  - idles: long holds (`player_warhorse_idle` holds frame 0 for 2.08 s, then 9 frames at 1/12 s, a hold, and more frames);
  - frames are reused (idle uses 15 unique sprites over 31 keys).

  Each frame's duration = next key time − this key time. The last frame lasts until `m_StopTime`, which is the last key + 1/rate.
- **Frame counts** (sprite-mapping entries per clip):

  | Entries | Clips |
  |---|---:|
  | 6 (most common) | 408 |
  | 1 | 279 |
  | 8 | 202 |
  | 4 | 159 |
  | 40 or more | 273 |

- **Other bindings:**

  | Binding | Count | Use |
  |---|---:|---|
  | Transform localPosition (typeID 4, attr 1) | 2,910 | Child anchors move per frame: rider seat, feet, Greed head |
  | MonoBehaviour fields | 365 | Script fields keyed by the clip |
  | SpriteRenderer float / colour properties | about 700 | Hashed attributes |
  | GameObject active (typeID 1) | 149 | Turns children on and off |
  | Light and particle properties | | |

  The binding `path` is the **CRC32 of the transform path** relative to the Animator. Examples:

  | Path | CRC32 |
  |---|---|
  | `Rider Offset Anchor` | 395625431 |
  | `Passenger` | 3105778302 |
  | `Foot Front` | 481077266 |
  | `Foot Back` | 2189308414 |
  | `Head` (Greedling) | 130111906 |

  They are resolved by walking the prefab tree and hashing each path.
- **Animation events:** about 2k in all. They are gameplay and sound hooks:

  | Event | Count |
  |---|---:|
  | `PlayAudioWithIndex` | 262 |
  | `PlayRunningFootstepSound` | 143 |
  | `OnAnimUseItem` | 108 |
  | `OnAnimWalkStart` | 78 |
  | `OnAnimGallopStart` | 70 |
  | `OnAnimBackFootImpact` | 55 |
  | `OnAnimFrontFootImpact` | 55 |
  | `SpawnSteeds` | 48 |
  | `TrollFootstep` | 34 |

  A new sprite set that rides a vanilla clip keeps these events.

### Controllers (347) and overrides (423)

- **States:** almost all controllers have 1 layer. The median is 2 states and the biggest is `Glyph` with 56; unit controllers have 6-21.
  - Each state plays one clip. No real blend trees were seen: each state has a single-leaf blend-tree constant holding the clip index.
- **Names are hashed.** State, parameter and transition names are hashes, resolved through the controller's `m_TOS` table (hash to string), which is present.
- **Parameter types:** 1 Float, 3 Int, 4 Bool, 9 Trigger. Common parameters:

  | Parameter | Type | Controllers |
  |---|---|---:|
  | `Speed` | Float | 61 |
  | `OnBirth` | Bool | 29 |
  | `Special` | Trigger | 20 |
  | `Die` | Trigger | 17 |
  | `Eat` | Trigger | 13 |
  | `Rear` | Trigger | 13 |
  | `Recover` | Trigger | 13 |
  | `Spit` | Trigger | 12 |
  | `ManualAttack` | Trigger | 11 |
  | `Attack` | Trigger | 10 |
  | `Shoot` | Trigger | 5 |
  | `Prepare` | Bool | 4 |
  | `Holding` | Bool | 4 |

- **Transitions:** condition modes are 1 If, 2 IfNot, 3 Greater, 4 Less. The workbench can show the state graph straight from this data.
- **Override controllers carry all the variants**: biome, gender and per-steed. Bases by number of overrides:

  | Base | Overrides | What the overrides are |
  |---|---:|---|
  | `player_king` | 89 | Every steed and every monarch body |
  | `hermit_ballista` | 21 | |
  | `knight` | 19 | |
  | `archer` | 15 | |
  | `ghost` | 14 | |
  | `bunny` | 11 | |
  | `boss` | 9 | The Greed breeder |

  An override is a list of (original clip → replacement clip). The state machine stays the base's.
- **What picks an override** is MonoBehaviour data, which we cannot read yet (see section 6):
  - `BiomeAnimationSwapper` and `BiomeSpriteSwapper` on the entity;
  - the `BiomeSwapData` asset with `animatorSwapPool` (RuntimeAnimatorController → AnimatorOverrideController), `spriteSwapPool`, `prefabSwapPool`, `poolSwapData` and `seasonalSwaps`;
  - `GenderAnimatorSelector._femaleAnimators`.

## 4. Three entities in detail

### Archer (villager) and Arrow (projectile)

- **Prefab** `Resources/…/Archer` (resources.assets pid 23968):
  - Root SpriteRenderer, material `Pow-Recolor`, starting sprite `archer_idle_0`.
  - Animator with controller `archer`, plus Rigidbody2D and CapsuleCollider2D.
  - Children: `Physical Collider` and `Pseudo Target`.
  - Scripts: `Wallet`, `Character`, `Archer`, `FixedTransform`, `SpriteRendererFX`, `Damageable`, `Mover`, `Persistent`, `PositionSync`, `AnimationSync`, `BiomeAnimationSwapper`, `GenderAnimatorSelector`, `Buffable`, `Petrifiable`, `Embarkee`.
- **Controller `archer`** (resources.assets pid 7037):
  - Parameters: `Speed` (Float), `Shoot` (Trigger), `ShootPerfect` (Trigger), `Idleness` (Float), `Prepare` (Bool), `Die` (Trigger), `Spawn` (Trigger).
  - States and transitions:

    | State | Clip | Goes to |
    |---|---|---|
    | Stand | `archer_idle` | Walk if Speed > 0.005; Prepare if Prepare |
    | Prepare | `archer_shoot_prep` | Shoot on Shoot or ShootPerfect; Stand if not Prepare or if Speed > 0.005 |
    | Shoot | `archer_shoot` | Stand or Prepare at exit time |
    | Walk | `archer_walk` | Stand if Speed < 0.005; Run if Speed > 1 |
    | Run | `archer_run` | Walk if Speed < 1 |
    | Ghost Die | `ghost_archer_1_death_norselands` | From Any State on Die |
    | Spawn | `ghost_archer_1_spawn_norselands` | From Any State on Spawn |

- **Clips:**

  | Clip | Rate | Frames | Length | Loops | Events |
  |---|---:|---:|---:|---|---|
  | `archer_idle` | 6 | 10 | 1.667 s | yes | |
  | `archer_walk` | 6 | 6 | 1.0 s | yes | |
  | `archer_run` | 8 | 6 | 0.75 s | yes | `PlayRunningFootstepSound` at 0 and 0.375 s |
  | `archer_shoot_prep` | 8 | 4 | 0.5 s | no | |
  | `archer_shoot` | 8 | 5 | 0.625 s | no | |

  - Each clip has one sprite curve, evenly timed.
  - Frames are 32×32 at 32 PPU, pivot (0.5, 0), in atlas `characters` (sharedassets0).
- **Variants:** 15 overrides of `archer`, covering biome, gender and soldier versions:
  - `archer_greece` / `_bamboo` / `_deadlands` / `_female_egypt` / `_male_egypt` / `_female_greece`;
  - `archer_soldier*`;
  - `archer_norselands` is a separate controller with 16 states.
  - `archer_greece` swaps 5 clips 1:1. In it, the same sprite PPtr can repeat (held frames).
- **Arrow** (prefab pid 23906):
  - One SpriteRenderer with sprite `arrow`: **8×4 px**, pivot (0.5, 0.5), 32 PPU, atlas `objects`. Material `Pow-Diffuse`.
  - Also CapsuleCollider2D, Rigidbody2D, **TrailRenderer**, and scripts `Arrow`, `SpriteRendererFX`, `NetworkSoftSimulator`.
  - **No Animator**: the arrow is one sprite turned by code to follow its flight (`Arrow.shouldOrientate`) with a trail.
  - Related prefabs: `Fire Arrow`, `Ghost Arrow`, and impact effects such as `Arrow Hits Ground/Wall/Water` and the Artemis VFX.
  - Projectiles in general are likely single-sprite or particle objects, so the workbench must show prefab sprites, not only clips.

### Greedling (`Troll`, the common Greed)

- **Prefab** `Troll` (resources.assets pid 23798):
  - SpriteRenderer, material **`Pow-Diffuse-Outline`** (keywords `GREEDFACE_ON`, `OUTLINE_ON`). Animator with controller `troll` (sharedassets0 pid 649).
  - Children:
    - `Head`, with `PartyHat` (event sprite);
    - `Goo Spawner`;
    - `Pseudo Target`;
    - `PuzzleLoot` (sprite slot for carried puzzle items).
  - Scripts: `Troll`, `SpriteRendererFX`, `FixedTransform`, `Damageable`, `Mover`, `Persistent`, `PositionSync`, `AnimationSync`, `Ignitable`, `Petrifiable`, `Webbable`, `CRPCRouter`.
- **Controller `troll`:**
  - Parameters: `Speed` (Float), `Holding` (Bool), and the Triggers `Die`, `Charge`, `Recover`, `OnPush`.
  - States: Stand, Walk, Holding Walk (carrying a coin or crown), Charge, Recover, Die.
  - Any State goes to Die, Charge and Recover (Recover on OnPush).
- **Clips:**

  | Clip | Rate | Frames | Length | Loops | Events |
  |---|---:|---:|---:|---|---|
  | `troll_stand` | 4 | 4 | 1.0 s | yes | |
  | `troll_walk` | 9 | 6 | 0.667 s | yes | `TrollFootstep` at 0 and 0.333 s |
  | `troll_walk_hold` | 12 | 6 | 0.5 s | yes | |
  | `troll_charge` | 10 | 4 | 0.4 s | no | |
  | `troll_recover` | 10 | 5 keys, 4 unique | 1.3 s | no | first frame held 0.6 s |
  | `troll_die` | 9 | 9 | 1.0 s | no | |

  - Every troll clip also moves the `Head` child (localPosition curve, path CRC 130111906), so hats follow the bob.
  - Frames are 32×32, pivot (0.5, 0), atlas `greed` (sharedassets0, pages 2048² and 1024²). The last death frame trims to 32×5.
- **Variants:** override controllers `troll_ignited`; `troll_peasant` has its own controller with 5 overrides.
- **Other Greed kinds** with their own controllers or overrides:
  - `boss` (breeder; 9 overrides incl. ignited and party);
  - `greed_archer` (loose 96×64 sheets, not atlased);
  - `greed_knight`, `greed_golem`, `greed_crusher_norselands`, `troll_Lurker`;
  - `CrownStealer`, `squid`, `GreedQueen`, `Greed Ruler`.

### Warhorse (steed)

- **Prefab** `Warhorse P1` (pid 26493; `Warhorse P2` and `Warhorse Plague P1/P2` also exist):
  - SpriteRenderer `Pow-Recolor` and Animator with controller **`player_warhorse`**, an override of **`player_king`**.
  - Scripts: `Steed`, `BiomeSpriteSwapper`, `BiomeAnimationSwapper`, `BuffUnitsSteedAbility` and others.
  - Children:
    - `Rider Offset Anchor`;
    - `Passenger`, with `Placeholder` and `BannerHolder`;
    - `Foot Front` and `Foot Back`;
    - `Puff`, which has its own Animator `horse_puff`;
    - `[VFX] ActivateBuff`, an Animator with sprites `inspire_effect_*`;
    - particle systems `Well Fed Sparkles` and `Brake Dust`.
- **Base controller `player_king`:**
  - Parameters: `Speed` (Float), and the Triggers `Eat`, `Rear`, `Spit`, `ManualAttack`, `Special`.
  - States and transitions:

    | State | Goes to |
    |---|---|
    | Stand | Walk if Speed > 0.01; Eat; Rear |
    | Walk | Stand if Speed < 0.01; Run if Speed > 2.5; Rear |
    | Eat | Stand at exit; Walk; spit state on ManualAttack |
    | Run | Walk if Speed < 2.5; Rear |
    | Rearing | |
    | `player_king_spit` | From Any State on Spit or ManualAttack |
    | Special | From Any State on Special |

  - These seven states are the **steed behaviour set shared by all 89 steed and monarch overrides**. A new steed (chain gun, artillery, missiles) fills these same slots.
- **Clips** (`player_warhorse`, oak&birch):

  | Clip | Rate | Unique frames | Keys | Length | Loops | Timing | Transform curves | Events |
  |---|---:|---:|---:|---:|---|---|---|---|
  | idle | 12 | 15 | 31 | 6.5 s | yes | long holds | | |
  | walk | 10 | 8 | 16 | 1.6 s | yes | | 2 | |
  | eat | 12 | 14 | 38 | 3.75 s | yes | | 1 | |
  | gallop | 30 | 12 | 12 | 0.767 s | yes | keys every 1/15 s | 4: Foot Back, Foot Front, Passenger, Rider Offset Anchor (12 float curves) | `OnAnimGallopStart`, `OnAnimBackFootImpact` 0.033 s, `OnAnimFrontFootImpact` 0.333 s |
  | rearing | 30 | 13 | 13 | 0.8 s | yes | | 2 | |

  - The Transform curves move the anchors where the rider and passenger sit, frame by frame.
  - Frames are 64×64, pivot (0.5, 0), PPU 32.
- **Biome sets:** each biome has a full set of frames under the same names in its own atlas (e.g. `steeds-oak&birch` in sharedassets0, `steeds-bamboo` in resources.assets). They are reached through biome overrides (`player_warhorse_bamboo` / `_deadlands` / `_egypt`), so the frames differ per biome.
- **The monarch is a separate layer.** The `Player` prefab (pid 23910) has:
  - its own root SpriteRenderer (`player_king_idle_0`, `Pow-Recolor`);
  - children `Steed Placeholder` (an Animator whose controller is set at runtime) and `Rider Placeholder`.

  Monarch frames live in the `rulers` atlas: 16,339 sprites in 1,178 name groups. They split by body (`dark_queen`, `birdman_king`, `Dandy_king`, `celestial_queen`, ...) × item (staff, flail, book, sceptre, shield) × **front/back layer** × steed action (`_eat`, `_gallop`, `_rear`, `_walk`, `_idle`, `_ability`).
  - So a mounted monarch is several sprites drawn together: steed, rider body, item back, item front.
  - Each layer is animated with the `player_king` state set and placed by the steed's `Rider Offset Anchor` curve.
  - The exact runtime wiring (which component assigns rider controllers per steed) is not mapped yet.

## 5. Materials (what the shader does to sprites)

- All gameplay sprites use **`Custom/PowerSprite2`** material variants:
  - `Pow-Diffuse`;
  - `Pow-Recolor` (`RECOLOR_ON`, `PixelSnap = 1`, `_RecolorA/B/C` colours);
  - `Pow-Diffuse-Outline` (`OUTLINE_ON`, `GREEDFACE_ON`);
  - `Pow-Diffuse-Snow`, `Pow-Emissive*`, `Pow-Diffuse-Castle`.
- The shader also has Flash, Overlay, Petrify, Sparkle, Wind, Waves and LeafRustle switches, and ambient (biome light) response.
- A sprite viewer that shows raw atlas pixels will **not** match the in-game look for recolored units (archers, steeds, monarchs) or outlined Greed.
  - The workbench should at least show which material and keyword each renderer uses.
  - Matching the recolour exactly needs the shader logic, which is not decoded here.

## 6. How hard is it to parse ourselves

The shipped tool must use our own code. Typetrees are stripped, so every class layout must be built in for 6000.3.8f1 (Rust structs, or Rust readers driven by a typetree we take once from Unity's public type database). UnityPy's templates are the reference for the field order.

| Format | Difficulty | Notes |
|---|---|---|
| SerializedFile v22 header, object table, externals | Low | Big-endian header, then a little-endian metadata and object table. Values are already 64-bit in v22. Cross-file PPtr = (fileID index into externals, pathID). |
| `.resS` streamed pixel data | Low | `m_StreamData` (path, offset, size), raw bytes |
| Texture2D | Low | Layout plus RGBA32 copy. Sprites never need DXT or BC7. A DXT5 decoder is only needed for the UI glyph sheets. |
| Sprite | Medium | Big struct (`m_RD` holds a mesh: SubMesh, VertexData channels, index buffer). We only need rect, offset, pivot, PPU, atlas PPtr and render-data key, but the reader must still skip the mesh correctly. |
| SpriteAtlas | Medium | `m_PackedSprites`, then `m_RenderDataMap` (key = GUID + int64). Same render-data struct as the Sprite. Flips must be undone (3 rotation codes used). |
| AnimationClip | Medium-high | Big struct (muscle-clip constant, value arrays, binding constant). Sprite keys need the streamed-clip decoder (verified) and constant-clip reading. Paths are CRC32 hashes, resolved against the prefab tree. |
| AnimatorController / Override | Medium-high | Nested `OffsetPtr` blobs (state machine, states, transitions, conditions, blend trees, value constant). Names come from `m_TOS`. |
| GameObject, Transform, SpriteRenderer, Animator | Low-medium | Needed to walk prefabs and hash paths |
| **MonoBehaviour** fields (`BiomeSwapData`, `GenderAnimatorSelector`, `Steed`, `Arrow`, ...) | **High / open** | No typetree. Two routes: (a) lay the fields out by hand from the dump's field order (`dump/ilspy-cs`, Unity serialization rules); (b) generate typetrees from the stub assemblies in `dump/cpp2il-dll-il-recovery`. Route (b) is untested. This is what links entities to their biome and gender variants. |

Runtime extraction (inside the game, through our own il2cpp bindings) is an alternative for the hard rows:
- `Sprite.rect`, `textureRect`, `texture` and pixel read-back;
- `RuntimeAnimatorController.animationClips`;
- `AnimatorOverrideController.GetOverrides`;
- the `BiomeSwapData` lists, read as live managed objects.

It needs the game running, which the offline route does not.

## 7. Open items

- Decode `BiomeSwapData` / `GenderAnimatorSelector` / `Steed` MonoBehaviour data (entity → override sets).
- Map how the monarch layers (body, item front, item back) get their controllers per steed.
- Confirm the constant-clip layout for sprite curves on a single-frame clip.
- Decode what `Pow-Recolor` does with `_RecolorA/B/C`, so the workbench preview matches the game.
- Record 32 PPU plus the camera zoom in `docs/design/ART.md` (not yet created).
