//! Standing power P (DIFFICULTY.md §3.3, §3.4): `P = P_card + P_army + P_def + P_steed`,
//! measured on the host at dawn, and its EMA `P_lag`.

/// Writ scope (§3.4): AUGMENTS' P and A scopes are personal, K and All are kingdom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Personal,
    Kingdom,
}

/// Writ rarity (AUGMENTS calls it the writ's tier), for the default `power_weight`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rarity {
    Copper,
    Gem,
    Crown,
}

/// Default `power_weight` by rarity: 3 / 6 / 10 (§3.4). Writs printed "Tithe +5" add 5;
/// Greedmarks weigh 0.
pub fn default_weight(r: Rarity, tithe_plus5: bool) -> f64 {
    let w = match r {
        Rarity::Copper => 3.0,
        Rarity::Gem => 6.0,
        Rarity::Crown => 10.0,
    };
    if tithe_plus5 {
        w + 5.0
    } else {
        w
    }
}

/// Banner threshold points (§3.4): Raised (3 writs) +4; Full (5) +8, which replaces Raised.
pub fn banner_points(count: u32) -> f64 {
    if count >= 5 {
        8.0
    } else if count >= 3 {
        4.0
    } else {
        0.0
    }
}

/// The carry guard (§3.3): each player's personal weight (writs plus personal Banner points,
/// e.g. Saddle) is clipped at `1.5 x` the crew's mean personal weight.
pub fn carry_guarded(personal: &[f64]) -> Vec<f64> {
    if personal.is_empty() {
        return Vec::new();
    }
    let mean = personal.iter().sum::<f64>() / personal.len() as f64;
    let cap = 1.5 * mean;
    personal.iter().map(|w| w.min(cap)).collect()
}

/// `P_card`: kingdom writ weights + kingdom Banner points + carry-guarded personal weights.
/// Retired writs must already be left out.
pub fn p_card(kingdom_writs: &[f64], kingdom_banner_counts: &[u32], personal: &[f64]) -> f64 {
    let k: f64 = kingdom_writs.iter().sum();
    let b: f64 = kingdom_banner_counts.iter().map(|c| banner_points(*c)).sum();
    let p: f64 = carry_guarded(personal).iter().sum();
    k + b + p
}

/// Unit counts on the host's `Kingdom` sets.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Army {
    pub archers: u32,
    pub pikemen: u32,
    /// Knights and squires (a squire counts as a knight).
    pub knights: u32,
    pub berserkers: u32,
    pub ninjas: u32,
    pub javelins: u32,
    pub builders: u32,
    pub farmers: u32,
}

/// `P_army` (§3.3): archer 1, pikeman 1.5, knight 4, berserker 2, ninja 2, javelin 1.5,
/// builder 0.3, farmer 0.2.
pub fn p_army(a: &Army) -> f64 {
    a.archers as f64 * 1.0
        + a.pikemen as f64 * 1.5
        + a.knights as f64 * 4.0
        + a.berserkers as f64 * 2.0
        + a.ninjas as f64 * 2.0
        + a.javelins as f64 * 1.5
        + a.builders as f64 * 0.3
        + a.farmers as f64 * 0.2
}

/// Defences (§3.3).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Defence {
    /// `Wall.level` per segment (0 = none).
    pub wall_levels: Vec<u8>,
    pub ballistas: u32,
    pub catapults: u32,
    /// `Tower.level` per tower.
    pub tower_levels: Vec<u8>,
}

/// Wall level -> points: 1 / 2 / 4 / 7 / 10 for levels 1-5 (higher levels count as 5).
pub fn wall_points(level: u8) -> f64 {
    match level {
        0 => 0.0,
        1 => 1.0,
        2 => 2.0,
        3 => 4.0,
        4 => 7.0,
        _ => 10.0,
    }
}

/// `P_def`: walls, ballista 4, catapult 5, tower 2 per level.
pub fn p_def(d: &Defence) -> f64 {
    d.wall_levels.iter().map(|l| wall_points(*l)).sum::<f64>()
        + d.ballistas as f64 * 4.0
        + d.catapults as f64 * 5.0
        + d.tower_levels.iter().map(|l| 2.0 * *l as f64).sum::<f64>()
}

/// The P breakdown, also used for counter-weighting axis shares.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Power {
    pub card: f64,
    pub army: f64,
    pub def: f64,
    /// Modded steeds' pack `power_weight` (vanilla steeds count 0).
    pub steed: f64,
}

impl Power {
    pub fn total(&self) -> f64 {
        self.card + self.army + self.def + self.steed
    }
}

/// `P_lag = EMA(P, alpha)`, updated only at dawn. The first dawn of a run takes P as is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ema {
    pub value: Option<f64>,
}

impl Ema {
    pub fn update(&mut self, alpha: f64, p: f64) -> f64 {
        let v = match self.value {
            None => p,
            Some(prev) => alpha * p + (1.0 - alpha) * prev,
        };
        self.value = Some(v);
        v
    }
}
