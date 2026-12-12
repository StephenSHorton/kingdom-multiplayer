//! What the director buys with D (DIFFICULTY.md §3.1, §3.5, §5.2-§5.4): credit prices, kind
//! eligibility, first contact, conversions, elites, appends, overflow to quality, and the
//! seeded boss remainder roll.

use crate::config::{Tier, TierId};
use crate::night::NightType;
use crate::rng::{Rng, Stream};
use crate::threat::Category;

/// Build axes (`threat_tags`, §3.4) that counter-weighting reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Archer = 0,
    Tower = 1,
    Wall = 2,
    Economy = 3,
    Army = 4,
    Monarch = 5,
    Steed = 6,
}

impl Axis {
    pub const COUNT: usize = 7;
    pub const ALL: [Axis; 7] =
        [Axis::Archer, Axis::Tower, Axis::Wall, Axis::Economy, Axis::Army, Axis::Monarch, Axis::Steed];
}

/// Share of P from each axis, 0..=1 each.
pub type AxisShares = [f64; Axis::COUNT];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    // vanilla
    TrollWeak,
    ToughTroll,
    Squid,
    Stealer,
    Lurker,
    Crusher,
    Knight,
    Archer,
    Boss,
    BossWithStealer,
    Killer,
    Gauntlet,
    // new kinds (§5.2)
    Sapper,
    Pilferer,
    Shieldbearer,
    Splitter,
    Hookflyer,
    Slinger,
    Broodmother,
    DuskRunner,
}

impl Kind {
    pub const NEW: [Kind; 8] = [
        Kind::Sapper,
        Kind::Pilferer,
        Kind::Shieldbearer,
        Kind::Splitter,
        Kind::Hookflyer,
        Kind::Slinger,
        Kind::Broodmother,
        Kind::DuskRunner,
    ];

    /// Vanilla kinds the director may append (§3.5 step 4: never Stealers, never boss bodies).
    pub const APPENDABLE_VANILLA: [Kind; 7] =
        [Kind::TrollWeak, Kind::ToughTroll, Kind::Squid, Kind::Lurker, Kind::Crusher, Kind::Knight, Kind::Archer];

    /// Credit price (§3.1, §5.2). Bosses at level 0; each level costs [`BOSS_LEVEL_CREDITS`].
    pub fn credits(self) -> f64 {
        match self {
            Kind::TrollWeak => 1.0,
            Kind::ToughTroll => 5.0,
            Kind::Squid => 10.0,
            Kind::Stealer => 8.0,
            Kind::Lurker => 3.0,
            Kind::Crusher => 14.0,
            Kind::Knight => 6.0,
            Kind::Archer => 5.0,
            Kind::Boss => 35.0,
            Kind::BossWithStealer => 45.0,
            Kind::Killer => 50.0,
            Kind::Gauntlet => 55.0,
            Kind::Sapper => 4.0,
            Kind::Pilferer => 3.0,
            Kind::Shieldbearer => 12.0,
            Kind::Splitter => 8.0,
            Kind::Hookflyer => 14.0,
            Kind::Slinger => 7.0,
            Kind::Broodmother => 60.0,
            Kind::DuskRunner => 6.0,
        }
    }

    /// The vanilla kind a new kind is built on (Route A). Slinger uses the Archer blueprint where
    /// the game has one, else a TrollWeak; Dusk Runner is a troll at Stealer speed.
    pub fn base(self) -> Kind {
        match self {
            Kind::Sapper | Kind::Pilferer | Kind::DuskRunner => Kind::TrollWeak,
            Kind::Shieldbearer | Kind::Splitter => Kind::ToughTroll,
            Kind::Hookflyer => Kind::Squid,
            Kind::Slinger => Kind::Archer,
            Kind::Broodmother => Kind::Boss,
            k => k,
        }
    }

    pub fn is_new(self) -> bool {
        Kind::NEW.contains(&self)
    }

    /// `rules.rs` category for the vanilla count product. Greed Knight and Archer scale at the
    /// boss rate (DECISIONS 12, matching the game's own boss multiplier).
    pub fn category(self) -> Category {
        match self.base() {
            Kind::Stealer | Kind::BossWithStealer => Category::Stealer,
            Kind::Boss | Kind::Killer | Kind::Gauntlet | Kind::Knight | Kind::Archer => Category::Boss,
            _ => Category::Regular,
        }
    }

    /// Crown carriers stay vanilla (§3.5): never converted, never elite, never given levels.
    pub fn is_crown_carrier(self) -> bool {
        matches!(self, Kind::Stealer | Kind::BossWithStealer)
    }

    /// Boss bodies (the director adds bosses only as levels).
    pub fn is_boss(self) -> bool {
        matches!(self.base(), Kind::Boss | Kind::Killer | Kind::Gauntlet | Kind::BossWithStealer)
    }

    /// Kinds whose threat is a targeting or movement rule (Hollow Moon moves them earlier).
    pub fn is_behaviour(self) -> bool {
        matches!(self, Kind::Sapper | Kind::Pilferer | Kind::Hookflyer | Kind::Slinger | Kind::DuskRunner)
    }

    /// Live Greed a unit takes against `entity_cap`: a Splitter's 3 greedlings count too.
    pub fn bodies(self) -> u32 {
        if self == Kind::Splitter {
            4
        } else {
            1
        }
    }

    /// The axis a new kind counters (§3.5 table).
    pub fn counters(self) -> Option<Axis> {
        match self {
            Kind::Shieldbearer | Kind::Splitter => Some(Axis::Archer),
            Kind::Hookflyer => Some(Axis::Tower),
            Kind::Sapper | Kind::Slinger => Some(Axis::Wall),
            Kind::Pilferer => Some(Axis::Economy),
            Kind::Broodmother => Some(Axis::Army),
            Kind::DuskRunner => Some(Axis::Monarch),
            _ => None,
        }
    }

    /// Coin seekers that must never touch a crown or a monarch (§5.2).
    pub fn no_crown(self) -> bool {
        matches!(self, Kind::Pilferer | Kind::DuskRunner)
    }

    /// Default append weight (`[director.kinds.<id>] weight`). Provisional; Lurker is 0 because
    /// it exists only in its home biome (the caller raises it there).
    pub fn base_weight(self) -> f64 {
        match self {
            Kind::TrollWeak | Kind::ToughTroll => 1.0,
            Kind::Squid => 0.5,
            Kind::Crusher | Kind::Knight | Kind::Archer => 0.3,
            Kind::Lurker => 0.0,
            k if k.is_new() => 1.0,
            _ => 0.0,
        }
    }
}

/// Credits per director-bought boss level (§3.1: +15 per starting level).
pub const BOSS_LEVEL_CREDITS: f64 = 15.0;
/// Director boss levels per boss at most (§3.5 step 3: +1 or +2).
pub const BOSS_LEVEL_MAX: u8 = 2;

/// The earliest run night a new kind may appear on this step (§5.2), `None` if the step does
/// not allow it. Vanilla kinds are always eligible.
pub fn intro_night(k: Kind, t: &Tier) -> Option<u32> {
    let base: u32 = match k {
        Kind::Sapper => 5,
        Kind::Pilferer => 8,
        Kind::Shieldbearer => 14,
        Kind::Splitter => 18,
        Kind::Hookflyer => 24,
        Kind::Slinger => 30,
        Kind::Broodmother => 36,
        Kind::DuskRunner => {
            if t.id < TierId::Gloam {
                return None;
            }
            20
        }
        _ => return Some(0),
    };
    let shift = if k.is_behaviour() { t.behaviour_shift } else { 0 };
    Some(base.saturating_sub(shift).max(1))
}

/// Eligible tonight: past its intro night, and Broodmother only on a Surge or blood moon.
pub fn eligible(k: Kind, t: &Tier, n: u32, night: NightType) -> bool {
    match intro_night(k, t) {
        None => false,
        Some(i) if n < i => false,
        Some(_) => k != Kind::Broodmother || matches!(night, NightType::Surge { .. } | NightType::Blood),
    }
}

/// First contact (§5.3): a kind not yet seen is due on the first night at or after its intro,
/// unless a Surge falls within 2 nights of the intro point; then it waits for that Surge.
/// `next_surge` is the run night of the next planned Surge, if known.
pub fn first_contact_due(k: Kind, t: &Tier, n: u32, night: NightType, next_surge: Option<u32>) -> bool {
    if !eligible(k, t, n, night) {
        return false;
    }
    let intro = intro_night(k, t).unwrap_or(0);
    if matches!(night, NightType::Surge { .. }) {
        return true;
    }
    match next_surge {
        Some(s) if s > n && s <= intro + 2 => false,
        _ => true,
    }
}

/// Counter-weight (§3.5): `1 + 0.75 x share of P from the axis the kind counters`.
pub fn counter_weight(k: Kind, shares: &AxisShares) -> f64 {
    match k.counters() {
        Some(a) => 1.0 + 0.75 * shares[a as usize].clamp(0.0, 1.0),
        None => 1.0,
    }
}

/// The silhouette next to a writ's Tithe pips (§3.4): the first kind in its tag's §3.5 row that
/// is eligible on this step and night.
pub fn tag_silhouette(tag: Axis, t: &Tier, n: u32, night: NightType) -> Option<Kind> {
    let row: &[Kind] = match tag {
        Axis::Archer => &[Kind::Shieldbearer, Kind::Splitter],
        Axis::Tower => &[Kind::Hookflyer],
        Axis::Wall => &[Kind::Sapper, Kind::Slinger],
        Axis::Economy => &[Kind::Pilferer],
        Axis::Army => &[Kind::Broodmother],
        Axis::Monarch | Axis::Steed => &[Kind::DuskRunner],
    };
    row.first().copied().filter(|k| eligible(*k, t, n, night))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Modifier {
    Plated,
    Fleet,
    RampartBreaker,
    Gilded,
    Flameproof,
    Mending,
    Vengeful,
    Bannerbearer,
}

impl Modifier {
    pub const ALL: [Modifier; 8] = [
        Modifier::Plated,
        Modifier::Fleet,
        Modifier::RampartBreaker,
        Modifier::Gilded,
        Modifier::Flameproof,
        Modifier::Mending,
        Modifier::Vengeful,
        Modifier::Bannerbearer,
    ];

    /// The step that unlocks it (§5.4).
    pub fn from_tier(self) -> TierId {
        match self {
            Modifier::Plated | Modifier::Fleet | Modifier::RampartBreaker | Modifier::Gilded => TierId::Dusk,
            Modifier::Flameproof | Modifier::Mending => TierId::Gloam,
            Modifier::Vengeful => TierId::Blackwater,
            Modifier::Bannerbearer => TierId::HollowMoon,
        }
    }
}

pub fn modifiers_for(t: &Tier) -> Vec<Modifier> {
    Modifier::ALL.iter().copied().filter(|m| m.from_tier() <= t.id).collect()
}

/// Elite price multiplier (§3.5 step 3): x4 for one modifier, x12 for two, x30 for a champion;
/// a lone Gilded costs x3 (it is also a reward).
pub fn elite_mult(mods: &[Modifier]) -> f64 {
    match mods.len() {
        0 => 1.0,
        1 if mods[0] == Modifier::Gilded => 3.0,
        1 => 4.0,
        2 => 12.0,
        _ => 30.0,
    }
}

/// What making a unit elite costs the director: `(elite_mult - 1) x base`. The base unit is
/// already paid (in `W_v`, or as an append), as a conversion pays only `variant - base`.
pub fn elite_extra(mods: &[Modifier]) -> f64 {
    elite_mult(mods) - 1.0
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// A kind's first appearance, at the front of the wave (§5.3).
    FirstContact,
    /// A vanilla blueprint re-tagged as this kind (Route A, count-neutral).
    Convert { from: Kind },
    /// An existing unit made elite; `credits` is the extra over its base price.
    Elite { mods: Vec<Modifier> },
    /// Director levels on a vanilla boss.
    BossLevels { levels: u8 },
    /// An extra unit.
    Append,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Purchase {
    pub kind: Kind,
    pub action: Action,
    pub credits: f64,
    /// Bought after the entity cap ran out (overflow credits turned into elites).
    pub overflow: bool,
}

/// Inputs for one night's purchases.
#[derive(Clone, Debug)]
pub struct PurchaseIn<'a> {
    pub tier: &'a Tier,
    pub n: u32,
    pub night: NightType,
    /// D after banking (credits to spend).
    pub credits: f64,
    /// The vanilla wave GetEnemies returned, by kind.
    pub vanilla: &'a [(Kind, u32)],
    /// New kinds already met this run (they are in the weighted pool).
    pub seen: &'a [Kind],
    /// Run night of the next planned Surge, for first contact timing.
    pub next_surge: Option<u32>,
    pub shares: AxisShares,
    /// Live Greed room left under `entity_cap` once the vanilla wave stands.
    pub entity_room: u32,
    /// Extra append weight per kind (e.g. Lurker in its home biome), multiplied in.
    pub weight_override: &'a [(Kind, f64)],
    pub seed: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PurchasePlan {
    pub purchases: Vec<Purchase>,
    pub spent: f64,
    /// Credits left over: banked (§3.5 step 6).
    pub leftover: f64,
    /// Live Greed the director adds (first contacts, appends, Splitter greedlings).
    pub added_bodies: u32,
    /// Appends stopped because `entity_room` ran out.
    pub entity_cap_hit: bool,
    /// Kinds that made first contact tonight.
    pub first_contacts: Vec<Kind>,
}

struct Unit {
    kind: Kind,
    elite: bool,
    vanilla: bool,
}

/// Plan tonight's purchases in §3.5 order.
pub fn plan_purchases(x: &PurchaseIn) -> PurchasePlan {
    let t = x.tier;
    let mut rng = Rng::for_night(x.seed, x.n, Stream::Purchase);
    let total = x.credits.max(0.0);
    let mut budget = total;
    let mut room = x.entity_room;
    let mut out: Vec<Purchase> = Vec::new();
    let mut added = 0u32;
    let mut cap_hit = false;
    let mut contacts = Vec::new();
    let mut units: Vec<Unit> = Vec::new();
    for (k, c) in x.vanilla {
        for _ in 0..*c {
            units.push(Unit { kind: *k, elite: false, vanilla: true });
        }
    }
    let wt = |k: Kind| -> f64 {
        let mut w = k.base_weight() * counter_weight(k, &x.shares);
        for (o, m) in x.weight_override {
            if *o == k {
                w = m * counter_weight(k, &x.shares);
            }
        }
        w
    };

    // 1. first contact: one unit whenever D affords it (§5.3 promises the kind on its first
    //    eligible night), a second only while first contacts stay within 15% of D
    let fc_cap = 0.15 * total;
    let mut fc_spent = 0.0;
    for k in Kind::NEW {
        if x.seen.contains(&k) || !first_contact_due(k, t, x.n, x.night, x.next_surge) {
            continue;
        }
        // Broodmother is a converted vanilla boss: it needs one in the wave and costs the delta
        let cost = if k == Kind::Broodmother { k.credits() - Kind::Boss.credits() } else { k.credits() };
        let mut bought = 0;
        while bought < 2 && cost <= budget && (bought == 0 || fc_spent + cost <= fc_cap) {
            if k == Kind::Broodmother {
                match units.iter().position(|u| u.vanilla && u.kind == Kind::Boss) {
                    Some(i) => {
                        units[i].kind = k;
                        units[i].vanilla = false;
                    }
                    None => break,
                }
            } else {
                if k.bodies() > room {
                    break;
                }
                room -= k.bodies();
                added += k.bodies();
                units.insert(0, Unit { kind: k, elite: false, vanilla: false });
            }
            fc_spent += cost;
            budget -= cost;
            out.push(Purchase { kind: k, action: Action::FirstContact, credits: cost, overflow: false });
            bought += 1;
        }
        if bought > 0 {
            contacts.push(k);
        }
    }
    let pool: Vec<Kind> = Kind::NEW
        .iter()
        .copied()
        .filter(|k| (x.seen.contains(k) || contacts.contains(k)) && eligible(*k, t, x.n, x.night))
        .collect();

    // 2. conversions (count-neutral): up to convert_max of TrollWeak/ToughTroll; Broodmother
    //    re-tags a vanilla Boss
    let troll_count = units.iter().filter(|u| u.vanilla && matches!(u.kind, Kind::TrollWeak | Kind::ToughTroll)).count();
    let mut conv_left = (t.convert_max * troll_count as f64 + 1e-9).floor() as usize;
    let variants: Vec<Kind> =
        pool.iter().copied().filter(|k| matches!(k.base(), Kind::TrollWeak | Kind::ToughTroll | Kind::Boss)).collect();
    loop {
        let weights: Vec<f64> = variants
            .iter()
            .map(|k| {
                let delta = k.credits() - k.base().credits();
                let has_base = units.iter().any(|u| u.vanilla && u.kind == k.base());
                let extra = k.bodies() - 1;
                let capped = k.base() != Kind::Boss && conv_left == 0;
                if has_base && delta <= budget && extra <= room && !capped {
                    wt(*k)
                } else {
                    0.0
                }
            })
            .collect();
        let Some(i) = rng.pick_weighted(&weights) else { break };
        let k = variants[i];
        let ui = units.iter().position(|u| u.vanilla && u.kind == k.base()).expect("base unit");
        units[ui].kind = k;
        units[ui].vanilla = false;
        let delta = k.credits() - k.base().credits();
        budget -= delta;
        room -= k.bodies() - 1;
        added += k.bodies() - 1;
        if k.base() != Kind::Boss {
            conv_left -= 1;
        }
        out.push(Purchase { kind: k, action: Action::Convert { from: k.base() }, credits: delta, overflow: false });
    }

    // 3. elites, up to elite_share of the wave; bosses get levels instead
    let mods = modifiers_for(t);
    let elites_on = x.n >= t.elites_from_n;
    if elites_on {
        let cap = (t.elite_share * units.len() as f64 + 1e-9).floor() as usize;
        buy_elites(&mut rng, t, &mods, &mut units, &mut budget, cap, false, &mut out);
        for u in units.iter().filter(|u| u.kind.is_boss() && !u.kind.is_crown_carrier()) {
            let want = 1 + rng.below(BOSS_LEVEL_MAX as u64) as u8;
            let afford = (budget / BOSS_LEVEL_CREDITS + 1e-9).floor() as u8;
            let levels = want.min(afford);
            if levels == 0 {
                break;
            }
            let cost = levels as f64 * BOSS_LEVEL_CREDITS;
            budget -= cost;
            out.push(Purchase { kind: u.kind, action: Action::BossLevels { levels }, credits: cost, overflow: false });
        }
    }

    // 4. appends by weight, never Stealers or boss bodies; 5. overflow to quality
    let mut app_pool: Vec<Kind> = Kind::APPENDABLE_VANILLA.to_vec();
    app_pool.extend(pool.iter().copied().filter(|k| !k.is_boss()));
    app_pool.retain(|k| wt(*k) > 0.0);
    let priciest = app_pool.iter().map(|k| k.credits()).fold(0.0, f64::max);
    loop {
        if room == 0 {
            cap_hit = true;
            break;
        }
        let rich = priciest > 0.0 && budget >= 6.0 * priciest;
        let weights: Vec<f64> = app_pool
            .iter()
            .map(|k| {
                if k.credits() > budget || k.bodies() > room || (rich && k.credits() < 5.0) {
                    0.0
                } else {
                    wt(*k)
                }
            })
            .collect();
        let Some(i) = rng.pick_weighted(&weights) else {
            // nothing fits the room (only Splitters left) counts as a full cap
            if app_pool.iter().any(|k| k.credits() <= budget) {
                cap_hit = true;
            }
            break;
        };
        let k = app_pool[i];
        budget -= k.credits();
        room -= k.bodies();
        added += k.bodies();
        units.push(Unit { kind: k, elite: false, vanilla: false });
        out.push(Purchase { kind: k, action: Action::Append, credits: k.credits(), overflow: false });
    }
    // past entity_cap, the rest becomes elites alone (§7.2 "Live Greed")
    if cap_hit && elites_on {
        buy_elites(&mut rng, t, &mods, &mut units, &mut budget, usize::MAX, true, &mut out);
    }

    let spent = out.iter().map(|p| p.credits).sum::<f64>();
    PurchasePlan {
        purchases: out,
        spent,
        leftover: budget.max(0.0),
        added_bodies: added,
        entity_cap_hit: cap_hit,
        first_contacts: contacts,
    }
}

#[allow(clippy::too_many_arguments)]
fn buy_elites(
    rng: &mut Rng,
    t: &Tier,
    mods: &[Modifier],
    units: &mut [Unit],
    budget: &mut f64,
    cap: usize,
    overflow: bool,
    out: &mut Vec<Purchase>,
) {
    let mut made = units.iter().filter(|u| u.elite).count();
    let cheapest = if mods.contains(&Modifier::Gilded) { elite_extra(&[Modifier::Gilded]) } else { elite_extra(&[Modifier::Plated]) };
    while made < cap {
        let cands: Vec<usize> = (0..units.len())
            .filter(|i| {
                let u = &units[*i];
                !u.elite && !u.kind.is_crown_carrier() && !u.kind.is_boss() && u.kind.credits() * cheapest <= *budget
            })
            .collect();
        if cands.is_empty() || mods.is_empty() {
            return;
        }
        let ui = cands[rng.below(cands.len() as u64) as usize];
        let base = units[ui].kind.credits();
        let mut count = 1 + rng.below(t.max_mods.max(1) as u64) as usize;
        count = count.min(mods.len());
        let mut chosen = pick_mods(rng, mods, count);
        while base * elite_extra(&chosen) > *budget && chosen.len() > 1 {
            chosen.pop();
        }
        if base * elite_extra(&chosen) > *budget {
            // a lone Gilded (x3) is the cheapest elite
            if mods.contains(&Modifier::Gilded) {
                chosen = vec![Modifier::Gilded];
            }
            if base * elite_extra(&chosen) > *budget {
                return;
            }
        }
        let cost = base * elite_extra(&chosen);
        *budget -= cost;
        units[ui].elite = true;
        made += 1;
        out.push(Purchase { kind: units[ui].kind, action: Action::Elite { mods: chosen }, credits: cost, overflow });
    }
}

fn pick_mods(rng: &mut Rng, mods: &[Modifier], count: usize) -> Vec<Modifier> {
    let mut left: Vec<Modifier> = mods.to_vec();
    let mut out = Vec::new();
    while out.len() < count && !left.is_empty() {
        let i = rng.below(left.len() as u64) as usize;
        out.push(left.swap_remove(i));
    }
    out.sort();
    out
}

/// The boss remainder roll (§3.5): `AddEnemies` turns a float into an int; the director sets
/// the vanilla multiplier to the integer part and spawns one more with probability equal to
/// the fraction, on its own seeded stream (`run_seed XOR n`). Credits are charged at the
/// expected value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BossRoll {
    pub whole: u32,
    pub fraction: f64,
    pub extra: bool,
    /// `expected_count * credits per boss`.
    pub credits: f64,
}

pub fn boss_remainder(expected_count: f64, credits_each: f64, rng: &mut Rng) -> BossRoll {
    let x = expected_count.max(0.0);
    let whole = x.floor();
    let fraction = x - whole;
    let extra = fraction > 0.0 && rng.next_f64() < fraction;
    BossRoll { whole: whole as u32, fraction, extra, credits: x * credits_each }
}

/// The per-night remainder stream.
pub fn remainder_rng(run_seed: u64, n: u32) -> Rng {
    Rng::for_night(run_seed, n, Stream::Remainder)
}
