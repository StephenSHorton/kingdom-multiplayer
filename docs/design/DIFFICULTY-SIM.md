# DIFFICULTY-SIM: director simulation and calibration

Status: design, 2026-12-11. Nothing here is built. This doc calibrates [DIFFICULTY.md](DIFFICULTY.md) with an offline sim, `tools/sim/director_sim.py` (stdlib Python, deterministic). It is the first pass of DIFFICULTY §9.3 step 2 (the `director-sim` binary, D3, stays the Rust version of this).

```
python -I tools/sim/director_sim.py            # full report (the "Generated" sections below)
python -I tools/sim/director_sim.py --check    # pass/fail for targets (a)-(d), both configs
```

**The crew model is invented, not telemetry.** It is a plausible Kingdom economy plus the AUGMENTS draft cadence (below), so the values here are a starting fit with the right shape. E_ref, e_N and κ must be refit from `director.jsonl` once real runs exist (DIFFICULTY §9). The sensitivity table at the end shows what happens if real crews grow 20% slower or 25% faster than the model.

---

## Plain English (for Stephen)

- **As written, the difficulty broke in three ways.** The top step was lost by about night 34 even for a strong crew. The rubber band hit its ceiling by night 10, because the guess for "expected power" was far below what a normal crew holds. From then on, extra cards added no threat. Six or eight players also got easier nights than two.
- **The fix ties Greed's schedule to the power a normal crew is expected to have, plus a slow climb on top.** Each step up the ladder only makes that climb steeper. A crew that keeps pace stays in "hard, losing some walls" on Dusk through night 60. Last Light is lost around night 42 for a normal crew and night 49 for a strong one.
- **The rubber band now works the whole run.** A normal crew sits in the middle of it. A strong crew is about 10-15% better off. A lucky, rolling build is about 17% better off and still climbing. Past the band's knee, every card still adds some threat, so a card never becomes free.
- **More players are counted once, with one curve on both sides.** Pressure stays within ±7% from 1 to 8 players. The body count from the VeryHard dial and the player factor together is capped at ×3.0. Anything over that cap becomes tougher enemies, not more of them.
- **Open for you:** Surge nights spike to about 1.6× a normal night. With the any-crown loss rule, those spikes are where runs end. The sim can't tell whether a warned 2.5 night is survivable; your first playtests answer that (DIFFICULTY §9.5).

---

## 1. Chosen values

| Key | Was (DIFFICULTY.md) | Chosen | Why |
|---|---|---|---|
| Spine `S_tier(n)` | `c0 · g^(n·speed)` | **`κ · E_ref(n) · g_tier^(n−1)`** | The spine follows expected power, so `g` is pure pressure slope. A plain exponential cannot follow a crew whose power grows in island steps: pressure fell to 0.4 on island 2 and then exploded (DOC tables). |
| `c0` | 30 | **replaced by `κ` = 1.15** credits per expected power point | `κ` is threat per point. Dusk starts 15% above par, against the power a crew actually has standing at night. |
| Index anchor ("par") | reference night 1 | **0.8 credits per standing power point** | The pressure index is `standard-night threat / standing P / par`. 1.00 = even. DIFFICULTY's own lines are kept: about 1.3 = losing walls regularly, about 2.0 = losing. |
| `speed` | 1.0 / 1.0 / 1.0 / 1.05 / 1.1 / 1.15 | **dropped** (always 1) | It was the hidden term in finding 1. `g` alone carries slope. |
| `g` Dusk → Last Light | 1.055, 1.06, 1.06, 1.063, 1.066, 1.07 | **1.0025, 1.0045, 1.0055, 1.0065, 1.0075, 1.0085** | `g` now only multiplies on top of `E_ref`. |
| `E_ref(n)` | `20 · 1.05^n` | **a table** (Generated: fitted tables), every night 1-80, flat after 80 up to `n_cap` | It was 2-4× below a reference crew's P by night 10-30, so r was about 1.7-2.2 and follow was pinned from night 11. The table is the tier-0 reference crew's `P_lag` (N=2), smoothed and monotone. `P_lag` is what `r` uses. |
| `k_up` | 0.5 / 0.5 / 0.6 / 0.65 / 0.7 / 0.8 | **0.5 / 0.5 / 0.6 / 0.65 / 0.7 / 0.75** | At Last Light, 0.8 left a strong crew almost no edge (a 0.98× ratio). |
| `ceil` | 1.35 … 1.5, hard clamp | **becomes the knee** (same values) + **`k_tail` = 0.25** above it + **`ceil_hard` = 2.0** | A hard clamp lets a rolling build grow untaxed (finding 3). Above the knee every point still adds a quarter of its weight. `ceil_hard` is a safety bound only; the sim never reaches it. |
| `floor`, `k_dn` | 0.85-0.92, 0.25 | unchanged | The weak crew sits on the `k_dn` branch (r 0.55-0.75) and never reaches the floor. |
| `e_N(N)` | `1 + 0.35·(N−2)` | **`1 + 0.23·(N−2)` for N ≥ 2, 0.72 solo**, uncapped | Fitted from the crew model: personal writs come N per draft, kingdom writs one per draft, and income grows about √N. |
| Headcount on T | `Nf` (rules.rs regular) · `solo` 0.85 | **`e_N(N)`** on T, the same curve as on E; `solo` dropped (folded into `e_N(1)`) | N cancels in T/E, so pressure is equal across N by construction (finding 4). `rules.rs` keeps shaping only the vanilla bodies (`W_v`), which the director subtracts. |
| Count cap | `vanilla(dial × rampup) × min(Nf × vol, cap_total)` | **`rampup × min(dial × Nf × vol, cap_total)`**, `cap_total` = 3.0, per category with its own `Nf` (regular, boss, stealer) | The VeryHard dial now sits inside the min (finding 2). At N=6 the uncapped regular product is 2.0 × 2.0 = 4.0; it is capped to 3.0. |
| Director appends | bounded by `entity_cap` | unchanged, plus: **appends never add Stealers, and add bosses only as levels on existing bosses** | Keeps rules.rs' boss rate (0.15) and stealer rate (0) for bodies (finding 4). |
| `rd_floor` | 0.6 | **0.8** | Writs and most of the army sail with the crew, so standing P drops only about 25% on landing. A 0.6 floor eased about 40% and dropped pressure to 0.4. |
| Surge `m_night` | 1.6 + bank spend | **1.0 + bank spend** (bank spend ≤ 0.6·T, so a Surge is at most 1.6·T) | The bank is the Surge. 1.6 on top of the bank double-counted it and spiked to about 2.2·T. |
| Everything else | | unchanged | `q_floor` 0.15, `ema` 0.5, `entity_cap` 160, `bank_cap` 1.5, `surge_every`, elite shares |

Per-tier table (CAL):

| # | Step | `g` | `k_up` | knee (`ceil`) | `floor` | `surge_every` |
|---|---|---|---|---|---|---|
| 0 | Dusk | 1.0025 | 0.50 | 1.35 | 0.85 | 6 |
| 1 | Nightfall | 1.0045 | 0.50 | 1.35 | 0.85 | 6 |
| 2 | Gloam | 1.0055 | 0.60 | 1.40 | 0.87 | 6 |
| 3 | Blackwater | 1.0065 | 0.65 | 1.40 | 0.88 | 5 |
| 4 | Hollow Moon | 1.0075 | 0.70 | 1.45 | 0.90 | 4 |
| 5 | Last Light | 1.0085 | 0.75 | 1.50 | 0.92 | 4 |

Follow (CAL):

```
r < 1:              follow = max(1 + k_dn·(r−1), floor)
1 ≤ r ≤ r_knee:     follow = 1 + k_up·(r−1)                 r_knee = 1 + (ceil−1)/k_up
r > r_knee:         follow = min(ceil + k_tail·(r − r_knee), ceil_hard)
```

The safety proof (DIFFICULTY §3.3) still holds: every branch has slope < 1 in r, so more power always means relatively easier nights.

**Tithe pips and the forecast** (finding 8) use the same branch:
- **Pips** = `round_half_up(k_now · power_weight / 1.5)`, where `k_now` is the slope of the branch the crew is on at the last dawn: `k_dn`, `k_up` or `k_tail`, and 0 only at `floor` or `ceil_hard`. That is the threat the card really adds. A Gem writ shows 2 pips at Dusk in the middle of the band and 1 above the knee.
- **Forecast pips** come from tonight's pressure index `π = T_tonight / (P_lag · par)`: 1 pip below 1.0, 2 below 1.3, 3 below 1.6, 4 below 2.0, 5 at 2.0 or more.

## 2. Targets: pass/fail

| Target | DOC (as written) | CAL (chosen) |
|---|---|---|
| (a) keeping-pace crew in ~1.2-1.6 through night 60 at Dusk; harder per tier; Last Light survivable for a strong crew to about night 45-60 | FAIL: Dusk ref 0.40-1.62 (island 2 collapses, then explodes); Last Light strong crew lost at night 34 | **PASS**: Dusk ref 1.39-1.59 on nights 20-60 (1.16-1.48 on the eased nights after a landing); tiers strictly ordered; Last Light: ref lost at night 42, strong at 49 |
| (b) rubber band not pinned before ~night 25 for a reference crew | FAIL: ref pinned at night 10-11 on every tier, strong at 9 | **PASS**: ref and strong never reach the knee; the high-roll crew reaches it at night 17-18 on Dusk to Gloam and keeps paying `k_tail` |
| (c) pressure roughly equal across N | FAIL: max/min 1.55 across N=1..8 | **PASS**: max/min 1.13 on any night 10-60 (within ±7%); the drift is slow, with bigger crews slightly harder late |
| (d) `cap_total` binds the whole count multiplier, dial included | FAIL: count multiplier reaches 3.61 (blend) / 4.0 (regular) at N=6-8 | **PASS**: capped at 3.0; bodies scale with crew power (N=6 about 1.85× N=2, against 1.94× the power) and stay under `entity_cap` 160 |

Crew pressure at Dusk, N=2 (CAL, from the tables below): a weak crew crosses 2.0 at night 24 (it loses early), the reference crew sits at 1.2-1.6, a strong crew sits about 10% under the reference, and a high-roll crew about 17% under. No crew drops below 1.0 after island 1, so a high roll still feels the climb.

## 3. The critic's findings: what the sim says

1. **Speed term** (finding 1). Reproduced: DOC has Last Light crossing the 2.0 line at night 30 (ref) and 34 (strong). `speed` is dropped and `g` re-fit. Strong at Last Light now lasts to night 49.
2. **`cap_total` never binds** (finding 2). Reproduced: the DOC count multiplier is `dial × min(Nf, 3.0)` = 3.5-3.6 at N=6-8 (4.0 on regular kinds alone). With the dial inside the min, it caps at 3.0. The excess credits stay in the director's budget and are spent quality-first (DIFFICULTY §3.5). Appended bodies are bounded by `entity_cap`, and the overflow becomes elites.
3. **The rubber band pins early** (finding 3). Reproduced: DOC r = 1.70 for the reference crew at night 10 (`P_lag` 55 vs `E` 33), pinned at 1.35. The cause is `E_ref`, not the P weights: army, walls and writs give about 55 points by night 10 and 180 by night 30 for a plain crew. `E_ref` is now that curve. The knee plus `k_tail` keeps pips truthful above it.
4. **Top-up headcount** (finding 4). With `e_N` on T, the top-up no longer applies a regular `Nf` to the whole wave. The boss and stealer rates survive because appends never add Stealers and add bosses only as levels on existing bosses. For reference, the credit-weighted `Nf` blend is 1.90 / 1.77 (standard / blood moon) at N=6, against the regular 2.0. The sim uses the blend for `W_v`. The fitted `e_N` (0.23 per extra player) is close to `rules.rs`' 0.25 up to N=6, so vanilla bodies and the director's target grow together. At N=8, `Nf` stops at 2.0 while `e_N` is 2.38, and the director tops up the difference.
5. **Finding 6** (counter-weight) is a doc fix, with no sim numbers: the weight becomes `1 + 0.75 × share`, which reaches the ×1.75 cap at share 1.0.

The values above are written into DIFFICULTY.md (§3.2-3.6, §4.1, §4.4, §6, §7, §9.1) in the same commit as the doc-only fixes, which need no sim:
- **5** (crowns): Pilferer and Dusk Runner carry `no_crown`. Their loot skips crowns, they never target a monarch, and their hits on a monarch are dropped (DIFFICULTY §5.2).
- **7** (Crown screens): a Crown screen needs one eligible Crown writ, not three. Slots left over are filled with Gems, so the launch set's bonus Crown screen is 2 Crowns + 1 Gem (AUGMENTS §2.3).
- **8**: the forecast pips have a formula (§4.4); behaviour kinds are listed (§5.2); Full replaces Raised (8 in all); the Saddle threshold is booked as personal weight; destroying a portal skips only *scheduled* Surges, not a forced one (§4.5); pips follow the live branch, `k_now` (§3.4).
- **9** (OFFSCREEN-PLAYERS): the rest state is a palette darken or a 50% ordered dither. No alpha.
- **10** (ECOSYSTEM): `director` and `coinfall` are in the mod list, the layout and the dependency summary. Mod 6 no longer claims the director reads `coop-rules`. The sidecar service is its own step (R4b), and its folder is marked open in §2.6 and DIFFICULTY §5.5.

## 4. Crew model (assumptions; all invented)

| Part | Model |
|---|---|
| Islands | 18 run nights each (landings on nights 1, 19, 37, 55, 73). Blood moons on island days 7 and 14. First winter dawn on day 10. |
| Drafts | AUGMENTS §2.1 triggers: landing, the dawn after a blood moon, the dawn after a portal falls (weak 0, ref 1, strong 2, high-roll 3 per island), the first winter dawn, the drought guard (5 dawns). One per dawn; owed drafts queue. That gives 5-7 per island. |
| Picks | Each draft: one kingdom writ plus one personal writ per player. Expected `power_weight` from the AUGMENTS §2.3 tier odds (Copper 3, Gem 6, Crown 10). Crown screens from island 2 on. The crew's gem shift is −0.10 / 0 / +0.10 / +0.25. The weak crew skips 20%. |
| Hand | Personal hand cap 7: keep the best 7. Carry guard not hit (equal players). |
| Banners | Kingdom writs split by focus (0.30 / 0.45 / 0.60 / 0.80) over 6 Banners. Raised (3) +4. **Full (5) +8 replaces Raised** (finding 8). |
| Income | `(6 + 0.5·min(day,16) + 3·island) × skill × √(N/2) × tier economy × (1 + 0.02 per kingdom writ)` coins a day. Skill is 0.7 / 1.0 / 1.3 / 1.7. Tier economy is ×0.85 from Blackwater and ×0.72 at Last Light. |
| Spending | 55% army at 3 coins a point, 35% defence at 2 coins a point. Defence room is `(40 + 30·island, capped at island 3) × √(N/2)`; the overflow goes to army. |
| Landing | The boat carries 75% of the army. The new island starts at 15% of the old defence (at least 4). Writs carry. |
| Attrition | Army loses `1.5% + 5% × (night pressure − 1.1)` a night, and defence `3% × (night pressure − 1.2)`. This is the feedback that makes a falling-behind crew lose faster. |
| Vanilla wave | Normal credits `3 + 1.2·d + 0.03·d² + 2·island`. Rampup 0.2 → 1.0 over 5 days (1.0 on island 1). VeryHard dial blend ×1.85 (×1.60 on blood moons, which also get ×1.3 credits). Credit shares regular / boss / stealer: 0.80 / 0.17 / 0.03 standard, 0.50 / 0.45 / 0.05 blood moon. |
| Bodies | About 2.2 credits per vanilla body. Elites first (the tier's elite share, ×3 extra credits). Appends at 3 credits a body, or 9 once the overflow rule applies (≥ 6 × 14 credits left). Capped by `entity_cap`; the overflow becomes elites. |

**Pressure index.** `π = max(T0, W_v + q_floor·T0) / P_standing / par`: what a Standard night would field (before night type and banking) against the power standing that night. The peak table is the same for the night actually fought (Surge, Quiet, blood moon). "Lose line crossed" is the first night from night 5 with π ≥ 2.0 (night 1 is skipped because vanilla VeryHard's own opening wave already sits at 1.5).

## 5. Open after this pass

- **Surge peaks.** On Dusk the reference crew's Surge and blood-moon nights reach 2.3-2.7, about 1.6-1.7× its standard nights. Under any-crown loss, those nights decide runs. Either that is right with a day's warning, or the Surge spend cap drops from 0.6·T to about 0.4·T on the lower steps. Stephen's first playtests decide this (DIFFICULTY §9.5: a wall lost on 40-60% of Surges).
- **Bigger crews drift slightly harder late** (N=8 is about 1.10× N=2 by night 60). That is small, but `e_N` could become a table per run phase once telemetry exists.
- **Last Light's economy squeeze** keeps even a strong crew under `E_ref` (r ≈ 1.0), so the step is carried by its lower `E` and its slope. That is intended: the economy rule is the step's identity.
- **Quality is priced in credits only.** Elites are counted at their credit price; whether a ×4-credit elite really is four greedlings of threat is a telemetry question.

---

## Generated output

Everything below is pasted verbatim from `python -I tools/sim/director_sim.py`. Re-run it after any change to the script and replace this section.

<!-- generated by: python -I tools/sim/director_sim.py -->
## Generated: fitted tables

E_ref (tier-0 reference crew, N=2, smoothed P_lag), every 5 nights:

| n | 1 | 6 | 11 | 16 | 21 | 26 | 31 | 36 | 41 | 46 | 51 | 56 | 61 | 66 | 71 | 76 | 80 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| E_ref | 5 | 28 | 64 | 103 | 122 | 144 | 183 | 205 | 208 | 240 | 280 | 283 | 290 | 331 | 355 | 355 | 355 |

e_N fitted from the crew model (mean P_lag(N)/P_lag(2) over nights 10-60) vs the closed form 1 + 0.23(N-2) (0.72 solo), and the old forms:

| N | fitted e_N | closed form | old e_N 1+0.35(N-2) | rules.rs Nf regular | Nf blend std / blood |
|---|---|---|---|---|---|
| 1 | 0.72 | 0.72 | 1.00 | 1.00 | 1.00 / 1.00 |
| 2 | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 / 1.00 |
| 4 | 1.49 | 1.46 | 1.70 | 1.50 | 1.45 / 1.39 |
| 6 | 1.94 | 1.92 | 2.40 | 2.00 | 1.90 / 1.77 |
| 8 | 2.37 | 2.38 | 3.10 | 2.00 | 1.95 / 1.91 |

## Generated: DOC (as written)

### Checks

- (a) **FAIL**: Dusk ref pressure n20-60 in [0.71, 1.62] (want 1.2-1.6 +-0.05; eased landing nights 0.40-1.33); tiers ordered: True; Last Light strong crew crosses 2.0 at night 34 (want >= 45)
- (b) **FAIL**: first night at the knee/ceiling per tier: ref [11, 11, 10, 11, 11, 11]; strong [9, 9, 9, 9, 9, 10]; high-roll [8, 8, 8, 8, 8, 9] (want ref and strong none before 25; None = never)
- (c) **FAIL**: max/min pressure over N=1..8 on any night 10-60, ref crew Dusk = 1.55 (want <= 1.15)
- (d) **FAIL**: max count multiplier used 3.61 (uncapped 3.61, cap_total 3.0); max bodies any tier/N 160 (entity_cap 160)

### Standard-night pressure, reference crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 2.57 | 2.58 | 2.64 | 2.82 | 2.91 | 3.12 |
| 10 | 0.72 | 0.75 | 0.78 | 0.88 | 0.96 | 1.09 |
| 20 | 0.40 | 0.45 | 0.46 | 0.55 | 0.64 | 0.81 |
| 30 | 0.73 | 0.84 | 0.87 | 1.12 | 1.44 | 2.06 |
| 45 | 1.05 | 1.31 | 1.35 | 1.82 | 2.45 | 3.57 |
| 60 | 1.62 | 2.21 | 2.22 | 3.51 | 5.45 | 9.55 |
| 80 | 4.03 | 6.60 | 6.71 | 11.76 | 20.83 | 39.71 |
| lose line (2.0) crossed | 68 | 60 | 60 | 48 | 42 | 30 |

### Standard-night pressure, strong crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 2.35 | 2.36 | 2.41 | 2.60 | 2.68 | 2.91 |
| 10 | 0.61 | 0.64 | 0.66 | 0.76 | 0.84 | 1.02 |
| 20 | 0.33 | 0.36 | 0.38 | 0.46 | 0.53 | 0.68 |
| 30 | 0.57 | 0.66 | 0.68 | 0.89 | 1.13 | 1.61 |
| 45 | 0.97 | 1.21 | 1.26 | 1.73 | 2.35 | 3.48 |
| 60 | 1.38 | 1.88 | 1.88 | 3.00 | 4.70 | 8.20 |
| 80 | 3.13 | 5.21 | 5.37 | 9.82 | 17.86 | 34.25 |
| lose line (2.0) crossed | 77 | 61 | 61 | 51 | 42 | 34 |

### Standard-night pressure, weak crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 2.84 | 2.85 | 2.92 | 3.09 | 3.18 | 3.38 |
| 10 | 0.82 | 0.86 | 0.88 | 0.96 | 1.04 | 1.16 |
| 20 | 0.57 | 0.63 | 0.65 | 0.74 | 0.85 | 1.02 |
| 30 | 0.93 | 1.08 | 1.12 | 1.39 | 1.72 | 2.26 |
| 45 | 1.29 | 1.62 | 1.62 | 2.27 | 3.13 | 4.76 |
| 60 | 2.28 | 3.15 | 3.15 | 5.24 | 8.28 | 14.17 |
| 80 | 6.45 | 9.51 | 9.84 | 17.36 | 29.71 | 56.38 |
| lose line (2.0) crossed | 60 | 53 | 53 | 42 | 36 | 25 |

### Peak night pressure (Surge, blood moon), reference crew, N=2

| n window | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1-20 | 2.30 | 2.31 | 2.36 | 2.52 | 2.59 | 2.78 |
| 21-40 | 1.62 | 1.94 | 2.02 | 2.63 | 3.22 | 5.00 |
| 41-60 | 3.31 | 4.54 | 4.57 | 4.71 | 7.05 | 11.99 |
| 61-80 | 7.59 | 12.04 | 12.12 | 25.86 | 39.17 | 75.96 |

### Rubber band at Dusk, N=2: r = P_lag/E and follow

| crew | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak r (follow) | 0.24 (0.85) | 1.27 (1.13) | 1.40 (1.20) | 1.46 (1.23) | 0.90 (0.98) | 0.51 (0.88) | 0.20 (0.85) |
| ref r (follow) | 0.24 (0.85) | 1.70 (1.35) | 2.19 (1.35) | 2.08 (1.35) | 1.34 (1.17) | 0.77 (0.94) | 0.31 (0.85) |
| strong r (follow) | 0.24 (0.85) | 1.99 (1.35) | 2.76 (1.35) | 2.60 (1.35) | 1.64 (1.32) | 0.94 (0.99) | 0.40 (0.85) |
| high r (follow) | 0.24 (0.85) | 2.43 (1.35) | 3.36 (1.35) | 3.13 (1.35) | 1.97 (1.35) | 1.14 (1.07) | 0.50 (0.88) |
| ref P_lag / E | 5 / 21 | 55 / 33 | 116 / 53 | 180 / 86 | 240 / 180 | 289 / 374 | 311 / 991 |

### Rubber band at Last Light, N=2

| crew | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak r (follow) | 0.24 (0.92) | 1.09 (1.07) | 1.23 (1.19) | 1.21 (1.17) | 0.69 (0.92) | 0.37 (0.92) | 0.17 (0.92) |
| ref r (follow) | 0.24 (0.92) | 1.48 (1.38) | 1.95 (1.50) | 1.72 (1.50) | 1.03 (1.03) | 0.55 (0.92) | 0.24 (0.92) |
| strong r (follow) | 0.24 (0.92) | 1.71 (1.50) | 2.43 (1.50) | 2.15 (1.50) | 1.22 (1.18) | 0.64 (0.92) | 0.27 (0.92) |
| high r (follow) | 0.24 (0.92) | 2.06 (1.50) | 2.93 (1.50) | 2.57 (1.50) | 1.41 (1.33) | 0.70 (0.93) | 0.29 (0.92) |
| ref P_lag / E | 5 / 21 | 48 / 33 | 103 / 53 | 149 / 86 | 185 / 180 | 207 / 374 | 235 / 991 |

### First night the rubber band reaches its knee/ceiling (N=2)

| crew | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| weak | 16 | 16 | 16 | never | never | never |
| ref | 11 | 11 | 10 | 11 | 11 | 11 |
| strong | 9 | 9 | 9 | 9 | 9 | 10 |
| high | 8 | 8 | 8 | 8 | 8 | 9 |

### Pressure across N, reference crew, Dusk

| N | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 | max/min over N, n 10-60 |
|---|---|---|---|---|---|---|---|---|
| 1 | 2.41 | 0.71 | 0.46 | 0.80 | 1.03 | 1.73 | 4.43 | |
| 2 | 2.57 | 0.72 | 0.40 | 0.73 | 1.05 | 1.62 | 4.03 | |
| 4 | 3.41 | 0.66 | 0.39 | 0.73 | 0.99 | 1.65 | 4.48 | |
| 6 | 4.17 | 0.65 | 0.39 | 0.74 | 0.98 | 1.70 | 4.85 | |
| 8 | 3.90 | 0.51 | 0.31 | 0.59 | 0.78 | 1.38 | 3.82  1.55 |

### Bodies and the count cap, reference crew, Dusk

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2) | bodies n 30 (vs N=2) | bodies n 60 (vs N=2) | bodies n 80 (vs N=2) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 16 (x0.73) | 50 (x0.81) | 137 (x0.86) | 93 (x0.87) | 0 |
| 2 | 1.85 | 1.85 | 22 (x1.00) | 62 (x1.00) | 160 (x1.00) | 107 (x1.00) | 0 |
| 4 | 2.68 | 2.68 | 31 (x1.40) | 92 (x1.49) | 160 (x1.00) | 160 (x1.49) | 0 |
| 6 | 3.51 | 3.51 | 39 (x1.79) | 122 (x1.98) | 160 (x1.00) | 160 (x1.49) | 476 |
| 8 | 3.61 | 3.61 | 38 (x1.75) | 120 (x1.96) | 160 (x1.00) | 160 (x1.49) | 483 |

### Bodies and the count cap, reference crew, Last Light

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2) | bodies n 30 (vs N=2) | bodies n 60 (vs N=2) | bodies n 80 (vs N=2) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 15 (x0.71) | 45 (x1.25) | 134 (x0.86) | 160 (x1.00) | 3999 |
| 2 | 1.85 | 1.85 | 21 (x1.00) | 36 (x1.00) | 156 (x1.00) | 160 (x1.00) | 4940 |
| 4 | 2.68 | 2.68 | 29 (x1.35) | 52 (x1.45) | 160 (x1.02) | 160 (x1.00) | 8125 |
| 6 | 3.51 | 3.51 | 36 (x1.68) | 102 (x2.85) | 160 (x1.02) | 160 (x1.00) | 11310 |
| 8 | 3.61 | 3.61 | 34 (x1.62) | 102 (x2.83) | 160 (x1.02) | 160 (x1.00) | 11315 |

## Generated: CAL (calibrated)

### Checks

- (a) **PASS**: Dusk ref pressure n20-60 in [1.39, 1.59] (want 1.2-1.6 +-0.05; eased landing nights 1.16-1.48); tiers ordered: True; Last Light strong crew crosses 2.0 at night 49 (want >= 45)
- (b) **PASS**: first night at the knee/ceiling per tier: ref [None, None, None, None, None, None]; strong [None, None, None, None, None, None]; high-roll [18, 18, 17, None, None, None] (want ref and strong none before 25; None = never)
- (c) **PASS**: max/min pressure over N=1..8 on any night 10-60, ref crew Dusk = 1.13 (want <= 1.15)
- (d) **PASS**: max count multiplier used 3.00 (uncapped 3.61, cap_total 3.0); max bodies any tier/N 160 (entity_cap 160)

### Standard-night pressure, reference crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 1.48 | 1.48 | 1.48 | 1.55 | 1.55 | 1.62 |
| 10 | 1.22 | 1.24 | 1.25 | 1.34 | 1.36 | 1.45 |
| 20 | 1.18 | 1.23 | 1.26 | 1.33 | 1.35 | 1.42 |
| 30 | 1.43 | 1.52 | 1.57 | 1.72 | 1.79 | 1.94 |
| 45 | 1.48 | 1.64 | 1.72 | 1.90 | 2.00 | 2.19 |
| 60 | 1.59 | 1.83 | 1.96 | 2.21 | 2.37 | 2.63 |
| 80 | 1.67 | 2.02 | 2.18 | 2.52 | 2.83 | 3.22 |
| lose line (2.0) crossed | > 80 | 78 | 61 | 48 | 42 | 42 |

### Standard-night pressure, strong crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 1.35 | 1.35 | 1.35 | 1.43 | 1.43 | 1.51 |
| 10 | 1.12 | 1.14 | 1.16 | 1.22 | 1.24 | 1.28 |
| 20 | 1.08 | 1.12 | 1.16 | 1.22 | 1.26 | 1.30 |
| 30 | 1.26 | 1.33 | 1.41 | 1.51 | 1.57 | 1.66 |
| 45 | 1.35 | 1.48 | 1.58 | 1.71 | 1.80 | 1.93 |
| 60 | 1.43 | 1.63 | 1.77 | 1.96 | 2.09 | 2.29 |
| 80 | 1.48 | 1.77 | 1.97 | 2.21 | 2.43 | 2.73 |
| lose line (2.0) crossed | > 80 | > 80 | > 80 | 64 | 60 | 49 |

### Standard-night pressure, weak crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 1.64 | 1.64 | 1.64 | 1.70 | 1.70 | 1.76 |
| 10 | 1.55 | 1.58 | 1.60 | 1.71 | 1.74 | 1.88 |
| 20 | 1.75 | 1.82 | 1.86 | 1.94 | 2.02 | 2.20 |
| 30 | 1.93 | 2.06 | 2.13 | 2.33 | 2.45 | 2.73 |
| 45 | 2.09 | 2.30 | 2.42 | 2.66 | 2.85 | 3.21 |
| 60 | 2.29 | 2.62 | 2.81 | 3.14 | 3.42 | 3.89 |
| 80 | 2.38 | 2.86 | 3.14 | 3.56 | 4.09 | 4.73 |
| lose line (2.0) crossed | 24 | 19 | 19 | 14 | 7 | 7 |

### Peak night pressure (Surge, blood moon), reference crew, N=2

| n window | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1-20 | 1.77 | 1.84 | 1.89 | 1.91 | 1.85 | 2.02 |
| 21-40 | 2.28 | 2.43 | 2.52 | 2.65 | 2.68 | 3.09 |
| 41-60 | 2.55 | 2.93 | 3.14 | 3.26 | 3.22 | 3.61 |
| 61-80 | 2.72 | 3.28 | 3.48 | 4.04 | 4.21 | 4.78 |

### Rubber band at Dusk, N=2: r = P_lag/E and follow

| crew | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak r (follow) | 1.00 (1.00) | 0.73 (0.93) | 0.59 (0.90) | 0.67 (0.92) | 0.64 (0.91) | 0.63 (0.91) | 0.63 (0.91) |
| ref r (follow) | 1.00 (1.00) | 0.99 (1.00) | 0.96 (0.99) | 1.00 (1.00) | 1.00 (1.00) | 0.99 (1.00) | 0.99 (1.00) |
| strong r (follow) | 1.00 (1.00) | 1.16 (1.08) | 1.22 (1.11) | 1.27 (1.13) | 1.22 (1.11) | 1.22 (1.11) | 1.26 (1.13) |
| high r (follow) | 1.00 (1.00) | 1.42 (1.21) | 1.49 (1.24) | 1.52 (1.26) | 1.47 (1.24) | 1.47 (1.24) | 1.55 (1.27) |
| ref P_lag / E | 5 / 5 | 55 / 56 | 114 / 119 | 175 / 174 | 231 / 232 | 281 / 284 | 353 / 355 |

### Rubber band at Last Light, N=2

| crew | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak r (follow) | 1.00 (1.00) | 0.64 (0.92) | 0.53 (0.92) | 0.57 (0.92) | 0.55 (0.92) | 0.54 (0.92) | 0.52 (0.92) |
| ref r (follow) | 1.00 (1.00) | 0.86 (0.97) | 0.85 (0.96) | 0.86 (0.96) | 0.85 (0.96) | 0.82 (0.96) | 0.79 (0.95) |
| strong r (follow) | 1.00 (1.00) | 1.00 (1.00) | 1.07 (1.05) | 1.07 (1.05) | 1.02 (1.02) | 0.98 (1.00) | 0.97 (0.99) |
| high r (follow) | 1.00 (1.00) | 1.21 (1.16) | 1.29 (1.22) | 1.25 (1.19) | 1.17 (1.13) | 1.11 (1.08) | 1.10 (1.07) |
| ref P_lag / E | 5 / 5 | 48 / 56 | 102 / 119 | 149 / 174 | 197 / 232 | 234 / 284 | 280 / 355 |

### First night the rubber band reaches its knee/ceiling (N=2)

| crew | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| weak | never | never | never | never | never | never |
| ref | never | never | never | never | never | never |
| strong | never | never | never | never | never | never |
| high | 18 | 18 | 17 | never | never | never |

### Pressure across N, reference crew, Dusk

| N | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 | max/min over N, n 10-60 |
|---|---|---|---|---|---|---|---|---|
| 1 | 1.61 | 1.24 | 1.21 | 1.44 | 1.46 | 1.55 | 1.60 | |
| 2 | 1.48 | 1.22 | 1.18 | 1.43 | 1.48 | 1.59 | 1.67 | |
| 4 | 1.89 | 1.21 | 1.14 | 1.42 | 1.51 | 1.66 | 1.79 | |
| 6 | 1.96 | 1.21 | 1.12 | 1.42 | 1.53 | 1.69 | 1.85 | |
| 8 | 1.87 | 1.21 | 1.11 | 1.42 | 1.54 | 1.72 | 1.90  1.13 |

### Bodies and the count cap, reference crew, Dusk

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2) | bodies n 30 (vs N=2) | bodies n 60 (vs N=2) | bodies n 80 (vs N=2) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 16 (x0.75) | 41 (x0.78) | 59 (x0.77) | 33 (x0.84) | 0 |
| 2 | 1.85 | 1.85 | 21 (x1.00) | 52 (x1.00) | 77 (x1.00) | 40 (x1.00) | 0 |
| 4 | 2.68 | 2.68 | 31 (x1.49) | 76 (x1.46) | 113 (x1.47) | 58 (x1.46) | 0 |
| 6 | 3.51 | 3.00 | 40 (x1.91) | 96 (x1.85) | 144 (x1.87) | 71 (x1.78) | 0 |
| 8 | 3.61 | 3.00 | 48 (x2.30) | 114 (x2.20) | 160 (x2.08) | 80 (x2.03) | 0 |

### Bodies and the count cap, reference crew, Last Light

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2) | bodies n 30 (vs N=2) | bodies n 60 (vs N=2) | bodies n 80 (vs N=2) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 15 (x1.00) | 25 (x0.70) | 44 (x0.77) | 40 (x0.80) | 0 |
| 2 | 1.85 | 1.85 | 15 (x1.00) | 35 (x1.00) | 57 (x1.00) | 50 (x1.00) | 0 |
| 4 | 2.68 | 2.68 | 22 (x1.47) | 53 (x1.50) | 84 (x1.47) | 73 (x1.46) | 0 |
| 6 | 3.51 | 3.00 | 30 (x2.00) | 64 (x1.83) | 106 (x1.87) | 91 (x1.83) | 0 |
| 8 | 3.61 | 3.00 | 39 (x2.56) | 75 (x2.13) | 127 (x2.23) | 106 (x2.14) | 0 |

## Generated: crew power (CAL, Dusk)

| crew (N=2, Dusk) | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak: P (card/army/def) | 5 (0/4/3) | 47 (24/12/12) | 71 (50/17/7) | 124 (79/23/21) | 157 (109/29/22) | 181 (129/35/21) | 229 (162/43/32) |
| ref: P (card/army/def) | 5 (0/4/3) | 63 (32/17/18) | 117 (83/28/9) | 183 (108/43/33) | 243 (156/58/35) | 287 (186/69/33) | 361 (228/91/53) |
| strong: P (card/army/def) | 5 (0/4/3) | 75 (35/22/22) | 143 (96/41/11) | 234 (131/63/44) | 297 (173/85/48) | 353 (207/102/46) | 458 (260/139/74) |
| high: P (card/army/def) | 5 (0/5/4) | 90 (39/29/29) | 175 (109/59/13) | 281 (142/89/56) | 356 (182/126/60) | 427 (217/157/56) | 563 (273/215/92) |

## Generated: sensitivity (crew income x0.8 and x1.25, E_ref and e_N kept from the x1.0 fit)

Shows what happens when real crews grow slower or faster than the model before E_ref is refit.

| growth | crew | Dusk n 30 | Dusk n 60 | Last Light n 30 | Last Light n 60 | LL crosses 2.0 |
|---|---|---|---|---|---|---|
| x0.8 | ref | 1.54 | 1.71 | 2.05 | 2.75 | 25 |
| x0.8 | strong | 1.32 | 1.51 | 1.70 | 2.40 | 42 |
| x1.0 | ref | 1.43 | 1.59 | 1.94 | 2.63 | 42 |
| x1.0 | strong | 1.26 | 1.43 | 1.66 | 2.29 | 49 |
| x1.25 | ref | 1.34 | 1.50 | 1.81 | 2.49 | 42 |
| x1.25 | strong | 1.19 | 1.35 | 1.62 | 2.21 | 50 |

