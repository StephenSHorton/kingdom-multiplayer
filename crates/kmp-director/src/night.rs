//! Night types, the Surge rhythm, the bank and stress relief (DIFFICULTY.md §4.1-§4.3, §4.5).
//!
//! [`Rhythm`] holds the state that carries from night to night. Its order of decisions is the
//! sim's (tools/sim/director_sim.py), which §3.6 was generated from:
//! blood moon, then Surge (forced, scheduled or bank-triggered), then Quiet, else Standard.

use crate::config::{DirectorConfig, Tier};
use crate::rng::{Rng, Stream};
use crate::threat::director_spend;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NightType {
    Quiet,
    Standard,
    /// A Surge; `forced` = a Greedmark's price (it does not move the Surge timer).
    Surge { forced: bool },
    /// The vanilla blood moon. If a forced Surge falls on it, the blood moon also spends the
    /// bank like a Surge (`NightPlan::spends_bank`).
    Blood,
}

impl NightType {
    /// The sim's names.
    pub fn as_str(self) -> &'static str {
        match self {
            NightType::Quiet => "quiet",
            NightType::Standard => "std",
            NightType::Surge { .. } => "surge",
            NightType::Blood => "blood",
        }
    }
}

/// The side or sides Greed comes from, seeded, never chosen by where players stand (§8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Both,
}

/// What the stress score is built from (§4.3).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NightOutcome {
    pub wall_segments_lost: u32,
    pub units_lost: u32,
    pub coins_stolen: u32,
    pub crowns_dropped: u32,
    pub buildings_lost: u32,
}

impl NightOutcome {
    /// `3 walls + units + 0.2 coins + 8 crowns + 4 buildings`.
    pub fn stress(&self) -> f64 {
        3.0 * self.wall_segments_lost as f64
            + self.units_lost as f64
            + 0.2 * self.coins_stolen as f64
            + 8.0 * self.crowns_dropped as f64
            + 4.0 * self.buildings_lost as f64
    }

    /// High stress = above `stress_hi` scaled by `e_N`.
    pub fn is_high(&self, cfg: &DirectorConfig, e_n: f64) -> bool {
        self.stress() > cfg.stress_hi * e_n
    }
}

/// One night's frozen plan of credits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NightPlan {
    pub n: u32,
    pub night: NightType,
    pub m_night: f64,
    /// T before the night type.
    pub t0: f64,
    /// T = T0 * m_night.
    pub t: f64,
    pub w_v: f64,
    /// Credits the director spends tonight (after banking or the Surge's bank spend).
    pub d: f64,
    /// Bank before and after tonight's banking (purchase leftovers are added later).
    pub bank_in: f64,
    pub bank_out: f64,
    pub spends_bank: bool,
    /// Credits a Surge takes from the bank tonight (0 on nights that bank).
    pub bank_spend: f64,
    pub side: Side,
}

impl NightPlan {
    /// Tonight's planned threat with the night type included (§4.1: a Surge is `1.0 + bank
    /// spend`, so its threat is `T + spend`). The forecast pips read this (§4.4).
    pub fn t_tonight(&self) -> f64 {
        self.t + self.bank_spend
    }
}

/// Night-to-night state (saved in the sidecar, §10).
#[derive(Clone, Debug, PartialEq)]
pub struct Rhythm {
    pub bank: f64,
    /// Nights since the last scheduled or bank-triggered Surge (blood moons count).
    pub surge_timer: u32,
    /// The current Surge interval (`surge_every`, jittered +-1, pushed back by stress).
    pub surge_interval: u32,
    pub quiet_next: bool,
    pub high_streak: u32,
    /// Run night of the last stress-relief Quiet night.
    pub last_relief: Option<u32>,
    /// Forced Surges owed, by run night.
    pub forced: Vec<u32>,
    /// The next scheduled Surge is skipped (a portal fell, §4.5).
    pub skip_scheduled: bool,
    /// Many-Crowned Toll active for the rest of this island.
    pub toll: bool,
}

impl Rhythm {
    pub fn new(cfg: &DirectorConfig, t: &Tier) -> Rhythm {
        let mut r = Rhythm {
            bank: 0.0,
            surge_timer: 0,
            surge_interval: t.surge_every,
            quiet_next: false,
            high_streak: 0,
            last_relief: None,
            forced: Vec::new(),
            skip_scheduled: false,
            toll: false,
        };
        r.new_interval(cfg, t, 0);
        r
    }

    fn new_interval(&mut self, cfg: &DirectorConfig, t: &Tier, n: u32) {
        self.surge_interval = t.surge_every;
        if cfg.surge_jitter {
            let mut rng = Rng::for_night(cfg.seed, n, Stream::Surge);
            let j = rng.below(3) as i64 - 1;
            self.surge_interval = (t.surge_every as i64 + j).max(1) as u32;
        }
    }

    /// A Greedmark's price: a forced Surge on run night `n` (§4.1).
    pub fn force_surge(&mut self, n: u32) {
        if !self.forced.contains(&n) {
            self.forced.push(n);
        }
    }

    /// Many-Crowned Toll: `m_night x toll_mult` for the rest of the island.
    pub fn start_toll(&mut self) {
        self.toll = true;
    }

    /// Landing on a new island: the Toll ends. The schedule (on run nights) does not reset.
    pub fn land(&mut self) {
        self.toll = false;
    }

    /// A portal fell (§4.5): the bank is cleared and the next scheduled Surge is skipped.
    /// Owed forced Surges stay.
    pub fn portal_destroyed(&mut self) {
        self.bank = 0.0;
        self.skip_scheduled = true;
    }

    /// Plan tonight (dawn). `t0` from [`crate::threat::target`]; `w_v_for` gives the vanilla
    /// wave's credit value for the night type chosen (the caller knows whether it is a blood
    /// moon, so it is usually a constant).
    pub fn plan(&mut self, cfg: &DirectorConfig, t: &Tier, n: u32, t0: f64, blood: bool, w_v: f64) -> NightPlan {
        self.surge_timer += 1;
        // the cap is relative to tonight's T: credits over it are lost (§4.2)
        if cfg.bank_cap_each_night {
            self.bank = self.bank.min(cfg.bank_cap_for(t) * t0);
        }
        let forced = if let Some(i) = self.forced.iter().position(|x| *x == n) {
            self.forced.remove(i);
            true
        } else {
            false
        };
        let bank_in = self.bank;
        let mut night = NightType::Standard;
        let mut m = 1.0;
        let mut spends_bank = false;
        let scheduled = self.surge_timer >= self.surge_interval || self.bank >= cfg.bank_surge_at * t0;
        if blood {
            night = NightType::Blood;
            m = cfg.blood_mult;
            spends_bank = forced;
        } else if forced {
            night = NightType::Surge { forced: true };
            m = cfg.surge_mult;
            spends_bank = true;
        } else if scheduled {
            self.surge_timer = 0;
            self.new_interval(cfg, t, n);
            if self.skip_scheduled {
                self.skip_scheduled = false;
                if self.quiet_next && self.relief_ok(t, n) {
                    night = NightType::Quiet;
                    m = cfg.quiet_mult;
                }
            } else {
                night = NightType::Surge { forced: false };
                m = cfg.surge_mult;
                spends_bank = true;
            }
        } else if self.quiet_next && self.relief_ok(t, n) {
            night = NightType::Quiet;
            m = cfg.quiet_mult;
        }
        if night == NightType::Quiet {
            self.last_relief = Some(n);
        }
        if self.toll {
            m *= cfg.toll_mult;
        }
        let tt = t0 * m;
        let mut d = director_spend(cfg, tt, w_v);
        let cap = cfg.bank_cap_for(t) * t0;
        let mut bank_spend = 0.0;
        if spends_bank {
            let spend = self.bank.min(cfg.surge_spend * t0);
            self.bank -= spend;
            d += spend;
            bank_spend = spend;
        } else {
            let ratio = if night == NightType::Quiet { cfg.spend_quiet } else { cfg.spend_std };
            self.bank = (self.bank + (1.0 - ratio) * d).min(cap);
            d *= ratio;
        }
        let side = self.side(cfg, t, n, night);
        NightPlan { n, night, m_night: m, t0, t: tt, w_v, d, bank_in, bank_out: self.bank, spends_bank, bank_spend, side }
    }

    fn relief_ok(&self, t: &Tier, n: u32) -> bool {
        match (t.relief_cooldown, self.last_relief) {
            (0, _) | (_, None) => true,
            (cd, Some(last)) => n >= last + cd,
        }
    }

    fn side(&self, cfg: &DirectorConfig, t: &Tier, n: u32, night: NightType) -> Side {
        let mut rng = Rng::for_night(cfg.seed, n, Stream::Surge);
        rng.next_u64(); // the jitter draw
        let left = rng.chance(0.5);
        if matches!(night, NightType::Surge { .. }) && t.both_sides_surge && rng.chance(0.5) {
            return Side::Both;
        }
        if left {
            Side::Left
        } else {
            Side::Right
        }
    }

    /// Unspent purchase credits go back to the bank (§3.5 step 6), under the cap.
    pub fn bank_leftover(&mut self, cfg: &DirectorConfig, t: &Tier, t0: f64, credits: f64) {
        self.bank = (self.bank + credits.max(0.0)).min(cfg.bank_cap_for(t) * t0);
    }

    /// Dawn after the night: feed the stress verdict. `surge_night` = tonight was a Surge: as in
    /// the sim, a high-stress Surge does not buy a Quiet night (the Surge was the warned night).
    pub fn dawn(&mut self, cfg: &DirectorConfig, high_stress: bool, surge_night: bool) {
        self.quiet_next = high_stress && !surge_night;
        if high_stress {
            self.high_streak += 1;
            if cfg.stress_delay && self.high_streak == 2 {
                self.surge_interval += 1;
            }
        } else {
            self.high_streak = 0;
        }
    }
}
