"""Offline sim of the threat director (docs/design/DIFFICULTY.md) with a simple crew model.

Run:  python -I tools/sim/director_sim.py            (prints the report, markdown)
      python -I tools/sim/director_sim.py --check    (only the (a)-(d) pass/fail lines)

Stdlib only, deterministic (no RNG). Two configs are compared:
  DOC  = DIFFICULTY.md as written before this pass (speed, E_ref = 20*1.05^n, dial outside cap_total,
         Nf on T vs e_N = 1+0.35(N-2), hard follow clamp);
  CAL  = the calibrated values proposed in docs/design/DIFFICULTY-SIM.md.
Every crew number below is an invented model, not telemetry. See DIFFICULTY-SIM.md "Crew model".
"""
import math
import sys

NIGHTS = 80
# Long reigns (Coinfall keeps every writ for the whole reign, AUGMENTS §2.5): the E_ref fit and
# the long-reign section run 30 islands. E_ref is published for nights 0..LONG_NIGHTS and grows
# past the end at the slope of its last island (`e_ref`).
LONG_ISLANDS = 30
ISLAND_LEN = 18  # run nights per island in the model (landings on nights 1, 19, 37, 55, 73)
LONG_NIGHTS = LONG_ISLANDS * ISLAND_LEN
NS = (1, 2, 4, 6, 8)
CREWS = ("weak", "ref", "strong", "high")
LOSE_LINE = 2.0  # DIFFICULTY §3.6: "around 2 it is losing"
WALL_LINE = 1.3  # DIFFICULTY §3.6: "above about 1.3 ... losing walls regularly"

# ---------------------------------------------------------------- rules.rs (crates/kmp-loader/src/rules.rs)
RULES = dict(baseline=2, regular=0.25, boss=0.15, stealer=0.0, max_mult=2.0)


def rules_factor(per, N):
    extra = max(0, N - RULES["baseline"])
    return 1.0 if extra == 0 else min(1.0 + per * extra, RULES["max_mult"])


# vanilla credit shares by category (model): standard nights vs blood moons
SHARE_STD = dict(regular=0.80, boss=0.17, stealer=0.03)
SHARE_BM = dict(regular=0.50, boss=0.45, stealer=0.05)


def nf_blend(N, blood):
    sh = SHARE_BM if blood else SHARE_STD
    return sum(sh[c] * rules_factor(RULES[c], N) for c in sh)


# VeryHard dials (DIFF-LEVERS §2.1), Normal = 1
DIAL = dict(regular=2.0, boss=1.1, stealer=2.0)  # stealers use the regular multiplier in GetEnemies


def dial_blend(blood):
    sh = SHARE_BM if blood else SHARE_STD
    return sum(sh[c] * DIAL[c] for c in sh)


# ---------------------------------------------------------------- tiers
TIER_NAMES = ("Dusk", "Nightfall", "Gloam", "Blackwater", "Hollow Moon", "Last Light")
# economy dial on crew income: Blackwater payouts x0.8 / merchant x0.75 (~0.85 of income),
# Last Light also day length x0.85
TIER_ECON = (1.0, 1.0, 1.0, 0.85, 0.85, 0.85 * 0.85)
# elite share by tier (spend order §3.5), used for the body / elite split
ELITE_SHARE = (0.10, 0.10, 0.18, 0.18, 0.25, 0.30)

DOC_TIERS = [  # g, speed, k_up, ceil, floor, surge_every
    (1.055, 1.00, 0.50, 1.35, 0.85, 6),
    (1.060, 1.00, 0.50, 1.35, 0.85, 6),
    (1.060, 1.00, 0.60, 1.40, 0.87, 6),
    (1.063, 1.05, 0.65, 1.40, 0.88, 5),
    (1.066, 1.10, 0.70, 1.45, 0.90, 4),
    (1.070, 1.15, 0.80, 1.50, 0.92, 4),
]

# Calibrated: g is the pressure slope on top of the expected-power spine (speed dropped).
# ceil is the knee; above it follow keeps rising at k_tail (soft ceiling) up to ceil_hard.
CAL_TIERS = [  # g, speed (dropped: always 1), k_up, ceil (knee), floor, surge_every
    (1.0015, 1.0, 0.50, 1.35, 0.85, 6),
    (1.0030, 1.0, 0.50, 1.35, 0.85, 6),
    (1.0038, 1.0, 0.60, 1.40, 0.87, 6),
    (1.0045, 1.0, 0.65, 1.40, 0.88, 5),
    (1.0050, 1.0, 0.70, 1.45, 0.90, 4),
    (1.0052, 1.0, 0.75, 1.50, 0.92, 4),
]


def base_cfg():
    return dict(
        c0=30.0, n_cap=150, rd_floor=0.6, q_floor=0.15, k_dn=0.25, ema=0.5,
        entity_cap=160, bank_cap=1.5, surge_mult=1.6, quiet_mult=0.75, blood_mult=1.25,
        stress_hi=1.6,
        surge_spend=0.6,  # a Surge spends at most this x T from the bank
        spend_std=0.85,   # share of D a Standard night spends (the rest is banked)  # sim proxy: a night above this pressure counts as high stress -> next night Quiet
    )


def doc_cfg():
    c = base_cfg()
    c.update(name="DOC", tiers=DOC_TIERS, spine="exp", e_ref_kind="exp", e_ref=(20.0, 1.05),
             head_T="nf_regular", e_N=lambda N: 1 + 0.35 * max(0, N - 2), solo=0.85,
             cap_mode="dial_outside", cap_total=3.0, k_tail=0.0, ceil_hard=None)
    return c


def cal_cfg(e_ref_table, e_N_table):
    c = base_cfg()
    # n_cap 80 (was 150): the pressure slope g stops at night 80, the end of the report, so in a
    # 30-island reign the Dusk reference crew levels off under 1.6 and the losing line (long reigns)
    c.update(name="CAL", tiers=CAL_TIERS, spine="eref", kappa=1.10, par=0.8, rd_floor=0.8, surge_mult=1.0, n_cap=80,
             surge_spend=0.25, spend_std=0.95, e_ref_kind="table", e_ref=e_ref_table,
             head_T="e_N", e_N=e_N_closed, e_N_fit=e_N_table, solo=1.0,
             cap_mode="dial_inside", cap_total=3.0, k_tail=0.25, ceil_hard=2.0)
    return c


# E_ref while no card power is measured (Coinfall absent or off): the table fitted before the
# long-reign refit (a 7-writ hand, commit ee72f46's parent), nights 0..80. The loader plans on
# it, flat after night 80, until Coinfall's P_card is read (kmp-director config::E_REF_NO_CARD).
E_REF_NO_CARD_NIGHTS = [
    0.0, 5.0, 10.064888874500978, 13.8319742142955, 17.17528018572873,
    22.63962425799813, 28.263895841388653, 34.570817871881644, 41.312245521996175, 48.3480790446874,
    56.26490889736283, 64.6850979155734, 74.10460446222064, 83.50368959330413, 92.32634741578067,
    98.67459587593547, 103.97185181621552, 108.71575976803108, 113.17199592815626, 116.81758101284635,
    120.06319734714351, 122.37532412560758, 124.64902496556344, 127.32527989881106, 132.44551357617974,
    138.4377517266743, 144.9501698127098, 151.72751189057533, 159.36344833809744, 167.4470113439434,
    176.5517569468585, 185.80419043026666, 194.77399211384912, 200.22156771039715, 203.77626512291442,
    206.37572856268807, 208.57246429457913, 209.9254377268464, 210.91725570897754, 210.9648638630281,
    210.9648638630281, 211.3832292918074, 215.49497412898748, 221.60753086682118, 228.79829236813288,
    236.4837875436993, 244.87051350357135, 253.5817575564504, 263.09283590560585, 272.6662124973487,
    281.8552591256805, 286.233769573754, 288.27816691309897, 289.1645009433245, 289.604924124643,
    289.604924124643, 289.604924124643, 289.604924124643, 289.604924124643, 289.604924124643,
    290.3317904911239, 296.8360150179556, 304.59516930509886, 312.8830130531434, 321.8038788558115,
    330.9680562874098, 340.9134431901411, 351.0891967533464, 361.0191446633136, 364.8849296228329,
    365.650586486547, 365.650586486547, 365.650586486547, 365.650586486547, 365.650586486547,
    365.650586486547, 365.650586486547, 365.650586486547, 365.650586486547, 365.650586486547,
    365.650586486547,
]


def no_card_cfg():
    """A live crew without Coinfall: the CAL config on the no-card E_ref (flat after night 80;
    the padding makes `e_ref`'s tail slope 0) and a crew that never gets a writ (P_card 0)."""
    flat = E_REF_NO_CARD_NIGHTS + [E_REF_NO_CARD_NIGHTS[-1]] * (LONG_NIGHTS - NIGHTS)
    c = cal_cfg(flat, None)
    c.update(name="NO_CARD", cards=False)
    return c


# ---------------------------------------------------------------- crew model
CREW = {
    #         income skill, banner focus, gem shift, skip rate, portals per island (draft days)
    "weak":   dict(skill=0.70, focus=0.30, gem=-0.10, skip=0.20, portal_days=()),
    "ref":    dict(skill=1.00, focus=0.45, gem=0.00, skip=0.00, portal_days=(12,)),
    "strong": dict(skill=1.30, focus=0.60, gem=+0.10, skip=0.00, portal_days=(9, 15)),
    # a lucky, rolling build (the "overpowered" case the rubber band is for)
    "high":   dict(skill=1.70, focus=0.80, gem=+0.25, skip=0.00, portal_days=(5, 9, 15)),
}
GROWTH = 1.0  # sensitivity knob: scales crew income (power growth); see --sens


def coin_factor(N):
    # kingdom income vs a 2-player crew: more monarchs gather and pay more, with falling returns
    return math.sqrt(N / 2.0)


def island_day(n):
    return (n - 1) // ISLAND_LEN, (n - 1) % ISLAND_LEN + 1


def tier_odds(island, opening):
    # AUGMENTS §2.3 (gem share) and crown-screen chance
    if island == 0:
        gem, crown = (0.0 if opening else 0.30), 0.10
    elif island == 1:
        gem, crown = (0.30 if opening else 0.45), 0.15
    else:
        gem, crown = (0.50 if opening else 0.60), 0.20
    return gem, crown


def draft_days(crew, nights=NIGHTS):
    """Draft triggers per island day (AUGMENTS §2.1): landing, blood moon dawns, portal dawns,
    first winter dawn, drought guard (5 dawns without one). One draft per dawn, owed ones queue."""
    plan = {}
    for n in range(1, nights + 1):
        i, d = island_day(n)
        owed = 0
        if d == 1:
            owed += 1
        if d in (8, 15):           # dawn after the blood moons on island days 7 and 14
            owed += 1
        if d - 1 in CREW[crew]["portal_days"]:
            owed += 1
        if d == 10:                # first dawn of winter
            owed += 1
        plan[n] = owed
    out, queue, since = {}, 0, 0
    for n in range(1, nights + 1):
        i, d = island_day(n)
        if d == 1:
            since = 0
        queue += plan[n]
        if queue == 0 and since >= 5:
            queue += 1
        if queue > 0:
            out[n] = True
            queue -= 1
            since = 0
        else:
            out[n] = False
            since += 1
    return out


# Real limits a long reign meets (2026-12-12): unit counts stop the army (P_army of a full kingdom,
# about 40 archers, 10 knights, 10 pikemen and the workers, scaled like income); writ income perks
# stop adding at 25 writs (+50%); the pack has 7 unique Crowns, after which Crown screens close.
ARMY_CAP = 150.0
KC_INCOME_CAP = 25
CROWNS = 7.0


def expected_weight(crew, island, opening, crowns_open):
    gem, crown = tier_odds(island, opening)
    gem = min(1.0, max(0.0, gem + CREW[crew]["gem"]))
    if opening or not crowns_open:
        crown = 0.0
    return crown * 10 + (1 - crown) * (gem * 6 + (1 - gem) * 3)


def banner_points(kcount, focus):
    """Kingdom writs spread over 6 Banners: the main one gets `focus`, the second half the rest,
    the other four share what is left. Raised (3) = +4; Full (5) = +8 and REPLACES Raised."""
    main = kcount * focus
    second = kcount * (1 - focus) * 0.5
    rest = kcount * (1 - focus) * 0.5 / 4
    pts = 0.0
    for c in [main, second] + [rest] * 4:
        c = math.floor(c + 1e-9)
        pts += 8 if c >= 5 else (4 if c >= 3 else 0)
    return pts


# ---------------------------------------------------------------- director maths
def e_ref(cfg, n):
    if cfg["e_ref_kind"] == "exp":
        a, b = cfg["e_ref"]
        return a * b ** n
    t = cfg["e_ref"]
    if cfg.get("legacy_flat"):
        # the lookup before the long-reign refit: the night 1-80 table, flat after night 80
        return t[max(1, min(n, NIGHTS))]
    last = len(t) - 1
    if n > last:
        # past the table: keep growing at the slope of its last island (long reigns keep
        # gaining writs, AUGMENTS §2.5), never flat
        return t[last] + (n - last) * (t[last] - t[last - ISLAND_LEN]) / ISLAND_LEN
    return t[max(1, n)]


def spine(cfg, tier, n):
    g, speed = cfg["tiers"][tier][0], cfg["tiers"][tier][1]
    nc = min(n, cfg["n_cap"])
    if cfg["spine"] == "exp":
        return cfg["c0"] * g ** (nc * speed)
    # expected-power spine: the reference crew's power curve (uncapped: it keeps growing with a
    # long reign's writs) times the tier's pressure slope (stopped at n_cap)
    if cfg.get("legacy_flat"):
        return cfg["kappa"] * e_ref(cfg, nc) * g ** (nc - 1)
    return cfg["kappa"] * e_ref(cfg, n) * g ** (nc - 1)


def follow(cfg, tier, r):
    _, _, k_up, ceil, floor, _ = cfg["tiers"][tier]
    if r >= 1:
        f = 1 + k_up * (r - 1)
        if f <= ceil:
            return f, "up"
        if cfg["k_tail"] <= 0:
            return ceil, "pinned"
        r_knee = 1 + (ceil - 1) / k_up
        f = ceil + cfg["k_tail"] * (r - r_knee)
        if cfg["ceil_hard"] and f >= cfg["ceil_hard"]:
            return cfg["ceil_hard"], "pinned"
        return f, "tail"
    f = 1 + cfg["k_dn"] * (r - 1)
    if f < floor:
        return floor, "floor"
    return f, "dn"


def rd(cfg, n):
    i, d = island_day(n)
    if i == 0:
        return 1.0  # vanilla rampup returns 1.0 on the first island of the first reign
    ramp = 0.2 + 0.8 * min(1.0, (d - 1) / 5.0)
    return max(ramp, cfg["rd_floor"])


def vanilla_normal_credits(n):
    """Credit value of the Normal-difficulty vanilla wave on island day d (model; REF-ASSET shapes:
    about a troll a day, tough trolls and squids later)."""
    i, d = island_day(n)
    return 3 + 1.2 * d + 0.03 * d * d + 2.0 * i


def ramp_vanilla(n):
    i, d = island_day(n)
    if i == 0:
        return 1.0
    return 0.2 + 0.8 * min(1.0, (d - 1) / 5.0)


# ---------------------------------------------------------------- one run
def run(cfg, tier, crew, N, k0=None, growth=None, nights=NIGHTS):
    growth = GROWTH if growth is None else growth
    cp = CREW[crew]
    drafts = draft_days(crew, nights)
    army, dfn = 3.0, 2.0
    crowns_taken = 0.0
    kingdom, personal = [], [[] for _ in range(N)]
    pending_k, pending_p = [], [[] for _ in range(N)]
    p_lag = None
    bank = 0.0
    quiet_next = False
    surge_timer = 0
    rows = []
    for n in range(1, nights + 1):
        i, d = island_day(n)
        blood = d in (7, 14)
        # landing: boat carries most of the army; the new island's walls start nearly bare
        if d == 1 and i > 0:
            army *= 0.75
            dfn = max(dfn * 0.15, 4.0)
        # dawn: writs picked before today enter P
        kingdom += pending_k
        pending_k = []
        for j in range(N):
            personal[j] += pending_p[j]
            # no hand cap: every writ is kept for the reign and every seal weighs in full
            # (AUGMENTS §2.5, 2026-12-12)
            pending_p[j] = []
        kc = len(kingdom)
        p_card = sum(kingdom) + banner_points(kc, cp["focus"]) + sum(sum(h) for h in personal)
        P = p_card + army + dfn
        p_lag = P if p_lag is None else cfg["ema"] * P + (1 - cfg["ema"]) * p_lag
        # plan
        eN = cfg["e_N"](N)
        E = e_ref(cfg, n) * eN
        r = p_lag / E
        fol, state = follow(cfg, tier, r)
        head = rules_factor(RULES["regular"], N) if cfg["head_T"] == "nf_regular" else 1.0
        solo = cfg["solo"] if N == 1 else 1.0
        if cfg["head_T"] == "e_N":
            head = eN
        surge_every = cfg["tiers"][tier][5]
        surge_timer += 1
        night = "std"
        m = 1.0
        T0 = head * rd(cfg, n) * spine(cfg, tier, n) * fol * solo
        if blood:
            night, m = "blood", cfg["blood_mult"]
        elif surge_timer >= surge_every or bank >= 1.2 * T0:
            night, m = "surge", cfg["surge_mult"]
            surge_timer = 0
        elif quiet_next:
            night, m = "quiet", cfg["quiet_mult"]
        T = T0 * m
        # vanilla wave (credits) and the cap on its count multiplier
        nf_b = nf_blend(N, blood)
        if cfg["cap_mode"] == "dial_outside":
            mult = dial_blend(blood) * min(nf_b, cfg["cap_total"])
        else:
            mult = min(dial_blend(blood) * nf_b, cfg["cap_total"])
        uncapped = dial_blend(blood) * nf_b
        W_v = vanilla_normal_credits(n) * ramp_vanilla(n) * mult * (1.3 if blood else 1.0)
        D = min(max(T - W_v, cfg["q_floor"] * T), 3 * T)
        if night == "surge":
            spend = min(bank, cfg["surge_spend"] * T0)
            bank -= spend
            D += spend
        else:
            ratio = 0.6 if night == "quiet" else cfg["spend_std"]
            bank = min(bank + (1 - ratio) * D, cfg["bank_cap"] * T0)
            D *= ratio
        total = W_v + D
        # what a Standard night would field (before banking): the pressure index's numerator
        W_std = W_v / (1.3 if blood else 1.0)
        std_total = max(T0, W_std + cfg["q_floor"] * T0)
        # bodies: vanilla bodies at ~2.2 credits each, director buys elites first (elite share of
        # the wave, x4 credits), then appends at ~3 credits/body up to entity_cap; overflow -> elites
        vb = W_v / 2.2
        elites = min(ELITE_SHARE[tier] * vb, D / (2.2 * 3))
        left = max(0.0, D - elites * 2.2 * 3)
        # overflow to quality (§3.5 step 5): with >= 6x the priciest eligible buy (Crusher 14) left,
        # purchases under 5 credits are skipped, so appends average ~9 credits a body
        cost = 9.0 if left >= 6 * 14 else 3.0
        app = left / cost
        overflow = 0.0
        if vb + app > cfg["entity_cap"]:
            overflow = (vb + app - cfg["entity_cap"]) * cost
            app = max(0.0, cfg["entity_cap"] - vb)
        bodies = vb + app
        normal_bodies = vanilla_normal_credits(n) * ramp_vanilla(n) * (1.3 if blood else 1.0) / 2.2
        # day: economy
        econ = TIER_ECON[tier] * cp["skill"] * coin_factor(N) * growth
        inc = (6 + 0.5 * min(d, 16) + 3.0 * i) * econ * (1 + 0.02 * min(kc, KC_INCOME_CAP))
        def_cap = 40 + 30 * min(i, 3)
        to_def = 0.35 * inc / 2.0
        room = max(0.0, def_cap * coin_factor(N) - dfn)
        dfn += min(to_def, room)
        army += 0.55 * inc / 3.0 + max(0.0, to_def - room) * 2.0 / 3.0
        army = min(army, ARMY_CAP * coin_factor(N))
        # draft by day (enters P at the next dawn)
        if drafts[n] and n > 0 and cfg.get("cards", True):
            # gates (Banner 3+, statues) met from island 2 in the model; closed once the 7 Crowns
            # are expected to be held
            crowns_open = i >= 1 and crowns_taken < CROWNS
            w = expected_weight(crew, i, d == 1, crowns_open) * (1 - cp["skip"])
            if crowns_open and d != 1:
                crowns_taken += tier_odds(i, False)[1]
            pending_k.append(w)
            for j in range(N):
                pending_p[j].append(w)
        P_night = p_card + army + dfn
        ratio_tp = total / P_night
        peak = ratio_tp / k0 if k0 else None
        pi = std_total / P_night / k0 if k0 else None
        # night: attrition grows with pressure
        if peak is not None:
            a = 0.015 + 0.05 * max(0.0, peak - 1.1)
            army *= 1 - min(a, 0.5)
            dfn *= 1 - min(0.03 * max(0.0, peak - 1.2), 0.5)
            quiet_next = peak > cfg["stress_hi"] and night != "surge"
        rows.append(dict(n=n, island=i, d=d, night=night, P=P, P_lag=p_lag, P_night=P_night,
                         p_card=p_card, army=army, dfn=dfn, E=E, r=r, follow=fol, state=state,
                         T0=T0, T=T, W_v=W_v, D=D, total=total, ratio=ratio_tp, pi=pi, peak=peak,
                         mult=mult, uncapped=uncapped, bodies=bodies, elites=elites,
                         overflow=overflow, normal_bodies=normal_bodies, std_pi=None))
    return rows


def k0_for(cfg):
    """Pressure anchor = par: the credits per power point the director aims at for a crew exactly
    at expectation on night 1 (DOC: c0 / E_ref(1); CAL: kappa). Index 1.00 = threat equal to par
    against the power actually standing at night."""
    if cfg["spine"] == "exp":
        return cfg["c0"] / e_ref(cfg, 1)
    return cfg["par"]


def run_n(cfg, tier, crew, N, growth=None, nights=NIGHTS):
    k0 = k0_for(cfg)
    return run(cfg, tier, crew, N, k0=k0, growth=growth, nights=nights)


# ---------------------------------------------------------------- calibration helpers
def fit_e_ref(growth=None):
    """E_ref = the tier-0 reference crew's (N=2) P_lag, smoothed over a centred 9-night window
    (narrower in the first nights) and made monotone. Iterated because attrition depends on pressure, which depends on E_ref."""
    table = [0.0] + [20.0 * 1.05 ** min(n, NIGHTS) for n in range(1, LONG_NIGHTS + 1)]
    e_tab = {N: 1.0 for N in NS}
    for _ in range(6):
        cfg = cal_cfg(table, e_tab)
        rows = run_n(cfg, 0, "ref", 2, growth=growth, nights=LONG_NIGHTS)
        lag = [rw["P_lag"] for rw in rows]
        sm = []
        for k in range(len(lag)):
            rad = min(4, k)  # the window shrinks at the start, so E_ref(1) is the opening P itself
            lo, hi = k - rad, min(len(lag), k + rad + 1)
            sm.append(sum(lag[lo:hi]) / (hi - lo))
        for k in range(1, len(sm)):
            sm[k] = max(sm[k], sm[k - 1])
        table = [0.0] + sm
    return table


def fit_e_N(table, growth=None):
    """e_N(N) = mean over nights 10-60 of P_lag(ref, N) / P_lag(ref, 2), from the crew model."""
    e_tab = {N: 1.0 for N in NS}
    for _ in range(3):
        cfg = cal_cfg(table, e_tab)
        base = run_n(cfg, 0, "ref", 2, growth=growth)
        new = {}
        for N in NS:
            rows = run_n(cfg, 0, "ref", N, growth=growth)
            rat = [rows[k]["P_lag"] / base[k]["P_lag"] for k in range(9, 60)]
            new[N] = round(sum(rat) / len(rat), 2)
        e_tab = new
    return e_tab


def e_N_closed(N):
    # closed form fitted to fit_e_N's table (printed next to it)
    # solo 0.69 (was 0.72): the fit once every writ is kept for the reign (2026-12-12)
    return 1.0 + 0.23 * (N - 2) if N >= 2 else 0.69


# ---------------------------------------------------------------- report
CHECK_NIGHTS = (1, 10, 20, 30, 45, 60, 80)


def std_pi(rows, n):
    """Pressure on night n if it were a Standard night (removes Surge/Quiet/blood spikes)."""
    rw = rows[n - 1]
    return rw["pi"]


def smooth_std(rows):
    # the Standard-night pressure index of every night (night type removed)
    return [rw["pi"] for rw in rows]


def first_cross(curve, line, start=5):
    for k, v in enumerate(curve):
        if k + 1 >= start and v >= line:
            return k + 1
    return None


def first_pin(rows, states=("pinned", "tail")):
    for rw in rows:
        if rw["state"] in states:
            return rw["n"]
    return None


def fmt(x, nd=2):
    return "-" if x is None else f"{x:.{nd}f}"


def pressure_table(cfg, crew, N=2):
    lines = ["| n | " + " | ".join(TIER_NAMES) + " |", "|---|" + "---|" * len(TIER_NAMES)]
    curves = [smooth_std(run_n(cfg, t, crew, N)) for t in range(6)]
    for n in CHECK_NIGHTS:
        lines.append(f"| {n} | " + " | ".join(fmt(c[n - 1]) for c in curves) + " |")
    lose = [first_cross(c, LOSE_LINE) for c in curves]
    lines.append("| first night standard >= 2.0 | " + " | ".join(str(x) if x else "> 80" for x in lose) + " |")
    peaks = [[rw["peak"] for rw in run_n(cfg, t, crew, N)] for t in range(6)]
    pl = [first_cross(c, LOSE_LINE) for c in peaks]
    lines.append("| first night peak (Surge/blood) >= 2.0 | " + " | ".join(str(x) if x else "> 80" for x in pl) + " |")
    return "\n".join(lines), curves


def surge_peaks(cfg, crew, N=2):
    lines = ["| n window | " + " | ".join(TIER_NAMES) + " |", "|---|" + "---|" * len(TIER_NAMES)]
    runs = [run_n(cfg, t, crew, N) for t in range(6)]
    for lo, hi in ((1, 20), (21, 40), (41, 60), (61, 80)):
        cells = []
        for rows in runs:
            pk = max(rw["peak"] for rw in rows[lo - 1:hi])
            cells.append(fmt(pk))
        lines.append(f"| {lo}-{hi} | " + " | ".join(cells) + " |")
    return "\n".join(lines)


def band_table(cfg, tier=0, N=2):
    lines = ["| crew | " + " | ".join(f"n {n}" for n in CHECK_NIGHTS) + " | r at n 30 | follow state at n 30 | first pin (knee) |",
             "|---|" + "---|" * (len(CHECK_NIGHTS) + 3)]
    for crew in CREWS:
        rows = run_n(cfg, tier, crew, N)
        c = smooth_std(rows)
        pin = first_pin(rows)
        lines.append(f"| {crew} | " + " | ".join(fmt(c[n - 1]) for n in CHECK_NIGHTS)
                     + f" | {fmt(rows[29]['r'])} | {rows[29]['state']} | {pin if pin else 'never'} |")
    return "\n".join(lines)


def pin_table(cfg):
    lines = ["| crew | " + " | ".join(TIER_NAMES) + " |", "|---|" + "---|" * len(TIER_NAMES)]
    for crew in CREWS:
        cells = []
        for t in range(6):
            rows = run_n(cfg, t, crew, 2)
            p = first_pin(rows)
            cells.append(str(p) if p else "never")
        lines.append(f"| {crew} | " + " | ".join(cells) + " |")
    return "\n".join(lines)


def r_table(cfg, tier=0, N=2):
    lines = ["| crew | " + " | ".join(f"n {n}" for n in CHECK_NIGHTS) + " |", "|---|" + "---|" * len(CHECK_NIGHTS)]
    for crew in CREWS:
        rows = run_n(cfg, tier, crew, N)
        lines.append(f"| {crew} r (follow) | " + " | ".join(
            f"{rows[n-1]['r']:.2f} ({rows[n-1]['follow']:.2f})" for n in CHECK_NIGHTS) + " |")
    rows = run_n(cfg, tier, "ref", N)
    lines.append("| ref P_lag / E | " + " | ".join(
        f"{rows[n-1]['P_lag']:.0f} / {rows[n-1]['E']:.0f}" for n in CHECK_NIGHTS) + " |")
    return "\n".join(lines)


def n_table(cfg, tier=0, crew="ref"):
    lines = ["| N | " + " | ".join(f"n {n}" for n in CHECK_NIGHTS) + " | max/min over N, n 10-60 |",
             "|---|" + "---|" * (len(CHECK_NIGHTS) + 1)]
    curves = {N: smooth_std(run_n(cfg, tier, crew, N)) for N in NS}
    for N in NS:
        lines.append(f"| {N} | " + " | ".join(fmt(curves[N][n - 1]) for n in CHECK_NIGHTS) + " | |")
    spread = max(max(curves[N][k] for N in NS) / min(curves[N][k] for N in NS) for k in range(9, 60))
    lines[-1] = lines[-1][:-2] + f" {spread:.2f} |"
    return "\n".join(lines), spread


def cap_table(cfg, tier, n_list=(10, 30, 60, 80)):
    lines = ["| N | dial x Nf (uncapped) | count mult used | " + " | ".join(
        f"bodies n {n} (vs N=2; vs Normal vanilla)" for n in n_list) + " | elite overflow cr n 80 |",
             "|---|---|---|" + "---|" * len(n_list) + "---|"]
    base = run_n(cfg, tier, "ref", 2)
    for N in NS:
        rows = run_n(cfg, tier, "ref", N)
        rw = rows[9]
        cells = [f"{rows[n-1]['bodies']:.0f} (x{rows[n-1]['bodies']/base[n-1]['bodies']:.2f}; "
                 f"x{rows[n-1]['bodies']/max(rows[n-1]['normal_bodies'], 1e-9):.1f})" for n in n_list]
        lines.append(f"| {N} | {rw['uncapped']:.2f} | {rw['mult']:.2f} | " + " | ".join(cells)
                     + f" | {rows[79]['overflow']:.0f} |")
    return "\n".join(lines)


def crew_power_table(cfg):
    lines = ["| crew (N=2, Dusk) | " + " | ".join(f"n {n}" for n in CHECK_NIGHTS) + " |",
             "|---|" + "---|" * len(CHECK_NIGHTS)]
    for crew in CREWS:
        rows = run_n(cfg, 0, crew, 2)
        lines.append(f"| {crew}: P (card/army/def) | " + " | ".join(
            f"{rows[n-1]['P']:.0f} ({rows[n-1]['p_card']:.0f}/{rows[n-1]['army']:.0f}/{rows[n-1]['dfn']:.0f})"
            for n in CHECK_NIGHTS) + " |")
    return "\n".join(lines)


def checks(cfg):
    out = []
    # (a) Dusk ref: standard nights 20-60 in ~1.2-1.6 (the 5 eased nights after a landing left out),
    # and no fought night (Surge, blood moon) at the 2.0 lose line before night 60 (any-crown loss);
    # every tier at least as hard as the one below; Last Light strong crew's first fought night at
    # 2.0 falls in nights 45-60
    curves = {(t, c): smooth_std(run_n(cfg, t, c, 2)) for t in range(6) for c in CREWS}
    peaks = {(t, c): [rw["peak"] for rw in run_n(cfg, t, c, 2)] for t in range(6) for c in ("ref", "strong")}
    ref0 = curves[(0, "ref")]
    band = [ref0[k] for k in range(19, 60) if island_day(k + 1)[1] > 5]
    eased = [ref0[k] for k in range(19, 60) if island_day(k + 1)[1] <= 5]
    lo, hi = min(band), max(band)
    pk0 = max(peaks[(0, "ref")][4:60])
    a1 = lo >= 1.15 and hi <= 1.6 and pk0 < LOSE_LINE
    a2 = all(curves[(t, "ref")][k] >= curves[(t - 1, "ref")][k] - 1e-9 for t in range(1, 6) for k in range(10, 80))
    ll = first_cross(peaks[(5, "strong")], LOSE_LINE)
    lls = first_cross(curves[(5, "strong")], LOSE_LINE)
    a3 = ll is not None and 45 <= ll <= 60
    out.append(("a", a1 and a2 and a3,
                f"Dusk ref standard nights 20-60 in [{lo:.2f}, {hi:.2f}] (want 1.15-1.6; eased landing nights "
                f"{min(eased):.2f}-{max(eased):.2f}), worst fought night to 60 {pk0:.2f} (want < 2.0); "
                f"tiers ordered: {a2}; Last Light strong crew: first fought night >= 2.0 is night {ll or '>80'} "
                f"(want 45-60), first standard night {lls or '>80'}"))
    # (b) no pin before n 25 for the reference crew at any tier (and report strong)
    pins = [first_pin(run_n(cfg, t, "ref", 2)) for t in range(6)]
    spins = [first_pin(run_n(cfg, t, "strong", 2)) for t in range(6)]
    hpins = [first_pin(run_n(cfg, t, "high", 2)) for t in range(6)]
    b = all(p is None or p >= 25 for p in pins + spins)
    out.append(("b", b, f"first night at the knee/ceiling per tier: ref {pins}; strong {spins}; high-roll {hpins} "
                        f"(want ref and strong none before 25; None = never)"))
    # (c) pressure equal across N
    _, spread = n_table(cfg)
    out.append(("c", spread <= 1.15, f"max/min pressure over N=1..8 on any night 10-60, ref crew Dusk = {spread:.2f} (want <= 1.15)"))
    # (d) cap_total binds the count multiplier including the dial
    worst = max(rw["mult"] for N in NS for rw in run_n(cfg, 0, "ref", N))
    unc = max(rw["uncapped"] for N in NS for rw in run_n(cfg, 0, "ref", N))
    worst_b = max(rw["bodies"] for N in NS for t in range(6) for rw in run_n(cfg, t, "ref", N))
    d = worst <= cfg["cap_total"] + 1e-9 and worst_b <= cfg["entity_cap"] + 1e-6
    r6 = [run_n(cfg, 0, "ref", 6)[k]["bodies"] / run_n(cfg, 0, "ref", 2)[k]["bodies"] for k in range(9, 60)]
    out.append(("d", d, f"vanilla count multiplier used <= {worst:.2f} (uncapped {unc:.2f}, cap_total {cfg['cap_total']}); "
                        f"director appends bounded only by entity_cap {cfg['entity_cap']} (max bodies {worst_b:.0f}); "
                        f"bodies N=6 / N=2 on nights 10-60: median {sorted(r6)[len(r6) // 2]:.2f}, range {min(r6):.2f}-{max(r6):.2f} "
                        f"(e_N ratio {cfg['e_N'](6):.2f})"))
    return out


LONG_NS = (1, 2, 3, 4)
LONG_ISLAND_ENDS = (1, 3, 5, 8, 12, 15, 20, 25, 30)


def long_runs(cfg, tier, crew="ref"):
    return {N: run_n(cfg, tier, crew, N, nights=LONG_NIGHTS) for N in LONG_NS}


def long_check(cfg):
    """(e) long reigns: over 30 islands the reference crew at Dusk, N=1-4, keeps standard nights at
    most 1.6, target (a)'s top (nights 20+, the eased nights after each landing left out), has no
    fought night at the 2.0 losing line, never reaches the knee (a long reign is not read as a high
    roll), and its threat per standing power point stays level from island 5 to island 30."""
    worst_lo, worst_hi, pins, ratio, peaks, std = 9.0, 0.0, [], [], {}, {}
    for N, rows in long_runs(cfg, 0).items():
        band = [rw["pi"] for rw in rows[19:] if rw["d"] > 5]
        std[N] = max(band)
        worst_lo, worst_hi = min(worst_lo, min(band)), max(worst_hi, max(band))
        pins.append(first_pin(rows))
        peaks[N] = max(rw["peak"] for rw in rows[4:])

        def tp(i):
            sel = [rw for rw in rows if rw["island"] == i and rw["d"] > 5]
            return sum(rw["T0"] for rw in sel) / sum(rw["P_night"] for rw in sel)
        ratio.append(tp(LONG_ISLANDS - 1) / tp(4))
    ok = (worst_hi <= 1.6 and all(peaks[N] < LOSE_LINE for N in LONG_NS)
          and all(p is None for p in pins) and all(0.8 <= x <= 1.25 for x in ratio))
    return ("e", ok, f"30 islands, ref crew Dusk: standard nights 20-{LONG_NIGHTS} in [{worst_lo:.2f}, {worst_hi:.2f}] at N=1-4 "
                     f"(want <= 1.6, eased landing nights left out; solo tops out at {std[1]:.2f}); worst fought night N=1-4 "
                     f"{', '.join(f'{peaks[N]:.2f}' for N in LONG_NS)} (want < 2.0); first knee night {pins} (want None); "
                     f"T0 per standing power point, island 30 / island 5: {', '.join(f'{x:.2f}' for x in ratio)} (want 0.8-1.25)")


def long_table(cfg, tier, title):
    lines = [f"| {title} | " + " | ".join(f"isl {i}" for i in LONG_ISLAND_ENDS) + " |",
             "|---|" + "---|" * len(LONG_ISLAND_ENDS)]
    for N, rows in long_runs(cfg, tier).items():
        at = [rows[i * ISLAND_LEN - 1] for i in LONG_ISLAND_ENDS]
        lines.append(f"| N={N} standard pressure | " + " | ".join(fmt(rw["pi"]) for rw in at) + " |")
        lines.append(f"| N={N} r (follow) | " + " | ".join(f"{rw['r']:.2f} ({rw['follow']:.2f})" for rw in at) + " |")
        lines.append(f"| N={N} P_card / P | " + " | ".join(f"{rw['p_card']:.0f} / {rw['P']:.0f}" for rw in at) + " |")
    return "\n".join(lines)


def print_long(cal):
    p = print
    p("<!-- generated by: python -I tools/sim/director_sim.py --long -->")
    p("## Generated: long reigns (30 islands, CAL)\n")
    p(f"Reference crew, island ends (night 18·i). Coinfall keeps every writ for the reign (AUGMENTS §2.5), so P_card grows "
      f"for the whole run. E_ref is fitted over {LONG_NIGHTS} nights and grows past its table at the slope of its last island.\n")
    p("E_ref every 3 islands (night = island end):\n")
    ends = list(range(3, LONG_ISLANDS + 1, 3))
    p("| island | " + " | ".join(str(i) for i in ends) + " |")
    p("|---|" + "---|" * len(ends))
    p("| E_ref | " + " | ".join(f"{e_ref(cal, i * ISLAND_LEN):.0f}" for i in ends) + " |\n")
    p("### Checks\n")
    flat = dict(cal, legacy_flat=True)
    for name, cfg in (("refit", cal), ("old lookup (night 1-80 table, flat after 80; spine stopped at n_cap)", flat)):
        k, ok, msg = long_check(cfg)
        p(f"- ({k}) {name}: **{'PASS' if ok else 'FAIL'}**: {msg}")
    p("")
    p("### Dusk, refit\n")
    p(long_table(cal, 0, "Dusk") + "\n")
    p("### Dusk, old flat lookup (before)\n")
    p(long_table(flat, 0, "Dusk, flat E_ref") + "\n")
    p("### Last Light, refit\n")
    p(long_table(cal, 5, "Last Light") + "\n")


def main():
    global GROWTH
    try:
        sys.stdout.reconfigure(encoding="utf-8")
    except Exception:
        pass
    only_check = "--check" in sys.argv
    doc = doc_cfg()
    table = fit_e_ref()
    e_tab = fit_e_N(table)
    cal = cal_cfg(table, e_tab)
    if "--long" in sys.argv:
        print_long(cal)
        return
    if only_check:
        for name, cfg in (("DOC", doc), ("CAL", cal)):
            for k, ok, msg in checks(cfg):
                print(f"{name} ({k}) {'PASS' if ok else 'FAIL'}: {msg}")
        k, ok, msg = long_check(cal)
        print(f"CAL ({k}) {'PASS' if ok else 'FAIL'}: {msg}")
        flat = dict(cal, legacy_flat=True)
        k, ok, msg = long_check(flat)
        print(f"CAL with the old flat E_ref ({k}) {'PASS' if ok else 'FAIL'}: {msg}")
        return
    p = print
    p("<!-- generated by: python -I tools/sim/director_sim.py -->")
    p("## Generated: fitted tables\n")
    p("E_ref (tier-0 reference crew, N=2, smoothed P_lag), every 5 nights:\n")
    p("| n | " + " | ".join(str(n) for n in range(1, 81, 5)) + " | 80 |")
    p("|---|" + "---|" * 17)
    p("| E_ref | " + " | ".join(f"{table[n]:.0f}" for n in range(1, 81, 5)) + f" | {table[80]:.0f} |\n")
    p("e_N fitted from the crew model (mean P_lag(N)/P_lag(2) over nights 10-60) vs the closed form 1 + 0.23(N-2) (0.69 solo), and the old forms:\n")
    p("The CAL config runs on the closed form (what DIFFICULTY.md publishes); the fitted column is the evidence for it.\n")
    p("| N | fitted e_N | closed form | old e_N 1+0.35(N-2) | rules.rs Nf regular | Nf blend std / blood |")
    p("|---|---|---|---|---|---|")
    for N in NS:
        p(f"| {N} | {e_tab[N]:.2f} | {e_N_closed(N):.2f} | {1+0.35*max(0,N-2):.2f} | {rules_factor(0.25,N):.2f} | {nf_blend(N,False):.2f} / {nf_blend(N,True):.2f} |")
    p("")
    for name, cfg in (("DOC (as written)", doc), ("CAL (calibrated)", cal)):
        p(f"## Generated: {name}\n")
        p("### Checks\n")
        for k, ok, msg in checks(cfg):
            p(f"- ({k}) **{'PASS' if ok else 'FAIL'}**: {msg}")
        p("")
        p("### Standard-night pressure, reference crew, N=2\n")
        t, _ = pressure_table(cfg, "ref")
        p(t + "\n")
        p("### Standard-night pressure, strong crew, N=2\n")
        t, _ = pressure_table(cfg, "strong")
        p(t + "\n")
        p("### Standard-night pressure, weak crew, N=2\n")
        t, _ = pressure_table(cfg, "weak")
        p(t + "\n")
        p("### Peak night pressure (Surge, blood moon), reference crew, N=2\n")
        p(surge_peaks(cfg, "ref") + "\n")
        p("### Rubber band at Dusk, N=2: r = P_lag/E and follow\n")
        p(r_table(cfg) + "\n")
        p("### Rubber band at Last Light, N=2\n")
        p(r_table(cfg, tier=5) + "\n")
        p("### First night the rubber band reaches its knee/ceiling (N=2)\n")
        p(pin_table(cfg) + "\n")
        p("### Pressure across N, reference crew, Dusk\n")
        t, _ = n_table(cfg)
        p(t + "\n")
        p("### Bodies and the count cap, reference crew, Dusk\n")
        p(cap_table(cfg, 0) + "\n")
        p("### Bodies and the count cap, reference crew, Last Light\n")
        p(cap_table(cfg, 5) + "\n")
    p("## Generated: Surge-peak variants (CAL otherwise)\n")
    p("Peak = the worst night actually fought (Surge or blood moon). Under any-crown loss these nights decide runs.\n")
    first_fit = [(1.0025, 1.0, 0.50, 1.35, 0.85, 6), (1.0045, 1.0, 0.50, 1.35, 0.85, 6),
                 (1.0055, 1.0, 0.60, 1.40, 0.87, 6), (1.0065, 1.0, 0.65, 1.40, 0.88, 5),
                 (1.0075, 1.0, 0.70, 1.45, 0.90, 4), (1.0085, 1.0, 0.75, 1.50, 0.92, 4)]
    variants = [("chosen: spend 0.25 (bank 5%), kappa 1.10", {}),
                ("first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085",
                 {"surge_spend": 0.6, "spend_std": 0.85, "kappa": 1.15, "tiers": first_fit}),
                ("spend 0.4 (bank 10%), kappa 1.10", {"surge_spend": 0.4, "spend_std": 0.90})]
    p("| variant | crew | row | " + " | ".join(TIER_NAMES) + " |")
    p("|---|---|---|" + "---|" * 6)
    for nm, ov in variants:
        cf = dict(cal)
        cf.update(ov)
        for crew in ("ref", "strong"):
            runs = [run_n(cf, t, crew, 2) for t in range(6)]
            p(f"| {nm} | {crew} | standard n 45 | " + " | ".join(fmt(rr[44]['pi']) for rr in runs) + " |")
            p(f"| {nm} | {crew} | peak n 41-60 | " + " | ".join(fmt(max(rw['peak'] for rw in rr[40:60])) for rr in runs) + " |")
            p(f"| {nm} | {crew} | first standard >= 2.0 | " + " | ".join(str(first_cross([rw['pi'] for rw in rr], LOSE_LINE) or "> 80") for rr in runs) + " |")
            p(f"| {nm} | {crew} | first peak >= 2.0 | " + " | ".join(str(first_cross([rw['peak'] for rw in rr], LOSE_LINE) or "> 80") for rr in runs) + " |")
    p("")
    p("## Generated: crew power (CAL, Dusk)\n")
    p(crew_power_table(cal) + "\n")
    p("## Generated: sensitivity (crew income x0.8 and x1.25, E_ref and e_N kept from the x1.0 fit)\n")
    p("Shows what happens when real crews grow slower or faster than the model before E_ref is refit.\n")
    p("| growth | crew | Dusk n 30 | Dusk n 60 | Last Light n 30 | Last Light n 60 | LL crosses 2.0 |")
    p("|---|---|---|---|---|---|---|")
    for gr in (0.8, 1.0, 1.25):
        for crew in ("ref", "strong"):
            c0 = smooth_std(run_n(cal, 0, crew, 2, growth=gr))
            c5 = smooth_std(run_n(cal, 5, crew, 2, growth=gr))
            x = first_cross(c5, LOSE_LINE)
            p(f"| x{gr} | {crew} | {c0[29]:.2f} | {c0[59]:.2f} | {c5[29]:.2f} | {c5[59]:.2f} | {x or '>80'} |")
    p("")


if __name__ == "__main__":
    main()
