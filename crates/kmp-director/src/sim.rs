//! director-sim (DIFFICULTY.md build step D3): the Rust port of tools/sim/director_sim.py.
//!
//! The crew model (income, drafts, banners, attrition, the vanilla wave and the body split) is a
//! line-for-line port of the Python, in the same floating-point order. The director's own maths
//! (follow, S_tier, E, T0, D, night type, bank) runs through this crate's planning code
//! ([`crate::threat`], [`crate::night`]), configured to the sim's assumptions (see
//! [`SimCfg::cal`]). Only the calibrated (CAL) config is ported; the Python's legacy DOC config
//! (the pre-calibration doc values) is not.

use crate::config::{DirectorConfig, Tier, LADDER};
use crate::night::{NightType, Rhythm};
use crate::threat::{self, Branch, Category, HeadcountRules, TargetIn};

pub const NIGHTS: u32 = 80;
pub const ISLAND_LEN: u32 = 18;
/// Long reigns (Coinfall keeps every writ, AUGMENTS §2.5): the E_ref fit runs 30 islands.
pub const LONG_ISLANDS: u32 = 30;
pub const LONG_NIGHTS: u32 = LONG_ISLANDS * ISLAND_LEN;
pub const NS: [u32; 5] = [1, 2, 4, 6, 8];
pub const LOSE_LINE: f64 = 2.0;
pub const CHECK_NIGHTS: [u32; 7] = [1, 10, 20, 30, 45, 60, 80];
pub const TIER_NAMES: [&str; 6] = ["Dusk", "Nightfall", "Gloam", "Blackwater", "Hollow Moon", "Last Light"];

/// The sim's crews.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crew {
    Weak,
    Ref,
    Strong,
    High,
}

impl Crew {
    pub const ALL: [Crew; 4] = [Crew::Weak, Crew::Ref, Crew::Strong, Crew::High];

    pub fn name(self) -> &'static str {
        match self {
            Crew::Weak => "weak",
            Crew::Ref => "ref",
            Crew::Strong => "strong",
            Crew::High => "high",
        }
    }

    pub fn from_name(s: &str) -> Option<Crew> {
        Crew::ALL.iter().copied().find(|c| c.name() == s)
    }

    fn profile(self) -> CrewProfile {
        match self {
            Crew::Weak => CrewProfile { skill: 0.70, focus: 0.30, gem: -0.10, skip: 0.20, portal_days: &[] },
            Crew::Ref => CrewProfile { skill: 1.00, focus: 0.45, gem: 0.00, skip: 0.00, portal_days: &[12] },
            Crew::Strong => CrewProfile { skill: 1.30, focus: 0.60, gem: 0.10, skip: 0.00, portal_days: &[9, 15] },
            Crew::High => CrewProfile { skill: 1.70, focus: 0.80, gem: 0.25, skip: 0.00, portal_days: &[5, 9, 15] },
        }
    }
}

struct CrewProfile {
    skill: f64,
    focus: f64,
    gem: f64,
    skip: f64,
    portal_days: &'static [u32],
}

const SHARE_STD: [f64; 3] = [0.80, 0.17, 0.03];
const SHARE_BM: [f64; 3] = [0.50, 0.45, 0.05];
const CATS: [Category; 3] = [Category::Regular, Category::Boss, Category::Stealer];
/// The sim's dials: stealers on the regular multiplier (2.0), as in the Python. The director's
/// own default holds stealers at 1.0 (DECISIONS 16); the sim keeps its value for parity.
const SIM_DIAL: [f64; 3] = [2.0, 1.1, 2.0];
const TIER_ECON: [f64; 6] = [1.0, 1.0, 1.0, 0.85, 0.85, 0.85 * 0.85];
const ELITE_SHARE: [f64; 6] = [0.10, 0.10, 0.18, 0.18, 0.25, 0.30];

/// (g, speed, k_up, ceil, floor, surge_every), as in the Python.
pub type TierTuple = (f64, f64, f64, f64, f64, u32);

pub const CAL_TIERS: [TierTuple; 6] = [
    (1.0015, 1.0, 0.50, 1.35, 0.85, 6),
    (1.0030, 1.0, 0.50, 1.35, 0.85, 6),
    (1.0038, 1.0, 0.60, 1.40, 0.87, 6),
    (1.0045, 1.0, 0.65, 1.40, 0.88, 5),
    (1.0050, 1.0, 0.70, 1.45, 0.90, 4),
    (1.0052, 1.0, 0.75, 1.50, 0.92, 4),
];

pub const FIRST_FIT_TIERS: [TierTuple; 6] = [
    (1.0025, 1.0, 0.50, 1.35, 0.85, 6),
    (1.0045, 1.0, 0.50, 1.35, 0.85, 6),
    (1.0055, 1.0, 0.60, 1.40, 0.87, 6),
    (1.0065, 1.0, 0.65, 1.40, 0.88, 5),
    (1.0075, 1.0, 0.70, 1.45, 0.90, 4),
    (1.0085, 1.0, 0.75, 1.50, 0.92, 4),
];

/// The sim's configuration of the planning code.
#[derive(Clone, Debug)]
pub struct SimCfg {
    pub dc: DirectorConfig,
    pub tiers: [Tier; 6],
    pub e_ref: Vec<f64>,
    /// The sim's stress proxy: a fought night above this pressure is high stress.
    pub stress_hi: f64,
    pub rules: HeadcountRules,
    /// Whether the modelled crew drafts writs. Off = a crew without Coinfall (`P_card` 0).
    pub cards: bool,
}

/// The ladder with the sim's tier tuple applied. The sim models no relief cooldown (Last
/// Light's once per 12 nights); its bank cap is set through `DirectorConfig::bank_cap`.
pub fn tiers_from(t: &[TierTuple; 6]) -> [Tier; 6] {
    let mut out = LADDER;
    for (i, tt) in t.iter().enumerate() {
        let x = &mut out[i];
        x.g = tt.0;
        x.k_up = tt.2;
        x.ceil = tt.3;
        x.floor = tt.4;
        x.surge_every = tt.5;
        x.relief_cooldown = 0;
    }
    out
}

impl SimCfg {
    /// The Python's CAL config: doc defaults, plus the sim's simplifications (no Surge jitter,
    /// no stress Surge delay, bank cap 1.5 at every step and applied only when banking, stress
    /// proxy 1.6).
    pub fn cal(e_ref: Vec<f64>) -> SimCfg {
        let dc = DirectorConfig {
            bank_cap: Some(1.5),
            bank_cap_each_night: false,
            surge_jitter: false,
            stress_delay: false,
            ..DirectorConfig::default()
        };
        SimCfg { dc, tiers: tiers_from(&CAL_TIERS), e_ref, stress_hi: 1.6, rules: HeadcountRules::default(), cards: true }
    }

    /// A live crew without Coinfall (the Python `no_card_cfg`): the CAL config on the no-card
    /// `E_ref` table, flat after night 80, and a crew that never gets a writ.
    pub fn no_card() -> SimCfg {
        SimCfg { cards: false, ..SimCfg::cal(crate::config::E_REF_NO_CARD.to_vec()) }
    }

    pub fn e_n(&self, n_players: u32) -> f64 {
        crate::config::e_n_default(n_players)
    }
}

/// One simulated night (the Python row).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub n: u32,
    pub island: u32,
    pub d: u32,
    pub night: NightType,
    pub p: f64,
    pub p_lag: f64,
    pub p_night: f64,
    pub p_card: f64,
    pub army: f64,
    pub dfn: f64,
    pub e: f64,
    pub r: f64,
    pub follow: f64,
    pub state: Branch,
    pub t0: f64,
    pub t: f64,
    pub w_v: f64,
    pub dd: f64,
    pub total: f64,
    pub ratio: f64,
    pub pi: f64,
    pub peak: f64,
    pub mult: f64,
    pub uncapped: f64,
    pub bodies: f64,
    pub elites: f64,
    pub overflow: f64,
    pub normal_bodies: f64,
    pub bank: f64,
}

pub fn island_day(n: u32) -> (u32, u32) {
    ((n - 1) / ISLAND_LEN, (n - 1) % ISLAND_LEN + 1)
}

fn coin_factor(players: u32) -> f64 {
    (players as f64 / 2.0).sqrt()
}

fn nf_blend(rules: &HeadcountRules, players: u32, blood: bool) -> f64 {
    let sh = if blood { &SHARE_BM } else { &SHARE_STD };
    let mut s = 0.0;
    for (i, c) in CATS.iter().enumerate() {
        s += sh[i] * rules.nf(*c, players);
    }
    s
}

fn dial_blend(blood: bool) -> f64 {
    let sh = if blood { &SHARE_BM } else { &SHARE_STD };
    let mut s = 0.0;
    for i in 0..3 {
        s += sh[i] * SIM_DIAL[i];
    }
    s
}

fn tier_odds(island: u32, opening: bool) -> (f64, f64) {
    match island {
        0 => (if opening { 0.0 } else { 0.30 }, 0.10),
        1 => (if opening { 0.30 } else { 0.45 }, 0.15),
        _ => (if opening { 0.50 } else { 0.60 }, 0.20),
    }
}

fn draft_days(crew: Crew, nights: u32) -> Vec<bool> {
    let cp = crew.profile();
    let mut plan = vec![0u32; nights as usize + 1];
    for n in 1..=nights {
        let (_, d) = island_day(n);
        let mut owed = 0;
        if d == 1 {
            owed += 1;
        }
        if d == 8 || d == 15 {
            owed += 1;
        }
        if cp.portal_days.contains(&(d - 1)) {
            owed += 1;
        }
        if d == 10 {
            owed += 1;
        }
        plan[n as usize] = owed;
    }
    let mut out = vec![false; nights as usize + 1];
    let (mut queue, mut since) = (0u32, 0u32);
    for n in 1..=nights {
        let (_, d) = island_day(n);
        if d == 1 {
            since = 0;
        }
        queue += plan[n as usize];
        if queue == 0 && since >= 5 {
            queue += 1;
        }
        if queue > 0 {
            out[n as usize] = true;
            queue -= 1;
            since = 0;
        } else {
            since += 1;
        }
    }
    out
}

/// Real limits a long reign meets (the Python `ARMY_CAP`, `KC_INCOME_CAP`, `CROWNS`): unit
/// counts stop the army, writ income perks stop at 25 writs, and the pack has 7 unique Crowns.
pub const ARMY_CAP: f64 = 150.0;
pub const KC_INCOME_CAP: usize = 25;
pub const CROWNS: f64 = 7.0;

fn expected_weight(crew: Crew, island: u32, opening: bool, crowns_open: bool) -> f64 {
    let (gem, mut crown) = tier_odds(island, opening);
    let gem = (gem + crew.profile().gem).clamp(0.0, 1.0);
    if opening || !crowns_open {
        crown = 0.0;
    }
    crown * 10.0 + (1.0 - crown) * (gem * 6.0 + (1.0 - gem) * 3.0)
}

fn banner_points(kcount: usize, focus: f64) -> f64 {
    let k = kcount as f64;
    let main = k * focus;
    let second = k * (1.0 - focus) * 0.5;
    let rest = k * (1.0 - focus) * 0.5 / 4.0;
    let mut pts = 0.0;
    for c in [main, second, rest, rest, rest, rest] {
        let c = (c + 1e-9).floor();
        pts += crate::power::banner_points(c as u32);
    }
    pts
}

fn rd_sim(cfg: &SimCfg, n: u32) -> f64 {
    let (i, _) = island_day(n);
    if i == 0 {
        return 1.0; // vanilla rampup is 1.0 on the first island of the first reign
    }
    threat::rd(&cfg.dc, ramp_vanilla(n))
}

fn vanilla_normal_credits(n: u32) -> f64 {
    let (i, d) = island_day(n);
    let d = d as f64;
    3.0 + 1.2 * d + 0.03 * d * d + 2.0 * i as f64
}

fn ramp_vanilla(n: u32) -> f64 {
    let (i, d) = island_day(n);
    if i == 0 {
        return 1.0;
    }
    0.2 + 0.8 * ((d - 1) as f64 / 5.0).min(1.0)
}

/// One run (the Python `run`, with `k0` = par), the report's 80 nights.
pub fn run(cfg: &SimCfg, tier: usize, crew: Crew, players: u32, growth: f64) -> Vec<Row> {
    run_nights(cfg, tier, crew, players, growth, NIGHTS)
}

/// One run of `nights` nights.
pub fn run_nights(cfg: &SimCfg, tier: usize, crew: Crew, players: u32, growth: f64, nights: u32) -> Vec<Row> {
    let cp = crew.profile();
    let t = &cfg.tiers[tier];
    let dc = &cfg.dc;
    let k0 = dc.par;
    let drafts = draft_days(crew, nights);
    let (mut army, mut dfn) = (3.0f64, 2.0f64);
    let mut crowns_taken = 0.0f64;
    let np = players as usize;
    let mut kingdom: Vec<f64> = Vec::new();
    let mut personal: Vec<Vec<f64>> = vec![Vec::new(); np];
    let mut pending_k: Vec<f64> = Vec::new();
    let mut pending_p: Vec<Vec<f64>> = vec![Vec::new(); np];
    let mut ema = crate::power::Ema::default();
    let mut rhythm = Rhythm::new(dc, t);
    let mut rows = Vec::with_capacity(nights as usize);
    for n in 1..=nights {
        let (i, d) = island_day(n);
        let blood = d == 7 || d == 14;
        if d == 1 && i > 0 {
            army *= 0.75;
            dfn = (dfn * 0.15).max(4.0);
            rhythm.land();
        }
        kingdom.append(&mut pending_k);
        for j in 0..np {
            let mut add = std::mem::take(&mut pending_p[j]);
            // No hand cap: every writ is kept for the reign (AUGMENTS §2.5, 2026-12-12).
            personal[j].append(&mut add);
        }
        let kc = kingdom.len();
        let mut sk = 0.0;
        for w in &kingdom {
            sk += *w;
        }
        let mut ps = 0.0;
        for h in &personal {
            let mut s = 0.0;
            for w in h {
                s += *w;
            }
            ps += s;
        }
        let p_card = sk + banner_points(kc, cp.focus) + ps;
        let p = p_card + army + dfn;
        let p_lag = ema.update(dc.ema_alpha, p);
        // plan, through the director's own code
        let e_n = cfg.e_n(players);
        let target = threat::target(dc, t, &cfg.e_ref, TargetIn { n, e_n, rd: rd_sim(cfg, n), p_lag });
        let t0 = target.t0;
        let nf_b = nf_blend(&cfg.rules, players, blood);
        let mult = (dial_blend(blood) * nf_b).min(dc.cap_total);
        let uncapped = dial_blend(blood) * nf_b;
        let bm = if blood { 1.3 } else { 1.0 };
        let w_v = vanilla_normal_credits(n) * ramp_vanilla(n) * mult * bm;
        let plan = rhythm.plan(dc, t, n, t0, blood, w_v);
        let dd = plan.d;
        let total = w_v + dd;
        let w_std = w_v / bm;
        let std_total = t0.max(w_std + dc.q_floor * t0);
        let vb = w_v / 2.2;
        let elites = (ELITE_SHARE[tier] * vb).min(dd / (2.2 * 3.0));
        let left = (dd - elites * 2.2 * 3.0).max(0.0);
        let cost = if left >= 6.0 * 14.0 { 9.0 } else { 3.0 };
        let mut app = left / cost;
        let mut overflow = 0.0;
        let cap = dc.entity_cap as f64;
        if vb + app > cap {
            overflow = (vb + app - cap) * cost;
            app = (cap - vb).max(0.0);
        }
        let bodies = vb + app;
        let normal_bodies = vanilla_normal_credits(n) * ramp_vanilla(n) * bm / 2.2;
        // day: economy
        let econ = TIER_ECON[tier] * cp.skill * coin_factor(players) * growth;
        let inc = (6.0 + 0.5 * d.min(16) as f64 + 3.0 * i as f64) * econ * (1.0 + 0.02 * kc.min(KC_INCOME_CAP) as f64);
        let def_cap = (40 + 30 * i.min(3)) as f64;
        let to_def = 0.35 * inc / 2.0;
        let room = (def_cap * coin_factor(players) - dfn).max(0.0);
        dfn += to_def.min(room);
        army += 0.55 * inc / 3.0 + (to_def - room).max(0.0) * 2.0 / 3.0;
        army = army.min(ARMY_CAP * coin_factor(players));
        if cfg.cards && drafts[n as usize] {
            let crowns_open = i >= 1 && crowns_taken < CROWNS;
            let w = expected_weight(crew, i, d == 1, crowns_open) * (1.0 - cp.skip);
            if crowns_open && d != 1 {
                crowns_taken += tier_odds(i, false).1;
            }
            pending_k.push(w);
            for pp in pending_p.iter_mut() {
                pp.push(w);
            }
        }
        let p_night = p_card + army + dfn;
        let ratio = total / p_night;
        let peak = ratio / k0;
        let pi = std_total / p_night / k0;
        let a = 0.015 + 0.05 * (peak - 1.1).max(0.0);
        army *= 1.0 - a.min(0.5);
        dfn *= 1.0 - (0.03 * (peak - 1.2).max(0.0)).min(0.5);
        let surge = matches!(plan.night, NightType::Surge { .. });
        rhythm.dawn(dc, peak > cfg.stress_hi, surge);
        rows.push(Row {
            n,
            island: i,
            d,
            night: plan.night,
            p,
            p_lag,
            p_night,
            p_card,
            army,
            dfn,
            e: target.e,
            r: target.r,
            follow: target.follow,
            state: target.branch,
            t0,
            t: plan.t,
            w_v,
            dd,
            total,
            ratio,
            pi,
            peak,
            mult,
            uncapped,
            bodies,
            elites,
            overflow,
            normal_bodies,
            bank: rhythm.bank,
        });
    }
    rows
}

/// The fitted E_ref table (Python `fit_e_ref`): the tier-0 reference crew's P_lag at N=2,
/// smoothed over a centred 9-night window and made monotone; six passes.
pub fn fit_e_ref(growth: f64) -> Vec<f64> {
    let mut table: Vec<f64> =
        std::iter::once(0.0).chain((1..=LONG_NIGHTS).map(|n| 20.0 * 1.05f64.powf(n.min(NIGHTS) as f64))).collect();
    for _ in 0..6 {
        let cfg = SimCfg::cal(table.clone());
        let rows = run_nights(&cfg, 0, Crew::Ref, 2, growth, LONG_NIGHTS);
        let lag: Vec<f64> = rows.iter().map(|r| r.p_lag).collect();
        let mut sm = Vec::with_capacity(lag.len());
        for k in 0..lag.len() {
            let rad = k.min(4);
            let (lo, hi) = (k - rad, lag.len().min(k + rad + 1));
            let mut s = 0.0;
            for v in &lag[lo..hi] {
                s += *v;
            }
            sm.push(s / (hi - lo) as f64);
        }
        for k in 1..sm.len() {
            sm[k] = sm[k].max(sm[k - 1]);
        }
        table = std::iter::once(0.0).chain(sm).collect();
    }
    table
}

fn py_round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap()
}

/// e_N fitted from the crew model (Python `fit_e_N`): mean P_lag(N)/P_lag(2) over nights 10-60.
pub fn fit_e_n(table: &[f64], growth: f64) -> Vec<(u32, f64)> {
    let cfg = SimCfg::cal(table.to_vec());
    let base = run(&cfg, 0, Crew::Ref, 2, growth);
    let mut out = Vec::new();
    for n_p in NS {
        let rows = run(&cfg, 0, Crew::Ref, n_p, growth);
        let mut s = 0.0;
        for k in 9..60 {
            s += rows[k].p_lag / base[k].p_lag;
        }
        out.push((n_p, py_round2(s / 51.0)));
    }
    out
}

// ---------------------------------------------------------------- report

fn f2(x: f64) -> String {
    format!("{x:.2}")
}

fn first_cross(curve: &[f64], line: f64, start: usize) -> Option<u32> {
    curve.iter().enumerate().find(|(k, v)| k + 1 >= start && **v >= line).map(|(k, _)| k as u32 + 1)
}

fn first_pin(rows: &[Row]) -> Option<u32> {
    rows.iter().find(|r| matches!(r.state, Branch::Pinned | Branch::Tail)).map(|r| r.n)
}

fn or80(x: Option<u32>) -> String {
    x.map(|v| v.to_string()).unwrap_or_else(|| "> 80".into())
}

fn py_list(v: &[Option<u32>]) -> String {
    let items: Vec<String> = v.iter().map(|x| x.map(|n| n.to_string()).unwrap_or_else(|| "None".into())).collect();
    format!("[{}]", items.join(", "))
}

/// Python's `str(float)` for the values printed here.
fn py_float(x: f64) -> String {
    if x.fract() == 0.0 {
        format!("{x:.1}")
    } else {
        format!("{x}")
    }
}

fn pis(rows: &[Row]) -> Vec<f64> {
    rows.iter().map(|r| r.pi).collect()
}

fn peaks(rows: &[Row]) -> Vec<f64> {
    rows.iter().map(|r| r.peak).collect()
}

fn max_peak(rows: &[Row]) -> f64 {
    rows.iter().map(|r| r.peak).fold(f64::NEG_INFINITY, f64::max)
}

fn header(first: &str) -> String {
    format!("| {first} | {} |\n|---|{}", TIER_NAMES.join(" | "), "---|".repeat(6))
}

fn nights_header(first: &str, extra: &str, extra_cols: usize) -> String {
    let ns: Vec<String> = CHECK_NIGHTS.iter().map(|n| format!("n {n}")).collect();
    format!("| {first} | {}{extra} |\n|---|{}", ns.join(" | "), "---|".repeat(CHECK_NIGHTS.len() + extra_cols))
}

fn pressure_table(cfg: &SimCfg, crew: Crew) -> String {
    let runs: Vec<Vec<Row>> = (0..6).map(|t| run(cfg, t, crew, 2, 1.0)).collect();
    let curves: Vec<Vec<f64>> = runs.iter().map(|r| pis(r)).collect();
    let mut lines = vec![header("n")];
    for n in CHECK_NIGHTS {
        let cells: Vec<String> = curves.iter().map(|c| f2(c[n as usize - 1])).collect();
        lines.push(format!("| {n} | {} |", cells.join(" | ")));
    }
    let lose: Vec<String> = curves.iter().map(|c| or80(first_cross(c, LOSE_LINE, 5))).collect();
    lines.push(format!("| first night standard >= 2.0 | {} |", lose.join(" | ")));
    let pl: Vec<String> = runs.iter().map(|r| or80(first_cross(&peaks(r), LOSE_LINE, 5))).collect();
    lines.push(format!("| first night peak (Surge/blood) >= 2.0 | {} |", pl.join(" | ")));
    lines.join("\n")
}

fn surge_peaks(cfg: &SimCfg, crew: Crew) -> String {
    let runs: Vec<Vec<Row>> = (0..6).map(|t| run(cfg, t, crew, 2, 1.0)).collect();
    let mut lines = vec![header("n window")];
    for (lo, hi) in [(1usize, 20usize), (21, 40), (41, 60), (61, 80)] {
        let cells: Vec<String> = runs.iter().map(|r| f2(max_peak(&r[lo - 1..hi]))).collect();
        lines.push(format!("| {lo}-{hi} | {} |", cells.join(" | ")));
    }
    lines.join("\n")
}

fn r_table(cfg: &SimCfg, tier: usize) -> String {
    let mut lines = vec![nights_header("crew", "", 0)];
    for crew in Crew::ALL {
        let rows = run(cfg, tier, crew, 2, 1.0);
        let cells: Vec<String> = CHECK_NIGHTS
            .iter()
            .map(|n| format!("{:.2} ({:.2})", rows[*n as usize - 1].r, rows[*n as usize - 1].follow))
            .collect();
        lines.push(format!("| {} r (follow) | {} |", crew.name(), cells.join(" | ")));
    }
    let rows = run(cfg, tier, Crew::Ref, 2, 1.0);
    let cells: Vec<String> = CHECK_NIGHTS
        .iter()
        .map(|n| format!("{:.0} / {:.0}", rows[*n as usize - 1].p_lag, rows[*n as usize - 1].e))
        .collect();
    lines.push(format!("| ref P_lag / E | {} |", cells.join(" | ")));
    lines.join("\n")
}

fn pin_table(cfg: &SimCfg) -> String {
    let mut lines = vec![header("crew")];
    for crew in Crew::ALL {
        let cells: Vec<String> = (0..6)
            .map(|t| first_pin(&run(cfg, t, crew, 2, 1.0)).map(|p| p.to_string()).unwrap_or_else(|| "never".into()))
            .collect();
        lines.push(format!("| {} | {} |", crew.name(), cells.join(" | ")));
    }
    lines.join("\n")
}

fn n_table(cfg: &SimCfg, tier: usize, crew: Crew) -> (String, f64) {
    let mut lines = vec![nights_header("N", " | max/min over N, n 10-60", 1)];
    let curves: Vec<Vec<f64>> = NS.iter().map(|np| pis(&run(cfg, tier, crew, *np, 1.0))).collect();
    for (idx, np) in NS.iter().enumerate() {
        let cells: Vec<String> = CHECK_NIGHTS.iter().map(|n| f2(curves[idx][*n as usize - 1])).collect();
        lines.push(format!("| {np} | {} | |", cells.join(" | ")));
    }
    let mut spread = f64::NEG_INFINITY;
    for k in 9..60 {
        let mx = curves.iter().map(|c| c[k]).fold(f64::NEG_INFINITY, f64::max);
        let mn = curves.iter().map(|c| c[k]).fold(f64::INFINITY, f64::min);
        spread = spread.max(mx / mn);
    }
    let last = lines.pop().unwrap();
    lines.push(format!("{} {spread:.2} |", &last[..last.len() - 2]));
    (lines.join("\n"), spread)
}

fn cap_table(cfg: &SimCfg, tier: usize) -> String {
    let n_list = [10usize, 30, 60, 80];
    let heads: Vec<String> = n_list.iter().map(|n| format!("bodies n {n} (vs N=2; vs Normal vanilla)")).collect();
    let mut lines = vec![
        format!("| N | dial x Nf (uncapped) | count mult used | {} | elite overflow cr n 80 |", heads.join(" | ")),
        format!("|---|---|---|{}---|", "---|".repeat(n_list.len())),
    ];
    let base = run(cfg, tier, Crew::Ref, 2, 1.0);
    for np in NS {
        let rows = run(cfg, tier, Crew::Ref, np, 1.0);
        let rw = &rows[9];
        let cells: Vec<String> = n_list
            .iter()
            .map(|n| {
                let r = &rows[n - 1];
                format!("{:.0} (x{:.2}; x{:.1})", r.bodies, r.bodies / base[n - 1].bodies, r.bodies / r.normal_bodies.max(1e-9))
            })
            .collect();
        lines.push(format!("| {np} | {:.2} | {:.2} | {} | {:.0} |", rw.uncapped, rw.mult, cells.join(" | "), rows[79].overflow));
    }
    lines.join("\n")
}

fn crew_power_table(cfg: &SimCfg) -> String {
    let mut lines = vec![nights_header("crew (N=2, Dusk)", "", 0)];
    for crew in Crew::ALL {
        let rows = run(cfg, 0, crew, 2, 1.0);
        let cells: Vec<String> = CHECK_NIGHTS
            .iter()
            .map(|n| {
                let r = &rows[*n as usize - 1];
                format!("{:.0} ({:.0}/{:.0}/{:.0})", r.p, r.p_card, r.army, r.dfn)
            })
            .collect();
        lines.push(format!("| {}: P (card/army/def) | {} |", crew.name(), cells.join(" | ")));
    }
    lines.join("\n")
}

fn fmin(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::INFINITY, f64::min)
}

fn fmax(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

/// The Python `checks` (targets (a)-(d)) for this config.
pub fn checks(cfg: &SimCfg) -> Vec<(char, bool, String)> {
    let mut out = Vec::new();
    let runs = |t: usize, c: Crew| run(cfg, t, c, 2, 1.0);
    let ref_curves: Vec<Vec<f64>> = (0..6).map(|t| pis(&runs(t, Crew::Ref))).collect();
    let strong5 = runs(5, Crew::Strong);
    let ref0 = &ref_curves[0];
    let band: Vec<f64> = (19..60).filter(|k| island_day(*k as u32 + 1).1 > 5).map(|k| ref0[k]).collect();
    let eased: Vec<f64> = (19..60).filter(|k| island_day(*k as u32 + 1).1 <= 5).map(|k| ref0[k]).collect();
    let (lo, hi) = (fmin(&band), fmax(&band));
    let pk0 = fmax(&peaks(&runs(0, Crew::Ref))[4..60]);
    let a1 = lo >= 1.15 && hi <= 1.6 && pk0 < LOSE_LINE;
    let a2 = (1..6).all(|t| (10..80).all(|k| ref_curves[t][k] >= ref_curves[t - 1][k] - 1e-9));
    let ll = first_cross(&peaks(&strong5), LOSE_LINE, 5);
    let lls = first_cross(&pis(&strong5), LOSE_LINE, 5);
    let a3 = matches!(ll, Some(x) if (45..=60).contains(&x));
    let pyb = |b: bool| if b { "True" } else { "False" };
    let gt80 = |x: Option<u32>| x.map(|v| v.to_string()).unwrap_or_else(|| ">80".into());
    out.push((
        'a',
        a1 && a2 && a3,
        format!(
            "Dusk ref standard nights 20-60 in [{lo:.2}, {hi:.2}] (want 1.15-1.6; eased landing nights {:.2}-{:.2}), \
             worst fought night to 60 {pk0:.2} (want < 2.0); tiers ordered: {}; Last Light strong crew: first fought \
             night >= 2.0 is night {} (want 45-60), first standard night {}",
            fmin(&eased),
            fmax(&eased),
            pyb(a2),
            gt80(ll),
            gt80(lls)
        ),
    ));
    let pins: Vec<Option<u32>> = (0..6).map(|t| first_pin(&runs(t, Crew::Ref))).collect();
    let spins: Vec<Option<u32>> = (0..6).map(|t| first_pin(&runs(t, Crew::Strong))).collect();
    let hpins: Vec<Option<u32>> = (0..6).map(|t| first_pin(&runs(t, Crew::High))).collect();
    let b = pins.iter().chain(spins.iter()).all(|p| p.map_or(true, |x| x >= 25));
    out.push((
        'b',
        b,
        format!(
            "first night at the knee/ceiling per tier: ref {}; strong {}; high-roll {} (want ref and strong none before 25; None = never)",
            py_list(&pins),
            py_list(&spins),
            py_list(&hpins)
        ),
    ));
    let (_, spread) = n_table(cfg, 0, Crew::Ref);
    out.push((
        'c',
        spread <= 1.15,
        format!("max/min pressure over N=1..8 on any night 10-60, ref crew Dusk = {spread:.2} (want <= 1.15)"),
    ));
    let dusk_runs: Vec<Vec<Row>> = NS.iter().map(|np| run(cfg, 0, Crew::Ref, *np, 1.0)).collect();
    let worst = dusk_runs.iter().flatten().map(|r| r.mult).fold(f64::NEG_INFINITY, f64::max);
    let unc = dusk_runs.iter().flatten().map(|r| r.uncapped).fold(f64::NEG_INFINITY, f64::max);
    let mut worst_b = f64::NEG_INFINITY;
    for np in NS {
        for t in 0..6 {
            for r in run(cfg, t, Crew::Ref, np, 1.0) {
                worst_b = worst_b.max(r.bodies);
            }
        }
    }
    let d = worst <= cfg.dc.cap_total + 1e-9 && worst_b <= cfg.dc.entity_cap as f64 + 1e-6;
    let r6run = run(cfg, 0, Crew::Ref, 6, 1.0);
    let r2run = run(cfg, 0, Crew::Ref, 2, 1.0);
    let mut r6: Vec<f64> = (9..60).map(|k| r6run[k].bodies / r2run[k].bodies).collect();
    let (r6min, r6max) = (fmin(&r6), fmax(&r6));
    r6.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out.push((
        'd',
        d,
        format!(
            "vanilla count multiplier used <= {worst:.2} (uncapped {unc:.2}, cap_total {}); director appends bounded only by \
             entity_cap {} (max bodies {worst_b:.0}); bodies N=6 / N=2 on nights 10-60: median {:.2}, range {r6min:.2}-{r6max:.2} \
             (e_N ratio {:.2})",
            py_float(cfg.dc.cap_total),
            cfg.dc.entity_cap,
            r6[r6.len() / 2],
            cfg.e_n(6)
        ),
    ));
    out
}

/// The full report: the Python's output with its legacy DOC section left out.
pub fn report() -> String {
    let mut o = String::new();
    let mut p = |s: &str| {
        o.push_str(s);
        o.push('\n');
    };
    let table = fit_e_ref(1.0);
    let e_tab = fit_e_n(&table, 1.0);
    let cal = SimCfg::cal(table.clone());
    p("<!-- generated by: python -I tools/sim/director_sim.py -->");
    p("## Generated: fitted tables\n");
    p("E_ref (tier-0 reference crew, N=2, smoothed P_lag), every 5 nights:\n");
    let ns: Vec<String> = (1..81u32).step_by(5).map(|n| n.to_string()).collect();
    p(&format!("| n | {} | 80 |", ns.join(" | ")));
    p(&format!("|---|{}", "---|".repeat(17)));
    let es: Vec<String> = (1..81usize).step_by(5).map(|n| format!("{:.0}", table[n])).collect();
    p(&format!("| E_ref | {} | {:.0} |\n", es.join(" | "), table[80]));
    p("e_N fitted from the crew model (mean P_lag(N)/P_lag(2) over nights 10-60) vs the closed form 1 + 0.23(N-2) (0.69 solo), and the old forms:\n");
    p("The CAL config runs on the closed form (what DIFFICULTY.md publishes); the fitted column is the evidence for it.\n");
    p("| N | fitted e_N | closed form | old e_N 1+0.35(N-2) | rules.rs Nf regular | Nf blend std / blood |");
    p("|---|---|---|---|---|---|");
    for (np, fitted) in &e_tab {
        p(&format!(
            "| {np} | {fitted:.2} | {:.2} | {:.2} | {:.2} | {:.2} / {:.2} |",
            cal.e_n(*np),
            1.0 + 0.35 * np.saturating_sub(2) as f64,
            cal.rules.nf(Category::Regular, *np),
            nf_blend(&cal.rules, *np, false),
            nf_blend(&cal.rules, *np, true)
        ));
    }
    p("");
    p("## Generated: CAL (calibrated)\n");
    p("### Checks\n");
    for (k, ok, msg) in checks(&cal) {
        p(&format!("- ({k}) **{}**: {msg}", if ok { "PASS" } else { "FAIL" }));
    }
    p("");
    for (title, crew) in [("reference", Crew::Ref), ("strong", Crew::Strong), ("weak", Crew::Weak)] {
        p(&format!("### Standard-night pressure, {title} crew, N=2\n"));
        p(&(pressure_table(&cal, crew) + "\n"));
    }
    p("### Peak night pressure (Surge, blood moon), reference crew, N=2\n");
    p(&(surge_peaks(&cal, Crew::Ref) + "\n"));
    p("### Rubber band at Dusk, N=2: r = P_lag/E and follow\n");
    p(&(r_table(&cal, 0) + "\n"));
    p("### Rubber band at Last Light, N=2\n");
    p(&(r_table(&cal, 5) + "\n"));
    p("### First night the rubber band reaches its knee/ceiling (N=2)\n");
    p(&(pin_table(&cal) + "\n"));
    p("### Pressure across N, reference crew, Dusk\n");
    p(&(n_table(&cal, 0, Crew::Ref).0 + "\n"));
    p("### Bodies and the count cap, reference crew, Dusk\n");
    p(&(cap_table(&cal, 0) + "\n"));
    p("### Bodies and the count cap, reference crew, Last Light\n");
    p(&(cap_table(&cal, 5) + "\n"));
    p("## Generated: Surge-peak variants (CAL otherwise)\n");
    p("Peak = the worst night actually fought (Surge or blood moon). Under any-crown loss these nights decide runs.\n");
    let mut v_first = cal.clone();
    v_first.dc.surge_spend = 0.6;
    v_first.dc.spend_std = 0.85;
    v_first.dc.kappa = 1.15;
    v_first.tiers = tiers_from(&FIRST_FIT_TIERS);
    let mut v_mid = cal.clone();
    v_mid.dc.surge_spend = 0.4;
    v_mid.dc.spend_std = 0.90;
    let variants = [
        ("chosen: spend 0.25 (bank 5%), kappa 1.10", cal.clone()),
        ("first fit: spend 0.6 (bank 15%), kappa 1.15, g 1.0025-1.0085", v_first),
        ("spend 0.4 (bank 10%), kappa 1.10", v_mid),
    ];
    p(&format!("| variant | crew | row | {} |", TIER_NAMES.join(" | ")));
    p(&format!("|---|---|---|{}", "---|".repeat(6)));
    for (nm, cf) in &variants {
        for crew in [Crew::Ref, Crew::Strong] {
            let runs: Vec<Vec<Row>> = (0..6).map(|t| run(cf, t, crew, 2, 1.0)).collect();
            let c = crew.name();
            let row = |f: &dyn Fn(&Vec<Row>) -> String| runs.iter().map(f).collect::<Vec<_>>().join(" | ");
            p(&format!("| {nm} | {c} | standard n 45 | {} |", row(&|r| f2(r[44].pi))));
            p(&format!("| {nm} | {c} | peak n 41-60 | {} |", row(&|r| f2(max_peak(&r[40..60])))));
            p(&format!("| {nm} | {c} | first standard >= 2.0 | {} |", row(&|r| or80(first_cross(&pis(r), LOSE_LINE, 5)))));
            p(&format!("| {nm} | {c} | first peak >= 2.0 | {} |", row(&|r| or80(first_cross(&peaks(r), LOSE_LINE, 5)))));
        }
    }
    p("");
    p("## Generated: crew power (CAL, Dusk)\n");
    p(&(crew_power_table(&cal) + "\n"));
    p("## Generated: sensitivity (crew income x0.8 and x1.25, E_ref and e_N kept from the x1.0 fit)\n");
    p("Shows what happens when real crews grow slower or faster than the model before E_ref is refit.\n");
    p("| growth | crew | Dusk n 30 | Dusk n 60 | Last Light n 30 | Last Light n 60 | LL crosses 2.0 |");
    p("|---|---|---|---|---|---|---|");
    for gr in [0.8, 1.0, 1.25] {
        for crew in [Crew::Ref, Crew::Strong] {
            let c0 = pis(&run(&cal, 0, crew, 2, gr));
            let c5 = pis(&run(&cal, 5, crew, 2, gr));
            let x = first_cross(&c5, LOSE_LINE, 5).map(|v| v.to_string()).unwrap_or_else(|| ">80".into());
            p(&format!(
                "| x{} | {} | {:.2} | {:.2} | {:.2} | {:.2} | {x} |",
                py_float(gr),
                crew.name(),
                c0[29],
                c0[59],
                c5[29],
                c5[59]
            ));
        }
    }
    p("");
    o
}

/// DIFFICULTY.md §3.6: the worked checkpoint table (reference crew, N=2, CAL), in the doc's
/// own row format.
pub fn checkpoint_table(cfg: &SimCfg) -> String {
    let ref_runs: Vec<Vec<Row>> = (0..6).map(|t| run(cfg, t, Crew::Ref, 2, 1.0)).collect();
    let strong_runs: Vec<Vec<Row>> = (0..6).map(|t| run(cfg, t, Crew::Strong, 2, 1.0)).collect();
    let mut lines = vec![format!("| Run night n | {} |", TIER_NAMES.join(" | ")), format!("|---|{}", "---|".repeat(6))];
    for n in [10usize, 20, 30, 45, 60] {
        let cells: Vec<String> = ref_runs.iter().map(|r| f2(r[n - 1].pi)).collect();
        lines.push(format!("| {n} | {} |", cells.join(" | ")));
    }
    let cells: Vec<String> = ref_runs.iter().map(|r| f2(max_peak(&r[40..60]))).collect();
    lines.push(format!("| worst fought night, n 41-60 | {} |", cells.join(" | ")));
    let cells: Vec<String> = ref_runs.iter().map(|r| or80(first_cross(&pis(r), LOSE_LINE, 5))).collect();
    lines.push(format!("| first standard night at 2.0 | {} |", cells.join(" | ")));
    let cells: Vec<String> = ref_runs
        .iter()
        .zip(&strong_runs)
        .map(|(r, s)| format!("{} / {}", or80(first_cross(&peaks(r), LOSE_LINE, 5)), or80(first_cross(&peaks(s), LOSE_LINE, 5))))
        .collect();
    lines.push(format!("| **first fought night at 2.0** (ref / strong) | {} |", cells.join(" | ")));
    lines.join("\n")
}

/// The sim's CAL config on its own fitted E_ref table.
pub fn cal_default() -> SimCfg {
    SimCfg::cal(fit_e_ref(1.0))
}
