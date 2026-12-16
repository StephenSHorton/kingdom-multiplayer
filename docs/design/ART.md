# Art measurements

The rules are in `CLAUDE.md`. This file records what was measured in the game.

## Loading screen (`Loader`, `LoaderPlayer`)
- The two riders stand at local x +1 (player 1) and -1 (player 2), y -0.5. That is 64 sprite
  pixels apart, so one sprite pixel is 1/32 unit.
- In a 960x540 window one sprite pixel is 3 screen pixels, for the game's riders and the added
  ones alike (all edges of three riders fall on one 3-pixel grid, capture of 2026-12-11).
- The mod's extra riders are clones of the game's second rider, at whole sprite pixels from the
  pair's centre (`riders.rs`, `layout`): one row for three, two rows from four.

## In-game HUD (villager counter, core overlay; 2026-12-12, build 27314101)
- Measured in a 960x540 rig window: one game pixel is **1 screen pixel** for the world (main
  camera `CameraMarshaller.GetCamera(0)`, pixel height / (2 x ortho) / 32 ppu = 1), for the
  coin purse (`coinbag_open`, 32 ppu on the `InterfaceCamera`) and for the `InterfaceCamera`
  itself (960x540 render texture, ortho 8.4375, so 32 px per unit). The loading screen above is
  a different camera (3 px).
- The overlay (`overlay.rs`) parents its sprites to the `InterfaceCamera` at the purse's depth,
  layer, sorting layer/order and material (`Pow-Unlit`), so it is drawn like the purse. Every
  position is a whole number of game pixels from a screen corner; the scale is recomputed when
  the window, camera size or ortho changes, and the overlay stays at an integer scale.
- Icons: the game's own unit sprites, read at runtime from the character prefabs in
  `Holder.charactersList` (tags `Archer`, `Worker`, `Farmer`, `Knight`, `Squire`, `Pikeman`,
  `JavelinThrower`, `Beggar`, `Peasant`; other kinds fall back to a live object of the class).
  Each sprite is cropped to its opaque texels (a sub-rect of the game's own atlas, so the same
  texture, point filtered, no copy of the art) and drawn at the sprite's own 32 ppu: 1:1. Crops
  seen: archer 13x22, builder 16x19, farmer 13x22, vagrant 8x18, peasant 7x18.
- Idle frames (2026-12-12): the knight and squire prefabs carry `slash_2` and the pikeman prefab
  `defence_16` (pike levelled, 51x20), so those kinds and the javelin thrower use the first frame
  of their base stand clip instead: `knight_idle_0`, `squire_idle_0`, `pikeman_idle_0`,
  `Javeliner_Male_Idle_Defend_Up_Egypt_0` (clip keys read from the asset census). They are found
  by name among the loaded sprites (one scan, 42310 sprites, 31 ms; the `SpriteAtlas` lookup is
  stripped); `squire_idle_0` exists twice and the smaller crop (the base squire) wins.
- Height cap: every icon is at most **25 game pixels** tall (the knight's idle frame, the tallest
  standing body), keeping its bottom rows. The pike (idle frame 50 tall) and the raised javelin
  (33) are cut above the head, so the row is a line of standing units on one bottom line. Live
  crops (alpha >= 0.5): knight 14x24, squire 10x21, pikeman 11x25, javelin thrower 18x25.
- Digits: the game font (`Fonts/Kingdom`, dynamic, size 16) has 0-9, but
  `Font.GetCharacterInfo` and `Font.RequestCharactersInTexture` are stripped from this build,
  so its glyphs cannot be read without uGUI. The counter uses its **own 3x5 pixel digits with a
  1-pixel outline** (5x7 cell, 4 px advance, outlines shared between digits), built in a 50x7
  point-filtered RGBA32 texture without mipmaps. Colours are the game's own
  `InterfaceOverlay.textGlow` (1.0, 0.847, 0.449) fill and `textDark` (0.255, 0.176, 0.169)
  outline, fully opaque. Each number sits on its icon's bottom line, 1 px after the icon.
- Layout: one strip from the top-right corner (configurable), 4 px margin, 4 px between cells;
  it wraps at half the screen width, or earlier so it never reaches a coin purse in its half of
  the screen (purse at x 752-784, y 8-56 in a 960x540 co-op host window: rows of at most 168 px).
  No panel.
- Checked 1:1 and at 8-10x nearest-neighbour against the game's own sprites in rig shots
  (run-1797059507 solo, run-1797060349 host): no smoothing, every icon and digit edge on the
  1-px grid.

## Off-screen player markers (`offscreen.rs`; 2026-12-12, build 27314101)
- Portraits are the game's own drawing of each monarch: its live sprite renderers drawn with their own materials into a 96x128 render texture at **32 texels per world unit** (one texel = one game pixel = one screen pixel at 960x540), point filtered, alpha cut at 0.5. Monarch sprites: 64x64 frames, 32 ppu, on one 2048x2048 point-filtered atlas; crown `crowns_1`/`crowns_2` 6x6, about 1.28 units above the steed root.
- Crop: around the crown's opaque box (head + crown), 14x14 for the nearest tier and 9x9 for farther tiers, both at the same pixel scale (a smaller window on the same pixels, never a scaled sprite). Facing inward.
- Dim: `palette` maps every colour to the picture's own colour nearest to half its brightness (no new colours); `dither` is a 50% checkerboard of the picture's darkest colour on whole pixels; no alpha anywhere.
- Placement: 2 px from the screen edge; farther tiers step inward by the widest portrait + 3 px; count digits 1 px above the portrait, distance digits (the counter's 3x5 digits, game text colours) or the stepped arrow (outline + fill, 2 px + 2 per 20 units, max 16 px) under it.
- Checked 1:1 and at 6x nearest in run-1797075796 (`shot-i0/i1/i2-1797075942.bmp`, `-1797075978`, `-1797075994`): all edges on the 1-px grid next to the game's sprites.
## Steed recolour (content mod 3c; 2026-12-12, build 27314101)
- The warhorse body (`player_warhorse_idle_0`, 47x36 rect at 32 ppu) is drawn at **1 screen
  pixel per game pixel** in a 960x540 rig window, like the rest of the world. A content steed is
  a clone of the vanilla prefab, so it keeps the same sprite, material (`Pow-Recolor`, shader
  `Custom/PowerSprite2`, `PIXELSNAP_ON`) and point filtering. No texture of ours is drawn.
- The recolour is the game's own: `Steed.maneColor` -> channel A (caparison), `coatColor` ->
  channel B (coat, legs, tail, mane), `coatColor2` -> channel C (nothing visible on the
  warhorse). The shader multiplies a grey key texel by the channel colour and the biome light
  (white key x pure green gave (5, 198, 11) on screen, #aaaaaa key (5, 135, 11)). Details and
  the measured run in research/STEED-PREFABS.md section 9.
- Palette rule for packs: take `[look]` colours from the game's own steed colours (the list in
  STEED-PREFABS §9). The example grey warhorse uses the regular horse's coat #979cab and the
  Norselands reindeer's mane #a11717, with the coat-of-arms override off.
- Checked 1:1 and at 3-4x nearest-neighbour in rig shots (run-1797068962): the recoloured
  warhorse keeps hard pixel edges and the game's shading steps; the armour and head keep the
  vanilla colours.

## Weapon layer on a steed (content `layer.rs`; 2026-12-12, build 27314101)
- Rules and palette for generated art: `docs/design/STYLE-BIBLE.md` (ramps read with `content.sprite_colors`, recorded in `tools/art/palette.toml`).
- **Anchor:** the steed's `riderAnchor` ("Rider Offset Anchor") sits at local (0, 0), the steed's feet. The layer is a child of it, so it rides the gallop's anchor curve; the art carries its own height (the chain gun stands 16 px up on the withers).
- **Layering is by z, not sorting order.** Every steed renderer is on sorting layer 0, order 0, queue 3000, and `Custom/PowerSprite2` depth-tests: body z 1.001, King rider 1.000, Crown 0.999, RecoverEffect 0.998, Glow 1.009, back hammer 1.011. `front_rider` puts our world z one step (0.001) below the lowest rider z; `behind_rider` halfway between body and rider. Sorting order +1 alone left the layer hidden behind the rider (seen live).
- **Material:** the steed's own `Pow-Diffuse` (used by the hoof puff): lit by the biome and time of day, not recoloured, not emissive. The rider's `Pow-Emissive-Recolor` tinted our texels and is not used.
- **Facing:** the steed turns by root scale x = -1 (flipX stays false), so the child mirrors with it; seen facing left in run-1797089453.
- **Camera at the Greece camp:** 96 screen px per unit in the 960x540 window = **3 screen px per game px** (`offscreen.markers.view` half width 5 units). The HUD figure above (1 px) is another camera state; both scale our world texels with the game's.
- Checked at 1:1 and 3x-4x nearest on the final 32x32 sheet: run-1797089453 (day 19 11 h rest and fire key 0, both facings) and run-1797090811 (day 18 20 h: rest, fire key 2, overheat keys 0 and 1, spin_up key 1, held with `content.layer`). Hard pixel edges, same pixel size as the warhorse armour and the King, colours inside the measured ramps. The camp scene stays bright at 20-21 h, so those shots do not show the light change; the gallop shots of run-1797089057 (old 32x36 sheet nudged to the same place, darker stretch east of the camp) show the layer darkening with the scene like the horse.

## Chain-gun rounds and impacts (content `gun.rs`; 2026-12-12, build 27314101)
- **Material:** `Pow-Emissive`, the material of the game's own lit projectile (`GreedProjectile`), on rounds and impacts only. With `Pow-Diffuse` a tracer at night was nearly black-yellow (hottest texel (103, 94, 7) on screen); with `Pow-Emissive` it reads (218, 201, 16). The gun itself stays `Pow-Diffuse`.
- **Motion:** the game rotates its arrows; our 8x4 round is mirrored by `flipX` and never rotated, and the aim is held to a slope of 1 in 2. Impacts sit on whole game pixels.
- Checked at 1:1 and 3x nearest: run-1797100457 (evening, facing right, at a Greed knight and a breeder) and run-1797102321 (facing left, impact sparks on the stone wall; night among greed).
## Draft screen (Coinfall, `coinfall/ui.rs`; 2026-12-12, build 27314101)
- **Where:** a twin of the game's `Interface Overlay Canvas` (screen space, pixel perfect, 480x270 units in a 960x540 window, scale 2), the canvas of the day banner and the notification popup; same scale, reference pixels and sorting. Ours is separate because the game deactivates its canvas whenever it has nothing to show. While it is off, its `Canvas.scaleFactor` reads 1 and its reference pixels 100 (`CanvasScaler` resets them), so never copy those: the scale is computed from the scaler's own settings and rounded down to a whole number (`ui.rs` `scaler_scale`, `whole_canvas`). A draft opened with the game's canvas off was drawn at half size in the corner before that (run-1797108728). One canvas unit is one interface pixel = **2 screen px** in the rig window, the size of the game's own popup and fonts there. The world and the HUD counter above follow the camera instead: 3 px at the Greece camp, 1 px zoomed out. So a Banner sprite on a card is smaller than the same unit standing behind it at the camp; Stephen to judge (side by side at 1:1: `art-review/coinfall/pixel-size-game-banner-left-draft-right-1x.png`).
- **Parts, all the game's, read at runtime:** the popup's nine-slice `menu_panel_background` (41x29, borders 11/10/10/8) for cards and action buttons; the `KingdomMenu` font at the popup's two sizes, 14 and 8; unit sprites cut to their pixels for the Banners (archer, farmer, builder, vagrant, knight, the monarch's own steed), `crown_loading_0` for draft-rule writs, `coin_spin_0` for the hold. One texel per canvas unit, no art of ours.
- **Colours:** `InterfaceOverlay.textGlow`, the popup's white, coin brass #cba24c, gem red #f95e39 (`gem_spin_0`'s commonest step), iron #747f8c for the small print.
- **Layout:** cards 116x130 (narrower for a fifth), 4 apart, actions 24 tall under them; whole units only. The choice stands 4 units higher; coins appear one by one. No fade, tween, glow or scaling.
- Checked at 1:1 and 3x nearest against the scene behind it (run-1797099188, run-1797099914, run-1797103995): every edge on the 2 px grid. Longest texts in the pool fit (Royal Stable, Siegebreaker's Charter).

## Draft badge (Coinfall minimize, `coinfall/ui.rs` `badge`; 2026-12-13, build 27314101)
- **Where:** the draft screen's twin canvas (same scale, 2 screen px per unit in the rig window), top-left corner, 4 units in. Nothing of the game's sits there in play: the day banner is top centre, the coin bag top right, the off-screen markers in the bottom corners, the villager counter in the middle.
- **Parts, all the game's:** the popup's nine-slice `menu_panel_background`, `crown_loading_0` cut to its pixels (the same crown as the draft-rule writs' picture; the coin `coin_spin_0` stands in if the crown is ever taller than 14 units), the `KingdomMenu` font at the popup's small size 8: the number in the popup's white, the controls (`E/R3`) in `textGlow` gold. 64x26 units with two waiting.
- **Motion:** none; it appears and goes in whole frames.
- Checked at 1:1 and 4x nearest (run-1797202933 `minimized`, `greed-minimized`, `minimized-badge-4x` in `art-review/coinfall-minimize/`; also run-1797202584): every edge on the 2 px grid, text crisp, in the Greece camp and in the forest outside the walls.

## Mod manager (core `manager.rs`; 2026-12-13, build 27314101)
- **Where:** the game's own `Menu` canvas, the same one as its title and pause menu (`Safe Area Overlay`, 402x236 units in a 960x540 window, 2 screen px per unit). The **Mods** entry is a clone of the game's Options button placed in the game's own column (`Main Buttons/Buttons`, a `VerticalLayoutGroup`), so the game's layout places it. The column grows by one button (22 units + 1.5 spacing); its pivot is its middle, so we move it up by half of that (11.75 units) and its bottom stays where the game had it, clear of the difficulty line.
- **Parts, all the game's, read at runtime:** the stone button `menu_button_stone_normal` (nine-slice) with its `Animator` states (normal, selected, disabled), the `KingdomMenu` font at the menu's size 8, the label colour the game gives its buttons (dark ink); the screen's panel is a nine-slice frame of the game's own, drawn at its own pixels-per-unit: `menu_panel_background`, the panel of the game's notification popup, the same frame as the game's own dialogs over this menu (the mods-mismatch dialog in C2) and the Draft screen's cards (run-1797187265: `manager.screen.panel`). The code looks for the menu's `menu_userpanel_bottom` first; that lookup did not hit in this build, so the popup panel is what players see. Rows are clones of the same stone button widened along the nine-slice; a row that cannot be pressed (the director with Coinfall on, every row in co-op) is set non-interactable and shows the game's own disabled look. Title, description and status lines use `InterfaceOverlay.textGlow`.
- **Text:** upper case like the rest of the menu; nothing drawn by us.
- **Layout:** whole units: 10 margin, rows 22 tall and 2 apart, up to 5 rows a column, two columns 4 apart, Back under them centred, then one description line (the selected row's) and the status line. No fade, tween or scale; the game's button animations play as in its menu.
- Checked at 1:1 and 3x nearest (run-1797185839 `screen-a`, run-1797186180 `A1`-`A4`, run-1797186443 `B1`-`B5`, run-1797186558 `C1`/`C2`): every edge on the 2 px grid, text crisp, no smoothing; the game's own mods-mismatch popup over our screen (C2) uses the same panel look.

## Royal Angler (Coinfall, `coinfall/fishing.rs`; 2026-12-15, build 27314101)
- **Where:** seven sprites per angler, children of the steed, 32 px a unit, whole-pixel positions. One of our pixels is one world pixel at every zoom (3 screen px at the Greece camp, 1 zoomed out).
- **Light:** `Pow-Diffuse` through `layer::dress`, like the weapon layer. The rod and the water parts darken with the scene by night and in fog; nothing glows.
- **Depth:** the rod just before the rider; line, bobber, rings, shadow and catch at world z -2, where the game puts a coin that falls into the water, so they lie before the bank and the steed.
- **Water:** the bank ends at world y 0.31, the bobber's waterline is at 0. The hand is 8 px ahead of and 34 px above the rider's anchor; the cast reaches 34 px further.
- **Motion:** rod 10 Hz, splash 10 Hz, bobber and shadow 4 Hz, rings 6 Hz, the catch's arc in 5 steps at 15 Hz.
- **Colours:** ramps `water`, `weed` and `float` read from the game (run-1797374977), the rest already in `palette.toml`.
- Checked at 1:1 and 3x nearest by day, in fog and by night (run-1797376405, run-1797377024); sheet `art-review/royal-angler.png`.

## Gold cards in the world (Coinfall, `coinfall/gold.rs`; 2026-12-15, build 27314101)
- **Where:** one sprite a thing, not a child of anything, 32 px a unit, on whole pixels, its foot on the line the hooves stand on (world y 0.88).
- **Light:** the local steed's `Pow-Diffuse`, as above: darker by night, red under a red sky, mirrored in the water.
- **Depth:** 0.1 in front of this player's own steed (each player's steed stands a little nearer than the last: 1.001 and 0.976). Behind them (first try) towers, bushes and horses hid everything. The game's grass is nearer still and covers the lowest one or two rows, so nothing is drawn lying flat: the X is two laths stuck in the turf, the pit a heap seen from the side.
- **Sizes:** flag 14x25, X 13x10, pit 17x7, tree 3x4 to 19x18, "!" 5x10.
- **Motion:** flag 5 Hz, the burst of a pit 5 drawings at 10 Hz, a glint over a tree's coins every 2.4 s, "!" one pixel up and down every 0.3 s.
- **Colours:** `wood`, `brass`, `rag_rust`, `rag_cloth`, `rag_grey`, `weed`. The tree's crown uses the two darker greens; bright `weed` only on its upper edge and the sprout.
- Checked at 1:1 and 3x nearest by day, at dusk and by night (run-1797380591; the "!" and the pit in their final place: run-1797381632); sheet `art-review/gold-cards.png`.
