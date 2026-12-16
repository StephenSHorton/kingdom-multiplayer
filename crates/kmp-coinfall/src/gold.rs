//! Torn Map, Penny Sapling and Beaters (docs/design/COINFALL-GOLD-CARDS.md §3): their numbers and
//! the rules of the world marker (§4), pure. No game access, no clock of its own.
//!
//! - **The marker:** a thing of ours at a place. The host keeps the list; what one seat is told is
//!   [`sees`]'s word, for the host's own screen too.
//! - **Torn Map** #176: a flag past one wall, two marks by it; each must be stood on by a monarch
//!   who cannot see it, both at once.
//! - **Penny Sapling** #172: a dropped coin that roots and bears more each dawn. The numbers are
//!   what hangs on the tree, not what a dawn adds.
//! - **Beaters** #177: a deer between two monarchs drops a fixed purse, once.

use crate::rng::Rng;

/// What can stand in the world. The number is never sent or saved, the name is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Flag,
    /// One of a map's two marks; its stage (0 or 1) says which.
    Cross,
    /// An opened mark.
    Pit,
    /// A penny tree. Its stage is the dawns it has seen (0 to 4), [`RIPE_OUT`] or [`STUMP`].
    Tree,
    /// Over a deer with one side closed. Never saved.
    Deer,
}

impl Kind {
    pub const ALL: [(Kind, &'static str); 5] = [(Kind::Flag, "flag"), (Kind::Cross, "cross"), (Kind::Pit, "pit"), (Kind::Tree, "tree"), (Kind::Deer, "deer")];
    pub fn name(self) -> &'static str {
        Kind::ALL.iter().find(|k| k.0 == self).map_or("", |k| k.1)
    }
    pub fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.iter().find(|k| k.1 == s).map(|k| k.0)
    }
    /// A map's own: one day, then gone.
    pub fn of_a_map(self) -> bool {
        matches!(self, Kind::Flag | Kind::Cross | Kind::Pit)
    }
    pub fn top_stage(self) -> u32 {
        match self {
            Kind::Cross | Kind::Pit => 1,
            Kind::Flag | Kind::Deer => 0,
            Kind::Tree => STUMP,
        }
    }
}

/// The most marks there ever are, saved or sent.
pub const MAX_MARKS: usize = 16;

// ------------------------------------------------------------------ Beaters

/// Coins a deer drops on each side: a fixed number (Fat Game is about kills).
pub const DEER_EACH: u32 = 2;
/// A monarch this close closes a side (× the crew's reach).
pub const DEER_NEAR: f32 = 5.0;

/// Deer a day: two for each pair of monarchs, rounded up.
pub fn deer_per_day(monarchs: usize) -> u32 {
    2 * monarchs.div_ceil(2).max(1) as u32
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pin {
    Free,
    /// One side closed.
    Half,
    /// Both: where the coins land, one pile toward each monarch.
    Shut(Vec<f32>),
}

/// How a deer at `deer` stands between the monarchs at `at`. `alone`: one player, whose outer
/// wall closes the side away from them; one pile then.
pub fn pin(deer: f32, at: &[f32], reach: f32, alone: bool, borders: Option<(f32, f32)>) -> Pin {
    let r = DEER_NEAR * reach;
    // The nearest monarch on a side; one right on it counts for neither.
    let side = |s: f32| at.iter().map(|m| (m - deer) * s).filter(|d| *d > 0.1 && *d <= r).fold(None, |a: Option<f32>, d| Some(a.map_or(d, |a| a.min(d))));
    let pile = |s: f32, d: f32| deer + s * (d / 2.0).min(1.5);
    match (side(-1.0), side(1.0)) {
        (None, None) => Pin::Free,
        (Some(a), Some(b)) => Pin::Shut(vec![pile(-1.0, a), pile(1.0, b)]),
        (a, b) => {
            let (s, d) = if let Some(a) = a { (-1.0, a) } else { (1.0, b.unwrap_or(0.0)) };
            let wall = |(l, r2): (f32, f32)| [l, r2].iter().any(|w| (w - deer) * -s > 0.0 && (w - deer).abs() <= r);
            if alone && borders.is_some_and(wall) {
                Pin::Shut(vec![pile(s, d)])
            } else {
                Pin::Half
            }
        }
    }
}

// ------------------------------------------------------------------ Penny Sapling

/// Coins on the tree after so many dawns. Four dawns is all it grows.
const BEARS: [u32; 5] = [0, 2, 4, 7, 10];
/// The last step outside the outer wall.
const BEARS_OUT: u32 = 14;
pub const GROWN: u32 = 4;
/// How a grown tree outside the wall is told to the screens; the host keeps [`GROWN`].
pub const RIPE_OUT: u32 = 5;
pub const STUMP: u32 = 6;
/// A coin lies this long before it roots.
pub const ROOT_MS: u64 = 2000;
/// Bare grass: nothing built, growing or walking this close to it.
pub const ROOT_CLEAR: f32 = 2.0;
/// Monarchs, its planter too, may stand this close. Nearer, the game gives the coin back (its
/// planter's after 1.5 s).
pub const ROOT_MONARCH: f32 = 1.0;
/// Greed this close strip a tree at night.
pub const STRIP: f32 = 2.0;
/// A map's three marks always find room beside the trees.
pub const MAX_TREES: usize = MAX_MARKS - 3;

/// What falls when somebody rides through it now.
pub fn bears(stage: u32, outside: bool) -> u32 {
    match stage {
        STUMP => 0,
        s if s >= GROWN && outside => BEARS_OUT,
        s => BEARS[s.min(GROWN) as usize],
    }
}

/// The stage every screen is told.
pub fn tree_look(stage: u32, outside: bool) -> u32 {
    if stage == GROWN && outside {
        RIPE_OUT
    } else {
        stage
    }
}

/// `days` new mornings: the tree grows, a stump is gone (None).
pub fn grow(stage: u32, days: u32) -> Option<u32> {
    match (stage, days) {
        (s, 0) => Some(s),
        (STUMP, _) => None,
        (s, d) => Some(s.saturating_add(d).min(GROWN)),
    }
}

/// Whether a monarch rode through `x` between two looks. Standing there since before is no ride,
/// and a jump across the map is none either.
pub fn rode_through(was: f32, now: f32, x: f32) -> bool {
    const TOUCH: f32 = 0.4;
    const JUMP: f32 = 4.0;
    let d = (now - was).abs();
    (0.02..JUMP).contains(&d) && was.min(now) - TOUCH <= x && x <= was.max(now) + TOUCH
}

// ------------------------------------------------------------------ Torn Map

pub const MAP_EVERY: u32 = 3;
/// The flag, from the outer wall and from any portal.
pub const MAP_NEAR: f32 = 8.0;
pub const MAP_FAR: f32 = 40.0;
pub const MAP_PORTAL: f32 = 12.0;
/// The marks, from each other, and at most this far from the flag.
pub const MARK_GAP: (f32, f32) = (2.5, 4.0);
pub const MARK_FLAG: f32 = 4.0;
/// Standing on a mark, for this long.
pub const MARK_REACH: f32 = 0.4;
pub const HOLD_MS: u64 = 2000;
/// Who is near enough to be counted in, and how many at most.
pub const MAP_SHARE: f32 = 8.0;
pub const MAP_SHARES: usize = 4;

/// A map stands every third day. It needs nothing remembered, so a reload neither skips nor
/// repeats one.
pub fn map_day(day: u32) -> bool {
    day > 0 && day % MAP_EVERY == 0
}

/// Coins for each monarch counted in.
pub fn map_coins(island: u32) -> u32 {
    8 + 2 * island.max(1)
}

/// What the pits hold: half each. Alone there is one mark, for half the coins.
pub fn pits(island: u32, near: usize, alone: bool) -> [u32; 2] {
    if alone {
        return [map_coins(island) / 2, 0];
    }
    let all = map_coins(island) * near.min(MAP_SHARES) as u32;
    [all / 2, all - all / 2]
}

/// FNV-1a over the parts with a byte between them that no part holds.
pub fn seed(parts: &[&str]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for p in parts {
        for b in p.bytes().chain([0xff]) {
            h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub flag: f32,
    pub marks: [f32; 2],
}

/// Where today's flag stands, None when there is no such place on this island: past one outer
/// wall, never behind a portal or close to one, flag and marks on ground that is `land`.
pub fn map_spot(borders: (f32, f32), portals: &[f32], land: impl Fn(f32) -> bool, seed: u64) -> Option<Spot> {
    let mut rng = Rng::new(seed);
    let gap = MARK_GAP.0 + (MARK_GAP.1 - MARK_GAP.0) * rng.f64() as f32;
    let first = -MARK_FLAG + (2.0 * MARK_FLAG - gap) * rng.f64() as f32;
    let mut spots = Vec::new();
    for side in [-1.0f32, 1.0] {
        let wall = if side < 0.0 { borders.0 } else { borders.1 };
        for i in 0..=((MAP_FAR - MAP_NEAR) * 2.0) as i32 {
            let d = MAP_NEAR + i as f32 / 2.0;
            let x = wall + side * d;
            let s = Spot { flag: x, marks: [x + first, x + first + gap] };
            let barred = portals.iter().any(|p| (p - x).abs() < MAP_PORTAL || ((p - wall) * side > 0.0 && (p - wall) * side < d));
            if !barred && [s.flag, s.marks[0], s.marks[1]].into_iter().all(&land) {
                spots.push(s);
            }
        }
    }
    if spots.is_empty() {
        return None;
    }
    let mut s = spots[rng.below(spots.len())];
    // Else the first seat would always see the left one, and know to look to the right of it.
    if rng.below(2) == 1 {
        s.marks.swap(0, 1);
    }
    Some(s)
}

/// Which half of the crew a seat is in; None alone or for a seat that is not here. Everyone who
/// comes or goes deals the halves again.
pub fn half(present: &[usize], seat: usize) -> Option<usize> {
    if present.len() < 2 {
        return None;
    }
    let mut p = present.to_vec();
    p.sort_unstable();
    p.iter().position(|s| *s == seat).map(|i| i % 2)
}

/// Whether a seat is shown mark `k`. Alone: the first one, and there is no second.
pub fn sees(present: &[usize], seat: usize, k: usize) -> bool {
    if !present.contains(&seat) {
        return false;
    }
    half(present, seat).map_or(k == 0, |h| h == k)
}

/// Whether a seat counts on mark `k`: only who cannot see it, or the one there is.
pub fn counts_on(present: &[usize], seat: usize, k: usize) -> bool {
    if !present.contains(&seat) {
        return false;
    }
    half(present, seat).map_or(k == 0, |h| h != k)
}

/// Every mark there is for this crew has someone on it who counts.
pub fn all_held(present: &[usize], at: &[(usize, f32)], marks: [f32; 2]) -> bool {
    let held = |k: usize| at.iter().any(|(s, x)| (x - marks[k]).abs() <= MARK_REACH && counts_on(present, *s, k));
    held(0) && (present.len() < 2 || held(1))
}

/// How long the marks are held, all at once.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hold(Option<u64>);

impl Hold {
    /// True once they were held together for [`HOLD_MS`].
    pub fn step(&mut self, held: bool, now: u64) -> bool {
        if !held {
            self.0 = None;
            return false;
        }
        now.saturating_sub(*self.0.get_or_insert(now)) >= HOLD_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_sees_the_mark_they_must_stand_on() {
        for crew in [vec![0, 1], vec![0, 3, 7], vec![4, 2, 0, 1], (0..12).collect::<Vec<_>>()] {
            for s in &crew {
                for k in 0..2 {
                    assert_ne!(sees(&crew, *s, k), counts_on(&crew, *s, k), "{crew:?} seat {s} mark {k}");
                }
                assert!(sees(&crew, *s, 0) != sees(&crew, *s, 1), "exactly one each");
            }
            for k in 0..2 {
                assert!(crew.iter().any(|s| sees(&crew, *s, k)) && crew.iter().any(|s| counts_on(&crew, *s, k)));
            }
        }
        // Alone: one mark, in the open. A seat that is not here sees and counts for nothing.
        assert_eq!((sees(&[0], 0, 0), sees(&[0], 0, 1), counts_on(&[0], 0, 0), counts_on(&[0], 0, 1)), (true, false, true, false));
        assert!(!sees(&[0, 1], 5, 0) && !counts_on(&[0, 1], 5, 0) && !sees(&[0], 5, 0));
        // Someone left: dealt again, and still one half each.
        assert_eq!((half(&[0, 1, 2], 2), half(&[0, 2], 2), half(&[2], 2)), (Some(0), Some(1), None));
    }

    /// The purse is a constant, so no factor on kills touches it; "once" is the loader's, by deer.
    #[test]
    fn a_deer_pays_once_and_four_coins_whatever_fat_game_says() {
        let Pin::Shut(piles) = pin(20.0, &[16.0, 22.0, 40.0], 1.0, false, None) else { panic!() };
        assert_eq!(piles, [18.5, 21.0], "one toward each");
        assert_eq!(piles.len() as u32 * DEER_EACH, 4);
        // Two on one side are one side.
        assert_eq!(pin(20.0, &[16.0, 17.0], 1.0, false, Some((0.0, 24.0))), Pin::Half, "a wall is nobody");
        assert_eq!(pin(20.0, &[14.5, 25.5], 1.0, false, None), Pin::Free);
        assert!(matches!(pin(20.0, &[14.5, 25.5], 1.25, false, None), Pin::Shut(_)), "Kin Raised");
        // Alone: toward the outer wall, half as much.
        assert_eq!(pin(20.0, &[17.0], 1.0, true, Some((-30.0, 24.0))), Pin::Shut(vec![18.5]));
        assert_eq!(pin(20.0, &[23.0], 1.0, true, Some((-30.0, 24.0))), Pin::Half, "wall on the same side");
        assert_eq!(pin(26.0, &[29.0], 1.0, true, Some((-30.0, 24.0))), Pin::Shut(vec![27.5]), "driven home from outside");
        assert_eq!([1, 2, 3, 4, 12].map(deer_per_day), [2, 2, 4, 4, 12]);
    }

    #[test]
    fn a_sapling_bears_2_4_7_10_and_14_outside() {
        let on = |out: bool| (0..8).map(|d| bears(grow(0, d).unwrap(), out)).collect::<Vec<_>>();
        assert_eq!(on(false), [0, 2, 4, 7, 10, 10, 10, 10]);
        assert_eq!(on(true), [0, 2, 4, 7, 14, 14, 14, 14], "only the last step");
        // A dawn at a time or all at once after a journey.
        assert_eq!((0..9).fold(0, |s, _| grow(s, 1).unwrap()), grow(0, 9).unwrap());
        assert_eq!((grow(STUMP, 0), grow(STUMP, 1), bears(STUMP, true)), (Some(STUMP), None, 0));
        assert_eq!((tree_look(GROWN, true), tree_look(GROWN, false), tree_look(3, true), tree_look(STUMP, true)), (RIPE_OUT, GROWN, 3, STUMP));
        // Through it at any pace, from either side; not by standing there as it ripens.
        assert!(rode_through(9.0, 11.0, 10.0) && rode_through(11.0, 9.0, 10.0) && rode_through(9.7, 9.75, 10.0));
        assert!(!rode_through(10.0, 10.0, 10.0) && !rode_through(8.0, 9.0, 10.0) && !rode_through(-50.0, 50.0, 10.0));
    }

    #[test]
    fn both_marks_must_be_held_together() {
        let (crew, m) = ([0, 1], [10.0, 13.0]);
        // Seat 0 sees mark 0, so it counts on mark 1.
        assert!(all_held(&crew, &[(0, 13.3), (1, 9.7)], m));
        assert!(!all_held(&crew, &[(0, 10.0), (1, 13.0)], m), "each on the one they see");
        assert!(!all_held(&crew, &[(0, 13.0), (1, 10.5)], m), "too far off");
        assert!(!all_held(&crew, &[(0, 13.0)], m));
        assert!(!all_held(&[0, 1, 2], &[(0, 13.0), (2, 10.0)], m), "two of one half");
        assert!(all_held(&[0], &[(0, 10.2)], m) && !all_held(&[0], &[(0, 13.0)], m), "alone there is one");
        let mut h = Hold::default();
        assert!(!h.step(true, 1000) && !h.step(true, 2999) && h.step(true, 3000));
        assert!(!h.step(false, 3100) && !h.step(true, 3200), "let go: from the start again");
        assert_eq!(pits(1, 2, false), [10, 10]);
        assert_eq!(pits(5, 9, false), [36, 36], "at most four are counted in");
        assert_eq!(pits(1, 1, true), [5, 0], "alone: half");
        assert_eq!([2, 3, 4, 6].map(map_day), [false, true, false, true]);
    }

    #[test]
    fn the_flag_keeps_clear_of_portals_and_walls() {
        let b = (-40.0, 55.0);
        let portals = [-75.0, 90.0];
        let mut sides = [0; 2];
        let mut left_first = 0;
        for i in 0..400 {
            let s = map_spot(b, &portals, |x| x.abs() < 200.0, seed(&["map", &i.to_string()])).expect("room on both sides");
            let out = if s.flag < 0.0 { b.0 - s.flag } else { s.flag - b.1 };
            sides[(s.flag > 0.0) as usize] += 1;
            assert!((MAP_NEAR..=MAP_FAR).contains(&out), "{s:?}");
            assert!(portals.iter().all(|p| (p - s.flag).abs() >= MAP_PORTAL), "{s:?}");
            assert!(s.flag > portals[0] && s.flag < portals[1], "never behind a portal: {s:?}");
            let gap = (s.marks[1] - s.marks[0]).abs();
            left_first += (s.marks[0] < s.marks[1]) as i32;
            assert!((MARK_GAP.0 - 1e-3..=MARK_GAP.1 + 1e-3).contains(&gap), "{s:?}");
            assert!(s.marks.iter().all(|m| (m - s.flag).abs() <= MARK_FLAG + 1e-3), "{s:?}");
        }
        assert!(sides[0] > 50 && sides[1] > 50, "{sides:?}");
        assert!((150..=250).contains(&left_first), "the mark one sees does not say on which side the other is: {left_first}");
        // The same day gives the same place after a reload.
        assert_eq!(map_spot(b, &portals, |_| true, 7), map_spot(b, &portals, |_| true, 7));
        // Portals close to both walls, or no land: no flag that day.
        assert_eq!(map_spot(b, &[-50.0, 65.0], |_| true, 7), None);
        assert_eq!(map_spot(b, &[], |x| x > -44.0 && x < 60.0, 7), None);
        // One side only.
        assert!((0..50).all(|i| map_spot(b, &[-45.0], |_| true, i).is_some_and(|s| s.flag > 0.0)));
    }
}
