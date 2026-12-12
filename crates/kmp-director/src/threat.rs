//! Target threat T, the follow curve (rubber band), the director's spend D and the vanilla
//! count product (DIFFICULTY.md §3.2, §3.3, §7).
//!
//! Floating-point operation order mirrors tools/sim/director_sim.py, so the director-sim port
//! reproduces the Python numbers.

use crate::config::{e_ref_lookup, DirectorConfig, Tier};

/// Which branch of the follow curve the crew sits on (§3.3). Drives `k_now` for Tithe pips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Branch {
    /// r < 1, on the `k_dn` slope.
    Down,
    /// r < 1, held at `floor`.
    Floor,
    /// 1 <= r <= r_knee, on the `k_up` slope.
    Up,
    /// r > r_knee, on the `k_tail` slope.
    Tail,
    /// Held at `ceil_hard` (or at the knee when `k_tail` is 0).
    Pinned,
}

impl Branch {
    /// The sim's state names.
    pub fn as_str(self) -> &'static str {
        match self {
            Branch::Down => "dn",
            Branch::Floor => "floor",
            Branch::Up => "up",
            Branch::Tail => "tail",
            Branch::Pinned => "pinned",
        }
    }

    /// `k_now` (§3.4): the slope of this branch; 0 at `floor` or `ceil_hard`.
    pub fn slope(self, cfg: &DirectorConfig, t: &Tier) -> f64 {
        match self {
            Branch::Down => cfg.k_dn,
            Branch::Up => t.k_up,
            Branch::Tail => cfg.k_tail,
            Branch::Floor | Branch::Pinned => 0.0,
        }
    }
}

/// `r_knee = 1 + (ceil - 1) / k_up`.
pub fn r_knee(t: &Tier) -> f64 {
    1.0 + (t.ceil - 1.0) / t.k_up
}

/// The follow term (§3.3).
pub fn follow(cfg: &DirectorConfig, t: &Tier, r: f64) -> (f64, Branch) {
    if r >= 1.0 {
        let f = 1.0 + t.k_up * (r - 1.0);
        if f <= t.ceil {
            return (f, Branch::Up);
        }
        if cfg.k_tail <= 0.0 {
            return (t.ceil, Branch::Pinned);
        }
        let f = t.ceil + cfg.k_tail * (r - r_knee(t));
        if f >= cfg.ceil_hard {
            return (cfg.ceil_hard, Branch::Pinned);
        }
        return (f, Branch::Tail);
    }
    let f = 1.0 + cfg.k_dn * (r - 1.0);
    if f < t.floor {
        (t.floor, Branch::Floor)
    } else {
        (f, Branch::Down)
    }
}

/// `S_tier(n) = kappa * E_ref(n) * g^(min(n, n_cap) - 1)`. Only the pressure slope stops at
/// `n_cap`: expected power keeps growing in a long reign (Coinfall keeps every writ), and the
/// spine follows it.
pub fn s_tier(cfg: &DirectorConfig, t: &Tier, e_ref: &[f64], n: u32) -> f64 {
    let nc = n.min(cfg.n_cap);
    cfg.kappa * e_ref_lookup(e_ref, n) * t.g.powf(nc as f64 - 1.0)
}

/// `Rd = max(rampup, rd_floor)`; `rampup` is vanilla's `GetWaveRampupMultiplier(multiplierDay)`.
pub fn rd(cfg: &DirectorConfig, rampup: f64) -> f64 {
    rampup.max(cfg.rd_floor)
}

/// Expected power `E = E_ref(n) * e_N` (§3.3). `n` is not capped: past the table's end E_ref
/// keeps growing at the slope of its last island.
pub fn expected_power(e_ref: &[f64], n: u32, e_n: f64) -> f64 {
    e_ref_lookup(e_ref, n) * e_n
}

/// Inputs for one night's target.
#[derive(Clone, Copy, Debug)]
pub struct TargetIn {
    /// Run nights survived (the run clock, §3.2).
    pub n: u32,
    pub e_n: f64,
    /// `Rd(d)`, already floored (see [`rd`]).
    pub rd: f64,
    pub p_lag: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub e: f64,
    pub r: f64,
    pub follow: f64,
    pub branch: Branch,
    pub s_tier: f64,
    /// T before the night type (`m_night` = 1). Bank cap and Surge spend are relative to this.
    pub t0: f64,
}

/// T0 = e_N * Rd * S_tier * follow (§3.2, without `m_night`).
pub fn target(cfg: &DirectorConfig, t: &Tier, e_ref: &[f64], x: TargetIn) -> Target {
    let e = expected_power(e_ref, x.n, x.e_n);
    let r = x.p_lag / e;
    let (f, branch) = follow(cfg, t, r);
    let s = s_tier(cfg, t, e_ref, x.n);
    let t0 = x.e_n * x.rd * s * f;
    Target { e, r, follow: f, branch, s_tier: s, t0 }
}

/// `D = clamp(T - W_v, q_floor * T, D_max)` with `D_max = d_max_mult * T` (§3.2).
pub fn director_spend(cfg: &DirectorConfig, t: f64, w_v: f64) -> f64 {
    (t - w_v).max(cfg.q_floor * t).min(cfg.d_max_mult * t)
}

/// Vanilla wave categories as `rules.rs` sees them (§7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Regular,
    Boss,
    Stealer,
}

/// Per-category headcount rates (RULES §4; DECISIONS 12 puts Greed Knight/Archer on the boss
/// rate, see [`crate::purchase::Kind::category`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadcountRules {
    pub enabled: bool,
    pub baseline: u32,
    pub regular: f64,
    pub boss: f64,
    pub stealer: f64,
    pub max_multiplier: f64,
}

impl Default for HeadcountRules {
    fn default() -> Self {
        HeadcountRules { enabled: true, baseline: 2, regular: 0.25, boss: 0.15, stealer: 0.0, max_multiplier: 2.0 }
    }
}

impl HeadcountRules {
    pub fn rate(&self, c: Category) -> f64 {
        match c {
            Category::Regular => self.regular,
            Category::Boss => self.boss,
            Category::Stealer => self.stealer,
        }
    }

    /// `Nf_c(N) = min(1 + rate_c (N - baseline), max_multiplier)`, exactly 1.0 at or below the
    /// baseline (and solo) or with `[difficulty]` off.
    pub fn nf(&self, c: Category, players: u32) -> f64 {
        let extra = players.saturating_sub(self.baseline);
        if !self.enabled || extra == 0 {
            1.0
        } else {
            (1.0 + self.rate(c) * extra as f64).min(self.max_multiplier)
        }
    }
}

/// VeryHard `DifficultyData` dials per category (§7). Stealers are held at 1.0 inside the
/// director's product (DECISIONS 16).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dials {
    pub regular: f64,
    pub boss: f64,
    pub stealer: f64,
}

impl Default for Dials {
    fn default() -> Self {
        Dials { regular: 2.0, boss: 1.1, stealer: 1.0 }
    }
}

impl Dials {
    pub fn get(&self, c: Category) -> f64 {
        match c {
            Category::Regular => self.regular,
            Category::Boss => self.boss,
            Category::Stealer => self.stealer,
        }
    }
}

/// The vanilla count multiplier the director's `AddEnemies` prefix applies, per category (§7):
/// `rampup * min(dial * Nf_c * tier_volume, cap_total)`.
pub fn count_mult(rampup: f64, dial: f64, nf: f64, tier_volume: f64, cap_total: f64) -> f64 {
    rampup * (dial * nf * tier_volume).min(cap_total)
}

/// The credit-weighted headcount growth of the vanilla wave (§7 bullet 1):
/// `W_v(N) / W_v(baseline) = sum_c cr_c n_c Nf_c(N) / sum_c cr_c n_c`. `credits[c]` is the
/// credit value of category c in the wave at the baseline.
pub fn nf_blend(rules: &HeadcountRules, players: u32, credits: &[(Category, f64)]) -> f64 {
    let total: f64 = credits.iter().map(|(_, c)| *c).sum();
    if total <= 0.0 {
        return 1.0;
    }
    credits.iter().map(|(cat, c)| c * rules.nf(*cat, players)).sum::<f64>() / total
}
