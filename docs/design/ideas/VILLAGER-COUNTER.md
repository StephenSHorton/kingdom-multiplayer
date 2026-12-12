# Villager counter: look (Stephen, 2026-12-11)

- **No words.** Each row or cell is a small sprite of the unit being counted, followed by its number.
- **Icons:** the game's own sprite for that type (archer, builder, farmer, knight, pikeman, vagrant, peasant, etc.), shown small at an integer scale and taken from the game at runtime (never shipped). If a type needs a custom icon, Claude authors it through Mint and it follows the pixel-art rule.
- **Numbers:** pixel-art digits. Use the game's own digit glyphs if it has them (coin counters, day counter), otherwise a pixel digit font we author. Integer scale, point filtered, palette colours, and no text labels anywhere.
- Follows CLAUDE.md: no transparency blending (dither or palette darken if dimmed), no smooth UI.
- **Shown on Tab (Stephen, 2026-12-12):** hidden until Tab is pressed, then gone again after a few seconds (`show_seconds`, default 5; 0 = always on). Pressing Tab while it is up starts the seconds over. It appears and goes in one frame, no fade. The game's own Tab binding is a leftover "Debug" action (Rewired action 10) that no game code reads.
- **Data:** the host reads the Kingdom collections and sends the counts to clients (`research/ECO-CONTENT.md` §6). Per-player and solo views come from the same data.
