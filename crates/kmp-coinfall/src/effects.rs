//! What a reign's writs, Banner thresholds and Banner ranks add up to right now (AUGMENTS §2.5,
//! §3.11), as data the loader can apply: one [`FieldPlan`] per game field and one [`Payout`] per
//! event reward. Pure: no game access, no clock, no state.
//!
//! A plan is always applied to the field's own vanilla value ([`FieldPlan::value`]), never on top
//! of an earlier result, so applying it again changes nothing and dropping it restores the game.
//!
//! **First playable slice.** [`playable`] says which writs the loader can honour; the others stay
//! out of the pool in game, because a writ that adds threat and does nothing would be a trap:
//! Greedmarks (their price is a director event), blessings and bonus screens. Where a
//! threshold or rank bonus of §3.11 needs one of those, this module uses the bonus named beside
//! it below, so that every point of Banner weight and every spilled seal buys something real.

use crate::card::{cap_group, contribution, Action, Banner, CapGroup, CapPer, Card, Condition, Currency, Effect, Event, FarmTarget, FieldOp, FieldTable, FieldValue, FieldWrite, Place, Side, Tier};
use crate::engine::{CardIx, Owner, Reign, Threshold};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// The moment, for windows ("under a blood moon", "by night").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Now {
    pub red_moon: bool,
    pub night: bool,
    /// From the first snow to spring (Moneylender's Favour's window).
    pub winter: bool,
    /// Crew windows (docs/design/COINFALL-COOP-CARDS.md), set by the loader, never sent: a crewmate
    /// within 8 u of this monarch (Kin Raised), this monarch answers an open alarm (Hue and Cry),
    /// the host's siege counts at a portal (Two-Crown Siege).
    pub near_crew: bool,
    pub answering: bool,
    pub siege: bool,
}

/// One game field and what happens to it: `set`, or `base x mul + add` inside the bounds, then
/// `edge` (Banner ranks, which no cap group bounds) on top.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldPlan {
    pub class: String,
    pub field: String,
    pub mul: f64,
    pub add: f64,
    pub set: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub edge: f64,
    /// Writ ids and bonus names behind it, for the state command.
    pub from: Vec<String>,
}

impl FieldPlan {
    fn new(class: &str, field: &str) -> FieldPlan {
        FieldPlan { class: class.into(), field: field.into(), mul: 1.0, add: 0.0, set: None, min: None, max: None, edge: 0.0, from: Vec::new() }
    }
    /// The value for a field whose vanilla value is `base`. `int` rounds half up and turns the
    /// fraction of `edge` into a chance: one more when `roll` (0..1) is below it.
    pub fn value(&self, base: f64, int: bool, roll: f64) -> f64 {
        // Stamina rates carry a sign: a gallop drains, a walk or a rest restores (seen live: run
        // -0.05, walk +0.10, stand +0.15). "Tires slower" shrinks a drain and grows a recovery by
        // the same share.
        let mul = if base > 0.0 && self.field.ends_with("StaminaRate") { 2.0 - self.mul } else { self.mul };
        let mut v = match self.set {
            Some(s) => s,
            None => base * mul + self.add,
        };
        // A bound never takes away what the game itself gave.
        if let Some(m) = self.max {
            v = v.min(m.max(base));
        }
        if let Some(m) = self.min {
            v = v.max(m.min(base));
        }
        if int {
            let whole = self.edge.floor();
            (v + 0.5).floor() + whole + if roll < self.edge - whole { 1.0 } else { 0.0 }
        } else {
            v + self.edge
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reward {
    Currency { currency: Currency, at: At },
    Empower(FarmTarget),
    /// Fill the monarch's purse up to `to` (when it holds at most `at_most`).
    TopUp { to: u32, at_most: Option<u32> },
    /// More rolls of a felled tree's coins (COINFALL-PASS-2 V5); the loader sums the writs.
    Trees { bursts: u32, min_each: u32, gem_chance: f64, gem_cap: u32 },
    /// Coins into the monarch's stash (`amount`), `grow` more room first; with no stash,
    /// `else_castle` coins at the castle.
    Stash { grow: u32, else_castle: u32 },
    /// Back `share` of the coins knocked out of the monarch, at most `amount`.
    Repay { share: f64 },
    /// Into the granary: `amount` a harvest (`blessed` for a blessed field), up to `cap`.
    Store { blessed: u32, cap: u32 },
    /// `share` of the granary at the castle.
    Release { share: f64 },
}

/// A monarch's saddlebag stash from the writs that act for them (COINFALL-PASS-2 V4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StashPlan {
    pub capacity: u32,
    /// Stash coins a hit on an empty purse spends instead of the crown (Strongbox).
    pub armour: u32,
    pub armour_hits: u32,
    /// Spilled coins a gem, past the stash (Goldsmith's Press), and gems an island.
    pub press: u32,
    pub press_cap: u32,
}

pub fn stash_plan(r: &Reign, p: usize) -> StashPlan {
    let mut s = StashPlan::default();
    // Common Purse with nobody left to share it: 15 more room of one's own (§3.1, solo fallback).
    if r.players() <= 1 && crate::crew::plan(r, p).contains_key(&crate::card::CrewKind::CommonPurse) {
        s.capacity += crate::crew::PURSE_EACH;
    }
    for (_, c, seals) in held(r, p) {
        for e in &r.card(c).effects {
            if let Effect::Stash { capacity, armour, armour_hits, press, press_cap } = e {
                s.capacity += capacity.at(seals, false);
                s.armour = s.armour.max(*armour);
                s.armour_hits = s.armour_hits.max(*armour_hits);
                if *press > 0 {
                    s.press = if s.press == 0 { *press } else { s.press.min(*press) };
                    s.press_cap += press_cap.at(seals, false);
                }
            }
        }
    }
    s
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    Monarch,
    Castle,
}

/// What one event pays. `key` names its cap counter.
#[derive(Clone, Debug, PartialEq)]
pub struct Payout {
    pub key: String,
    pub reward: Reward,
    /// Before `per`; a fraction is a chance for one more (the Sheaf ranks' half coins).
    pub amount: f64,
    /// Multiply by this world count over `per_divisor`, rounded down.
    pub per: Option<(String, u32)>,
    pub cap: Option<(u32, CapPer)>,
    pub chance: f64,
    /// The cap counts payouts, not coins.
    pub cap_events: bool,
    /// Paid on a winter dawn only (`condition = "winter"`).
    pub winter_only: bool,
}

/// Events the loader raises.
pub const EVENTS: [Event; 11] = [
    Event::DayStart,
    Event::Dusk,
    Event::RedMoonStart,
    Event::RedMoonClear,
    Event::SeasonAutumn,
    Event::SeasonWinter,
    Event::SeasonSpring,
    Event::PortalCrumble,
    Event::Land,
    Event::TreeFelled,
    Event::Harvest,
];

/// World counts for `per`: `players` is counted here, the others are read by the loader.
pub const COUNTS: [&str; 2] = ["working_farmlands", "players"];

/// Writs that would do nothing, or the opposite, with the values the fields have in the game
/// (read live, build 27314101). Pass 2 cut the two that were here (Glancing Shafts: arrows
/// already bounce; Slow Mend: `Portal.rebuildDays` is 0), so the list is empty until another
/// live read rules one out.
const KEPT_OUT: [(&str, &str); 0] = [];

/// Whether the loader honours every effect of a writ, or why not.
pub fn playable(c: &Card) -> Result<(), &'static str> {
    if let Some(n) = KEPT_OUT.iter().find(|n| n.0 == c.id) {
        return Err(n.1);
    }
    if c.tier == Tier::Greedmark {
        return Err("a Greedmark's price is a director event (not wired)");
    }
    for e in &c.effects {
        match e {
            Effect::Field(_) | Effect::DraftRule { .. } | Effect::Stash { .. } => {}
            Effect::Crew(k) => {
                if let Some(why) = crew_kept_out(*k) {
                    return Err(why);
                }
            }
            Effect::Window { open, close, .. } => {
                if window(*open, *close, Now::default()).is_none() {
                    return Err("window events not raised in game");
                }
            }
            // Hand-Me-Downs: the loader asks [`recruit_tools`] when a vagrant is hired.
            Effect::OnEvent(o) if o.event == Event::BeggarRecruited && o.condition.is_none() && !o.once && matches!(o.action, Action::Promote { .. }) => {}
            Effect::OnEvent(o) => {
                if !EVENTS.contains(&o.event) {
                    return Err("event not raised in game");
                }
                if o.condition.is_some_and(|c| c != Condition::Winter) || o.once {
                    return Err("conditional one-shot events are not wired");
                }
                match &o.action {
                    Action::SpawnCurrency { per, .. } => {
                        if per.as_deref().is_some_and(|p| !COUNTS.contains(&p)) {
                            return Err("world count not readable");
                        }
                    }
                    Action::EmpowerFarmland { .. } | Action::TopUp { .. } | Action::TreeBursts { .. } | Action::StashFill { .. } | Action::Repay { .. } | Action::Store { .. } | Action::Release { .. } => {}
                    Action::Promote { .. } => return Err("only a recruit is given a tool"),
                    Action::OpenScreen { .. } => return Err("bonus screens come with Greedmarks"),
                }
            }
            Effect::Deity { .. } => return Err("blessings are not wired"),
            Effect::Director(_) => return Err("director events are not wired"),
        }
    }
    Ok(())
}

/// Hand-Me-Downs: what a recruit may be handed, how likely, and how many a day in all.
#[derive(Clone, Debug, PartialEq)]
pub struct RecruitTools {
    pub key: String,
    pub tools: Vec<crate::card::Tool>,
    pub chance: f64,
    pub cap: u32,
    pub cap_per: CapPer,
}

pub fn recruit_tools(r: &Reign) -> Option<RecruitTools> {
    let n = r.players().max(1) as u32;
    r.kingdom().iter().find_map(|c| {
        let card = r.card(*c);
        card.effects.iter().find_map(|e| match e {
            Effect::OnEvent(o) if o.event == Event::BeggarRecruited => match &o.action {
                Action::Promote { tools, cap, cap_per, divide_by_players } => {
                    let cap = cap * r.seals(Owner::Crew, *c).max(1);
                    Some(RecruitTools { key: card.id.clone(), tools: tools.clone(), chance: o.chance.unwrap_or(1.0), cap: if *divide_by_players { cap.div_ceil(n) } else { cap }, cap_per: *cap_per })
                }
                _ => None,
            },
            _ => None,
        })
    })
}

/// Crew writs the loader does not run yet (COINFALL-COOP-CARDS §11 lists why).
pub fn crew_kept_out(k: crate::card::CrewKind) -> Option<&'static str> {
    use crate::card::CrewKind::*;
    match k {
        ChangelingCrowns => Some("needs the oath (sworn partners), not built"),
        _ => None,
    }
}

/// Whether a window is open now; None for a pair of events the loader does not raise.
fn window(open: Event, close: Event, now: Now) -> Option<bool> {
    match (open, close) {
        (Event::RedMoonStart, Event::RedMoonClear) => Some(now.red_moon),
        (Event::Dusk, Event::DayStart) => Some(now.night),
        (Event::DayStart, Event::Dusk) => Some(!now.night),
        (Event::SeasonWinter, Event::SeasonSpring) => Some(now.winter),
        _ => None,
    }
}

/// Field writes of `card` in force now.
fn live_writes(card: &Card, now: Now) -> Vec<&FieldWrite> {
    let mut v = Vec::new();
    for e in &card.effects {
        match e {
            Effect::Field(w) => v.push(w),
            Effect::Window { open, close, inner } if window(*open, *close, now) == Some(true) => v.extend(inner.iter()),
            _ => {}
        }
    }
    v
}

fn held(r: &Reign, p: usize) -> Vec<(Owner, CardIx, u32)> {
    let k = r.kingdom().iter().map(|c| (Owner::Crew, *c, r.seals(Owner::Crew, *c)));
    let o = Owner::Player(p);
    k.chain(r.hand(p).iter().map(|c| (o, *c, r.seals(o, *c)))).collect()
}

/// Ranks of a Banner that act for monarch `p`: the kingdom's plus that monarch's own.
pub fn ranks(r: &Reign, p: usize, b: Banner) -> u32 {
    r.rank(Owner::Crew, b) + r.rank(Owner::Player(p), b)
}

/// Whether a field is written by the machine of the monarch it belongs to (a steed, a purse, an
/// item of power). Everything else is the host's.
pub fn owner_side(class: &str, field: &str) -> bool {
    static T: OnceLock<FieldTable> = OnceLock::new();
    T.get_or_init(FieldTable::builtin).get(class, field).is_some_and(|f| f.side == Side::Owner)
}

/// The Crown's Edge: ranks whose own bonus is not wired yet (Saddle's is an area around the
/// monarch, Camp's a free recruit) give their step here, realm-wide.
pub fn edge_ranks(r: &Reign, p: usize) -> u32 {
    ranks(r, p, Banner::Saddle) + ranks(r, p, Banner::Camp) + ranks(r, p, Banner::Kin)
}

/// The fields monarch `p`'s own machine writes for them: their steed, purse and item of power,
/// from the kingdom's writs and their own. All a co-op client ever applies.
pub fn owner_plans(r: &Reign, p: usize, now: Now) -> Vec<FieldPlan> {
    field_plans(r, p, now).into_iter().filter(|f| owner_side(&f.class, &f.field)).collect()
}

/// Every field the machine of monarch `p` would change if it ran the world: the kingdom's (from
/// the kingdom's writs, every present player's area writs and everyone's Banner ranks, each
/// counted once) and `p`'s own (from the kingdom's writs and `p`'s). On the host `p` is the host.
pub fn field_plans(r: &Reign, p: usize, now: Now) -> Vec<FieldPlan> {
    let crew = r.present();
    let all_ranks = |b: Banner| r.rank(Owner::Crew, b) + crew.iter().map(|q| r.rank(Owner::Player(*q), b)).sum::<u32>();
    let others = crew.iter().filter(|q| **q != p).flat_map(|q| r.hand(*q).iter().map(move |c| (Owner::Player(*q), *c, r.seals(Owner::Player(*q), *c))));
    let mut m: BTreeMap<(String, String), FieldPlan> = BTreeMap::new();
    fn at<'a>(m: &'a mut BTreeMap<(String, String), FieldPlan>, class: &str, field: &str, from: &str) -> &'a mut FieldPlan {
        let f = m.entry((class.into(), field.into())).or_insert_with(|| FieldPlan::new(class, field));
        if !f.from.iter().any(|x| x == from) {
            f.from.push(from.into());
        }
        f
    }
    let mut groups: BTreeMap<(String, String), &'static CapGroup> = BTreeMap::new();
    for (o, c, seals) in held(r, p).into_iter().chain(others) {
        let card = r.card(c);
        for w in live_writes(card, now) {
            // Another monarch's steed and purse are theirs to change.
            if !matches!(o, Owner::Crew) && o != Owner::Player(p) && owner_side(&w.class, &w.field) {
                continue;
            }
            let f = at(&mut m, &w.class, &w.field, &card.id);
            match w.op {
                FieldOp::Set => {
                    f.set = Some(match w.value {
                        FieldValue::Num(n) => n,
                        FieldValue::Bool(b) => b as u8 as f64,
                    })
                }
                FieldOp::Mul => f.mul *= contribution(w, card.seals.strength(seals)),
                FieldOp::Add => {
                    let mut x = contribution(w, card.seals.strength(seals));
                    if let (Some(over), Some(more)) = (w.per_player_over, w.per_player_add) {
                        x += more * (r.players() as u32).saturating_sub(over) as f64;
                    }
                    if w.uncapped {
                        // Outside the cap group, like a Banner rank (Ashen Vigil).
                        f.edge += x;
                    } else {
                        f.add += x;
                    }
                }
            }
            if let Some(x) = w.max {
                f.max = Some(f.max.map_or(x, |y| y.min(x)));
            }
            if let Some(x) = w.min {
                f.min = Some(f.min.map_or(x, |y| y.max(x)));
            }
            if let Some(g) = w.cap.as_deref().and_then(cap_group) {
                groups.insert((w.class.clone(), w.field.clone()), g);
            }
        }
    }
    // Thresholds (§3.11). Saddle counts per monarch.
    let full = |b| {
        let n = if b == Banner::Saddle { r.player_count(p, b) } else { r.kingdom_wide(b) };
        (r.threshold(n) != Threshold::None, r.threshold(n) == Threshold::Full)
    };
    let (raised, all) = full(Banner::Yew);
    if raised {
        at(&mut m, "Archer", "coinPickupRange", "yew raised").mul *= 2.0;
    }
    if all {
        at(&mut m, "Arrow", "hitDamage", "yew full").edge += 1.0;
    }
    let (raised, all) = full(Banner::Sheaf);
    if raised {
        at(&mut m, "ForageableBush", "coinYield", "sheaf raised").add += 1.0;
    }
    if all {
        at(&mut m, "Player", "overflowCoinsWaterProbability", "sheaf full").set = Some(0.0);
    }
    let (raised, all) = full(Banner::Bastion);
    if raised {
        at(&mut m, "Wall", "repairRateAboveMax", "bastion raised").mul *= 2.0;
    }
    if all && now.night {
        // The doc's x2 on the game's rate of 1, outside the writs' cap group.
        at(&mut m, "Wall", "repairRate", "bastion full").edge += 1.0;
    }
    let (raised, _) = full(Banner::Saddle);
    if raised && !now.night {
        at(&mut m, "Steed", "walkSpeed", "saddle raised").mul *= 1.15;
        at(&mut m, "Steed", "runSpeed", "saddle raised").mul *= 1.15;
    }
    let (raised, all) = full(Banner::Camp);
    if raised {
        at(&mut m, "BeggarCamp", "spawnInterval", "camp raised").mul *= 0.75;
        groups.insert(("BeggarCamp".into(), "spawnInterval".into()), cap_group("camp_spawn_interval").expect("cap group"));
    }
    if all {
        // Stands in for the free recruit a dawn: one more wanderer waits in each camp.
        at(&mut m, "BeggarCamp", "maxBeggars", "camp full").edge += 1.0;
    }
    // Crew windows (COINFALL-COOP-CARDS): Kin Raised near a crewmate, the siege at a portal.
    if now.near_crew && crate::crew::kin(r) != Threshold::None {
        for (field, g) in [("walkStaminaRate", "steed_walk_stamina"), ("runStaminaRate", "steed_run_stamina")] {
            at(&mut m, "Steed", field, "kin raised").mul *= 0.9;
            groups.insert(("Steed".into(), field.into()), cap_group(g).expect("cap group"));
        }
    }
    if now.siege && r.kingdom().iter().any(|c| r.card(*c).effects.contains(&Effect::Crew(crate::card::CrewKind::TwoCrownSiege))) {
        at(&mut m, "Knight", "_portalDamage", "two_crown_siege").mul *= crate::crew::SIEGE_PORTAL_MUL;
        groups.insert(("Knight".into(), "_portalDamage".into()), cap_group("knight_portal_damage").expect("cap group"));
    }
    // Cap groups bound the writs' total, at every seal.
    for (k, g) in groups {
        let f = m.get_mut(&k).expect("planned");
        use crate::card::CapKind::*;
        match g.kind {
            MulFloor(_) | MulCeil(_) => f.mul = g.kind.clip(f.mul),
            SumMax(_) => f.add = g.kind.clip(f.add),
            ValueMax(x) => f.max = Some(f.max.map_or(x, |y| y.min(x))),
        }
    }
    // Hue and Cry: an answering steed runs faster and does not tire (owner side, outside caps).
    if let Some(s) = crate::crew::plan(r, p).get(&crate::card::CrewKind::HueAndCry).filter(|_| now.answering) {
        let v = crate::crew::alarm_speed(*s);
        at(&mut m, "Steed", "walkSpeed", "hue_and_cry").mul *= v;
        at(&mut m, "Steed", "runSpeed", "hue_and_cry").mul *= v;
        at(&mut m, "Steed", "runStaminaRate", "hue_and_cry").set = Some(0.0);
    }
    // Ranks past Full: uncapped axes.
    let mut edge = |class: &str, field: &str, x: f64, from: &str| {
        if x > 0.0 {
            at(&mut m, class, field, from).edge += x;
        }
    };
    edge("Arrow", "hitDamage", 0.1 * all_ranks(Banner::Yew) as f64, "yew ranks");
    edge("Wall", "bonusHitPointsMultiplier", 0.04 * all_ranks(Banner::Bastion) as f64, "bastion ranks");
    edge("Knight", "_attackDamage", 0.1 * all_ranks(Banner::Bounty) as f64, "bounty ranks");
    edge("Knight", "_portalDamage", 0.05 * all_ranks(Banner::Bounty) as f64, "bounty ranks");
    // Kin ranks stand in on the Crown's Edge until "soldiers near two monarchs" is wired.
    let e = 0.05 * (all_ranks(Banner::Saddle) + all_ranks(Banner::Camp) + all_ranks(Banner::Kin)) as f64;
    edge("Arrow", "hitDamage", e, "crown's edge");
    edge("Knight", "_attackDamage", e, "crown's edge");
    m.into_values().collect()
}

/// Whether monarch `p`'s steed never tires inside the borders (Saddle Full).
pub fn tireless_at_home(r: &Reign, p: usize) -> bool {
    r.threshold(r.player_count(p, Banner::Saddle)) == Threshold::Full
}

/// What `event` pays through monarch `p`: their share of the kingdom's writs and their own. The
/// host asks for every present monarch; what the kingdom gets once (every field blessed, coins at
/// the castle) comes with the first of them only.
pub fn payouts(r: &Reign, p: usize, event: Event) -> Vec<Payout> {
    let n = r.players().max(1) as u32;
    let first = r.present().first() == Some(&p);
    let share = |x: u32, divide: bool| if divide { x.div_ceil(n) } else { x };
    let island = r.island().max(1);
    let crew = r.present().len().max(1) as u32;
    let mut out = Vec::new();
    for (o, c, seals) in held(r, p) {
        let holder = o;
        let card = r.card(c);
        for (i, e) in card.effects.iter().enumerate() {
            let Effect::OnEvent(o) = e else { continue };
            if o.event != event {
                continue;
            }
            let mut cap_events = false;
            let (reward, amount, per, cap) = match &o.action {
                Action::SpawnCurrency { currency, amount, amount_per_island, at, cap_events: ev, from_seal, per, per_divisor, cap, cap_per, divide_by_players, .. } => {
                    if from_seal.is_some_and(|f| seals < f) {
                        continue;
                    }
                    let lin = from_seal.is_none();
                    let mut each = share(amount.at(seals, lin) + amount_per_island.at(seals, lin) * island, *divide_by_players);
                    let mut per = per.clone().map(|x| (x, (*per_divisor).max(1)));
                    if per.as_ref().is_some_and(|x| x.0 == "players") {
                        each *= crew / per.take().map_or(1, |x| x.1).max(1);
                    }
                    cap_events = *ev;
                    let cap = if *ev { *cap } else { cap * if lin { seals } else { 1 } };
                    let at = if *at == Place::Castle { At::Castle } else { At::Monarch };
                    (Reward::Currency { currency: *currency, at }, each as f64, per, Some((share(cap, *divide_by_players), *cap_per)))
                }
                Action::TopUp { to, to_per_island, when_purse_at_most, cap, cap_per } => {
                    let to = to.at(seals, false) + to_per_island.at(seals, false) * island;
                    let at_most = when_purse_at_most.as_ref().map(|m| m.at(seals, false));
                    cap_events = true;
                    (Reward::TopUp { to: to.min(crate::card::TOP_UP_MAX), at_most }, to as f64, None, Some((cap.at(seals, false), *cap_per)))
                }
                // Every felled tree in the kingdom: the kingdom's writs come once in all.
                Action::TreeBursts { .. } if holder == Owner::Crew && !first => continue,
                Action::TreeBursts { bursts, min_each, gem_chance, gem_cap } => {
                    (Reward::Trees { bursts: bursts.at(seals, false), min_each: min_each.at(seals, false), gem_chance: *gem_chance, gem_cap: *gem_cap }, 0.0, None, None)
                }
                Action::StashFill { amount, amount_per_island, grow, else_castle, cap, cap_per } => {
                    cap_events = true;
                    let each = amount.at(seals, false) + amount_per_island.at(seals, false) * island;
                    (Reward::Stash { grow: *grow, else_castle: *else_castle }, each as f64, None, Some((*cap, *cap_per)))
                }
                Action::Repay { share, cap, cap_per_island } => (Reward::Repay { share: *share }, (cap + cap_per_island * island) as f64, None, None),
                // The granary is the kingdom's: once in all, sized for the crew (critique C11).
                Action::Store { .. } | Action::Release { .. } if !first => continue,
                Action::Store { amount, blessed, cap, cap_per_island } => {
                    (Reward::Store { blessed: blessed * crew, cap: (cap + cap_per_island * island) * crew }, (amount * crew) as f64, None, None)
                }
                Action::Release { share } => (Reward::Release { share: *share }, 0.0, None, None),
                Action::EmpowerFarmland { .. } if holder == Owner::Crew && !first => continue,
                Action::EmpowerFarmland { target } => (Reward::Empower(*target), 1.0, None, None),
                _ => continue,
            };
            let winter_only = o.condition == Some(Condition::Winter);
            out.push(Payout { key: format!("{}#{i}", card.id), reward, amount, per, cap, chance: o.chance.unwrap_or(1.0), cap_events, winter_only });
        }
    }
    let coins = |key: &str, currency, at, amount: f64| Payout { key: key.into(), reward: Reward::Currency { currency, at }, amount, per: None, cap: None, chance: 1.0, cap_events: false, winter_only: false };
    if event == Event::DayStart {
        // The kingdom's ranks are shared out, a monarch's own pay that monarch.
        let k = r.rank(Owner::Crew, Banner::Sheaf) as f64 / n as f64 + r.rank(Owner::Player(p), Banner::Sheaf) as f64;
        if k > 0.0 {
            out.push(coins("sheaf ranks", Currency::Coin, At::Monarch, 0.5 * k));
        }
    }
    if event == Event::PortalCrumble && first {
        let t = r.threshold(r.kingdom_wide(Banner::Bounty));
        if t != Threshold::None {
            // Pass 2 (COINFALL-PASS-2 §7): `2 + island` per player, at the castle.
            out.push(coins("bounty raised", Currency::Coin, At::Castle, ((2 + island) * crew) as f64));
        }
        if t == Threshold::Full {
            out.push(coins("bounty full", Currency::Gem, At::Castle, 1.0));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{FieldTable, SetKind};
    use crate::engine::{Choice, SlotKind};
    use crate::rng::Rng;
    use crate::rules::{Rules, Step};

    /// Launch writs the loader honours (COINFALL-PASS-2 §5).
    const LIVE_POOL: usize = 83;

    fn pool() -> Vec<Card> {
        crate::pack::builtin(&FieldTable::builtin()).cards.into_iter().filter(|c| c.set == SetKind::Launch && playable(c).is_ok()).collect()
    }
    fn reign() -> Reign {
        Reign::new(pool(), 1, Step::Dusk, 3, Rules::default())
    }
    fn give(r: &mut Reign, id: &str, n: u32) {
        let c = r.index_of(id).unwrap_or_else(|| panic!("{id} not in the pool"));
        for _ in 0..n {
            r.grant(Owner::Player(0), c).unwrap_or_else(|| panic!("{id}: no more seals"));
        }
    }
    fn plan(r: &Reign, now: Now, class: &str, field: &str) -> Option<FieldPlan> {
        field_plans(r, 0, now).into_iter().find(|f| f.class == class && f.field == field)
    }

    /// The in-game pool: which writs are in, and that solo screens of both tiers always fill
    /// with their own tier over a long reign, as with the whole pack.
    #[test]
    fn the_in_game_pool_never_runs_dry() {
        let p = pool();
        for out in ["greeds_wager", "kindly_crown", "oath_of_spear_and_shield"] {
            assert!(!p.iter().any(|c| c.id == out), "{out} must stay out");
        }
        assert_eq!(p.len(), LIVE_POOL);
        assert!(crate::pack::standing_supply_issues(&p, None).is_empty());
        let mut r = Reign::new(p, 1, Step::Dusk, 21, Rules::default());
        let mut rng = Rng::new(4);
        for _ in 0..25 {
            r.start_island();
            for _ in 0..6 {
                r.dawn(true);
                r.open_draft();
                while let Some(s) = r.screens().first().cloned() {
                    assert_eq!(s.offers.len(), s.size, "island {}", r.island());
                    assert!(s.tier == crate::engine::ScreenTier::Crown || s.offers.iter().all(|o| o.kind != SlotKind::Fill));
                    r.pick(s.id, Choice::Offer(rng.below(s.offers.len()))).unwrap();
                }
            }
        }
        assert!(edge_ranks(&r, 0) > 0);
    }

    #[test]
    fn writs_add_up_inside_their_caps() {
        let mut r = reign();
        give(&mut r, "fletchers_due", 1);
        let f = plan(&r, Now::default(), "Archer", "_cooldownReduction").unwrap();
        assert!((f.value(0.0, false, 0.0) - 0.15).abs() < 1e-9);
        give(&mut r, "fletchers_due", 1);
        assert!((plan(&r, Now::default(), "Archer", "_cooldownReduction").unwrap().value(0.1, false, 0.0) - 0.40).abs() < 1e-9);
        // Steed stamina: 0.7^3 x 0.75 is 0.257; two Deep Breaths push it past the x0.25 floor.
        give(&mut r, "long_stride", 3);
        give(&mut r, "deep_breath", 2);
        assert_eq!(plan(&r, Now::default(), "Steed", "runStaminaRate").unwrap().mul, 0.25);
        // A recovery rate grows by the share a drain shrinks by.
        let f = plan(&r, Now::default(), "Steed", "walkStaminaRate").unwrap();
        assert!((f.value(0.1, false, 0.0) - 0.175).abs() < 1e-9 && (f.value(-0.1, false, 0.0) + 0.025).abs() < 1e-9);
        // A value bound (0.6) never lowers the game's own value.
        give(&mut r, "bowyers_charter", 1);
        let f = plan(&r, Now::default(), "Archer", "perfectArrowProbability").unwrap();
        assert_eq!((f.value(0.5, false, 0.0), f.value(0.9, false, 0.0)), (0.6, 0.9));
        // Ints round half up.
        give(&mut r, "quick_mortar", 1);
        assert_eq!(plan(&r, Now::default(), "Wall", "repairRate").unwrap().value(1.0, true, 0.0), 2.0);
    }

    #[test]
    fn windows_open_and_close() {
        let mut r = reign();
        give(&mut r, "red_sky_embers", 1);
        let moon = Now { red_moon: true, night: true, winter: false, ..Now::default() };
        assert_eq!(plan(&r, moon, "Arrow", "isFireArrow").unwrap().set, Some(1.0));
        assert!(plan(&r, Now { red_moon: false, night: true, winter: false, ..Now::default() }, "Arrow", "isFireArrow").is_none());
        // Day and night windows (no writ uses them since pass 2 cut Moonlit Pace and Sunlit Road).
        let night = Now { red_moon: false, night: true, winter: false, ..Now::default() };
        assert_eq!((window(Event::Dusk, Event::DayStart, night), window(Event::DayStart, Event::Dusk, night)), (Some(true), Some(false)));
    }

    #[test]
    fn thresholds_and_ranks() {
        let mut r = reign();
        for id in ["fletchers_due", "light_quivers", "stand_fast"] {
            give(&mut r, id, 1);
        }
        assert_eq!(plan(&r, Now::default(), "Archer", "coinPickupRange").unwrap().mul, 2.0);
        assert!(plan(&r, Now::default(), "Arrow", "hitDamage").is_none());
        give(&mut r, "steady_hand", 1);
        give(&mut r, "tall_watch", 1);
        let f = plan(&r, Now::default(), "Arrow", "hitDamage").unwrap();
        assert_eq!(f.value(1.0, true, 0.99), 2.0, "Yew Full: arrow damage +1");
        // Ranks have no ceiling: 60 seals of a standing writ keep adding damage.
        give(&mut r, "light_quivers", 60);
        let k = ranks(&r, 0, Banner::Yew);
        assert!(k >= 25, "{k}");
        let f = plan(&r, Now::default(), "Arrow", "hitDamage").unwrap();
        assert!((f.edge - (1.0 + 0.1 * k as f64)).abs() < 1e-9);
        let part = f.edge.fract();
        assert_eq!(f.value(1.0, true, part + 0.01) + 1.0, f.value(1.0, true, part - 0.01), "the fraction is a chance");
        // Saddle ranks feed the Crown's Edge, so knights gain too.
        give(&mut r, "proud_rearing", 40);
        assert!(plan(&r, Now::default(), "Knight", "_attackDamage").unwrap().from.contains(&"crown's edge".to_string()));
    }

    #[test]
    fn event_payouts_grow_with_seals() {
        let mut r = reign();
        give(&mut r, "dawn_alms", 2);
        give(&mut r, "tithe_barn", 1);
        give(&mut r, "blessed_furrow", 1);
        let p = payouts(&r, 0, Event::DayStart);
        assert_eq!(p.len(), 3);
        // Pauper's Dawn at seal 2 on island 1: up to 12 + 3, only when broke (10), 4 an island.
        let alms = p.iter().find(|x| x.key == "dawn_alms#0").unwrap();
        assert_eq!((alms.reward, alms.cap, alms.cap_events), (Reward::TopUp { to: 15, at_most: Some(10) }, Some((4, CapPer::Island)), true));
        // The granary (pass 2 V6): a winter dawn opens a quarter; harvests fill it.
        let barn = p.iter().find(|x| x.key == "tithe_barn#4").unwrap();
        assert!(barn.winter_only && barn.reward == Reward::Release { share: 0.25 });
        let store = payouts(&r, 0, Event::Harvest);
        assert_eq!((store[0].reward, store[0].amount), (Reward::Store { blessed: 3, cap: 30 }, 1.0));
        assert!(p.iter().any(|x| x.reward == Reward::Empower(FarmTarget::Nearest)));
        assert!(payouts(&r, 0, Event::Dusk).is_empty());
    }

    /// Three players: the host's plan has the kingdom's writs once and everyone's area writs and
    /// ranks; a monarch's own plan has only their own steed and purse.
    #[test]
    fn each_side_applies_its_own() {
        let mut r = Reign::new(pool(), 3, Step::Dusk, 3, Rules::default());
        let give = |r: &mut Reign, p: usize, id: &str, n: u32| {
            let c = r.index_of(id).unwrap();
            for _ in 0..n {
                r.grant(Owner::Player(p), c).unwrap();
            }
        };
        give(&mut r, 1, "long_stride", 1);
        give(&mut r, 0, "fletchers_due", 1);
        let now = Now::default();
        let has = |v: &[FieldPlan], c: &str, f: &str| v.iter().any(|p| p.class == c && p.field == f);
        let mine = owner_plans(&r, 1, now);
        assert!(has(&mine, "Steed", "runStaminaRate") && !has(&mine, "Archer", "_cooldownReduction"), "{mine:?}");
        assert!(owner_plans(&r, 2, now).is_empty(), "slot 1's writ is slot 1's only");
        let host = field_plans(&r, 0, now);
        assert!(has(&host, "Archer", "_cooldownReduction") && !has(&host, "Steed", "runStaminaRate"));
        // Ranks of every present player feed the realm's axes once each; a leaver's go.
        give(&mut r, 1, "proud_rearing", 40);
        give(&mut r, 2, "proud_rearing", 40);
        let edge = |r: &Reign| field_plans(r, 0, now).into_iter().find(|f| f.class == "Knight" && f.field == "_attackDamage").map_or(0.0, |f| f.edge);
        let k = r.rank(Owner::Player(1), Banner::Saddle) + r.rank(Owner::Player(2), Banner::Saddle);
        assert!(k > 0 && (edge(&r) - 0.05 * k as f64).abs() < 1e-9);
        assert!((edge(&r) - 0.05 * edge_ranks(&r, 1) as f64).abs() > 1e-9);
        r.unseat(2);
        assert!((edge(&r) - 0.05 * r.rank(Owner::Player(1), Banner::Saddle) as f64).abs() < 1e-9);
        // Every field a plan can hold has a side, and the monarch's classes are the owner's.
        for (c, f) in [("Player", "overflowCoinsWaterProbability"), ("Wallet", "TotalCapacity"), ("SteedAbility", "_cooldown")] {
            assert!(owner_side(c, f), "{c}.{f}");
        }
    }

    /// Kingdom payouts reach each monarch once, castle and realm ones come once in all.
    #[test]
    fn payouts_are_shared_once() {
        let mut r = Reign::new(pool(), 3, Step::Dusk, 3, Rules::default());
        for id in ["tithe_barn", "harvest_feast", "gem_hound", "breakers_share", "portal_breakers"] {
            let c = r.index_of(id).unwrap();
            r.grant(Owner::Player(1), c).unwrap();
        }
        r.unseat(0);
        let at = |e: Event| (1..3).map(|p| payouts(&r, p, e)).collect::<Vec<_>>();
        let barn = at(Event::Harvest);
        assert_eq!((barn[0].len(), barn[1].len()), (1, 0), "the granary is the kingdom's: once");
        assert_eq!(barn[0][0].reward, Reward::Store { blessed: 6, cap: 60 }, "sized for 2 players");
        let feast = at(Event::SeasonAutumn);
        assert_eq!((feast[0].len(), feast[1].len()), (1, 0), "every field is blessed once");
        let portal = at(Event::PortalCrumble);
        assert!(portal[0].iter().any(|p| p.key == "bounty raised"), "{portal:?}");
        assert!(portal[1].iter().all(|p| p.key == "gem_hound#0"), "{portal:?}");
    }

    /// Pass 2 V9: the cards of the vagrant build are draftable, and Hand-Me-Downs' numbers.
    #[test]
    fn vagrant_writs_are_playable() {
        let mut r = Reign::new(pool(), 2, Step::Dusk, 3, Rules::default());
        for id in ["ragged_riders", "poorhouse", "hand_me_downs"] {
            assert_eq!(playable(r.card(r.index_of(id).unwrap())), Ok(()), "{id}");
        }
        assert_eq!(recruit_tools(&r), None);
        let c = r.index_of("hand_me_downs").unwrap();
        r.grant(Owner::Player(1), c).unwrap();
        let t = recruit_tools(&r).unwrap();
        assert_eq!((t.tools.len(), t.chance, t.cap), (3, 0.3, 2), "3 a day, shared by 2 players, rounded up");
        r.grant(Owner::Player(1), c).unwrap();
        assert_eq!(recruit_tools(&r).unwrap().cap, 3, "seal 2: 6 a day for 2 players");
        let c = r.index_of("ragged_riders").unwrap();
        for s in 1..=3 {
            r.grant(Owner::Player(1), c).unwrap();
            assert_eq!(crate::ragged::capacity(crate::crew::plan(&r, 1)[&crate::card::CrewKind::RaggedRiders]), 2 * s);
        }
        assert!(!crate::crew::plan(&r, 0).contains_key(&crate::card::CrewKind::RaggedRiders), "personal");
    }

    #[test]
    fn no_writs_change_nothing() {
        let r = reign();
        for now in [Now::default(), Now { red_moon: true, night: true, winter: false, ..Now::default() }] {
            assert!(field_plans(&r, 0, now).is_empty());
        }
        for e in EVENTS {
            assert!(payouts(&r, 0, e).is_empty());
        }
    }

    /// Pass 2 (COINFALL-PASS-2 V1, V2, V5): island-scaled castle piles per player, top-ups, a gem
    /// from the top seal only, tree bursts once for the kingdom, and the winter-only top-up.
    #[test]
    fn pass_two_payouts() {
        let mut r = Reign::new(pool(), 2, Step::Dusk, 3, Rules::default());
        let give = |r: &mut Reign, p: usize, id: &str, n: u32| {
            let c = r.index_of(id).unwrap_or_else(|| panic!("{id} not in the pool"));
            for _ in 0..n {
                r.grant(Owner::Player(p), c).unwrap();
            }
        };
        for _ in 0..3 {
            r.start_island();
        }
        assert_eq!(r.island(), 3);
        give(&mut r, 0, "breakers_share", 1);
        let b = payouts(&r, 0, Event::PortalCrumble).into_iter().find(|x| x.key == "breakers_share#0").unwrap();
        // 4 + 2 x island 3, for each of 2 players, at the castle; 3 portals an island.
        assert_eq!((b.amount, b.cap, b.cap_events, b.reward), (20.0, Some((3, CapPer::Island)), true, Reward::Currency { currency: Currency::Coin, at: At::Castle }));
        give(&mut r, 0, "breakers_share", 1);
        let b = payouts(&r, 0, Event::PortalCrumble).into_iter().find(|x| x.key == "breakers_share#0").unwrap();
        assert_eq!(b.amount, 30.0, "seal 2: (6 + 3 x 3) x 2 players");
        give(&mut r, 1, "moonspoil", 1);
        let m = payouts(&r, 1, Event::RedMoonClear);
        assert_eq!(m.iter().map(|x| x.amount).collect::<Vec<_>>(), vec![18.0], "seal 1: coins only, (3 + 2 x 3) x 2");
        give(&mut r, 1, "moonspoil", 1);
        let m = payouts(&r, 1, Event::RedMoonClear);
        assert_eq!(m.iter().map(|x| x.amount).collect::<Vec<_>>(), vec![18.0, 2.0], "seal 2: the same coins and a gem per player");
        give(&mut r, 1, "landfall_purse", 2);
        let l = payouts(&r, 1, Event::Land);
        assert_eq!(l[0].reward, Reward::TopUp { to: 40, at_most: None });
        give(&mut r, 1, "winter_stores", 1);
        let w = payouts(&r, 1, Event::DayStart).into_iter().find(|x| x.key == "winter_stores#0").unwrap();
        assert!(w.winter_only && w.reward == Reward::TopUp { to: 25, at_most: None });
        // Trees: a kingdom writ pays once, through the first present monarch.
        let c = r.index_of("twin_rings").unwrap();
        r.grant(Owner::Crew, c).unwrap();
        r.grant(Owner::Crew, c).unwrap();
        let t: Vec<_> = (0..2).map(|p| payouts(&r, p, Event::TreeFelled)).collect();
        assert_eq!((t[0].len(), t[1].len()), (1, 0));
        assert_eq!(t[0][0].reward, Reward::Trees { bursts: 1, min_each: 2, gem_chance: 0.0, gem_cap: 0 });
    }

    /// Ashen Vigil's archer cooldown sits outside the archer cooldown cap (pass 2).
    #[test]
    fn uncapped_writes_go_on_the_edge() {
        let mut r = reign();
        give(&mut r, "fletchers_due", 2);
        let c = r.index_of("ashen_vigil").unwrap();
        r.grant(Owner::Crew, c).unwrap();
        let moon = Now { red_moon: true, night: true, winter: false, ..Now::default() };
        let f = plan(&r, moon, "Archer", "_cooldownReduction").unwrap();
        assert!((f.add - 0.3).abs() < 1e-9 && (f.edge - 0.3).abs() < 1e-9, "{f:?}");
        assert!(plan(&r, Now::default(), "Archer", "_cooldownReduction").unwrap().edge == 0.0);
        // The banker's winter window.
        let c = r.index_of("moneylenders_favour").unwrap();
        r.grant(Owner::Crew, c).unwrap();
        let bank = |winter| plan(&r, Now { winter, ..Now::default() }, "Banker", "dailyInterest").unwrap();
        assert!((bank(false).value(0.07, false, 0.0) - 0.1).abs() < 1e-9 && (bank(true).value(0.07, false, 0.0) - 0.2).abs() < 1e-9);
    }

    /// The bag ladder (pass 2 V4): Deep Pockets by seal, Strongbox on top with its armour,
    /// Goldsmith's Press by seal; Plunder Sack and Siegebreaker's fill, Grudge Ledger repays.
    #[test]
    fn stash_plans_and_fills() {
        let mut r = reign();
        assert_eq!(stash_plan(&r, 0), StashPlan::default());
        for (seals, cap) in [(1, 12), (2, 25), (3, 40), (4, 60)] {
            give(&mut r, "deep_pockets", 1);
            assert_eq!(stash_plan(&r, 0).capacity, cap, "seal {seals}");
        }
        give(&mut r, "strongbox", 1);
        give(&mut r, "goldsmiths_press", 2);
        assert_eq!(stash_plan(&r, 0), StashPlan { capacity: 100, armour: 5, armour_hits: 8, press: 12, press_cap: 3 });
        for _ in 0..2 {
            r.start_island();
        }
        give(&mut r, "plunder_sack", 1);
        let c = r.index_of("siegebreakers_charter").unwrap();
        r.grant(Owner::Crew, c).unwrap();
        let p = payouts(&r, 0, Event::PortalCrumble);
        let sack = p.iter().find(|x| x.key == "plunder_sack#0").unwrap();
        assert_eq!((sack.reward, sack.amount, sack.cap), (Reward::Stash { grow: 15, else_castle: 0 }, 15.0, Some((4, CapPer::Reign))));
        let siege = p.iter().find(|x| x.key == "siegebreakers_charter#1").unwrap();
        assert_eq!((siege.reward, siege.amount), (Reward::Stash { grow: 0, else_castle: 10 }, 30.0), "20 + 5 x island 2");
        give(&mut r, "grudge_ledger", 1);
        let g = payouts(&r, 0, Event::DayStart).into_iter().find(|x| x.key == "grudge_ledger#0").unwrap();
        assert_eq!((g.reward, g.amount), (Reward::Repay { share: 0.5 }, 10.0), "at most 6 + 2 x island 2");
    }
}
