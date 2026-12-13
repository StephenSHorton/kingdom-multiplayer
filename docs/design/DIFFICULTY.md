# DIFFICULTY: threat scaling for the draft mode

Status: design, 2026-12-11. Nothing here is built. It answers [AUGMENTS-REQUIREMENTS.md](AUGMENTS-REQUIREMENTS.md). Two candidate models were compared. This doc takes the **Threat Director** model as its base and adds the best parts of the **tiers-first / printed-threat** model (§1).

Inputs:
- research/DIFF-LEVERS.md, DIFF-THEORY.md, AUG-MECHANICS.md, AUG-HOOKS.md, ECO-CONTENT.md, ECO-API.md;
- [RULES.md](RULES.md) §4, [ECOSYSTEM.md](ECOSYSTEM.md);
- [ideas/STEEDS.md](ideas/STEEDS.md), which says steeds count toward the power budget defined here.

**This doc is the single owner of threat for the draft mode.** [AUGMENTS.md](AUGMENTS.md) (Coinfall, the draft design) has no difficulty maths of its own: each writ's Greed's Tithe is its `power_weight` here (§3.4), its Greedmarks are director events (§4.1), and its difficulty steps are this doc's tiers (§6). Where the two docs disagree on threat, this one wins.

**Every number in this doc is a provisional config default.** The wave and stat values come from REF-ASSET data for build 2.4.3. They must be re-read for 27314101 (DIFF-LEVERS §8.1) and then refit from telemetry (§9). The loss-rate targets are guesses and are put to Stephen in AUGMENTS §7 Q7.

Player-facing names are our own. AUG-MECHANICS §11 lists what must not be copied; DIFF-THEORY's source games add Heat, Pact, Ascension, Stakes and Curse to the avoid list. "Augment" is an internal word only. The player-facing word for a card is **writ** (AUGMENTS); the mode's name is open (AUGMENTS §7 Q1).

---

## Plain English (for Stephen)

**What you feel.** Greed gets harder on a schedule that never stops rising. Every card you take makes you stronger, and Greed answers part of that, but never all of it, so every pick is still a net gain. A crew that drafts and builds well keeps up, just barely. A crew that coasts falls behind and loses. A lucky build that rolls over everything gets pushed back: Greed sends more and tougher enemies, and more of the enemy kinds that beat that build.

**Nothing is hidden.**
- Each writ shows on its face how much threat it adds: its Tithe, as pips.
- Every dawn a banner at the castle shows tonight's threat (1 to 5 pips), the side Greed comes from, and a silhouette of any enemy kind you have not met yet.
- Elite enemies are recoloured from the game's palette, so you can tell them apart at a glance.

**Quality before quantity.** Extra threat buys new enemy kinds and elites first, and only then more bodies. That is what keeps it hard without turning nights into floods. The new kinds are aimed at builds:
- Sappers punish turtling behind walls.
- Shieldbearers punish all-archer builds.
- Hookflyers go after tower archers.
- Pilferers hit coin-heavy economies (dropped coins and the purses of units on the wall line, never a crown).

**Rhythm.** Quiet nights bank threat, and warned **Surge** nights spend it. After a bad night (a lost wall, a dropped crown) the next night is quieter, so you get breathing room. The saved threat comes back on a warned night later, so Greed never forgets it.

**Tiers.** Six steps, from **Dusk** up to **Last Light**. Dusk already starts at the game's Very Hard values. Each step up adds exactly one new rule: a steeper curve, better elites, a leaner economy, new enemy behaviour, then an endgame step. You unlock the next step by clearing island 3 on the one below it. Two steps also tighten the draft: Blackwater (dearer rerolls, smaller skip pay, more Greedmark offers) and Last Light (no pity, no skip pay).

**Player count.** More players mean bigger waves. One headcount curve, `e_N`, sets both how much more power Greed expects from a bigger crew and how much more threat it sends, so the two cancel and every crew size feels the same pressure. The `rules.rs` factor you already have still decides how many vanilla bodies spawn; together with the Very Hard dials that vanilla body count is capped at ×3.0. Threat the cap removes goes back to the director, which spends it on new kinds and elites first. The director's own extra enemies are limited only by the live-Greed cap (160), so late waves still get big (AUGMENTS §7 Q16).

**What needs the content pipeline.** The first versions of every new kind are "modified vanilla Greed": the same sprites, changed numbers and behaviour, and a palette recolour. That needs no new art and no content packs. Kinds with their own look come later, through the ecosystem's enemy mod (ECOSYSTEM mod 6).

---

## 1. Model choice

| Need (AUGMENTS-REQUIREMENTS) | Model 1: Threat Director | Model 2: printed threat + Burdens | Taken |
|---|---|---|---|
| Not overpowered | Measured power moves the budget (pass-through < 1, clamped), and composition counter-weights the dominant build | Never measures power. A runaway build is only flagged in telemetry, never answered. | **M1**: Stephen's main complaint is being overpowered, and only M1 answers it in play. |
| Keepable-up-with | `k < 1` proof: more power always means relatively easier. Struggle relief changes timing only. | Each threat is printed below its card's power. Respite. | **M1 maths + M2's printed threat**: the card face shows the threat (§3.4), so the scaling is never hidden level-scaling (DIFF-THEORY §2.4). |
| Extra-hard tiers | A six-step ladder, one rule per step | 12 Burdens, free stacking, 6 named bands | **M1 ladder.** Free Burden stacking stays an open question (AUGMENTS §7 Q9). |
| New kinds as scaling tools | A credit-priced director buys them; a first-contact rule; counter-weighting | Kinds unlocked by Due axis; a printed counter tag | **M1 purchase model + M2's tag-to-kind mapping** as the counter-weight table. |
| Combine with `rules.rs` | One headcount curve `e_N` on both T and E; `rules.rs`' `Nf` shapes only vanilla bodies | A separate augment headcount table | **M1** keeps one headcount source. M2's `mod_cap` over the whole product is taken. |

Taken from Model 2 as well:
- the overflow-to-quality rule;
- **Gilded** as a reward elite;
- portal destruction as player agency (§4.5);
- a worked checkpoint table (§3.6);
- filing Knight and Archer under the game's own boss multiplier, as an open question (AUGMENTS §7 Q12);
- the `aug.night`-style night command for the sim;
- the snapshot-benchmark method.

Dropped from Model 1:
- **Reckoning** (an extra wave after a portal falls). It clashed with Model 2's "portal = relief" and stacked on vanilla retaliation, which already punishes portal raids.
- The island-day clock for the schedule (§3.2 explains why).

---

## 2. Loop

```
dawn   measure P from the writs held now (host) → EMA → plan tonight (credits, purchases,
       night type) → FREEZE plan → broadcast forecast (MOD_RELIABLE + join catch-up)
day    writs picked today work at once and enter P at the next dawn; the one exception
       to the freeze is a Greedmark director event (§4.1): re-plan tonight once, re-send forecast
dusk   vanilla GetEnemies builds the wave (AddEnemies prefix: rampup × min(dial × Nf × tier volume, cap_total))
       GetEnemies postfix (host): count-neutral conversions per the frozen plan   [Route A]
       mod spawner after SpawnWave (ECOSYSTEM mod 6): appended Route B kinds       [Route B]
night  spawns; elites tagged in a side table + enemy_variant message keyed by dynSyncID
dawn   outcome telemetry → stress → bank update → repeat
```

Everything is host-side, in hooks `rules.rs` owns or sits next to:
- the `AddEnemies` prefix;
- the `GetEnemies` wrapper;
- a new `EnemyBlueprint.Instantiate` postfix;
- the mod-6 spawner.

The director has its own gate, `[director].enabled` (and runs only while a Coinfall campaign is live, §7.3), so it runs in solo play too. `rules.rs` acts only in a session.

**Why both a GetEnemies postfix and the mod-6 spawner.** ECOSYSTEM mod 6 says vanilla wave maths stay untouched. That still holds:
- **Conversions** only re-tag blueprints vanilla already made. The count does not change, and `Instantiate` applies the variant.
- **Appends** of kinds with their own pool can't go through `EnemyBlueprint`, because `GetPrefab` knows only the 9 vanilla fields. They go through the mod-6 spawner at the same portal and cadence.

Route A appends of vanilla kinds before mod 6 exists use `EnemyBlueprint(base).Instantiate` from the same spawner slot.

---

## 3. Budget

### 3.1 Credits

Every purchase has a credit cost. These are config defaults, to be refit (§9).

| Kind | Cr | Kind | Cr |
|---|---|---|---|
| TrollWeak (greedling) | 1 | Crusher | 14 |
| ToughTroll | 5 | Knight / Archer | 6 / 5 |
| Squid (floater) | 10 | Boss, level 0 | 35, +15 per starting level |
| Stealer | 8 | BossWithStealer / Killer / Gauntlet | 45 / 50 / 55 |
| Lurker (Egypt) | 3 | New kinds | see §5 |

`W_v` is the credit value of the list vanilla `GetEnemies` returned. That list already carries the dials, `Nf` and the tier volume, under `cap_total` (§7).

### 3.2 Target threat for a night

```
T = e_N(N) · Rd(d) · S_tier(n) · follow · m_night
D = clamp(T − W_v,  q_floor · T,  D_max)          // what the director spends tonight
```

| Term | Meaning | Default |
|---|---|---|
| `e_N(N)` | The one headcount curve (§3.3), the same as on E, so N cancels in T/E and pressure is equal across crew sizes. `W_v` carries `rules.rs`' per-category factors on vanilla bodies; the director only tops up to T. Replaces the old `Nf` on T and the separate `solo` 0.85 (now `e_N(1)` = 0.69). | fitted (DIFFICULTY-SIM) |
| `Rd(d)` | `max(GetWaveRampupMultiplier(multiplierDay), rd_floor)`. Eases the first nights after each landing, without vanilla's 0.2 dip. Writs and most of the army sail along, so standing power drops only about 25% at a landing; 0.6 over-eased (DIFFICULTY-SIM). | `rd_floor` 0.8 |
| `n` | **Run nights survived** (the clock for the whole run). It is not days on the current island. The pressure slope `g^(n−1)` stops at `n_cap`; `E_ref(n)` does not (a long reign keeps gaining writs, AUGMENTS §2.5). | `n_cap` 80 (was 150; see DIFFICULTY-SIM long reigns) |
| `S_tier(n)` | `κ · E_ref(n) · g[tier]^(min(n, n_cap)−1)`: the expected power of the reference crew times the step's pressure slope. `g` is pure slope; there is no `speed` term. | `κ` 1.10 credits per expected power point |
| `follow` | The power term (§3.3) | |
| `m_night` | Night type (§4.1) | |
| `q_floor` | The director always buys at least this much quality, even on blood moons where `W_v ≥ T`. It spends that as conversions, never removing enemies. | 0.15 |
| `D_max` | Guard against a bad `W_v` read | 3·T |

**Why run nights, not island days.** Cards, army and walls carry over when the crew sails. If the schedule ran on days on the island (Model 1's `d_eff` with a small per-island step), threat would fall by about ×8 at each landing while power stayed. Using `n` keeps T continuous across a voyage. When vanilla's own wave restarts small on a new island, `W_v` drops and the director simply tops up more. `Rd` gives a short, bounded ease after landing. `n_cap` (80) stops only the pressure slope `g`: it stays below where vanilla curves fall off (DIFF-LEVERS §5, day 160-250), and past it threat follows `E_ref`, which keeps growing because writs are kept for the whole reign (DIFFICULTY-SIM long reigns).

### 3.3 Power and follow

```
P      = P_card + P_army + P_def + P_steed        (host, at dawn, from the writs held then)
P_lag  = EMA(P, α = 0.5), updated only at dawn
E      = E_ref(n, tier 0 reference crew) · e_N(N)
r      = P_lag / E
r_knee = 1 + (ceil[tier] − 1) / k_up[tier]
follow = max(1 + k_dn·(r−1), floor[tier])                   if r < 1
         1 + k_up[tier]·(r−1)                               if 1 ≤ r ≤ r_knee
         min(ceil[tier] + k_tail·(r − r_knee), ceil_hard)   if r > r_knee
```

`ceil` is a **knee**, not a clamp: above it every point still adds `k_tail` (0.25) of its weight, so a rolling build never stops paying and its Tithe pips stay true. `ceil_hard` (2.0) is a safety bound only.

**The safety proof** (DIFF-THEORY §2.4, "taxing power"). With `k < 1`, `T/P = B·(1 + k(P/E − 1))/P` and `d(T/P)/dP = B·(k−1)/P² < 0`. More power always makes the night relatively easier, so sandbagging never pays and every pick is a net gain. The pass-through takes only part of each pick's margin, and the clamp only strengthens this.

The response is asymmetric:
- **Above** expectation, `k_up` is 0.5 to 0.75 by tier, so a high roll gets answered.
- **Below** expectation, `k_dn` is 0.25 with a floor of 0.85. A struggling crew gets a slight ease here, and its real help is the timing relief in §4.3.

| Component | Weight in power points | Source |
|---|---|---|
| `P_card` | The sum of each held writ's `power_weight` (§3.4), plus the Banner thresholds (Raised +4; Full +8, which replaces Raised, so a Banner adds at most 8). Kingdom writs count in full. Each player's personal writs are clipped at 1.5× the crew's mean personal weight (the carry guard). Writs are kept for the whole reign and sealed writs add weight per seal (AUGMENTS §2.5, §2.7; 2026-12-12); nothing drops out. | Host draft state (Coinfall) |
| `P_army` | archer 1, pikeman 1.5, knight 4 (a squire counts as a knight), berserker 2, ninja 2, javelin 1.5, builder 0.3, farmer 0.2 | `Kingdom` sets on the host (pikeman and worker completeness: ECO-CONTENT §7, open) |
| `P_def` | wall level per segment: 1 / 2 / 4 / 7 / 10; ballista 4; catapult 5; tower 2 per level | `Wall.level`, `Tower.level` (tower HP is open, AUG-HOOKS §14) |
| `P_steed` | Each mounted modded steed's `power_weight`, from its content pack (STEEDS.md). Vanilla steeds count 0, because they are in the reference crew. | content registry |
| Not counted | coins, gems, savings | Counting savings would punish thrift. Income cards count through their card weight. |

**Count each power once.** A card's `power_weight` covers only the part of its effect that `P_army`, `P_def` and `P_steed` can't see (stat buffs, abilities, rule changes). A card that grants five archers has weight 0 for those archers, because `P_army` already counts them. This is the single channel the printed threat (§3.4) comes from, so no card is taxed twice.

`E_ref` is a table fitted from tier-0 reference-crew telemetry (§9). Until then it is the sim's fitted table in [DIFFICULTY-SIM.md](DIFFICULTY-SIM.md) (fitted over a 30-island reign with every writ kept: nights 0-540, about 380 / 779 / 1387 / 1921 / 2960 at the ends of islands 3 / 6 / 12 / 18 / 30, then growing at the slope of its last island; it was a night 1-80 table, flat after 80, which read every long reign as a high roll). **Without Coinfall** (no measured `P_card`, every live campaign today) the loader plans on the night 1-80 table, flat after 80 (`E_REF_NO_CARD`, `ERefCurve::for_card`): on the long table such a crew sits on the follow floor while threat climbs for ever. The campaign moves to the long table once `card_power` in director.rs returns a reading. The old `20 · 1.05^n` sat about 1.7-2.2× below a plain crew's P on nights 10-30, which pinned the rubber band by night 11. `e_N(N) = 1 + 0.23·(N−2)` for N ≥ 2 and 0.69 solo, fitted from the sim's crew model (N personal writs per draft, one kingdom writ, income about √N). It expects the extra picks and builders more players bring, and the same curve is on T, so headcount is counted once and cancels.

### 3.4 What each writ gives the director (interface with AUGMENTS)

Coinfall's writs ([AUGMENTS.md](AUGMENTS.md) §2.7, §3) are the cards. A writ's **Greed's Tithe** is its `power_weight`: there is no other card threat channel.

| Field | Use |
|---|---|
| `power_weight: f32` | Defaults by the writ's rarity (AUGMENTS calls it the writ's tier: Copper / Gem / Crown): **3 / 6 / 10**. Writs printed "Tithe +5" (Ashen Vigil, Tithe Barn, Slow Mend) take their tier default + 5. Greedmarks weigh 0. Overridden per writ in its TOML. Follows the count-once rule. |
| Banner thresholds | A Raised Banner adds 4 and a Full Banner adds 8 to `P_card` (Full replaces Raised: 8 in all, not 12), using AUGMENTS §2.5 counts. Kingdom Banners are booked on the kingdom. The Saddle Banner counts per player (personal count), so its threshold is booked as that player's personal weight and passes through the carry guard. |
| `scope: personal \| kingdom` | Feeds the carry guard. AUGMENTS' P and A scopes count as personal (for the holder); K and All count as kingdom. |
| `threat_tags: [...]` | The build axis the writ pushes (archer, wall, tower, economy, army, monarch, steed). Defaults come from its Banner: Yew → archer, tower; Sheaf → economy; Bastion → wall; Saddle → monarch, steed; Camp and Bounty → army. Crew, Meta and Night writs set tags in their TOML or have none. It drives counter-weighting (§3.5). |
| **Tithe pips** (printed threat) | Shown on the card face before the pick: `round_half_up(k_now · power_weight / pip_size)`, with `pip_size` = 1.5. `k_now` is the slope of the follow branch the crew sat on at the last dawn: `k_dn` below expectation, `k_up[tier]` in the band (`tier` here is the difficulty tier, §6, not the writ's rarity), `k_tail` above the knee, and 0 only at `floor` or `ceil_hard`. In the band at Dusk: Copper 1, Gem 2, Crown 3; at Last Light: 2, 3, 5. Above the knee a Gem shows 1. Next to them, the silhouette of the kind its first tag makes likelier: the first kind in that tag's §3.5 row that is eligible on this tier and night; none if that kind is not yet eligible on this tier and night. This is Model 2's visible Due: the same number the director will apply, shown, not a second charge. |
| `director_event` (Greedmarks) | A Greedmark's price is a change to the night plan, never a raw extra wave: a forced Surge (§4.1) or a night multiplier with a duration. These replace AUGMENTS' earlier `ScheduleWaveToday` calls (the game's own wave scheduler) and are what the Blackwater "drawback-marked offers" are. |

Timing: a writ works the moment it is picked (drafts stay open all day). It enters `P` at the next dawn and reaches `P_lag` through the EMA, so the reward comes before the bill. The plan is frozen at dawn; the single exception is a Greedmark picked by day, which re-plans that night once (its director event: a forced Surge, or the Toll's multiplier from that night on) and re-sends the forecast (drafts close at dusk, so this is always before the night).

Skipping a draft adds nothing to `P_card`. The rising schedule makes skipping a losing line anyway, so Coinfall pays a small consolation for a skip (3 coins, less at Blackwater and Last Light).

### 3.5 Spending order: quality before quantity

1. **First contact.** If a new kind is due (§5.3), buy one or two of it first, at no more than 15% of D.
2. **Conversions** (Route A, count-neutral). Re-tag up to `convert_max[tier]` of the TrollWeak/ToughTroll blueprints as variants, paying `variant − base` credits each.
3. **Elites.** Up to `elite_share[tier]` of the wave becomes elites, at `base × elite_mult`: ×4 for one modifier, ×12 for two, ×30 for a three-modifier champion. Gilded costs ×3. Bosses instead get `SetStartingLevel` +1 or +2.
4. **Appends.** Extra units of eligible kinds, chosen by weight, until the credits or the entity cap run out. Appends never add Stealers or BossWithStealers, and add bosses only as `SetStartingLevel` levels on bosses vanilla already spawned, so `rules.rs`' boss (0.15) and stealer (0) rates stay the only headcount on those bodies.
5. **Overflow to quality.** If the remaining credits are at least 6× the cost of the priciest eligible purchase, skip all purchases under 5 credits. A rich night becomes elites, not a flood.
6. **Bank** whatever is left (§4.2).

**Crown carriers stay vanilla.** Under any-crown loss, a Stealer or BossWithStealer is never converted, never made elite and never given director-bought boss levels; steps 2-4 skip them. They keep vanilla stats at every tier (Last Light's "bosses start +1 level" skips BossWithStealer too), so the director never makes the crown carriers themselves stronger or more numerous (§7.4). The Very Hard dial on Stealers is open (AUGMENTS §7 Q18).

**Counter-weighting.** Each kind's base weight is multiplied by `1 + 0.75 × (share of P from the axis it counters)`, so it reaches the ×1.75 cap only when one axis holds all of P. The axis comes from writ `threat_tags` (Banner defaults in §3.4) plus the P breakdown. The axis → kind map, from §5.2's Counters column:

| Axis (`threat_tags`) | Kinds weighted up | Writ Banners that push it |
|---|---|---|
| archer | Shieldbearer (archer-stacking), Splitter (single-target damage) | Yew |
| tower | Hookflyer | Yew |
| wall | Sapper (wall-stacking), Slinger (turtling) | Bastion |
| economy | Pilferer | Sheaf |
| army | Broodmother (slow-damage armies) | Camp, Bounty |
| monarch, steed | Dusk Runner (one-sided defence; it raids the undefended side's dropped coins and wall-side purses, never a monarch) | Saddle |

A kind is only weighted once it is eligible (its intro night and tier, §5.2). Before that the weight stays on the base pool, and the writ's card shows no silhouette. This changes composition, not budget, so it does not tax power a second time. A build meets its own weakness more often, but never only that.

**Boss remainder.** `AddEnemies` turns its float into an int (the helper is open, DIFF-LEVERS §8.3). For boss-category kinds the director:
1. sets the vanilla multiplier to give the integer part;
2. spawns one more with probability equal to the fraction, rolled on its own seeded RNG (`run_seed ⊕ n`), never `UnityEngine.Random`.

Credits are charged at the expected value, and every roll is logged.

### 3.6 Worked checkpoints (from the sim, for shape only)

From [DIFFICULTY-SIM.md](DIFFICULTY-SIM.md) (`python -I tools/sim/director_sim.py`): the reference crew at N=2, standard-night pressure index `π = threat a Standard night fields / standing P / par`, with par 0.8 credits per point. About 1.3 means losing walls regularly; about 2.0 means losing. The crew model is invented, so these are shape, not truth (§9).

| Run night n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 10 | 1.16 | 1.17 | 1.18 | 1.26 | 1.27 | 1.34 |
| 20 | 1.11 | 1.14 | 1.16 | 1.22 | 1.23 | 1.28 |
| 30 | 1.32 | 1.38 | 1.42 | 1.53 | 1.55 | 1.64 |
| 45 | 1.35 | 1.45 | 1.51 | 1.63 | 1.67 | 1.75 |
| 60 | 1.47 | 1.62 | 1.71 | 1.85 | 1.92 | 2.01 |
| worst fought night, n 41-60 | 1.83 | 2.02 | 2.13 | 2.16 | 2.23 | 2.34 |
| first standard night at 2.0 | > 80 | > 80 | > 80 | 78 | 78 | 60 |
| **first fought night at 2.0** (ref / strong) | > 80 / > 80 | 60 / > 80 | 60 / 78 | 43 / 68 | 43 / 61 | 25 / 53 |

**Under any-crown loss the fought night decides**: a Surge or blood moon is where a crown goes. The lose line is therefore read on the worst fought night, not on the standard-night value.

Read with the crew profiles:
- A **weak** crew (r 0.55-0.75) peaks over 2.0 on its first blood moon at Dusk and reaches 2.0 on standard nights by night 24. It loses early.
- A **strong** crew (r about 1.2) sits about 10% under the reference. At Last Light its first fought night at 2.0 is night 53.
- A **high-roll** crew (r about 1.5, past the knee at times) sits about 17% under the reference and still climbs from about 0.9 to 1.2 at Dusk.
- Island 2 onward reads higher than island 1: each landing resets the defence, while threat (on `n`) does not reset. The five nights after a landing are eased by `Rd`.
- Surge and blood-moon nights peak at about 1.3× these values. How spiky Surges should be is the first playtest question (AUGMENTS §7 Q15; the DIFFICULTY-SIM variants table shows `surge_spend` 0.4 and 0.6).

---

## 4. Night types, rhythm, telegraph, relief

### 4.1 Night types

| Type | `m_night` | When |
|---|---|---|
| Quiet | 0.75 | After a high-stress night (§4.3), unless a Greedmark forced a Surge |
| Standard | 1.0 | Default |
| Surge | 1.0 + bank spend (at most `surge_spend`·T = 0.25·T, so a Surge is at most 1.25·T; Standard nights bank 5% of D) | Every `surge_every[tier]` nights (seeded ±1 jitter), or the first night after the bank reaches 1.2·T. Telegraphed. From Hollow Moon it may come from both sides. The bank *is* the Surge. The old ×1.6 plus a 0.6·T spend made Surges about 2.2·T, and under any-crown loss every crew in the sim lost on its first Surge of island 2 (DIFFICULTY-SIM). |
| Forced Surge | as Surge | A Greedmark's price (table below). An extra Surge: it overrides Quiet and does not move the `surge_every` timer. |
| Blood moon | 1.25 on top of the vanilla boss wave | The vanilla schedule. Red-moon **frequency** is not a lever until DIFF-LEVERS §8.2 passes. |

Greedmark events (AUGMENTS §2.7, §3.9):

| Greedmark | Event |
|---|---|
| Greed's Wager | tonight is a forced Surge |
| Mystery Purse | tonight and tomorrow night are forced Surges |
| Marked Gem | a forced Surge on the night after the same monarch holds it at 2 dawns in a row |
| Many-Crowned Toll | `m_night` ×1.15 on every night for the rest of the island, the same at every N (the curse never scales with headcount; the extra Crown writs it grants already count per player through `P_card`) |

A forced Surge spends the bank like any Surge, enters stress and the log once, and is shown on the forecast.

### 4.2 Bank

- A non-Surge night banks `(1 − spend_ratio)·D`: `spend_ratio` is 0.95 on Standard (`spend_std`; at 0.85 the bank kept reaching 1.2·T and set off Surges every 1-3 nights) and 0.6 on Quiet.
- A Surge spends `min(bank, surge_spend·T)`, with `surge_spend` 0.25.
- The bank is capped at `bank_cap·T`: 1.5, or 2.0 at Last Light. Credits over the cap are lost, so a crew can't stockpile one unwinnable night.

### 4.3 Stress relief (timing only)

At dawn the director scores the night:

`stress = 3·wall_segments_lost + units_lost + 0.2·coins_stolen + 8·crowns_dropped + 4·buildings_lost`

- If stress is above `stress_hi` (12, scaled by `e_N`), **tonight is Quiet**.
- Two high-stress nights in a row push the next Surge back by one night.
- Relief never lowers T or the ceiling; it only moves when credits are spent.
- Stress takes the **worst** signal (any crown dropped, any wall lost), not an average.
- The plan is frozen at dawn. Nothing changes mid-night. The only change by day is a Greedmark director event (§4.1).

### 4.4 Forecast (the omen)

At dawn the host sends `director_forecast` on `MOD_RELIABLE`. It is also part of join catch-up. It carries:
- the night type;
- 1 to 5 threat pips from tonight's planned threat, night type included, against the power measured at dawn: `π_f = T_tonight / (P_dawn · par)`, `par` = 0.8 credits per point (the same index as §3.6, with dawn power standing in for the power that will stand at night): 1 pip below 1.0, 2 below 1.3, 3 below 1.6, 4 below 2.0, 5 at 2.0 or more;
- the side or sides;
- a silhouette icon for every kind that is new to this run tonight.

Clients draw it in-world, in the game's pixel style (CLAUDE.md art rules):
- a castle banner or brazier with pips: a recoloured game banner or brazier sprite at the game's pixel scale, its pips small pixel glyphs that light frame by frame;
- a first-contact silhouette: the kind's own idle sprite frame filled with one dark palette colour;
- a deeper dusk on Surge nights, through the game's own `Blender` lighting states, never a screen-space tint, gradient or vignette.

The forecast is built from the frozen plan. A Greedmark director event re-sends it by day. Otherwise the only allowed difference is the entity cap trimming appends, and that is logged.

**Before M7.** Single player and the host see the forecast locally, and clients see none. Co-op visuals wait for the mod net channel (§11).

### 4.5 Portal destruction: a visible trade

Destroying a portal:
- **clears the bank**, so pending Surge credits are gone;
- skips the next **scheduled** Surge.

A pending **forced** Surge (a Greedmark's price) still happens, because the crew chose it. It is fought at 1.0·T with an empty bank.

Vanilla retaliation still fires. That keeps Kingdom's own risk-for-relief loop (Model 2's idea) without retiring printed threat. Card threat stays, because `P_card` is real power the crew keeps.

---

## 5. New enemy kinds and elite modifiers

### 5.1 Implementation routes

**Route A: modifier on a vanilla spawn.** Ships first, and needs no content pipeline.
- In the `EnemyBlueprint.Instantiate` postfix, set per-instance fields: `set_hitPoints`, speeds, `hitDamage`/`_damageToWalls`, `damagedBy`, death and pre-damage hooks.
- Keep a side table `{instance → variant, mods}` and restore on pool despawn. Never touch `initialHitPoints`.
- Send `enemy_variant {dynSyncID, variant_id, mods[]}` so clients recolour the enemy. It is also part of join catch-up.

**Route B: a cloned prefab with its own pool and art.** This is ECOSYSTEM mod 6, built on mod 5's pooled pipeline.
- Clone the base, set its fields, remap sprites frame by frame on the existing clips (no new clips or frames).
- Use the manifest `syncID` and the `kmp:` key, and spawn through the mod-6 spawner.
- Never add or remove `IRPCable` components. The join is gated by `mods_hash`.

Route B replaces Route A per kind once these pass: late pool registration, unknown-pool handling on clients, and `GetPrefab` outside a kind's home biome (DIFF-LEVERS §8.4-5).

**No new `EnemyType`.** The blueprint keeps its base type, and the side table holds the variant.

**Degraded purchase.** If Route B fails (no pool, a null prefab), the director falls back to Route A. If that also fails, it buys the base kind, returns the difference to the bank and logs `degraded`.

### 5.2 Kinds

`n` is run nights survived. The intro point is the earliest night the kind may appear at Dusk. Hollow Moon moves **behaviour kinds** 6 nights earlier: the kinds whose threat is a targeting or movement rule rather than stats (Sapper, Pilferer, Hookflyer, Slinger, Dusk Runner). Shieldbearer, Splitter and Broodmother keep their intro nights.

**No new kind goes for crowns.** Under the any-crown loss rule (RULES §1), every crown grab can end the run, so the two coin-seeking kinds must never become crown-seekers. Other new kinds and elites keep their base kind's vanilla behaviour toward a crown already knocked loose; none of them seeks one. Pilferer and Dusk Runner carry a `no_crown` flag in the side table, and their whole target list is:
- **dropped coins**: `DroppableCurrency` coins lying on the ground, whoever dropped them;
- **wall-side coin purses**: the wallets of non-monarch units (archers, pikemen, builders, farmers; not knights, whose coins are their armour) standing within 4 u of the outermost wall on that side, or outside it.

Nothing else is ever a target. Spelled out:
- their loot filter skips `Crown` objects, and a monarch is never on their target list, with or without coins;
- they **flee from a coinless monarch**: a monarch holding no coins within 4 u makes them turn and run to the portal (in Kingdom a monarch hit with no coins drops its crown, and under the any-crown rule a carried-off crown ends the run, RULES §1); a monarch with coins is ignored, never chased;
- a hit they land on a monarch anyway (a monarch riding into them) is dropped by a `ReceiveDamage` prefix on the monarch, filtered by the side table, so they can't knock a crown loose for another Greed.

The art column says what each kind needs. Every Route A version needs no new art: a palette recolour of the base sprite only (through the game's own recolour keys, `_RecolorA/B/C`, where they apply), never a size change, since scaling a sprite would mix pixel sizes. "Route B art" is what the own-look version needs, always riding the base's clip frame counts.

| Kind | Base | Behaviour | Counterplay | Cr | Intro (Dusk) | Counters | Route A implementation | Route B art |
|---|---|---|---|---|---|---|---|---|
| **Sapper** | TrollWeak | Ignores units and runs to the outermost wall. ×4 wall damage; dies after 3 wall hits. Low HP. | Archers outside the wall line, pikemen, a second wall | 4 | n 5 | Wall-stacking | target override (`Mover.SetGoal`), `_damageToWalls` ×4, wall-hit counter | yes: a satchel/pick reskin |
| **Pilferer** | TrollWeak | Grabs dropped coins and wall-side purses (above), then retreats to the portal. Drops its loot when killed. Never targets a monarch or a crown, and flees from a coinless monarch (`no_crown`). | Knights to cut the retreat, no coins left outside walls | 3 | n 8 | Economy | `lootCrownOnly = false` plus a `Crown` loot filter, target list as above, `lootSpeed`/`lootRange` ×1.5, flee goal (loot carried or a coinless monarch within 4 u) | yes: a sack reskin |
| **Shieldbearer** | ToughTroll | Blocks frontal arrows for itself and for allies up to 2 units behind it. Slow. | Arcing shots (catapult, ballista), fire, melee, flanking | 12 | n 14 | Archer-stacking | `Damageable.ReceiveDamage` prefix (DamageSource Arrow, facing check) | yes: a shield overlay frame set |
| **Splitter** | ToughTroll | On death, releases 3 greedlings (counted against the entity cap). | Fire, pikemen, killing it at range | 8 | n 18 | Single-target damage | `OnDeath` → `EnemyBlueprint(TrollWeak).Instantiate` ×3 | optional (recolour enough) |
| **Hookflyer** | Squid | Flies sooner (`flyCooldown` ×0.6) and plucks tower archers first, dropping them outside the walls. | Ballista, javelins, pikemen under towers | 14 | n 24 | Tower builds | `flyCooldown`, target filter on archer `Character` | yes: a hook reskin |
| **Slinger** | Archer outside Greece if `GetPrefab` is non-null, else TrollWeak with a thrown `GreedProjectile` | Stops at range and shoots wall archers and builders. | Knight sorties, catapults, towers that outrange it | 7 | n 30 | Turtling | the Archer blueprint, or a projectile hook | if Troll-based: throw frames and a projectile sprite |
| **Broodmother** | Boss | `pukeAmount` ×2, `pukeCooldown` ×0.6, with Pilferer odds in the puke. | Focus fire, knights, killing it before the walls | 60 | n 36, Surge or blood moon only | Slow-damage armies | Boss fields + `SetStartingLevel` | optional |
| **Dusk Runner** | Troll, at Stealer speed (5.5) | Spawns late from the **other** side and runs for that side's dropped coins and wall-side purses (above). Never targets a monarch or a crown, flees from a coinless monarch, and its hits on a monarch are dropped (`no_crown`). | A second wall line, no coins left lying outside the walls on the far side | 6 | Gloam+, n 20 | One-sided defence | speed fields, spawn side, target override | optional |

The Bannerbearer is an elite modifier (§5.4), not a kind.

### 5.3 First contact

- A kind first appears only on a forecast night, as one or two units at the front of the wave, at no more than 15% of D. It is the next Surge if one falls within 2 nights of the intro point, otherwise the first night after the intro point.
- The forecast shows its silhouette the dawn before.
- After that night the kind joins the weighted pool.

### 5.4 Elite modifiers (Route A; palette recolour via `enemy_variant`)

| Modifier | Effect | Counterplay | From tier | Implementation | New art? |
|---|---|---|---|---|---|
| **Plated** | HP ×2.5; the first 3 non-perfect arrow hits deal 0 | Perfect arrows, melee, fire | Dusk | `set_hitPoints`, `ReceiveDamage` prefix | no (recolour) |
| **Fleet** | speed ×1.4 | Deeper walls, pikemen | Dusk | mover fields, restored on despawn | no |
| **Rampart-breaker** | wall damage ×3 | Repairs, layered walls | Dusk | `_damageToWalls` | no |
| **Gilded** | Drops 2-4 coins on death and steals coins on hit. A reward, not only a threat (costs ×3). | Kill it at the wall | Dusk | `OnDeath` coin drop (pooled coins), loot flag | no (a gold recolour from the palette) |
| **Flameproof** | immune to fire | Plain arrows, melee | Gloam | `damagedBy` mask | no |
| **Mending** | heals 10% of max HP per second after 4 s unhit | Steady focus fire | Gloam | host tick over the side table (bounded) | no |
| **Vengeful** | On death, enemies within 3 units gain ×1.25 speed for 5 s (an event, not an aura) | Kill it far out | Blackwater | `OnDeath` trigger | no |
| **Bannerbearer** | While it lives, allies within 4 units take −25% damage (the one aura) | Kill it first; ballistas | Hollow Moon | `OnPreReceiveDamage` distance check against a bounded live list | **yes**: a banner sprite, so the aura is readable |

Elites are always recoloured with palette colours and never scaled: one of their pixels stays one game pixel (CLAUDE.md). A three-modifier champion may also carry a small pixel marker sprite (for example over its head), drawn at the game's pixel scale. Bosses become elites through the vanilla `LevelInfo` ladder (`SetStartingLevel`), not modifiers.

### 5.5 Saves

- Variant state lapses on reload, since waves mostly despawn on load.
- The director's sidecar restores only live elites. It lives in `%LOCALAPPDATA%/kingdom-multiplayer/sidecar/director/` (DECISIONS-2026-12-11 item 6), keyed by the campaign's id (see "Sidecar key" below). The sidecar service itself is its own core step, ECOSYSTEM R4b (D7 needs it).
- The director state is always saved (§10).
- `difficultyLevel` is never written.

---

## 6. Tiers (a cumulative ladder; one new rule per step)

**Dusk** applies the VeryHard `DifficultyData` values in memory while a run is live (with an undo list), never writing `difficultyLevel`. Each step keeps everything below it.

| # | Name | Rule added | `g` | `k_up` / knee `ceil` | `floor` | elite share / max mods | `convert_max` | `surge_every` |
|---|---|---|---|---|---|---|---|---|
| 0 | **Dusk** | Base: VeryHard dials (regular ×2.0, boss ×1.1, crusher ×1.1, portal HP +60, masked troll HP +3, 5 berry bushes, map +32 on new islands); the director on; elites from n 6 | 1.0015 | 0.5 / 1.35 | 0.85 | 10% / 1 | 35% | 6 |
| 1 | **Nightfall** | **Slope**: the schedule grows faster; early nights read the same | 1.0030 | 0.5 / 1.35 | 0.85 | 10% / 1 | 35% | 6 |
| 2 | **Gloam** | **Quality**: elites can roll 2 modifiers; elites from n 4; Flameproof, Mending and Dusk Runner unlock | 1.0038 | 0.6 / 1.4 | 0.87 | 18% / 2 | 45% | 6 |
| 3 | **Blackwater** | **Economy squeeze**: farm and hunt payouts ×0.8 (min 1), merchant ×0.75; in the draft, reroll price +1, skip pays 1 coin instead of 3, Greedmarks on 35% of screens instead of 20% | 1.0045 | 0.65 / 1.4 | 0.88 | 18% / 2 | 45% | 5 |
| 4 | **Hollow Moon** | **Behaviour**: Surges can come from both sides; behaviour kinds 6 nights earlier; Bannerbearer allowed | 1.0050 | 0.7 / 1.45 | 0.9 | 25% / 2 | 55% | 4 |
| 5 | **Last Light** | **Endgame**: 3-modifier champions; bosses start +1 level (not BossWithStealer, §3.5); day length ×0.85 (`secondsPerInGameHour`); bank cap 2.0·T; stress relief at most once per 12 nights; in the draft, no Gem pity and skip pays nothing | 1.0052 | 0.75 / 1.5 | 0.92 | 30% / 3 | 60% | 4 |

The steps cycle through slope, quality, economy, behaviour and endgame, so no single build answers all of them. `g` is the slope on top of `E_ref` (§3.2), so 1.0015-1.0052 is the whole climb; the upper steps lean on their own rules (economy, behaviour, elites) and `k_up` more than on slope; there is no `speed` column any more. The values come from the sim (DIFFICULTY-SIM); §3.6 shows the result.

- **Unlock.** Clearing island 3 on a tier unlocks the next one (the threshold is a config key). Unlocks are stored in the mod's own profile file, never in the game save.
- **Choosing.** The tier is chosen by the host with the Coinfall toggle when the campaign is created (`[director] tier` until a menu exists, AUGMENTS §2.8) and shown to every peer. It is locked for the campaign, because the map and berry dials apply at island load. AUGMENTS' earlier four Hunger tiers are folded into this ladder; there is no second difficulty setting.
- **Reward.** The first clear of each tier lights a permanent pixel-art marker on the castle banner for that profile, a recoloured game sprite part at the game's pixel scale. This is cosmetic only (AUGMENTS §7 Q10).
- **Headcount never changes the tier numbers.** N acts only through `Nf` and `e_N`.

---

## 7. Interplay with `rules.rs`

1. **Headcount is counted once.**
   - The vanilla counts keep `rules.rs`' per-category factor `Nf_c` (regular 0.25, boss 0.15, stealer 0), applied once in `AddEnemies`: by `coop-rules` when the director is off, and inside the director's capped product when it is on (bullet 3).
   - The director puts one curve, `e_N`, on both T and E, so N cancels in pressure. Its top-up is `T − W_v`, relative to the already-scaled vanilla wave.
   - The top-up never adds Stealers and adds bosses only as levels (§3.5), so the boss and stealer rates are not undone.
   - **How the two meet (a credit-weighted blend).** `W_v` is priced per category in credits, so the vanilla wave's own headcount growth is the credit-weighted blend of `rules.rs`' rates: `W_v(N) / W_v(2) = Σ_c cr_c·n_c·Nf_c(N) / Σ_c cr_c·n_c`, with `Nf_c = 1 + rate_c·(N−2)` (regular 0.25, boss 0.15, stealer 0). In the sim at N=6 that blend is 1.90 on standard nights and 1.77 on blood moons (boss-heavy), against `e_N(6)` = 1.92 and a regular-only 2.0 (DIFFICULTY-SIM §3). The director's top-up `T − W_v` fills whatever gap is left, in non-boss, non-stealer kinds, elites and boss levels; where the blend runs above `e_N` the top-up is simply smaller (never below `q_floor·T`). So the **bodies** of each category scale at their `rules.rs` rate, and the **threat in credits** scales at `e_N`. The **target** pressure `T/E` is then equal across N by construction (`e_N` cancels), which is the §9.3 test; it never relies on `Nf = e_N`. The fielded pressure is only near-equal (max/min 1.12 over N = 1-8 in the sim), because `q_floor`, `cap_total` and the entity cap bind differently at different N.
2. **One cap story** for headcount, writs and the whole wave (AUGMENTS §2.7 points here; it has no caps of its own):
   - **Headcount**: `Nf` is capped by `max_multiplier` (2.0), as `rules.rs` documents, and scales vanilla counts once, in `AddEnemies`. The director's own headcount term is `e_N` (uncapped; 2.38 at N=8). Past `Nf`'s cap it simply tops up more.
   - **Writs**: their threat enters only through `follow`, which slows to `k_tail` past the knee `ceil[tier]` (1.35 to 1.5) and stops at `ceil_hard` (2.0). It is not under the headcount cap, so a 6-player crew still feels its draft pressure. AUGMENTS' earlier separate tithe and total caps are gone.
   - **Whole product**: inside `AddEnemies`, per category, `mult = rampup × min(dial × Nf × tier_volume, cap_total)`, where `dial` is that category's `DifficultyData` multiplier (VeryHard regular 2.0, boss 1.1, crusher 1.1). The dial is inside the min, so the cap binds: at N=6 the regular product 2.0 × 2.0 = 4.0 is capped to 3.0. `tier_volume` is 1.0 at every tier, because tiers act through slope and quality. `cap_total` (default 3.0, from Model 2's `mod_cap`) caps the whole count multiplier. The credits the cap removes stay in `D` and are spent quality-first.
   - **Live Greed**: director appends are bounded by `entity_cap` only. Credits `cap_total` removes from the vanilla counts stay in `D` and are spent in §3.5 order (new kinds and elites first, then appends), so they can still become bodies. Only credits past `entity_cap` turn into elites alone. `D_max` guards the director's own spend. Wave size is open (AUGMENTS §7 Q16).
3. **Gates.**
   - `rules.rs` acts in a session (N ≥ 2, caught up).
   - The director runs whenever `[director].enabled` is on and a Coinfall campaign is live, including solo (`e_N(1)` = 0.69).
   - **The player-count factor is a core service** (ECOSYSTEM §2.2, step R4a), usable solo. The core `players` service gives N (1 in solo, the session's caught-up count once the multiplayer mod is loaded) and the per-category vanilla factor `Nf_c(N)` = `min(1 + rate_c·(N−2), max_multiplier)` from the `[difficulty]` config (RULES §4), which is 1.0 at N = 1 or when `[difficulty].enabled = false`. Today's `rules.rs` maths moves there unchanged.
   - **One applier of the vanilla count product.** With the director off, `coop-rules` applies `Nf_c` in its `AddEnemies` prefix as today. With the director on, the director's `AddEnemies` prefix applies the whole capped product `rampup × min(dial × Nf_c × tier_volume, cap_total)`, reading `Nf_c` from the core service, and `coop-rules` skips its own multiply for that call, so `Nf` is never applied twice. The director also reads `Nf_c` for the blend above, and keeps `e_N` as its own curve. It needs neither `coop-rules` nor the multiplayer mod.
   - `[difficulty].enabled = false` makes the core `Nf_c` 1.0 (vanilla bodies only). The director's `e_N` keeps working, so the director tops up more.
4. **Stealers** keep a per-extra-player rate of 0 (multiplier ×1.0) at every tier. No director purchase targets crowns or upgrades a crown carrier (§3.5), and no writ or Greedmark scales them.
5. **Join or leave.**
   - `Nf` is read at each wave build (today's behaviour).
   - The director plan and `e_N` stay frozen until the next dawn (a Greedmark director event is the one exception).
   - A late joiner gets the forecast, the active variants and the tier in catch-up.
6. **Knight and Archer category.** The game uses the boss multiplier for these (DIFF-LEVERS §0.1), while `rules.rs` files them under regular. The director prices them as their own kinds either way. The `rules.rs` choice is an open question (AUGMENTS §7 Q12).

---

## 8. Co-op fairness

- **Shared and personal power.** Army, defences and the bank are measured for the whole kingdom. Personal cards count per player, under the 1.5× carry guard.
- **No hunting the weak.** Kinds target the nearest structure, the nearest unit, or (Pilferer, Dusk Runner) the nearest dropped coins or wall-side purse, never "the weakest player". The Surge side is seeded, not chosen by where players stand.
- **The same night for everyone.** The forecast, first-contact icons and elite visuals go to every peer, late joiners included.
- **Stress takes the max**, and relief only moves timing.
- **Writs count at the dawn after they are picked.** `P` is measured at dawn from the writs held then, before the plan, so the forecast shows the effect of everything the crew took by the day before (DIFF-THEORY §2.7).

---

## 9. Tuning

### 9.1 Config (`kmp.toml`, host)

```toml
[director]
enabled = true
tier = 0              # 0 Dusk .. 5 Last Light, locked at campaign creation, stored in the sidecar
kappa = 1.10          # credits per expected power point (replaces c0)
par = 0.8             # pressure index anchor, credits per standing power point
n_cap = 80
rd_floor = 0.8
q_floor = 0.15
k_dn = 0.25
k_tail = 0.25         # slope above the knee (ceil)
ceil_hard = 2.0
ema_alpha = 0.5
cap_total = 3.0       # on dial x Nf x tier_volume, per category
entity_cap = 160      # live Greed, vanilla + director
stress_hi = 12.0
bank_cap = 1.5
surge_mult = 1.0      # a Surge is 1.0 x T plus the bank
surge_spend = 0.25    # bank spend per Surge, x T
spend_std = 0.95      # share of D a Standard night spends; the rest is banked
quiet_mult = 0.75
seed = 0              # 0 = derive from the campaign seed
# [director.tiers.N]   g, k_up, ceil, floor, elite_share, max_mods, convert_max, surge_every
# [director.costs]     per kind, variant and modifier
# [director.power]     P weights
# [director.e_ref]     n -> E table (DIFFICULTY-SIM fit until telemetry)
# [director.e_n]       N -> e_N table (default 1 + 0.23(N-2), 0.69 solo)
# [director.kinds.<id>] intro_n, weight, stats
```

- Runtime changes go through a new ctl command, `director {set:{...}}`, mirroring `rules {set}`.
- Out-of-range values are ignored with a warning.
- Our own config parser has no inline tables, so these use section tables.

### 9.2 Logs

`%KMP_HOME%/director.jsonl` gets one line per night, plus a summary line in `kmp.log`.

| Group | Fields |
|---|---|
| Inputs | `run`, `seed`, `tier`, `island`, `n`, `N`, `Nf`, `e_N` |
| Power | `P_card`, `P_army`, `P_def`, `P_steed`, `P_lag`, `E`, `r`, `follow` |
| Budget | `S_tier`, `Rd`, `m_night`, `night_type`, `T`, `W_v`, `D`, `bank_in`, `bank_out` |
| Spending | `purchases[{kind, variant, mods, n, credits, route, degraded}]`, `boss_rolls`, `entity_cap_trimmed`, `pips` |
| Outcome (filled at the next dawn) | `walls_lost` per side, `units_lost_by_type`, `coins_stolen`, `crowns_dropped`, `buildings_lost`, `kills_by_source`, `last_enemy_dead_hour`, `stress`, `run_lost` |
| Derived | pressure `T/P` |

A small offline script plots `r`, pressure, stress and loss rate per island and tier. P weights and `E_ref` are regression targets (observed stress vs P), not hand-set truths.

### 9.3 Automated loop

1. **Pure-Rust unit and property tests**, next to the `rules.rs` tests:
   - `d(T/P)/dP < 0` over a grid;
   - the clamps hold;
   - N is counted once (pressure is equal across N when P = r · E for the same r);
   - `cap_total` and the bank cap hold;
   - T is continuous across an island change;
   - the same seed gives the same plan;
   - the remainder roll matches its expected distribution;
   - overflow turns into elites;
   - the worst case (VeryHard × N=6 × Last Light × max bank) stays under `entity_cap`.
2. **Offline sim.** `tools/sim/director_sim.py` (stdlib Python, [DIFFICULTY-SIM.md](DIFFICULTY-SIM.md)) is the first fit for `κ`, `g`, `k_up`, `E_ref` and `e_N`, with no game launch. It steps nights with modelled crews (weak, reference, strong, high-roll) at N = 1-8 and prints the §3.6 table and pass/fail for the targets. The Rust `director-sim` binary (D3) re-implements it against the real planning code.
3. **In-game dry runs with today's commands.**
   - Extend `wavecalc` with `director:{n, tier, power_override}` to print the plan against the live world.
   - `wavespawn`, `timescale` and `rules {force_n}` already exist.
4. **The MCP night-sim.** It needs ECOSYSTEM mods 1a, 1c and 1d: `kmp-rig mcp`, `set_time`, `spawn`, `world`, `snapshot`.
   - New commands: `director {state, force_power, force_tier, force_night_type, dump_plan}` and `director.night`. `director.night` sets the time to evening, runs at `timescale` ×8, waits for dawn and returns the dawn telemetry line.
   - Benchmark snapshots: standard kingdoms such as "archer-heavy n 20", "wall-heavy n 30" and "mixed n 45". The monarch stays idle inside the walls.
   - Batch nights per tier × N × profile through the heavy-run line, one rig batch at a time, with instances muted, listening on 127.0.0.1 only, and never grabbing focus.

### 9.4 Human playtest loop

The sim fits numbers; only people judge whether it is fun.
1. **Stephen plays real runs** (solo, then 2-3 players) at Dusk. After each island, one question: "too easy, right, too hard?" (+ any "that loss felt unfair"). The answer is logged next to `director.jsonl`.
2. **Agents read the logs** and line up felt difficulty with pressure, stress and P per night. They also sweep the whole Player.log and kmp.log, not only the reported moments.
3. **Retune only config.** If a loss felt unfair, check whether the forecast warned of it. A loss nobody was warned about is a telegraph bug, not a number bug.
4. **Repeat per tier** once Dusk feels right. Each step should feel clearly harder than the one below and still winnable by a strong crew.

### 9.5 Starting targets (guesses, for Stephen to confirm)

| Target | Value |
|---|---|
| Dusk reference crew: wall lost on a Surge | 40-60% of Surges |
| Dusk reference crew: run lost per island | 20-35% |
| Each tier step | about +10 percentage points of run loss per island for the reference crew |
| Dusk high-roll crew | still loses a wall on more than 25% of Surges |

---

## 10. Failure modes and guards

| Failure | Guard |
|---|---|
| Snowballing into god mode | `g` slope on the expected-power spine; `k_up` with a knee and `k_tail` past it; counter-weighting; Surges; overflow → elites |
| Death spiral | `k_dn` with a floor; EMA lag; Quiet nights and Surge delay; Gilded coins |
| Sandbagging, or disbanding before dawn | `k < 1` proof; EMA; coins not counted |
| Double taxing a card | count-once rule; printed threat = director input |
| Threat collapsing after sailing | schedule clock is run nights `n`, with `Rd` floored |
| Multipliers compounding | `cap_total` on the whole product; `D_max`; `entity_cap` |
| Bosses stuck at 1 by rounding | seeded remainder roll |
| Vanilla curves falling late | `n_cap` stops the slope `g` at night 80; `targetDay` never accelerated past the vanilla falloff; past night 80 threat grows only with `E_ref` |
| Mid-night changes | plan frozen at dawn; only a Greedmark director event re-plans, by day |
| "Why did we lose?" | forecast, first contact, recoloured elites, Tithe pips on every writ, `director.jsonl` |
| Route B failing | Route A fallback, then the base kind with a refund (`degraded`) |
| Client missing content | `mods_hash` join gate; Route A needs no new pools |
| Pooled field leaks | side table; restore on despawn; SO writes on an undo list |
| Save/reload | sidecar holds the tier, seed, bank, `P_lag`, `n`, surge counter, first contacts seen and any mid-night plan; the VeryHard override is re-applied after load |
| Host-only red-moon tables | not used until DIFF-LEVERS §8.2 passes |
| Stale 2.4.3 numbers | all constants in config; refit after the asset re-read |

---

## 11. Build order

The work is named by piece. Gates follow ECOSYSTEM §3-4: RC = the M5/M6 re-proof on 27314101, R3-R7 = the repo steps, M7 = the handshake milestone.

| # | Work | Needs | Gate | Content pipeline? |
|---|---|---|---|---|
| D1 | Re-read the 27314101 assets (`DifficultyData`, `Wave` curves, rampup, enemy stats) on a copy; trace the `AddEnemies` rounding helper | none | now | no |
| D2 | `director` crate module: pure planning (T, follow, bank, purchases, remainder RNG), with unit and property tests | none | now | no |
| D3 | `director-sim` offline binary: the Rust port of `tools/sim/director_sim.py` (weak, reference, strong and high-roll crews), the §3.6 table | D2 | now | no |
| D4 | Power readers (`Kingdom` sets, wall and tower levels) + probes for pikeman/worker completeness and tower HP | D1 | now (host/solo) | no |
| D5 | Hook glue: `AddEnemies` product + `cap_total`, `GetEnemies` postfix conversions, `Instantiate` postfix, side table, despawn restore, entity cap | D2, `rules.rs`, ECOSYSTEM R4a (`players` service: N and `Nf_c`) | after RC; R3 multiplexer (the director's `AddEnemies` and `GetEnemies` hooks share targets with `rules.rs`), unless they are called from inside `rules.rs`' own detours | no |
| D6 | Route A kinds (Sapper, Pilferer, Shieldbearer, Splitter first; then Hookflyer, Dusk Runner, Broodmother) and modifiers; host-side behaviour only | D5 | after RC | no |
| D7 | Tiers: VeryHard in-memory override with an undo list, tier lock, sidecar, unlock profile file | D5, ECOSYSTEM R4b (sidecar service) | after RC | no |
| D8 | `director.jsonl` + `director {set, state, dump_plan}` ctl + `wavecalc director:` | D5 | after RC | no |
| D9 | Card interface: each writ's `power_weight`, `scope`, `threat_tags` and Greedmark events from Coinfall; Tithe pips on the card face (AUGMENTS §2.7, C3) | D2 + Coinfall C1/C2 | with the draft mode | no (the card art is Coinfall's) |
| D10 | Forecast banner and pips, first-contact silhouette, elite recolour: local (solo/host) | D5, overlay primitive (ECOSYSTEM 2b) | after R3/R4 | reuses game sprites; the silhouette may need art |
| D11 | Co-op replication: `director_forecast`, `enemy_variant`, catch-up | D10, `MOD_RELIABLE` | **M7 (R7)** | no |
| D12 | MCP night-sim: `director.night`, snapshot benchmarks | D8, ECOSYSTEM 1a/1c/1d | after RC | no |
| D13 | Route B own-look kinds (Sapper, Pilferer, Shieldbearer and Hookflyer reskins; Slinger throw frames; Bannerbearer banner) | D6, ECOSYSTEM mods 3c → 5 → 6; the art decision (ECOSYSTEM Q5) | after RC (single player); M7 (co-op) | **yes** |
| D14 | Steed power term (`P_steed`) from pack `power_weight` | D4, ECOSYSTEM mod 3c/4 | with the modded steeds | yes (packs) |
| D15 | Fit and playtest loop (§9.3-9.4), per tier | D3, D8, D12 | ongoing | no |

Can run in parallel: D1-D4 now. After RC: D5 → D6, D7 and D8 side by side. D9 runs whenever the draft design lands. D13 waits only on the content pipeline: it does not block a playable, hard draft mode built on Route A.

---

## 12. Open questions for Stephen

Merged with AUGMENTS' into one list: [AUGMENTS.md §7](AUGMENTS.md#7-open-questions-for-stephen-merged-with-difficultymd). Q7-Q12 and Q15-Q18 there are this doc's (base difficulty, rubber band, fixed ladder, unlocks and rewards, both-sides Surges, Knight and Archer scaling; then the sim's three: Surge spikiness, late wave size, how far Last Light lets a normal crew go, and the Very Hard dial on Stealers). Whether a card shows its threat is settled: every writ shows its Tithe pips. The card word is settled too: writ.

---

Files read: AUGMENTS-REQUIREMENTS.md, RULES.md, ECOSYSTEM.md, ideas/STEEDS.md, research/DIFF-LEVERS.md, DIFF-THEORY.md, AUG-MECHANICS.md, ECO-API.md (plus the two candidate models). Unified with AUGMENTS.md on 2026-12-11: Greed's Tithe and the Hunger tiers were folded into this director and its ladder.

---

## Implementation notes (D2, D3)

Built: `crates/kmp-director`, a std-only library with the planning code (D2), and its `director-sim` binary (D3). `director-sim` prints the §3.6 table, `--report` prints the full sim report, and `--check` prints the target lines. Tests: `tools/build.ps1 test --package kmp-director`. `tests/parity.rs` checks the Rust sim against `tools/sim/director_sim.py`, night by night, through fixtures that `python -I tools/sim/dump_fixture.py` writes. It also checks that the printed §3.6 rows are the ones above. The sim calls the library's own follow, `S_tier`, T0, D, night-type and bank code. Only the crew model is ported line for line.

Where this doc was loose, the code takes these readings. The sim's behaviour, which §3.6 was generated from, decided each one unless DECISIONS-2026-12-11 says otherwise.

- **Night-type order**: blood moon, then Surge (forced, then scheduled or bank-triggered), then Quiet, then Standard.
  - A blood moon does not reset the Surge timer, so a Surge that falls due on a blood moon comes the next night.
  - A forced Surge on a blood moon makes the blood moon spend the bank as a Surge would.
- **Bank and Surge spend against T0**, T before `m_night`. That is what makes "a Surge is at most 1.25·T" true.
  - A blood moon banks at `spend_std`.
  - The library re-applies the cap against each night's T0 before planning (`bank_cap_each_night`, on by default). The sim caps only when it adds to the bank, so its parity config turns the option off.
  - Measured with the option on: 42 of 9,600 sim nights change, in 7 of 120 runs (six weak-crew runs and one reference run at N=8). The §3.6 table does not change.
- **Quiet after stress**: a high-stress Surge night does not buy a Quiet night, because the Surge was the warned night. This follows the sim.
  - "Two high-stress nights in a row" lengthens the current Surge interval by one night.
  - Last Light's "at most once per 12 nights" counts from the last stress-relief Quiet night.
- **Portal destroyed**: the scheduled Surge that falls due next is skipped. If the crew is owed relief, that night becomes Quiet; otherwise it is Standard. The timer then restarts.
- **Surge jitter**: each new interval is `surge_every` plus a seeded −1, 0 or +1. From Hollow Moon a Surge comes from both sides on a seeded coin flip.
- **Forecast pips** read `T_tonight = T + bank spend` (`NightPlan::t_tonight`): §4.1 gives a Surge `m_night` = 1.0 + bank spend, and §4.4 counts the night type in, so a Surge's omen reads higher than the same night as a Standard one.
- **The first dawn's EMA** takes P as it is.
- **Seeded RNG**: SplitMix64, seeded from `run_seed XOR n` with a separate stream tag for remainder rolls, purchases and Surges. Adding a roll to one stream never shifts another.
- **Purchases**:
  - First contact (§5.3 promises the kind on its first eligible night):
    - It always buys one unit when D can pay for it. The 15% cap applies only to the second unit.
    - With the sim's own D (reference crew, Gloam, N=2), every kind first appears on its intro night. The exception is Broodmother, which waits for the first blood moon with a vanilla boss, on night 43.
  - Broodmother is bought only by converting a vanilla Boss (Route A: Boss fields), so it adds no boss body.
  - Conversions are capped at `convert_max` of the TrollWeak/ToughTroll count. Broodmother conversions are capped by the vanilla Boss count instead.
  - Each elite rolls 1 to `max_mods` modifiers, uniformly, from those its step unlocks. If the budget is short, the elite drops modifiers.
  - An elite costs D `(elite_mult − 1) × base`: ×3, ×11 or ×29 extra, or ×2 for a lone Gilded. The base unit is already paid for, in `W_v` or as an append, just as a conversion pays only `variant − base`. The sim also charges ×3 extra for an elite.
  - Boss levels (+1 or +2, 15 credits a level) are bought in step 3, after the elites. Appends never include boss bodies.
  - Last Light's +1 starting level is a ladder field (`boss_start_levels`) for the hook glue to apply. The director does not pay for it.
  - Credits left after the entity cap ran out buy more elites, past `elite_share`, marked `overflow`.
  - A Splitter takes 4 places under `entity_cap`, because its 3 greedlings count.
  - Default append weights are placeholders until `[director.kinds]` exists: troll kinds 1, Squid 0.5, Crusher/Knight/Archer 0.3, new kinds 1, and Lurker 0 outside its home biome.
- **Headcount**: Greed Knight and Archer use the boss category (rate 0.15, DECISIONS 12). DECISIONS 12 is about the vanilla count factor only, so the director may still append Knights and Archers as ordinary kinds. The director's stealer dial is 1.0 (DECISIONS 16).
  - The sim keeps its own stealer dial of 2.0 and its credit-blended `cap_total`, for parity. Both are listed in DIFFICULTY-SIM §4.
- **Greedmark re-plan by day** (§3.4): `Rhythm::plan` changes the rhythm state. The hook glue keeps a copy of the state from before the dawn plan, adds the forced Surge or the Toll to it, and plans again from that copy.
- **Crate layout**: `crates/kmp-director` is the pure library. The game mod in ECOSYSTEM's layout (`kmp-mod-director`, D5) will depend on it and holds the hooks.
- **Ported scope**: only the sim's calibrated (CAL) config. Its legacy DOC config, the values before calibration, was not ported. The sim keeps the Python's crude split of credits into bodies and elites; `plan_purchases` is tested on its own, outside the sim.

## Implementation notes (D4, D5, D7, D8)

Built in `crates/kmp-loader/src/director.rs` as the `director` mod, inside the loader rather than a separate `kmp-mod-director` crate. The sidecar is the core `sidecar.rs`. STATUS.md has the live runs.

- **Gating**: the mod is off by default (`mods::default_on`). When on, it acts only in an opted-in campaign, and only on solo or the host. Opt-in is `opt_in_new` (new campaign, reign day <= 1) or ctl `set:{opt_in:true}`. A co-op client never plans; it undoes any override it applied before it joined.
- **Dawn** is the first poll (500 ms) of a new `Director.TotalDaysInReign` while the Director is playing.
  - Tonight's wave comes from `Director._events`: the day's `SpawnWave` events (2) if `ScheduleWaveToday` already ran, else its `ScheduleWave` events (4) with the arguments `ScheduleWaveToday` uses (`CurrentDayForSpawning`, `CurrentDaysSinceFirstLandingThisReign`, `CurrentIslandDays`).
  - Sides = the number of events for that wave. Each side builds the whole wave once (`GetEnemies` per `SpawnWave`).
  - The vanilla wave is priced by a dry run of the 5-argument `GetEnemies` per side, with the director's product and the same seeded remainder rolls as at dusk.
  - A day with no wave event (Recovery days) gets no plan. If a scheduled wave is built with no plan for today, a late plan is made from that build.
- **One applier**: the director's `AddEnemies` link (priority -10, outer) recovers `dial = mult / rampup` and passes `rampup x min(dial x Nf_c x tier_volume, cap_total)`. `rules.rs` sees `owns_add()` and does not multiply.
  - Stealer types use dial 1.0. Knight, Archer and Crusher take the boss category.
  - Boss, KillerBoss, GauntletBoss and Crusher get the remainder roll: the director picks `k = floor(curve x m) + roll` and passes `(k + 0.25) / curve`, which the game's banker's rounding turns back into k. A crown carrier keeps vanilla rounding. The roll seed is (run seed, n, enemy type, side build).
- **Appends**: new `EnemyBlueprint` objects copy the first blueprint's `waveID`, `waveType` and `trollRetreatAtDawn`, with `type` set, and go into the list through `List.Add`. They are split round-robin over the side builds.
  - Only TrollWeak, ToughTroll and Squid are appended, plus kinds the vanilla wave fields tonight (Lurker, Crusher, Knight, Archer) when `GetPrefab` is non-null. Other kinds get weight 0.
- **Degraded routes (§5.1)** until D6: a first contact or an append of a new kind spawns its base kind, and `credits - base` goes back to the bank. Broodmother, conversions and elites are refunded in full. Every refund is logged under `degraded`. Refunds go back through `Rhythm::bank_leftover`, so the bank grows faster than it will once D6 exists.
- **Boss levels**: the `Instantiate` postfix pops one bought level per vanilla Boss, KillerBoss or GauntletBoss in spawn order. It calls `SetStartingLevel(level + add)` and keeps the old level in a side table, restored when the boss's GameObject goes inactive (pooled) or the boss spawns again.
- **Outcome (§4.3)**: two dawn snapshots give units lost and built wall segments lost. Coins stolen and buildings lost are logged as null (not measured yet), and crowns dropped is 0.
- **D7**: the VeryHard row is the `DifficultyData` in `BiomeHolder._difficultyLevels` with `difficultyLevel` 4. Its 12 numeric fields are copied onto the campaign's row, and its 3 multipliers onto `EnemyManager`'s copies. Each field is saved once on an undo list and restored on exit; a destroyed `EnemyManager` is skipped, because its successor reads the restored asset. `CampaignSaveData.difficultyLevel` is never written.
- **Sidecar key**: `k<campaign id>`, from the core campaign registry (`sidecar.rs`, ECOSYSTEM R4b). The save holds no stable per-campaign id: `CampaignSaveData.realStartDateTime` is the day of the year the campaign object was constructed (its only writer is the constructor), the coat of arms starts at a default and the player can change it, and island 0's `IslandSaveData.realStartDateTime` is stamped at every load. So the mod mints a random id when the game creates a campaign (`GlobalSaveData.CreateNewCampaign`: restart, challenge restart) or the first time it sees a campaign in a slot with no record (a new game into an empty slot goes through `TryExpandCampaignsList`, not `CreateNewCampaign`, so it is adopted there), and keeps it in `<home>/sidecar/campaigns/p<save-folder tag>-s<slot>.json` with the campaign's start day and biome. Nothing is written into the game's save. A slot whose campaign no longer matches its record's start day and biome gets a new id. The key changes with a slot switch or restart, so the director sees every campaign switch in one launch. The old `c<day>-b<biome>` files are moved to the id key the first time their campaign is seen.
  - A file whose counters are ahead of the game (a later reign, or the same reign more than 3 nights ahead) is taken as another campaign's: the backstop for a campaign replaced in its slot while the mod was off, on the same day and in the same biome. It is kept as `<key>-prev` (one generation), and this campaign starts over, not opted in unless `opt_in_new` applies.
  - Deleting a campaign in the save-slots menu (`TryDeleteCampaignAsync`) or replacing it (`CreateNewCampaign` into its slot) deletes its files; the director never writes a deleted campaign's file back.
  - A new reign (`CampaignSaveData.reign` going up) restarts the night counter.
  - State is written at opt-in, at every dawn plan, and with every game save that succeeded (`SaveAsync` and `Save`, `sidecar.rs`). A file of an older reign restarts the night counter at load, the first reign's too (reigns count from 0).
  - A night already planned before a reload gets the product only, never a second plan.
- **Roll seed**: a dawn dry run seeds the remainder roll with the night it prices (`dry_scope(side, n)`), so the dusk build of the same night rolls the same.

## Implementation notes (the tie to Coinfall, 2026-12-12)
- Coinfall brings the director (DECISIONS 12-12 item 11): `mods::wanted` turns the mod on, `director.rs` `opt_in_with_coinfall` opts the campaign in. A campaign the director ran before keeps its tier, rhythm and bank; one it never ran starts at `[director] tier`, or at Dusk while that tier is locked.
- `[director] enabled = false` is not used in a campaign that plays Coinfall (logged once when the director becomes active there). It still holds in every other campaign.
- The dawn plan waits until Coinfall has read the campaign (`coinfall::tie` = Unknown), so a night is never planned on the no-card `E_ref` table by accident after a load.
- A new reign clears the lagged power `P_lag` as well as the night counter: the heir holds none of the lost reign's writs or army and is not billed for them.
- In a session `P_card` is the host's reading over the players present: the kingdom's writs once, each personal hand under the carry guard, players who are away left out.
