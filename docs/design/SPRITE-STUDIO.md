# Mint: AI-authored sprites, human-validated, for Kingdom mods

Status: design, 2026-12-11 (rewritten after Stephen's decisions, which are kept verbatim at the end). Nothing here is built. Built on `research/MINT-AI-AUTHORING.md` (how the AI authors), `research/SPRITES.md` (the merged map), `research/SPRITES-CODE.md`, `research/SPRITES-ASSETS.md`, `research/ECO-CONTENT.md`, `docs/design/ECOSYSTEM.md` and `docs/design/ideas/STEEDS.md`. Step ids such as **1b**, **3a**, **3b**, **3c**, **R3/R4** and the gates **now / after RC / M7** are ECOSYSTEM.md's. Feature ids **S1-S13** keep the meaning they had in the first version of this doc (the research doc cites them); new work is **S14** and up. A map from old section numbers to new ones is in §11.

**Name.** **Mint** (`kmp-mint`), decided. A kingdom strikes its coins in a mint; here the AI strikes sprites and Stephen checks the coin.

---

## Plain English (for Stephen)

- **Claude draws, you judge.** Nobody draws pixels by hand in Mint. Claude writes each sprite as a short text description (parts, shapes, colours from a locked list, where each part sits in each frame), and Mint's renderer turns it into exact pixels. Claude fixes small things with pixel tools that save back into the description.
- **Claude checks itself first.** Before you see anything, checkers measure every frame against the game's rules and against the game's own sprite (size, feet line, colours, stray pixels, wasted frames, how much a part moves). Claude also looks at the frames and, later, at the running game.
- **Then it lands in your queue.** Mint shows each new thing as a board: every state animating at true size and at game zoom, at game timing, beside the vanilla sprite, and later in each biome's light and in the running game. You approve a state, or click on a frame and write what is wrong. That note goes back to Claude as its next task.
- **Nothing is final until it looks right in the game.** An approval on the board means "looks right here". A second approval comes from the in-game view once the game can load our art.
- **First steeds keep the vanilla horse** (recommended, question 1): Claude draws only the chain gun, cannon and missile rack, which ride on the horse in every state.
- **The gun has no game sprite to copy, so it borrows measurements.** Its size comes from the rider's own weapons (hammer, bow, shield), its colours from the game's catapult, bomb and barrels, its motion from the ballista and the bomb's flicker. Barrels are at least 2 px thick so they read at true size.
- **The gun and the horse animate separately.** The board shows each gun action on a standing and on a running horse, plus one row per horse action with the gun just riding along. Bullets, shells and missiles leave from named points on the drawing, and the gun uses the horse's own material so it takes the same light.

---

## 1. Purpose: the AI authors, humans validate

Mint has two sides that share one store.

| | Authoring side | Validation side |
|---|---|---|
| Who | Claude (any agent with the `mint` MCP server) | Stephen (and anyone he trusts to judge art) |
| What | Writes the sprite spec, renders it, runs the critics, looks at previews and in-game shots, iterates, submits states for review | Watches every state at true scale and game timing beside the game's own sprite, in biome light and in game; approves or requests changes per state or per frame |
| Through | `mint` MCP tools (§2), backed by `kmp-mint` (Rust) | The Mint app (Tauri + React + Astryx, §3) |
| Never | Copies or traces game pixels; sends game art to an image generator; calls a state done because the critics pass | Draws pixels |

Rules this rests on:
- **Our pixels only.** Game sprites are a source of measurements (canvas, pivot, feet row, anchors, outline, colour sets, motion) and of comparison views, never of pixels. The near-copy hash check (§9) is the hard stop. "Recolour the game's own sprite" stays a runtime operation (`reuse = <sprite>` plus a recolour in the pack).
- **Critics passing is not done.** The trial in the research doc proves it: a barrel spin passed every check and was unreadable at 1x. Done means Stephen approved the state offline **and** in game (§3.4), and a `kmp-rig shot` 1:1 check exists, as CLAUDE.md requires.
- **What Mint shows is what the game plays.** The renderer that makes previews also makes the pack, and the runtime weapon layer (S12) plays the same sequence file.
- **The weapon layer is decided** (decision 1): extra steed states (spin-up, reload, overheat, rack raise) are our own child renderer whose frames our code sets, not new clips.
- **Mint's own UI is not pixel art** (decision 3). Only what goes into the game follows the art rule; the app shows game content with integer zoom and nearest sampling only.

---

## 2. Authoring side: Claude's tools

### 2.1 The stack (from the research, decided here)
- **`mint-spec`**: one TOML document per asset (a steed's weapon layer, a projectile, an impact, a body). It holds `palette` (named colours, each tagged with its source colour set), `parts` (whole-pixel primitives plus literal pixel runs, outline ink, mirror flag, variants), `rig` (parent anchor or part, draw order, pivot), `sequences` (per state: key times from the donor clip or our own, variant and whole-pixel offset per part per key), `targets` (measured from the donor, or from `references` when there is no donor) and `patches` (grid edits). It also carries `review` (the Hearth card ref and the approved frame hashes per state, §3.5). A weapon layer adds three blocks: `references` (required when the asset has no donor, §2.4), `body_map` (the per-body-sprite offset and variant map, §2.5) and `emit` (named muzzle and emit points, §2.6). The runtime look (material, recolour, sorting) is in `runtime` (§8.1).
- **`mint-render`** (Rust, in `kmp-mint`): spec to frame PNGs at 1x with integer maths only, no anti-aliasing, no resampling. Same spec, same pixels, every time. The same code renders previews, critic input and packs.
- **The `mint` MCP server**: exposed by the `kmp-mint` backend (stdio for agents, and the same state the app reads). This doc is the authority for its tool list; it extends and renames the names in `research/MINT-AI-AUTHORING.md` §4.
- **No hand editor, no Aseprite.** The human pixel editor and the Aseprite round trip of the first version are dropped. Third-party Aseprite or PixelLab MCP servers are not used: nothing shipped depends on them, and game art is never sent to a cloud generator.
- **Rotation is drawn, never resampled.** A rack raising 30 degrees is 3-4 drawn variants. Projectiles are the one exception, because the game rotates arrows and bolts smoothly.

### 2.2 Tool set

Conventions: MCP tool names use underscores. The dotted names (`mint.wiring`, `content.reload`) are the in-game debug-server commands those tools call. `entity` is a catalog ref `(file, pathID)` or a unique name; `asset` is a spec id; `target` is `{part, variant}` or `{state, key}`; colours are names from the locked palette, never raw RGBA. Every tool that writes returns the new spec hash. "Avail." is when the tool can work: **now** needs only the game files on disk; other gates are ECOSYSTEM's.

**Reference: read the game (local, numbers by default)**

| Tool | Params | Returns | Avail. |
|---|---|---|---|
| `catalog_status` | none | game buildid, cache path, census counts, stale or fresh | S1, now |
| `entity_find` | `query: string`, `family?: steed\|monarch\|villager\|greed\|critter\|effect\|projectile` | `[{entity, name, controller, canvas}]` | S1+S2, now |
| `entity_get` | `entity` | prefab tree: renderers (body, rider, item back/front, crown, puff, VFX) with sort order, Animator controller or override, variants (biome, gender, skin, steed) | S2, now |
| `state_list` | `entity`, `variant?` | controller params, states, transitions (Any State included) | S2, now |
| `state_get` | `entity`, `state`, `variant?` | clip ref, sample rate, length, loop, keys `[{t, sprite, hold}]`, distinct sprite count, events `[{t, name}]`, Transform curves per anchor in whole game px, canvas, pivot | S1, now |
| `donor` | `entity`, `state`, `variant?` | measured targets: per-key opaque box, feet row, outline ink and edge conventions (is the bottom row outlined?), ramps, colour set id, alpha profile, motion energy per region | S1+S6, now |
| `palette_list` | `entity?` | colour set ids (per atlas, per entity, per biome) | S1, now |
| `palette_get` | `set` | named, ordered colours (ramps) | S1, now |
| `frames_get` | `entity`, `state`, `variant?`, `scale: int = 1`, `images: bool = false` | per-key sprite numbers; with `images = true`, local PNG paths of the game's frames in the cache (question 5) | S1, now |

**Author: the spec**

| Tool | Params | Returns | Avail. |
|---|---|---|---|
| `asset_new` | `asset`, `kind: body\|weapon_layer\|projectile\|effect\|ui`, `donor?: {entity, states[]}`, `references?: {scale[], colour[], motion[]}`, `mount?: {entity, anchor: rider_offset_anchor\|passenger}`, `card?: ref` | spec skeleton (S5): one sequence per state with the donor's key times, canvas, pivot, anchor curves and targets. With no donor, `references` is required and the targets come from it (§2.4); a weapon layer also gets an empty `body_map` row per body sprite of the mount (§2.5) | S5 |
| `references_measure` | `asset` | re-measures the `references` block into `targets`: scale box, ramps, outline ink, minimum feature width, motion-energy band (§2.4); numbers only | S5 (needs S1) |
| `body_map_set` | `asset`, `rows: [{body_sprite, dx, dy, variant?: {part: variant}, hide?: [part]}]` | the map with every body sprite of the mount listed, unmapped rows flagged | S7 (needs S1) |
| `emit_set` | `asset`, `name`, `part`, `variant? \| {state, key}`, `at: [x, y]`, `dir: [dx, dy]`, `role: muzzle\|exhaust\|shell\|vent\|flash` | the point, resolved per key in layer px (§2.6) | S7 |
| `spec_get` | `asset`, `path?` | spec subtree | S7 |
| `spec_patch` | `asset`, `ops: [{op: add\|replace\|remove, path, value}]` | new hash, which states and keys changed | S7 |
| `palette_lock` | `asset`, `sets: [string]`, `extra?: [{name, rgba, reason}]` | locked palette; later writes with an unknown colour are refused | S7 |
| `part_add` | `asset`, `part`, `parent: {anchor: name} \| {part: name}`, `layer: behind_rider\|front_rider`, `pivot: [x, y]`, `offset: [dx, dy]`, `must_read?: bool`, `twin?: part` | part; `must_read` and `twin` feed the 1x size budget (§2.4) | S7 |
| `variant_add` | `asset`, `part`, `variant`, `draw: [{shape: rect\|line\|poly\|ellipse\|run, ..., colour}]`, `outline?: {ink, skip_edges?: [bottom\|top\|left\|right]}`, `mirror?: x` | variant, its 1x size | S7 |
| `sequence_set` | `asset`, `state`, `timing: donor \| {keys: [t]}`, `loop: bool`, `keys: [{t, emit?: name, parts: {part: {variant, dx, dy, visible}}}]` | resolved sequence | S7 |
| `rig_get` | `asset`, `state`, `body?: {state, key}` | per key, each part's final position (anchor + `body_map` row + weapon-key offset, §2.5) in whole px, and each emit point's position and direction; parts that leave the canvas are flagged | S7 |
| `inbetween` | `asset`, `state`, `part`, `from_key`, `to_key` | proposed whole-pixel offsets and variant picks, never interpolated pixels; the agent accepts with `spec_patch` | S7 |

**Grid finish: pixel ops that write into the spec** (each one is a named patch on a part variant or a frame, so it survives a re-render and is diffable)

| Tool | Params | Avail. |
|---|---|---|
| `px_set` | `asset`, `target`, `pixels: [[x, y, colour]]` | S7 |
| `px_rect` | `asset`, `target`, `x, y, w, h`, `colour`, `fill: bool` | S7 |
| `px_line` | `asset`, `target`, `x0, y0, x1, y1`, `colour` | S7 |
| `px_fill` | `asset`, `target`, `x, y`, `colour` | S7 |
| `px_mirror` | `asset`, `target`, `axis: x\|y`, `about?` | S7 |
| `px_outline` | `asset`, `target`, `ink`, `mode: outside\|inside`, `skip_edges?` | S7 |
| `px_shift` | `asset`, `target`, `dx, dy` | S7 |
| `px_swap` | `asset`, `target`, `from`, `to` | S7 |
| `frame_copy` | `asset`, `state`, `from_key`, `to_key` | S7 |
| `patch_list` / `patch_drop` | `asset`, `patch_id?` | S7 |

**See: renders and previews**

| Tool | Params | Returns | Avail. |
|---|---|---|---|
| `render` | `asset`, `state`, `scale: int = 1` | per-key PNG paths and frame hashes | S7 |
| `contact_sheet` | `asset`, `state`, `scale: int = 5`, `onion: bool`, `donor: bool`, `labels: bool` | one PNG: every key, integer upscale (5x is about game zoom at 1920x1080), key times printed, the donor row beside it (with `donor = true` it holds game pixels: local only, question 5) | S3/S4 |
| `anim` | `asset`, `state`, `scale: int`, `format: apng\|gif`, `body?: {entity, state, variant?} \| own`, `emit: bool = false` | animated file at true key times. **APNG is exact** (per-frame fraction delays); GIF stores 1/100 s, so a 1/15 s key becomes 0.07 s, and GIF is for quick looks only. `body` composes our layer on the vanilla body: the body plays its own clip, the weapon plays its own timeline, and each frame uses the `body_map` row of the body sprite showing (§2.5; holds game pixels: local only, question 5). `emit = true` marks emit points | S3 |
| `onion` | `asset`, `state`, `key` | previous and next keys tinted, 1x and upscaled | S4 |
| `compare` | `asset`, `state`, `mode: side\|ghost\|diff`, `donor?` | ours beside, over or differenced with the donor, same feet line and canvas (holds game pixels: local cache only, question 5) | S4 |
| `light` | `asset`, `state`, `biome`, `time` (the names `mint.ambient` exports) | our frames multiplied by the exported ambient, labelled **approximate** | S9 |

**Check: critics**

| Tool | Params | Returns | Avail. |
|---|---|---|---|
| `critique` | `asset`, `state?`, `scope: state\|asset\|pack` | JSON `[{critic, severity: hard\|warn\|info\|blocked, state, key, part, x, y, w, h, value, target, message}]`; the list of critics is §9 | S6 |
| `motion_energy` | `asset`, `state` | changed pixels per key per part, as a count and as a share of the part's opaque pixels, beside the target band from `references.motion` (§2.4; a "too subtle" spin shows here) | S6 |

**Ship and game**

| Tool | Params | Returns | Avail. |
|---|---|---|---|
| `pack_export` | `pack`, `assets?` | runs every hard critic and the near-copy hash, writes `mods/<id>/` in the 3b schema: variant PNGs, sequence tables, the `body_map` (rows under the §7 live sprite key plus the state-and-key fallback, §2.5), the `emit` table per state and key (§2.6) and the `runtime` block (§8.1) | S8 |
| `pack_validate` | `path` | the same checks on an existing pack | S8 |
| `game_shot` | `instance`, `crop?: {entity} \| {x, y, w, h}` | `kmp-rig shot` (PrintWindow, no focus change); shows game art (question 5). Works **now**, but shows our art only once 3c can load a pack | now (rig); our art after 3c |
| `game_wiring` / `game_ambient` | `instance` | calls `mint.wiring` / `mint.ambient`: biome, gender, rider and override wiring, recolour fields, Blender ambient per biome and time, into the cache | S9, needs 1b |
| `game_follow` | `instance`, `entity` | calls `mint.follow`: current state hash, normalizedTime, current sprite | S9, needs 1b |
| `game_stage` | `instance`, `pack \| entity`, `state`, `biome`, `time`, `weather?` | calls the sandbox stage (S10) on a test profile | S10, after RC |
| `game_reload` | `instance`, `pack` | calls `content.reload <pack>` | S11, after 3c |
| `game_clip` | `instance`, `entity`, `state` | in-game frames of a state: `Animator.speed = 0`, step each key, `shot` each (built on the proven shot). The `ReadPixels` route is **untested** (SPRITES §8) and only an option | S16, after S10 |

**Hand to Stephen: review**

| Tool | Params | Returns | Avail. |
|---|---|---|---|
| `submit` | `asset`, `states: [string]`, `note` | a new iteration in the review store (§3.5): rendered frames, frame hashes, spec hash, git commit, critic summary; posts to the asset's Hearth card | S14 |
| `review_get` | `asset`, `open_only: bool = true` | verdicts and comments, each anchored to state, key and optional pixel rect, with the rect resolved to part names | S14 |
| `review_reply` | `asset`, `comment_id`, `text`, `iteration?` | the agent's answer ("changed in iteration 4"), shown on the board | S14 |

### 2.3 The agent's loop (per state)

Two exits, in order. Never batch a whole steed before the first state is approved.

1. **Context.** `donor` and `state_get` for targets, key times and anchor curves. With no donor (a weapon layer), `asset_new` takes the `references` block (it refuses a donorless asset without one) and then `references_measure` turns it into targets (§2.4). `asset_new` writes the skeleton, `palette_lock` locks the colours (from the colour references for a weapon layer).
2. **Draw.** `part_add`, `variant_add`, `sequence_set`, at the target size.
3. **Numbers.** `render` + `critique`. Fix with `spec_patch` or `px_*` until no `hard` findings remain and every `warn` is fixed or explained in the submit note.
4. **Pictures.** Look once at `contact_sheet` (5x, donor row on) and `anim` (APNG, on the vanilla body for a weapon layer). Check `motion_energy` against the vanilla loops: a part that moves far less than its vanilla peers is redrawn before anyone sees it.
5. **Exit 1: offline review.** `submit` the state. Stop work on that state. Read verdicts with `review_get`; each change request is the next task, back to step 2. Approval here is "looks right offline".
6. **In game** (once 3c and S11 exist): `pack_export`, `game_reload`, `game_stage` per biome and time, `game_shot` / `game_clip`. Re-run `critique` if anything changed.
7. **Exit 2: in-game review.** `submit` again with the captures; Stephen's in-game approval is the final one. Before S10/S11 exist, states stop at exit 1 and the board shows "in game: pending".

### 2.4 Donorless assets: the `references` block and the 1x size budget

A weapon layer has no vanilla sprite to measure, so nothing would set its size, colours or motion. The `references` block replaces the donor. It is **required** for every asset without a donor (`weapon_layer`, and any projectile or effect not cloned from a vanilla prefab), and `asset_new`, `critique` and `pack_export` refuse such an asset without it. Each reference is a catalog ref, measured into `targets` by `references_measure` (numbers only; viewing the frames is question 5).

```toml
[references]
# scale: the rider's own item sprites on the same steed action (rulers atlas, item back/front x action)
scale  = ["rulers:player_armour_king_hammer_back_gallop_greece",
          "rulers:player_armour_king_bow_back_gallop_greece",
          "rulers:player_armour_king_shield_front_gallop_greece"]
# colour: ramps, outline ink and highlight side from the game's hard-surface objects
colour = ["objects:catapult_frame", "objects:catapult_arm_up", "objects:catapult_wheel",
          "objects:bomb_main", "objects:bomb_ready", "objects:oil_barrel_idle",
          "objects:oil_barrel_rolling", "buildings-oak&birch:tower_ballista_bolt",
          "buildings-bamboo:tower_ballista_draw"]
# motion: code-stepped mechanism frames and short hard-surface loops
motion = [{code = "Ballista.reloadFrames"},
          {clip = "bomb_ready", role = "loop"},
          {clip = "bomb_flickering_highlight", role = "flicker"},
          {clip = "coin_spin", role = "spin"},
          {clip = "fire_arrow", role = "exhaust"}]
# recoil has no vanilla loop of its own: its band is the `loop` role's until the S9
# read of Ballista.reloadFrames gives one (that entry then takes role = "recoil")
```

Where each reference comes from (clip names from the census; sprite names from a read-only sprite-name scan of the local install, which measured atlas and canvas rect for the **first sprite of each group only**; opaque boxes are measured by `references_measure`):

| Role | References | What is measured | Notes |
|---|---|---|---|
| **Scale** | The `rulers` atlas item layers for the steed action the weapon rides: for example `player_armour_king_hammer_back_gallop_greece` (12 sprites, 80x80 canvas), `player_armour_king_shield_front_gallop_greece` (24, 54x54), `minotaur_king_hephaestus_hammer_greece_gallop` (12, 64x64). 34 item x gallop groups exist (bow, hammer, shield). | the item's opaque box per key (longest and thickest extent), how far it sits from the `Rider Offset Anchor`, its outline width | Which ruler rides the warhorse by default is live wiring (S9); until then the agent picks one item group per action and names it. The gun's opaque box target is a band around the longest item: **our rule**, 1.0x to 1.5x the longest item's length, written in the spec as `scale.max_ratio` so Stephen can change it on the board |
| **Colour** | `objects` atlas: `catapult_frame`, `catapult_arm_up`, `catapult_wheel` (11x11), `bomb_main`, `bomb_ready`, `oil_barrel_idle` (15x16), `oil_barrel_rolling` (15x15); `buildings-*` atlases: `tower_ballista_bolt` (36x4), `tower_ballista_draw*` (the ballista mechanism, also a motion reference), `tower_ballista_mount` (greece only) | wood, iron and brass ramps (ordered dark to light), ramp depth, outline ink, the side highlights sit on (light direction), share of pixels per ramp step | Per-biome variants exist (`catapult_frame_bamboo`, `_deadlands`, `_egypt`, `_greece`; `oil_barrel_idle_egypt`; `tower_ballista_bolt_bamboo` and so on), so the colour set follows the board's biome selector. `palette_lock` takes its sets from here |
| **Motion** | `Ballista.reloadFrames` (a `Sprite[]` that `Ballista` steps by code: the game's own precedent for code-set mechanism frames, which is what our weapon layer is). Clip loops: `bomb_ready` (8 Hz, 9/9), `bomb_flickering_highlight` (30 Hz, 10/8 + 16/8), `coin_spin` (12 Hz, 9/8, L), `fire_arrow` (4/4, 0.25 s, L) | changed pixels per key, as a count and as a share of opaque pixels, per role | `reloadFrames` is MonoBehaviour data, so its count and step rate are not in the census; the `tower_ballista_draw*` sprite groups (24 sprites in the group whose first sprite is 21x21 in `buildings-bamboo`; groups of 12 whose first sprite is 40x40 in greece and deadlands) are INFERRED to be those frames. Count and timing come from the S9 live read; until then the clip loops set the band. `catapult_fire` is Transform-only (no sprite curve), so it is not a frame-motion reference |

**The 1x size budget** (all checked on the 1x render, never the 5x one):
- **Minimum feature width (our rule).** Every part tagged `must_read` (each barrel, each rack tube, the muzzle, the shell) is at least **2 px** across its narrow axis inside its outline, so it survives as a line of colour plus ink at 1x. Twin barrels keep at least **1 px** of a different ramp step or ink between them, or they merge into one bar. A 1 px feature is allowed only for detail that may vanish (a rivet, a glint) and must not carry motion. `references_measure` also records the thinnest feature in the scale and colour references (for example the bolt's opaque rows inside its 36x4 canvas); if the game draws thinner, the measured value replaces 2 and the spec says so.
- **Opaque box.** Inside the scale band above, and inside the mount's rider envelope so it does not cover the rider's face or crown in any `body_map` row (the critic checks every row, §9).
- **Motion-energy target.** Per part and per role (`spin`, `flicker`, `recoil`, `loop`, `exhaust`), the band is the lowest to highest changed-pixel share per key over the motion references of that role. Below the band flags "too subtle" (the trial's barrel spin, one highlight line moving, sits here); above it flags "noisy". Chosen this way because the game's own loops of that kind are what a player already reads at 1x. The band, its references and any override are written in `targets.motion` and shown on the board beside `motion_energy`.

### 2.5 Body state and weapon state are separate axes

The weapon layer plays on its own clock; the body plays the vanilla clip. Neither drives the other's frames.

- **Parent.** The layer's root is a child of the steed's **`Rider Offset Anchor`** (default, so the gun moves with the rider) or **`Passenger`** (a gun mounted behind the saddle), chosen per steed in `asset_new`'s `mount`. Both are Transform children the body clips move.
- **Which warhorse clips move them** (census, oak&birch unless named): idle **0** Transform bindings, walk **2**, eat **1** (egypt 1; bamboo and deadlands **0**), gallop **4** (Foot Back, Foot Front, Passenger, Rider Offset Anchor), rearing **2**. Only gallop's four paths are named in the research; the paths of the walk, eat and rearing bindings are **not decoded yet** (S1 reads them). So in idle, and in eat on two biomes, the anchor does not move at all while the body bobs or drops its head.
- **`body_map`.** One row per body sprite the mount can show, keyed in the spec by its catalog ref `(file, pathID)` and therefore per biome atlas variant (eat alone has 1 binding on oak&birch and 0 on bamboo; the census also reads the deadlands warhorse clips as 1 distinct sprite each, an unverified reading that may be an unresolved reference): a whole-pixel `dx, dy`, an optional forced variant per part (a tilted barrel while rearing, drawn not rotated) and optional hidden parts. Every row starts at `dx = dy = 0`: the layer is a child of the anchor, so the anchor curve already carries the clip's motion, exactly as it does for the rider's own layers (SPRITES §3, "Mounted monarch"), and copying the curve into the row would move the gun twice. A non-zero row is a correction the agent adds only where the gun must follow the drawn body rather than the anchor (a `Passenger` mount on a back that bobs in idle or drops in eat): its `dy` is the shift of the body sprite's top opaque row at the mount's x column against the clip's first sprite, a number from the cached frames, and `dx` stays 0 unless the same measurement on the back's edge says otherwise.
- **Coordinates.** Spec offsets and points (`dx, dy`, part `offset` and `pivot`, emit `at` and `dir`) are game px with **+x forward (the steed's facing in the unflipped sprite) and +y up**, the same axes as the Transform they become (1 px = 1/32 unit). Pixel-grid ops and drawing (`px_*`, `variant_add` shapes, comment rects) use the variant's own image grid, origin top-left, +y down; `rig_get` reports both. A weapon layer's canvas is the union of its parts' variant boxes at their offsets, per key; "inside the canvas" in the critics means inside that box.
- **Position per frame:** `anchor position (sampled from the body clip) + body_map[current body sprite] + weapon key offset`, all in whole game px, mirrored on X-flip. At runtime the current body sprite is read with `SpriteRenderer.get_sprite` in the same LateUpdate that sets our frame (S12). Live sprites have no pathID (§7), and pathIDs can change with a game build, so `pack_export` writes each row under the §7 live key (sprite name + `textureRect` + atlas page; **check on the first live run**). Fallback if that key is not unique: look rows up by the body's current state hash + key index, from `GetCurrentAnimatorStateInfo` (`shortNameHash`, `normalizedTime`) and the clip's key times in the pack.
- **Weapon sequences** have their own key times and loop flags, independent of the body clip. The sequence names are the `mounted_gun` state ids that ECOSYSTEM mod 4 syncs, one list for both:

  | Weapon | Sequences (loop L, one-shot 1) | Emit keys |
  |---|---|---|
  | chain gun | `rest` L, `spin_up` 1, `fire` L, `spin_down` 1, `overheat` L (holds until cooled, then `spin_down`) | `fire`: alternating `muzzle_l` / `muzzle_r` with a -1 px recoil on the same key; `overheat`: `vent` |
  | artillery | `rest` L, `brace` 1, `fire` 1 (recoil and barrel slide drawn in it), `reload` 1 | `fire`: `shell` |
  | missile rack | `rest` L, `rack_raise` 1, `launch` 1, `rack_lower` 1, `reload` 1 | `launch`: the current raise variant's `exhaust` |

  Recoil is a key offset inside `fire`, not its own sequence. The weapon state machine is driven by the `mounted_gun` ability, never by the body's `Speed`. A weapon state never waits for a body key. **Key timing:** our key intervals are whole multiples of the game's own frame times (1/30, 1/15, 1/12, 1/8 s, as the references use); `references_measure` records each motion reference's key interval beside its energy band, and the agent picks the interval of the reference of the same role.
- **Fire cadence.** Bullets spawn on the `fire` sequence's emit keys, on the host, so flash and bullet come from one clock; the pack's fire rate is therefore the emit keys per second of `fire`, and `pack_export` refuses a pack whose stated `fire_rate` differs. (A design choice made here; say if the rate should instead drive the sequence.)
- **Rides along.** In a body state with no weapon action, the weapon shows its `rest` sequence and follows the body through `body_map` alone. That is a row on the board, not a sequence to draw.

### 2.6 Named emit points

Every point where something leaves the weapon is a named point in the spec, so the runtime, the effects and the board use the same pixel.

```toml
[[emit]]
name = "muzzle_l"   # chain gun, left barrel tip
role = "muzzle"
part = "barrel_l"
at   = [19, 3]      # layer px, relative to the part's pivot
dir  = [1, 0]       # whole-number direction, mirrored on X-flip
[[emit.variant]]    # optional per-variant override: a drawn variant with a shorter tip
variant = "barrel_l_hot"
at      = [17, 3]
```

- **Per key.** A point is attached to a part, so it follows that part's offset per key (recoil moves it with the barrel) and may be overridden per drawn variant (the artillery barrel slides back 3 px, the shell point slides with it; each rack raise variant has its own launch point and drawn direction).
- **Fire keys.** A sequence key may carry `emit = "muzzle_l"` (the `emit` field of a `sequence_set` key). The chain gun's `fire` loop alternates `muzzle_l` and `muzzle_r` on its flash keys, with a -1 px recoil on the same key (§2.5 table).
- **Roles.** `muzzle` (bullet spawn and muzzle flash), `shell` (artillery shell spawn at the barrel tip), `exhaust` (missile launch point on the rack, and the exhaust point on the in-flight missile sprite where `horse_puff`-style puffs spawn), `vent` (overheat puffs), `flash` (a flash sprite's anchor).
- **Exported in the pack** (`emit` table: state, key, name, role, layer px, direction). The runtime turns a point into a world position as layer world position + point / 32 units, snapped to 1/32, mirrored on X-flip (whether the steed flips by parent scale, which mirrors a child layer for free, or by `SpriteRenderer.flipX`, which does not, is **unverified**: an S12 live probe decides whether our code mirrors), and spawns the projectile, flash or puff there (S12, mod 4). How `ArrowAttack.FireArrow` takes its spawn origin is **unverified**: a live probe in mod 4. Fallback: move the ability's own fire-origin Transform to the emit point before each shot.
- **Checked:** every point lies inside the canvas and on or one pixel beyond its part's opaque edge, and a `muzzle` direction points out of the barrel (critic, §9). The board can overlay the points on every cell.

---

## 3. Validation side: the Mint app

### 3.1 Review queue (the home screen)
- One row per submitted iteration not yet judged, newest first: asset, states submitted, agent note, critic summary (hard 0 / warn n / blocked n), which iteration it is, and the Hearth card.
- Filters: waiting for me, changes requested (waiting on Claude), approved offline but not in game, stale approvals.
- Opening a row opens the asset's state board at that iteration.
- No explainer or tutorial text anywhere in the app: labels, values and status only.

### 3.2 State board (per entity or asset)
- **One row per state**, every cell animating at the true key times (holds included, loop or one-shot, X-flip toggle).
- **Columns:** ours at 1x; ours at game zoom (5x); the vanilla sprite of the same state at the same two scales; ours composed on the body it rides (for a weapon layer, the vanilla warhorse with the rider layers); the critic summary.
- **Weapon layers get two kinds of row** (the two axes of §2.5):
  - **Weapon-state rows** (rest, spin-up, fire, spin-down, overheat, reload, rack raise, launch, rack lower): each shows the weapon state on its own, then **over vanilla idle and over vanilla gallop**, both clocks running independently, so a spin-up is judged on a still horse and on a running one.
  - **Rides-along rows**, one per body state (idle, walk, gallop, eat, rear, and the fire slot's donor): the body clip with the weapon in `rest`, placed by `body_map`, so a gun that floats while the head drops in eat shows here.
  - An emit-point toggle overlays §2.6's points on every cell.
- **Lighting:** a biome x time selector (biomes from SPRITES §6: OakAndBirch, Shogun, Deadlands, Norselands, K80sOakAndBirch, Greece, Egypt; times and the red moon as `mint.ambient` exports them) that changes every cell. The vanilla body switches to that biome's atlas variant (`steeds-bamboo` for Shogun, and so on).
- **In game:** a column with the latest `game_shot` / `game_clip` capture per biome and time, cropped 1:1 at game zoom beside our offline render.
- **Scrubber:** pause, step key by key, show the key index and time; click a frame to anchor a comment on it.
- **Fidelity label on every cell:**
  - **raw**: pixels from disk or from our render, no recolour, no light. Raw atlas pixels do not match the in-game look of steeds and monarchs while the recolour key rule is undecoded (SPRITES §7).
  - **approx**: multiplied by the exported ambient (after S9). Particles and trails are never shown in approx.
  - **game**: captured from the running game (after 3c, S10, S11).

### 3.3 Missing-states checklist (per entity)
Generated, not typed: rows come from (a) the donor controller's states for body slots (S1), (b) the required states of the pack's ability kind for the weapon layer, (c) the projectiles and effects the ability spawns. Each row shows its source (reuse vanilla, AI-drawn, folded into another slot) and its status: **missing, draft, critics fail, submitted, changes requested, approved offline, approved in game, stale**.

For a weapon steed on the vanilla warhorse body, the weapon layer must sit right in **every** body state, because the gun rides along. Body states are rides-along rows (the `rest` sequence plus `body_map`, §2.5); weapon states are their own sequences, shown over idle and gallop:

| State | Body | Weapon layer | Notes |
|---|---|---|---|
| idle, walk, gallop, eat, rear (rides along) | vanilla warhorse, recoloured at runtime | `rest` placed by the anchor plus a `body_map` row per body sprite; no extra drawing unless a row forces a variant | idle has no Transform bindings and eat has 0-1 by biome, so those rows are filled by the agent, not the curves |
| brace (artillery) | warhorse idle or rear frames mapped into the slot | AI-drawn | slot choice in 3a |
| fire | Spit / ManualAttack slot, donor chosen by frame budget (§8) | AI-drawn | the warhorse's own spit may have no frames |
| spin-up, spin-down (chain gun) | as idle or gallop | AI-drawn sequence | weapon layer only (decision 1) |
| overheat, reload | as idle | AI-drawn sequence | names and loop flags per weapon in §2.5 |
| rack raise, launch, rack lower (missile) | as idle or brace | AI-drawn, rotation as drawn variants | |
| muzzle flash, vent puff | none | AI-drawn effect | |
| projectile (bullet, shell, missile) | none | AI-drawn; may rotate (game rule) | missile in-flight loop |
| impact, smoke trail | none | AI-drawn effect | puffs, not a smooth trail |

### 3.4 Approve or request changes
- **Per state or per frame.** "Approve state", or "Request changes" with a comment anchored to `{state, key or key range, optional pixel rect}`. Mint resolves the rect to part names, the same way critic findings are resolved, so "the left barrel is mush here" reaches Claude as `part = barrel_l, key 3, rect (41,22,4,3)`.
- **Two approval levels per state:** **offline** (the board) and **in game** (the in-game column). Only "in game" makes a state done. An offline approval never counts as final.
- **Approvals bind to frame hashes.** An approval records the hash of every rendered frame of that state. A later render that changes any of them turns it **stale**, and the state goes back to the queue. For a weapon layer the hashes are of our own layer only: a weapon-state row binds the frames of its sequence plus the `body_map` rows of idle and gallop it was shown over; a rides-along row binds the `rest` frames plus that body state's `body_map` rows. A `body_map` edit therefore stales only the rows that use it, and a new vanilla body (a Steam update) shows as a changed catalog buildid, not as our frames changing.
- Comments can be general (on the asset) or answered by Claude (`review_reply`) inline.

### 3.5 Where review records live and how a note wakes Claude
- **Store.** Agents work in `.claude/worktrees/*`, so a file Mint wrote into the main checkout is invisible to them. The review store is therefore **outside the repo, on the PC**: `%LOCALAPPDATA%/kingdom-multiplayer/mint/review/<asset>/`, next to the catalog cache. Each iteration is a folder `<n>/` with the rendered frames, their hashes, the spec hash, the git commit and branch, the critic summary and the agent's note. Verdicts and comments are appended to `verdicts.jsonl` (one JSON record each: iteration, state, key, rect, part, level, verdict, text, author, time). `review_get` reads it from any worktree.
- **Git keeps the outcome.** When a state is approved, the agent writes the approval (level and frame hashes) into the spec's `review` block and commits it, so approvals travel with the art. The store holds the conversation; rendered frames in the store are our art only.
- **What goes to Hearth.** Hearth is hosted, so a card post carries text and our own renders only: the note, critic summary, state names, comment text and anchors, never the vanilla column, an on-body preview or an in-game capture (§10).
- **Wake path.** A file wakes nobody. Each asset links to a **Hearth card**; `submit` posts on it, and every "Request changes" in Mint also posts the comment on that card, which wakes the card's agent. **Unverified interface:** how a desktop app posts a Hearth card comment (the `hearth` CLI or an API) is not checked yet; S15 checks it. Fallback: the agent reads `review_get` whenever it starts on the card.

### 3.6 Version history and diff
- Every iteration stays in the store, and any one can be re-rendered from its git commit, because the renderer is deterministic.
- **Diff view** between any two iterations: per frame, changed pixels highlighted at game zoom; flip and onion between them; the spec diff (text); the critic delta (fixed, new, unchanged); motion energy before and after.
- The board shows which comments an iteration answered.

---

## 4. Build order

Ids S1-S13 keep their first-version meaning (retitled where the direction changed); S14 and up are new. **Dropped:** the human pixel editor and the Aseprite round trip (old S7's composer). No `.aseprite` reader or writer is built.

| # | Gate | Work | Needs |
|---|---|---|---|
| S1 | now | **`kmp-assets` reader.** Our own Rust decoder (§7 formats), unit tests on synthetic byte fixtures, oracle test against the UnityPy census on the local install. CLI `kmp-mint catalog <Data dir>` writes the cache. **Thin first cut:** only what the warhorse needs (its controller, override, clips with sprite keys and Transform curves, its atlas sprites). | nothing |
| S2 | now | **Entity reference.** Prefab tree, renderers, controller graph, variants: the `entity_*` / `state_*` tools and the app's browser. | S1 |
| S3 | now | **True-scale, true-rate preview.** Key-time playback (holds, loop, one-shot, X-flip), layers stacked on anchor curves; `anim` (APNG) and the board's animated cells. | S1 (donor), S7 (ours) |
| S4 | now | **Onion, contact sheet, compare.** `onion`, `contact_sheet`, `compare` (side, ghost, diff). | S3 |
| S5 | now | **Spec skeleton from a donor** (was the empty frame-budget sheet; it replaces ECOSYSTEM 3b's `gen_steed_sheet`): `asset_new` writes one sequence per state with donor key times, canvas, pivot, anchor curves and targets. For donorless assets: `references_measure` (scale band, colour ramps, minimum feature width, motion-energy band, §2.4) and the empty `body_map` from the mount's body sprites (§2.5). | S1, S7 |
| S6 | now | **Critics (= the 3b pack validator), Rust.** §9's list with JSON findings; conventions (edge outline, alpha) measured from donors or, for donorless assets, from `references`; `motion_energy` against the reference band; the size budget, `body_map` coverage and emit-point checks. Generic critics (palette, alpha, orphans, duplicates) can start on S7 alone. | S7; S1 for donor targets |
| S7 | now | **`mint-spec` + `mint-render` + the `mint` MCP authoring and grid ops** (replaces the composer). Spec format, deterministic renderer, `spec_*`, `part_add`, `variant_add`, `sequence_set`, `rig_get`, `inbetween`, `px_*`, `palette_lock`. | nothing (format and renderer); S1 for anchors |
| S8 | now | **Pack export** in the 3b schema, near-copy hash check; for weapon layers also the `body_map` under live sprite keys, the `emit` table and the `runtime` block (§2.5, §2.6, §8.1). | S6, 3b schema |
| S14 | now | **Mint app: validation board.** Review store, `submit` / `review_get` / `review_reply`, review queue, state board, approve and anchored change requests, frame-hash binding, two approval levels, missing-states checklist, history and diff. Tauri + React + Astryx; canvas cells with integer zoom and nearest sampling. | S7 (ours), S3 (playback), S1 (vanilla frames); S2 only for the browser and variant switcher |
| S15 | now | **Hearth wake path.** Asset to card link; `submit` and Mint's change requests post on the card. Starts by checking how an app can post a card comment. | S14 |
| S9 | needs 1b | **Live helper, read-only.** `mint.wiring`, `mint.ambient`, `mint.follow` on the debug server; enables the board's approx lighting and the true variant wiring. | 1b, a rig instance |
| S10 | after RC | **Sandbox stage** on a test profile: spawn, drive params, `Animator.speed = 0` and step, set biome, time, weather. Recommended form: a dedicated cleared test-profile island with a fixed camera; a normal test island is the fallback. | 1b, R3/R4, 3c |
| S11 | after 3c | **Hot reload of packs**, `content.reload <pack>` (a new data-reload command; ECOSYSTEM defers only code reload). | 3c, S10 |
| S16 | after S10 | **In-game capture for the board:** `game_clip` (step plus shot per key, per biome and time), cropped into the board's in-game column. | S10, S11 |
| S12 | after 3c | **Weapon-layer runtime** (decided): a child renderer in `kmp-mod-content`, parented to the steed's `Rider Offset Anchor` or `Passenger`, whose frame and whole-pixel position our code sets each LateUpdate: the weapon sequence on its own clock, plus the `body_map` row of the body sprite currently showing, found by the live sprite key or the state-and-key fallback (§2.5). It renders with the steed's own material and sorting (§8.1) and spawns projectiles, flashes and puffs at the pack's emit points (§2.6). Driven by the `mounted_gun` ability state; that state is sent to every peer in co-op (ECOSYSTEM mod 4, M7). | 3c |
| S13 | M7 | **Co-op preview:** two rig instances, the same pack (mods hash), the same states on both. | 3d |

**Thinnest slice first** (the first thing Stephen sees): S1 thin cut (warhorse only) and S7 (spec + renderer + core ops) in parallel, then S6 core critics, S3 playback and a minimal S14 board. The goal is **one weapon-layer state, the chain-gun spin-up, on Stephen's board beside the vanilla warhorse gallop, at 1x and 5x, at true timing**. Then widen: the rest of the S14 board, S2, S4, S5, S8, S15.

**What starts now without the game running:** everything marked "now" (S1-S8, S14, S15). S1 reads the install's files but never launches the game. S9 starts as soon as 1b exists. S10, S11, S12 and S16 wait for 3c.

**Content order** (assumes question 1 = keep the vanilla body):
1. Chain-gun weapon layer: `rest` in every body state (rides along), `spin_up`, `fire`, `spin_down`, `overheat`; muzzle flash and vent puff.
2. Artillery (barrel slide, recoil, smoke puff, brace pose) and missile rack (3-4 raise variants, launch flash).
3. Projectiles and impacts: bullet (8x4 class like `arrow`), shell, missile with a 4-key exhaust loop, impacts on 4-key donors. Small, so they are good early critic tests.
4. A new body, only if wanted: 62 drawings over 5 clips plus the fire slot, a body rig, the most review.

**If question 1 is answered no** (a new body per steed): S5 body skeletons and the body rig move into the first slice, the first board shows a 62-drawing body, and the chain gun waits for it.

---

## 5. Open questions for Stephen (with recommendations)

1. **Keep the vanilla warhorse body for the first steeds?** The body stays the game's own sprites, recoloured at runtime, and Claude draws only the weapon layers, projectiles and effects. **Recommended: yes.** It needs zero body drawings, and every body state already exists. A new body comes later, only for a silhouette the game lacks.
2. **Image models (your `pipeline`) for concept pictures?** They would only feed ideas that Claude then re-authors as a spec. **Recommended: not for the first steeds.** Hard-surface weapon parts do not need them, the pipeline runs only on the Mac, and Qwen-Image's research-only licence rules it out for anything shipped. Revisit only for a new organic body.
3. **Change requests as Hearth card comments?** The review store keeps the record either way; the card comment is what wakes Claude. **Recommended: yes**, one card per asset (for example "chain-gun weapon layer") in the Horton Software org, with Mint posting your change requests there.
4. **Spec sources in the repo?** **Recommended: yes**, under `packs/<id>/src/` (our own art, small text), with rendered PNGs built on export and not committed. The specs may carry the few game colour values they use, tagged by source set; the full computed colour sets stay in the local cache.
5. **May Claude look at the game's own frames as images?** Any image an agent views goes to the Claude API as part of its conversation, the same as the game files agents already read and the `kmp-rig shot` checks CLAUDE.md already requires. Game art still never goes to an image generator or into the repo. **Recommended: yes.** The tools that show game pixels are marked in §2.2: `frames_get images = true`, `compare`, `contact_sheet donor = true`, `anim` on the vanilla body, `game_shot` and `game_clip`. Everything else returns numbers or our own renders. A "no" costs this: the agent works from numbers and our own renders only, loses the donor row, the on-body preview and `compare`, and the CLAUDE.md rig-shot check needs a human to do the looking. No redesign either way: those options are simply turned off for the agent.

6. **Weapon layer recolour while the key rule is undecoded?** The task asked for the steed's own material, recolour keys included. Sharing `Pow-Recolor` with recolour on could tint our gun pixels that happen to match the undecoded A/B/C key colours. **Recommended: same material, own instance with recolour off** until 3a decodes the keys, then opt in per pack with `recolour = "coat_of_arms"` (§8.1). Light, overlays and sorting are the horse's either way.

Decided in this doc without a question (say if you disagree): one Rust implementation for critics and the pack validator, shared by app and CLI, so ECOSYSTEM's `tools/validate_packs.py` and `gen_steed_sheet.py` are dropped; the catalog cache and review store live in `%LOCALAPPDATA%/kingdom-multiplayer/mint/`, keyed by game buildid, so every worktree shares one decode; the sandbox stage is a dedicated cleared island (S10).

---

## 6. What the game's files give us (asset-reading facts)

1. **Clips and state graphs come from disk; pixels best from disk too.** At runtime, clip keyframes, events and clip lists cannot be read in this build: `AnimationClip` has no curve access, and `SampleAnimation`, `get_events` and `RuntimeAnimatorController.get_animationClips` are absent. Pixels could come back through a GPU read-back (`CopyTexture` / RenderTexture + `ReadPixels` + `EncodeToPNG`), but that route is untested, while `GetPixels32`, `Graphics.Blit` and `Camera.Render` are gone (SPRITES.md section 8).
   - A live exporter (the brief's first sketch) cannot get clips or graphs at all, and it needs a running instance for everything. Disk decoding gets all three with no game running.
   - Atlases, sprites, clips, controllers, overrides and prefab trees can all be decoded from the files, and UnityPy verified this.
2. **Some wiring is only readable live.** These are MonoBehaviour links with stripped typetrees:
   - which override or sprite swap each biome, gender, monarch and steed uses;
   - the rider layers per steed;
   - recolour values;
   - Blender ambient colours.

   Particles and trails only look right when they are rendered.
3. **New art cannot add clips or frames to a body slot.** It rides an existing clip's frame count and timing: we swap each vanilla sprite for ours (ECO-CONTENT §2, ECOSYSTEM 2.4).
   - The real unit of drawing is the **distinct vanilla sprites a clip uses** (warhorse idle: 31 keys, 15 drawings), on the donor's canvas and pivot.
   - Fewer drawings are possible by mapping several vanilla sprites to one of ours. More are not.
   - The weapon layer (S12) is not bound by this: it plays our own sequences on its own renderer.
4. **The shipped tool uses our own code.** UnityPy and AssetRipper stay in `tools-dl/` as the reference that our reader is tested against.
5. **Numbers every sprite obeys** (SPRITES §2): 32 PPU; positions snap to 1/32 unit; camera about 5 screen px per game px at 1920x1080; atlases RGBA32, point filter, 1 mip; pivot (0.5, 0) for most sprites; steeds and monarchs 64x64 and up; real frame time comes from key times, not the sample rate (warhorse gallop keys every 1/15 s at rate 30).
6. **Warhorse numbers** (SPRITES §3.1, census): idle 31/15 (keys/drawings), walk 16/8, eat 38/14, gallop 12/12, rearing 13/13; canvas 64x64, pivot (0.5, 0); 62 drawings for a full body. Transform bindings per clip: idle 0, walk 2, eat 1 (0 on bamboo and deadlands), gallop 4 (Foot Back, Foot Front, Passenger, Rider Offset Anchor), rearing 2; only gallop's paths are named so far. This is why the weapon layer needs `body_map` (§2.5).

## 7. Architecture

Chosen in the first version and unchanged: **hybrid, disk-first**. The disk half (reader, catalog, authoring, critics, board) needs no game, no hooks and no co-op work. The live half adds only what disk cannot give (wiring, true light, particles, hot reload, in-game capture) and reuses the debug server and content pipeline ECOSYSTEM already plans. An in-game viewer alone cannot author; a standalone app alone cannot show the true look of a recoloured unit or a particle.

```
game install (read-only)
   |  kmp-assets (Rust crate, ours): SerializedFile v22, .resS, Texture2D RGBA32, Sprite,
   |  SpriteAtlas render data (flips), AnimationClip (streamed + constant), AnimatorController,
   |  AnimatorOverrideController, GameObject/Transform/SpriteRenderer/Animator, CRC32 paths
   v
catalog cache (%LOCALAPPDATA%/kingdom-multiplayer/mint/<buildid>/, never in git)
   entities, controllers, clips, frame tables, colour sets, donor targets, frame hashes
   |
   v
kmp-mint (Rust): mint-render, critics, pack export, review store
   |                 |                                   |
   |  mint MCP (stdio) for Claude              Tauri backend for the Mint app (board)
   |                 |                                   |
   v                 v                                   v
packs/<id>/src/*.toml (mint-spec, in git)    review store (%LOCALAPPDATA%/.../mint/review/)
   |                                                      |
   v                                                      +--> Hearth card comment (S15)
running game (one rig instance) <--- debug server (1b) ---> mint.* / content.* commands
   live helper: wiring, ambient, follow, stage, step, capture, content.reload <pack>
```

- **Keys.** Every sprite and clip is keyed by `(file, pathID)`, never by name.
- **Live and disk link-up.** The link from a live `Sprite` to its disk entry is name + `textureRect` + atlas page. Live objects have no pathID. Check this on the first live run.
- **Cache invalidation.** Key the cache to the game's buildid. A Steam update rebuilds the catalog, and the census numbers in SPRITES.md become the regression test.

## 8. Steed states and how each is made

Every steed body fills **the `player_king` slots** by remapping a donor's frames. Anything beyond those slots is the weapon layer (decided).

| State | Mechanism | Donor (frames = distinct sprites) | Status |
|---|---|---|---|
| idle | Stand slot | warhorse idle 31/15, long holds | 3c |
| walk | Walk slot | warhorse walk 16/8 | 3c |
| gallop | Run slot | warhorse gallop 12/12 at 1/15 s, feet events | 3c |
| eat | Eat slot (must be drawn or mapped to idle frames) | warhorse eat 38/14 | 3c |
| rear | Rearing slot (artillery "brace"?) | warhorse rearing 13/13 | 3c |
| fire | **Spit / ManualAttack slot**, donor chosen by frame budget: chain gun, a short loop (`player_chimera_special` 9/9 L, `player_hippocampus_boost` 8/8 L, `player_lizard_spit` 15/15 L); artillery, a one-shot (`Camel_Spit_Egypt` 12/12, `kelpie_special` 14/14); missile, a long one-shot (`player_boar_special_norselands` 23/23, `player_wolf_spit` 27/27) | the donor must carry `SpitSteedAbility` (live probe in 3a) **and** be compatible: its events need receivers on the clone (`player_wolf_spit` fires `OnWolfAttack*`; `player_boar_special_norselands` fires `EmpowerDust/Ground`), and its Transform bindings need matching child paths. `state_get` shows both. With the vanilla body, the slot can show warhorse frames while the weapon layer animates | ECOSYSTEM mod 4 |
| spin-up, reload, overheat, rack raise | **Weapon layer** (decision 1): our child SpriteRenderer under `Rider Offset Anchor` or `Passenger`, frames set by our code each LateUpdate at game rates from the `mint-spec` sequence, on its own clock, placed by `body_map` (§2.5), lit and sorted as in §8.1 | our own key times; motion band from `references` (§2.4) | S12, decided |
| projectile | Clone of `Arrow` (one rotated sprite, 8x4 class), spawned at the pack's `muzzle` / `shell` / `exhaust` emit point (§2.6). An animated missile clones **`Fire Arrow`** (own 4/4 loop, 0.25 s). Shell: one sprite or boulder-style random sprite | the game rotates arrows and bolts smoothly, so rotation is allowed here | mod 4 |
| muzzle flash | weapon layer, or a pooled one-shot effect prefab, at the firing key's `muzzle` emit point | `greek_fire_explosion` (4/4, 0.4 s) | S12 / mod 4 |
| impact | clone and remap a one-shot effect: `oil_barrel_explosion` / `greek_fire_explosion` (4/4), `bomb_damaged_explosion` (17/16), `griffin_spawn_crash_dust` (18/18), `smokebomb_in` (10/10, already pool-returning) | | mod 4 |
| smoke trail | pooled puff sprites along the path (`horse_puff`, 9/8, 1.5 s), not a smooth TrailRenderer | | mod 4 |
| rider | Monarch layers stay vanilla. The weapon layer sorts behind or in front of the rider by the real sorting orders of body, rider, item back and item front (§8.1) and follows the `Rider Offset Anchor` (or `Passenger`) plus `body_map` | | 3c |

### 8.1 Weapon layer at runtime: it lights like the horse

The spec's `runtime` block, exported in the pack, says how the layer renders. The aim: under any biome, time, red moon or hit flash, the gun takes the same light as the horse it sits on.

- **Material.** The layer renderer uses the steed body's own material (the `Custom/PowerSprite2` variant that `entity_get` reads off the warhorse body renderer), the same rule ECOSYSTEM §2.4 sets for reskins. Then `_AmbientResponse` against `Blender`'s ambient and the `LightFaker` point lights apply to it as they do to the body. That mod sprites get this "for free" on the game's material is **INFERRED** (SPRITES §7); the first live S12 shot checks it in two biomes and at night, beside the body, 1:1.
- **Recolour.** If the body material is `Pow-Recolor` with `RECOLOR_ON`, our pixels that fall on the undecoded A/B/C key colours would be recoloured too, unplanned. Until the key rule is decoded (3a), the recommendation is that the layer gets its **own material instance with recolour off** (`recolour = "off"` in `runtime`) and keeps every other property of the body's material; ambient, overlay and point lights are unaffected. This departs from "the steed's own material, recolour keys included": **a choice for Stephen** (question 6). How to switch recolour off on one instance (`RECOLOR_ON` keyword, or identity `_RecolorA/B/C`) is unverified in this build and is a 3c live probe; if neither works, the agent keeps the key colours out of our palette instead (the recolour-key critic then runs with the keys as forbidden colours). Once the key rule is known, a pack may set `recolour = "coat_of_arms"` and use the key colours deliberately on named parts (a pennant, a painted band), and the recolour-key critic (§9) checks that no other part uses them.
- **Overlays.** Hit flash, fades and the Greed-transform tint are driven per renderer (`_Overlay` by `BaseSpriteFX`). Whether our renderer must be registered with the steed's `BaseSpriteFX` to receive them is a live probe in 3c; without it the gun would stay unflashed while the horse flashes.
- **Sorting.** Same sorting layer as the body. Order: `behind_rider` sits between the body and the rider's item-back layer, `front_rider` above the item-front layer, using the real orders that `entity_get` reads from the prefab (body, rider body, item back, item front, crown, torch); the doc gives no numbers because none are measured yet. If two neighbours have no free integer between them, 3c probes the tie-break live (z position or a sorting group) before choosing.
- **Pixel rules.** Our textures load point-filtered, no mipmaps, 32 PPU, whole-pixel pivot; the layer's local position is set in whole game px (1/32 unit), as the critics require.
- **On the board.** The approx lighting column (S9) multiplies our frames by the same exported ambient as the body cell beside it; the in-game column (S10, S16) is the real renderer, so a gun that lights differently from the horse shows there.

## 9. Critics: the pixel-art rule built into the tool

Run by `critique` while Claude authors, and by `pack_export` / `pack_validate`. A pack that fails a hard check is not exported. "Exact now" means decidable offline with no live data.

| Critic | Exact now? | Severity |
|---|---|---|
| **PPU and canvas**: 32 PPU; when the asset has a donor (body slots, projectiles and effects cloned from a vanilla prefab), canvas equals the donor's `m_Rect` and pivot equals the donor's. A weapon layer has no donor canvas: only 32 PPU and a whole-pixel pivot are checked | yes (S1) | hard |
| **Integer pixels**: no fractional rects; every offset, scale and preview zoom whole | yes | hard |
| **Filter**: point, no mipmaps, clamp; any pack setting asking otherwise is refused | yes | hard |
| **Binary alpha**: partial alpha (anti-aliasing) | once alpha is measured from disk (SPRITES §9); a warning until then | hard |
| **Palette**: colours in the locked set (computed from the user's install per atlas, per donor, per biome); off-set colours reported with the nearest in-set colour | yes against computed sets; in-game colour needs the recolour key and ambient | warn, and a lock while authoring |
| **Feet row and anchor alignment** against the donor's feet row and anchor curves | yes | hard for body slots |
| **Orphan pixels, outline gaps**, with conventions measured from the donor (the trial's feet-row edge) | yes | warn |
| **Identical consecutive drawings** (a wasted slot) | yes | warn |
| **Jitter**: movement the rig does not explain, per part | yes | warn |
| **Motion energy** per part against vanilla loops of the same role | yes (needs the catalog) | info, flags "too subtle" |
| **Silhouette at 1x**: filled-area ratio, opaque box against targets, 1-px features that vanish | yes | info |
| **Our pixels only**: each frame hashed against the catalog's frame hashes; an exact or near copy of a game sprite is refused | yes | hard |
| **References present** (§2.4): an asset with no donor has a `references` block with at least one scale, colour and motion reference, all resolvable in the catalog | yes | hard |
| **1x size budget** (§2.4): `must_read` parts at least the minimum feature width (2 px, or the measured reference value), twin parts separated, opaque box inside the scale band and clear of the rider's face and crown in every `body_map` row | yes | hard for width and separation, warn for the box |
| **`body_map` coverage** (§2.5): every body sprite the mount can show has a row; non-zero rows in a clip whose anchor already has a curve, and jumps of more than 1 px between consecutive keys, are listed | yes (needs S1) | hard for a missing row, warn for the jump |
| **Emit points** (§2.6): every fire key names a point; each point inside the canvas, on or one pixel past its part's opaque edge, `muzzle` directions pointing out of the barrel | yes | hard |
| **Recolour** (`_RecolorA/B/C`, coat-of-arms tinting) works on our art | no: blocked on the 3a live read | blocked |
| **Recolour-key collision** (§8.1): with `recolour = "coat_of_arms"`, only the named parts use the key colours | no: blocked on the 3a key rule | blocked |
| **Light**: reads under each biome's ambient | approximate after S9; real after S10 | Stephen's eye |

Motion: frames map onto donor timings or our own key times at game rates; nothing is tweened, and rotation is drawn (except projectiles).

## 10. Legal and repo hygiene

- Game files are **read-only**. Mint reads them from the user's own install path and never launches the game to do so.
- The catalog cache, decoded frames, colour sets, live wiring exports and frame captures live only outside git: `%LOCALAPPDATA%/kingdom-multiplayer/mint/`, or the gitignored `extract/`, `ref/` and `tools-dl/`.
- Mint ships no game art and bundles none. Packs contain only our PNGs, enforced by the near-copy hash check. The review store holds our renders; in-game captures in it may show game art and stay local.
- Specs in git (`packs/<id>/src/`) are our own art: shapes, pixel runs and the few colour values they use.
- **Game art never goes to an image generator or cloud art service** (PixelLab and similar), as reference, init image or style sample. Agents viewing local images through their own conversation is question 5.
- Hearth card posts (S15) are text and our own renders only, because Hearth is hosted (§3.5).
- Docs and research carry **names and numbers only**. Images in docs are our own art or our own UI, never extracted frames. Screenshots of the live game stay local and are never committed.
- Exploration tools (UnityPy, AssetRipper) stay in `tools-dl/`, are never vendored, and nothing shipped calls them. They are the oracle for `kmp-assets` tests, which run only where a local install exists.

## 11. Section map and follow-ups for other docs

**Old to new sections** (for `research/MINT-AI-AUTHORING.md`, which cites the first version):

| First version | Now |
|---|---|
| §1 What has to be true (§1.3 frames, §1.4 own code) | §6 (items 3 and 4 unchanged) |
| §2 Options compared | §7 (summary) |
| §3 Architecture | §7 |
| §4 Features S1-S13 | §4 (same ids; S5, S6, S7, S12 retitled; S14-S16 new) |
| §5 Tie-in to the steeds | §8 |
| §6 Pixel-art rule in the tool | §9 |
| §7 Legal and repo hygiene | §10 |
| §8 Open questions | §5 (old 1-4 answered by the decisions below; old 5-8 answered or folded into §5) |

**Follow-ups, not applied here:**
- `docs/design/ECOSYSTEM.md` question 5 ("who draws the art") is answered: the AI authors through Mint and Stephen validates. Its `tools/validate_packs.py` and `gen_steed_sheet.py` names become `kmp-mint` (S6, S5), and 3b's "frame-sheet template" becomes the spec skeleton.
- Applied 2026-12-11: `docs/design/ECOSYSTEM.md` mod 4 now spawns from the pack's named emit points (§2.6), sends the weapon-layer state to every peer, and renders the layer with the steed's material (§8.1).
- `research/MINT-AI-AUTHORING.md` §8 is now applied here; its "local agent only" wording for `compare` is superseded by question 5.

## Stephen's decisions (2026-12-11)
1. **Extra steed states** (spin-up, reload, overheat, rack raise): the recommended route, our own animated weapon layer on the steed.
2. **AI-first art:** users never draw pixel art by hand. The AI (Claude) authors all pixel art through tools built for it. Mint's job for a human is to VALIDATE the art and the states the AI made, against the game.
3. **Mint's interface** does not have to be pixel art. Only what goes into the game must follow the art rule, so Tauri + React + Astryx is fine.
4. **Name:** Mint (`kmp-mint`).
