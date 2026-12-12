//! Printed threat (DIFFICULTY.md §3.4) and the dawn forecast pips (§4.4).

/// `round_half_up(x)` for x >= 0.
pub fn round_half_up(x: f64) -> u32 {
    (x + 0.5).floor().max(0.0) as u32
}

/// Tithe pips on a writ's face: `round_half_up(k_now * power_weight / pip_size)`, pip_size 1.5.
/// `k_now` = [`crate::threat::Branch::slope`] of the branch the crew sat on at the last dawn.
pub fn tithe_pips(k_now: f64, power_weight: f64, pip_size: f64) -> u32 {
    round_half_up(k_now * power_weight / pip_size)
}

pub const PIP_SIZE: f64 = 1.5;

/// Forecast index `pi_f = T_tonight / (P_dawn * par)`.
pub fn forecast_index(t_tonight: f64, p_dawn: f64, par: f64) -> f64 {
    t_tonight / (p_dawn * par)
}

/// 1 pip below 1.0, 2 below 1.3, 3 below 1.6, 4 below 2.0, 5 at 2.0 or more.
pub fn forecast_pips(pi_f: f64) -> u8 {
    if pi_f < 1.0 {
        1
    } else if pi_f < 1.3 {
        2
    } else if pi_f < 1.6 {
        3
    } else if pi_f < 2.0 {
        4
    } else {
        5
    }
}
