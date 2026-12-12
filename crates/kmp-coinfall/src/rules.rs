//! Draft numbers: tier odds, sequences, pity, the difficulty steps' draft rules and the
//! Tithe pip maths (AUGMENTS §2.3-2.7, DIFFICULTY §3.3-3.4 and §6). All starting shapes
//! for tuning, kept in one place.

use crate::card::SetKind;

/// The difficulty ladder (DIFFICULTY §6 calls these tiers; config `[director] tier`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Dusk = 0,
    Nightfall = 1,
    Gloam = 2,
    Blackwater = 3,
    HollowMoon = 4,
    LastLight = 5,
}

impl Step {
    pub const ALL: [Step; 6] = [Step::Dusk, Step::Nightfall, Step::Gloam, Step::Blackwater, Step::HollowMoon, Step::LastLight];

    pub fn from_index(i: u8) -> Option<Step> {
        Step::ALL.get(i as usize).copied()
    }
    pub fn name(self) -> &'static str {
        ["Dusk", "Nightfall", "Gloam", "Blackwater", "Hollow Moon", "Last Light"][self as usize]
    }
    /// `k_up[step]` in hundredths (DIFFICULTY §6).
    pub fn k_up_pct(self) -> u32 {
        [50, 50, 60, 65, 70, 75][self as usize]
    }
    /// Blackwater's economy squeeze reaches the draft: rerolls +1 coin, skip pays 1,
    /// Greedmarks on 35% of screens.
    pub fn economy_squeeze(self) -> bool {
        self >= Step::Blackwater
    }
    /// Last Light: no Gem pity.
    pub fn pity(self) -> bool {
        self != Step::LastLight
    }
    pub fn skip_coins(self) -> u32 {
        match self {
            Step::LastLight => 0,
            s if s.economy_squeeze() => 1,
            _ => 3,
        }
    }
    pub fn reroll_surcharge(self) -> u32 {
        u32::from(self.economy_squeeze())
    }
    pub fn greedmark_chance(self) -> f64 {
        if self.economy_squeeze() {
            0.35
        } else {
            0.20
        }
    }
}

/// One entry of an island's tier sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seq {
    /// A forced Copper screen.
    C,
    /// A forced Gem screen.
    G,
    /// Rolled from the odds table plus pity.
    R,
}

/// Island 1 sequences: the opening pick is always Copper, and a Gem comes within 3 drafts.
pub const SEQ_ISLAND_1: &[&[Seq]] = &[
    &[Seq::C, Seq::G, Seq::R, Seq::R],
    &[Seq::C, Seq::R, Seq::G, Seq::R],
    &[Seq::C, Seq::C, Seq::G, Seq::R],
];
/// Island 2+ sequences: the opening pick is rolled with the opening odds, a Gem within 3.
/// None forces the opening, so island openings keep the table's opening odds.
pub const SEQ_LATER: &[&[Seq]] = &[
    &[Seq::R, Seq::G, Seq::R, Seq::R],
    &[Seq::R, Seq::R, Seq::G, Seq::R],
    &[Seq::R, Seq::G, Seq::R, Seq::C],
];

pub fn sequences(island: u32) -> &'static [&'static [Seq]] {
    if island <= 1 {
        SEQ_ISLAND_1
    } else {
        SEQ_LATER
    }
}

/// Base Gem chance before pity (AUGMENTS §2.3 table). Island counts from 1.
pub fn gem_chance(island: u32, opening: bool) -> f64 {
    match (island.max(1), opening) {
        (1, true) => 0.0,
        (1, false) => 0.30,
        (2, true) => 0.30,
        (2, false) => 0.45,
        (_, true) => 0.50,
        (_, false) => 0.60,
    }
}

/// Crown screen chance, when at least one Crown writ is eligible for that screen.
pub fn crown_chance(island: u32) -> f64 {
    match island.max(1) {
        1 => 0.10,
        2 => 0.15,
        _ => 0.20,
    }
}

/// Knobs not tied to a difficulty step.
#[derive(Clone, Debug)]
pub struct Rules {
    pub screen_size: usize,
    pub free_rerolls: u32,
    /// Paid reroll prices in order; past the end each further reroll costs 2 more.
    pub reroll_prices: Vec<u32>,
    pub pity_per_copper: f64,
    pub raised: u32,
    pub full: u32,
    pub loud_cap: usize,
    /// Weight of a pulled candidate whose Banner the owner already holds (others weigh 1).
    pub pulled_weight: u32,
    pub banner_raised_weight: u32,
    pub banner_full_weight: u32,
    /// Personal weight is clipped at this times the crew's mean (the carry guard).
    pub carry_guard: f64,
    pub gamble_gems: u32,
    pub banish_gems: u32,
    /// Might per Banner rank (AUGMENTS §2.5 "Spill and Might"), in power points.
    pub rank_might: f64,
    /// Only writs of this set are drafted; None = every writ in the pack.
    pub set: Option<SetKind>,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            screen_size: 3,
            free_rerolls: 1,
            reroll_prices: vec![2, 3, 5],
            pity_per_copper: 0.10,
            raised: 3,
            full: 5,
            loud_cap: 3,
            pulled_weight: 2,
            banner_raised_weight: 4,
            banner_full_weight: 8,
            carry_guard: 1.5,
            gamble_gems: 1,
            banish_gems: 1,
            rank_might: 6.0,
            set: None,
        }
    }
}

impl Rules {
    /// Coins for the `paid`-th paid reroll of a draft (0-based), before the step surcharge.
    pub fn reroll_price(&self, paid: u32) -> u32 {
        let p = paid as usize;
        match self.reroll_prices.get(p) {
            Some(v) => *v,
            None => {
                let last = self.reroll_prices.last().copied().unwrap_or(2);
                last + 2 * (p + 1 - self.reroll_prices.len()) as u32
            }
        }
    }
}

/// Which branch of the director's follow curve the crew sat on at the last dawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Branch {
    /// Below expectation: `k_dn`.
    Below,
    /// In the band: `k_up[step]`.
    Band,
    /// Past the knee: `k_tail`.
    Tail,
    /// Pinned at `floor` or `ceil_hard`: nothing passes through.
    Pinned,
}

pub const K_DN_PCT: u32 = 25;
pub const K_TAIL_PCT: u32 = 25;

pub fn k_now_pct(step: Step, branch: Branch) -> u32 {
    match branch {
        Branch::Below => K_DN_PCT,
        Branch::Band => step.k_up_pct(),
        Branch::Tail => K_TAIL_PCT,
        Branch::Pinned => 0,
    }
}

/// Tithe pips = round_half_up(k_now × power_weight / 1.5), in integers:
/// k/100 · w · 2/3 rounded half up = floor((4·k·w + 300) / 600).
pub fn tithe_pips(weight: u32, step: Step, branch: Branch) -> u32 {
    let k = k_now_pct(step, branch) as u64;
    ((4 * k * weight as u64 + 300) / 600) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pip_vectors_from_the_docs() {
        let d = |w| tithe_pips(w, Step::Dusk, Branch::Band);
        assert_eq!((d(3), d(6), d(10), d(15)), (1, 2, 3, 5));
        let l = |w| tithe_pips(w, Step::LastLight, Branch::Band);
        assert_eq!((l(3), l(6), l(10)), (2, 3, 5));
        assert_eq!(tithe_pips(6, Step::Dusk, Branch::Tail), 1);
        assert_eq!(tithe_pips(10, Step::Gloam, Branch::Pinned), 0);
        assert_eq!(tithe_pips(0, Step::LastLight, Branch::Band), 0);
    }

    #[test]
    fn step_draft_rules() {
        assert_eq!(Step::ALL.map(|s| s.skip_coins()), [3, 3, 3, 1, 1, 0]);
        assert_eq!(Step::ALL.map(|s| s.reroll_surcharge()), [0, 0, 0, 1, 1, 1]);
        assert_eq!(Step::ALL.map(|s| s.pity()), [true, true, true, true, true, false]);
        assert_eq!(Step::Gloam.greedmark_chance(), 0.20);
        assert_eq!(Step::Blackwater.greedmark_chance(), 0.35);
        assert_eq!(Step::from_index(5), Some(Step::LastLight));
        assert_eq!(Step::from_index(6), None);
    }

    #[test]
    fn reroll_prices() {
        let r = Rules::default();
        assert_eq!((0..6).map(|i| r.reroll_price(i)).collect::<Vec<_>>(), vec![2, 3, 5, 7, 9, 11]);
    }

    #[test]
    fn every_sequence_has_a_gem_within_three() {
        for island in [1, 2, 3] {
            for s in sequences(island) {
                assert!(s[..3].contains(&Seq::G), "{s:?}");
            }
        }
        for s in SEQ_ISLAND_1 {
            assert_eq!(s[0], Seq::C, "island 1 opens on Copper");
        }
        for s in SEQ_LATER {
            assert_eq!(s[0], Seq::R, "later openings roll the opening odds");
        }
    }

    #[test]
    fn odds_table() {
        assert_eq!(gem_chance(1, true), 0.0);
        assert_eq!(gem_chance(2, false), 0.45);
        assert_eq!(gem_chance(9, false), 0.60);
        assert_eq!(gem_chance(9, true), 0.50);
        assert_eq!((crown_chance(1), crown_chance(2), crown_chance(5)), (0.10, 0.15, 0.20));
    }
}
