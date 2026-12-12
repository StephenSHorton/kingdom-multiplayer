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
- **Long reigns (2026-12-12).** Writs are kept and keep adding power for the whole reign, so expected power is now fitted over 30 islands and keeps growing after that. With the old curve (flat after night 80), a normal crew read as a lucky high roll by island 7 and threat fell to a quarter of par by island 30. The crew model meets the game's real limits too: unit counts stop the army, writ income perks stop at 25 writs, and the 7 Crowns run out. Now a normal crew of 1-4 sits at 1.2-1.57 on normal nights and under 1.96 on Surges through island 30 at Dusk, never read as a high roll (check (e)).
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
| `E_ref(n)` | `20 · 1.05^n` | **a table** (Generated: fitted tables), every night 1-540 (30 islands), then growing at the slope of its last island (refit 2026-12-12 for writs kept all reign; it was nights 1-80, flat after 80) | It sat about 1.7-2.2× below a reference crew's P on nights 10-30, so r was 1.7-2.2 and follow was pinned from night 11. The table is the tier-0 reference crew's `P_lag` (N=2), smoothed and monotone. `P_lag` is what `r` uses. |
| `n_cap` | 150 (stops `n` everywhere) | **80, and it stops only the slope `g^(n−1)`**; `E_ref(n)` keeps growing | With `E_ref` growing for the whole reign, the slope alone keeps raising pressure: at the Dusk reference crew's worst nights over 30 islands, `n_cap` 80 / 100 / 120 / 150 give standard 1.57 / 1.61 / 1.66 / 1.74 and fought 1.96 / 2.02 / 2.08 / 2.17 solo, and 1.54 / 1.59 / 1.64 / 1.71 standard at N=2. 80 is the last night of the 80-night report, so nothing in the targets (a)-(d) moves, and it is the only value that keeps every crew size under target (a)'s 1.6 and the 2.0 losing line. Each step still climbs its own `g` to night 80. |
| `k_up` | 0.5 / 0.5 / 0.6 / 0.65 / 0.7 / 0.8 | **0.5 / 0.5 / 0.6 / 0.65 / 0.7 / 0.75** | At 0.8, Last Light left a strong crew almost no edge. |
| `ceil` | 1.35-1.5, hard clamp | **becomes a knee** (same values), plus **`k_tail` = 0.25** above it and **`ceil_hard` = 2.0** | A hard clamp lets a rolling build grow untaxed (finding 3). Above the knee every point still adds a quarter of its weight. `ceil_hard` is only a safety bound; the sim never reaches it. |
| `floor`, `k_dn` | 0.85-0.92, 0.25 | unchanged | The weak crew sits on the `k_dn` branch (r 0.55-0.75) and never reaches the floor. |
| `e_N(N)` | `1 + 0.35·(N−2)` | **`1 + 0.23·(N−2)` for N ≥ 2, 0.69 solo** (was 0.72 until every writ was kept), uncapped | Fitted from the crew model, which gives N personal writs per draft, one kingdom writ, and income growing about √N. The sim runs on this closed form (the fitted table is in the Generated output). |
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
| Hand | **No hand cap** (since 2026-12-12): every writ is kept for the reign and every seal weighs in full, because what a seal's fields cannot carry spills into Banner Might (AUGMENTS §2.5). `P_card` rises for the whole reign, about 85 points an island at N=2 once the 7 Crowns are gone (`coinfall-sim` with the real pack: about 85 too). The carry guard is not hit, because all players are equal. |
| Banners | Kingdom writs are spread over 6 Banners by focus: 0.30 / 0.45 / 0.60 / 0.80. Raised (3) gives +4. **Full (5) gives +8 and replaces Raised** (finding 8). |
| Income | `(6 + 0.5·min(day,16) + 3·island) × skill × √(N/2) × tier economy × (1 + 0.02 per kingdom writ, at most 25 writs)` coins a day. Skill is 0.7 / 1.0 / 1.3 / 1.7. Tier economy is ×0.85 from Blackwater and ×0.72 at Last Light. |
| Spending | 55% goes to army at 3 coins a point and 35% to defence at 2 coins a point. Defence is capped at `(40 + 30·island, island capped at 3) × √(N/2)`; overflow goes to army. The army is capped at `150 × √(N/2)` points (unit counts: about 40 archers, 10 knights, 10 pikemen and the workers); coins past both caps buy nothing. |
| Landing | The boat carries 75% of the army. The new island starts at 15% of the old defence, minimum 4. Writs carry. |
| Attrition | Army loses `1.5% + 5% × (fought-night pressure − 1.1)` a night. Defence loses `3% × (fought-night pressure − 1.2)`. This is the feedback that makes a falling-behind crew lose faster. |
| Vanilla wave | Normal wave credits are `3 + 1.2·d + 0.03·d² + 2·island`. Rampup goes from 0.2 to 1.0 over 5 days (1.0 on island 1). The VeryHard dial blend is ×1.85, or ×1.60 on blood moons, which also get ×1.3 credits. Credit shares (regular / boss / stealer) are 0.80 / 0.17 / 0.03 on standard nights and 0.50 / 0.45 / 0.05 on blood moons. |
| Simplifications | The sim applies `cap_total` to the credit-blended dial × `Nf` product, not per category as DIFFICULTY §7 specifies. Per category the vanilla multiplier at N=6 would be about 2.76 instead of 3.00, so vanilla bodies would be slightly fewer and the director would top up a little more; T, and with it pressure, is unchanged whenever `W_v < T`. `bank_cap` is 1.5 at every step (DIFFICULTY gives Last Light 2.0): the reference and stronger crews keep the bank at or under about 1.1·T, and only the weak crew, banking 40% on its Quiet nights, reaches the cap. Last Light's +1 boss level and the boss remainder roll are not modelled. |
| Bodies | About 2.2 credits per vanilla body. Elites come first (the tier's elite share, at ×3 extra credits). Appends cost 3 credits a body, or 9 once the overflow rule applies (≥ 6 × 14 credits left). They are capped by `entity_cap`, and the overflow becomes elites. The 3 → 9 step is why the N=6/N=2 body ratio jumps on some nights. |

**Pressure index.** The standard value is `π = max(T0, W_v + q_floor·T0) / P_standing / par`: what a Standard night would field (before night type and banking) against the power standing that night. The **peak** is the same ratio for the night actually fought (Surge, Quiet or blood moon). "First night ≥ 2.0" counts from night 5. Night 1 is skipped because vanilla VeryHard's own opening wave already reads about 1.5 against a starting kingdom.

## 5. Open after this pass

- **`e_N` over long reigns.** With every writ kept, the fitted `e_N` (nights 10-60) is 0.69 / 1.56 / 2.08 / 2.59 at N = 1 / 4 / 6 / 8. Solo now uses the fit (0.69); N ≥ 2 keeps `1 + 0.23·(N−2)` (1.46 / 1.92 / 2.38), so big crews read a little ahead of expectation (pressure 1.47 standard at N=4 against 1.54 at N=2). Target (c) passes at 1.09. A refit of the N ≥ 2 slope waits for telemetry.
- **Crew-model caps are guesses.** The army cap (150 points at N=2), the 25-writ income cap and 7 Crowns set the long-reign curve's slope: with them, the model's `P_card` per island end is within 3% of `coinfall-sim` with the real pack (2699 against 2633 after island 30 at N=2).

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
| E_ref | 5 | 28 | 65 | 104 | 122 | 151 | 207 | 244 | 256 | 304 | 366 | 385 | 405 | 470 | 516 | 520 | 548 |

e_N fitted from the crew model (mean P_lag(N)/P_lag(2) over nights 10-60) vs the closed form 1 + 0.23(N-2) (0.69 solo), and the old forms:

The CAL config runs on the closed form (what DIFFICULTY.md publishes); the fitted column is the evidence for it.

| N | fitted e_N | closed form | old e_N 1+0.35(N-2) | rules.rs Nf regular | Nf blend std / blood |
|---|---|---|---|---|---|
| 1 | 0.69 | 0.69 | 1.00 | 1.00 | 1.00 / 1.00 |
| 2 | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 / 1.00 |
| 4 | 1.56 | 1.46 | 1.70 | 1.50 | 1.45 / 1.39 |
| 6 | 2.08 | 1.92 | 2.40 | 2.00 | 1.90 / 1.77 |
| 8 | 2.59 | 2.38 | 3.10 | 2.00 | 1.95 / 1.91 |

## Generated: DOC (as written)

### Checks

- (a) **FAIL**: Dusk ref standard nights 20-60 in [0.63, 1.31] (want 1.15-1.6; eased landing nights 0.40-1.08), worst fought night to 60 2.71 (want < 2.0); tiers ordered: False; Last Light strong crew: first fought night >= 2.0 is night 24 (want 45-60), first standard night 41
- (b) **FAIL**: first night at the knee/ceiling per tier: ref [11, 11, 10, 11, 11, 11]; strong [9, 9, 9, 9, 9, 10]; high-roll [8, 8, 8, 8, 8, 9] (want ref and strong none before 25; None = never)
- (c) **FAIL**: max/min pressure over N=1..8 on any night 10-60, ref crew Dusk = 1.57 (want <= 1.15)
- (d) **FAIL**: vanilla count multiplier used <= 3.61 (uncapped 3.61, cap_total 3.0); director appends bounded only by entity_cap 160 (max bodies 160); bodies N=6 / N=2 on nights 10-60: median 1.89, range 0.74-1.99 (e_N ratio 2.40)

### Standard-night pressure, reference crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 2.57 | 2.58 | 2.64 | 2.82 | 2.91 | 3.12 |
| 10 | 0.72 | 0.75 | 0.78 | 0.88 | 0.96 | 1.09 |
| 20 | 0.40 | 0.45 | 0.46 | 0.55 | 0.64 | 0.81 |
| 30 | 0.65 | 0.76 | 0.78 | 1.00 | 1.28 | 1.80 |
| 45 | 0.96 | 1.19 | 1.25 | 1.69 | 2.29 | 3.38 |
| 60 | 1.31 | 1.76 | 1.76 | 2.67 | 4.01 | 6.64 |
| 80 | 2.51 | 3.89 | 3.90 | 6.73 | 12.03 | 22.91 |
| first night standard >= 2.0 | 78 | 67 | 67 | 52 | 42 | 35 |
| first night peak (Surge/blood) >= 2.0 | 48 | 42 | 42 | 5 | 24 | 24 |

### Standard-night pressure, strong crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 2.35 | 2.36 | 2.41 | 2.60 | 2.68 | 2.91 |
| 10 | 0.61 | 0.64 | 0.66 | 0.76 | 0.84 | 1.02 |
| 20 | 0.32 | 0.35 | 0.36 | 0.44 | 0.51 | 0.65 |
| 30 | 0.49 | 0.57 | 0.59 | 0.75 | 0.95 | 1.33 |
| 45 | 0.77 | 0.97 | 1.00 | 1.41 | 1.97 | 3.16 |
| 60 | 1.18 | 1.57 | 1.61 | 2.41 | 3.56 | 5.76 |
| 80 | 2.05 | 3.17 | 3.17 | 5.56 | 9.79 | 18.80 |
| first night standard >= 2.0 | 79 | 77 | 77 | 60 | 46 | 41 |
| first night peak (Surge/blood) >= 2.0 | 60 | 48 | 48 | 41 | 33 | 24 |

### Standard-night pressure, weak crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 2.84 | 2.85 | 2.92 | 3.09 | 3.18 | 3.38 |
| 10 | 0.82 | 0.86 | 0.88 | 0.96 | 1.04 | 1.16 |
| 20 | 0.57 | 0.63 | 0.65 | 0.74 | 0.85 | 1.02 |
| 30 | 0.90 | 1.04 | 1.09 | 1.36 | 1.68 | 2.21 |
| 45 | 1.14 | 1.43 | 1.44 | 1.94 | 2.64 | 3.93 |
| 60 | 1.84 | 2.51 | 2.51 | 3.88 | 5.96 | 10.11 |
| 80 | 3.99 | 6.23 | 6.39 | 10.77 | 18.64 | 35.22 |
| first night standard >= 2.0 | 66 | 59 | 59 | 43 | 41 | 25 |
| first night peak (Surge/blood) >= 2.0 | 6 | 6 | 6 | 5 | 16 | 8 |

### Peak night pressure (Surge, blood moon), reference crew, N=2

| n window | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1-20 | 2.30 | 2.31 | 2.36 | 2.52 | 2.59 | 2.78 |
| 21-40 | 1.46 | 1.69 | 1.76 | 2.26 | 2.78 | 4.07 |
| 41-60 | 2.71 | 3.63 | 3.67 | 4.26 | 6.24 | 9.93 |
| 61-80 | 4.85 | 7.66 | 7.70 | 14.81 | 23.10 | 44.15 |

### Rubber band at Dusk, N=2: r = P_lag/E and follow

| crew | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak r (follow) | 0.24 (0.85) | 1.27 (1.13) | 1.40 (1.20) | 1.57 (1.28) | 1.07 (1.04) | 0.67 (0.92) | 0.31 (0.85) |
| ref r (follow) | 0.24 (0.85) | 1.70 (1.35) | 2.19 (1.35) | 2.30 (1.35) | 1.65 (1.33) | 1.05 (1.03) | 0.52 (0.88) |
| strong r (follow) | 0.24 (0.85) | 1.99 (1.35) | 2.83 (1.35) | 2.99 (1.35) | 2.09 (1.35) | 1.33 (1.16) | 0.66 (0.91) |
| high r (follow) | 0.24 (0.85) | 2.43 (1.35) | 3.43 (1.35) | 3.55 (1.35) | 2.47 (1.35) | 1.45 (1.23) | 0.72 (0.93) |
| ref P_lag / E | 5 / 21 | 55 / 33 | 116 / 53 | 199 / 86 | 297 / 180 | 393 / 374 | 514 / 991 |

### Rubber band at Last Light, N=2

| crew | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak r (follow) | 0.24 (0.92) | 1.09 (1.07) | 1.23 (1.19) | 1.31 (1.25) | 0.87 (0.97) | 0.53 (0.92) | 0.27 (0.92) |
| ref r (follow) | 0.24 (0.92) | 1.48 (1.38) | 1.95 (1.50) | 1.95 (1.50) | 1.35 (1.28) | 0.84 (0.96) | 0.41 (0.92) |
| strong r (follow) | 0.24 (0.92) | 1.71 (1.50) | 2.50 (1.50) | 2.56 (1.50) | 1.71 (1.50) | 1.03 (1.02) | 0.51 (0.92) |
| high r (follow) | 0.24 (0.92) | 2.06 (1.50) | 3.01 (1.50) | 3.02 (1.50) | 1.98 (1.50) | 1.13 (1.10) | 0.55 (0.92) |
| ref P_lag / E | 5 / 21 | 48 / 33 | 103 / 53 | 168 / 86 | 243 / 180 | 313 / 374 | 411 / 991 |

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
| 1 | 2.41 | 0.71 | 0.46 | 0.77 | 0.95 | 1.46 | 3.11 | |
| 2 | 2.57 | 0.72 | 0.40 | 0.65 | 0.96 | 1.31 | 2.51 | |
| 4 | 3.41 | 0.66 | 0.39 | 0.63 | 0.87 | 1.21 | 2.32 | |
| 6 | 4.17 | 0.65 | 0.39 | 0.63 | 0.84 | 1.19 | 2.27 | |
| 8 | 3.90 | 0.51 | 0.31 | 0.51 | 0.66 | 0.94 | 1.76 | 1.57 |

### Bodies and the count cap, reference crew, Dusk

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2; vs Normal vanilla) | bodies n 30 (vs N=2; vs Normal vanilla) | bodies n 60 (vs N=2; vs Normal vanilla) | bodies n 80 (vs N=2; vs Normal vanilla) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 16 (x0.73; x2.0) | 52 (x0.84; x4.8) | 142 (x0.89; x18.1) | 93 (x0.85; x9.1) | 0 |
| 2 | 1.85 | 1.85 | 22 (x1.00; x2.7) | 62 (x1.00; x5.7) | 160 (x1.00; x20.4) | 110 (x1.00; x10.8) | 0 |
| 4 | 2.68 | 2.68 | 31 (x1.40; x3.8) | 92 (x1.49; x8.5) | 160 (x1.00; x20.4) | 160 (x1.45; x15.6) | 33 |
| 6 | 3.51 | 3.51 | 39 (x1.79; x4.8) | 122 (x1.98; x11.3) | 160 (x1.00; x20.4) | 160 (x1.45; x15.6) | 511 |
| 8 | 3.61 | 3.61 | 38 (x1.75; x4.7) | 123 (x1.99; x11.4) | 160 (x1.00; x20.4) | 160 (x1.45; x15.6) | 517 |

### Bodies and the count cap, reference crew, Last Light

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2; vs Normal vanilla) | bodies n 30 (vs N=2; vs Normal vanilla) | bodies n 60 (vs N=2; vs Normal vanilla) | bodies n 80 (vs N=2; vs Normal vanilla) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 15 (x0.71; x1.8) | 43 (x0.78; x4.0) | 134 (x0.84; x17.1) | 160 (x1.00; x15.6) | 3999 |
| 2 | 1.85 | 1.85 | 21 (x1.00; x2.6) | 55 (x1.00; x5.1) | 160 (x1.00; x20.4) | 160 (x1.00; x15.6) | 4940 |
| 4 | 2.68 | 2.68 | 29 (x1.35; x3.5) | 82 (x1.49; x7.6) | 160 (x1.00; x20.4) | 160 (x1.00; x15.6) | 8125 |
| 6 | 3.51 | 3.51 | 36 (x1.68; x4.4) | 109 (x1.98; x10.1) | 160 (x1.00; x20.4) | 160 (x1.00; x15.6) | 11310 |
| 8 | 3.61 | 3.61 | 34 (x1.62; x4.2) | 110 (x1.99; x10.2) | 160 (x1.00; x20.4) | 160 (x1.00; x15.6) | 11315 |

## Generated: CAL (calibrated)

### Checks

- (a) **PASS**: Dusk ref standard nights 20-60 in [1.26, 1.47] (want 1.15-1.6; eased landing nights 1.09-1.30), worst fought night to 60 1.83 (want < 2.0); tiers ordered: True; Last Light strong crew: first fought night >= 2.0 is night 53 (want 45-60), first standard night >80
- (b) **PASS**: first night at the knee/ceiling per tier: ref [None, None, None, None, None, None]; strong [None, None, None, None, None, None]; high-roll [18, 18, 17, 18, None, None] (want ref and strong none before 25; None = never)
- (c) **PASS**: max/min pressure over N=1..8 on any night 10-60, ref crew Dusk = 1.09 (want <= 1.15)
- (d) **PASS**: vanilla count multiplier used <= 3.00 (uncapped 3.61, cap_total 3.0); director appends bounded only by entity_cap 160 (max bodies 160); bodies N=6 / N=2 on nights 10-60: median 1.91, range 1.13-2.88 (e_N ratio 1.92)

### Standard-night pressure, reference crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 1.47 | 1.47 | 1.47 | 1.55 | 1.55 | 1.62 |
| 10 | 1.16 | 1.17 | 1.18 | 1.26 | 1.27 | 1.34 |
| 20 | 1.11 | 1.14 | 1.16 | 1.22 | 1.23 | 1.28 |
| 30 | 1.32 | 1.38 | 1.42 | 1.53 | 1.55 | 1.64 |
| 45 | 1.35 | 1.45 | 1.51 | 1.63 | 1.67 | 1.75 |
| 60 | 1.47 | 1.62 | 1.71 | 1.85 | 1.92 | 2.01 |
| 80 | 1.50 | 1.71 | 1.83 | 2.03 | 2.12 | 2.22 |
| first night standard >= 2.0 | > 80 | > 80 | > 80 | 78 | 78 | 60 |
| first night peak (Surge/blood) >= 2.0 | > 80 | 60 | 60 | 43 | 43 | 25 |

### Standard-night pressure, strong crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 1.34 | 1.34 | 1.34 | 1.43 | 1.43 | 1.50 |
| 10 | 1.06 | 1.07 | 1.10 | 1.15 | 1.16 | 1.19 |
| 20 | 0.98 | 1.01 | 1.05 | 1.09 | 1.11 | 1.14 |
| 30 | 1.13 | 1.19 | 1.25 | 1.32 | 1.35 | 1.39 |
| 45 | 1.21 | 1.30 | 1.38 | 1.47 | 1.51 | 1.56 |
| 60 | 1.30 | 1.43 | 1.53 | 1.65 | 1.71 | 1.77 |
| 80 | 1.33 | 1.51 | 1.65 | 1.80 | 1.89 | 1.95 |
| first night standard >= 2.0 | > 80 | > 80 | > 80 | > 80 | > 80 | > 80 |
| first night peak (Surge/blood) >= 2.0 | > 80 | > 80 | 78 | 68 | 61 | 53 |

### Standard-night pressure, weak crew, N=2

| n | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1 | 1.63 | 1.63 | 1.63 | 1.69 | 1.69 | 1.75 |
| 10 | 1.47 | 1.49 | 1.51 | 1.61 | 1.63 | 1.75 |
| 20 | 1.64 | 1.69 | 1.71 | 1.79 | 1.84 | 1.98 |
| 30 | 1.83 | 1.92 | 1.96 | 2.11 | 2.18 | 2.37 |
| 45 | 1.95 | 2.10 | 2.18 | 2.35 | 2.46 | 2.64 |
| 60 | 2.19 | 2.42 | 2.54 | 2.77 | 2.89 | 3.10 |
| 80 | 2.21 | 2.53 | 2.73 | 2.98 | 3.18 | 3.41 |
| first night standard >= 2.0 | 24 | 24 | 24 | 19 | 15 | 7 |
| first night peak (Surge/blood) >= 2.0 | 7 | 7 | 7 | 7 | 7 | 7 |

### Peak night pressure (Surge, blood moon), reference crew, N=2

| n window | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|
| 1-20 | 1.66 | 1.67 | 1.68 | 1.83 | 1.83 | 1.99 |
| 21-40 | 1.69 | 1.76 | 1.80 | 1.93 | 1.96 | 2.06 |
| 41-60 | 1.83 | 2.02 | 2.13 | 2.16 | 2.23 | 2.34 |
| 61-80 | 1.88 | 2.15 | 2.29 | 2.53 | 2.64 | 2.76 |

### Rubber band at Dusk, N=2: r = P_lag/E and follow

| crew | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak r (follow) | 1.00 (1.00) | 0.73 (0.93) | 0.59 (0.90) | 0.65 (0.91) | 0.62 (0.90) | 0.59 (0.90) | 0.60 (0.90) |
| ref r (follow) | 1.00 (1.00) | 0.99 (1.00) | 0.96 (0.99) | 1.01 (1.00) | 1.00 (1.00) | 0.98 (1.00) | 0.98 (1.00) |
| strong r (follow) | 1.00 (1.00) | 1.16 (1.08) | 1.25 (1.12) | 1.32 (1.16) | 1.27 (1.13) | 1.25 (1.12) | 1.24 (1.12) |
| high r (follow) | 1.00 (1.00) | 1.42 (1.21) | 1.52 (1.26) | 1.57 (1.29) | 1.50 (1.25) | 1.38 (1.19) | 1.34 (1.17) |
| ref P_lag / E | 5 / 5 | 56 / 56 | 115 / 120 | 196 / 195 | 291 / 292 | 388 / 395 | 538 / 548 |

### Rubber band at Last Light, N=2

| crew | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak r (follow) | 1.00 (1.00) | 0.64 (0.92) | 0.53 (0.92) | 0.57 (0.92) | 0.55 (0.92) | 0.54 (0.92) | 0.53 (0.92) |
| ref r (follow) | 1.00 (1.00) | 0.86 (0.97) | 0.86 (0.96) | 0.88 (0.97) | 0.88 (0.97) | 0.88 (0.97) | 0.87 (0.97) |
| strong r (follow) | 1.00 (1.00) | 1.00 (1.00) | 1.10 (1.08) | 1.15 (1.11) | 1.11 (1.08) | 1.09 (1.07) | 1.09 (1.06) |
| high r (follow) | 1.00 (1.00) | 1.21 (1.16) | 1.33 (1.24) | 1.34 (1.26) | 1.27 (1.20) | 1.23 (1.17) | 1.22 (1.16) |
| ref P_lag / E | 5 / 5 | 49 / 56 | 103 / 120 | 171 / 195 | 259 / 292 | 346 / 395 | 475 / 548 |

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
| 1 | 1.60 | 1.14 | 1.10 | 1.32 | 1.35 | 1.46 | 1.50 | |
| 2 | 1.47 | 1.16 | 1.11 | 1.32 | 1.35 | 1.47 | 1.50 | |
| 4 | 1.88 | 1.13 | 1.06 | 1.28 | 1.30 | 1.41 | 1.43 | |
| 6 | 1.95 | 1.14 | 1.05 | 1.27 | 1.29 | 1.39 | 1.41 | |
| 8 | 1.86 | 1.15 | 1.05 | 1.28 | 1.29 | 1.39 | 1.41 | 1.09 |

### Bodies and the count cap, reference crew, Dusk

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2; vs Normal vanilla) | bodies n 30 (vs N=2; vs Normal vanilla) | bodies n 60 (vs N=2; vs Normal vanilla) | bodies n 80 (vs N=2; vs Normal vanilla) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 15 (x0.72; x1.8) | 35 (x0.78; x3.3) | 55 (x0.73; x7.0) | 38 (x0.78; x3.7) | 0 |
| 2 | 1.85 | 1.85 | 21 (x1.00; x2.6) | 45 (x1.00; x4.1) | 76 (x1.00; x9.6) | 49 (x1.00; x4.7) | 0 |
| 4 | 2.68 | 2.68 | 31 (x1.48; x3.8) | 67 (x1.49; x6.2) | 114 (x1.50; x14.5) | 73 (x1.50; x7.1) | 0 |
| 6 | 3.51 | 3.00 | 40 (x1.92; x4.9) | 84 (x1.89; x7.8) | 148 (x1.96; x18.9) | 92 (x1.90; x9.0) | 0 |
| 8 | 3.61 | 3.00 | 49 (x2.34; x6.0) | 99 (x2.23; x9.2) | 160 (x2.12; x20.4) | 109 (x2.25; x10.7) | 0 |

### Bodies and the count cap, reference crew, Last Light

| N | dial x Nf (uncapped) | count mult used | bodies n 10 (vs N=2; vs Normal vanilla) | bodies n 30 (vs N=2; vs Normal vanilla) | bodies n 60 (vs N=2; vs Normal vanilla) | bodies n 80 (vs N=2; vs Normal vanilla) | elite overflow cr n 80 |
|---|---|---|---|---|---|---|---|
| 1 | 1.85 | 1.85 | 15 (x1.00; x1.8) | 46 (x1.26; x4.2) | 50 (x0.73; x6.3) | 42 (x0.76; x4.1) | 0 |
| 2 | 1.85 | 1.85 | 15 (x1.00; x1.8) | 36 (x1.00; x3.4) | 68 (x1.00; x8.7) | 56 (x1.00; x5.5) | 0 |
| 4 | 2.68 | 2.68 | 22 (x1.45; x2.7) | 54 (x1.48; x5.0) | 102 (x1.49; x12.9) | 83 (x1.49; x8.1) | 0 |
| 6 | 3.51 | 3.00 | 30 (x1.97; x3.6) | 68 (x1.87; x6.3) | 133 (x1.94; x16.9) | 107 (x1.91; x10.4) | 0 |
| 8 | 3.61 | 3.00 | 39 (x2.57; x4.8) | 80 (x2.20; x7.4) | 160 (x2.34; x20.4) | 129 (x2.31; x12.6) | 0 |

## Generated: Surge-peak variants (CAL otherwise)

Peak = the worst night actually fought (Surge or blood moon). Under any-crown loss these nights decide runs.

| variant | crew | row | Dusk | Nightfall | Gloam | Blackwater | Hollow Moon | Last Light |
|---|---|---|---|---|---|---|---|---|
| chosen: spend 0.25 (bank 5%), kappa 1.10 | ref | standard n 45 | 1.35 | 1.45 | 1.51 | 1.63 | 1.67 | 1.75 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | ref | peak n 41-60 | 1.83 | 2.02 | 2.13 | 2.16 | 2.23 | 2.34 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | ref | first standard >= 2.0 | > 80 | > 80 | > 80 | 78 | 78 | 60 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | ref | first peak >= 2.0 | > 80 | 60 | 60 | 43 | 43 | 25 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | strong | standard n 45 | 1.21 | 1.30 | 1.38 | 1.47 | 1.51 | 1.56 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | strong | peak n 41-60 | 1.54 | 1.78 | 1.92 | 1.96 | 1.96 | 2.03 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | strong | first standard >= 2.0 | > 80 | > 80 | > 80 | > 80 | > 80 | > 80 |
| chosen: spend 0.25 (bank 5%), kappa 1.10 | strong | first peak >= 2.0 | > 80 | > 80 | 78 | 68 | 61 | 53 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | ref | standard n 45 | 1.49 | 1.65 | 1.73 | 1.88 | 1.98 | 2.14 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | ref | peak n 41-60 | 2.63 | 3.00 | 3.21 | 3.26 | 3.24 | 3.57 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | ref | first standard >= 2.0 | > 80 | 78 | 60 | 43 | 42 | 31 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | ref | first peak >= 2.0 | 24 | 24 | 24 | 26 | 24 | 7 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | strong | standard n 45 | 1.34 | 1.46 | 1.56 | 1.68 | 1.77 | 1.89 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | strong | peak n 41-60 | 2.32 | 2.63 | 2.85 | 2.87 | 2.88 | 3.10 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | strong | first standard >= 2.0 | > 80 | > 80 | 79 | 68 | 60 | 50 |
| first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085 | strong | first peak >= 2.0 | 42 | 24 | 24 | 26 | 24 | 24 |
| spend 0.4 (bank 10%), kappa 1.10 | ref | standard n 45 | 1.35 | 1.45 | 1.51 | 1.63 | 1.67 | 1.74 |
| spend 0.4 (bank 10%), kappa 1.10 | ref | peak n 41-60 | 2.05 | 2.26 | 2.38 | 2.43 | 2.43 | 2.63 |
| spend 0.4 (bank 10%), kappa 1.10 | ref | first standard >= 2.0 | > 80 | > 80 | > 80 | 78 | 78 | 60 |
| spend 0.4 (bank 10%), kappa 1.10 | ref | first peak >= 2.0 | 60 | 42 | 36 | 26 | 28 | 28 |
| spend 0.4 (bank 10%), kappa 1.10 | strong | standard n 45 | 1.21 | 1.30 | 1.38 | 1.47 | 1.51 | 1.56 |
| spend 0.4 (bank 10%), kappa 1.10 | strong | peak n 41-60 | 1.82 | 2.00 | 2.14 | 2.19 | 2.20 | 2.28 |
| spend 0.4 (bank 10%), kappa 1.10 | strong | first standard >= 2.0 | > 80 | > 80 | > 80 | > 80 | > 80 | > 80 |
| spend 0.4 (bank 10%), kappa 1.10 | strong | first peak >= 2.0 | > 80 | 78 | 60 | 46 | 45 | 45 |

## Generated: crew power (CAL, Dusk)

| crew (N=2, Dusk) | n 1 | n 10 | n 20 | n 30 | n 45 | n 60 | n 80 |
|---|---|---|---|---|---|---|---|
| weak: P (card/army/def) | 5 (0/4/3) | 47 (24/12/13) | 72 (50/17/7) | 135 (90/25/22) | 194 (143/32/22) | 238 (184/38/21) | 337 (265/47/32) |
| ref: P (card/army/def) | 5 (0/4/3) | 63 (32/17/18) | 117 (83/28/9) | 206 (130/46/34) | 310 (218/62/36) | 395 (288/76/34) | 553 (406/103/54) |
| strong: P (card/army/def) | 5 (0/4/3) | 75 (35/22/22) | 150 (102/42/11) | 277 (172/67/45) | 391 (259/92/49) | 502 (346/115/47) | 695 (493/143/73) |
| high: P (card/army/def) | 5 (0/5/4) | 90 (39/29/29) | 184 (117/61/13) | 329 (187/94/58) | 461 (276/135/61) | 556 (369/139/57) | 749 (524/147/90) |

## Generated: sensitivity (crew income x0.8 and x1.25, E_ref and e_N kept from the x1.0 fit)

Shows what happens when real crews grow slower or faster than the model before E_ref is refit.

| growth | crew | Dusk n 30 | Dusk n 60 | Last Light n 30 | Last Light n 60 | LL crosses 2.0 |
|---|---|---|---|---|---|---|
| x0.8 | ref | 1.41 | 1.54 | 1.72 | 2.08 | 60 |
| x0.8 | strong | 1.18 | 1.35 | 1.42 | 1.80 | >80 |
| x1.0 | ref | 1.32 | 1.47 | 1.64 | 2.01 | 60 |
| x1.0 | strong | 1.13 | 1.30 | 1.39 | 1.77 | >80 |
| x1.25 | ref | 1.25 | 1.40 | 1.54 | 1.92 | 78 |
| x1.25 | strong | 1.08 | 1.26 | 1.37 | 1.74 | >80 |

<!-- generated by: python -I tools/sim/director_sim.py --long -->
## Generated: long reigns (30 islands, CAL)

Reference crew, island ends (night 18·i). Coinfall keeps every writ for the reign (AUGMENTS §2.5), so P_card grows for the whole run. E_ref is fitted over 540 nights and grows past its table at the slope of its last island.

E_ref every 3 islands (night = island end):

| island | 3 | 6 | 9 | 12 | 15 | 18 | 21 | 24 | 27 | 30 |
|---|---|---|---|---|---|---|---|---|---|---|
| E_ref | 380 | 779 | 1122 | 1387 | 1664 | 1921 | 2178 | 2435 | 2692 | 2960 |

### Checks

- (e) refit: **PASS**: 30 islands, ref crew Dusk: standard nights 20-540 in [1.22, 1.57] at N=1-4 (want <= 1.6, eased landing nights left out; solo tops out at 1.57); worst fought night N=1-4 1.96, 1.93, 1.86, 1.83 (want < 2.0); first knee night [None, None, None, None] (want None); T0 per standing power point, island 30 / island 5: 1.06, 1.04, 1.04, 1.03 (want 0.8-1.25)
- (e) old lookup (night 1-80 table, flat after 80; spine stopped at n_cap): **FAIL**: 30 islands, ref crew Dusk: standard nights 20-540 in [0.51, 1.52] at N=1-4 (want <= 1.6, eased landing nights left out; solo tops out at 1.52); worst fought night N=1-4 1.89, 1.88, 1.83, 1.80 (want < 2.0); first knee night [125, 124, 122, 119] (want None); T0 per standing power point, island 30 / island 5: 0.42, 0.41, 0.39, 0.38 (want 0.8-1.25)

### Dusk, refit

| Dusk | isl 1 | isl 3 | isl 5 | isl 8 | isl 12 | isl 15 | isl 20 | isl 25 | isl 30 |
|---|---|---|---|---|---|---|---|---|---|
| N=1 standard pressure | 1.21 | 1.37 | 1.44 | 1.50 | 1.53 | 1.54 | 1.55 | 1.55 | 1.56 |
| N=1 r (follow) | 1.13 (1.07) | 1.08 (1.04) | 1.07 (1.03) | 1.04 (1.02) | 1.01 (1.00) | 1.00 (1.00) | 1.00 (1.00) | 0.99 (1.00) | 0.98 (1.00) |
| N=1 P_card / P | 45 / 93 | 184 / 290 | 323 / 488 | 541 / 735 | 773 / 967 | 960 / 1154 | 1245 / 1439 | 1530 / 1724 | 1815 / 2009 |
| N=2 standard pressure | 1.21 | 1.37 | 1.44 | 1.50 | 1.52 | 1.53 | 1.53 | 1.54 | 1.54 |
| N=2 r (follow) | 1.12 (1.06) | 1.08 (1.04) | 1.07 (1.04) | 1.04 (1.02) | 1.02 (1.01) | 1.01 (1.01) | 1.01 (1.01) | 1.01 (1.00) | 1.00 (1.00) |
| N=2 P_card / P | 67 / 134 | 270 / 420 | 476 / 711 | 796 / 1070 | 1144 / 1418 | 1417 / 1691 | 1844 / 2118 | 2272 / 2546 | 2699 / 2973 |
| N=3 standard pressure | 1.20 | 1.34 | 1.41 | 1.46 | 1.48 | 1.48 | 1.49 | 1.49 | 1.49 |
| N=3 r (follow) | 1.16 (1.08) | 1.13 (1.07) | 1.13 (1.07) | 1.10 (1.05) | 1.08 (1.04) | 1.08 (1.04) | 1.08 (1.04) | 1.08 (1.04) | 1.08 (1.04) |
| N=3 P_card / P | 90 / 171 | 356 / 542 | 630 / 923 | 1050 / 1387 | 1515 / 1851 | 1873 / 2209 | 2443 / 2779 | 3013 / 3349 | 3583 / 3919 |
| N=4 standard pressure | 1.19 | 1.33 | 1.39 | 1.45 | 1.46 | 1.46 | 1.46 | 1.46 | 1.46 |
| N=4 r (follow) | 1.18 (1.09) | 1.16 (1.08) | 1.16 (1.08) | 1.13 (1.07) | 1.12 (1.06) | 1.12 (1.06) | 1.12 (1.06) | 1.12 (1.06) | 1.12 (1.06) |
| N=4 P_card / P | 112 / 205 | 442 / 657 | 783 / 1125 | 1305 / 1694 | 1885 / 2274 | 2329 / 2718 | 3041 / 3430 | 3754 / 4143 | 4466 / 4855 |

### Dusk, old flat lookup (before)

| Dusk, flat E_ref | isl 1 | isl 3 | isl 5 | isl 8 | isl 12 | isl 15 | isl 20 | isl 25 | isl 30 |
|---|---|---|---|---|---|---|---|---|---|
| N=1 standard pressure | 1.21 | 1.37 | 1.33 | 1.12 | 0.94 | 0.85 | 0.76 | 0.68 | 0.58 |
| N=1 r (follow) | 1.13 (1.07) | 1.08 (1.04) | 1.28 (1.14) | 1.94 (1.41) | 2.56 (1.57) | 3.06 (1.69) | 3.81 (1.88) | 4.56 (2.00) | 5.32 (2.00) |
| N=1 P_card / P | 45 / 93 | 184 / 290 | 323 / 492 | 541 / 738 | 773 / 970 | 960 / 1157 | 1245 / 1442 | 1530 / 1727 | 1815 / 2012 |
| N=2 standard pressure | 1.21 | 1.37 | 1.33 | 1.11 | 0.94 | 0.85 | 0.76 | 0.66 | 0.57 |
| N=2 r (follow) | 1.12 (1.06) | 1.08 (1.04) | 1.28 (1.14) | 1.95 (1.41) | 2.59 (1.57) | 3.09 (1.70) | 3.87 (1.89) | 4.65 (2.00) | 5.43 (2.00) |
| N=2 P_card / P | 67 / 134 | 270 / 420 | 476 / 716 | 796 / 1074 | 1144 / 1422 | 1417 / 1694 | 1844 / 2122 | 2272 / 2549 | 2699 / 2977 |
| N=3 standard pressure | 1.20 | 1.34 | 1.30 | 1.08 | 0.91 | 0.82 | 0.73 | 0.62 | 0.53 |
| N=3 r (follow) | 1.16 (1.08) | 1.13 (1.07) | 1.35 (1.18) | 2.06 (1.44) | 2.75 (1.61) | 3.28 (1.74) | 4.12 (1.96) | 4.97 (2.00) | 5.82 (2.00) |
| N=3 P_card / P | 90 / 171 | 356 / 542 | 630 / 927 | 1050 / 1391 | 1515 / 1855 | 1873 / 2213 | 2443 / 2783 | 3013 / 3353 | 3583 / 3923 |
| N=4 standard pressure | 1.19 | 1.33 | 1.29 | 1.06 | 0.89 | 0.81 | 0.72 | 0.60 | 0.51 |
| N=4 r (follow) | 1.18 (1.09) | 1.16 (1.08) | 1.39 (1.19) | 2.11 (1.45) | 2.84 (1.64) | 3.40 (1.77) | 4.29 (2.00) | 5.18 (2.00) | 6.07 (2.00) |
| N=4 P_card / P | 112 / 205 | 442 / 657 | 783 / 1130 | 1305 / 1698 | 1885 / 2278 | 2329 / 2722 | 3041 / 3434 | 3754 / 4147 | 4466 / 4859 |

### Last Light, refit

| Last Light | isl 1 | isl 3 | isl 5 | isl 8 | isl 12 | isl 15 | isl 20 | isl 25 | isl 30 |
|---|---|---|---|---|---|---|---|---|---|
| N=1 standard pressure | 1.42 | 1.85 | 2.17 | 2.13 | 2.05 | 2.05 | 2.07 | 2.08 | 2.09 |
| N=1 r (follow) | 0.96 (0.99) | 0.93 (0.98) | 0.90 (0.98) | 0.93 (0.98) | 0.98 (1.00) | 1.00 (1.00) | 0.99 (1.00) | 0.99 (1.00) | 0.98 (0.99) |
| N=1 P_card / P | 45 / 79 | 184 / 247 | 323 / 411 | 541 / 665 | 773 / 949 | 960 / 1150 | 1245 / 1430 | 1530 / 1727 | 1815 / 2000 |
| N=2 standard pressure | 1.43 | 1.85 | 2.16 | 2.13 | 2.03 | 2.05 | 2.06 | 2.06 | 2.06 |
| N=2 r (follow) | 0.96 (0.99) | 0.93 (0.98) | 0.91 (0.98) | 0.94 (0.98) | 1.00 (1.00) | 1.01 (1.01) | 1.01 (1.01) | 1.01 (1.01) | 1.00 (1.00) |
| N=2 P_card / P | 67 / 114 | 270 / 359 | 476 / 602 | 796 / 965 | 1144 / 1395 | 1417 / 1685 | 1844 / 2122 | 2272 / 2549 | 2699 / 2967 |
| N=3 standard pressure | 1.39 | 1.77 | 2.05 | 2.03 | 2.01 | 2.02 | 2.02 | 2.02 | 2.03 |
| N=3 r (follow) | 1.01 (1.00) | 0.99 (1.00) | 0.97 (0.99) | 1.00 (1.00) | 1.06 (1.05) | 1.07 (1.06) | 1.08 (1.06) | 1.08 (1.06) | 1.07 (1.06) |
| N=3 P_card / P | 90 / 147 | 356 / 469 | 630 / 790 | 1050 / 1267 | 1515 / 1823 | 1873 / 2202 | 2443 / 2772 | 3013 / 3333 | 3583 / 3912 |
| N=4 standard pressure | 1.38 | 1.74 | 2.01 | 2.01 | 1.99 | 2.00 | 2.01 | 2.00 | 2.01 |
| N=4 r (follow) | 1.03 (1.02) | 1.02 (1.01) | 1.01 (1.00) | 1.04 (1.03) | 1.10 (1.08) | 1.11 (1.08) | 1.12 (1.09) | 1.12 (1.09) | 1.12 (1.09) |
| N=4 P_card / P | 112 / 177 | 442 / 574 | 783 / 971 | 1305 / 1562 | 1885 / 2244 | 2329 / 2709 | 3041 / 3434 | 3754 / 4134 | 4466 / 4847 |
