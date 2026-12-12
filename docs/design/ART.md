# Art measurements

The rules are in `CLAUDE.md`. This file records what was measured in the game.

## Loading screen (`Loader`, `LoaderPlayer`)
- The two riders stand at local x +1 (player 1) and -1 (player 2), y -0.5. That is 64 sprite
  pixels apart, so one sprite pixel is 1/32 unit.
- In a 960x540 window one sprite pixel is 3 screen pixels, for the game's riders and the added
  ones alike (all edges of three riders fall on one 3-pixel grid, capture of 2026-12-11).
- The mod's extra riders are clones of the game's second rider, at whole sprite pixels from the
  pair's centre (`riders.rs`, `layout`): one row for three, two rows from four.
