//! Ragged Riders #143 and Poorhouse #144 (docs/design/COINFALL-PASS-2.md §4.1), the rules only: who
//! may sit behind a monarch, what one hit does to the people there, and the host's book of everyone
//! who is neither in the world nor in the game's save. No game access.
//!
//! **The seat** (Stephen, 2026-12-15): riders take the passenger seat a hermit uses. A monarch
//! carries one hermit or a load of riders, never both ([`room`], [`step_down`]).
//!
//! **People are conserved.** A vagrant leaves the world only into the [`Book`], and leaves the book
//! only back into the world, except where §4.1 says Greed drags one off ([`Hit::RiderTaken`]).

use std::collections::BTreeMap;

/// Riders a steed carries, by the writ's seals (0 = not held).
pub fn capacity(seals: u32) -> u32 {
    match seals {
        0 => 0,
        s => 2 * s.min(3),
    }
}
pub const MAX_RIDERS: u32 = 6;

/// Within this of a vagrant, at a walk, it climbs on; within [`DELIVER`] of the castle all get off.
pub const PICK_UP: f32 = 1.5;
pub const DELIVER: f32 = 4.0;
/// A vagrant this near the castle waits there (a delivered one idles within 2 u of it).
pub const WAITS: f32 = 8.0;

/// How many more may climb on: none while a hermit has the seat, boards it, or is on the way to it.
pub fn room(hermit: bool, riders: u32, capacity: u32) -> u32 {
    if hermit {
        0
    } else {
        capacity.saturating_sub(riders)
    }
}

/// How many must get off now: all when a hermit has the seat (the game swaps passengers, so the
/// riders do what a first hermit does), else those the writ no longer has room for.
pub fn step_down(hermit: bool, riders: u32, capacity: u32) -> u32 {
    if hermit {
        riders
    } else {
        riders.saturating_sub(capacity)
    }
}

/// What the host knows when Greed hits a monarch, before the game's own hit handler runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Blow {
    pub riders: u32,
    pub seals: u32,
    /// The purse holds something Greed can knock out.
    pub purse: bool,
    /// Kin Full's free hit of the night is there to take (it needs a purse with coins itself).
    pub shoulder: bool,
    /// Strongbox would spend stash or pool coins on this hit (empty purse, crowned).
    pub armour: bool,
    /// A hermit is in the seat: the game's own rule, the hermit gets off and nothing else happens.
    pub hermit: bool,
}

/// Who answers a hit. The order is the one documented in COINFALL-PASS-2 §4.1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// 1. Kin Full: nothing happens at all.
    Shouldered,
    /// 2. Seal 2 and up, coins in the purse: Greed drags one rider off instead of the coins.
    RiderTaken,
    /// 3. The purse is empty: Strongbox's coins (stash or Common Purse) go instead of the crown.
    Armoured,
    /// 4. The game's own hit: coins, or the crown when the purse is empty.
    Plain,
}

/// Riders never save the crown: with an empty purse the answer does not depend on them.
pub fn hit(b: Blow) -> Hit {
    if b.shoulder && b.purse {
        Hit::Shouldered
    } else if b.hermit {
        Hit::Plain
    } else if b.purse && b.riders > 0 && b.seals >= 2 {
        Hit::RiderTaken
    } else if !b.purse && b.armour {
        Hit::Armoured
    } else {
        Hit::Plain
    }
}

/// Riders who fall off (as vagrants, at the monarch) once the hit is over.
pub fn fall(h: Hit, riders: u32, crown_lost: bool) -> u32 {
    match h {
        Hit::Shouldered | Hit::RiderTaken => 0,
        _ if crown_lost => riders,
        _ => riders.min(1),
    }
}

/// Poorhouse: free peasants at dawn for the vagrants waiting at the castle.
pub fn poorhouse(waiting: u32) -> u32 {
    (waiting / 3).min(2)
}

/// One monarch's riders, and whose monarch it is.
#[derive(Clone, Debug, Default, PartialEq)]
struct Load {
    peer: u16,
    name: String,
    n: u32,
}

/// Everyone who sits behind a monarch, waits for an absent player, or is owed to the castle. The
/// host's; a client only ever hears counts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Book {
    seats: BTreeMap<usize, Load>,
    /// Riders of players who left, by name, like their hand.
    away: BTreeMap<String, u32>,
    /// To be set down at the castle as soon as there is one.
    owed: u32,
    land: Option<i32>,
}

/// The host's own seat.
const ME: usize = 0;
const K_ME: &str = "ragged aboard";
const K_OWED: &str = "ragged owed";
const K_LAND: &str = "ragged land";
const K_AWAY: &str = "ragged away@";

/// The sidecar's map of named counts (the loader's `caps`).
pub type Counts = BTreeMap<String, (String, u32)>;

impl Book {
    pub fn aboard(&self, seat: usize) -> u32 {
        self.seats.get(&seat).map_or(0, |l| l.n)
    }
    /// (seat, riders), the loaded ones only.
    pub fn loads(&self) -> Vec<(usize, u32)> {
        self.seats.iter().filter(|(_, l)| l.n > 0).map(|(s, l)| (*s, l.n)).collect()
    }
    pub fn owed(&self) -> u32 {
        self.owed
    }
    pub fn away(&self) -> &BTreeMap<String, u32> {
        &self.away
    }
    /// Everyone in the book.
    pub fn total(&self) -> u32 {
        self.seats.values().map(|l| l.n).sum::<u32>() + self.away.values().sum::<u32>() + self.owed
    }

    /// The table as it is now: (seat, peer, name) of everyone but the host. Who left takes their
    /// riders to the bench with their hand (a nameless player keeps no hand: theirs go to the
    /// castle); who came back finds them once. A new face at a seat never gets the last one's.
    pub fn sync(&mut self, roster: &[(usize, u16, String)]) {
        self.seats.entry(ME).or_default();
        let gone: Vec<usize> = self.seats.iter().filter(|(s, l)| **s != ME && !roster.iter().any(|r| r.0 == **s && r.1 == l.peer && r.2 == l.name)).map(|(s, _)| *s).collect();
        for s in gone {
            let l = self.seats.remove(&s).unwrap_or_default();
            if l.n == 0 {
                continue;
            }
            if matches!(l.name.as_str(), "" | "kmp") {
                self.owed += l.n;
            } else {
                *self.away.entry(l.name).or_default() += l.n;
            }
        }
        for (s, peer, name) in roster.iter().filter(|r| r.0 != ME) {
            if self.seats.contains_key(s) {
                continue;
            }
            let twin = self.seats.values().any(|l| l.name == *name);
            let n = if twin { 0 } else { self.away.remove(name).unwrap_or(0) };
            self.seats.insert(*s, Load { peer: *peer, name: name.clone(), n });
        }
    }

    /// One vagrant left the world and sits behind `seat`. False: nobody sits there, nothing done.
    pub fn climb(&mut self, seat: usize) -> bool {
        self.seats.get_mut(&seat).map(|l| l.n += 1).is_some()
    }
    /// Takes up to `n` riders off a seat, for the caller to set down (or for Greed). Returns how many.
    pub fn take(&mut self, seat: usize, n: u32) -> u32 {
        let Some(l) = self.seats.get_mut(&seat) else { return 0 };
        let k = n.min(l.n);
        l.n -= k;
        k
    }
    /// People who could not be set down where they should: the castle's, later.
    pub fn owe(&mut self, n: u32) {
        self.owed += n;
    }
    pub fn pay(&mut self, n: u32) -> u32 {
        let k = n.min(self.owed);
        self.owed -= k;
        k
    }

    /// The land being played. After a crossing everyone aboard is the new castle's.
    pub fn land(&mut self, land: i32) -> u32 {
        if self.land.replace(land).is_none_or(|was| was == land) {
            return 0;
        }
        let n: u32 = self.seats.values_mut().map(|l| std::mem::take(&mut l.n)).sum();
        self.owed += n;
        n
    }
    /// The crown passed on, or Coinfall stops here: everyone, absent players' riders too, is the
    /// castle's.
    pub fn end(&mut self) -> u32 {
        let n = self.seats.values_mut().map(|l| std::mem::take(&mut l.n)).sum::<u32>() + std::mem::take(&mut self.away).into_values().sum::<u32>();
        self.owed += n;
        n
    }

    /// Writes the book as the host alone would go on with it. Called right after a game save and
    /// at no other time: the vagrants in that save and the people here must be from one moment.
    pub fn save(&self, falling: u32, out: &mut Counts) {
        out.retain(|k, _| !k.starts_with("ragged "));
        let mut alone = self.clone();
        alone.owed += falling;
        alone.sync(&[]);
        let mut put = |k: String, n: u32| {
            if n > 0 {
                out.insert(k, ("reign".into(), n));
            }
        };
        put(K_ME.into(), alone.aboard(ME));
        put(K_OWED.into(), alone.owed);
        for (name, n) in &alone.away {
            put(format!("{K_AWAY}{name}"), *n);
        }
        if let (Some(l), true) = (alone.land, alone.total() > 0) {
            out.insert(K_LAND.into(), (l.to_string(), 0));
        }
    }
    pub fn load(from: &Counts) -> Book {
        let n = |k: &str| from.get(k).map_or(0, |e| e.1);
        let mut b = Book { owed: n(K_OWED), land: from.get(K_LAND).and_then(|e| e.0.parse().ok()), ..Book::default() };
        b.seats.insert(ME, Load { n: n(K_ME), ..Load::default() });
        for (k, e) in from {
            if let Some(name) = k.strip_prefix(K_AWAY) {
                b.away.insert(name.to_string(), e.1);
            }
        }
        b
    }
}

/// Carries the last save's people over to a fresh map (a new reign starts its counts empty).
pub fn keep_saved(from: &Counts, to: &mut Counts) {
    to.extend(from.iter().filter(|(k, _)| k.starts_with("ragged ")).map(|(k, v)| (k.clone(), v.clone())));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(v: &[(usize, u16, &str)]) -> Vec<(usize, u16, String)> {
        v.iter().map(|x| (x.0, x.1, x.2.to_string())).collect()
    }

    #[test]
    fn one_seat_a_hermit_or_riders_never_both() {
        assert_eq!([0, 1, 2, 3, 9].map(capacity), [0, 2, 4, 6, 6]);
        // Hermit aboard (or boarding): a camp gives nobody.
        assert_eq!(room(true, 0, 6), 0);
        assert_eq!((room(false, 0, 2), room(false, 1, 2), room(false, 2, 2), room(false, 4, 2)), (2, 1, 0, 0));
        // A hermit climbs on: every rider gets off, as the game does with a first hermit.
        assert_eq!(step_down(true, 5, 6), 5);
        assert_eq!((step_down(false, 5, 6), step_down(false, 5, 4), step_down(false, 5, 0)), (0, 1, 5));
        // Whatever the order in one tick, both rules together leave one kind of passenger.
        for riders in 0..=6 {
            for cap in [0, 2, 4, 6] {
                let left = riders - step_down(true, riders, cap);
                assert_eq!((left, room(true, left, cap)), (0, 0));
                let left = riders - step_down(false, riders, cap);
                assert!(left + room(false, left, cap) <= cap.max(left));
            }
        }
    }

    #[test]
    fn the_hit_order() {
        let b = Blow { riders: 3, seals: 2, purse: true, ..Blow::default() };
        assert_eq!(hit(b), Hit::RiderTaken);
        assert_eq!(hit(Blow { shoulder: true, ..b }), Hit::Shouldered, "Kin Full first: the rider stays");
        assert_eq!(hit(Blow { seals: 1, ..b }), Hit::Plain, "seal 1: the coins go too");
        assert_eq!(hit(Blow { riders: 0, ..b }), Hit::Plain);
        assert_eq!(hit(Blow { hermit: true, riders: 0, ..b }), Hit::Plain, "the game's rule for its own passenger");
        assert_eq!(hit(Blow { purse: false, armour: true, ..b }), Hit::Armoured);
        assert_eq!((fall(Hit::Plain, 3, false), fall(Hit::Armoured, 3, false), fall(Hit::RiderTaken, 2, false), fall(Hit::Shouldered, 3, false)), (1, 1, 0, 0));
        assert_eq!(fall(Hit::Plain, 0, false), 0);
    }

    /// §4.1: riders never save the crown. With an empty purse the answer is the one it would be
    /// with no riders at all, at every seal, and they spill when the crown goes.
    #[test]
    fn riders_never_save_the_crown() {
        for seals in 0..=3 {
            for riders in 0..=6 {
                for (shoulder, armour, hermit) in (0..8).map(|i| (i & 1 > 0, i & 2 > 0, i & 4 > 0)) {
                    let b = Blow { riders, seals, purse: false, shoulder, armour, hermit };
                    assert_eq!(hit(b), hit(Blow { riders: 0, ..b }), "{b:?}");
                    assert_ne!(hit(b), Hit::RiderTaken);
                    assert_ne!(hit(b), Hit::Shouldered);
                }
                assert_eq!(fall(Hit::Plain, riders, true), riders);
            }
        }
    }

    #[test]
    fn poorhouse_hires_one_in_three_two_at_most() {
        assert_eq!([0, 2, 3, 5, 6, 9, 40].map(poorhouse), [0, 0, 1, 1, 2, 2, 2]);
    }

    #[test]
    fn leavers_take_their_riders_and_find_them_once() {
        let mut b = Book::default();
        b.sync(&who(&[(1, 10, "Ann"), (2, 11, "kmp")]));
        for s in [0, 1, 1, 1, 2, 2] {
            assert!(b.climb(s));
        }
        assert!(!b.climb(5), "nobody there");
        // Both leave; a stranger takes Ann's seat and gets nothing of hers.
        b.sync(&who(&[(1, 12, "Bob")]));
        assert_eq!((b.aboard(0), b.aboard(1), b.owed(), b.away()["Ann"], b.total()), (1, 0, 2, 3, 6));
        // Ann is back in another seat, and a namesake finds nothing.
        b.sync(&who(&[(1, 12, "Bob"), (2, 13, "Ann"), (3, 14, "Ann")]));
        assert_eq!((b.aboard(2), b.aboard(3), b.away().len(), b.total()), (3, 0, 0, 6));
        // The same player on a new connection between two looks: left and came back.
        b.sync(&who(&[(1, 12, "Bob"), (2, 15, "Ann"), (3, 14, "Ann")]));
        assert_eq!(b.total(), 6);
    }

    /// Crossing, a lost crown, the save and the reload keep everyone, and only once.
    #[test]
    fn nobody_is_lost_or_doubled() {
        let mut b = Book::default();
        b.sync(&who(&[(1, 10, "Ann")]));
        assert_eq!(b.land(0), 0, "the first look is no crossing");
        for s in [0, 0, 1, 1, 1] {
            b.climb(s);
        }
        assert_eq!((b.take(1, 1), b.take(1, 9), b.take(1, 1), b.take(7, 1)), (1, 2, 0, 0));
        for _ in 0..3 {
            b.climb(1);
        }
        let mut caps: Counts = [("granary".to_string(), ("reign".to_string(), 7))].into();
        b.save(1, &mut caps);
        assert_eq!(caps["granary"].1, 7);
        let mut back = Book::load(&caps);
        assert_eq!((back.aboard(0), back.owed(), back.away()["Ann"], back.total()), (2, 1, 3, b.total() + 1), "one was in the air");
        assert_eq!(back.land(0), 0, "same land: they stay aboard");
        let mut again: Counts = BTreeMap::new();
        back.save(0, &mut again);
        caps.remove("granary");
        assert_eq!(again, caps, "a save and a load change nothing");
        // Sailed, saved at sea, loaded on the other side: the castle's there.
        assert_eq!((back.land(1), back.owed(), back.aboard(0), back.total()), (2, 3, 0, 6));
        assert_eq!((back.pay(2), back.pay(9), back.total()), (2, 1, 3));
        // The crown passes on: Ann's too.
        assert_eq!((back.end(), back.owed(), back.total()), (3, 3, 3));
        back.pay(3);
        back.save(0, &mut again);
        assert!(again.is_empty(), "{again:?}");
        let mut fresh: Counts = BTreeMap::new();
        keep_saved(&caps, &mut fresh);
        assert_eq!(Book::load(&fresh), Book::load(&caps));
    }
}
