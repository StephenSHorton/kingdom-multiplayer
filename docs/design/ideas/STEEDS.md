# Steed ideas (Stephen, 2026-12-11)

All of these are pixel art in the game's style (see `CLAUDE.md`). Each one also counts toward the difficulty power budget (`docs/design/DIFFICULTY.md`), so the threat scales with it.

## 1. Chain-gun steed
Dual chain guns mounted on the horse. Rapid short-range fire at nearby Greed.
- Likely built by cloning the archer arrow / projectile path, at a high fire rate with low damage per shot.
- Spin-up and overheat keep it from erasing waves.

## 2. Artillery steed
A long-range artillery piece on the horse. A slow arcing shell lobbed far ahead, with splash damage on landing.
- The base for this is the game's catapult / bomb / ballista behaviour (see `research/ECO-CONTENT.md`).
- Needs a stop-and-brace: the steed halts to fire, so mobility is the trade-off.

## 3. Ballistic-missile steed
A missile rack on the horse. Very long range: it can hit a Greed portal or a wave before it reaches the walls.
- A big hit with a long cooldown.
- A telegraphed launch and a visible arc.
- Needs a new projectile: launch frames, a smoke trail and an impact as pixel-art frame animation.

## Shared work
- A steed content pack: clone an existing steed prefab and swap the sprites.
- A mounted-weapon behaviour component: firing, cooldown and targeting.
- Projectile and impact effects in pixel art.
- Co-op sync: host-authoritative damage, with firing relayed to every client.
- Balance against Greed scaling.
