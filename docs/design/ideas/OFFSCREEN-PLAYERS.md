# Mod idea: off-screen player markers (Stephen, 2026-12-11)

**Status (2026-12-12): built** as the `offscreen` mod (`crates/kmp-loader/src/offscreen.rs`); proof and open items in STATUS.md "Off-screen player markers".

At the left and right screen edges, show a small image of each player who is off screen on that side, and maybe how far away they are.

## Keep it uncluttered (Stephen's rule)
- **When markers show:** only for players who are off screen. Nothing when everyone is in view.
- **How they look:** a small pixel portrait of that player's monarch and skin, or the steed as the player rides it, hugging the edge. At rest the marker is dimmed without any transparency: either drawn in a darker recolour taken from the game's palette, or covered with a 50% ordered (checkerboard) dither on whole game pixels, so no colour blends off the palette. Every pixel is fully opaque or fully clear (no alpha, fades or glow). Pixel art at the game's own pixel scale, point-filtered and snapped to the pixel grid (CLAUDE.md).
- **How they're placed:** stacked by distance. The nearest sits at the edge and farther ones sit a few whole pixels inward and use a smaller portrait drawn at the same pixel scale (never a downscaled sprite, which would mix pixel sizes). Markers within a short distance of each other merge into one group with a count.
- **Distance:** a short hint such as "40 m" in the game's pixel font, or an arrow whose length steps in whole pixels. One or the other, never both. Hidden entirely within a near threshold.
- **Settings:** off/on, distance text on/off, and the rest look (`dim = "palette" | "dither" | "none"`), in `kmp.toml`.

## Tech notes
- The positions already exist: every client knows every monarch's x through the N-player relay (`nplayer.rs` puppets).
- It needs the ecosystem's UI overlay primitive (`docs/design/ECOSYSTEM.md`) and the player's skin or steed sprite for the portrait.
- It is a client-side presentation mod only, with no sync impact. It depends on the multiplayer mod's player list.
- It's a good early mod on the ecosystem API: small, and it proves the overlay and sprite reading. Pair it with the villager counter.
