# kingdom-multiplayer: agent rules

Start with `STATUS.md`: decisions, milestone state, open issues and hard rules (cargo only via `tools/build.ps1`, game launches only via `kmp-rig`, never push). Design docs are in `docs/design/`.

## Art: everything we add follows the game's pixel-art style
This applies to every mod: UI, overlays, markers, cards, icons, new steeds, enemies, critters, effects and text.
- **Pixel scale:** draw at the game's own pixel scale (its sprite pixels-per-unit and camera zoom). Measure it from the game's sprites and record it in `docs/design/ART.md`. Never mix pixel sizes: one of our pixels equals one game pixel on screen.
- **Filtering and snapping:** point filtering only, no bilinear smoothing, no mipmaps on sprites. Integer scaling only, positions snapped to the pixel grid.
- **No smooth-UI looks:** no anti-aliased vector shapes, soft gradients, blur, drop shadows, rounded modern panels or system fonts. Use the game's own pixel font or a matching pixel font, at integer sizes.
- **Palette:** take colours from the game's palette and biome lighting, so our sprites sit naturally in each biome's light. No neon or off-palette colours unless the game itself uses them.
- **Motion:** frame-by-frame sprite animation at the game's frame rates, in the spirit of its existing animations. No tweened squash or smooth rotation that the game itself doesn't do.
- **Reuse first:** prefer reusing or recolouring the game's own UI elements and sprite parts at runtime over drawing new ones. Never ship the game's art files in this repo, because they are extracted at runtime.
- **Placeholders:** placeholder art must still be pixel art at the right scale, even when it's plain.
- **Before a visual change is done:** capture an in-game screenshot through the rig (`kmp-rig shot`) and check it at 1:1 next to the game's own sprites.
