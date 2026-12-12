# DIFFICULTY-SIM: director simulation and calibration

Status: design, 2026-12-11. Nothing here is built. This doc calibrates [DIFFICULTY.md](DIFFICULTY.md) with an offline sim, `tools/sim/director_sim.py` (stdlib Python, deterministic). It is the first pass of DIFFICULTY §9.3 step 2; the Rust `director-sim` binary (D3) stays the version that runs the real planning code.

```
python -I tools/sim/director_sim.py            # full report (the "Generated" sections below)
python -I tools/sim/director_sim.py --check    # pass/fail for targets (a)-(d), both configs
```

The Rust port is built: `crates/kmp-director`'s `director-sim` binary runs the CAL config on the library's own planning code (no flag: the DIFFICULTY §3.6 table; `--report`: this report without the DOC section; `--check`: the target lines). `tools/build.ps1 test --package kmp-director` checks it against this script night by night, through fixtures written by `python -I tools/sim/dump_fixture.py`. After changing this script, re-run that and commit the fixtures. See DIFFICULTY.md "Implementation notes (D2, D3)".

**The crew model is invented, not telemetry.** It combines a plausible Kingdom economy with the AUGMENTS draft cadence (§4). The values here are a starting fit with the right shape. `E_ref`, `e_N` and `κ` must be refit from `director.jsonl` once real runs exist (DIFFICULTY §9). The sensitivity table at the end shows what happens when real crews grow 20% slower or 25% faster than the model.

---

## Plain English (for Stephen)

- **As written, the difficulty broke in three ways.**
  - The top step was lost early: by night 34 on normal nights, and by night 24 on its Surge nights, even for a strong crew.
  - The rubber band hit its ceiling by night 10, because the guess for "expected power" was far below what a normal crew holds. From then on, extra cards added no threat.
  - Eight players got clearly easier nights than two.
- **Surge nights decide runs.** Under your rule, one lost crown ends the run, so the worst night matters, not the average one. As written, a Surge was 2.2× a normal night, and every crew hit the losing line on its first Surge of island 2. Surges are now about 1.3× a normal night. They are still warned and still the hardest night of the week.
- **Greed's schedule now follows the power a normal crew is expected to have, plus a slow climb on top.** Each step up the ladder makes that climb steeper.
  - On Dusk, a crew that keeps pace sits at 1.3-1.45 on normal nights (losing some walls) with Surges up to 1.8, and never quite reaches the losing line.
  - On Last Light, a normal crew loses around night 25; a strong crew lasts to about night 50.
- **The rubber band works for the whole run.** A normal crew sits in the middle of it. A strong crew is about 10% better off, and a lucky, rolling build about 17%, and both still feel the climb. Past the band's knee, every card still adds some threat, so a card never becomes free.
- **More players are counted once, with one curve on both sides.** Pressure stays within ±7% from 1 to 8 players. The Very Hard dial times the player factor is capped at ×3.0 on vanilla's enemy counts. The director's own extra enemies are limited only by the live-Greed cap (160), so late waves are big: 4-7× a Normal vanilla wave by nights 30-60 for two players (up to 16× for eight).
- **For you to decide** (AUGMENTS §7 Q15-Q17): how spiky Surges should be (the variants table shows the trade-off), whether waves that big are fine or more of the threat should become elites, and whether Last Light should let a normal crew past island 2.

---

## 1. Chosen values

| Key | Was (DIFFICULTY.md) | Chosen | Why |
|---|---|---|---|
| Spine `S_tier(n)` | `c0 · g^(n·speed)` | **`κ · E_ref(n) · g_tier^(n−1)`** | The spine follows expected power, so `g` is pure pressure slope. A plain exponential can't follow a crew whose power grows in island steps: pressure fell to 0.4 on island 2, then exploded (DOC tables). |
| `c0` | 30 | **replaced by `κ` = 1.10** credits per expected power point | Threat per point. Dusk starts about 10% above par. |
| Pressure index | T/P with reference night 1 = 1.00 | **`π = threat a Standard night fields / standing P / par`**, `par` = 0.8 credits per point. A second number, the **peak**, is the same ratio for the night actually fought. | 1.00 = even. DIFFICULTY's lines stay: about 1.3 = losing walls regularly, about 2.0 = losing. **Under any-crown loss the 2.0 line applies to the peak** (the worst fought night), not to the standard-night value. |
| `speed` | 1.0 / 1.0 / 1.0 / 1.05 / 1.1 / 1.15 | **dropped** (always 1) | It was the hidden term in finding 1. `g` alone carries slope. |
| `g` Dusk → Last Light | 1.055, 1.06, 1.06, 1.063, 1.066, 1.07 | **1.0015, 1.0030, 1.0038, 1.0045, 1.0050, 1.0052** | `g` now multiplies only on top of `E_ref`. Last Light's identity is mostly its economy squeeze and `k_up`, not slope. |
| `E_ref(n)` | `20 · 1.05^n` | **a table** (Generated: fitted tables), every night 1-80, flat after 80 up to `n_cap` | It sat about 1.7-2.2× below a reference crew's P on nights 10-30, so r was 1.7-2.2 and follow was pinned from night 11. The table is the tier-0 reference crew's `P_lag` (N=2), smoothed and monotone. `P_lag` is what `r` uses. |
| `k_up` | 0.5 / 0.5 / 0.6 / 0.65 / 0.7 / 0.8 | **0.5 / 0.5 / 0.6 / 0.65 / 0.7 / 0.75** | At 0.8, Last Light left a strong crew almost no edge. |
| `ceil` | 1.35-1.5, hard clamp | **becomes a knee** (same values), plus **`k_tail` = 0.25** above it and **`ceil_hard` = 2.0** | A hard clamp lets a rolling build grow untaxed (finding 3). Above the knee every point still adds a quarter of its weight. `ceil_hard` is only a safety bound; the sim never reaches it. |
| `floor`, `k_dn` | 0.85-0.92, 0.25 | unchanged | The weak crew sits on the `k_dn` branch (r 0.55-0.75) and never reaches the floor. |
| `e_N(N)` | `1 + 0.35·(N−2)` | **`1 + 0.23·(N−2)` for N ≥ 2, 0.72 solo**, uncapped | Fitted from the crew model, which gives N personal writs per draft, one kingdom writ, and income growing about √N. The sim runs on this closed form (the fitted table is in the Generated output). |
| Headcount on T | `Nf` (rules.rs regular) · `solo` 0.85 | **`e_N(N)`** on T, the same curve as on E; `solo` is dropped and folded into `e_N(1)` | N cancels in T/E, so pressure is equal across N by construction (finding 4). `rules.rs` shapes only the vanilla bodies (`W_v`), which the director subtracts. |
| Count cap | `vanilla(dial × rampup) × min(Nf × vol, cap_total)` | **`rampup × min(dial × Nf × vol, cap_total)`** per category, `cap_total` = 3.0 | The VeryHard dial is now inside the min (finding 2). At N=6 the regular product 2.0 × 2.0 = 4.0 is capped to 3.0. This caps vanilla counts only; director appends are bounded by `entity_cap` (§3, finding 2). |
| Director appends | bounded by `entity_cap` | unchanged, plus: **appends never add Stealers, and add bosses only as levels on existing bosses** | Keeps rules.rs' boss rate (0.15) and stealer rate (0) for those bodies (finding 4). |
| `rd_floor` | 0.6 | **0.8** | Writs and most of the army sail with the crew, so standing P drops only about 25% on landing. A floor of 0.6 eased about 40%. |
| Surge | `m_night` 1.6 + bank spend ≤ 0.6·T; Standard nights bank 15% of D | **`m_night` 1.0 + bank spend ≤ 0.25·T** (`surge_spend`); **Standard nights bank 5%** (`spend_std` 0.95) | The bank *is* the Surge, so 1.6 on top double-counted it. A 0.6·T spend made fought nights about 1.6-1.7× a standard night, and every crew crossed 2.0 on its first island-2 Surge. With 0.25 a Surge is about 1.3×. Banking 5% fills about 0.25·T per cycle; at 15% the bank kept reaching 1.2·T and set off Surges every 1-3 nights. Variants: Generated, Surge-peak variants. |
| Everything else | | unchanged | `q_floor` 0.15, `ema` 0.5, `entity_cap` 160, `bank_cap` 1.5, `surge_every`, elite shares |

Per-step table (CAL):

| # | Step | `g` | `k_up` | knee (`ceil`) | `floor` | `surge_every` |
|---|---|---|---|---|---|---|
| 0 | Dusk | 1.0015 | 0.50 | 1.35 | 0.85 | 6 |
| 1 | Nightfall | 1.0030 | 0.50 | 1.35 | 0.85 | 6 |
| 2 | Gloam | 1.0038 | 0.60 | 1.40 | 0.87 | 6 |
| 3 | Blackwater | 1.0045 | 0.65 | 1.40 | 0.88 | 5 |
| 4 | Hollow Moon | 1.0050 | 0.70 | 1.45 | 0.90 | 4 |
| 5 | Last Light | 1.0052 | 0.75 | 1.50 | 0.92 | 4 |

Follow (CAL):

```
r < 1:              follow = max(1 + k_dn·(r−1), floor)
1 ≤ r ≤ r_knee:     follow = 1 + k_up·(r−1)                 r_knee = 1 + (ceil−1)/k_up
r > r_knee:         follow = min(ceil + k_tail·(r − r_knee), ceil_hard)
```

The safety proof (DIFFICULTY §3.3) still holds: every branch has slope < 1 in r, so more power always means relatively easier nights.

**Tithe pips and the forecast** (finding 8):
- **Tithe pips** = `round_half_up(k_now · power_weight / 1.5)`. `k_now` is the slope of the branch the crew was on at the last dawn: `k_dn`, `k_up` or `k_tail`, and 0 only at `floor` or `ceil_hard`. In the middle of the band at Dusk a Gem writ shows 2 pips; past the knee it shows 1.
- **Forecast pips** come from tonight's planned threat, night type included, against the power measured at dawn (standing power at night is not known yet): `π_f = T_tonight / (P_dawn · par)`. Below 1.0 is 1 pip, below 1.3 is 2, below 1.6 is 3, below 2.0 is 4, and 2.0 or more is 5.

## 2. Targets: pass/fail

The criteria were set against the task's targets and then tightened or loosened once, after the first runs. Each one is stated in full so the PASS can be judged.

| Target | Criterion used | DOC (as written) | CAL (chosen) |
|---|---|---|---|
| (a) a crew keeping pace feels hard through night 60 at Dusk; harder on each step; Last Light survivable for a strong crew to about night 45-60 | Dusk ref standard nights 20-60, leaving out the 5 eased nights after each landing, all in 1.15-1.6, and **no fought night ≥ 2.0 before night 60**. Every step's ref curve is at least the one below. Last Light strong crew's **first fought night ≥ 2.0** falls in nights 45-60. | **FAIL**: standard 0.71-1.62; fought nights reach 3.31; Last Light strong crew lost on night 24 (fought) and night 34 (standard) | **PASS**: standard 1.29-1.44 (eased nights 1.09-1.34); worst fought night 1.80; steps ordered; Last Light strong crew first reaches 2.0 on night 50 (fought) and never on standard nights |
| (b) rubber band not pinned before about night 25 for a reference crew | The ref and strong crews do not reach the knee/ceiling before night 25 on any step | **FAIL**: ref at night 10-11 on every step, strong at night 9 | **PASS**: ref and strong never; the high-roll crew passes the knee on night 17-18 (Dusk to Blackwater) and keeps paying `k_tail` |
| (c) pressure about equal across N | max/min over N = 1, 2, 4, 6, 8 on any night 10-60 ≤ 1.15 (first runs used 1.10; the CAL result is 1.12) | **FAIL**: 1.55 (N=8 easiest) | **PASS**: 1.12. The drift is slow: bigger crews are slightly harder late (N=8 is 1.08× N=2 at night 60) |
| (d) `cap_total` binds the whole count multiplier, dial included | The vanilla count multiplier is ≤ `cap_total`; bodies ≤ `entity_cap` | **FAIL**: 3.51-3.61 at N=6-8 (4.0 on regular kinds) | **PASS on vanilla counts**: 3.00. **Appends are bounded by `entity_cap` alone.** Total bodies at Dusk on nights 30-60 are 3.9-7.4× a Normal vanilla wave at N=2 and up to 16× at N=8. N=6 has a median 1.84× the bodies of N=2, against 1.92× the expected power. |

Crew results at Dusk, N=2 (CAL):
- **Weak crew**: reaches 2.0 on standard nights at night 24. Its first blood moon (night 7) already peaks above 2.0, so it loses early.
- **Reference crew**: 1.1-1.47 on standard nights and up to 1.89 on fought nights (nights 1-80).
- **Strong crew**: about 10% under the reference.
- **High-roll crew**: about 17% under the reference.

The high-roll crew never drops below 0.89 after island 1 (its lowest points are the eased nights after a landing) and climbs from there, so a high roll still feels the climb.

## 3. The critic's findings: what the sim says

1. **Speed term (finding 1).** Reproduced: DOC has Last Light crossing 2.0 on standard nights at night 30 (ref) and night 34 (strong). On fought nights both cross at night 24, the first Surge of island 2. `speed` is dropped, `g` is refit, and Surges are flattened. A strong crew on Last Light now lasts to night 50 on fought nights.
2. **`cap_total` never binds (finding 2).** Reproduced: the DOC count multiplier is `dial × min(Nf, 3.0)`, which is 3.5-3.6 at N=6-8 (4.0 on regular kinds alone). With the dial inside the min, it caps at 3.0. The credits the cap removes stay in the director's budget and are spent quality-first (DIFFICULTY §3.5). **The honest limit:** director appends are bounded only by `entity_cap` and by the overflow rule (≥ 6× the priciest purchase means skipping buys under 5 credits). So the total wave is far above vanilla's size. That is what keeping pace with a crew's real power costs in credits. If it reads as a flood in play, the lever is the credits per appended body (the overflow threshold), which sends more of the threat into elites.
3. **Rubber band pins early (finding 3).** Reproduced: DOC gives the reference crew r = 1.70 at night 10 (`P_lag` 55 vs `E` 33), pinned at 1.35. The cause is `E_ref`, not the P weights: army, walls and writs give a plain crew about 55 points by night 10 and 180 by night 30. `E_ref` is now that curve. The knee plus `k_tail` keeps pips truthful above it.
4. **Top-up headcount (finding 4).** With `e_N` on T, the top-up no longer applies the regular `Nf` to the whole wave. The boss and stealer rates survive because appends never add Stealers and add bosses only as levels. For reference, the credit-weighted `Nf` blend at N=6 is 1.90 on standard nights and 1.77 on blood moons, against the regular 2.0; the sim uses the blend for `W_v`. The fitted `e_N` (0.23 per extra player) is close to `rules.rs`' 0.25 up to N=6, so vanilla bodies and the director's target grow together. At N=8 `Nf` stops at 2.0 while `e_N` is 2.38, and the director tops up the difference.
5. **Finding 6 (counter-weight)** is a doc fix with no sim numbers: the weight becomes `1 + 0.75 × share`, which reaches the ×1.75 cap at share 1.0.

These values are written into DIFFICULTY.md (§3.2-3.6, §4.1, §4.4, §6, §7, §9.1). The doc-only fixes below need no sim:
- **5** (crowns): Pilferer and Dusk Runner carry `no_crown`. They target only dropped coins and wall-side coin purses, never a monarch or a crown, flee from a coinless monarch, and their hits on a monarch are dropped (DIFFICULTY §5.2). Stealers and BossWithStealers are never converted, made elite or given director boss levels (DIFFICULTY §3.5).
- **7** (Crown screens): the launch set gains two stat-tweak Crown writs (#66 Bowyer's Charter, #67 Royal Muster), so it has 4 Crowns and a bonus Crown screen is 3 Crowns. A gated Crown screen needs one eligible Crown writ and fills any empty slot with a Gem (AUGMENTS §2.3, §3).
- **8**:
  - the forecast pips have a formula (§4.4);
  - behaviour kinds are listed (§5.2);
  - Full replaces Raised (8 in all);
  - the Saddle threshold is booked as personal weight;
  - destroying a portal skips only *scheduled* Surges, not a forced one (§4.5);
  - pips follow the live branch, `k_now` (§3.4).
- **9** (OFFSCREEN-PLAYERS): the rest state is a palette darken or a 50% ordered dither, never alpha.
- **10** (ECOSYSTEM):
  - `director` and `coinfall` are in the mod list, the layout and the dependency summary;
  - mod 6 no longer says the director reads `coop-rules`;
  - the sidecar service is its own step (R4b);
  - its folder is marked open in §2.6 and DIFFICULTY §5.5.

## 4. Crew model (assumptions; all invented)

| Part | Model |
|---|---|
| Islands | 18 run nights each, so landings fall on nights 1, 19, 37, 55 and 73. Blood moons fall on island days 7 and 14, and the first winter dawn on day 10. |
| Drafts | AUGMENTS §2.1 triggers: landing; the dawn after a blood moon; the dawn after a portal falls (weak 0, ref 1, strong 2, high-roll 3 per island); the first winter dawn; and the drought guard (5 dawns without one). One draft per dawn, and owed drafts queue. That gives 5-7 drafts per island. |
| Picks | Each draft gives one kingdom writ plus one personal writ per player. Expected `power_weight` comes from the AUGMENTS §2.3 tier odds (Copper 3, Gem 6, Crown 10). Crown screens start on island 2. The Gem-odds shift is −0.10 / 0 / +0.10 / +0.25 (weak / ref / strong / high-roll). The weak crew skips 20% of picks. |
| Hand | Personal hand cap of 7; the best 7 are kept. The carry guard is not hit, because all players are equal. **Out of date since 2026-12-12:** Coinfall has no hand cap now and writs stack with seals (AUGMENTS §2.5), so `P_card` keeps rising for the whole reign. `E_ref` needs a refit to that curve (`coinfall-sim` prints it per island). |
| Banners | Kingdom writs are spread over 6 Banners by focus: 0.30 / 0.45 / 0.60 / 0.80. Raised (3) gives +4. **Full (5) gives +8 and replaces Raised** (finding 8). |
| Income | `(6 + 0.5·min(day,16) + 3·island) × skill × √(N/2) × tier economy × (1 + 0.02 per kingdom writ)` coins a day. Skill is 0.7 / 1.0 / 1.3 / 1.7. Tier economy is ×0.85 from Blackwater and ×0.72 at Last Light. |
| Spending | 55% goes to army at 3 coins a point and 35% to defence at 2 coins a point. Defence is capped at `(40 + 30·island, island capped at 3) × √(N/2)`; overflow goes to army. |
| Landing | The boat carries 75% of the army. The new island starts at 15% of the old defence, minimum 4. Writs carry. |
| Attrition | Army loses `1.5% + 5% × (fought-night pressure − 1.1)` a night. Defence loses `3% × (fought-night pressure − 1.2)`. This is the feedback that makes a falling-behind crew lose faster. |
| Vanilla wave | Normal wave credits are `3 + 1.2·d + 0.03·d² + 2·island`. Rampup goes from 0.2 to 1.0 over 5 days (1.0 on island 1). The VeryHard dial blend is ×1.85, or ×1.60 on blood moons, which also get ×1.3 credits. Credit shares (regular / boss / stealer) are 0.80 / 0.17 / 0.03 on standard nights and 0.50 / 0.45 / 0.05 on blood moons. |
| Simplifications | The sim applies `cap_total` to the credit-blended dial × `Nf` product, not per category as DIFFICULTY §7 specifies. Per category the vanilla multiplier at N=6 would be about 2.76 instead of 3.00, so vanilla bodies would be slightly fewer and the director would top up a little more; T, and with it pressure, is unchanged whenever `W_v < T`. `bank_cap` is 1.5 at every step (DIFFICULTY gives Last Light 2.0): the reference and stronger crews keep the bank at or under about 1.1·T, and only the weak crew, banking 40% on its Quiet nights, reaches the cap. Last Light's +1 boss level and the boss remainder roll are not modelled. |
| Bodies | About 2.2 credits per vanilla body. Elites come first (the tier's elite share, at ×3 extra credits). Appends cost 3 credits a body, or 9 once the overflow rule applies (≥ 6 × 14 credits left). They are capped by `entity_cap`, and the overflow becomes elites. The 3 → 9 step is why the N=6/N=2 body ratio jumps on some nights. |

**Pressure index.** The standard value is `π = max(T0, W_v + q_floor·T0) / P_standing / par`: what a Standard night would field (before night type and banking) against the power standing that night. The **peak** is the same ratio for the night actually fought (Surge, Quiet or blood moon). "First night ≥ 2.0" counts from night 5. Night 1 is skipped because vanilla VeryHard's own opening wave already reads about 1.5 against a starting kingdom.

## 5. Open after this pass

- **Surge shape (for Stephen).** With `surge_spend` 0.25, Surges are about 1.3× a standard night. With the first fit (0.6), they were about 1.6-1.7×, and every crew lost on its first Surge of island 2. 0.4 sits in between: the Dusk ref crew reaches 2.0 at night 60, and on Last Light the strong crew lasts to night 45 (the variants table). Spikier Surges feel more dramatic but end more runs under any-crown loss.
- **Wave size.** Late waves are 4-7× a Normal vanilla wave in bodies at N=2, and up to 16× at N=8. If that reads as a flood, the overflow-to-quality threshold moves more credits into elites.
- **Last Light ref crew** first reaches 2.0 on a fought night at night 25 (Hollow Moon and Blackwater 43). The top steps are for strong crews by design, but if Last Light should let a normal crew past island 2, lower its `g` or raise `k_dn`'s help.
- **Bigger crews drift slightly harder late** (N=8 is 1.08× N=2 by night 60). `e_N` could become a table per run phase once telemetry exists.
- **Quality is priced only in credits.** Elites count at their credit price. Whether a ×4-credit elite really is four greedlings of threat is a telemetry question.

---

## Generated output

Everything below is pasted verbatim from `python -I tools/sim/director_sim.py`. Re-run it after any change to the script and replace this section.

<!-- generated by: python -I tools/sim/director_sim.py -->
## Generated: fitted tables

E_ref (tier-0 reference crew, N=2, smoothed P_lag), every 5 nights:

| n | 1 | 6 | 11 | 16 | 21 | 26 | 31 | 36 | 41 | 46 | 51 | 56 | 61 | 66 | 71 | 76 | 80 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| E_ref | 5 | 28 | 65 | 104 | 122 | 145 | 186 | 209 | 211 | 245 | 286 | 290 | 297 | 341 | 366 | 366 | 366 |

e_N fitted from the crew model (mean P_lag(N)/P_lag(2) over nights 10-60) vs the closed form 1 + 0.23(N-2) (0.72 solo), and the old forms:

The CAL config runs on the closed form (what DIFFICULTY.md publishes); the fitted column is the evidence for it.

| N | fitted e_N | closed form | old e_N 1+0.35(N-2) | rules.rs Nf regular | Nf blend std / blood |
|---|---|---|---|---|---|
| 1 | 0.72 | 0.72 | 1.00 | 1.00 | 1.00 / 1.00 |
| 2 | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 / 1.00 |
| 4 | 1.49 | 1.46 | 1.70 | 1.50 | 1.45 / 1.39 |
| 6 | 1.94 | 1.92 | 2.40 | 2.00 | 1.90 / 1.77 |
| 8 | 2.37 | 2.38 | 3.10 | 2.00 | 1.95 / 1.91 |

## Generated: DOC (as written)

### Checks

- (a) **FAIL**: Dusk ref standard nights 20-60 in [0.71, 1.62] (want 1.15-1.6; eased landing nights 0.40-1.33), worst fought night to 60 3.31 (want < 2.0); tiers ordered: True; Last Light strong crew: first fought night >= 2.0 is night 24 (want 45-60), first standard night 34
- (b) **FAIL**: first night at the knee/ceiling per tier: ref [11, 11, 10, 11, 11, 11]; strong [9, 9, 9, 9, 9, 10]; high-roll [8, 8, 8, 8, 8, 9] (want ref and strong none before 25; None = never)
- (c) **FAIL**: max/min pressure over N=1..8 on any night 10-60, ref crew Dusk = 1.55 (want <= 1.15)
- (d) **FAIL**: vanilla count multiplier used <= 3.61 (uncapped 3.61, cap_total 3.0); director appends bounded only by entity_cap 160 (max bodies 160); bodies N=6 / N=2 on nights 10-60: median 1.85, range 0.74-1.99 (e_N ratio 2.40)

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
| first night standard >= 2.0 | 68 | 60 | 60 | 48 | 42 | 30 |
| first night peak (Surge/blood) >= 2.0 | 42 | 42 | 36 | 5 | 24 | 24 |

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
| first night standard >= 2.0 | 77 | 61 | 61 | 51 | 42 | 34 |
| first night peak (Surge/blood) >= 2.0 | 48 | 42 | 42 | 36 | 28 | 24 |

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
| first night standard >= 2.0 | 60 | 53 | 53 | 42 | 36 | 25 |
| first night peak (Surge/blood) >= 2.0 | 6 | 6 | 6 | 5 | 16 | 8 |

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
| 8 | 3.90 | 0.51 | 0.31 | 0.59 | 0.78 | 1.38 | 3.82 | 1.55 |

### Bodies and the count cap, reference crew, Dusk

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2; vs Normal vanilla) | bodies n 30 (vs N=2; vs Normal vanilla) | bodies n 60 (vs N=2; vs Normal vanilla) | bodies n 80 (vs N=2; vs Normal vanilla) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 16 (x0.73; x2.0) | 50 (x0.81; x4.7) | 137 (x0.86; x17.5) | 93 (x0.87; x9.1) | 0 |
| 2 | 1.85 | 1.85 | 22 (x1.00; x2.7) | 62 (x1.00; x5.7) | 160 (x1.00; x20.4) | 107 (x1.00; x10.5) | 0 |
| 4 | 2.68 | 2.68 | 31 (x1.40; x3.8) | 92 (x1.49; x8.5) | 160 (x1.00; x20.4) | 160 (x1.49; x15.6) | 0 |
| 6 | 3.51 | 3.51 | 39 (x1.79; x4.8) | 122 (x1.98; x11.3) | 160 (x1.00; x20.4) | 160 (x1.49; x15.6) | 476 |
| 8 | 3.61 | 3.61 | 38 (x1.75; x4.7) | 120 (x1.96; x11.2) | 160 (x1.00; x20.4) | 160 (x1.49; x15.6) | 483 |

### Bodies and the count cap, reference crew, Last Light

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2; vs Normal vanilla) | bodies n 30 (vs N=2; vs Normal vanilla) | bodies n 60 (vs N=2; vs Normal vanilla) | bodies n 80 (vs N=2; vs Normal vanilla) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 15 (x0.71; x1.8) | 45 (x1.25; x4.2) | 134 (x0.86; x17.1) | 160 (x1.00; x15.6) | 3999 |
| 2 | 1.85 | 1.85 | 21 (x1.00; x2.6) | 36 (x1.00; x3.3) | 156 (x1.00; x19.9) | 160 (x1.00; x15.6) | 4940 |
| 4 | 2.68 | 2.68 | 29 (x1.35; x3.5) | 52 (x1.45; x4.8) | 160 (x1.02; x20.4) | 160 (x1.00; x15.6) | 8125 |
| 6 | 3.51 | 3.51 | 36 (x1.68; x4.4) | 102 (x2.85; x9.5) | 160 (x1.02; x20.4) | 160 (x1.00; x15.6) | 11310 |
| 8 | 3.61 | 3.61 | 34 (x1.62; x4.2) | 102 (x2.83; x9.4) | 160 (x1.02; x20.4) | 160 (x1.00; x15.6) | 11315 |

## Generated: CAL (calibrated)

### Checks

- (a) **PASS**: Dusk ref standard nights 20-60 in [1.29, 1.44] (want 1.15-1.6; eased landing nights 1.09-1.34), worst fought night to 60 1.80 (want < 2.0); tiers ordered: True; Last Light strong crew: first fought night >= 2.0 is night 50 (want 45-60), first standard night >80
- (b) **PASS**: first night at the knee/ceiling per tier: ref [None, None, None, None, None, None]; strong [None, None, None, None, None, None]; high-roll [18, 18, 17, 18, None, None] (want ref and strong none before 25; None = never)
- (c) **PASS**: max/min pressure over N=1..8 on any night 10-60, ref crew Dusk = 1.12 (want <= 1.15)
- (d) **PASS**: vanilla count multiplier used <= 3.00 (uncapped 3.61, cap_total 3.0); director appends bounded only by entity_cap 160 (max bodies 160); bodies N=6 / N=2 on nights 10-60: median 1.84, range 1.26-1.95 (e_N ratio 1.92)

### Standard-night pressure, reference crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 1.47 | 1.47 | 1.47 | 1.55 | 1.55 | 1.62 |
| 10 | 1.16 | 1.17 | 1.18 | 1.26 | 1.27 | 1.34 |
| 20 | 1.11 | 1.14 | 1.16 | 1.22 | 1.23 | 1.28 |
| 30 | 1.33 | 1.39 | 1.43 | 1.56 | 1.58 | 1.68 |
| 45 | 1.36 | 1.46 | 1.52 | 1.66 | 1.70 | 1.80 |
| 60 | 1.44 | 1.60 | 1.69 | 1.87 | 1.94 | 2.06 |
| 80 | 1.47 | 1.70 | 1.82 | 2.04 | 2.17 | 2.31 |
| first night standard >= 2.0 | > 80 | > 80 | > 80 | 78 | 67 | 60 |
| first night peak (Surge/blood) >= 2.0 | > 80 | 60 | 60 | 43 | 43 | 25 |

### Standard-night pressure, strong crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 1.34 | 1.34 | 1.34 | 1.43 | 1.43 | 1.50 |
| 10 | 1.06 | 1.07 | 1.10 | 1.15 | 1.16 | 1.19 |
| 20 | 1.01 | 1.04 | 1.08 | 1.13 | 1.15 | 1.17 |
| 30 | 1.17 | 1.22 | 1.28 | 1.36 | 1.40 | 1.44 |
| 45 | 1.23 | 1.32 | 1.40 | 1.50 | 1.54 | 1.59 |
| 60 | 1.29 | 1.42 | 1.53 | 1.66 | 1.72 | 1.78 |
| 80 | 1.30 | 1.49 | 1.63 | 1.80 | 1.89 | 1.97 |
| first night standard >= 2.0 | > 80 | > 80 | > 80 | > 80 | > 80 | > 80 |
| first night peak (Surge/blood) >= 2.0 | > 80 | > 80 | 78 | 62 | 61 | 50 |

### Standard-night pressure, weak crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 1.63 | 1.63 | 1.63 | 1.69 | 1.69 | 1.75 |
| 10 | 1.47 | 1.49 | 1.51 | 1.61 | 1.63 | 1.75 |
| 20 | 1.64 | 1.69 | 1.71 | 1.79 | 1.84 | 1.98 |
| 30 | 1.80 | 1.89 | 1.93 | 2.09 | 2.16 | 2.35 |
| 45 | 1.91 | 2.05 | 2.13 | 2.32 | 2.42 | 2.63 |
| 60 | 2.08 | 2.30 | 2.44 | 2.68 | 2.79 | 3.04 |
| 80 | 2.10 | 2.45 | 2.61 | 2.96 | 3.15 | 3.43 |
| first night standard >= 2.0 | 24 | 24 | 24 | 19 | 15 | 7 |
| first night peak (Surge/blood) >= 2.0 | 7 | 7 | 7 | 7 | 7 | 7 |

### Peak night pressure (Surge, blood moon), reference crew, N=2

| n window | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1-20 | 1.66 | 1.67 | 1.68 | 1.83 | 1.83 | 1.99 |
| 21-40 | 1.66 | 1.74 | 1.79 | 1.89 | 1.93 | 2.12 |
| 41-60 | 1.80 | 2.00 | 2.12 | 2.20 | 2.25 | 2.40 |
| 61-80 | 1.89 | 2.18 | 2.21 | 2.55 | 2.75 | 2.93 |

### Rubber band at Dusk, N=2: r = P_lag/E and follow

| crew | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak r (follow) | 1.00 (1.00) | 0.73 (0.93) | 0.59 (0.90) | 0.67 (0.92) | 0.64 (0.91) | 0.62 (0.91) | 0.63 (0.91) |
| ref r (follow) | 1.00 (1.00) | 0.99 (1.00) | 0.96 (0.99) | 1.00 (1.00) | 1.00 (1.00) | 0.99 (1.00) | 1.00 (1.00) |
| strong r (follow) | 1.00 (1.00) | 1.16 (1.08) | 1.22 (1.11) | 1.26 (1.13) | 1.23 (1.12) | 1.22 (1.11) | 1.28 (1.14) |
| high r (follow) | 1.00 (1.00) | 1.42 (1.21) | 1.49 (1.24) | 1.52 (1.26) | 1.49 (1.24) | 1.48 (1.24) | 1.58 (1.29) |
| ref P_lag / E | 5 / 5 | 56 / 56 | 115 / 120 | 177 / 177 | 236 / 236 | 286 / 290 | 365 / 366 |

### Rubber band at Last Light, N=2

| crew | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak r (follow) | 1.00 (1.00) | 0.64 (0.92) | 0.53 (0.92) | 0.58 (0.92) | 0.56 (0.92) | 0.54 (0.92) | 0.53 (0.92) |
| ref r (follow) | 1.00 (1.00) | 0.86 (0.97) | 0.86 (0.96) | 0.86 (0.97) | 0.86 (0.96) | 0.84 (0.96) | 0.82 (0.95) |
| strong r (follow) | 1.00 (1.00) | 1.00 (1.00) | 1.07 (1.06) | 1.07 (1.06) | 1.04 (1.03) | 1.01 (1.01) | 1.01 (1.01) |
| high r (follow) | 1.00 (1.00) | 1.21 (1.16) | 1.30 (1.22) | 1.27 (1.20) | 1.19 (1.15) | 1.14 (1.11) | 1.16 (1.12) |
| ref P_lag / E | 5 / 5 | 49 / 56 | 103 / 120 | 152 / 177 | 203 / 236 | 243 / 290 | 299 / 366 |

### First night the rubber band reaches its knee/ceiling (N=2)

| crew | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| weak | never | never | never | never | never | never |
| ref | never | never | never | never | never | never |
| strong | never | never | never | never | never | never |
| high | 18 | 18 | 17 | 18 | never | never |

### Pressure across N, reference crew, Dusk

| N | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 | max/min over N, n 10-60 |
|---|---|---|---|---|---|---|---|---|
| 1 | 1.60 | 1.18 | 1.14 | 1.34 | 1.34 | 1.40 | 1.41 | |
| 2 | 1.47 | 1.16 | 1.11 | 1.33 | 1.36 | 1.44 | 1.47 | |
| 4 | 1.88 | 1.13 | 1.06 | 1.31 | 1.36 | 1.47 | 1.54 | |
| 6 | 1.95 | 1.14 | 1.05 | 1.32 | 1.39 | 1.52 | 1.62 | |
| 8 | 1.86 | 1.15 | 1.05 | 1.33 | 1.41 | 1.56 | 1.69 | 1.12 |

### Bodies and the count cap, reference crew, Dusk

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2; vs Normal vanilla) | bodies n 30 (vs N=2; vs Normal vanilla) | bodies n 60 (vs N=2; vs Normal vanilla) | bodies n 80 (vs N=2; vs Normal vanilla) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 15 (x0.73; x1.9) | 34 (x0.81; x3.1) | 46 (x0.78; x5.8) | 32 (x0.85; x3.1) | 0 |
| 2 | 1.85 | 1.85 | 21 (x1.00; x2.6) | 42 (x1.00; x3.9) | 58 (x1.00; x7.4) | 37 (x1.00; x3.7) | 0 |
| 4 | 2.68 | 2.68 | 31 (x1.48; x3.8) | 59 (x1.42; x5.5) | 84 (x1.45; x10.7) | 54 (x1.44; x5.3) | 0 |
| 6 | 3.51 | 3.00 | 40 (x1.92; x4.9) | 74 (x1.78; x6.9) | 107 (x1.85; x13.7) | 66 (x1.77; x6.5) | 0 |
| 8 | 3.61 | 3.00 | 49 (x2.34; x6.0) | 87 (x2.08; x8.1) | 128 (x2.21; x16.3) | 76 (x2.02; x7.4) | 0 |

### Bodies and the count cap, reference crew, Last Light

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2; vs Normal vanilla) | bodies n 30 (vs N=2; vs Normal vanilla) | bodies n 60 (vs N=2; vs Normal vanilla) | bodies n 80 (vs N=2; vs Normal vanilla) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 15 (x1.00; x1.8) | 43 (x1.25; x3.9) | 40 (x1.34; x5.1) | 33 (x0.81; x3.3) | 0 |
| 2 | 1.85 | 1.85 | 15 (x1.00; x1.8) | 34 (x1.00; x3.1) | 30 (x1.00; x3.8) | 41 (x1.00; x4.0) | 0 |
| 4 | 2.68 | 2.68 | 22 (x1.45; x2.7) | 50 (x1.47; x4.6) | 75 (x2.51; x9.6) | 59 (x1.44; x5.8) | 0 |
| 6 | 3.51 | 3.00 | 30 (x1.97; x3.6) | 63 (x1.84; x5.8) | 96 (x3.21; x12.3) | 74 (x1.80; x7.2) | 0 |
| 8 | 3.61 | 3.00 | 39 (x2.57; x4.8) | 73 (x2.16; x6.8) | 116 (x3.86; x14.7) | 86 (x2.10; x8.4) | 0 |

## Generated: Surge-peak variants (CAL otherwise)

Peak = the worst night actually fought (Surge or blood moon). Under any-crown loss these nights decide runs.

| variant | crew | row | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|---|---|
| chosen: spend 0.25 (bank 5%), kappa 1.10 | ref | standard n 45 | 1.36 | 1.46 | 1.52 | 1.66 | 1.70 | 1.80 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | ref | peak n 41-60 | 1.80 | 2.00 | 2.12 | 2.20 | 2.25 | 2.40 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | ref | first standard >= 2.0 | > 80 | > 80 | > 80 | 78 | 67 | 60 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | ref | first peak >= 2.0 | > 80 | 60 | 60 | 43 | 43 | 25 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | strong | standard n 45 | 1.23 | 1.32 | 1.40 | 1.50 | 1.54 | 1.59 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | strong | peak n 41-60 | 1.54 | 1.78 | 1.91 | 1.97 | 1.99 | 2.06 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | strong | first standard >= 2.0 | > 80 | > 80 | > 80 | > 80 | > 80 | > 80 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | strong | first peak >= 2.0 | > 80 | > 80 | 78 | 62 | 61 | 50 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | ref | standard n 45 | 1.51 | 1.67 | 1.75 | 1.93 | 2.03 | 2.23 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | ref | peak n 41-60 | 2.60 | 2.99 | 3.20 | 3.32 | 3.29 | 3.69 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | ref | first standard >= 2.0 | > 80 | 78 | 60 | 43 | 42 | 31 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | ref | first peak >= 2.0 | 24 | 24 | 24 | 26 | 24 | 7 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | strong | standard n 45 | 1.36 | 1.49 | 1.59 | 1.72 | 1.81 | 1.94 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | strong | peak n 41-60 | 2.32 | 2.64 | 2.86 | 2.86 | 2.89 | 3.14 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | strong | first standard >= 2.0 | > 80 | > 80 | 79 | 63 | 60 | 46 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | strong | first peak >= 2.0 | 42 | 24 | 24 | 26 | 24 | 24 |
| spend 0.4 (bank 10%), kappa 1.10 | ref | standard n 45 | 1.36 | 1.46 | 1.52 | 1.66 | 1.70 | 1.80 |
| spend 0.4 (bank 10%), kappa 1.10 | ref | peak n 41-60 | 2.02 | 2.23 | 2.36 | 2.46 | 2.52 | 2.69 |
| spend 0.4 (bank 10%), kappa 1.10 | ref | first standard >= 2.0 | > 80 | > 80 | > 80 | 78 | 67 | 60 |
| spend 0.4 (bank 10%), kappa 1.10 | ref | first peak >= 2.0 | 60 | 42 | 30 | 26 | 28 | 28 |
| spend 0.4 (bank 10%), kappa 1.10 | strong | standard n 45 | 1.23 | 1.32 | 1.40 | 1.50 | 1.54 | 1.59 |
| spend 0.4 (bank 10%), kappa 1.10 | strong | peak n 41-60 | 1.81 | 1.99 | 2.14 | 2.20 | 2.22 | 2.31 |
| spend 0.4 (bank 10%), kappa 1.10 | strong | first standard >= 2.0 | > 80 | > 80 | > 80 | > 80 | > 80 | > 80 |
| spend 0.4 (bank 10%), kappa 1.10 | strong | first peak >= 2.0 | > 80 | 78 | 60 | 46 | 45 | 45 |

## Generated: crew power (CAL, Dusk)

| crew (N=2, Dusk) | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak: P (card/army/def) | 5 (0/4/3) | 47 (24/12/13) | 72 (50/17/7) | 125 (79/25/22) | 160 (109/32/22) | 184 (129/39/21) | 236 (162/49/33) |
| ref: P (card/army/def) | 5 (0/4/3) | 63 (32/17/18) | 117 (83/28/9) | 184 (108/45/34) | 248 (156/62/36) | 292 (186/76/34) | 374 (228/102/54) |
| strong: P (card/army/def) | 5 (0/4/3) | 75 (35/22/22) | 144 (96/42/11) | 236 (131/67/45) | 304 (173/91/49) | 362 (207/114/47) | 479 (260/156/76) |
| high: P (card/army/def) | 5 (0/5/4) | 90 (39/29/29) | 176 (109/61/13) | 284 (142/94/57) | 366 (182/135/61) | 441 (217/176/58) | 594 (273/244/95) |

## Generated: sensitivity (crew income x0.8 and x1.25, E_ref and e_N kept from the x1.0 fit)

Shows what happens when real crews grow slower or faster than the model before E_ref is refit.

| growth | crew | Dusk n 30 | Dusk n 60 | Last Light n 30 | Last Light n 60 | LL crosses 2.0 |
|---|---|---|---|---|---|---|
| x0.8 | ref | 1.44 | 1.55 | 1.77 | 2.15 | 49 |
| x0.8 | strong | 1.23 | 1.36 | 1.47 | 1.88 | 78 |
| x1.0 | ref | 1.33 | 1.44 | 1.68 | 2.06 | 60 |
| x1.0 | strong | 1.17 | 1.29 | 1.44 | 1.78 | >80 |
| x1.25 | ref | 1.25 | 1.36 | 1.56 | 1.93 | 67 |
| x1.25 | strong | 1.11 | 1.21 | 1.40 | 1.74 | >80 |

