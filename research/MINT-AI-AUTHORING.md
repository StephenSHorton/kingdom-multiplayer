# Mint: how an AI authors the pixel art, and what tools it needs

Status: research, 2026-12-11. Nothing here is built. It builds on `docs/design/SPRITE-STUDIO.md` (Mint), including **"Stephen's decisions (2026-12-11)"**, and on `research/SPRITES.md`, `docs/design/ECOSYSTEM.md` and `docs/design/ideas/STEEDS.md`. The ids S1-S13 refer to SPRITE-STUDIO §4. This doc does not change SPRITE-STUDIO; §9 lists what should change there.

Stephen's direction: users never hand-draw pixel art. Claude authors every pixel and every animation frame through tools built for an agent. For a human, Mint is first a place to **validate** that work: does it look right, in the game's style, at true scale, in every state, in biome light, next to the game's own sprites.

---

## Plain English (for Stephen)

- **The AI does not paint with a brush.** It writes a short text description of each sprite: the parts, the shapes, the colours from a locked list, and where each part sits in each frame. A program turns that description into exact pixels, the same way every time. For small fixes the AI can also set single pixels through tools, and those edits are saved in the same description.
- **Moving parts are rigs.** The gun, its barrels, the recoil and the missile rack are separate parts. Each frame says where each part sits, in whole pixels, and which drawn version of the part to show. That keeps a 12-frame chain-gun loop consistent, and it is how our weapon layer works anyway.
- **The AI checks with numbers first.** Before you see anything, a set of checkers looks at every frame: colours, partial transparency, canvas, feet line, stray pixels, outline gaps, wasted frames and jumps. They report numbers and pixel coordinates, not "looks fine".
- **You see it the way the game shows it.** Mint shows every state of the new steed at true size and at game zoom, at game timing, beside the vanilla horse, and later inside the running game in each biome's light. You approve a state or reject it with a note, and the AI redraws from the note.
- **Image models are a side tool, not the main road.** Your `pipeline` can make pixel-style pictures, but it runs on the Mac, its pictures are fake pixels that need heavy cleaning, it does not hold a fixed canvas and feet point across frames, and one of its models is licensed for research only. They are good for a concept picture, not for the frames we ship.
- **A trial ran here.** A small throwaway script drew a stand-in mount with a chain gun from a description and checked it. The checkers caught all six planted defects. The trial also showed what numbers cannot judge: a barrel spin that is too subtle to see. That judgement is yours, in Mint.

---

## 1. Constraints that decide the stack

1. **There are two authoring problems, not one.**

   | | Body art in a donor slot | Weapon layer (our own frames) |
   |---|---|---|
   | What it is | A steed body that replaces a vanilla clip's sprites | The gun, rack, barrels, muzzle flash and recoil on a child renderer our code drives (SPRITE-STUDIO §5 option A, now decided) |
   | Fixed by the game | Drawing count, canvas, pivot and key times (warhorse: 62 drawings over 5 clips, 64x64, pivot (0.5, 0)) | Nothing. We choose the frame count and timing, at game rates (6-30 Hz keys, SPRITES §2) |
   | Content | Organic: legs, mane, head bob. Must stay consistent over 12-15 drawings per clip | Hard surface: boxes, tubes and a few moving parts |
   | Best fit | Reuse, or code-as-art with a body rig (harder) | Code-as-art plus a part rig (natural fit) |

2. **Reuse first decides how much organic art the AI draws at all.** CLAUDE.md says to reuse first, and SPRITE-STUDIO §6 already allows `reuse = <sprite>` plus a recolour at runtime. The three steeds in STEEDS.md can **keep the vanilla warhorse body**, recoloured at runtime, and add only the AI-drawn weapon layer on top. Then the first steeds need **zero body drawings**. Every state the body has (idle, walk, gallop, eat, rear) already exists, and the weapon layer follows it. A new body is drawn only when a steed needs a silhouette the game has nothing for. Pixels are never copied: the body stays the game's own sprite, swapped at runtime.
   - The fire slot is the one exception. The warhorse's own Spit state may have no frames (the base `player_king_spit` has no sprite curve; whether the warhorse override fills it is not decoded yet). Mapping several donor sprites to reused warhorse frames is allowed ("fewer drawings are possible", SPRITE-STUDIO §1.3), so "brace" and "fire" can show warhorse idle or rear frames while the weapon layer animates. Check this in 3a.
3. **The motion rule constrains (b) and (e).** "Tweening of parts" can only mean whole-pixel offsets stepped at key times. Rotation means drawn frames, one per angle, never resampled pixels. The game rotates arrows and bolts smoothly, so projectiles are the only exception (SPRITE-STUDIO §5).
4. **The weapon layer must follow the body.** Clip Transform curves are decodable from disk (SPRITES §8): `Rider Offset Anchor`, `Passenger` and the feet move per frame (warhorse gallop: 4 bindings). The rig takes them as **numbers from the catalog** (S1), rounded to whole game pixels (1/32 unit), and adds our mount offset. Facing is an X-flip of the whole entity, so one set of frames covers both directions.
5. **Derive-from-game is bounded by "our pixels only".** SPRITE-STUDIO §6 refuses exact or near copies by frame hash. So a game sprite is a **source of measurements**: silhouette box, proportions, outline colour, light direction, colour set and anchor positions. It is never something to trace or edit.
6. **Some colour checks are approximate until the live read.**
   - The recolour key rule (`_RecolorA/B/C`) is undecoded.
   - Binary alpha is not measured yet (SPRITES §9; measurable from disk).
   - Biome ambient colours need the live `mint.ambient` export (S9).
   - So the offline palette critic checks against the **computed colour sets**, and in-game colour is judged later in real light (§5 says which critics are exact now).
7. **The shipped tool runs on our own code** (SPRITE-STUDIO §1.4). Third-party MCP servers and Aseprite are reference or optional, and nothing shipped depends on them. **No game art is ever sent to a cloud API**, whether as reference, as an init image or as a style sample.

## 2. The five routes, judged per problem

### (a) Code-as-art: a sprite spec plus a deterministic renderer
The agent writes a structured document (TOML or JSON, see §4) with a locked palette of named colours, parts made of whole-pixel primitives (rect, line, polygon, ellipse, mirrored pairs, pixel runs), a 1-px outline pass in a named ink colour, shading as explicit pixel bands, and frames that place parts. A renderer in Rust (sharing `kmp-assets` types) rasterizes it with no anti-aliasing, no float positions and no resampling.
- **Why it suits an agent.** An LLM is reliable at structure, counting and consistency, and weak at placing thousands of loose pixels by eye. A spec puts the work where the agent is strong. The same spec renders the same pixels every time, edits are diffs, and a critic's coordinate maps back to a named part.
- **Weapon layer: excellent.** Hard-surface parts are boxes and tubes. Spin is a cycle of drawn variants. Recoil and rack raise are offsets and variant swaps.
- **Body art: workable but weaker.** Organic curves need hand-placed pixel runs. Primitives alone look blocky (the trial's stand-in mount shows this). Bodies need the rig (e) and a reference (c) on top.
- **Risk.** Art made only of primitives looks "programmer art": flat fills, no clusters, no hand-placed highlights. The spec therefore must allow **literal pixel runs and small hand-placed clusters** as first-class parts, not only shapes.

### (b) Direct grid edits through MCP tools
Ops: set pixels, rect, line, flood fill, mirror, outline, palette swap, shift, copy frame, plus onion-aware frame ops.
- **Useful as the finishing layer**: fixing a critic hit ("orphan pixel at (5,5)"), adding a highlight cluster, cleaning a joint.
- **Weak as the whole route.** Pixel-by-pixel calls are slow, edits on a flat grid cannot be shared across frames, and nothing keeps frame 7 consistent with frame 3.
- **Decision: every grid op writes into the spec** as a pixel-run patch on a named part (or as a frame-local patch), so it survives a re-render and is diffable. A flat-PNG editor with no structure behind it is not built.
- "Onion-aware tweening" is redefined under constraint 3 as **in-betweening that proposes whole-pixel offsets and variant picks for the agent to accept**, never interpolated pixels.

### (c) Derive from the game's own sprite (local only)
- The catalog (S1) gives, per donor: canvas, pivot, the per-frame opaque box, the feet row, anchor curves, outline colour, colour set and ramps (dark-to-light steps per hue), and the share of pixels per ramp step.
- Those numbers go into the spec as **targets and limits** ("mount height 30-34 px", "outline = ink from the `steeds-oak&birch` set", "3-step ramps").
- Mint shows the donor side by side and as a ghost under our frame (S4). That view is for comparing, and the AI never draws by copying it.
- The near-copy hash check stays the hard stop.
- **Verdict: required context for both problems, never a pixel source.**

### (d) Image models, then quantize and clean
What Stephen's pipeline does. The GitHub repo `StephenSHorton/pipeline` is current; the local clone `~/projects/ai-asset-pipeline` is at an older commit, `af337f8`, and lacks these files.
- `POST /2d/draw` with `views: "pixel"` draws a four-view sheet (top, side, front, back) on magenta with Qwen-Image 2.1 Turbo. `scripts/flat2d/pixelart.py` then cleans it into true pixel art: magenta key, a shared median-cut palette of about 24 colours, grid detection, one colour per cell, and size agreement across views. `scripts/pixel_views.py` re-runs the clean.
- `scripts/animate.py` makes a motion clip from one character picture plus a skeleton, using LTX-2.3 with a Union-Control IC-LoRA. It writes a sprite strip from every third frame.
- The workbench MCP (`scripts/workbench/`) lets Claude make, measure and fix 3D assets, with a playbook of rules learned on real assets.

First-party evidence of the risk, from `pixelart.py`'s own header: *"The local image model draws 'pixel art' as a soft 1152 px picture: big fake pixels (cells) a dozen screen pixels across, with blurred rims, a few tints inside each flat colour and the magenta ground bleeding into the outline."* When no grid is found, it falls back to a size guess.

The risks for this game:
- **Fake pixels on a non-integer grid**, and mixed cell sizes. Cleaning recovers one grid per picture, but not the game's 32 PPU detail density.
- **Palette drift.** Median cut picks its own colours. Remapping to the game's colour set afterwards flattens ramps and loses the clusters.
- **No fixed canvas or feet point across frames.** The pipeline makes views of a sculpture, not side-on frames that keep a fixed pivot on a donor's canvas and key times. `animate.py` samples a video, so the frame count and timing are the video's, not the donor's.
- **Inconsistency between frames.** Details move, appear and disappear between frames, which is the worst failure for a 12-frame gallop.
- **Invented kit.** The pipeline's README itself notes the model adding a backpack.
- **Practical limits.** It runs on Apple Silicon with MLX (Qwen about 30 GB, LTX about 40 GB at peak), so it does not run on this PC. Qwen-Image 2.1 weights are under the Qwen Research License (research and evaluation only; commercial use needs a licence). LTX output must be disclosed as machine-generated when published. Both conflict with shipping in a mod.
- **Cloud generators** (PixelLab and similar) would need reference images. Sending game sprites to them is ruled out (constraint 7).
- **Verdict:** use it optionally for **concept pictures** of a new silhouette (what a missile rack could look like), which the agent then re-authors as a spec at game scale. Shipped frames never come from it. If a model is ever used for frames, its output goes through the same spec import (pixel runs) and every critic, and the licence must allow shipping.

### (e) Part-based rigs
- A rig is a list of parts. Each part has a set of drawn **variants** (barrel spin A/B/C, rack down/half/up, flash on/off), a parent (the body anchor curve, or another part) and a draw order (behind or in front of the rider, matching the item back/front layers).
- A **sequence** gives, per key time: the variant per part and the whole-pixel offset per part. The renderer composes the frames. Our runtime weapon layer plays the same sequence on the child renderer, from the same file, so **what Mint shows is what the game plays**.
- Weapon sequences:
  - **Chain gun spin-up:** variant cycle A-B-C at rising key rates (for example 8, then 12, then 15 Hz in key times). Muzzle flash on alternating frames, and recoil -1 px on flash frames.
  - **Overheat:** a palette-swap variant (glow ramp from the locked set) plus a vent puff that reuses the pooled `horse_puff` style.
  - **Artillery recoil:** the barrel variant slides -3, -2, -1, 0 px over 4 keys, with the carriage fixed.
  - **Missile rack raise:** 3-4 drawn angle variants (the art rule forbids rotating pixels).
- Bodies can be rigged too (the game's `greed_golem` and `GreedQueen` are part puppets with 8-17 Transform bindings, SPRITES §3.3). A rigged body still needs hand-placed variants for legs, because legs change shape, not only position.
- **Verdict: the core of the weapon layer, and the way to keep any new body consistent.**

## 3. Trial (one run, our own art only)

`tools-dl/mint-exp/exp.py` is gitignored and throwaway, and it uses no game art. It renders a stand-in 64x64 mount from a spec in code (rects plus a 1-px outline, with a 1-px bob on a 4-frame cycle), and a 20x9 chain-gun part with 3 barrel variants, recoil and flash. The gun is placed on the mount's anchor, which follows the bob. It writes 8 frames, a 4x contact sheet, and runs the critics from §5.
- **Deterministic and clean.** The rendered frames have one canvas, binary alpha, and every pixel in the 7-colour palette.
- **The first critic run flagged the clean art:** 12 "outline gaps" per frame on row 63. The feet sit on the canvas's bottom row (pivot (0.5, 0)), so an outside outline cannot exist there. So the critic must learn **the game's conventions from the donor** (does vanilla outline the feet row, and is the bottom row reserved?), not apply a generic rule. With the canvas edge exempted, the clean frames passed with 0 findings.
- **Planted defects, all caught, each with coordinates:**

  | Planted defect | Caught as |
  |---|---|
  | Off-palette colour 1 step from "wood" | off-palette at (30,35) |
  | Half-alpha rim pixel (AA) | partial alpha + off-palette at (17,35) |
  | Feet lifted 1 px | feet row 62 != 63 |
  | Duplicate frame | identical to previous (wasted slot) |
  | Stray pixel | orphan at (5,5) |
  | Whole sprite slid 3 px | jitter, 793 px changed |

- **What the numbers missed:** at 4x the barrel spin (a highlight moving one line per frame) is barely readable, and at 1x it is worse. Every critic passed. Readability of motion needs (1) a **motion-energy** number per part (pixels changed per frame, compared with vanilla loops of the same role), and (2) human judgement in Mint. That is exactly Stephen's validation job.

## 4. Recommended authoring stack

1. **`mint-spec`: the one source document per asset** (TOML, in the pack's source folder, never shipped). It holds:
   - `palette`: named colours, each tagged with its source colour set (catalog-derived, or ours where the game set has no match). Ramps are ordered lists.
   - `parts`: primitives plus literal pixel runs, an outline flag, an outline ink, a mirror flag and variants.
   - `rig`: parents (donor anchor curve by name, or another part), draw order and pivot.
   - `sequences`: per state, key times (from the donor clip for body slots, or ours for the weapon layer), with variant and offset per part per key.
   - `targets`: measured from the donor (canvas, pivot, feet row, height range, ramp depth) and used by the critics.
   - `patches`: grid edits from (b), per part or per frame.
2. **`mint-render` (Rust, in the `kmp-mint` crate):** spec to frame PNGs at 1x, plus the pack output (S8). It is deterministic with integer maths only, and the same code renders previews, packs and critic input. The runtime weapon layer reads the rendered variant PNGs plus the sequence table.
3. **`mint` MCP server**, exposed by the Mint backend so the agent and the app share one state. The ops are listed in the table after this list.
4. **Image models: optional, concept only** (§2d). The pipeline's grid-finding cleaner is worth borrowing as the `import` op's PNG-to-pixel-runs step.
5. **No Aseprite dependency.** Third-party Aseprite MCP servers exist (several drive `aseprite -b --script` with generated Lua) and PixelLab ships a cloud MCP with skeleton animation. They confirm the tool shapes above, but they are reference only (constraint 7). A `.aseprite`/PNG export can stay as a convenience for looking at files elsewhere. It is no longer an authoring path.

The `mint` MCP ops:

| Group | Ops |
|---|---|
| Context | `donor(entity, state)` returns canvas, pivot, key times, anchor curves, measured targets and colour set (numbers, no pixels); `palette(set)` |
| Author | `spec_get`, `spec_patch` (structured edits to parts, variants, sequences), `part_add`, `variant_add`, `sequence_set` |
| Grid finish (b) | `px_set`, `px_rect`, `px_line`, `fill`, `mirror`, `outline`, `shift`, `swap_colour`, `copy_frame`. All write `patches` into the spec |
| In-between | `inbetween(part, from_key, to_key)` proposes whole-pixel offsets and variant picks for the agent to accept, never interpolated pixels |
| See | `render(state, scale)` gives the 1x PNG path plus an integer-upscaled contact sheet; `onion(state, frame)`; `compare(state)` shows ours beside the donor as an image for the local agent only, never committed |
| Check | `critique(state or pack)` returns JSON findings with coordinates and part names (§5) |
| Live (after 1b / S10) | `stage(pack, state, biome, time)`, `shot`, `follow` |
| Hand to Stephen | `submit(state, note)` puts a state on Mint's validation board |

## 5. How the AI sees its work

The order is numbers first, pictures second, the game last. This is the same lesson as the pipeline workbench playbook ("numbers before pictures").

| Stage | What | When available |
|---|---|---|
| Critics | JSON findings per frame (below) | now (needs S1 for donor targets) |
| True-scale render | 1x PNG: the only image the size and readability critics trust | now |
| Contact sheet | All frames of a state, integer upscale (4x-6x; about 5x matches the game at 1080p), with onion strips, the donor beside it, and the key times printed | now |
| Animated preview | At donor key times, in Mint (S3) | with S3 |
| In-game | `kmp-rig shot` (PrintWindow) today. Debug server `mint.follow` / sandbox stage / hot reload later | shot: now (an agent-run rig instance). S9: after 1b. S10/S11: after RC |

Screenshots show the game at about 5x zoom. So the size, outline and readability critics run on the 1x render, and the shot is for light, layering and context.

**Critics.** "Exact now" means it is decidable offline with no live data.

| Critic | Exact now? | Rule |
|---|---|---|
| Canvas and pivot equal the donor's | yes (S1) | hard |
| Binary alpha | yes once alpha is measured from disk; until then a warning | hard |
| Palette in the locked set | yes against computed sets. In-game colour needs the recolour key and ambient (live) | warning, a lock while authoring |
| Feet row and anchor alignment | yes (donor feet row; anchor curves from clips) | hard for body slots |
| Orphan pixels, outline gaps | yes, but **conventions come from the donor** (trial: the feet-row edge) | warning |
| Identical consecutive frames | yes | warning |
| Jitter: whole-sprite moves not explained by the rig, per part | yes (the rig says what may move) | warning |
| Motion energy per part, compared with vanilla loops of the same role | yes (needs the catalog) | info, flags "too subtle" spins |
| Silhouette at 1x: filled-area ratio, opaque box against donor targets, thin-feature count (1-px lines that vanish) | yes | info |
| Near-copy of a game frame | yes (frame hashes, S6) | hard |
| Recolour (coat of arms) works on our art | **no**, blocked on the 3a live read | blocked |
| Light: reads under each biome's ambient | approximate offline (multiply by exported ambient after S9); real in-game after S10 | Stephen's eye |

**Stephen's validation board in Mint** (the human part, first and foremost):
- One row per state of the steed: idle, walk, gallop, eat, rear, brace, fire, spin-up, overheat, reload, rack raise.
- Each row shows true scale, game zoom, game timing, the vanilla steed beside it, and the critic summary.
- Approve, or reject with a note, per state. A note becomes the agent's next task. Approvals are stored in the spec, so a re-render that changes an approved state clears the approval.
- After S9/S10 the same row gains "in game" (per biome, day and night) through the live pane.

## 6. The agent's loop (per state)

1. `donor` gives the targets and key times. Writing the spec at the target size comes first.
2. `render` plus `critique` until no hard findings remain. Fix with `spec_patch` or grid ops.
3. Look at the contact sheet once, for silhouette and motion. Check the motion-energy numbers against vanilla.
4. `submit` to Stephen's board. Wait for his approve or note.
5. After approval: pack export (S8), then later the in-game check through the rig, as CLAUDE.md requires before a visual change is done.

Like the pipeline playbook: one state, then critique, then the next. Never batch a whole steed before the first state is approved.

## 7. Order of work for the three steeds

- **Weapon layer first.** Chain gun (spin A/B/C, flash, recoil, overheat variant), artillery (barrel slide, smoke puff), missile rack (3-4 raise variants, launch flash), all on the reused vanilla warhorse body. This proves spec, rig, critics and the board on hard-surface art, where code-as-art is strongest.
- **Projectiles and impacts:** bullet (8x4 class like `arrow`), shell, missile (4-frame exhaust loop riding a `fire_arrow`-style clone), impacts on 4-frame donors. Small, so they are good early critic tests.
- **A new body last, and only if wanted.** It needs a 62-drawing frame budget, the body rig, donor measurements and the most validation.

## 8. Changes this implies for SPRITE-STUDIO §4 (proposed, not applied)

- **S5 (frame-budget sheets).** Instead of an empty sheet for a human, it generates the **spec skeleton**: one sequence per state with donor key times, canvas, pivot, anchor curves and measured targets.
- **S6 (art checks).** Add the critics in §5 (conventions measured from the donor, jitter per rig part, motion energy, silhouette at 1x) with JSON output for the agent. It stays the pack validator.
- **S7 (composer).** Drop the human pixel editor and the Aseprite round trip as authoring paths. Replace them with `mint-spec` + `mint-render` + the `mint` MCP ops, and the **validation board** as the human-facing view. Grid ops remain, but as agent tools that write into the spec.
- **S12 (overlay-layer sequencer).** Now decided. It plays `mint-spec` sequences, the same data Mint renders.

## 9. Open questions

1. **Body reuse.** Ship the first steeds on the vanilla warhorse body (recoloured at runtime) with only the weapon layer drawn by the AI? (Recommended.)
2. **Concept pictures from `pipeline`.** Is it fine to use them as concept-only input, given the Qwen research licence and Mac-only running? Or skip image models entirely?
3. **Spec location.** Keep `mint-spec` sources in the repo under `packs/<id>/src/` (our own art, so committable), with rendered PNGs built on export?

## Sources

- `docs/design/SPRITE-STUDIO.md`, `research/SPRITES.md`, `docs/design/ECOSYSTEM.md`, `docs/design/ideas/STEEDS.md`, `CLAUDE.md` (this repo).
- `StephenSHorton/pipeline` (GitHub, current): README, `scripts/flat2d/pixelart.py` header, `scripts/pixel_views.py`, `scripts/workbench/playbook.md`. The local clone `~/projects/ai-asset-pipeline` at `af337f8` is older and lacks the pixel-art cleaner.
- Third-party tools, from search listings only (READMEs not verified): [pixellab-mcp](https://npmjs.com/package/pixellab-mcp) (cloud API; skeleton estimation and skeleton/text animation tools), [diivi/aseprite-mcp](https://github.com/diivi/aseprite-mcp), [rkdfx/aseprite-mcp](https://github.com/rkdfx/aseprite-mcp), [ext-sakamoro/AsepriteMCP](https://mcpservers.org/servers/ext-sakamoro/AsepriteMCP) (Aseprite batch mode with generated Lua).
- Trial: `tools-dl/mint-exp/exp.py` (gitignored, throwaway).
