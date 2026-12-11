# Stephen's decisions, 2026-12-11

Stephen said "go with your recommendations" for all 25 questions. These answers override the open questions in AUGMENTS.md §7, DIFFICULTY.md, DIFFICULTY-SIM.md and SPRITE-STUDIO.md.

## Coinfall (the card mode)
1. **Name:** Coinfall. A card is a "writ". "Augment" is an internal word only.
2. **Toggle:** opt-in per campaign.
3. **Kingdom pick in co-op:** coin vote, with a rotating tie-break.
4. **Crown-loss cancel:** a Crown writ may soften the any-crown-loss rule, at most one per run, never in the launch set.
5. **Islands:** writs carry for the whole reign.
6. **Sidecar location:** `%LOCALAPPDATA%/kingdom-multiplayer/`, not the Steam-cloud save directory.

## Difficulty (the director)
7. **Base step:** Dusk starts at the game's Very Hard dials.
8. **Rubber band:** answers 50-75% of a lucky build's extra power, rising by step.
9. **Ladder:** the fixed six-step ladder for now, with no stackable hardships.
10. **Unlocks:** each step unlocks by clearing island 3 on the step below. The reward is cosmetic only.
11. **Both-sides Surges:** stay at Hollow Moon.
12. **Greed knights and archers:** scale with player count at the boss rate, 0.15.
13. **Surge spikiness:** bank spend 0.25 for the first playtests.
14. **Late waves:** keep the current size (up to 160 live enemies) and watch long runs. The lever is moving credits into elites.
15. **Last Light:** stays brutal (a normal crew loses around night 25). It is for strong crews.
16. **Stealers:** held at x1.0 inside the director's product. Never doubled by Very Hard.

## Later additions
17. **Role writs:** per-player Role writs come later, after co-op playtests of the launch set.
18. **Writ Stone:** a walk-up Writ Stone monument comes later. The dawn overlay stays as the fallback.

## Mint (the sprite tool)
19. **First steeds:** keep the vanilla warhorse body, recoloured at runtime. Claude draws the weapon layers, projectiles and effects only.
20. **Image models:** none (`pipeline`) for the first steeds.
21. **Change requests:** post as Hearth card comments, one card per asset, in the Horton Software org.
22. **Spec sources:** in the repo under `packs/<id>/src/`. Rendered PNGs are not committed.
23. **Game frames:** agents may view the game's own frames as images (to Claude only), never sent to image generators and never committed.
24. **Weapon-layer recolour:** off on our material copy until step 3a decodes the colour-key rule.
25. **Chain-gun bullets:** spawn on the fire sequence's emit keys. `pack_export` refuses a mismatched `fire_rate`.

## Earlier the same day
- Every player gets their own steed. Only the host has the dog.
- Users never hand-draw art: AI authors, humans validate.
- Extra steed states use our own weapon layer. Mint's UI may be Tauri + Astryx.
