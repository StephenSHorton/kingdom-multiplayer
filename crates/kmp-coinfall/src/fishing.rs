//! Royal Angler #171 (docs/design/COINFALL-GOLD-CARDS.md §2), pure: what a pull is worth, how the
//! water fills, the dice, and one line's clockwork. No game access and no clock of its own.
//!
//! The rule everything here serves: the ordinary catch is one coin, always. Pulls in a row (the
//! row) only ever open rarer catches; they change no chance that is open and no value.

use crate::rng::Rng;

/// Fish the water holds for each angler, and how many come back a dawn: alone, or with two or
/// more monarchs in the game who hold the writ.
pub const SHOAL: u32 = 9;
pub const REGROW: [u32; 2] = [3, 2];

/// A crewmate this near opens rare catches one pull sooner.
pub const COMPANY: f32 = 4.0;

pub const CAST_MS: u64 = 1000;
pub const WAIT_MS: (u64, u64) = (5000, 9000);
pub const PULL_MS: u64 = 1000;
pub const PAUSE_MS: u64 = 1000;
/// A cast on flat water sits this long and comes in.
pub const QUIET_MS: u64 = 4000;
/// A row outlives its line by this long.
pub const ROW_MS: u64 = 5000;
/// The line goes out again by itself only while the purse holds fewer than this, or while the
/// stash or the Common Purse has this much room (a bag of 20 then always has somewhere to go).
pub const RECAST_PURSE: u32 = 30;
pub const RECAST_ROOM: u32 = 20;
/// Standing still: moved at most this far over the window.
pub const STILL: f32 = 0.5;
/// The host puts a line away when its monarch is this far from the cast (the owner's own word
/// comes first; relayed positions lag).
pub const DRIFT: f32 = 2.0;
/// The owner's own direction held this long puts the rod away, but not in the first moments after
/// the press: the signal's pad button is a click of the movement stick.
pub const MOVE_MS: u64 = 150;
pub const GRACE_MS: u64 = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Catch {
    /// One coin, with a minnow, a tangle of weed or an old glove for show.
    Coin,
    Boot,
    Pike,
    Purse,
}

impl Catch {
    pub fn coins(self) -> u32 {
        match self {
            Catch::Coin => 1,
            Catch::Boot => 3,
            Catch::Pike => 7,
            Catch::Purse => 20,
        }
    }
    /// What every screen draws: 1-3 the ordinary catch by pull number, 4-6 the rare ones.
    pub fn look(self, pull: u32) -> u32 {
        match self {
            Catch::Coin => 1 + pull % 3,
            Catch::Boot => 4,
            Catch::Pike => 5,
            Catch::Purse => 6,
        }
    }
}
/// The highest [`Catch::look`].
pub const LOOKS: u32 = 6;

/// The rare catches with their chance a pull, rarest first.
const RARE: [(Catch, f64); 3] = [(Catch::Purse, 0.05), (Catch::Pike, 0.04), (Catch::Boot, 0.08)];

/// Pulls in a row that must have landed before the boot, the pike and the purse may bite.
pub fn opens(seals: u32, company: bool) -> [u32; 3] {
    let sooner = if seals >= 2 { 2 } else { 0 } + company as u32;
    let at = |n: u32| n.saturating_sub(sooner);
    [at(2), at(3), at(4).max(1)]
}

/// The chances of a pull made with `row` pulls landed in a row. They add up to one.
pub fn table(row: u32, seals: u32, company: bool) -> [(Catch, f64); 4] {
    let o = opens(seals, company);
    let p = |c: Catch| {
        let need = match c {
            Catch::Boot => o[0],
            Catch::Pike => o[1],
            Catch::Purse => o[2],
            Catch::Coin => 0,
        };
        RARE.iter().find(|r| r.0 == c && row >= need).map_or(0.0, |r| r.1)
    };
    let (boot, pike, purse) = (p(Catch::Boot), p(Catch::Pike), p(Catch::Purse));
    [(Catch::Purse, purse), (Catch::Pike, pike), (Catch::Boot, boot), (Catch::Coin, 1.0 - boot - pike - purse)]
}

/// What the number `u` (0 to 1) brings up. Each rare catch owns a fixed stretch of the numbers,
/// whatever else is open, so a pull's luck means the same thing in every row.
pub fn roll(row: u32, seals: u32, company: bool, u: f64) -> Catch {
    let t = table(row, seals, company);
    let mut from = 0.0;
    for (c, p) in RARE {
        if u >= from && u < from + p {
            let open = t.iter().any(|x| x.0 == c && x.1 > 0.0);
            return if open { c } else { Catch::Coin };
        }
        from += p;
    }
    Catch::Coin
}

/// Which shadow circles the bobber: 0 none, 1 small (the boot is open), 2 long (the pike),
/// 3 long with a glint (the purse).
pub fn shadow(row: u32, seals: u32, company: bool) -> u32 {
    let o = opens(seals, company);
    if row >= o[2] {
        3
    } else if row >= o[1] {
        2
    } else if row >= o[0] {
        1
    } else {
        0
    }
}

/// Ripple rings for the fish left: 7-9 three, 4-6 two, 1-3 one, none flat water.
pub fn rings(missing: u32) -> u32 {
    SHOAL.saturating_sub(missing).div_ceil(3)
}

/// Fish missing after `days` dawns, with `anglers` present monarchs holding the writ.
pub fn regrow(missing: u32, days: u32, anglers: usize) -> u32 {
    missing.min(SHOAL).saturating_sub(days.saturating_mul(REGROW[(anglers >= 2) as usize]))
}

/// The number and the wait (ms) of a player's `n`th pull in a reign. The same after a reload, so
/// a bad sitting cannot be rolled again.
pub fn luck(key: &str, reign: i32, name: &str, n: u32) -> (f64, u64) {
    let mut r = Rng::new(pull_seed(key, reign, name, n));
    let u = r.f64();
    (u, WAIT_MS.0 + r.below((WAIT_MS.1 - WAIT_MS.0 + 1) as usize) as u64)
}

pub fn pull_seed(key: &str, reign: i32, name: &str, n: u32) -> u64 {
    // FNV-1a over the parts with a byte between them that no part holds.
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for p in ["angler", key, &reign.to_string(), name, &n.to_string()] {
        for b in p.bytes().chain([0xff]) {
            h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// Whether the line goes out again by itself after a catch. `room` = free coins in the stash, or
/// in the Common Purse where the crew has one.
pub fn recasts(purse: u32, room: u32, fish_left: u32) -> bool {
    fish_left > 0 && (purse < RECAST_PURSE || room >= RECAST_ROOM)
}

/// The row of one angler: pulls landed one after another. It ends [`ROW_MS`] after the line left
/// the water, unless a new cast came first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Row {
    n: u32,
    /// Since when no line of theirs is in the water (None: one is).
    dry: Option<u64>,
}

impl Row {
    pub fn at(&self, now: u64) -> u32 {
        match self.dry {
            Some(t) if now.saturating_sub(t) > ROW_MS => 0,
            _ => self.n,
        }
    }
    pub fn cast(&mut self, now: u64) {
        *self = Row { n: self.at(now), dry: None };
    }
    pub fn landed(&mut self, now: u64) {
        *self = Row { n: self.n + 1, dry: Some(now) };
    }
    /// The line left the water with nothing on it.
    pub fn away(&mut self, now: u64) {
        self.dry.get_or_insert(now);
    }
    /// Test command: as if `n` pulls had landed.
    pub fn force(&mut self, n: u32, now: u64) {
        self.n = n;
        self.dry = self.dry.map(|_| now);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The bobber sits (its cast and its wait).
    Out,
    /// Something pulls it under.
    Bite,
    /// It is out of the water; the next cast comes after the pause.
    Catch,
    /// A cast on flat water.
    Quiet,
}

/// What a line's clock asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    /// The catch is out of the water: roll, pay, then [`Line::caught`].
    Pull,
    /// The pause is over: cast again, or put the rod away.
    Again,
    /// Flat water: the line comes in by itself.
    ComesIn,
}

/// One line in the water. Times are the fishing clock's, which stands still while the game does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// Where its monarch stood at the cast.
    pub x: f32,
    pub phase: Phase,
    /// When this phase ends.
    pub until: u64,
    /// [`Catch::look`] of what hangs on it (0 before the catch).
    pub look: u32,
}

impl Line {
    /// A cast at `x`. `fish` 0 = flat water.
    pub fn cast(x: f32, now: u64, wait: u64, fish: u32) -> Line {
        let (phase, ms) = if fish == 0 { (Phase::Quiet, QUIET_MS) } else { (Phase::Out, CAST_MS + wait) };
        Line { x, phase, until: now + ms, look: 0 }
    }
    pub fn step(&mut self, now: u64) -> Step {
        if now < self.until {
            return Step::Nothing;
        }
        match self.phase {
            Phase::Out => {
                self.phase = Phase::Bite;
                self.until = now + PULL_MS;
                Step::Nothing
            }
            Phase::Bite => Step::Pull,
            Phase::Catch => Step::Again,
            Phase::Quiet => Step::ComesIn,
        }
    }
    pub fn caught(&mut self, look: u32, now: u64) {
        *self = Line { phase: Phase::Catch, until: now + PAUSE_MS, look, ..*self };
    }
}

/// The owner's stop rule: a direction held, or a gallop with a direction. Not just after the
/// press, and not while a draft has the keys.
pub fn rides_off(held_ms: u64, dir: i32, gallop: bool, since_press: u64, draft: bool) -> bool {
    !draft && since_press >= GRACE_MS && (held_ms >= MOVE_MS || (gallop && dir != 0))
}

/// Standing still, from where the monarch was over the window (oldest first).
pub fn standing(xs: impl Iterator<Item = f32>) -> bool {
    let (mut lo, mut hi, mut n) = (f32::INFINITY, f32::NEG_INFINITY, 0);
    for x in xs {
        lo = lo.min(x);
        hi = hi.max(x);
        n += 1;
    }
    n >= 2 && hi - lo <= STILL
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEATS: [(u32, bool); 4] = [(1, false), (2, false), (1, true), (2, true)];

    fn mean(row: u32, seals: u32, company: bool) -> f64 {
        table(row, seals, company).iter().map(|(c, p)| c.coins() as f64 * p).sum()
    }

    #[test]
    fn the_ordinary_catch_is_one_coin_at_every_row() {
        assert_eq!(Catch::Coin.coins(), 1);
        for (seals, company) in SEATS {
            for row in 0..200 {
                assert_eq!(roll(row, seals, company, 0.5).coins(), 1, "row {row}");
                assert!((1..=3).contains(&roll(row, seals, company, 0.5).look(row)));
            }
        }
        assert_eq!([0, 1, 2, 3].map(|n| Catch::Coin.look(n)), [1, 2, 3, 1]);
    }

    /// Stephen's rule: staying opens rarer things and does nothing else.
    #[test]
    fn a_row_opens_catches_and_never_changes_a_chance_or_a_value() {
        for (seals, company) in SEATS {
            for row in 0..20 {
                let (a, b) = (table(row, seals, company), table(row + 1, seals, company));
                for i in 0..3 {
                    assert!(a[i].1 == 0.0 || a[i] == b[i], "an open catch changed at row {row}: {a:?} {b:?}");
                }
            }
            assert_eq!(table(4, seals, company), table(400, seals, company), "past the last one nothing moves");
            // The same number never brings less for having stayed, and only ever a rare catch more.
            for k in 0..1000 {
                let u = k as f64 / 1000.0;
                let mut last = roll(0, seals, company, u);
                for row in 1..12 {
                    let c = roll(row, seals, company, u);
                    assert!(c == last || last == Catch::Coin, "u {u}: {last:?} became {c:?}");
                    last = c;
                }
            }
        }
        assert_eq!([0, 1, 2, 3, 4].map(|r| (mean(r, 1, false) * 100.0).round()), [100.0, 100.0, 116.0, 140.0, 235.0]);
        assert_eq!([0, 2, 3, 4, 9].map(|r| shadow(r, 1, false)), [0, 1, 2, 3, 3]);
    }

    #[test]
    fn every_table_sums_to_one() {
        for (seals, company) in SEATS {
            for row in 0..12 {
                let t = table(row, seals, company);
                assert!((t.iter().map(|x| x.1).sum::<f64>() - 1.0).abs() < 1e-12);
                // And the dice follow the table.
                let n = 100_000;
                for (c, p) in t {
                    let k = (0..n).filter(|i| roll(row, seals, company, (*i as f64 + 0.5) / n as f64) == c).count();
                    assert!((k as f64 / n as f64 - p).abs() < 2e-5, "row {row} {c:?}: {k} of {n}, not {p}");
                }
            }
        }
    }

    #[test]
    fn a_full_sitting_is_worth_what_the_doc_says() {
        let sum = |pulls: u32, seals, company| ((0..pulls).map(|r| mean(r, seals, company)).sum::<f64>() * 100.0).round() / 100.0;
        assert_eq!(sum(SHOAL, 1, false), 16.31);
        assert_eq!(sum(SHOAL, 2, false), 19.01);
        assert_eq!(sum(3, 1, false), 3.16);
        assert_eq!((sum(SHOAL, 1, true), sum(SHOAL, 2, true)), (17.66, 20.2));
    }

    #[test]
    fn company_opens_one_pull_sooner_and_the_purse_still_needs_one() {
        assert_eq!(opens(1, false), [2, 3, 4]);
        assert_eq!(opens(1, true), [1, 2, 3]);
        assert_eq!(opens(2, false), [0, 1, 2]);
        assert_eq!(opens(2, true), [0, 0, 1]);
    }

    #[test]
    fn the_water_rests_and_never_holds_more_than_nine() {
        assert_eq!([0, 2, 3, 5, 6, 8, 9].map(rings), [3, 3, 2, 2, 1, 1, 0]);
        assert_eq!(regrow(9, 1, 1), 6);
        assert_eq!(regrow(9, 2, 1), 3);
        assert_eq!(regrow(9, 1, 2), 7, "two anglers share the dawn's fish");
        assert_eq!(regrow(2, 1, 1), 0, "full is full");
        assert_eq!(regrow(9, u32::MAX, 5), 0);
        assert_eq!(regrow(700, 0, 1), SHOAL, "a bad sidecar is no debt");
        assert_eq!(regrow(4, 0, 1), 4);
    }

    #[test]
    fn the_same_pull_gives_the_same_luck_after_a_reload() {
        assert_eq!(luck("k", 1, "=ann", 7), luck("k", 1, "=ann", 7));
        let others = [("k2", 1, "=ann", 7), ("k", 2, "=ann", 7), ("k", 1, "=bo", 7), ("k", 1, "=ann", 8)];
        for (k, r, n, i) in others {
            assert_ne!(luck(k, r, n, i).0, luck("k", 1, "=ann", 7).0);
        }
        assert_ne!(pull_seed("k", 1, "=ann1", 1), pull_seed("k", 1, "=ann", 11), "the parts do not run together");
        // Spread evenly enough that the chances are the table's, and the wait keeps its bounds.
        let n = 20_000;
        let v: Vec<_> = (0..n).map(|i| luck("camp", 1, "=ann", i)).collect();
        let purses = v.iter().filter(|x| roll(9, 1, false, x.0) == Catch::Purse).count() as f64 / n as f64;
        assert!((purses - 0.05).abs() < 0.006, "{purses}");
        assert!(v.iter().all(|x| (WAIT_MS.0..=WAIT_MS.1).contains(&x.1)));
        let wait = v.iter().map(|x| x.1).sum::<u64>() / n as u64;
        assert!((6900..7100).contains(&wait), "{wait}");
    }

    #[test]
    fn a_row_lives_five_seconds_past_the_water() {
        let mut r = Row::default();
        r.cast(0);
        r.landed(10_000);
        assert_eq!(r.at(11_000), 1);
        r.cast(11_000);
        assert_eq!(r.at(900_000), 1, "a line in the water keeps it");
        r.landed(21_000);
        assert_eq!((r.at(26_000), r.at(26_001)), (2, 0));
        r.cast(26_000);
        r.away(30_000);
        r.away(34_000);
        assert_eq!((r.at(35_000), r.at(35_001)), (2, 0), "counted from the first moment without a line");
        r.cast(40_000);
        assert_eq!(r.at(40_000), 0);
    }

    #[test]
    fn a_cancelled_cast_costs_nothing() {
        // No pull was asked for before the fish is out of the water, so nothing is booked, and
        // the next cast meets the same luck.
        let (_, wait) = luck("k", 1, "0", 0);
        let mut l = Line::cast(5.0, 100, wait, 9);
        let out = 100 + CAST_MS + wait;
        assert_eq!(l.step(out - 1), Step::Nothing);
        assert_eq!((l.step(out), l.phase), (Step::Nothing, Phase::Bite));
        assert_eq!(l.step(out + PULL_MS - 1), Step::Nothing, "cancelled up to here: nothing caught");
        assert_eq!(l.step(out + PULL_MS), Step::Pull);
        l.caught(4, out + PULL_MS);
        assert_eq!((l.phase, l.look, l.step(out + PULL_MS + PAUSE_MS - 1)), (Phase::Catch, 4, Step::Nothing));
        assert_eq!(l.step(out + PULL_MS + PAUSE_MS), Step::Again);
        let mut r = Row::default();
        r.force(3, 0);
        r.cast(0);
        r.away(2000);
        assert_eq!(r.at(3000), 3, "and the row is neither longer nor shorter");
        let mut q = Line::cast(5.0, 0, wait, 0);
        assert_eq!((q.phase, q.step(QUIET_MS - 1), q.step(QUIET_MS)), (Phase::Quiet, Step::Nothing, Step::ComesIn));
    }

    #[test]
    fn the_line_goes_out_again_only_with_room_for_a_bag() {
        assert!(recasts(29, 0, 5));
        assert!(!recasts(30, 19, 5), "a full purse and no room: one press a pull");
        assert!(recasts(30, 20, 5), "20 free in the stash or the Common Purse");
        assert!(!recasts(0, 100, 0), "never with the fish gone");
    }

    #[test]
    fn standing_still_is_loose() {
        assert!(standing([1.0, 1.2, 1.45].into_iter()));
        assert!(!standing([1.0, 1.6].into_iter()));
        assert!(!standing([1.0].into_iter()), "just came: not known yet");
    }
}
