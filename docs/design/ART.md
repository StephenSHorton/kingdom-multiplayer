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
