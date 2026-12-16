//! Torn Map, Penny Sapling and Beaters (docs/design/COINFALL-GOLD-CARDS.md §3): their numbers and
//! the rules of the world marker (§4), pure. No game access, no clock of its own.
//!
//! - **The marker:** a thing of ours at a place. The host keeps the list; what one seat is told is
//!   [`sees`]'s word, for the host's own screen too.
//! - **Torn Map** #176: a flag past one wall, two marks by it; each must be stood on by a monarch
//!   who cannot see it, both at once.

use crate::rng::Rng;

/// What can stand in the world. The number is never sent or saved, the name is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Flag,
    /// One of a map's two marks; its stage (0 or 1) says which.
    Cross,
    /// An opened mark.
    Pit,
}

impl Kind {
    pub const ALL: [(Kind, &'static str); 3] = [(Kind::Flag, "flag"), (Kind::Cross, "cross"), (Kind::Pit, "pit")];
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
            Kind::Flag => 0,
        }
    }
}

/// The most marks there ever are, saved or sent.
pub const MAX_MARKS: usize = 16;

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
    (!spots.is_empty()).then(|| spots[rng.below(spots.len())])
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
        for i in 0..400 {
            let s = map_spot(b, &portals, |x| x.abs() < 200.0, seed(&["map", &i.to_string()])).expect("room on both sides");
            let out = if s.flag < 0.0 { b.0 - s.flag } else { s.flag - b.1 };
            sides[(s.flag > 0.0) as usize] += 1;
            assert!((MAP_NEAR..=MAP_FAR).contains(&out), "{s:?}");
            assert!(portals.iter().all(|p| (p - s.flag).abs() >= MAP_PORTAL), "{s:?}");
            assert!(s.flag > portals[0] && s.flag < portals[1], "never behind a portal: {s:?}");
            let gap = s.marks[1] - s.marks[0];
            assert!((MARK_GAP.0 - 1e-3..=MARK_GAP.1 + 1e-3).contains(&gap), "{s:?}");
            assert!(s.marks.iter().all(|m| (m - s.flag).abs() <= MARK_FLAG + 1e-3), "{s:?}");
        }
        assert!(sides[0] > 50 && sides[1] > 50, "{sides:?}");
        // The same day gives the same place after a reload.
        assert_eq!(map_spot(b, &portals, |_| true, 7), map_spot(b, &portals, |_| true, 7));
        // Portals close to both walls, or no land: no flag that day.
        assert_eq!(map_spot(b, &[-50.0, 65.0], |_| true, 7), None);
        assert_eq!(map_spot(b, &[], |x| x > -44.0 && x < 60.0, 7), None);
        // One side only.
        assert!((0..50).all(|i| map_spot(b, &[-45.0], |_| true, i).is_some_and(|s| s.flag > 0.0)));
    }
}
