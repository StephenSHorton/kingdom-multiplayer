//! A reign as plain data, for the sidecar (AUGMENTS §5.5). Writs are stored by id, so a pack
//! change between two launches cannot turn one writ into another. A held writ this pack does not
//! have is never thrown away: it is parked, written back with the next snapshot and held again
//! once the pack has it.

use crate::engine::{Owner, ScreenTier, SlotKind};

#[derive(Clone, Debug, PartialEq)]
pub struct HeldSnap {
    pub owner: Owner,
    pub id: String,
    pub seals: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScreenSnap {
    pub id: u32,
    pub owner: Owner,
    pub tier: ScreenTier,
    pub offers: Vec<(String, SlotKind)>,
    pub greedmark: Option<String>,
    pub opening: bool,
    pub bonus: bool,
    pub waive_gates: bool,
    pub draft: u32,
    pub size: usize,
    pub seen: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingSnap {
    pub event: crate::card::Event,
    pub condition: Option<crate::card::Condition>,
    pub who: crate::card::Who,
    pub waive_gates: bool,
    pub owner: Owner,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// Seats, empty ones included.
    pub players: usize,
    /// Seats with no player now.
    pub absent: Vec<usize>,
    pub step: u8,
    pub rng: u64,
    pub island: u32,
    pub island_draft: u32,
    pub seq: usize,
    pub copper_streak: u32,
    pub draft_no: u32,
    pub next_id: u32,
    /// In pick order per holder.
    pub held: Vec<HeldSnap>,
    pub greedmarks_island: Vec<String>,
    pub banished: Vec<(Owner, String)>,
    pub rerolls: Vec<(Owner, u32)>,
    pub screens: Vec<ScreenSnap>,
    pub pending: Vec<PendingSnap>,
    pub portal_destroyed: bool,
}

/// What one player takes along when they leave the session and gets back when they return
/// ([`crate::engine::Reign::unseat`]): writs by id, so it can wait in the sidecar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerSave {
    /// (writ, seals), in pick order.
    pub held: Vec<(String, u32)>,
    pub banished: Vec<String>,
    pub rerolls: u32,
    /// Their unpicked personal screens (the owner named in them is the old seat).
    pub screens: Vec<ScreenSnap>,
    pub pending: Vec<PendingSnap>,
}

impl PlayerSave {
    /// Nothing worth keeping.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty() && self.banished.is_empty() && self.screens.is_empty() && self.pending.is_empty()
    }
}

/// `crew` or `p<k>`.
pub fn owner_name(o: Owner) -> String {
    match o {
        Owner::Crew => "crew".into(),
        Owner::Player(p) => format!("p{p}"),
    }
}
pub fn owner_from(s: &str) -> Option<Owner> {
    if s == "crew" {
        return Some(Owner::Crew);
    }
    s.strip_prefix('p')?.parse().ok().map(Owner::Player)
}
pub fn tier_name(t: ScreenTier) -> &'static str {
    match t {
        ScreenTier::Copper => "copper",
        ScreenTier::Gem => "gem",
        ScreenTier::Crown => "crown",
    }
}
pub fn tier_from(s: &str) -> Option<ScreenTier> {
    Some(match s {
        "copper" => ScreenTier::Copper,
        "gem" => ScreenTier::Gem,
        "crown" => ScreenTier::Crown,
        _ => return None,
    })
}
pub fn kind_name(k: SlotKind) -> &'static str {
    match k {
        SlotKind::Pulled => "pulled",
        SlotKind::Wild => "wild",
        SlotKind::Fill => "fill",
    }
}
pub fn kind_from(s: &str) -> Option<SlotKind> {
    Some(match s {
        "pulled" => SlotKind::Pulled,
        "wild" => SlotKind::Wild,
        "fill" => SlotKind::Fill,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use crate::card::FieldTable;
    use crate::engine::{Choice, Owner, Reign};
    use crate::rules::{Rules, Step};

    fn reign(seed: u64, players: usize) -> Reign {
        Reign::new(crate::pack::builtin(&FieldTable::builtin()).cards, players, Step::Dusk, seed, Rules::default())
    }

    fn play(r: &mut Reign, drafts: usize) -> Vec<String> {
        let mut log = Vec::new();
        for d in 0..drafts {
            if d % 5 == 0 {
                r.start_island();
            }
            r.dawn(d % 2 == 0);
            r.open_draft();
            while let Some(s) = r.screens().first().cloned() {
                log.push(s.offers.iter().map(|o| r.card(o.card).id.clone()).collect::<Vec<_>>().join(","));
                if d % 3 == 0 && r.reroll(s.id, 0).is_ok() {}
                r.pick(s.id, Choice::Offer(s.offers.len() - 1)).unwrap();
            }
        }
        log
    }

    /// A restored reign offers exactly what the original would have: same RNG, pools and prices.
    #[test]
    fn restored_reign_continues_the_same() {
        for players in [1, 3] {
            let mut a = reign(5, players);
            play(&mut a, 7);
            a.dawn(true);
            let open = a.open_draft();
            a.reroll(open[0], 1).unwrap();
            let snap = a.snapshot();
            let mut b = Reign::restore(a.cards().to_vec(), Rules::default(), &snap);
            assert_eq!(b.snapshot(), snap);
            assert_eq!((a.p_card(), a.might_total(), a.reroll_price(Owner::Crew)), (b.p_card(), b.might_total(), b.reroll_price(Owner::Crew)));
            for id in open {
                a.skip(id).unwrap();
                b.skip(id).unwrap();
            }
            assert_eq!(play(&mut a, 12), play(&mut b, 12));
            assert_eq!(a.snapshot(), b.snapshot());
        }
    }

    /// A writ the pack lost is parked, not dropped, and comes back with the pack.
    #[test]
    fn unknown_writs_are_parked() {
        let mut a = reign(9, 1);
        play(&mut a, 6);
        let snap = a.snapshot();
        let gone = snap.held[0].id.clone();
        let fewer: Vec<_> = a.cards().iter().filter(|c| c.id != gone).cloned().collect();
        let b = Reign::restore(fewer, Rules::default(), &snap);
        assert_eq!(b.parked().len(), 1);
        assert!(b.index_of(&gone).is_none());
        let s2 = b.snapshot();
        assert!(s2.held.iter().any(|h| h.id == gone), "still saved");
        let c = Reign::restore(a.cards().to_vec(), Rules::default(), &s2);
        assert!(c.parked().is_empty());
        assert_eq!(c.p_card(), a.p_card());
    }
}
