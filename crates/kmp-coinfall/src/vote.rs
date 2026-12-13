//! The crew's coin vote on a kingdom screen (AUGMENTS §2.6; Stephen 2026-12-11 item 3): every
//! player votes, ties go to the Crown Holder, a turn that moves one player on after every vote.
//!
//! Nobody can hold the others up:
//! - the vote is over as soon as everyone here has voted;
//! - the first vote starts a clock ([`WAIT_MS`]); when it runs out, the votes cast decide;
//! - dusk ends it too, and with no vote at all the Crown Holder's card is the first one shown;
//! - a player who leaves takes their vote with them and is not waited for.
//!
//! A vote costs one coin, once per screen: a player whose card went off the screen votes again
//! for nothing, and so does one with an empty purse, who would otherwise have no say.
//!
//! Pure: seats are numbers, time comes in.

use crate::engine::{CardIx, Screen};
use std::collections::{BTreeMap, BTreeSet};

pub const WAIT_MS: u64 = 90_000;
pub const VOTE_COINS: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ballot {
    Card(CardIx),
    Skip,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vote {
    /// The screen voted on.
    pub screen: u32,
    cast: BTreeMap<usize, Ballot>,
    /// Who paid for this screen.
    paid: BTreeSet<usize>,
    first_at: Option<u64>,
}

/// Whose turn it is to break ties: the first player at or after `turn`, round the table.
pub fn crown_holder(turn: usize, present: &[usize]) -> Option<usize> {
    present.iter().copied().find(|p| *p >= turn).or_else(|| present.first().copied())
}

impl Vote {
    pub fn new(screen: u32) -> Vote {
        Vote { screen, ..Vote::default() }
    }
    pub fn voted(&self, p: usize) -> bool {
        self.cast.contains_key(&p)
    }
    pub fn count(&self) -> usize {
        self.cast.len()
    }
    pub fn votes_for(&self, b: Ballot) -> usize {
        self.cast.values().filter(|x| **x == b).count()
    }
    /// What a vote costs player `p`, whose purse holds `coins`.
    pub fn cost(&self, p: usize, coins: u32) -> u32 {
        if self.paid.contains(&p) {
            0
        } else {
            VOTE_COINS.min(coins)
        }
    }
    /// `paid`: the coins this vote cost (0 or [`VOTE_COINS`]).
    pub fn cast(&mut self, s: &Screen, p: usize, b: Ballot, paid: u32, now: u64) -> Result<(), &'static str> {
        if s.id != self.screen {
            return Err("that vote is over");
        }
        if self.voted(p) {
            return Err("you have voted");
        }
        if let Ballot::Card(c) = b {
            if !s.offers.iter().any(|o| o.card == c) {
                return Err("that writ is not on the screen");
            }
        }
        if paid > VOTE_COINS || (paid > 0 && self.paid.contains(&p)) {
            return Err("a vote costs one coin, once");
        }
        self.cast.insert(p, b);
        if paid > 0 {
            self.paid.insert(p);
        }
        self.first_at.get_or_insert(now);
        Ok(())
    }
    /// The seat is empty now: its vote goes, and the next player there starts fresh.
    pub fn leave(&mut self, p: usize) {
        self.cast.remove(&p);
        self.paid.remove(&p);
    }
    /// Votes for a writ that went off the screen are void; those players may vote again.
    pub fn sync(&mut self, s: &Screen) {
        self.cast.retain(|_, b| match b {
            Ballot::Card(c) => s.offers.iter().any(|o| o.card == *c),
            Ballot::Skip => true,
        });
        if self.cast.is_empty() {
            self.first_at = None;
        }
    }
    /// The milliseconds left once someone voted.
    pub fn left_ms(&self, now: u64) -> Option<u64> {
        self.first_at.map(|t| (t + WAIT_MS).saturating_sub(now))
    }
    /// Whether the vote is over.
    pub fn over(&self, present: &[usize], now: u64, dusk: bool) -> bool {
        dusk || self.left_ms(now) == Some(0) || (!self.cast.is_empty() && present.iter().all(|p| self.voted(*p)))
    }
    /// The winner: most votes; a tie goes to the Crown Holder's own choice if it is one of the
    /// tied, else to the tied card shown first (a tied skip loses to a card). None = nothing to
    /// take on this screen.
    pub fn winner(&self, s: &Screen, holder: Option<usize>) -> Option<Ballot> {
        let options: Vec<Ballot> = s.offers.iter().map(|o| Ballot::Card(o.card)).chain([Ballot::Skip]).collect();
        let most = options.iter().map(|b| self.votes_for(*b)).max().filter(|n| *n > 0);
        let Some(most) = most else {
            return options.first().copied().filter(|b| *b != Ballot::Skip);
        };
        let tied: Vec<Ballot> = options.into_iter().filter(|b| self.votes_for(*b) == most).collect();
        let own = holder.and_then(|h| self.cast.get(&h)).copied();
        own.filter(|b| tied.contains(b)).or_else(|| tied.first().copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Offer, Owner, ScreenTier, SlotKind};

    fn screen(cards: &[CardIx]) -> Screen {
        Screen {
            id: 7,
            owner: Owner::Crew,
            tier: ScreenTier::Copper,
            offers: cards.iter().map(|c| Offer { card: *c, kind: SlotKind::Pulled }).collect(),
            greedmark: None,
            opening: false,
            bonus: false,
            waive_gates: false,
            draft: 0,
            size: 3,
            seen: Default::default(),
        }
    }
    use Ballot::{Card, Skip};

    #[test]
    fn everyone_votes_and_the_most_votes_win() {
        let s = screen(&[10, 11, 12]);
        let mut v = Vote::new(7);
        let here = [0, 1, 3];
        assert!(!v.over(&here, 0, false), "nobody voted: it waits");
        v.cast(&s, 1, Card(11), 1, 100).unwrap();
        assert_eq!(v.cast(&s, 1, Card(10), 0, 101), Err("you have voted"));
        v.cast(&s, 0, Card(10), 1, 200).unwrap();
        assert!(!v.over(&here, 300, false));
        v.cast(&s, 3, Card(11), 1, 400).unwrap();
        assert!(v.over(&here, 400, false));
        assert_eq!(v.winner(&s, Some(0)), Some(Card(11)), "two against one, whoever holds the crown");
        assert_eq!(v.cast(&screen(&[1]), 4, Card(9), 1, 500), Err("that writ is not on the screen"));
        assert_eq!(v.cast(&Screen { id: 8, ..s }, 4, Skip, 1, 500), Err("that vote is over"));
    }

    #[test]
    fn ties_take_turns() {
        let s = screen(&[10, 11, 12]);
        let mut v = Vote::new(7);
        v.cast(&s, 0, Card(12), 1, 0).unwrap();
        v.cast(&s, 2, Card(11), 1, 0).unwrap();
        let here = [0, 2];
        // The turn goes round the players who are here, gaps and all.
        let mut turn = 0;
        let mut won = vec![];
        for _ in 0..3 {
            let h = crown_holder(turn, &here).unwrap();
            won.push(v.winner(&s, Some(h)).unwrap());
            turn = h + 1;
        }
        assert_eq!(won, [Card(12), Card(11), Card(12)]);
        // A holder who did not vote for a tied card: the first one shown. A skip loses a tie.
        assert_eq!(v.winner(&s, Some(5)), Some(Card(11)));
        let mut v = Vote::new(7);
        v.cast(&s, 0, Skip, 1, 0).unwrap();
        v.cast(&s, 1, Card(12), 1, 0).unwrap();
        assert_eq!(v.winner(&s, None), Some(Card(12)));
        assert_eq!(v.winner(&s, Some(0)), Some(Skip), "unless it is the holder's own choice");
        assert_eq!(crown_holder(3, &[]), None);
    }

    #[test]
    fn nobody_can_hold_it_up() {
        let s = screen(&[10, 11]);
        let here = [0, 1, 2];
        let mut v = Vote::new(7);
        v.cast(&s, 2, Card(11), 1, 1000).unwrap();
        assert!(!v.over(&here, 1000 + WAIT_MS - 1, false));
        assert!(v.over(&here, 1000 + WAIT_MS, false), "the clock of the first vote");
        assert_eq!(v.winner(&s, Some(0)), Some(Card(11)), "the one vote cast decides");
        // The silent one leaves: no more waiting.
        v.cast(&s, 0, Card(11), 1, 1000).unwrap();
        assert!(!v.over(&here, 1001, false) && v.over(&[0, 2], 1001, false));
        // Dusk with no vote at all: the first card, so the next draft is not blocked.
        let v = Vote::new(7);
        assert!(v.over(&here, 0, true));
        assert_eq!(v.winner(&s, Some(1)), Some(Card(10)));
        assert_eq!(v.winner(&screen(&[]), Some(1)), None);
    }

    #[test]
    fn a_vote_costs_one_coin_once() {
        let s = screen(&[10, 11]);
        let mut v = Vote::new(7);
        assert_eq!((v.cost(0, 9), v.cost(0, 0)), (1, 0), "an empty purse still votes");
        assert!(v.cast(&s, 0, Card(10), 2, 0).is_err());
        v.cast(&s, 0, Card(10), 1, 0).unwrap();
        // Another player's Crown pick took the writ: the vote is void, the coin is not asked twice.
        let s2 = screen(&[12, 11]);
        v.sync(&s2);
        assert!(!v.voted(0) && v.left_ms(5).is_none());
        assert_eq!(v.cost(0, 9), 0);
        assert!(v.cast(&s2, 0, Card(11), 1, 9).is_err(), "and never taken twice");
        v.cast(&s2, 0, Card(11), 0, 9).unwrap();
        // The seat changes hands: the newcomer has not voted and has not paid.
        v.leave(0);
        assert!(!v.voted(0));
        assert_eq!(v.cost(0, 9), 1);
    }
}
