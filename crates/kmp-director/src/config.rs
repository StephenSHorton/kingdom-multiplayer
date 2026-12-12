//! Config defaults (DIFFICULTY.md §9.1), the tier ladder (§6) and the fitted tables
//! (`E_ref`, `e_N`; DIFFICULTY-SIM.md). Every number is a provisional default, to be refit
//! from telemetry (§9).

/// The six-step ladder (§6). Index = `[director] tier`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TierId {
    Dusk = 0,
    Nightfall = 1,
    Gloam = 2,
    Blackwater = 3,
    HollowMoon = 4,
    LastLight = 5,
}

impl TierId {
    pub const ALL: [TierId; 6] = [
        TierId::Dusk,
        TierId::Nightfall,
        TierId::Gloam,
        TierId::Blackwater,
        TierId::HollowMoon,
        TierId::LastLight,
    ];

    pub fn from_index(i: usize) -> Option<TierId> {
        Self::ALL.get(i).copied()
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        LADDER[self.index()].name
    }

    /// The step above, if any.
    pub fn next(self) -> Option<TierId> {
        Self::from_index(self.index() + 1)
    }
}

/// One ladder step (§6). Each step keeps every rule below it; the fields here are already
/// cumulative (a Last Light value includes everything from Dusk up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tier {
    pub id: TierId,
    pub name: &'static str,
    /// The one rule this step adds, in words.
    pub rule: &'static str,
    /// Pressure slope on top of `E_ref`: `S_tier(n) = kappa * E_ref(n) * g^(n-1)`.
    pub g: f64,
    pub k_up: f64,
    /// The knee of the follow curve (not a clamp; `k_tail` keeps paying above it).
    pub ceil: f64,
    pub floor: f64,
    /// Share of the wave that may become elites.
    pub elite_share: f64,
    /// Modifiers an elite may roll (3 = the Last Light champion).
    pub max_mods: u8,
    /// Share of TrollWeak/ToughTroll blueprints that may be converted to variants.
    pub convert_max: f64,
    pub surge_every: u32,
    /// First run night elites may appear.
    pub elites_from_n: u32,
    /// Bank cap, x T (1.5; 2.0 at Last Light, §4.2).
    pub bank_cap: f64,
    /// Farm and hunt payout multiplier (Blackwater+: 0.8, min 1 coin).
    pub farm_payout: f64,
    /// Merchant payout multiplier (Blackwater+: 0.75).
    pub merchant_payout: f64,
    /// Draft: extra reroll price (Blackwater+: +1).
    pub reroll_extra: u32,
    /// Draft: coins paid for a skip (3; Blackwater 1; Last Light 0).
    pub skip_pay: u32,
    /// Draft: share of screens that offer a Greedmark (0.20; Blackwater+ 0.35).
    pub greedmark_share: f64,
    /// Draft: Gem pity on (off at Last Light).
    pub gem_pity: bool,
    /// Surges may come from both sides (Hollow Moon+).
    pub both_sides_surge: bool,
    /// Behaviour kinds come this many nights earlier (Hollow Moon+: 6).
    pub behaviour_shift: u32,
    /// Vanilla bosses (never BossWithStealer) start this many levels up (Last Light: 1).
    pub boss_start_levels: u8,
    /// Day length multiplier on `secondsPerInGameHour` (Last Light: 0.85).
    pub day_length: f64,
    /// Minimum run nights between two stress-relief Quiet nights (0 = no limit; Last Light 12).
    pub relief_cooldown: u32,
    /// `tier_volume` in the vanilla count product (§7): 1.0 at every step.
    pub tier_volume: f64,
}

const fn base(id: TierId, name: &'static str, rule: &'static str) -> Tier {
    Tier {
        id,
        name,
        rule,
        g: 1.0015,
        k_up: 0.5,
        ceil: 1.35,
        floor: 0.85,
        elite_share: 0.10,
        max_mods: 1,
        convert_max: 0.35,
        surge_every: 6,
        elites_from_n: 6,
        bank_cap: 1.5,
        farm_payout: 1.0,
        merchant_payout: 1.0,
        reroll_extra: 0,
        skip_pay: 3,
        greedmark_share: 0.20,
        gem_pity: true,
        both_sides_surge: false,
        behaviour_shift: 0,
        boss_start_levels: 0,
        day_length: 1.0,
        relief_cooldown: 0,
        tier_volume: 1.0,
    }
}

/// The ladder, DIFFICULTY.md §6 (values from DIFFICULTY-SIM's CAL fit).
pub const LADDER: [Tier; 6] = {
    let dusk = base(TierId::Dusk, "Dusk", "Base: VeryHard dials; the director on; elites from n 6");
    let mut nightfall = dusk;
    nightfall.id = TierId::Nightfall;
    nightfall.name = "Nightfall";
    nightfall.rule = "Slope: the schedule grows faster";
    nightfall.g = 1.0030;
    let mut gloam = nightfall;
    gloam.id = TierId::Gloam;
    gloam.name = "Gloam";
    gloam.rule = "Quality: 2-modifier elites, elites from n 4; Flameproof, Mending, Dusk Runner";
    gloam.g = 1.0038;
    gloam.k_up = 0.6;
    gloam.ceil = 1.4;
    gloam.floor = 0.87;
    gloam.elite_share = 0.18;
    gloam.max_mods = 2;
    gloam.convert_max = 0.45;
    gloam.elites_from_n = 4;
    let mut blackwater = gloam;
    blackwater.id = TierId::Blackwater;
    blackwater.name = "Blackwater";
    blackwater.rule = "Economy squeeze: payouts x0.8, merchant x0.75; dearer draft";
    blackwater.g = 1.0045;
    blackwater.k_up = 0.65;
    blackwater.floor = 0.88;
    blackwater.surge_every = 5;
    blackwater.farm_payout = 0.8;
    blackwater.merchant_payout = 0.75;
    blackwater.reroll_extra = 1;
    blackwater.skip_pay = 1;
    blackwater.greedmark_share = 0.35;
    let mut hollow = blackwater;
    hollow.id = TierId::HollowMoon;
    hollow.name = "Hollow Moon";
    hollow.rule = "Behaviour: both-sides Surges; behaviour kinds 6 nights earlier; Bannerbearer";
    hollow.g = 1.0050;
    hollow.k_up = 0.7;
    hollow.ceil = 1.45;
    hollow.floor = 0.9;
    hollow.elite_share = 0.25;
    hollow.convert_max = 0.55;
    hollow.surge_every = 4;
    hollow.both_sides_surge = true;
    hollow.behaviour_shift = 6;
    let mut last = hollow;
    last.id = TierId::LastLight;
    last.name = "Last Light";
    last.rule = "Endgame: champions; bosses +1 level; day x0.85; bank cap 2.0; relief once per 12 nights";
    last.g = 1.0052;
    last.k_up = 0.75;
    last.ceil = 1.5;
    last.floor = 0.92;
    last.elite_share = 0.30;
    last.max_mods = 3;
    last.convert_max = 0.60;
    last.bank_cap = 2.0;
    last.gem_pity = false;
    last.skip_pay = 0;
    last.boss_start_levels = 1;
    last.day_length = 0.85;
    last.relief_cooldown = 12;
    [dusk, nightfall, gloam, blackwater, hollow, last]
};

pub fn tier(id: TierId) -> &'static Tier {
    &LADDER[id.index()]
}

/// Unlock rule (§6): clearing island `unlock_island` (default 3) on a step unlocks the next one.
/// `best_island_cleared[t]` is the highest island cleared on step t (0 = none). Dusk is always
/// unlocked.
pub fn is_unlocked(id: TierId, best_island_cleared: &[u32; 6], unlock_island: u32) -> bool {
    match id.index() {
        0 => true,
        i => best_island_cleared[i - 1] >= unlock_island,
    }
}

/// `E_ref(n)`: DIFFICULTY-SIM's fitted table (the tier-0 reference crew's smoothed P_lag at
/// N=2), index = run night, 1..=80; flat after 80. Bit-exact copy of the sim's fit
/// (crates/kmp-director/tests/fixtures/sim_eref.txt).
pub const E_REF_DEFAULT: [f64; 81] = [
    0.0, 5.0, 10.064888874500978, 13.8319742142955,
    17.17528018572873, 22.63962425799813, 28.263895841388653, 34.570817871881644,
    41.312245521996175, 48.3480790446874, 56.26490889736283, 64.6850979155734,
    74.10460446222064, 83.50368959330413, 92.32634741578067, 98.67459587593547,
    103.97185181621552, 108.71575976803108, 113.17199592815626, 116.81758101284635,
    120.06319734714351, 122.37532412560758, 124.64902496556344, 127.32527989881106,
    132.44551357617974, 138.4377517266743, 144.9501698127098, 151.72751189057533,
    159.36344833809744, 167.4470113439434, 176.5517569468585, 185.80419043026666,
    194.77399211384912, 200.22156771039715, 203.77626512291442, 206.37572856268807,
    208.57246429457913, 209.9254377268464, 210.91725570897754, 210.9648638630281,
    210.9648638630281, 211.3832292918074, 215.49497412898748, 221.60753086682118,
    228.79829236813288, 236.4837875436993, 244.87051350357135, 253.5817575564504,
    263.09283590560585, 272.6662124973487, 281.8552591256805, 286.233769573754,
    288.27816691309897, 289.1645009433245, 289.604924124643, 289.604924124643,
    289.604924124643, 289.604924124643, 289.604924124643, 289.604924124643,
    290.3317904911239, 296.8360150179556, 304.59516930509886, 312.8830130531434,
    321.8038788558115, 330.9680562874098, 340.9134431901411, 351.0891967533464,
    361.0191446633136, 364.8849296228329, 365.650586486547, 365.650586486547,
    365.650586486547, 365.650586486547, 365.650586486547, 365.650586486547,
    365.650586486547, 365.650586486547, 365.650586486547, 365.650586486547,
    365.650586486547,
];

/// Lookup with the sim's clamp: `n` is clamped to `1..=len-1` (flat after the last entry).
pub fn e_ref_lookup(table: &[f64], n: u32) -> f64 {
    let last = table.len().saturating_sub(1).max(1);
    let i = (n as usize).clamp(1, last);
    table[i]
}

/// The one headcount curve (§3.3): `1 + 0.23 (N-2)` for N >= 2, 0.72 solo. Uncapped.
pub fn e_n_default(players: u32) -> f64 {
    if players >= 2 {
        1.0 + 0.23 * (players as f64 - 2.0)
    } else {
        0.72
    }
}

/// `[director]` config (§9.1), host side.
#[derive(Clone, Debug, PartialEq)]
pub struct DirectorConfig {
    pub enabled: bool,
    pub tier: TierId,
    pub kappa: f64,
    pub par: f64,
    pub n_cap: u32,
    pub rd_floor: f64,
    pub q_floor: f64,
    pub k_dn: f64,
    pub k_tail: f64,
    pub ceil_hard: f64,
    pub ema_alpha: f64,
    pub cap_total: f64,
    pub entity_cap: u32,
    pub stress_hi: f64,
    /// Bank cap override (x T). `None` = the tier's own value (1.5, Last Light 2.0).
    pub bank_cap: Option<f64>,
    /// Re-apply the bank cap against each night's T before planning, so the bank never sits
    /// above `bank_cap x T` even when T falls (after a landing). The Python sim caps only when
    /// it adds to the bank; the sim parity config turns this off.
    pub bank_cap_each_night: bool,
    pub surge_mult: f64,
    pub surge_spend: f64,
    pub spend_std: f64,
    /// Share of D a Quiet night spends (§4.2: 0.6).
    pub spend_quiet: f64,
    pub quiet_mult: f64,
    /// `m_night` on a blood moon (§4.1: 1.25 on top of the vanilla boss wave).
    pub blood_mult: f64,
    /// A Surge also fires on the first night the bank reaches this x T (§4.1: 1.2).
    pub bank_surge_at: f64,
    /// `D_max` = this x T (§3.2: 3).
    pub d_max_mult: f64,
    /// Seeded +-1 night jitter on the Surge interval (§4.1). The sim parity config turns it off.
    pub surge_jitter: bool,
    /// Two high-stress nights in a row push the next Surge back one night (§4.3).
    pub stress_delay: bool,
    /// Many-Crowned Toll `m_night` multiplier (§4.1).
    pub toll_mult: f64,
    pub seed: u64,
    /// Island to clear on a step to unlock the next (§6: 3).
    pub unlock_island: u32,
}

impl Default for DirectorConfig {
    fn default() -> Self {
        DirectorConfig {
            enabled: true,
            tier: TierId::Dusk,
            kappa: 1.10,
            par: 0.8,
            n_cap: 150,
            rd_floor: 0.8,
            q_floor: 0.15,
            k_dn: 0.25,
            k_tail: 0.25,
            ceil_hard: 2.0,
            ema_alpha: 0.5,
            cap_total: 3.0,
            entity_cap: 160,
            stress_hi: 12.0,
            bank_cap: None,
            bank_cap_each_night: true,
            surge_mult: 1.0,
            surge_spend: 0.25,
            spend_std: 0.95,
            spend_quiet: 0.6,
            quiet_mult: 0.75,
            blood_mult: 1.25,
            bank_surge_at: 1.2,
            d_max_mult: 3.0,
            surge_jitter: true,
            stress_delay: true,
            toll_mult: 1.15,
            seed: 0,
            unlock_island: 3,
        }
    }
}

impl DirectorConfig {
    pub fn bank_cap_for(&self, t: &Tier) -> f64 {
        self.bank_cap.unwrap_or(t.bank_cap)
    }
}
