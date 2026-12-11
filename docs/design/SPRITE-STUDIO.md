# Mint: a sprite workbench for Kingdom mods

Status: design, 2026-12-11. Nothing here is built. Built on `research/SPRITES.md` (the merged map), `research/SPRITES-CODE.md`, `research/SPRITES-ASSETS.md`, `research/ECO-CONTENT.md`, `docs/design/ECOSYSTEM.md` and `docs/design/ideas/STEEDS.md`. Step ids such as **1b**, **3a**, **3b**, **3c**, **R3/R4** and the gates **now / after RC / M7** are ECOSYSTEM.md's.

**Name.** Proposed: **Mint**, the place where a kingdom strikes its coins. Here it is where sprites get struck. Crate and binary `kmp-mint`. "Sprite Studio" is the plain fallback.

---

## Plain English (for Stephen)

Mint is a desktop app plus a small in-game helper.
- **The app** reads the game's own files from your install and shows every entity: each behaviour state, the animation it plays, and every frame at true pixel size and true timing. It also covers biome, gender and skin variants, and rider layers.
- **New art.** You draw new frames in Mint or in Aseprite. Mint checks them against the game's rules (32 px per unit, same canvas and feet point, game colours, no smoothing). It then writes a content pack.
- **The helper** is a few commands on the debug server. It spawns the entity in a running game and steps it through its states in real biome light, and it reloads your pack on the spot so you can see the change.
- **Hygiene.** Game art is only ever read from your install into a gitignored cache. It is never committed or shipped.

---

## 1. What has to be true (constraints from the research)

1. **Clips and state graphs come from disk; pixels best from disk too.** At runtime, clip keyframes, events and clip lists cannot be read in this build: `AnimationClip` has no curve access, and `SampleAnimation`, `get_events` and `RuntimeAnimatorController.get_animationClips` are absent. Pixels could come back through a GPU read-back (`CopyTexture` / RenderTexture + `ReadPixels` + `EncodeToPNG`), but that route is untested, while `GetPixels32`, `Graphics.Blit` and `Camera.Render` are gone (SPRITES.md section 8).
   - **This departs from the brief's sketch**, in which an exporter mod dumps sprites, clips and state graphs from the live game. A live exporter cannot get clips or graphs at all, and it needs a running instance for everything. Disk decoding gets all three with no game running.
   - Atlases, sprites, clips, controllers, overrides and prefab trees can all be decoded from the files, and UnityPy verified this.
2. **Some wiring is only readable live.** These are MonoBehaviour links with stripped typetrees:
   - which override or sprite swap each biome, gender, monarch and steed uses;
   - the rider layers per steed;
   - recolour values;
   - Blender ambient colours.

   Particles and trails only look right when they are rendered.
3. **New art cannot add clips or frames.** It rides an existing clip's frame count and timing: we swap each vanilla sprite for ours (ECO-CONTENT §2, ECOSYSTEM 2.4).
   - The real unit of drawing is the **distinct vanilla sprites a clip uses** (warhorse idle: 31 keys, 15 drawings), on the donor's canvas and pivot.
   - Fewer drawings are possible by mapping several vanilla sprites to one of ours. More are not.
4. **The shipped tool uses our own code.** UnityPy and AssetRipper stay in `tools-dl/` as the reference that our reader is tested against.

## 2. Options compared

| | (a) In-game viewer mod | (b) Standalone app | (c) Hybrid: disk reader + app + live helper |
|---|---|---|---|
| What it is | Spawn any entity in a sandbox, cycle its states through the debug server, see it in real biome light | Rust (or Tauri) app that reads sprite data and edits it | Own Rust asset reader feeding a viewer/composer app; a live helper for what disk cannot give; hot reload of packs |
| True look (recolour, light, overlay, particles, trails) | **yes**, by construction | no: raw pixels only until the recolour rule is decoded; particles never | yes, through the live pane |
| Browse every entity, state graph, frame-by-frame | awkward: needs a spawnable prefab and the game running; frames only as screen read-back | **yes**, offline, instant | yes |
| Drawing and checking new art | no | **yes** | yes |
| Works with no game running, alongside agents running the rig | no | **yes** | the reader and composer do; the live pane takes one rig instance |
| Variant wiring (biome, gender, rider layers) | **yes** (live objects) | no (stripped MonoBehaviours) | yes: the live helper exports it once into the cache |
| Depends on | 1b, R3/R4, 3c, a free instance | nothing in the mod | disk half: nothing; live half: 1b then 3c |
| Risk | Spawning outside normal flow can break sync and saves; needs test profiles | A preview that differs from the game | More parts, but each can be built on its own |

**Recommendation: (c), hybrid, disk-first.**
- The disk half is most of the value. It needs no game, no hooks and no co-op work, so it can start **now**.
- The live half adds only what disk cannot give: wiring, true light, particles, and hot reload. It reuses the debug server and the content pipeline that ECOSYSTEM already plans.
- (a) alone cannot be the drawing tool. (b) alone cannot show the true in-game look of any recoloured unit or any particle effect.

App shell: build the **UI in Tauri + React + Astryx**, the stack Stephen already uses for suzuri. Draw the **pixel canvas yourself** in a WebGL canvas with integer zoom and nearest sampling. All asset decoding goes in a Rust crate that the Tauri backend calls, and the same crate also runs as a CLI for the pack validator.
- Pure Rust (egui/wgpu) would work too. It saves the web layer, but it gives up the UI kit Stephen already likes.
- Whether the app's own chrome must follow the pixel-art rule is open question 2.

## 3. Architecture

```
game install (read-only)
   |  kmp-assets (Rust crate, ours): SerializedFile v22, .resS, Texture2D RGBA32, Sprite,
   |  SpriteAtlas render data (flips), AnimationClip (streamed + constant), AnimatorController,
   |  AnimatorOverrideController, GameObject/Transform/SpriteRenderer/Animator, CRC32 paths
   v
catalog cache  (gitignored: extract/mint/ in the repo, or %LOCALAPPDATA%/kingdom-multiplayer/mint/)
   entities, controllers, clips, frame tables, per-family colour sets, decoded frame PNGs
   ^                                   ^
   | wiring.json from the live helper  | Mint app (Tauri): browse, preview, compose, check, export
   |                                   v
running game (one rig instance) <---- debug server (1b) ----> mint.* / content.* commands
   live helper: wiring export, stage, drive params, freeze/step, biome/time, frame capture,
   content.reload <pack>
```

- **Keys.** Every sprite and clip is keyed by `(file, pathID)`, never by name.
- **Live and disk link-up.** The link from a live `Sprite` to its disk entry is name + `textureRect` + atlas page. Live objects have no pathID. Check this on the first live run.
- **Cache invalidation.** Key the cache to the game's buildid. A Steam update rebuilds the catalog, and the census numbers in SPRITES.md become the regression test.

## 4. Features in build order

Feature ids S1-S13 are this doc's (S for Studio), not ECOSYSTEM's milestones.

| # | Gate | Work | Needs |
|---|---|---|---|
| S1 | now | **`kmp-assets` reader.** Our own Rust decoder for the formats in §3, with unit tests on synthetic byte fixtures and an oracle test against the UnityPy census (counts and per-clip key numbers from SPRITES.md) run on the local install. CLI `kmp-mint catalog <Data dir>` writes the cache. | nothing (feeds 3a) |
| S2 | now | **Entity browser and state graph.** Prefab, then renderers (body, rider, item back/front, crown, mask, puff, VFX), then controller with params, states and transitions (Any State included), as a graph. Click a state to see its clip, frames, timing and events. Variant switcher from override pairs: biome, gender, skin, steed. | S1 |
| S3 | now | **Animation preview at true scale and rate.** Integer zoom with point sampling, per-frame durations from key times (holds included), loop or one-shot, X-flip. Transform-curve anchors drawn (Rider Offset Anchor, Passenger, feet, Head). Layers stacked: steed + rider body + item back/front + crown. Event markers on a timeline. Speed slider that only scales time (no interpolation). | S1 |
| S4 | now | **Onion skin, frame strip, compare.** Previous and next frames tinted. Our frame side by side with the donor frame, or overlaid with a difference view. Same feet line and canvas. | S3 |
| S5 | now | **Frame-budget sheets.** For a donor (base steed + state), write the empty sheet: one cell per distinct vanilla sprite, the donor canvas and pivot marked, the timing printed. This is **ECOSYSTEM 3b's sheet generator** (`gen_steed_sheet`), done once here and not twice. | S1 |
| S6 | now | **Art checks (= 3b's pack validator)**, run in the app as you draw and in the CLI for packs. The list is in §6. | S1, colour sets |
| S7 | now | **Composer.** A small pixel editor: pencil, eraser, fill, eyedropper, palette swatches from the locked set, frame duplicate, mirror. Plus an **Aseprite round trip**: Mint writes `.aseprite` or PNG sheets with tags per state, and re-imports them by tag and cell (our own reader for the documented `.aseprite` format, or PNG + JSON sheets). | S3, S5 |
| S8 | now | **Export to a content pack.** Writes `mods/<id>/mod.toml`, `content/*.toml` (base prefab, state to frame map, stats) and `sprites/*.png` (our pixels only) in the 3b schema. It validates on export. | S6, 3b schema |
| S9 | now, needs 1b | **Live helper, read-only.** Debug-server commands: `mint.wiring` exports biome/gender/rider/override wiring and steed recolour fields into the cache; `mint.ambient` exports Blender ambient colours per biome and time; `mint.follow <entity>` streams current state hash, normalizedTime and current sprite. The app shows "what the game is playing now". These are read-only il2cpp reads with no new hooks. | 1b, a rig instance |
| S10 | after RC, needs R3/R4 + 3c | **Sandbox stage.** On a test profile only: spawn an entity or a pack template, drive params (`SetTrigger`/`SetBool`/`SetFloat`/`Play`), set `Animator.speed = 0` and step, set biome, time and weather, and capture frames through screen read-back (`ReadPixels`) or rig `shot`. This is where particles, trails and the real recolour and light are judged, 1:1 next to vanilla. | 1b, R3/R4, 3c |
| S11 | after RC, needs 3c | **Hot reload of packs.** `content.reload <pack>` re-reads TOML and PNG, rebuilds the textures and sprites, and swaps the remap tables on live templates and instances. This is a **new data-reload command**: ECOSYSTEM defers only *code* hot reload. Mint calls it on save. | 3c, S10 |
| S12 | after 3c | **Overlay-layer sequencer** (proposal, §5): extra child renderers driven by our own frame timings, for weapon parts. The live pane previews them. | 3c, approval (open question 4) |
| S13 | M7 gate (ECOSYSTEM) | **Co-op preview.** Two rig instances, the same pack (mods hash), the same states on both. | 3d |

Order within "now": S1 first, then S2-S6 in parallel, then S7 and S8. S9 can start as soon as 1b exists.

## 5. Tie-in to the steeds (chain gun, artillery, ballistic missile)

Every new steed fills **the `player_king` slots** by remapping a donor's frames. Anything beyond those slots needs a mechanism, because new clips cannot be authored.

| State the steed needs | Mechanism | Donor (frames to draw = distinct sprites) | Status |
|---|---|---|---|
| idle | Stand slot remap | warhorse idle 31/15 (keys/drawings), long holds | within ECOSYSTEM 3c |
| walk | Walk slot remap | warhorse walk 16/8 | 3c |
| gallop | Run slot remap | warhorse gallop 12/12 at 1/15 s, feet events | 3c |
| eat | Eat slot remap (the slot exists, so it must be drawn or mapped to idle frames) | warhorse eat 38/14 | 3c |
| rear | Rearing slot remap (artillery: "brace"?) | warhorse rearing 13/13 | 3c |
| fire | **Spit / ManualAttack slot**, donor chosen by frame budget: chain gun, a short loop (`player_chimera_special` 9/9 L, `player_hippocampus_boost` 8/8 L, `player_lizard_spit` 15/15 L); artillery, a one-shot (`Camel_Spit_Egypt` 12/12, `kelpie_special` 14/14); missile, a long one-shot (`player_boar_special_norselands` 23/23, `player_wolf_spit` 27/27) | the donor must carry `SpitSteedAbility` (live probe in 3a) **and** be compatible: its events need receivers on the clone (`player_wolf_spit` fires `OnWolfAttack*` into the wolf ability; `player_boar_special_norselands` fires `EmpowerDust/Ground`), and its Transform bindings need matching child paths. Mint shows both per donor. | ECOSYSTEM mod 4 |
| spin-up, reload, overheat, missile rack raise | **No slot exists.** Options: (A) **overlay-layer sequencer**: the gun, rack or barrel is its own child SpriteRenderer whose frames *our code* sets each LateUpdate, at game frame rates and driven by the ability state that already syncs; (B) **borrow a richer donor controller**: `kelpie` has 14 states, `player_hippocampus` adds `ManualAttackDone`, and the ability drives their triggers; (C) **fold into existing slots**: overheat plays Rearing, reload plays Eat | (A) unlimited frames, a new capability; (B) bounded by the donor's states and their gameplay side effects | **proposal, open question 4** |
| projectile | Clone of the `Arrow` prefab (one rotated sprite, 8x4 class, trail optional). The missile, if it animates in flight, clones **`Fire Arrow`** (own 4/4 loop, 0.25 s). Artillery shell: boulder-style random sprite or one sprite. | the game itself rotates arrows and bolts smoothly, so rotation is allowed here | mod 4 |
| muzzle flash | overlay layer (A), or a pooled one-shot effect prefab | `greek_fire_explosion` (4/4, 0.4 s) | proposal |
| impact | Clone a one-shot effect prefab and remap it: `oil_barrel_explosion` / `greek_fire_explosion` (4/4), `bomb_damaged_explosion` (17/16), `griffin_spawn_crash_dust` (18/18), `smokebomb_in` (10/10, already pool-returning) | | mod 4 |
| smoke trail | Pooled puff sprites spawned along the path (`horse_puff`, 9/8, 1.5 s), not a smooth TrailRenderer | | proposal |
| rider | Monarch layers stay vanilla. The gun mounts behind or in front of the rider through the item back/front order and the `Rider Offset Anchor` curve. | | 3c |

A full warhorse-based body is 15 + 8 + 14 + 12 + 13 = **62 drawings** before the fire slot. For each new steed, Mint's steed template lists exactly these rows. Each row shows the donor clip's canvas, pivot, distinct-sprite count and per-frame times, and the sheet generator (S5) emits them in one sheet.

## 6. Pixel-art rule built into the tool

Checks run while drawing and on export (S6). A pack that fails a hard check is not exported.

- **PPU and canvas (hard).** Every sprite is 32 PPU, and its canvas equals the donor sprite's `m_Rect`. The pivot equals the donor pivot (feet at bottom centre for steeds).
- **Integer pixels (hard).** No fractional rects. Any offset, scale or preview zoom is a whole number.
- **Filter (hard).** Point filter, no mipmaps, clamp. The pack loader enforces it, and the check refuses any pack setting that asks otherwise.
- **Alpha (hard once measured).** If the census shows the game uses only alpha 0 and 255 on gameplay sprites, partial alpha becomes an error, which catches anti-aliasing. Until it is measured, it is a warning.
- **Palette (warning, a lock while drawing).** The code uses no palette file or LUT (the assets were not searched for one).
  - The lock source is **colour sets computed from the user's own install**: per atlas (`steeds-*`, `characters`, `greed`, `effects`) and per donor entity.
  - It is also the donor's biome set, previewed under the exported Blender ambient colours (S9).
  - Off-set colours are flagged with the nearest in-set colour.
  - **Recolour keys** (`_RecolorA/B/C`) are a separate check, blocked until the key rule is decoded (3a live read). Until then the tool cannot say whether coat-of-arms tinting will work on our art.
- **Motion (warning).** Frames map onto donor timings, so nothing is tweened. The tool shows when two consecutive drawings are identical, which would waste a slot.
- **Our pixels only (hard).** Each exported PNG is hashed per frame against the catalog's frame hashes, and an exact or near copy of a game sprite is refused. "Recolour the game's own sprite" stays a runtime operation (pack says `reuse = <sprite>` plus a recolour), never copied pixels.
- **1:1 check.** The live pane (S10) and `kmp-rig shot` give the final side-by-side the CLAUDE.md rule asks for.

## 7. Legal and repo hygiene

- Game files are **read-only**. Mint reads them from the user's own install path.
- The catalog cache, decoded frames, colour sets and live wiring exports live only in gitignored places: `extract/` in the repo, or `%LOCALAPPDATA%/kingdom-multiplayer/mint/`. `extract/`, `ref/` and `tools-dl/` are already in `.gitignore`.
- Mint ships no game art and bundles none. The packs it writes contain only our PNGs, and the hash check in §6 enforces that.
- Docs and research carry **names and numbers only**. Images in docs are our own art or our own UI, never extracted frames.
- Exploration tools (UnityPy, AssetRipper) stay in `tools-dl/`, are never vendored, and nothing shipped calls them. They are the oracle for `kmp-assets` tests, and those tests run only where a local install exists.
- Screenshots of the live pane may show game art. They stay local (rig `shot` output is gitignored) and are never committed.

## 8. Open questions for Stephen

1. **Name.** Mint (`kmp-mint`), or another?
2. **App chrome.** Must Mint's own UI follow the pixel-art rule (pixel font, no rounded panels), or does the rule cover only what goes into the game? If the rule only covers game content, then Tauri + React + Astryx as in suzuri. If the chrome must be pixel-art too, a pixel-styled UI (Astryx themed, or a custom one).
3. **Drawing.** A built-in pixel editor, an Aseprite round trip, or both? This links to ECOSYSTEM question 5 (who draws the art: you, generated art cleaned up, or a mix).
4. **Steed states beyond the base slots** (spin-up, reload, overheat, rack raise). Approve the overlay-layer sequencer (our code sets a child renderer's frames; unlimited frames; new capability in `kmp-mod-content`)? Or borrow richer donor controllers (kelpie, hippocampus)? Or fold into Eat and Rearing?
5. **Derived colour sets.** Can the computed per-atlas colour lists be tracked in the repo (small, numbers only, but derived from game art), or must they stay in the local cache like everything else?
6. **Cache location.** `extract/mint/` in the repo checkout or `%LOCALAPPDATA%`?
7. **Validator language.** ECOSYSTEM names `tools/validate_packs.py` and `gen_steed_sheet.py`. Mint's checks need the Rust reader anyway. Should there be one Rust implementation that the CLI and app share, with the `.py` names dropped?
8. **Sandbox scope.** Should the live stage (S10) spawn into a normal test-profile island, or should we build a dedicated empty stage (a cleared island with a fixed camera)?

## Stephen's decisions (2026-12-11)
1. **Extra steed states** (spin-up, reload, overheat, rack raise): the recommended route, our own animated weapon layer on the steed.
2. **AI-first art:** users never draw pixel art by hand. The AI (Claude) authors all pixel art through tools built for it. Mint's job for a human is to VALIDATE the art and the states the AI made, against the game.
3. **Mint's interface** does not have to be pixel art. Only what goes into the game must follow the art rule, so Tauri + React + Astryx is fine.
4. **Name:** Mint (`kmp-mint`).
