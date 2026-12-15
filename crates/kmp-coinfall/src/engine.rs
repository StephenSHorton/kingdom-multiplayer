//! The draft engine (AUGMENTS §2, build step C2). Pure state: the host feeds it world facts
//! and player actions, and it answers with screens, costs, payouts and director events.
//! No IO, no game state, no wallets (the host checks funds before calling).
//!
//! Rules the design leaves open, as decided here (also listed in the crate docs):
//! - Sequences, odds and pity: an island's sequence forces C or G on its first draws; `R`
//!   slots roll `gem_chance + pity`. One tier roll per draft is shared by every screen; the
//!   Crown roll is shared too, and each screen turns Crown only if a Crown is eligible for it.
//!   The pity streak counts drafts whose shared roll was Copper and where no screen was Crown.
//!   It resets on landing (each island starts its own sequence and its own pity), as well as on
//!   a Gem or Crown draft; it never carries across islands.
//! - Greedmark extra card: rolled per screen, never on an opening or Crown screen.
//! - A reroll or banish never brings back a card that screen has already shown.
//! - Banish also redraws the banished card's slot.
//! - Thin pools: an empty slot falls back to the other tier (Gem <-> Copper; Crown -> Gem ->
//!   Copper), marked `Fill`; if nothing fits, the screen shows fewer cards.
//! - Crew Crown screens draw kingdom and all-scope Crowns only (a personal Crown has no owner
//!   there). Reroll counters are per owner (each player, and the crew screen) per draft, so a
//!   solo monarch gets one free reroll on each of their two screens.
//! - Writs are kept for the whole reign: no hand cap, nothing retires (Stephen, 2026-12-12).
//!   A unique writ is held once by the whole crew. A sealed writ comes back: drawing it again
//!   adds a seal to the holder's copy (each player's own for personal and area writs, the
//!   kingdom's for kingdom and all-scope writs), until its last seal or, for a standing writ,
//!   for ever. A seal that would add nothing (its cap groups are full) is never offered.
//! - Banner counts and thresholds count distinct writs, not seals.
//! - Spill and Might (AUGMENTS §2.5): every seal is worth one printed effect. The part its
//!   fields cannot carry (a standing writ's fade, or what a cap group clips) spills into the
//!   writ's Banner Might, an uncapped track held by the same holder; every `rank_might` of Might
//!   is one Banner rank past Full. Might is a pure function of the seals held (`Reign::might`).
//! - Each seal adds the writ's full weight to the power measure (it adds a full effect).
//! - A standing writ is always offerable: a full cap group only moves its seals into Might.
//! - A Greedmark that pays a Crown screen leaves the pool while no Crown is eligible for the
//!   screens it would open (§7 Q23).
//! - A Greedmark may be taken again on a later island: each one at most once per island.
//! - A standing writ cannot be banished, so screens can never run dry (AUGMENTS §2.5).
//! - Skipping an empty screen (no cards, no Greedmark) pays nothing.
//! - Greed's Wager's dawn payout is one crew Crown screen. A gamble is charged even when the
//!   pool cannot improve the screen (the host may refuse it first).
//! - Dawn-triggered bonuses fire once: an unmet condition (a wall lost) consumes them. The
//!   validator requires `once = true` on a non-`picked` open_screen to match.
//! - A crew banish takes a kingdom or all-scope writ out of the kingdom pool for every screen
//!   (players' Crown screens included); a player's banish covers only that player's screens.
//! - No Greedmark on an opening screen, from a gamble either.
//! - Co-op seats: `Owner::Player(k)` is seat k (the session's slot). A seat whose player left is
//!   empty ([`Reign::unseat`] hands out everything that was theirs) and counts for nothing: no
//!   screens, no share of a payout, no place in the carry guard's mean. The unique writs a player
//!   took along stay taken, so nobody finds a second copy and a return never makes two.
//! - A new draft waits while the crew screen is unpicked, or while every player still has a
//!   personal screen to pick ([`Reign::draft_waits`]): one idle player never stops the others'
//!   drafts. An idle player's screens pile up to [`MAX_WAITING`], then no more are added.

use crate::card::{Action, Card, Effect, Event, GateCond, Scope, Tag, Tier, Who};
pub use crate::card::{Condition, Deity, DirectorEvent};
use crate::rng::Rng;
use crate::rules::{self, Branch, Rules, Seq, Step};
use crate::snapshot::{HeldSnap, PendingSnap, PlayerSave, ScreenSnap, Snapshot};
use std::collections::BTreeSet;

pub type CardIx = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    Player(usize),
    Crew,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenTier {
    Copper,
    Gem,
    Crown,
}

impl ScreenTier {
    fn card_tier(self) -> Tier {
        match self {
            ScreenTier::Copper => Tier::Copper,
            ScreenTier::Gem => Tier::Gem,
            ScreenTier::Crown => Tier::Crown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    /// Weighted ×2 toward Banners the owner holds.
    Pulled,
    /// From a Banner not yet held, or a bridge writ.
    Wild,
    /// The screen's tier ran dry; this card is from the fallback tier.
    Fill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub card: CardIx,
    pub kind: SlotKind,
}

#[derive(Clone, Debug)]
pub struct Screen {
    pub id: u32,
    pub owner: Owner,
    pub tier: ScreenTier,
    pub offers: Vec<Offer>,
    pub greedmark: Option<CardIx>,
    pub opening: bool,
    /// A bonus Crown screen from a Greedmark or quest.
    pub bonus: bool,
    pub waive_gates: bool,
    /// Draft number (reign-wide) that opened it; bonus screens take the current one.
    pub draft: u32,
    /// Slots wanted.
    pub size: usize,
    /// Every card this screen has shown (rerolled and banished cards never return).
    pub seen: BTreeSet<CardIx>,
}

impl Screen {
    pub fn short(&self) -> usize {
        self.size.saturating_sub(self.offers.len())
    }
    pub fn fills(&self) -> usize {
        self.offers.iter().filter(|o| o.kind == SlotKind::Fill).count()
    }
}

/// World facts the gates read; the host refreshes them before a draft.
#[derive(Clone, Debug, Default)]
pub struct World {
    pub statues: BTreeSet<Deity>,
    pub hermit_housed: bool,
    /// A portal destroyed on this island.
    pub portal_destroyed: bool,
    /// The season now, for `season:` gates (None: not known, the gate stays shut).
    pub season: Option<crate::card::Season>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    pub coins: u32,
    pub gems: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Offer(usize),
    Greedmark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Threshold {
    None,
    Raised,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Pips(u32),
    /// A Greedmark: its price is a director event, shown as a Surge mark.
    Surge,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActError {
    NoScreen,
    BadIndex,
    /// Nothing left to draw for that slot (nothing is charged).
    NoReplacement,
    NotAllowed(&'static str),
}

#[derive(Clone, Debug, Default)]
pub struct PickResult {
    pub card: CardIx,
    pub to_kingdom: bool,
    /// Seals on the holder's copy after this pick (1 = newly held).
    pub seals: u32,
    /// Bonus screens this pick opened at once.
    pub opened: Vec<u32>,
    /// Greedmark prices for the threat director (C3 hands them over).
    pub director: Vec<DirectorEvent>,
    /// (screen id, slot) pairs redrawn on other screens because this pick took or excluded them.
    pub redrawn: Vec<(u32, usize)>,
}

/// Unpicked personal screens one player may have waiting.
pub const MAX_WAITING: usize = 12;

#[derive(Clone, Debug, Default)]
struct PlayerState {
    /// Nobody plays this seat now.
    absent: bool,
    /// Distinct writs held, in pick order.
    hand: Vec<CardIx>,
    /// Seals per held writ.
    seals: std::collections::BTreeMap<CardIx, u32>,
    banished: BTreeSet<CardIx>,
    rerolls_used: u32,
}

#[derive(Clone, Debug)]
struct Pending {
    event: Event,
    condition: Option<Condition>,
    who: Who,
    waive_gates: bool,
    owner: Owner,
}

#[derive(Clone, Debug)]
pub struct Reign {
    cards: Vec<Card>,
    pub rules: Rules,
    pub step: Step,
    players: Vec<PlayerState>,
    kingdom: Vec<CardIx>,
    kingdom_seals: std::collections::BTreeMap<CardIx, u32>,
    kingdom_banished: BTreeSet<CardIx>,
    crew_rerolls_used: u32,
    held_ever: BTreeSet<CardIx>,
    /// Greedmarks taken on this island (each repeats at most once per island).
    greedmarks_island: BTreeSet<CardIx>,
    rng: Rng,
    island: u32,
    island_draft: u32,
    seq: usize,
    copper_streak: u32,
    draft_no: u32,
    screens: Vec<Screen>,
    next_id: u32,
    pending: Vec<Pending>,
    /// Held writs a restored snapshot names and this pack does not have (kept, never applied).
    parked: Vec<HeldSnap>,
    pub world: World,
}

impl Reign {
    /// `players` >= 1. Writs outside `rules.set` are dropped. Starts before island 1:
    /// call [`Reign::start_island`] first.
    pub fn new(cards: Vec<Card>, players: usize, step: Step, seed: u64, rules: Rules) -> Reign {
        assert!(players >= 1, "a reign has at least one monarch");
        let cards: Vec<Card> = cards.into_iter().filter(|c| rules.set.is_none_or(|s| c.set == s)).collect();
        Reign {
            cards,
            rules,
            step,
            players: vec![PlayerState::default(); players],
            kingdom: Vec::new(),
            kingdom_seals: Default::default(),
            kingdom_banished: BTreeSet::new(),
            crew_rerolls_used: 0,
            held_ever: BTreeSet::new(),
            greedmarks_island: BTreeSet::new(),
            rng: Rng::new(seed),
            island: 0,
            island_draft: 0,
            seq: 0,
            copper_streak: 0,
            draft_no: 0,
            screens: Vec::new(),
            next_id: 1,
            pending: Vec::new(),
            parked: Vec::new(),
            world: World::default(),
        }
    }

    // ------------------------------------------------------------ saving

    /// Everything the reign is, by writ id (the world facts the host refreshes are left out,
    /// but for `portal_destroyed`, which belongs to the island).
    pub fn snapshot(&self) -> Snapshot {
        let id = |c: &CardIx| self.cards[*c].id.clone();
        let mut held = Vec::new();
        for c in &self.kingdom {
            held.push(HeldSnap { owner: Owner::Crew, id: id(c), seals: self.seals(Owner::Crew, *c) });
        }
        let mut banished: Vec<(Owner, String)> = self.kingdom_banished.iter().map(|c| (Owner::Crew, id(c))).collect();
        let mut rerolls = vec![(Owner::Crew, self.crew_rerolls_used)];
        for (p, ps) in self.players.iter().enumerate() {
            let o = Owner::Player(p);
            held.extend(ps.hand.iter().map(|c| HeldSnap { owner: o, id: id(c), seals: self.seals(o, *c) }));
            banished.extend(ps.banished.iter().map(|c| (o, id(c))));
            rerolls.push((o, ps.rerolls_used));
        }
        held.extend(self.parked.iter().cloned());
        Snapshot {
            players: self.players.len(),
            absent: (0..self.players.len()).filter(|p| self.players[*p].absent).collect(),
            step: self.step as u8,
            rng: self.rng.state(),
            island: self.island,
            island_draft: self.island_draft,
            seq: self.seq,
            copper_streak: self.copper_streak,
            draft_no: self.draft_no,
            next_id: self.next_id,
            held,
            greedmarks_island: self.greedmarks_island.iter().map(id).collect(),
            banished,
            rerolls,
            screens: self
                .screens
                .iter()
                .map(|s| ScreenSnap {
                    id: s.id,
                    owner: s.owner,
                    tier: s.tier,
                    offers: s.offers.iter().map(|o| (id(&o.card), o.kind)).collect(),
                    greedmark: s.greedmark.as_ref().map(id),
                    opening: s.opening,
                    bonus: s.bonus,
                    waive_gates: s.waive_gates,
                    draft: s.draft,
                    size: s.size,
                    seen: s.seen.iter().map(id).collect(),
                })
                .collect(),
            pending: self
                .pending
                .iter()
                .map(|p| PendingSnap { event: p.event, condition: p.condition, who: p.who, waive_gates: p.waive_gates, owner: p.owner })
                .collect(),
            portal_destroyed: self.world.portal_destroyed,
        }
    }

    /// The reign a snapshot describes, over `cards`. A writ `cards` lacks is parked if held, and
    /// an open screen redraws the slots it can no longer show.
    pub fn restore(cards: Vec<Card>, rules: Rules, s: &Snapshot) -> Reign {
        let players = s.players.clamp(1, 64);
        let mut r = Reign::new(cards, players, Step::from_index(s.step).unwrap_or(Step::Dusk), 0, rules);
        let known = |o: Owner| !matches!(o, Owner::Player(p) if p >= players);
        for p in s.absent.iter().filter(|p| **p < players) {
            r.players[*p].absent = true;
        }
        r.rng = Rng::from_state(s.rng);
        r.island = s.island;
        r.island_draft = s.island_draft;
        r.seq = if s.island == 0 { 0 } else { s.seq % rules::sequences(s.island).len() };
        r.copper_streak = s.copper_streak;
        r.draft_no = s.draft_no;
        r.next_id = s.next_id.max(1);
        r.world.portal_destroyed = s.portal_destroyed;
        for h in s.held.iter().filter(|h| h.seals > 0) {
            let Some(c) = r.index_of(&h.id).filter(|_| known(h.owner)) else {
                r.parked.push(h.clone());
                continue;
            };
            let seals = h.seals.min(if r.cards[c].tier == Tier::Greedmark { u32::MAX } else { r.cards[c].seals.max().unwrap_or(u32::MAX) });
            let (list, map) = r.copies(h.owner);
            if map.insert(c, seals).is_none() {
                list.push(c);
            }
            r.held_ever.insert(c);
        }
        r.greedmarks_island = s.greedmarks_island.iter().filter_map(|i| r.index_of(i)).collect();
        for (o, id) in &s.banished {
            let Some(c) = r.index_of(id) else { continue };
            match o {
                Owner::Crew => {
                    r.kingdom_banished.insert(c);
                }
                Owner::Player(p) if *p < players => {
                    r.players[*p].banished.insert(c);
                }
                _ => {}
            }
        }
        for (o, n) in &s.rerolls {
            match o {
                Owner::Crew => r.crew_rerolls_used = *n,
                Owner::Player(p) if *p < players => r.players[*p].rerolls_used = *n,
                _ => {}
            }
        }
        for p in s.pending.iter().filter(|p| known(p.owner)) {
            r.pending.push(Pending { event: p.event, condition: p.condition, who: p.who, waive_gates: p.waive_gates, owner: p.owner });
        }
        for x in s.screens.iter().filter(|x| known(x.owner)) {
            r.restore_screen(x);
        }
        r
    }

    /// An open screen back from its snapshot; slots whose writ this pack lacks are drawn again.
    fn restore_screen(&mut self, x: &ScreenSnap) {
        let mut sc = Screen {
            id: x.id,
            owner: x.owner,
            tier: x.tier,
            offers: x.offers.iter().filter_map(|(id, k)| self.index_of(id).map(|card| Offer { card, kind: *k })).collect(),
            greedmark: x.greedmark.as_ref().and_then(|g| self.index_of(g)),
            opening: x.opening,
            bonus: x.bonus,
            waive_gates: x.waive_gates,
            draft: x.draft,
            size: x.size.clamp(1, 8),
            seen: x.seen.iter().filter_map(|i| self.index_of(i)).collect(),
        };
        while sc.offers.len() < x.offers.len().min(sc.size) {
            let on: Vec<CardIx> = sc.offers.iter().map(|o| o.card).collect();
            let Some(o) = self.draw_slot(&sc, SlotKind::Pulled, &on) else { break };
            sc.seen.insert(o.card);
            sc.offers.push(o);
        }
        self.next_id = self.next_id.max(x.id.saturating_add(1));
        self.screens.push(sc);
    }

    // ------------------------------------------------------------ seats

    /// Seats, empty ones included.
    pub fn seats(&self) -> usize {
        self.players.len()
    }
    pub fn is_present(&self, p: usize) -> bool {
        self.players.get(p).is_some_and(|x| !x.absent)
    }
    /// The seats somebody plays, in order.
    pub fn present(&self) -> Vec<usize> {
        (0..self.players.len()).filter(|p| self.is_present(*p)).collect()
    }

    /// A player sits down at seat `p` (empty now), with what they left with, or with nothing.
    pub fn seat(&mut self, p: usize, saved: Option<&PlayerSave>) {
        while self.players.len() <= p {
            self.players.push(PlayerState { absent: true, ..PlayerState::default() });
        }
        self.players[p] = PlayerState::default();
        let owner = Owner::Player(p);
        self.parked.retain(|h| h.owner != owner);
        self.screens.retain(|s| s.owner != owner);
        self.pending.retain(|x| x.owner != owner);
        let Some(s) = saved else { return };
        for (id, seals) in s.held.iter().filter(|h| h.1 > 0) {
            let Some(c) = self.index_of(id) else {
                self.parked.push(HeldSnap { owner, id: id.clone(), seals: *seals });
                continue;
            };
            let n = (*seals).min(self.cards[c].seals.max().unwrap_or(u32::MAX));
            if self.players[p].seals.insert(c, n).is_none() {
                self.players[p].hand.push(c);
            }
            self.held_ever.insert(c);
        }
        self.players[p].banished = s.banished.iter().filter_map(|i| self.index_of(i)).collect();
        self.players[p].rerolls_used = s.rerolls;
        for x in s.pending.iter() {
            self.pending.push(Pending { event: x.event, condition: x.condition, who: x.who, waive_gates: x.waive_gates, owner });
        }
        for x in &s.screens {
            self.restore_screen(&ScreenSnap { owner, ..x.clone() });
        }
        // While they were away another player may have taken what their screens still show.
        self.redraw_unofferable();
    }

    /// The player at seat `p` leaves: everything that is theirs comes out, the seat stays empty.
    pub fn unseat(&mut self, p: usize) -> PlayerSave {
        if !self.is_present(p) {
            return PlayerSave::default();
        }
        let owner = Owner::Player(p);
        let s = self.snapshot();
        let mine = |v: Vec<HeldSnap>| v.into_iter().filter(|h| h.owner == owner).map(|h| (h.id, h.seals)).collect();
        let out = PlayerSave {
            held: mine(s.held),
            banished: s.banished.into_iter().filter(|b| b.0 == owner).map(|b| b.1).collect(),
            rerolls: self.players[p].rerolls_used,
            screens: s.screens.into_iter().filter(|x| x.owner == owner).collect(),
            pending: s.pending.into_iter().filter(|x| x.owner == owner).collect(),
        };
        self.players[p] = PlayerState { absent: true, ..PlayerState::default() };
        self.parked.retain(|h| h.owner != owner);
        self.screens.retain(|x| x.owner != owner);
        self.pending.retain(|x| x.owner != owner);
        out
    }

    /// Drops empty seats past the last player (the solo form the sidecar keeps).
    pub fn trim_seats(&mut self) {
        while self.players.len() > 1 && self.players.last().is_some_and(|p| p.absent) {
            self.players.pop();
        }
    }

    /// Marks writs as taken: players who are away hold them.
    pub fn reserve<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        for id in ids {
            if let Some(c) = self.index_of(id) {
                self.held_ever.insert(c);
            }
        }
    }

    /// Whether an owed draft must wait: the crew screen is unpicked, or every player still has a
    /// personal screen. With one player that is any open screen.
    pub fn draft_waits(&self) -> bool {
        let open = |o: Owner| self.screens.iter().any(|s| s.owner == o);
        open(Owner::Crew) || self.present().into_iter().all(|p| open(Owner::Player(p)))
    }

    /// A holder's writs (pick order) and their seals.
    fn copies(&mut self, holder: Owner) -> (&mut Vec<CardIx>, &mut std::collections::BTreeMap<CardIx, u32>) {
        match holder {
            Owner::Player(p) => {
                let ps = &mut self.players[p];
                (&mut ps.hand, &mut ps.seals)
            }
            Owner::Crew => (&mut self.kingdom, &mut self.kingdom_seals),
        }
    }

    /// Held writs of a restored snapshot this pack does not have.
    pub fn parked(&self) -> &[HeldSnap] {
        &self.parked
    }

    /// Test and debug: one seal of `c` for `owner` with no screen (the last seal and unique rules
    /// still hold). Returns the holder and its seals, or None when nothing can be added.
    pub fn grant(&mut self, owner: Owner, c: CardIx) -> Option<(Owner, u32)> {
        let holder = self.holder(owner, c);
        let have = self.seals(holder, c);
        if self.cards[c].seals.max().is_some_and(|m| have >= m) {
            return None;
        }
        let (list, map) = self.copies(holder);
        map.insert(c, have + 1);
        if have == 0 {
            list.push(c);
        }
        self.held_ever.insert(c);
        self.redraw_unofferable();
        Some((holder, have + 1))
    }

    // ------------------------------------------------------------ read access

    pub fn cards(&self) -> &[Card] {
        &self.cards
    }
    pub fn card(&self, ix: CardIx) -> &Card {
        &self.cards[ix]
    }
    pub fn index_of(&self, id: &str) -> Option<CardIx> {
        self.cards.iter().position(|c| c.id == id)
    }
    /// Players here now (empty seats left out).
    pub fn players(&self) -> usize {
        self.players.iter().filter(|p| !p.absent).count()
    }
    pub fn solo(&self) -> bool {
        self.players() == 1
    }
    pub fn island(&self) -> u32 {
        self.island
    }
    pub fn hand(&self, p: usize) -> &[CardIx] {
        &self.players[p].hand
    }
    pub fn kingdom(&self) -> &[CardIx] {
        &self.kingdom
    }
    pub fn screens(&self) -> &[Screen] {
        &self.screens
    }
    pub fn screen(&self, id: u32) -> Option<&Screen> {
        self.screens.iter().find(|s| s.id == id)
    }
    pub fn copper_streak(&self) -> u32 {
        self.copper_streak
    }
    pub fn rng_state(&self) -> u64 {
        self.rng.state()
    }
    pub fn held(&self, ix: CardIx) -> bool {
        self.held_ever.contains(&ix)
    }
    /// Who holds `c` when `owner` takes it: the kingdom for kingdom and all-scope writs and
    /// Greedmarks, else the picking player.
    pub fn holder(&self, owner: Owner, c: CardIx) -> Owner {
        let card = &self.cards[c];
        if owner == Owner::Crew || card.tier == Tier::Greedmark || matches!(card.scope, Scope::Kingdom | Scope::All) {
            Owner::Crew
        } else {
            owner
        }
    }
    /// Seals on a holder's copy of `c` (0 = not held). `Owner::Crew` is the kingdom.
    pub fn seals(&self, holder: Owner, c: CardIx) -> u32 {
        let m = match holder {
            Owner::Player(p) => &self.players[p].seals,
            Owner::Crew => &self.kingdom_seals,
        };
        m.get(&c).copied().unwrap_or(0)
    }
    /// Seals the holder would have after taking the offer.
    pub fn next_seal(&self, owner: Owner, c: CardIx) -> u32 {
        self.seals(self.holder(owner, c), c) + 1
    }
    /// Total seals held by a player (their personal and area writs).
    pub fn player_seals(&self, p: usize) -> u32 {
        self.players[p].seals.values().sum()
    }
    /// Total seals in the kingdom (Greedmarks included, once per take).
    pub fn kingdom_seals_total(&self) -> u32 {
        self.kingdom_seals.values().sum()
    }

    /// The Gem chance an `R` slot would roll right now (base + pity).
    pub fn gem_chance_now(&self) -> f64 {
        let base = rules::gem_chance(self.island, self.island_draft == 0);
        let pity = if self.step.pity() { self.rules.pity_per_copper * self.copper_streak as f64 } else { 0.0 };
        (base + pity).min(1.0)
    }

    // ------------------------------------------------------------ banners and weights

    pub fn personal_count(&self, p: usize, b: crate::card::Banner) -> u32 {
        self.players[p].hand.iter().filter(|c| self.cards[**c].has_banner(b)).count() as u32
    }
    pub fn kingdom_count(&self, b: crate::card::Banner) -> u32 {
        self.kingdom.iter().filter(|c| self.cards[**c].has_banner(b)).count() as u32
    }
    /// A player's count: kingdom writs of that Banner plus their own personal ones.
    pub fn player_count(&self, p: usize, b: crate::card::Banner) -> u32 {
        self.kingdom_count(b) + self.personal_count(p, b)
    }
    fn max_personal(&self, b: crate::card::Banner) -> u32 {
        (0..self.players.len()).map(|p| self.personal_count(p, b)).max().unwrap_or(0)
    }
    /// Kingdom-wide threshold count: kingdom writs plus the top single player's personal ones
    /// (two players holding 2 each do not make 4).
    pub fn kingdom_wide(&self, b: crate::card::Banner) -> u32 {
        self.kingdom_count(b) + self.max_personal(b)
    }
    pub fn threshold(&self, count: u32) -> Threshold {
        if count >= self.rules.full {
            Threshold::Full
        } else if count >= self.rules.raised {
            Threshold::Raised
        } else {
            Threshold::None
        }
    }
    fn threshold_weight(&self, t: Threshold) -> u32 {
        match t {
            Threshold::None => 0,
            Threshold::Raised => self.rules.banner_raised_weight,
            Threshold::Full => self.rules.banner_full_weight,
        }
    }
    fn held_weight(&self, holder: Owner, c: CardIx) -> u32 {
        let card = &self.cards[c];
        card.seals.total_weight(card.power_weight, self.seals(holder, c))
    }
    /// Kingdom writs (every seal) plus kingdom-wide Banner thresholds (Saddle is booked per
    /// player).
    pub fn kingdom_weight(&self) -> u32 {
        let cards: u32 = self.kingdom.iter().map(|c| self.held_weight(Owner::Crew, *c)).sum();
        let banners: u32 = crate::card::Banner::ALL
            .iter()
            .filter(|b| **b != crate::card::Banner::Saddle)
            .map(|b| self.threshold_weight(self.threshold(self.kingdom_wide(*b))))
            .sum();
        cards + banners
    }
    /// A player's personal writs plus their own Saddle threshold.
    pub fn personal_weight(&self, p: usize) -> u32 {
        let cards: u32 = self.players[p].hand.iter().map(|c| self.held_weight(Owner::Player(p), *c)).sum();
        cards + self.threshold_weight(self.threshold(self.player_count(p, crate::card::Banner::Saddle)))
    }
    /// The draft's share of the director's power measure, `P_card`: kingdom weight in full
    /// (once, whatever the crew's size) plus each present player's personal weight clipped at
    /// `carry_guard` × the crew mean.
    pub fn p_card(&self) -> f64 {
        let personal: Vec<f64> = self.present().into_iter().map(|p| self.personal_weight(p) as f64).collect();
        let mean = personal.iter().sum::<f64>() / personal.len().max(1) as f64;
        let clip = self.rules.carry_guard * mean;
        self.kingdom_weight() as f64 + personal.iter().map(|w| w.min(clip)).sum::<f64>()
    }
    /// What a writ's face shows now.
    pub fn face(&self, ix: CardIx, branch: Branch) -> Face {
        let c = &self.cards[ix];
        if c.tier == Tier::Greedmark {
            Face::Surge
        } else {
            Face::Pips(rules::tithe_pips(c.power_weight, self.step, branch))
        }
    }
    /// The overlay header's kingdom Tithe.
    pub fn kingdom_tithe_pips(&self, branch: Branch) -> u32 {
        rules::tithe_pips(self.kingdom_weight(), self.step, branch)
    }

    // ------------------------------------------------------------ islands, dawns, drafts

    /// Landing on the next island: picks its tier sequence.
    pub fn start_island(&mut self) {
        self.island += 1;
        self.island_draft = 0;
        // Pity belongs to an island's sequence: a new island starts with none (AUGMENTS §2.3
        // implementation notes).
        self.copper_streak = 0;
        self.greedmarks_island.clear();
        self.world.portal_destroyed = false;
        let seqs = rules::sequences(self.island);
        self.seq = self.rng.below(seqs.len());
    }

    /// Dawn: resets reroll prices and resolves dawn-triggered bonuses (Greed's Wager).
    /// `no_wall_lost` is last night's result. Returns bonus screens opened.
    pub fn dawn(&mut self, no_wall_lost: bool) -> Vec<u32> {
        self.reset_rerolls();
        let mut opened = Vec::new();
        let pending = std::mem::take(&mut self.pending);
        for p in pending {
            if p.event != Event::DayStart {
                self.pending.push(p);
                continue;
            }
            let ok = match p.condition {
                None => true,
                Some(Condition::NoWallLost) => no_wall_lost,
                // Payout conditions are the loader's; a screen never carries one (validator).
                Some(Condition::Winter) => true,
            };
            if ok {
                opened.extend(self.open_bonus(p.who, p.owner, p.waive_gates));
            }
        }
        opened
    }

    fn reset_rerolls(&mut self) {
        for p in &mut self.players {
            p.rerolls_used = 0;
        }
        self.crew_rerolls_used = 0;
    }

    /// Opens one draft: a personal screen per player and the crew screen. Unpicked screens from
    /// earlier drafts stay open (a pick carries to the next dawn, never lost).
    pub fn open_draft(&mut self) -> Vec<u32> {
        assert!(self.island >= 1, "start_island before the first draft");
        self.reset_rerolls();
        let opening = self.island_draft == 0;
        let slot = rules::sequences(self.island)[self.seq].get(self.island_draft as usize).copied().unwrap_or(Seq::R);
        let roll = self.rng.f64();
        let base = match slot {
            Seq::C => ScreenTier::Copper,
            Seq::G => ScreenTier::Gem,
            Seq::R => {
                if roll < self.gem_chance_now() {
                    ScreenTier::Gem
                } else {
                    ScreenTier::Copper
                }
            }
        };
        let crown_u = self.rng.f64();
        let crown_p = rules::crown_chance(self.island);
        let draft = self.draft_no;
        let waiting = |p: &usize| self.screens.iter().filter(|s| s.owner == Owner::Player(*p)).count();
        let mut owners: Vec<Owner> = self.present().into_iter().filter(|p| waiting(p) < MAX_WAITING).map(Owner::Player).collect();
        owners.push(Owner::Crew);
        let mut ids = Vec::new();
        let mut any_crown = false;
        for owner in owners {
            let tier = if !opening && crown_u < crown_p && self.any_crown_eligible(owner, false) {
                any_crown = true;
                ScreenTier::Crown
            } else {
                base
            };
            ids.push(self.build_screen(owner, tier, opening, false, false, draft));
        }
        if base == ScreenTier::Copper && !any_crown {
            self.copper_streak += 1;
        } else {
            self.copper_streak = 0;
        }
        self.island_draft += 1;
        self.draft_no += 1;
        ids
    }

    /// A bonus Crown screen for the crew with its gates waived (Two-Crown Siege's reward,
    /// COINFALL-COOP-CARDS #156); the caller keeps it to once an island.
    pub fn open_crew_crown(&mut self) -> u32 {
        let ids = self.open_bonus(Who::Crew, Owner::Crew, true);
        ids[0]
    }

    /// Bonus Crown screens (quests, Greedmarks). `waive` waives Crown gates on them once;
    /// without it a screen with no eligible Crown fills with Gems (then Coppers).
    fn open_bonus(&mut self, who: Who, owner: Owner, waive: bool) -> Vec<u32> {
        let owners: Vec<Owner> = match who {
            Who::Everyone => self.present().into_iter().map(Owner::Player).collect(),
            Who::Crew => vec![Owner::Crew],
            Who::Picker => vec![owner],
        };
        let draft = self.draft_no;
        owners.into_iter().map(|o| self.build_screen(o, ScreenTier::Crown, false, true, waive, draft)).collect()
    }

    fn screen_size(&self, owner: Owner) -> usize {
        let mut size = self.rules.screen_size;
        for c in self.owner_rule_cards(owner) {
            for e in &self.cards[c].effects {
                if let Effect::DraftRule { screen_size: Some(s), .. } = e {
                    size = size.max(*s as usize);
                }
            }
        }
        size
    }

    fn owner_rule_cards(&self, owner: Owner) -> Vec<CardIx> {
        let mut v = self.kingdom.clone();
        if let Owner::Player(p) = owner {
            v.extend(self.players[p].hand.iter().copied());
        }
        v
    }

    fn build_screen(&mut self, owner: Owner, tier: ScreenTier, opening: bool, bonus: bool, waive: bool, draft: u32) -> u32 {
        let size = self.screen_size(owner);
        let id = self.next_id;
        self.next_id += 1;
        let mut s = Screen {
            id,
            owner,
            tier,
            offers: Vec::new(),
            greedmark: None,
            opening,
            bonus,
            waive_gates: waive,
            draft,
            size,
            seen: BTreeSet::new(),
        };
        self.fill_screen(&mut s);
        if !opening && tier != ScreenTier::Crown {
            let u = self.rng.f64();
            if u < self.step.greedmark_chance() {
                s.greedmark = self.draw_greedmark(&s);
                if let Some(g) = s.greedmark {
                    s.seen.insert(g);
                }
            }
        }
        self.screens.push(s);
        id
    }

    /// Fills every slot: one wild (drawn first, so it exists when possible), the rest pulled.
    fn fill_screen(&mut self, s: &mut Screen) {
        s.offers.clear();
        let mut drawn: Vec<Offer> = Vec::new();
        for i in 0..s.size {
            let kind = if i == 0 { SlotKind::Wild } else { SlotKind::Pulled };
            let on: Vec<CardIx> = drawn.iter().map(|o| o.card).collect();
            if let Some(o) = self.draw_slot(s, kind, &on) {
                s.seen.insert(o.card);
                drawn.push(o);
            }
        }
        // Show pulled cards first, the wild card last.
        drawn.sort_by_key(|o| o.kind == SlotKind::Wild);
        s.offers = drawn;
    }

    fn draw_greedmark(&mut self, s: &Screen) -> Option<CardIx> {
        let on: Vec<CardIx> = s.offers.iter().map(|o| o.card).collect();
        let c = self.candidates(s.owner, Tier::Greedmark, &on, &s.seen, false);
        if c.is_empty() {
            None
        } else {
            Some(c[self.rng.below(c.len())])
        }
    }

    fn fallback_tiers(t: ScreenTier) -> &'static [Tier] {
        match t {
            ScreenTier::Copper => &[Tier::Gem],
            ScreenTier::Gem => &[Tier::Copper],
            ScreenTier::Crown => &[Tier::Gem, Tier::Copper],
        }
    }

    /// One slot for screen `s`, avoiding `on` (cards already on it) and everything it has shown.
    fn draw_slot(&mut self, s: &Screen, kind: SlotKind, on: &[CardIx]) -> Option<Offer> {
        let cands = self.candidates(s.owner, s.tier.card_tier(), on, &s.seen, s.waive_gates);
        if !cands.is_empty() {
            if kind == SlotKind::Wild {
                let wild: Vec<CardIx> = cands.iter().copied().filter(|c| self.is_wild(s.owner, *c)).collect();
                if !wild.is_empty() {
                    return Some(Offer { card: wild[self.rng.below(wild.len())], kind: SlotKind::Wild });
                }
            }
            let card = self.pulled_pick(s.owner, &cands);
            return Some(Offer { card, kind: SlotKind::Pulled });
        }
        for t in Self::fallback_tiers(s.tier) {
            let c = self.candidates(s.owner, *t, on, &s.seen, false);
            if !c.is_empty() {
                let card = self.pulled_pick(s.owner, &c);
                return Some(Offer { card, kind: SlotKind::Fill });
            }
        }
        None
    }

    fn pulled_pick(&mut self, owner: Owner, cands: &[CardIx]) -> CardIx {
        let weights: Vec<u32> = cands
            .iter()
            .map(|c| if self.cards[*c].banners.iter().any(|b| self.owner_holds(owner, *b)) { self.rules.pulled_weight } else { 1 })
            .collect();
        cands[self.rng.weighted(&weights).expect("non-empty candidates")]
    }

    fn owner_holds(&self, owner: Owner, b: crate::card::Banner) -> bool {
        match owner {
            Owner::Player(p) => self.player_count(p, b) > 0,
            Owner::Crew => self.kingdom_count(b) > 0,
        }
    }

    /// Wild: every Banner it carries is not yet held, or a bridge writ (two Banners, one held).
    fn is_wild(&self, owner: Owner, c: CardIx) -> bool {
        let bs = &self.cards[c].banners;
        let held = bs.iter().filter(|b| self.owner_holds(owner, **b)).count();
        held == 0 || (bs.len() >= 2 && held < bs.len())
    }

    fn scope_fits(&self, owner: Owner, c: &Card) -> bool {
        match (c.tier, owner) {
            (Tier::Greedmark, _) => true,
            (_, Owner::Crew) => matches!(c.scope, Scope::Kingdom | Scope::All),
            (Tier::Crown, Owner::Player(_)) => true,
            (_, Owner::Player(_)) => matches!(c.scope, Scope::Personal | Scope::Area),
        }
    }

    fn excludes(&self, a: CardIx, b: CardIx) -> bool {
        let (x, y) = (&self.cards[a], &self.cards[b]);
        x.excludes.iter().any(|i| *i == y.id)
            || y.excludes.iter().any(|i| *i == x.id)
            || (x.exclusive_group.is_some() && x.exclusive_group == y.exclusive_group)
    }

    fn all_held(&self) -> impl Iterator<Item = CardIx> + '_ {
        self.kingdom.iter().copied().chain(self.players.iter().flat_map(|p| p.hand.iter().copied()))
    }

    fn loud_held(&self) -> usize {
        self.all_held().filter(|c| self.cards[*c].has_tag(Tag::Loud)).count()
    }

    /// Whether one more seal of `c` for `holder` adds anything: below its last seal, and, if it
    /// writes capped fields, at least one of those groups still has room. The totals a group
    /// sees are the kingdom's writs plus, for a player, that player's own.
    pub fn seal_live(&self, holder: Owner, c: CardIx) -> bool {
        let card = &self.cards[c];
        let s = self.seals(holder, c);
        if card.seals.max().is_some_and(|m| s >= m) {
            return false;
        }
        // A standing seal is always worth a full pick: what its fields cannot take spills into
        // its Banner's Might (AUGMENTS §2.5), so a full cap group never takes it off a screen.
        if card.seals.is_endless() {
            return true;
        }
        let writes = card.capped_writes();
        if writes.is_empty() {
            return true;
        }
        match holder {
            Owner::Player(p) => self.seal_room(c, &writes, Some(p)),
            // A kingdom or all-scope writ reaches every monarch: an all-scope writ on a steed
            // group (Smooth Roads) shares that group with each player's own writs. Its seal is
            // live while any one player's view of a group still has room.
            Owner::Crew => self.present().into_iter().any(|p| self.seal_room(c, &writes, Some(p))),
        }
    }

    /// Whether one more seal of `c` moves any of its cap groups, counting the kingdom's writs
    /// plus `player`'s own.
    fn seal_room(&self, c: CardIx, writes: &[(&'static crate::card::CapGroup, &crate::card::FieldWrite)], player: Option<usize>) -> bool {
        let card = &self.cards[c];
        let mut held: Vec<(CardIx, u32)> = self.kingdom.iter().map(|k| (*k, self.seals(Owner::Crew, *k))).collect();
        if let Some(p) = player {
            held.extend(self.players[p].hand.iter().map(|h| (*h, self.seals(Owner::Player(p), *h))));
        }
        writes.iter().any(|(g, _)| {
            let total = |extra: u32| -> f64 {
                let mut t = g.kind.neutral();
                let mut mine = false;
                for (h, hs) in &held {
                    let hs = if *h == c {
                        mine = true;
                        hs + extra
                    } else {
                        *hs
                    };
                    let hc = &self.cards[*h];
                    for (g2, w2) in hc.capped_writes() {
                        if g2.id == g.id {
                            let x = crate::card::contribution(w2, hc.seals.strength(hs));
                            t = if g.kind.is_mul() { t * x } else { t + x };
                        }
                    }
                }
                if !mine && extra > 0 {
                    for (g2, w2) in card.capped_writes() {
                        if g2.id == g.id {
                            let x = crate::card::contribution(w2, card.seals.strength(extra));
                            t = if g.kind.is_mul() { t * x } else { t + x };
                        }
                    }
                }
                t
            };
            let (now, after) = (total(0), total(1));
            g.kind.within(after) || (g.kind.clip(after) - g.kind.clip(now)).abs() > 1e-9
        })
    }

    /// How much of a cap group's total its bound lets through: the clipped total over the
    /// unclipped one, in printed-effect units (logs for multipliers), counting the kingdom's
    /// writs plus `player`'s own. 1 when nothing on the group is clipped.
    fn group_ratio(&self, g: &crate::card::CapGroup, player: Option<usize>) -> f64 {
        let mut held: Vec<(CardIx, u32)> = self.kingdom.iter().map(|k| (*k, self.seals(Owner::Crew, *k))).collect();
        if let Some(p) = player {
            held.extend(self.players[p].hand.iter().map(|h| (*h, self.seals(Owner::Player(p), *h))));
        }
        let mut t = g.kind.neutral();
        for (h, hs) in held {
            let hc = &self.cards[h];
            for (g2, w2) in hc.capped_writes() {
                if g2.id == g.id {
                    let x = crate::card::contribution(w2, hc.seals.strength(hs));
                    t = if g.kind.is_mul() { t * x } else { t + x };
                }
            }
        }
        let c = g.kind.clip(t);
        let (u, c) = if g.kind.is_mul() { (t.ln(), c.ln()) } else { (t, c) };
        if u.abs() < 1e-12 {
            1.0
        } else {
            (c / u).clamp(0.0, 1.0)
        }
    }

    /// The part of a held writ's effect its fields really carry, in printed effects: its seal
    /// strength (a standing writ's fades) times the share its field writes let through, the mean
    /// over every write: a capped write passes its cap group's share, an uncapped one (or a
    /// `set`) passes in full. For a kingdom copy on a group each monarch also fills (Smooth
    /// Roads), a capped write's share is the mean over monarchs.
    pub fn realized(&self, holder: Owner, c: CardIx) -> f64 {
        let card = &self.cards[c];
        let s = self.seals(holder, c);
        if s == 0 || card.tier == Tier::Greedmark {
            return 0.0;
        }
        let st = card.seals.strength(s);
        let capped = card.capped_writes();
        if capped.is_empty() {
            return st;
        }
        let views: Vec<Option<usize>> = match holder {
            Owner::Player(p) => vec![Some(p)],
            Owner::Crew => self.present().into_iter().map(Some).collect(),
        };
        let writes = card.all_writes();
        let mut share = 0.0;
        for w in &writes {
            share += match capped.iter().find(|(_, cw)| std::ptr::eq(*cw, *w)) {
                Some((g, _)) => views.iter().map(|v| self.group_ratio(g, *v)).sum::<f64>() / views.len() as f64,
                None => 1.0,
            };
        }
        st * share / writes.len() as f64
    }

    /// The part of a held writ's seals its fields cannot carry (a standing writ's fade, or a
    /// cap group's bound), in printed effects: seals minus [`Reign::realized`].
    pub fn spill(&self, holder: Owner, c: CardIx) -> f64 {
        if self.cards[c].tier == Tier::Greedmark {
            return 0.0;
        }
        (self.seals(holder, c) as f64 - self.realized(holder, c)).max(0.0)
    }

    /// Field power held, in printed effects: every held writ's [`Reign::realized`] effect
    /// (Greedmarks left out).
    pub fn realized_total(&self) -> f64 {
        let k: f64 = self.kingdom.iter().map(|c| self.realized(Owner::Crew, *c)).sum();
        let p: f64 = (0..self.players.len()).map(|p| self.players[p].hand.iter().map(|c| self.realized(Owner::Player(p), *c)).sum::<f64>()).sum();
        k + p
    }

    /// Every held writ's [`Reign::spill`], in printed effects.
    pub fn spill_total(&self) -> f64 {
        let k: f64 = self.kingdom.iter().map(|c| self.spill(Owner::Crew, *c)).sum();
        let p: f64 = (0..self.players.len()).map(|p| self.players[p].hand.iter().map(|c| self.spill(Owner::Player(p), *c)).sum::<f64>()).sum();
        k + p
    }

    /// A Banner's Might for one holder (the kingdom, or a monarch's own personal and area
    /// writs), in power points: every held writ's [`Reign::spill`] times its weight, shared out
    /// over its Banners. A pure function of the seals held (AUGMENTS §2.5 "Spill and Might").
    pub fn might(&self, holder: Owner, b: crate::card::Banner) -> f64 {
        let held: &[CardIx] = match holder {
            Owner::Player(p) => &self.players[p].hand,
            Owner::Crew => &self.kingdom,
        };
        held.iter()
            .filter(|c| self.cards[**c].has_banner(b))
            .map(|c| {
                let card = &self.cards[*c];
                self.spill(holder, *c) * card.power_weight as f64 / card.banners.len() as f64
            })
            .sum()
    }

    /// Banner ranks past Full: one per `rank_might` of Might (AUGMENTS §2.5, §3.11). Each rank
    /// is one step of that Banner's uncapped bonus.
    pub fn rank(&self, holder: Owner, b: crate::card::Banner) -> u32 {
        (self.might(holder, b) / self.rules.rank_might + 1e-9).floor() as u32
    }

    /// Total Might over every Banner and holder, in power points.
    pub fn might_total(&self) -> f64 {
        let mut t = 0.0;
        for b in crate::card::Banner::ALL {
            t += self.might(Owner::Crew, *b);
            for p in 0..self.players.len() {
                t += self.might(Owner::Player(p), *b);
            }
        }
        t
    }

    /// Whether a bonus Crown screen from Greedmark `c` would show a Crown to anyone: true when
    /// `c` pays no Crown screen. A Crown-paying Greedmark leaves the pool once no Crown is
    /// eligible for the screens it opens (AUGMENTS §7 Q23).
    fn crown_payout_live(&self, owner: Owner, c: CardIx) -> bool {
        for e in &self.cards[c].effects {
            if let Effect::OnEvent(o) = e {
                if let Action::OpenScreen { tier: Tier::Crown, who, waive_gates } = &o.action {
                    let targets: Vec<Owner> = match who {
                        Who::Everyone => self.present().into_iter().map(Owner::Player).collect(),
                        Who::Crew => vec![Owner::Crew],
                        Who::Picker => vec![owner],
                    };
                    if !targets.iter().any(|t| self.any_crown_eligible(*t, *waive_gates)) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Whether `c` may sit on an owner's screen at all, ignoring tier and gates: a unique writ
    /// not held this reign, a sealed writ with a live next seal for its holder, a Greedmark not
    /// taken this island; not banished by the owner, not excluded by a held writ, within the
    /// Loud cap, not multiplayer-only in solo.
    fn offerable(&self, owner: Owner, c: CardIx) -> bool {
        let card = &self.cards[c];
        if card.tier == Tier::Greedmark {
            if self.greedmarks_island.contains(&c) || !self.crown_payout_live(owner, c) {
                return false;
            }
        } else if card.seals.is_unique() {
            if self.held_ever.contains(&c) {
                return false;
            }
        } else if !self.seal_live(self.holder(owner, c), c) {
            return false;
        }
        // A seal on the holder's own copy adds no Loud writ; another monarch's first copy of a
        // personal writ does.
        let already = self.seals(self.holder(owner, c), c) > 0;
        // A crew banish removes the writ from the kingdom pool, so a kingdom or all-scope
        // writ it banished is gone from players' Crown screens too.
        let kingdom_writ = matches!(card.scope, Scope::Kingdom | Scope::All);
        let banished = match owner {
            Owner::Player(p) => self.players[p].banished.contains(&c) || (kingdom_writ && self.kingdom_banished.contains(&c)),
            Owner::Crew => self.kingdom_banished.contains(&c),
        };
        if banished || (self.solo() && card.multiplayer_only) {
            return false;
        }
        if self.all_held().any(|h| h != c && self.excludes(c, h)) {
            return false;
        }
        if card.has_tag(Tag::Loud) && !already && self.loud_held() >= self.rules.loud_cap {
            return false;
        }
        true
    }

    fn candidates(&self, owner: Owner, tier: Tier, on: &[CardIx], seen: &BTreeSet<CardIx>, waive: bool) -> Vec<CardIx> {
        (0..self.cards.len())
            .filter(|c| {
                let card = &self.cards[*c];
                card.tier == tier
                    && self.scope_fits(owner, card)
                    && !on.contains(c)
                    && !seen.contains(c)
                    && !on.iter().any(|o| self.excludes(*c, *o))
                    && self.offerable(owner, *c)
                    // Only a Crown's gate is ever waived: a gated Gem filling a bonus screen keeps its own.
                    && ((waive && card.tier == Tier::Crown) || self.gate_met(owner, card))
            })
            .collect()
    }

    fn any_crown_eligible(&self, owner: Owner, waive: bool) -> bool {
        !self.candidates(owner, Tier::Crown, &[], &BTreeSet::new(), waive).is_empty()
    }

    pub fn gate_met(&self, owner: Owner, card: &Card) -> bool {
        let Some(g) = &card.gate else { return true };
        g.any.iter().any(|cond| match cond {
            GateCond::Banner { banner, min, personal } => {
                let n = match (owner, personal) {
                    (Owner::Player(p), true) => self.personal_count(p, *banner),
                    (Owner::Player(p), false) => self.player_count(p, *banner),
                    (Owner::Crew, true) => self.max_personal(*banner),
                    (Owner::Crew, false) => self.kingdom_wide(*banner),
                };
                n >= *min
            }
            GateCond::Statue(d) => self.world.statues.contains(d),
            GateCond::HermitHoused => self.world.hermit_housed,
            GateCond::PortalDestroyed => self.world.portal_destroyed,
            GateCond::Season(v) => self.world.season.is_some_and(|s| v.contains(&s)),
            GateCond::Holds(id) => {
                let is = |c: &CardIx| self.cards[*c].id == *id;
                self.kingdom.iter().any(is) || self.present().into_iter().any(|p| self.hand(p).iter().any(is))
            }
        })
    }

    // ------------------------------------------------------------ actions

    fn screen_ix(&self, id: u32) -> Result<usize, ActError> {
        self.screens.iter().position(|s| s.id == id).ok_or(ActError::NoScreen)
    }

    fn rerolls_used(&self, owner: Owner) -> u32 {
        match owner {
            Owner::Player(p) => self.players[p].rerolls_used,
            Owner::Crew => self.crew_rerolls_used,
        }
    }

    fn free_rerolls(&self, owner: Owner) -> u32 {
        self.rules.free_rerolls
            + self
                .owner_rule_cards(owner)
                .iter()
                .map(|c| self.cards[*c].free_rerolls() * self.seals(self.holder(owner, *c), *c).max(1))
                .sum::<u32>()
    }

    /// What the next reroll on this owner's screens costs.
    pub fn reroll_price(&self, owner: Owner) -> Cost {
        let used = self.rerolls_used(owner);
        let free = self.free_rerolls(owner);
        if used < free {
            return Cost::default();
        }
        Cost { coins: self.rules.reroll_price(used - free) + self.step.reroll_surcharge(), gems: 0 }
    }

    /// Swaps one card (slot `k`) for a new one of the same slot kind.
    pub fn reroll(&mut self, id: u32, k: usize) -> Result<Cost, ActError> {
        let si = self.screen_ix(id)?;
        let mut s = self.screens[si].clone();
        if k >= s.offers.len() {
            return Err(ActError::BadIndex);
        }
        let cost = self.reroll_price(s.owner);
        let kind = if s.offers[k].kind == SlotKind::Fill { SlotKind::Pulled } else { s.offers[k].kind };
        let on: Vec<CardIx> = s.offers.iter().enumerate().filter(|(i, _)| *i != k).map(|(_, o)| o.card).collect();
        let Some(o) = self.draw_slot(&s, kind, &on) else { return Err(ActError::NoReplacement) };
        s.seen.insert(o.card);
        s.offers[k] = o;
        self.screens[si] = s;
        match self.screens[si].owner {
            Owner::Player(p) => self.players[p].rerolls_used += 1,
            Owner::Crew => self.crew_rerolls_used += 1,
        }
        Ok(cost)
    }

    /// Pays a gem to redraw the whole screen one tier up. Gem goes to Crown only if a Crown is
    /// eligible; otherwise the screen redraws at Gem with a Greedmark added.
    pub fn gamble(&mut self, id: u32) -> Result<Cost, ActError> {
        let si = self.screen_ix(id)?;
        let mut s = self.screens[si].clone();
        match s.tier {
            ScreenTier::Crown => return Err(ActError::NotAllowed("a Crown screen is already the top tier")),
            ScreenTier::Copper => s.tier = ScreenTier::Gem,
            ScreenTier::Gem => {
                if self.any_crown_eligible(s.owner, s.waive_gates) {
                    s.tier = ScreenTier::Crown;
                    s.greedmark = None;
                } else if s.greedmark.is_none() && !s.opening {
                    // Never a Greedmark on an opening screen (AUGMENTS §2.2).
                    s.greedmark = self.draw_greedmark(&s);
                    if let Some(g) = s.greedmark {
                        s.seen.insert(g);
                    }
                }
            }
        }
        // The old cards may come back only if nothing else is left; clear them from `seen`
        // so a thin pool does not empty the redrawn screen.
        let keep_seen: BTreeSet<CardIx> = s.greedmark.into_iter().collect();
        s.seen = keep_seen;
        self.fill_screen(&mut s);
        self.screens[si] = s;
        Ok(Cost { coins: 0, gems: self.rules.gamble_gems })
    }

    /// Pays a gem to remove slot `k`'s writ from the owner's pool for the reign; the slot is
    /// redrawn (or dropped if nothing is left).
    pub fn banish(&mut self, id: u32, k: usize) -> Result<Cost, ActError> {
        let si = self.screen_ix(id)?;
        let mut s = self.screens[si].clone();
        if k >= s.offers.len() {
            return Err(ActError::BadIndex);
        }
        let card = s.offers[k].card;
        if self.cards[card].seals.is_endless() {
            return Err(ActError::NotAllowed("a standing writ cannot be banished"));
        }
        match s.owner {
            Owner::Player(p) => {
                self.players[p].banished.insert(card);
            }
            Owner::Crew => {
                self.kingdom_banished.insert(card);
            }
        }
        let kind = if s.offers[k].kind == SlotKind::Fill { SlotKind::Pulled } else { s.offers[k].kind };
        let on: Vec<CardIx> = s.offers.iter().enumerate().filter(|(i, _)| *i != k).map(|(_, o)| o.card).collect();
        match self.draw_slot(&s, kind, &on) {
            Some(o) => {
                s.seen.insert(o.card);
                s.offers[k] = o;
            }
            None => {
                s.offers.remove(k);
            }
        }
        self.screens[si] = s;
        // A crew banish can also take the writ off players' open Crown screens.
        self.redraw_unofferable();
        Ok(Cost { coins: 0, gems: self.rules.banish_gems })
    }

    /// Closes a screen with no pick. Returns the coins it pays: the step's skip pay, or 0 for
    /// a screen with nothing on it (an empty pool is not a coin source).
    pub fn skip(&mut self, id: u32) -> Result<u32, ActError> {
        let si = self.screen_ix(id)?;
        let s = self.screens.remove(si);
        if s.offers.is_empty() && s.greedmark.is_none() {
            return Ok(0);
        }
        Ok(self.step.skip_coins())
    }

    /// Redraws every slot on an open screen whose writ is no longer offerable (taken by a pick,
    /// excluded by one, or banished from the kingdom pool). Returns (screen id, slot) pairs.
    fn redraw_unofferable(&mut self) -> Vec<(u32, usize)> {
        let mut redrawn = Vec::new();
        for i in 0..self.screens.len() {
            let mut s = self.screens[i].clone();
            let mut changed = false;
            for k in (0..s.offers.len()).rev() {
                if self.offerable(s.owner, s.offers[k].card) {
                    continue;
                }
                let kind = if s.offers[k].kind == SlotKind::Fill { SlotKind::Pulled } else { s.offers[k].kind };
                let on: Vec<CardIx> = s.offers.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, o)| o.card).collect();
                match self.draw_slot(&s, kind, &on) {
                    Some(o) => {
                        s.seen.insert(o.card);
                        s.offers[k] = o;
                    }
                    None => {
                        s.offers.remove(k);
                    }
                }
                redrawn.push((s.id, k));
                changed = true;
            }
            if let Some(g) = s.greedmark {
                if !self.offerable(s.owner, g) {
                    s.greedmark = self.draw_greedmark(&s);
                    if let Some(g) = s.greedmark {
                        s.seen.insert(g);
                    }
                    changed = true;
                }
            }
            if changed {
                self.screens[i] = s;
            }
        }
        redrawn
    }

    /// Takes a writ. It is kept for the reign; a sealed writ already held gains a seal.
    pub fn pick(&mut self, id: u32, choice: Choice) -> Result<PickResult, ActError> {
        let si = self.screen_ix(id)?;
        let s = &self.screens[si];
        let card = match choice {
            Choice::Offer(k) => s.offers.get(k).ok_or(ActError::BadIndex)?.card,
            Choice::Greedmark => s.greedmark.ok_or(ActError::BadIndex)?,
        };
        let owner = s.owner;
        let c = &self.cards[card];
        let to_kingdom = c.tier == Tier::Greedmark || owner == Owner::Crew || matches!(c.scope, Scope::Kingdom | Scope::All);
        let mut res = PickResult { card, to_kingdom, ..PickResult::default() };
        let (list, seals) = self.copies(self.holder(owner, card));
        let n = seals.entry(card).or_insert(0);
        *n += 1;
        res.seals = *n;
        if *n == 1 {
            list.push(card);
        }
        self.held_ever.insert(card);
        if self.cards[card].tier == Tier::Greedmark {
            self.greedmarks_island.insert(card);
        }
        self.screens.remove(si);

        // Other open screens: any card no longer offerable (taken, or now excluded) is redrawn.
        res.redrawn = self.redraw_unofferable();

        // The writ's draft-side effects.
        let effects = self.cards[card].effects.clone();
        for e in effects {
            match e {
                Effect::Director(d) => res.director.push(d),
                Effect::OnEvent(o) => {
                    if let Action::OpenScreen { who, waive_gates, .. } = o.action {
                        if o.event == Event::Picked {
                            res.opened.extend(self.open_bonus(who, owner, waive_gates));
                        } else {
                            self.pending.push(Pending { event: o.event, condition: o.condition, who, waive_gates, owner });
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{Banner, FieldOp, FieldTable, FieldValue, FieldWrite, Gate, Seals, SetKind};

    fn mk(id: &str, tier: Tier, scope: Scope, banners: &[Banner]) -> Card {
        Card {
            id: id.into(),
            number: 1,
            name: id.into(),
            tier,
            scope,
            banners: banners.to_vec(),
            tags: vec![],
            text: "t".into(),
            set: SetKind::Launch,
            power_weight: tier.default_weight(),
            threat_tags: vec![],
            gate: None,
            excludes: vec![],
            exclusive_group: None,
            multiplayer_only: false,
            solo: None,
            seals: Seals::Unique,
            effects: vec![],
        }
    }

    /// A writ with one capped write and the given seals.
    #[allow(clippy::too_many_arguments)]
    fn mk_capped(id: &str, scope: Scope, banner: Banner, class: &str, field: &str, op: FieldOp, value: f64, cap: &str, seals: Seals) -> Card {
        let mut c = mk(id, Tier::Copper, scope, &[banner]);
        c.seals = seals;
        c.effects = vec![Effect::Field(FieldWrite {
            op,
            class: class.into(),
            field: field.into(),
            value: FieldValue::Num(value),
            cap: Some(cap.into()),
            min: None,
            max: None,
            per_player_over: None,
            per_player_add: None,
            prefab: vec![],
            reapply: vec![],
            uncapped: false,
        })];
        c
    }

    /// Opens drafts until `owner`'s screen shows `want`, takes it there and skips the rest.
    fn take(r: &mut Reign, owner: Owner, want: &str) -> PickResult {
        let w = r.index_of(want).unwrap();
        for _ in 0..80 {
            let ids = r.open_draft();
            let mut res = None;
            for id in ids {
                let s = r.screen(id).unwrap().clone();
                match s.offers.iter().position(|o| o.card == w) {
                    Some(k) if s.owner == owner && res.is_none() => res = Some(r.pick(id, Choice::Offer(k)).unwrap()),
                    _ => {
                        r.skip(id).unwrap();
                    }
                }
            }
            if let Some(x) = res {
                return x;
            }
        }
        panic!("{want} never offered to {owner:?}");
    }

    /// Plays every open screen: takes the first card, else skips. Returns (screens, empty).
    fn play_all(r: &mut Reign) -> (usize, usize) {
        let (mut screens, mut empty) = (0, 0);
        while let Some(s) = r.screens().first().cloned() {
            screens += 1;
            if s.offers.is_empty() {
                empty += 1;
                r.skip(s.id).unwrap();
            } else {
                r.pick(s.id, Choice::Offer(0)).unwrap();
            }
        }
        (screens, empty)
    }

    fn launch() -> Vec<Card> {
        crate::pack::load_dir(&crate::default_cards_dir(), &FieldTable::builtin()).unwrap().cards
    }

    fn ids(r: &Reign, s: &Screen) -> Vec<String> {
        s.offers.iter().map(|o| r.card(o.card).id.clone()).collect()
    }

    /// A pool with plenty of everything: 6 kingdom and 6 personal per tier, two banners.
    fn wide_pool() -> Vec<Card> {
        let mut v = Vec::new();
        for t in [Tier::Copper, Tier::Gem] {
            for i in 0..6 {
                let b = if i % 2 == 0 { Banner::Yew } else { Banner::Camp };
                v.push(mk(&format!("k_{}_{i}", t.name()), t, Scope::Kingdom, &[b]));
                v.push(mk(&format!("p_{}_{i}", t.name()), t, Scope::Personal, &[Banner::Saddle]));
            }
        }
        v
    }

    #[test]
    fn same_seed_same_offers() {
        let run = |seed| {
            let mut r = Reign::new(launch(), 3, Step::Dusk, seed, Rules::default());
            let mut out = Vec::new();
            for _ in 0..2 {
                r.start_island();
                for _ in 0..5 {
                    for id in r.open_draft() {
                        let s = r.screen(id).unwrap().clone();
                        out.push(ids(&r, &s));
                        if !s.offers.is_empty() {
                            r.pick(id, Choice::Offer(0)).unwrap();
                        } else {
                            r.skip(id).unwrap();
                        }
                    }
                }
            }
            (out, r.rng_state())
        };
        assert_eq!(run(42), run(42));
        assert_ne!(run(42).0, run(43).0);
    }

    #[test]
    fn island_one_opening_is_plain_copper() {
        for seed in 0..50 {
            let mut r = Reign::new(launch(), 2, Step::Blackwater, seed, Rules::default());
            r.start_island();
            for id in r.open_draft() {
                let s = r.screen(id).unwrap();
                assert_eq!(s.tier, ScreenTier::Copper);
                assert!(s.opening && s.greedmark.is_none());
            }
        }
    }

    #[test]
    fn gem_or_better_within_three_drafts_each_island() {
        for seed in 0..200 {
            let mut r = Reign::new(wide_pool(), 1, Step::LastLight, seed, Rules::default());
            for _ in 0..3 {
                r.start_island();
                let mut found = false;
                for _ in 0..3 {
                    for id in r.open_draft() {
                        if r.screen(id).unwrap().tier != ScreenTier::Copper {
                            found = true;
                        }
                        r.skip(id).unwrap();
                    }
                }
                assert!(found, "seed {seed} island {}", r.island());
                for _ in 0..3 {
                    for id in r.open_draft() {
                        r.skip(id).unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn pity_grows_on_copper_and_not_at_last_light() {
        let mut r = Reign::new(wide_pool(), 1, Step::Dusk, 1, Rules::default());
        r.start_island();
        let _ = r.open_draft(); // opening, forced Copper on island 1
        assert_eq!(r.copper_streak(), 1);
        let base = rules::gem_chance(1, false);
        assert!((r.gem_chance_now() - (base + 0.10)).abs() < 1e-9);
        r.copper_streak = 4;
        assert!((r.gem_chance_now() - (base + 0.40)).abs() < 1e-9);
        r.copper_streak = 20;
        assert_eq!(r.gem_chance_now(), 1.0);
        let mut l = Reign::new(wide_pool(), 1, Step::LastLight, 1, Rules::default());
        l.start_island();
        let _ = l.open_draft();
        l.copper_streak = 5;
        assert_eq!(l.gem_chance_now(), base);
        // A Gem draft resets the streak.
        let mut g = Reign::new(wide_pool(), 1, Step::Dusk, 1, Rules::default());
        g.start_island();
        g.seq = 0; // C G R R
        let _ = g.open_draft();
        let _ = g.open_draft();
        assert_eq!(g.copper_streak(), 0);
    }

    #[test]
    fn pity_resets_on_landing() {
        let mut r = Reign::new(wide_pool(), 1, Step::Dusk, 1, Rules::default());
        r.start_island();
        r.copper_streak = 3;
        r.start_island();
        assert_eq!(r.copper_streak(), 0, "pity never carries across islands");
        assert!((r.gem_chance_now() - rules::gem_chance(2, true)).abs() < 1e-9);
    }

    #[test]
    fn screens_never_show_held_or_duplicate_writs() {
        for seed in 0..40 {
            let mut r = Reign::new(launch(), 4, Step::Gloam, seed, Rules::default());
            for _ in 0..3 {
                r.start_island();
                for _ in 0..7 {
                    let _ = r.dawn(true);
                    let _ = r.open_draft();
                    while let Some(s) = r.screens().first().cloned() {
                        let mut seen = BTreeSet::new();
                        for o in &s.offers {
                            assert!(seen.insert(o.card), "duplicate on a screen");
                            let c = r.card(o.card);
                            assert!(!r.held(o.card) || !c.seals.is_unique(), "held unique writ offered");
                            if !c.seals.is_unique() {
                                assert!(r.seal_live(r.holder(s.owner, o.card), o.card), "dead seal offered");
                            }
                        }
                        if let Some(g) = s.greedmark {
                            assert!(!seen.contains(&g));
                        }
                        let _ = r.reroll(s.id, 0);
                        if s.offers.is_empty() {
                            r.skip(s.id).unwrap();
                        } else {
                            r.pick(s.id, Choice::Offer(0)).unwrap();
                        }
                    }
                }
            }
            // Each holder lists a writ once (seals count the repeats); a unique writ has one
            // holder in the whole crew, a sealed one may have one copy per player.
            let mut all: Vec<CardIx> = r.kingdom().to_vec();
            for p in 0..r.players() {
                let mut h = r.hand(p).to_vec();
                h.sort();
                h.dedup();
                assert_eq!(h.len(), r.hand(p).len(), "a writ listed twice in one hand");
                all.extend_from_slice(r.hand(p));
            }
            let mut unique: Vec<CardIx> = all.into_iter().filter(|c| r.card(*c).seals.is_unique()).collect();
            let n = unique.len();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), n, "a unique writ held twice");
        }
    }

    #[test]
    fn thin_pools_fall_back_then_shrink() {
        // Only one personal Copper and one personal Gem exist.
        let cards = vec![
            mk("pc", Tier::Copper, Scope::Personal, &[Banner::Saddle]),
            mk("pg", Tier::Gem, Scope::Personal, &[Banner::Saddle]),
            mk("kc", Tier::Copper, Scope::Kingdom, &[Banner::Yew]),
        ];
        let mut r = Reign::new(cards, 1, Step::Dusk, 3, Rules::default());
        r.start_island();
        let ids = r.open_draft();
        let s = r.screen(ids[0]).unwrap();
        assert_eq!(s.offers.len(), 2);
        assert_eq!(s.short(), 1);
        assert_eq!(s.fills(), 1, "the Gem came in as a fill on a Copper screen");
        r.pick(ids[0], Choice::Offer(0)).unwrap();
        r.pick(ids[1], Choice::Offer(0)).unwrap();
        let ids = r.open_draft();
        assert_eq!(r.screen(ids[0]).unwrap().offers.len(), 1);
        assert!(r.screen(ids[1]).unwrap().offers.is_empty(), "crew pool used up: an empty screen, no panic");
        assert_eq!(r.skip(ids[1]).unwrap(), 0, "skipping an empty screen pays nothing");
        assert_eq!(r.skip(ids[0]).unwrap(), 3);
    }

    #[test]
    fn writs_are_kept_for_the_reign() {
        let mut cards: Vec<Card> = (0..12).map(|i| mk(&format!("p{i}"), Tier::Copper, Scope::Personal, &[Banner::Saddle])).collect();
        cards.push(mk("k", Tier::Copper, Scope::Kingdom, &[Banner::Yew]));
        let mut r = Reign::new(cards, 1, Step::Dusk, 5, Rules::default());
        r.start_island();
        let mut taken = Vec::new();
        for _ in 0..10 {
            let id = r.open_draft()[0];
            let res = r.pick(id, Choice::Offer(0)).unwrap();
            assert_eq!(res.seals, 1);
            taken.push(res.card);
        }
        assert_eq!(r.hand(0), &taken[..], "no hand cap: every writ stays, in pick order");
        assert_eq!(r.personal_count(0, Banner::Saddle), 10);
        assert_eq!(r.personal_weight(0), 30 + 8, "ten Coppers plus the Full Saddle threshold");
        let id = r.open_draft()[0];
        assert!(r.screen(id).unwrap().offers.iter().all(|o| !taken.contains(&o.card)), "a unique writ never returns");
    }

    #[test]
    fn capped_seals_stack_then_leave_the_pool() {
        let mut cards = wide_pool();
        cards.push(mk_capped("rein", Scope::Personal, Banner::Saddle, "Steed", "rearingCooldown", FieldOp::Mul, 0.5, "steed_rearing_cooldown", Seals::Max(2)));
        let mut r = Reign::new(cards, 1, Step::Dusk, 3, Rules::default());
        r.start_island();
        let me = Owner::Player(0);
        assert_eq!(take(&mut r, me, "rein").seals, 1);
        let rein = r.index_of("rein").unwrap();
        assert_eq!(r.next_seal(me, rein), 2);
        assert_eq!(take(&mut r, me, "rein").seals, 2);
        assert_eq!(r.hand(0).iter().filter(|c| **c == rein).count(), 1, "one copy, two seals");
        let saddle_writs = r.hand(0).iter().filter(|c| r.card(**c).has_banner(Banner::Saddle)).count() as u32;
        assert_eq!(r.personal_count(0, Banner::Saddle), saddle_writs, "Banner counts distinct writs, not seals");
        assert_eq!(r.held_weight(me, rein), 6, "each capped seal carries the full weight");
        assert!(!r.seal_live(me, rein), "at its last seal");
        for _ in 0..30 {
            for id in r.open_draft() {
                assert!(r.screen(id).unwrap().offers.iter().all(|o| o.card != rein));
                r.skip(id).unwrap();
            }
        }
    }

    #[test]
    fn a_seal_that_adds_nothing_is_never_offered() {
        // Two writs on one floor group (0.25). Once their product reaches the floor, neither's
        // next seal adds anything.
        let mut cards = wide_pool();
        cards.push(mk_capped("a", Scope::Personal, Banner::Saddle, "Steed", "rearingCooldown", FieldOp::Mul, 0.5, "steed_rearing_cooldown", Seals::Max(2)));
        cards.push(mk_capped("b", Scope::Personal, Banner::Saddle, "Steed", "rearingCooldown", FieldOp::Mul, 0.6, "steed_rearing_cooldown", Seals::Max(3)));
        let mut r = Reign::new(cards, 1, Step::Dusk, 9, Rules::default());
        r.start_island();
        let me = Owner::Player(0);
        let (a, b) = (r.index_of("a").unwrap(), r.index_of("b").unwrap());
        take(&mut r, me, "a");
        assert!(r.seal_live(me, a) && r.seal_live(me, b));
        take(&mut r, me, "b");
        // 0.5 × 0.6 = 0.30: some room left, so both still add something.
        assert!(r.seal_live(me, a) && r.seal_live(me, b));
        take(&mut r, me, "a");
        // 0.25 × 0.6 = 0.15, clipped at 0.25: the group is full.
        assert!(!r.seal_live(me, a) && !r.seal_live(me, b));
        // A player's groups are their own: a second monarch starts empty.
        let mut cards = wide_pool();
        cards.push(mk_capped("a", Scope::Personal, Banner::Saddle, "Steed", "rearingCooldown", FieldOp::Mul, 0.5, "steed_rearing_cooldown", Seals::Max(2)));
        let mut r = Reign::new(cards, 2, Step::Dusk, 9, Rules::default());
        r.start_island();
        take(&mut r, Owner::Player(0), "a");
        take(&mut r, Owner::Player(0), "a");
        let a = r.index_of("a").unwrap();
        assert!(!r.seal_live(Owner::Player(0), a));
        assert!(r.seal_live(Owner::Player(1), a), "seals are per holder: player 1 may still draw it");
        assert_eq!(take(&mut r, Owner::Player(1), "a").seals, 1);
    }

    #[test]
    fn an_all_scope_seal_counts_each_players_own_writs() {
        // Smooth Roads' shape: an all-scope writ, held by the kingdom, on a steed group that each
        // player's personal writs also fill. Its seal is dead only when every player is full.
        let build = |players: usize| {
            let mut cards = wide_pool();
            cards.push(mk_capped("rein", Scope::Personal, Banner::Saddle, "Steed", "rearingCooldown", FieldOp::Mul, 0.5, "steed_rearing_cooldown", Seals::Max(2)));
            cards.push(mk_capped("road", Scope::All, Banner::Saddle, "Steed", "rearingCooldown", FieldOp::Mul, 0.8, "steed_rearing_cooldown", Seals::Max(3)));
            let mut r = Reign::new(cards, players, Step::Dusk, 3, Rules::default());
            let rein = r.index_of("rein").unwrap();
            r.players[0].hand = vec![rein];
            r.players[0].seals = [(rein, 2)].into_iter().collect();
            r
        };
        let r = build(1);
        let road = r.index_of("road").unwrap();
        assert!(!r.seal_live(Owner::Crew, road), "the only monarch's group is full (0.5^2 = 0.25)");
        assert!(!r.offerable(Owner::Crew, road));
        let r = build(2);
        assert!(r.seal_live(Owner::Crew, road), "player 1 still has room");
    }

    #[test]
    fn a_loud_personal_writ_counts_each_monarchs_copy() {
        let mut cards = wide_pool();
        let mut horn = mk("horn", Tier::Copper, Scope::Personal, &[Banner::Saddle]);
        horn.tags = vec![Tag::Loud];
        horn.seals = Seals::Max(2);
        cards.push(horn);
        let mut r = Reign::new(cards, 2, Step::Dusk, 3, Rules { loud_cap: 1, ..Rules::default() });
        let h = r.index_of("horn").unwrap();
        r.players[0].hand = vec![h];
        r.players[0].seals = [(h, 1)].into_iter().collect();
        assert!(r.offerable(Owner::Player(0), h), "a second seal adds no Loud writ");
        assert!(!r.offerable(Owner::Player(1), h), "a second monarch's copy is a second Loud writ");
    }

    #[test]
    fn standing_seals_spill_into_might_and_never_stop() {
        let fade = 0.5;
        let mut cards = wide_pool();
        cards.push(mk_capped("quiver", Scope::Kingdom, Banner::Yew, "Archer", "walkSpeed", FieldOp::Mul, 1.2, "archer_walk_speed", Seals::Endless { fade }));
        let mut r = Reign::new(cards, 1, Step::Dusk, 4, Rules::default());
        r.start_island();
        let q = r.index_of("quiver").unwrap();
        for k in 1..=12 {
            assert_eq!(take(&mut r, Owner::Crew, "quiver").seals, k);
            assert!(r.seal_live(Owner::Crew, q), "a standing writ is live at seal {k}");
            // Every seal is one printed effect: the field part plus the spill.
            let total = r.realized(Owner::Crew, q) + r.spill(Owner::Crew, q);
            assert!((total - k as f64).abs() < 1e-9, "seal {k}: {total}");
        }
        // Weight: the full 3 on every seal, so the bill grows with the effect.
        let c = r.card(q);
        assert_eq!((1..=5).map(|k| c.seals.seal_weight(3, k)).collect::<Vec<_>>(), vec![3, 3, 3, 3, 3]);
        assert_eq!(r.held_weight(Owner::Crew, q), 36);
        // The field climbs toward 1 / (1 - fade) = 2 printed effects (1.2^2 = 1.44, under 1.6);
        // the other 10 spill: Yew Might 10 x 3 = 30, five ranks of 6.
        let st = c.seals.strength(12);
        assert!(st < 2.0 && st > 1.99, "{st}");
        assert!((r.realized(Owner::Crew, q) - st).abs() < 1e-9, "the group has room: no clip");
        let might = r.might(Owner::Crew, Banner::Yew);
        assert!((might - (12.0 - st) * 3.0).abs() < 1e-9, "{might}");
        assert_eq!(r.rank(Owner::Crew, Banner::Yew), 5);
        assert_eq!(r.might(Owner::Crew, Banner::Camp), 0.0);
    }

    #[test]
    fn a_full_group_spills_and_keeps_a_standing_writ_offerable() {
        // A standing writ alone fits its group, but a sealed writ fills the group: its seals
        // still count in full, the clipped part as Might.
        let mut cards = wide_pool();
        cards.push(mk_capped("quiver", Scope::Kingdom, Banner::Yew, "Archer", "walkSpeed", FieldOp::Mul, 1.2, "archer_walk_speed", Seals::Endless { fade: 0.6 }));
        cards.push(mk_capped("boots", Scope::Kingdom, Banner::Camp, "Archer", "walkSpeed", FieldOp::Mul, 1.25, "archer_walk_speed", Seals::Max(2)));
        let mut r = Reign::new(cards, 1, Step::Dusk, 4, Rules::default());
        let (q, b) = (r.index_of("quiver").unwrap(), r.index_of("boots").unwrap());
        r.kingdom = vec![q, b];
        r.kingdom_seals = [(q, 6), (b, 2)].into_iter().collect();
        // 1.2^strength(6) x 1.25^2 = 1.2^2.38 x 1.5625 = 2.42, clipped at 1.6.
        assert!(r.seal_live(Owner::Crew, q) && r.offerable(Owner::Crew, q), "a full group never takes a standing writ off");
        let (rq, rb) = (r.realized(Owner::Crew, q), r.realized(Owner::Crew, b));
        assert!(rq < r.card(q).seals.strength(6) && rb < 2.0, "both clipped: {rq} {rb}");
        let total = rq + rb + r.spill(Owner::Crew, q) + r.spill(Owner::Crew, b);
        assert!((total - 8.0).abs() < 1e-9, "every seal is one printed effect: {total}");
        // The clipped field share is the group's bound: ln 1.6 of ln 2.42.
        let field = rq * 1.2f64.ln() + rb * 1.25f64.ln();
        assert!((field - 1.6f64.ln()).abs() < 1e-9, "{field}");
        assert!(r.might(Owner::Crew, Banner::Camp) > 0.0, "the sealed writ's clipped part spills to its own Banner");
    }

    #[test]
    fn an_uncapped_write_is_never_counted_as_spill() {
        // A writ with one capped and one uncapped write: only the capped half can be clipped.
        let mut cards = wide_pool();
        let mut boots = mk_capped("boots", Scope::Kingdom, Banner::Camp, "Archer", "walkSpeed", FieldOp::Mul, 1.25, "archer_walk_speed", Seals::Max(3));
        let Effect::Field(w) = boots.effects[0].clone() else { panic!("a field write") };
        boots.effects.push(Effect::Field(FieldWrite { field: "runSpeed".into(), cap: None, ..w }));
        cards.push(boots);
        let mut r = Reign::new(cards, 1, Step::Dusk, 4, Rules::default());
        let b = r.index_of("boots").unwrap();
        r.kingdom = vec![b];
        r.kingdom_seals = [(b, 3)].into_iter().collect();
        // 1.25^3 = 1.95, clipped at 1.6: the capped write passes ln 1.6 / ln 1.95.
        let ratio = 1.6f64.ln() / 1.25f64.powi(3).ln();
        let want = 3.0 * (ratio + 1.0) / 2.0;
        assert!((r.realized(Owner::Crew, b) - want).abs() < 1e-9, "{} vs {want}", r.realized(Owner::Crew, b));
        assert!((r.spill(Owner::Crew, b) - 3.0 * (1.0 - ratio) / 2.0).abs() < 1e-9);
    }

    #[test]
    fn standing_writs_keep_a_tiny_pool_full_for_hundreds_of_drafts() {
        // Three standing writs per screen class and nothing else: every screen of 300 drafts at
        // 1-4 players still shows three cards.
        for players in 1..=4 {
            let mut cards = Vec::new();
            for i in 0..3 {
                cards.push(mk_capped(&format!("p{i}"), Scope::Personal, Banner::Saddle, "Steed", "wellFedDuration", FieldOp::Mul, 1.2, "steed_well_fed", Seals::Endless { fade: 0.6 }));
                cards.push(mk_capped(&format!("k{i}"), Scope::Kingdom, Banner::Camp, "Beggar", "walkSpeed", FieldOp::Mul, 1.05, "beggar_walk_speed", Seals::Endless { fade: 0.6 }));
            }
            let mut r = Reign::new(cards, players, Step::Dusk, 11, Rules::default());
            for _ in 0..50 {
                r.start_island();
                for _ in 0..6 {
                    for id in r.open_draft() {
                        let s = r.screen(id).unwrap();
                        assert_eq!(s.offers.len(), 3, "players {players} island {}", r.island());
                    }
                    play_all(&mut r);
                }
            }
            assert!(r.kingdom_seals_total() >= 300);
        }
    }

    #[test]
    fn launch_pack_screens_never_run_dry() {
        for players in 1..=4 {
            for seed in 0..4 {
                let mut r = Reign::new(launch(), players, Step::Dusk, seed, Rules { set: Some(SetKind::Launch), ..Rules::default() });
                let mut last = r.p_card();
                for _ in 0..15 {
                    r.start_island();
                    for _ in 0..7 {
                        r.dawn(seed % 2 == 0);
                        r.open_draft();
                        let (n, empty) = play_all(&mut r);
                        assert!(n > players);
                        assert_eq!(empty, 0, "players {players} seed {seed} island {}", r.island());
                    }
                    // The power measure (threat side) rises on every island, the last included.
                    assert!(r.p_card() > last, "P_card flat on island {}: {} -> {}", r.island(), last, r.p_card());
                    last = r.p_card();
                }
                assert!(r.p_card() > 400.0, "{}", r.p_card());
            }
        }
    }

    #[test]
    fn standing_writs_cannot_be_banished() {
        let mut cards = Vec::new();
        for i in 0..4 {
            cards.push(mk_capped(&format!("p{i}"), Scope::Personal, Banner::Saddle, "Steed", "wellFedDuration", FieldOp::Mul, 1.2, "steed_well_fed", Seals::Endless { fade: 0.6 }));
        }
        let mut r = Reign::new(cards, 1, Step::Dusk, 2, Rules::default());
        r.start_island();
        let id = r.open_draft()[0];
        assert!(matches!(r.banish(id, 0), Err(ActError::NotAllowed(_))));
    }

    #[test]
    fn greedmarks_repeat_once_per_island() {
        // Gilded Bait pays coins, so it never leaves the pool for want of a Crown (Q23).
        let mut r = Reign::new(launch(), 1, Step::Blackwater, 21, Rules::default());
        let wager = r.index_of("gilded_bait").unwrap();
        let mut taken_per_island = Vec::new();
        for _ in 0..12 {
            r.start_island();
            let mut n = 0;
            for _ in 0..8 {
                r.dawn(true);
                r.open_draft();
                while let Some(s) = r.screens().first().cloned() {
                    if s.greedmark == Some(wager) {
                        r.pick(s.id, Choice::Greedmark).unwrap();
                        n += 1;
                    } else if s.offers.is_empty() {
                        r.skip(s.id).unwrap();
                    } else {
                        r.pick(s.id, Choice::Offer(0)).unwrap();
                    }
                    if n > 0 {
                        assert!(r.screens().iter().all(|o| o.greedmark != Some(wager)), "taken once this island");
                    }
                }
            }
            taken_per_island.push(n);
        }
        assert!(taken_per_island.iter().all(|n| *n <= 1));
        assert!(taken_per_island.iter().filter(|n| **n == 1).count() >= 2, "{taken_per_island:?}");
        assert!(r.seals(Owner::Crew, wager) >= 2, "taken again on a later island");
    }

    #[test]
    fn crown_paying_greedmarks_leave_once_no_crown_is_eligible() {
        // AUGMENTS §7 Q23: with every Crown held, a Greedmark whose price buys a Crown screen
        // would trade a Surge for an ordinary pick, so it is not offered; coin Greedmarks stay.
        let mut r = Reign::new(launch(), 2, Step::Dusk, 3, Rules::default());
        let crowns: Vec<CardIx> = (0..r.cards.len()).filter(|c| r.cards[*c].tier == Tier::Crown).collect();
        let (toll, ledger, wager, bait) =
            (r.index_of("many_crowned_toll").unwrap(), r.index_of("greeds_ledger").unwrap(), r.index_of("greeds_wager").unwrap(), r.index_of("gilded_bait").unwrap());
        for g in [toll, ledger, wager, bait] {
            assert!(r.offerable(Owner::Player(0), g) && r.offerable(Owner::Crew, g));
        }
        // Hold every kingdom and all-scope Crown: crew Crown screens are spent, players' still
        // have Royal Stable (personal).
        for c in &crowns {
            if r.cards[*c].scope != Scope::Personal {
                r.kingdom.push(*c);
                r.kingdom_seals.insert(*c, 1);
                r.held_ever.insert(*c);
            }
        }
        assert!(!r.offerable(Owner::Crew, wager), "Wager pays a crew Crown screen: none left");
        assert!(!r.offerable(Owner::Crew, ledger), "on the crew screen Ledger's picker is the crew: no Crown left for it");
        // A personal Crown (Strongbox since pass 2) keeps players' Crown screens open.
        let personal = crowns.iter().any(|c| r.cards[*c].scope == Scope::Personal && r.cards[*c].set == crate::card::SetKind::Launch);
        assert_eq!(r.offerable(Owner::Player(0), ledger), personal, "a player's Ledger can still show a personal Crown");
        assert_eq!(r.offerable(Owner::Player(0), toll), personal, "Toll opens players' screens while a personal Crown is free");
        for c in &crowns {
            r.held_ever.insert(*c);
        }
        for o in [Owner::Player(0), Owner::Crew] {
            assert!(!r.offerable(o, toll) && !r.offerable(o, wager));
            assert!(r.offerable(o, bait), "coin Greedmarks keep repeating");
        }
        assert!(!r.offerable(Owner::Player(0), ledger));
    }

    #[test]
    fn free_rerolls_grow_with_seals() {
        let mut cards = wide_pool();
        let mut bones = mk("bones", Tier::Copper, Scope::Personal, &[]);
        bones.tags = vec![Tag::Meta];
        bones.seals = Seals::Max(2);
        bones.effects = vec![Effect::DraftRule { free_rerolls: 1, screen_size: None }];
        cards.push(bones);
        let mut r = Reign::new(cards, 1, Step::Dusk, 8, Rules::default());
        r.start_island();
        let me = Owner::Player(0);
        assert_eq!(r.free_rerolls(me), 1);
        take(&mut r, me, "bones");
        assert_eq!(r.free_rerolls(me), 2);
        take(&mut r, me, "bones");
        assert_eq!(r.free_rerolls(me), 3);
    }

    #[test]
    fn exclusions_and_groups() {
        let mut a = mk("a", Tier::Copper, Scope::Kingdom, &[Banner::Yew]);
        a.excludes = vec!["b".into()];
        let b = mk("b", Tier::Copper, Scope::Kingdom, &[Banner::Yew]);
        let mut c = mk("c", Tier::Copper, Scope::Kingdom, &[Banner::Camp]);
        c.exclusive_group = Some("g".into());
        let mut d = mk("d", Tier::Copper, Scope::Kingdom, &[Banner::Camp]);
        d.exclusive_group = Some("g".into());
        let e = mk("e", Tier::Copper, Scope::Kingdom, &[Banner::Sheaf]);
        let mut r = Reign::new(vec![a, b, c, d, e], 1, Step::Dusk, 9, Rules::default());
        let (ia, ib, ic, id_) = (0, 1, 2, 3);
        r.start_island();
        for seed in 0..100 {
            r.rng = Rng::new(seed);
            let sid = r.open_draft()[1];
            let s = r.screen(sid).unwrap().clone();
            let on: Vec<CardIx> = s.offers.iter().map(|o| o.card).collect();
            assert!(!(on.contains(&ia) && on.contains(&ib)), "excluded pair on one screen");
            assert!(!(on.contains(&ic) && on.contains(&id_)), "same exclusive group on one screen");
            r.screens.clear();
        }
        r.kingdom.push(ia);
        r.held_ever.insert(ia);
        r.kingdom.push(ic);
        r.held_ever.insert(ic);
        for _ in 0..20 {
            let sid = r.open_draft()[1];
            let s = r.screen(sid).unwrap().clone();
            assert!(s.offers.iter().all(|o| o.card != ib && o.card != id_));
            r.screens.clear();
        }
    }

    /// Poorhouse's gate (COINFALL-PASS-2 row 144): nobody carries riders and Camp is low, so no
    /// screen offers it, not even a bonus Crown screen that waives the Crowns' gates.
    #[test]
    fn a_held_writ_opens_a_gate() {
        let mut gem = mk("poor", Tier::Gem, Scope::Kingdom, &[Banner::Camp]);
        gem.gate = Some(Gate::parse("holds:rag or camp>=3").unwrap());
        let cards = vec![gem, mk("rag", Tier::Copper, Scope::Personal, &[Banner::Camp]), mk("g", Tier::Gem, Scope::Kingdom, &[Banner::Yew])];
        let mut r = Reign::new(cards, 3, Step::Dusk, 1, Rules::default());
        let offered = |r: &Reign, waive: bool| r.candidates(Owner::Crew, Tier::Gem, &[], &BTreeSet::new(), waive);
        assert_eq!((offered(&r, false), offered(&r, true)), (vec![2], vec![2]));
        r.grant(Owner::Player(2), 1).unwrap();
        assert_eq!(offered(&r, false), vec![0, 2], "any monarch's hand opens the crew's screen");
        r.unseat(2);
        assert_eq!(offered(&r, false), vec![2], "the holder left with it");
        assert!(Gate::parse("holds:").is_err() && Gate::parse("holds:A b").is_err());
    }

    #[test]
    fn crown_gates_and_waivers() {
        let mut crown = mk("cr", Tier::Crown, Scope::Kingdom, &[Banner::Yew]);
        crown.gate = Some(Gate::parse("yew>=3 or statue:archer").unwrap());
        let mut cards = vec![crown];
        for i in 0..4 {
            cards.push(mk(&format!("y{i}"), Tier::Copper, Scope::Kingdom, &[Banner::Yew]));
        }
        let mut r = Reign::new(cards, 1, Step::Dusk, 1, Rules::default());
        let cr = 0;
        assert!(!r.any_crown_eligible(Owner::Crew, false));
        assert!(r.any_crown_eligible(Owner::Crew, true));
        r.world.statues.insert(Deity::Archer);
        assert!(r.any_crown_eligible(Owner::Crew, false));
        r.world.statues.clear();
        for i in 1..=3 {
            r.kingdom.push(i);
            r.held_ever.insert(i);
        }
        assert!(r.gate_met(Owner::Crew, r.card(cr)));
        assert!(r.gate_met(Owner::Player(0), r.card(cr)), "a player's count includes kingdom writs");
        // Kingdom-wide count uses the top single player's personal writs, not their sum.
        let mut p = Reign::new(
            vec![
                mk("s1", Tier::Copper, Scope::Personal, &[Banner::Saddle]),
                mk("s2", Tier::Copper, Scope::Personal, &[Banner::Saddle]),
                mk("s3", Tier::Copper, Scope::Personal, &[Banner::Saddle]),
                mk("s4", Tier::Copper, Scope::Personal, &[Banner::Saddle]),
            ],
            2,
            Step::Dusk,
            1,
            Rules::default(),
        );
        p.players[0].hand = vec![0, 1];
        p.players[1].hand = vec![2, 3];
        assert_eq!(p.kingdom_wide(Banner::Saddle), 2);
        assert_eq!(p.threshold(p.kingdom_wide(Banner::Saddle)), Threshold::None);
    }

    #[test]
    fn crown_screen_fills_with_gems_and_redraws_on_confirm() {
        let mut cards = vec![mk("crown", Tier::Crown, Scope::Kingdom, &[Banner::Yew])];
        for i in 0..6 {
            cards.push(mk(&format!("g{i}"), Tier::Gem, Scope::Kingdom, &[Banner::Camp]));
            cards.push(mk(&format!("pg{i}"), Tier::Gem, Scope::Personal, &[Banner::Saddle]));
        }
        let mut r = Reign::new(cards, 2, Step::Dusk, 11, Rules::default());
        r.start_island();
        let a = r.open_bonus(Who::Everyone, Owner::Crew, true);
        assert_eq!(a.len(), 2);
        let s0 = r.screen(a[0]).unwrap().clone();
        let s1 = r.screen(a[1]).unwrap().clone();
        assert_eq!(s0.offers.len(), 3);
        assert_eq!(s0.fills(), 2, "one Crown plus two Gem fills");
        let k = s0.offers.iter().position(|o| o.card == 0).unwrap();
        assert!(s1.offers.iter().any(|o| o.card == 0), "both players see the one Crown");
        let res = r.pick(a[0], Choice::Offer(k)).unwrap();
        assert!(res.to_kingdom, "a kingdom Crown on a personal screen joins the kingdom");
        assert_eq!(res.redrawn.len(), 1);
        let s1 = r.screen(a[1]).unwrap();
        assert!(s1.offers.iter().all(|o| o.card != 0), "the other screen's copy was redrawn");
        assert_eq!(s1.offers.len(), 3);
    }

    #[test]
    fn reroll_prices_and_reset() {
        let mut r = Reign::new(wide_pool(), 1, Step::Dusk, 2, Rules::default());
        r.start_island();
        let id = r.open_draft()[0];
        let costs: Vec<u32> = (0..5).map(|_| r.reroll(id, 0).unwrap().coins).collect();
        assert_eq!(costs, vec![0, 2, 3, 5, 7]);
    }

    #[test]
    fn reroll_never_reshows_and_runs_out() {
        let mut r = Reign::new(wide_pool(), 1, Step::Blackwater, 2, Rules::default());
        r.start_island();
        let id = r.open_draft()[0];
        let mut costs = Vec::new();
        loop {
            match r.reroll(id, 0) {
                Ok(c) => costs.push(c.coins),
                Err(ActError::NoReplacement) => break,
                Err(e) => panic!("{e:?}"),
            }
        }
        // 6 personal Coppers + 6 personal Gems (fills): 3 on screen, 9 left to roll through.
        assert_eq!(costs, vec![0, 3, 4, 6, 8, 10, 12, 14, 16]);
        assert_eq!(r.screen(id).unwrap().seen.len(), 12);
        let id2 = r.open_draft()[0];
        assert_eq!(r.reroll(id2, 0).unwrap().coins, 0, "the price resets with the next draft");
    }

    #[test]
    fn gamble_moves_up_a_tier() {
        let mut cards = wide_pool();
        cards.push(mk("gm", Tier::Greedmark, Scope::Kingdom, &[]));
        let mut r = Reign::new(cards.clone(), 1, Step::Dusk, 4, Rules::default());
        r.start_island();
        let id = r.open_draft()[1];
        assert_eq!(r.screen(id).unwrap().tier, ScreenTier::Copper);
        assert_eq!(r.gamble(id).unwrap(), Cost { coins: 0, gems: 1 });
        let s = r.screen(id).unwrap();
        assert_eq!(s.tier, ScreenTier::Gem);
        assert!(s.offers.iter().all(|o| r.card(o.card).tier == Tier::Gem));
        // No Crown eligible: Gem plus a Greedmark (never on an opening, so treat it as a later screen).
        r.screens.iter_mut().find(|s| s.id == id).unwrap().opening = false;
        r.gamble(id).unwrap();
        let s = r.screen(id).unwrap();
        assert_eq!(s.tier, ScreenTier::Gem);
        assert_eq!(s.greedmark.map(|g| r.card(g).id.as_str()), Some("gm"));
        // With a Crown eligible it becomes a Crown screen; a Crown screen cannot gamble.
        cards.push(mk("cr", Tier::Crown, Scope::Kingdom, &[Banner::Yew]));
        let mut r = Reign::new(cards, 1, Step::Dusk, 4, Rules::default());
        r.start_island();
        let id = r.open_draft()[1];
        r.gamble(id).unwrap();
        r.gamble(id).unwrap();
        assert_eq!(r.screen(id).unwrap().tier, ScreenTier::Crown);
        assert!(matches!(r.gamble(id), Err(ActError::NotAllowed(_))));
    }

    #[test]
    fn banish_removes_from_the_owners_pool() {
        let mut r = Reign::new(wide_pool(), 2, Step::Dusk, 6, Rules::default());
        r.start_island();
        let ids = r.open_draft();
        let gone = r.screen(ids[0]).unwrap().offers[1].card;
        assert_eq!(r.banish(ids[0], 1).unwrap(), Cost { coins: 0, gems: 1 });
        assert_ne!(r.screen(ids[0]).unwrap().offers[1].card, gone);
        for _ in 0..30 {
            let ids = r.open_draft();
            assert!(r.screen(ids[0]).unwrap().offers.iter().all(|o| o.card != gone), "banished for player 0");
            for id in ids {
                r.skip(id).unwrap();
            }
        }
        // Player 1 never banished it, so it can still reach them.
        assert!(r.offerable(Owner::Player(1), gone));
    }

    #[test]
    fn skip_pays_by_step() {
        for (step, coins) in [(Step::Dusk, 3), (Step::Blackwater, 1), (Step::LastLight, 0)] {
            let mut r = Reign::new(wide_pool(), 1, step, 1, Rules::default());
            r.start_island();
            let id = r.open_draft()[0];
            assert_eq!(r.skip(id).unwrap(), coins);
            assert_eq!(r.skip(id), Err(ActError::NoScreen));
        }
    }

    /// A player leaves with their hand and open screens, someone else takes the seat with
    /// nothing, and the first player gets it all back at another seat.
    #[test]
    fn a_seat_changes_hands_but_a_hand_does_not() {
        let mut r = Reign::new(launch(), 2, Step::Dusk, 5, Rules::default());
        r.start_island();
        r.open_draft();
        let unique = r.cards().iter().position(|c| c.seals.is_unique() && c.scope == Scope::Personal && c.tier == Tier::Copper).unwrap();
        r.grant(Owner::Player(1), unique).unwrap();
        let open: Vec<u32> = r.screens().iter().filter(|s| s.owner == Owner::Player(1)).map(|s| s.id).collect();
        let before = (r.p_card(), r.kingdom_weight());
        let s = r.unseat(1);
        assert_eq!((s.held.len(), s.screens.len(), r.players(), r.seats()), (1, open.len(), 1, 2));
        assert!(r.solo() && r.hand(1).is_empty() && !r.screens().iter().any(|s| s.owner == Owner::Player(1)));
        assert_eq!(r.p_card(), before.1 as f64, "nobody's hand is left to weigh");
        assert!(!r.offerable(Owner::Player(0), unique), "a writ taken along stays taken");
        assert_eq!(r.unseat(1), PlayerSave::default(), "an empty seat gives nothing twice");
        // A stranger at the same seat starts empty, the owner comes back at seat 2.
        r.seat(1, None);
        assert!(r.hand(1).is_empty() && r.personal_weight(1) == 0);
        r.seat(2, Some(&s));
        assert_eq!((r.players(), r.hand(2), r.seals(Owner::Player(2), unique)), (3, &[unique][..], 1));
        let back: Vec<u32> = r.screens().iter().filter(|s| s.owner == Owner::Player(2)).map(|s| s.id).collect();
        assert_eq!(back, open);
        // Snapshots keep empty seats; the solo form drops them.
        r.unseat(1);
        let again = Reign::restore(r.cards().to_vec(), r.rules.clone(), &r.snapshot());
        assert_eq!((again.snapshot(), again.present()), (r.snapshot(), vec![0, 2]));
        r.unseat(2);
        r.trim_seats();
        assert_eq!((r.seats(), r.snapshot().absent.len()), (1, 0));
        // A pack that lost a writ parks it for its holder and gives it back.
        let fewer: Vec<Card> = r.cards().iter().filter(|c| c.id != s.held[0].0).cloned().collect();
        let mut f = Reign::new(fewer, 1, Step::Dusk, 1, Rules::default());
        f.seat(1, Some(&s));
        assert_eq!((f.parked().len(), f.unseat(1).held), (1, s.held.clone()));
        assert!(f.parked().is_empty());
    }

    /// An empty seat draws no screens and takes no share, and an idle player stops nobody.
    #[test]
    fn empty_seats_and_idle_players_hold_nothing_up() {
        let mut r = Reign::new(launch(), 3, Step::Dusk, 8, Rules::default());
        r.start_island();
        r.unseat(1);
        let owners = |r: &Reign| r.screens().iter().map(|s| s.owner).collect::<Vec<_>>();
        r.open_draft();
        assert_eq!(owners(&r), [Owner::Player(0), Owner::Player(2), Owner::Crew]);
        let take = |r: &mut Reign, o: Owner| {
            let id = r.screens().iter().find(|s| s.owner == o).unwrap().id;
            r.pick(id, Choice::Offer(0)).unwrap();
        };
        take(&mut r, Owner::Player(0));
        assert!(r.draft_waits(), "the crew screen is open");
        take(&mut r, Owner::Crew);
        assert!(!r.draft_waits(), "player 2 is idle, player 0 is not");
        for _ in 0..20 {
            r.open_draft();
            take(&mut r, Owner::Player(0));
            take(&mut r, Owner::Crew);
        }
        assert_eq!(owners(&r), vec![Owner::Player(2); MAX_WAITING]);
        // One player: any open screen waits, as it always did.
        let mut r = Reign::new(launch(), 1, Step::Dusk, 8, Rules::default());
        r.start_island();
        assert!(!r.draft_waits());
        r.open_draft();
        take(&mut r, Owner::Crew);
        assert!(r.draft_waits());
        take(&mut r, Owner::Player(0));
        assert!(!r.draft_waits());
    }

    #[test]
    fn weights_thresholds_and_carry_guard() {
        let mut cards = Vec::new();
        for i in 0..5 {
            cards.push(mk(&format!("y{i}"), Tier::Copper, Scope::Kingdom, &[Banner::Yew]));
        }
        for i in 0..3 {
            cards.push(mk(&format!("s{i}"), Tier::Gem, Scope::Personal, &[Banner::Saddle]));
        }
        let mut r = Reign::new(cards, 2, Step::Dusk, 1, Rules::default());
        r.kingdom = vec![0, 1, 2];
        r.kingdom_seals = (0..5).map(|c| (c, 1)).collect();
        assert_eq!(r.kingdom_weight(), 9 + 4, "3 Coppers + Yew Raised");
        r.kingdom = vec![0, 1, 2, 3, 4];
        assert_eq!(r.kingdom_weight(), 15 + 8, "Full replaces Raised");
        r.players[0].hand = vec![5, 6, 7];
        r.players[0].seals = (5..8).map(|c| (c, 1)).collect();
        assert_eq!(r.personal_weight(0), 18 + 4, "Saddle Raised is personal weight");
        assert_eq!(r.kingdom_weight(), 23, "Saddle is not booked on the kingdom");
        // mean personal = 11, clip 16.5: player 0's 22 is clipped.
        assert!((r.p_card() - (23.0 + 16.5)).abs() < 1e-9);
        assert_eq!(r.kingdom_tithe_pips(Branch::Band), rules::tithe_pips(23, Step::Dusk, Branch::Band));
    }

    #[test]
    fn launch_faces() {
        let r = Reign::new(launch(), 1, Step::Dusk, 1, Rules::default());
        let f = |id: &str| r.face(r.index_of(id).unwrap(), Branch::Band);
        assert_eq!(f("fletchers_due"), Face::Pips(1));
        assert_eq!(f("moonspoil"), Face::Pips(2));
        assert_eq!(f("bowyers_charter"), Face::Pips(3));
        assert_eq!(f("tithe_barn"), Face::Pips(5));
        assert_eq!(f("greeds_wager"), Face::Surge);
    }

    #[test]
    fn greedmarks_open_bonus_screens_and_report_director_events() {
        let cards = launch();
        let mut r = Reign::new(cards, 3, Step::Dusk, 8, Rules::default());
        r.start_island();
        let _ = r.open_draft();
        r.screens.clear();
        // Many-Crowned Toll: a Crown screen for every player at once, gates waived.
        let toll = r.index_of("many_crowned_toll").unwrap();
        let id = r.open_draft()[3];
        r.screens.iter_mut().find(|s| s.id == id).unwrap().greedmark = Some(toll);
        let res = r.pick(id, Choice::Greedmark).unwrap();
        assert!(res.to_kingdom);
        assert_eq!(res.director, vec![DirectorEvent::NightMult { mult: 1.15 }]);
        assert_eq!(res.opened.len(), 3);
        for sid in &res.opened {
            let s = r.screen(*sid).unwrap();
            assert!(s.bonus && s.waive_gates && s.tier == ScreenTier::Crown);
            assert_eq!(s.offers.len(), 3);
            assert!(s.offers.iter().all(|o| r.card(o.card).tier == Tier::Crown), "4 launch Crowns fill a first payout");
        }
        r.screens.clear();
        // Greed's Wager: a forced Surge now, a crew Crown screen at dawn only if no wall fell.
        let wager = r.index_of("greeds_wager").unwrap();
        for (no_wall_lost, expect) in [(false, 0), (true, 1)] {
            r.held_ever.remove(&wager);
            let id = r.open_draft()[3];
            r.screens.iter_mut().find(|s| s.id == id).unwrap().greedmark = Some(wager);
            let res = r.pick(id, Choice::Greedmark).unwrap();
            assert_eq!(res.director, vec![DirectorEvent::ForcedSurge { nights: 1 }]);
            assert!(res.opened.is_empty());
            r.screens.clear();
            let opened = r.dawn(no_wall_lost);
            assert_eq!(opened.len(), expect);
            if expect == 1 {
                assert_eq!(r.screen(opened[0]).unwrap().owner, Owner::Crew);
            }
            assert!(r.dawn(true).is_empty(), "the wager pays once");
            r.screens.clear();
        }
    }

    #[test]
    fn loud_cap_and_multiplayer_only() {
        let mut cards = Vec::new();
        for i in 0..5 {
            let mut c = mk(&format!("l{i}"), Tier::Copper, Scope::Kingdom, &[Banner::Yew]);
            c.tags = vec![Tag::Loud];
            cards.push(c);
        }
        let mut mp = mk("mp", Tier::Copper, Scope::Kingdom, &[Banner::Camp]);
        mp.multiplayer_only = true;
        cards.push(mp);
        let mut r = Reign::new(cards.clone(), 1, Step::Dusk, 1, Rules::default());
        assert!(!r.offerable(Owner::Crew, 5), "multiplayer-only writs are not offered solo");
        for i in 0..3 {
            r.kingdom.push(i);
            r.held_ever.insert(i);
        }
        assert!(!r.offerable(Owner::Crew, 3), "three Loud writs already held");
        let r2 = Reign::new(cards, 2, Step::Dusk, 1, Rules::default());
        assert!(r2.offerable(Owner::Crew, 5));
    }

    #[test]
    fn greedmark_extra_card_rate() {
        let mut cards = wide_pool();
        for i in 0..20 {
            cards.push(mk(&format!("gm{i}"), Tier::Greedmark, Scope::Kingdom, &[]));
        }
        for (step, lo, hi) in [(Step::Dusk, 0.17, 0.23), (Step::Blackwater, 0.31, 0.39)] {
            let mut r = Reign::new(cards.clone(), 1, step, 77, Rules::default());
            r.start_island();
            let _ = r.open_draft();
            r.screens.clear();
            let (mut with, mut total) = (0, 0);
            for _ in 0..4000 {
                for id in r.open_draft() {
                    let s = r.screen(id).unwrap();
                    if s.tier != ScreenTier::Crown {
                        total += 1;
                        with += usize::from(s.greedmark.is_some());
                    }
                }
                r.screens.clear();
            }
            let rate = with as f64 / total as f64;
            assert!((lo..hi).contains(&rate), "{step:?}: {rate}");
        }
    }

    #[test]
    fn bonus_screen_honours_waive_gates() {
        let mut crown = mk("cr", Tier::Crown, Scope::Kingdom, &[Banner::Yew]);
        crown.gate = Some(Gate::parse("yew>=3").unwrap());
        let mut cards = vec![crown];
        for i in 0..4 {
            cards.push(mk(&format!("g{i}"), Tier::Gem, Scope::Kingdom, &[Banner::Camp]));
        }
        let mut r = Reign::new(cards, 1, Step::Dusk, 3, Rules::default());
        r.start_island();
        let gated = r.open_bonus(Who::Crew, Owner::Crew, false)[0];
        let s = r.screen(gated).unwrap();
        assert!(!s.waive_gates);
        assert!(s.offers.iter().all(|o| o.card != 0), "gate not met and not waived: no Crown");
        assert_eq!(s.fills(), 3);
        let waived = r.open_bonus(Who::Crew, Owner::Crew, true)[0];
        assert!(r.screen(waived).unwrap().offers.iter().any(|o| o.card == 0));
    }

    #[test]
    fn gamble_never_adds_a_greedmark_to_an_opening() {
        let mut cards = wide_pool();
        cards.push(mk("gm", Tier::Greedmark, Scope::Kingdom, &[]));
        for seed in 0..40 {
            let mut r = Reign::new(cards.clone(), 1, Step::Blackwater, seed, Rules::default());
            r.start_island();
            let id = r.open_draft()[1];
            assert!(r.screen(id).unwrap().opening);
            r.gamble(id).unwrap();
            r.gamble(id).unwrap();
            let s = r.screen(id).unwrap();
            assert_eq!(s.tier, ScreenTier::Gem);
            assert!(s.greedmark.is_none(), "seed {seed}: Greedmark on an opening");
        }
    }

    #[test]
    fn crew_banish_reaches_players_crown_screens() {
        let mut cards = vec![
            mk("cr_a", Tier::Crown, Scope::Kingdom, &[Banner::Yew]),
            mk("cr_b", Tier::Crown, Scope::Kingdom, &[Banner::Camp]),
            mk("cr_c", Tier::Crown, Scope::Kingdom, &[Banner::Sheaf]),
        ];
        for i in 0..6 {
            cards.push(mk(&format!("g{i}"), Tier::Gem, Scope::Kingdom, &[Banner::Bastion]));
        }
        let mut r = Reign::new(cards, 2, Step::Dusk, 5, Rules::default());
        r.start_island();
        let players = r.open_bonus(Who::Everyone, Owner::Crew, true);
        let crew = r.open_bonus(Who::Crew, Owner::Crew, true)[0];
        let k = r.screen(crew).unwrap().offers.iter().position(|o| o.card == 0).unwrap();
        r.banish(crew, k).unwrap();
        for id in &players {
            assert!(r.screen(*id).unwrap().offers.iter().all(|o| o.card != 0), "open player screen still shows it");
        }
        for o in [Owner::Player(0), Owner::Player(1), Owner::Crew] {
            assert!(!r.offerable(o, 0), "{o:?}: a crew banish clears the kingdom pool");
        }
        // A player's own banish stays theirs.
        let p0 = players[0];
        let k = r.screen(p0).unwrap().offers.iter().position(|o| o.card == 1).unwrap();
        r.banish(p0, k).unwrap();
        assert!(!r.offerable(Owner::Player(0), 1));
        assert!(r.offerable(Owner::Player(1), 1) && r.offerable(Owner::Crew, 1));
    }

    #[test]
    fn wild_slot_is_unheld_and_pulled_slots_lean_two_to_one() {
        // Crew holds Yew. Kingdom Coppers: 4 Yew (held), 4 Camp (unheld).
        let mut cards = vec![mk("held", Tier::Copper, Scope::Kingdom, &[Banner::Yew])];
        for i in 0..4 {
            cards.push(mk(&format!("y{i}"), Tier::Copper, Scope::Kingdom, &[Banner::Yew]));
            cards.push(mk(&format!("c{i}"), Tier::Copper, Scope::Kingdom, &[Banner::Camp]));
        }
        let mut r = Reign::new(cards, 1, Step::Dusk, 17, Rules::default());
        r.start_island();
        r.kingdom.push(0);
        r.held_ever.insert(0);
        let (mut pulled_yew, mut pulled_camp) = (0u32, 0u32);
        for _ in 0..4000 {
            let crew = r.open_draft()[1];
            let s = r.screen(crew).unwrap();
            if s.tier != ScreenTier::Copper {
                r.screens.clear();
                continue; // the pool is all Copper; a Gem screen is all fills
            }
            assert_eq!(s.offers.len(), 3);
            assert_eq!(s.offers.iter().filter(|o| o.kind == SlotKind::Wild).count(), 1);
            for o in &s.offers {
                let yew = r.card(o.card).has_banner(Banner::Yew);
                match o.kind {
                    SlotKind::Wild => assert!(!yew, "the wild slot is from a Banner the crew does not hold"),
                    SlotKind::Pulled if yew => pulled_yew += 1,
                    SlotKind::Pulled => pulled_camp += 1,
                    SlotKind::Fill => panic!("no fill expected"),
                }
            }
            r.screens.clear();
        }
        // Without a wild draw first, pulled odds per card are 2:1; the wild slot already took a
        // Camp card, so the pulled ratio is above 2 (4 Yew x2 vs 3 Camp x1 on the first pull).
        let ratio = pulled_yew as f64 / pulled_camp as f64;
        assert!(ratio > 2.0 && ratio < 3.5, "pulled Yew:Camp = {ratio}");
    }
}
