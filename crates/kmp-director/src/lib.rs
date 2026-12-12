//! kmp-director: the threat director's pure planning code (docs/design/DIFFICULTY.md, build
//! step D2). No game access and no dependencies: the game-side glue (D5) feeds it numbers read
//! from the world and applies the plan it returns.
//!
//! Dawn, in order:
//! 1. measure P ([`power`]) and update `P_lag` ([`power::Ema`]);
//! 2. [`threat::target`] gives E, r, follow and T0;
//! 3. [`night::Rhythm::plan`] picks the night type, applies the bank and returns D;
//! 4. [`purchase::plan_purchases`] spends D in §3.5 order; leftovers go back to the bank;
//! 5. [`pips`] gives the forecast.
//!
//! [`sim`] is the Rust port of tools/sim/director_sim.py (build step D3), run by the
//! `director-sim` binary on the same planning functions.

pub mod config;
pub mod night;
pub mod pips;
pub mod power;
pub mod purchase;
pub mod rng;
pub mod sim;
pub mod threat;

pub use config::{DirectorConfig, Tier, TierId, LADDER};

/// One dawn's plan of credits: the target and the night (before purchases).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DawnPlan {
    pub target: threat::Target,
    pub night: night::NightPlan,
    /// Forecast pips: tonight's threat (night type and a Surge's bank spend included) against P
    /// measured at dawn.
    pub pips: u8,
}

/// Inputs measured at dawn.
#[derive(Clone, Copy, Debug)]
pub struct DawnIn {
    pub n: u32,
    pub players: u32,
    /// Vanilla `GetWaveRampupMultiplier(multiplierDay)`.
    pub rampup: f64,
    pub p_dawn: f64,
    pub blood: bool,
    /// Credit value of the vanilla wave tonight (`W_v`).
    pub w_v: f64,
    /// Whether `P_card` is measured (Coinfall on and read). Picks the `E_ref` curve
    /// ([`config::ERefCurve::for_card`]): the long table only with measured card power.
    pub card_measured: bool,
}

/// Steps 1-3 and the forecast, with the default `e_N` curve and the `E_ref` curve for
/// `x.card_measured`.
pub fn plan_dawn(cfg: &DirectorConfig, rhythm: &mut night::Rhythm, ema: &mut power::Ema, x: DawnIn) -> DawnPlan {
    let t = config::tier(cfg.tier);
    let p_lag = ema.update(cfg.ema_alpha, x.p_dawn);
    let e_n = config::e_n_default(x.players);
    let target = threat::target(
        cfg,
        t,
        config::ERefCurve::for_card(x.card_measured).table(),
        threat::TargetIn { n: x.n, e_n, rd: threat::rd(cfg, x.rampup), p_lag },
    );
    let night = rhythm.plan(cfg, t, x.n, target.t0, x.blood, x.w_v);
    let pips = pips::forecast_pips(pips::forecast_index(night.t_tonight(), x.p_dawn, cfg.par));
    DawnPlan { target, night, pips }
}
