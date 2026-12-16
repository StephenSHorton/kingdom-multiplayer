//! Crew writs (docs/design/COINFALL-COOP-CARDS.md §3): their numbers by seal and the rules the
//! loader's crew module asks, pure. No game access, no clock of its own: times are passed in.
//!
//! - **Common Purse** #142: one pool on the host, sized by every present monarch's stash plus 15
//!   each; a daily draw limit beyond what a monarch put in (K14 amendment 1); refills batched into
//!   one payment per purse (amendment 5).
//! - **Rook Post** #150, **Even Keel** #152, **Hue and Cry** #154, **Raise the Roof** #151,
//!   **Two-Crown Siege** #156, **Lead Rein** #159: limits and shares below.
//! - **The signal** (§2.8): [`resolve`] reads the table top to bottom.

use crate::card::{CrewKind, Effect};
use crate::engine::{Owner, Reign, Threshold};
use std::collections::BTreeMap;

/// Crew writs acting for monarch `p`, with their seals: the kingdom's and `p`'s own.
pub fn plan(r: &Reign, p: usize) -> BTreeMap<CrewKind, u32> {
    let mut m = BTreeMap::new();
    let o = Owner::Player(p);
    let held = r.kingdom().iter().map(|c| (Owner::Crew, *c)).chain(r.hand(p).iter().map(|c| (o, *c)));
    for (h, c) in held {
        for e in &r.card(c).effects {
            if let Effect::Crew(k) = e {
                let s = r.seals(h, c);
                let e = m.entry(*k).or_insert(0);
                *e = (*e).max(s);
            }
        }
    }
    m
}

/// The highest seals of a crew writ anyone present (or the kingdom) holds, None if nobody does.
pub fn anyone(r: &Reign, k: CrewKind) -> Option<u32> {
    r.present().into_iter().filter_map(|p| plan(r, p).get(&k).copied()).max()
}

/// The Kin Banner's step for the crew (its writs are mostly the kingdom's).
pub fn kin(r: &Reign) -> Threshold {
    r.threshold(r.kingdom_wide(crate::card::Banner::Kin))
}

/// Kin Raised: every crew distance ×1.25 (§2.9).
pub fn reach(r: &Reign) -> f32 {
    if kin(r) == Threshold::None {
        1.0
    } else {
        1.25
    }
}

/// `max(2, ⌈N/3⌉)` monarchs, or the one there is (§2.3).
pub fn crowd(n: usize) -> usize {
    if n <= 1 {
        1
    } else {
        2.max(n.div_ceil(3))
    }
}

fn by_seal<T: Copy>(v: &[T], seals: u32) -> T {
    v[(seals.max(1) as usize - 1).min(v.len() - 1)]
}

// ------------------------------------------------------------------ Common Purse

/// Room each monarch adds to the pool, and the solo fallback's extra stash.
pub const PURSE_EACH: u32 = 15;
/// A purse at or below this is refilled up to [`REFILL_TO`], as the stash does (pass 2 C2).
pub const REFILL_BELOW: u32 = 30;
pub const REFILL_TO: u32 = 35;

/// The pool's size: every present monarch's own stash capacity plus 15 each.
pub fn pool_capacity(stashes: &[u32]) -> u32 {
    stashes.iter().map(|s| s + PURSE_EACH).sum()
}

/// What a monarch may draw today beyond what they put in today: `15 + 5·island`.
pub fn draw_limit(island: u32) -> u32 {
    15 + 5 * island.max(1)
}

/// Draw room left today.
pub fn draw_room(deposits: u32, draws: u32, island: u32) -> u32 {
    (deposits + draw_limit(island)).saturating_sub(draws)
}

/// One batched refill: what the pool pays a purse now, 0 when it holds more than 30.
pub fn refill(purse: u32, pool: u32, room: u32) -> u32 {
    if purse > REFILL_BELOW {
        0
    } else {
        (REFILL_TO - purse).min(pool).min(room)
    }
}

/// What a leaver takes to the bench: what they put in less what they drew, at most their share.
pub fn leave_share(deposits: u32, draws: u32, pool: u32, present: usize) -> u32 {
    deposits.saturating_sub(draws).min(pool / present.max(1) as u32)
}

// ------------------------------------------------------------------ Rook Post

/// Coins one rook carries (seal 2: 15), a day's sending, and the gap between sends.
pub fn rook_load(seals: u32) -> u32 {
    by_seal(&[10, 15], seals)
}
pub const ROOK_DAILY: u32 = 40;
pub const ROOK_SOLO_DAILY: u32 = 10;
pub const ROOK_GAP_MS: u64 = 8000;
/// The rook waits on the steed's head this long for coins.
pub const ROOK_OPEN_MS: u64 = 4000;
/// Within this of a tower (seal 2: of a wall too), more than [`ROOK_CASTLE`] from the castle.
pub const ROOK_PERCH: f32 = 3.0;
pub const ROOK_CASTLE: f32 = 4.0;
/// World units a second.
pub const ROOK_SPEED: f32 = 14.0;
/// By night a rook outside the walls is taken 1 time in 4.
pub const ROOK_NIGHT_LOSS: f64 = 0.25;

/// What a rook called now may take: nothing while the last one is on its way (`since` = the time
/// since it was called) or when the day's sends are used up. With nothing to take a tower is no
/// perch, so the press goes on down the table instead of being swallowed.
pub fn rook_takes(seals: u32, sent: u32, solo: bool, since: Option<u64>) -> u32 {
    if since.is_some_and(|t| t < ROOK_GAP_MS) {
        return 0;
    }
    rook_load(seals).min(if solo { ROOK_SOLO_DAILY } else { ROOK_DAILY }.saturating_sub(sent))
}

/// The flight's time.
pub fn rook_ms(from: f32, to: f32) -> u64 {
    (((to - from).abs() / ROOK_SPEED) * 1000.0).ceil() as u64 + 300
}

/// Who a rook flies to: the nearest crewmate the sender faces, else the nearest one.
pub fn rook_to(from: f32, facing: i32, others: &[(usize, f32)]) -> Option<usize> {
    let d = |x: &(usize, f32)| (x.1 - from).abs();
    let ahead = others.iter().filter(|o| facing != 0 && (o.1 - from) * facing as f32 >= 0.0).min_by(|a, b| d(a).total_cmp(&d(b)));
    ahead.or_else(|| others.iter().min_by(|a, b| d(a).total_cmp(&d(b)))).map(|o| o.0)
}

// ------------------------------------------------------------------ Even Keel

/// Each giver gives at most this; nothing moves when every purse is within [`KEEL_SLACK`] of the mean.
pub const KEEL_MAX_GIVE: u32 = 20;
pub const KEEL_SLACK: u32 = 5;
/// The solo fallback: a top-up to this at landfall.
pub const KEEL_SOLO_TOP_UP: u32 = 12;

/// Who gives what: `min(bag − mean, 20)` from every purse over the mean. Empty when all are close.
pub fn keel_levies(purses: &[(usize, u32)]) -> Vec<(usize, u32)> {
    if purses.len() < 2 {
        return vec![];
    }
    let mean = purses.iter().map(|p| p.1 as f64).sum::<f64>() / purses.len() as f64;
    if purses.iter().all(|p| (p.1 as f64 - mean).abs() <= KEEL_SLACK as f64) {
        return vec![];
    }
    let m = mean.floor() as u32;
    purses.iter().filter(|p| p.1 > m).map(|p| (p.0, (p.1 - m).min(KEEL_MAX_GIVE))).filter(|p| p.1 > 0).collect()
}

/// Shares `total` coins out to the purses under the mean, poorest first, each up to the mean.
pub fn keel_pays(purses: &[(usize, u32)], total: u32) -> Vec<(usize, u32)> {
    if purses.is_empty() {
        return vec![];
    }
    let mean = (purses.iter().map(|p| p.1 as u64).sum::<u64>() / purses.len() as u64) as u32;
    let mut poor: Vec<(usize, u32)> = purses.iter().filter(|p| p.1 < mean).copied().collect();
    poor.sort_by_key(|p| (p.1, p.0));
    let mut left = total;
    let mut out: Vec<(usize, u32)> = Vec::new();
    // Level from the bottom, one coin at a time to the poorest, so it evens out.
    let mut have: Vec<u32> = poor.iter().map(|p| p.1).collect();
    while left > 0 {
        let Some(i) = (0..have.len()).filter(|i| have[*i] < mean).min_by_key(|i| (have[*i], *i)) else { break };
        have[i] += 1;
        left -= 1;
    }
    for (i, p) in poor.iter().enumerate() {
        if have[i] > p.1 {
            out.push((p.0, have[i] - p.1));
        }
    }
    // Coins nobody under the mean needs go to the poorest (none is ever lost).
    if left > 0 {
        let first = poor.first().map(|p| p.0).or_else(|| purses.iter().min_by_key(|p| p.1).map(|p| p.0)).unwrap_or(0);
        match out.iter_mut().find(|o| o.0 == first) {
            Some(o) => o.1 += left,
            None => out.push((first, left)),
        }
    }
    out
}

// ------------------------------------------------------------------ Hue and Cry

/// How long an alarm lasts (seal 2: 15 s) and the answering steeds' speed.
pub fn alarm_ms(seals: u32) -> u64 {
    by_seal(&[10_000, 15_000], seals)
}
pub fn alarm_speed(seals: u32) -> f64 {
    by_seal(&[1.25, 1.4], seals)
}
/// One alarm per victim per 20 s; for the crew, a new alarm only 8 s after the last one closed (K13).
pub const ALARM_VICTIM_GAP_MS: u64 = 20_000;
pub const ALARM_CREW_GAP_MS: u64 = 8_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Alarm {
    pub victim: usize,
    pub x: f32,
    pub until: u64,
}

/// The crew's alarms: at most one open at a time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Alarms {
    pub open: Option<Alarm>,
    closed_at: Option<u64>,
    last_for: BTreeMap<usize, u64>,
    pub raised: u32,
    pub refused: u32,
}

impl Alarms {
    /// Closes an alarm whose time is up (or whose victim left).
    pub fn tick(&mut self, now: u64, present: &[usize]) {
        if let Some(a) = self.open {
            if now >= a.until || !present.contains(&a.victim) {
                self.open = None;
                self.closed_at = Some(now.min(a.until));
            }
        }
    }
    /// A crown struck at `x`: opens an alarm if the limits allow. True = opened.
    pub fn hit(&mut self, victim: usize, x: f32, now: u64, ms: u64) -> bool {
        let victim_ok = self.last_for.get(&victim).is_none_or(|t| now.saturating_sub(*t) >= ALARM_VICTIM_GAP_MS);
        let crew_ok = self.open.is_none() && self.closed_at.is_none_or(|t| now.saturating_sub(t) >= ALARM_CREW_GAP_MS);
        if !(victim_ok && crew_ok) {
            self.refused += 1;
            return false;
        }
        self.last_for.insert(victim, now);
        self.open = Some(Alarm { victim, x, until: now + ms });
        self.raised += 1;
        true
    }
}

/// Whether a monarch at `x`, moving `dir` (-1, 0, 1), answers an alarm at `target`.
pub fn answering(x: f32, dir: i32, target: f32) -> bool {
    dir != 0 && (target - x).abs() > 1.0 && (target - x).signum() as i32 == dir
}

// ------------------------------------------------------------------ Two-Crown Siege

pub const SIEGE_RADIUS: f32 = 15.0;
pub const SIEGE_REWARD_RADIUS: f32 = 20.0;
/// Knights' `_portalDamage` while the siege counts (inside its ×3 cap group).
pub const SIEGE_PORTAL_MUL: f64 = 1.5;

/// The monarchs (by seat) within `r` of the portal at `portal`.
pub fn near(monarchs: &[(usize, f32)], at: f32, r: f32) -> Vec<usize> {
    monarchs.iter().filter(|m| (m.1 - at).abs() <= r).map(|m| m.0).collect()
}

// ------------------------------------------------------------------ Raise the Roof

/// Co-funded builds a day (seal 2: 5), the reach, and a wall's extra hit points.
pub fn roof_per_day(seals: u32) -> u32 {
    by_seal(&[3, 5], seals)
}
pub const ROOF_REACH: f32 = 4.0;
pub const ROOF_WALL_BONUS: f32 = 0.2;

// ------------------------------------------------------------------ Lead Rein

/// The follower stays this far behind the leader; past [`REIN_BREAK`] the rein breaks.
pub const REIN_GAP: f32 = 1.5;
pub const REIN_HITCH: f32 = 2.0;
pub const REIN_BREAK: f32 = 6.0;
/// A follower who holds a direction this long unhitches.
pub const REIN_LET_GO_MS: u64 = 300;
/// At most two followers per leader; the follower's purse pays at most 30 a day, kept at 6.
pub const REIN_FOLLOWERS: usize = 2;
pub const REIN_DAILY: u32 = 30;
pub const REIN_FLOOR: u32 = 6;
pub const REIN_SHAKEN_MS: u64 = 60_000;
/// The leader's stamina drain per follower.
pub const REIN_DRAIN: f64 = 1.15;

/// Where a follower steers: 1.5 behind the leader.
pub fn rein_target(leader: f32, facing: i32) -> f32 {
    leader - REIN_GAP * facing.signum() as f32
}

/// What the follower's purse pays back for a leader's payment of `paid`.
pub fn rein_pay(paid: u32, follower_purse: u32, paid_today: u32) -> u32 {
    paid.min(follower_purse.saturating_sub(REIN_FLOOR)).min(REIN_DAILY.saturating_sub(paid_today))
}

/// A run of drops in a leader's purse: what it held before the first, when that was, and when it
/// last changed. What was paid is the net loss at the end: a build let go half paid gives its
/// coins back, and the follower owes nothing for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReinRun {
    pub before: u32,
    pub first: u64,
    pub last: u64,
}

/// The leader's purse went from `was` to `is`: opens or prolongs the run.
pub fn rein_run(run: Option<ReinRun>, was: u32, is: u32, now: u64) -> Option<ReinRun> {
    match run {
        Some(r) if is != was => Some(ReinRun { last: now, ..r }),
        None if is < was => Some(ReinRun { before: was, first: now, last: now }),
        r => r,
    }
}

/// How long a leader's purse must be quiet before its drops count as a payment. Longer than a
/// client's word about its bag takes to come (0.5 s between tells).
pub const REIN_SETTLE_MS: u64 = 1500;

/// Whether a run of drops (`first` to `last`) in a leader's purse was a payment: None = wait.
/// `other` = when that purse last lost coins some other way (a bag that spilled, a hit, a rook,
/// a levy): a run that touches it is never charged to the follower.
pub fn rein_settles(first: u64, last: u64, other: Option<u64>, now: u64) -> Option<bool> {
    if now < last + REIN_SETTLE_MS {
        return None;
    }
    Some(other.is_none_or(|t| t + REIN_SETTLE_MS < first))
}

// ------------------------------------------------------------------ the signal (§2.8)

/// Signals closer together than this from one monarch are one.
pub const SIGNAL_COOLDOWN_MS: u64 = 1000;

/// What the host knows about a signal's monarch when it resolves it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SignalAt {
    /// Leads a rein (shakes off its followers).
    pub leader: bool,
    /// Within reach of a build under way with another crowned monarch at it (Raise the Roof).
    pub roof: bool,
    /// Within the perch of a tower (or a wall at seal 2) inside the walls, away from the castle.
    pub perch: bool,
    /// Directly behind a walking crewmate (Lead Rein).
    pub behind: Option<usize>,
    /// Outside the walls with no crewmate within 12 u (Lead Rein's solo walk home).
    pub alone_outside: bool,
    /// Has a line in the water (Royal Angler).
    pub line_out: bool,
    /// Stands still somewhere a line can go out.
    pub standing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    ShakeOff,
    Roof,
    Rook,
    Hitch(usize),
    WalkHome,
    /// Royal Angler: the line comes in, or goes out.
    PutAway,
    Cast,
    /// Nothing here: the steed rears, nothing else.
    Nothing,
}

/// The table, top to bottom, for the writs `held` (those acting for the signal's monarch).
pub fn resolve(at: SignalAt, held: &BTreeMap<CrewKind, u32>) -> Use {
    let has = |k| held.contains_key(&k);
    // First, so a second press never opens a rook or a roof.
    if at.line_out {
        return Use::PutAway;
    }
    if has(CrewKind::LeadRein) && at.leader {
        return Use::ShakeOff;
    }
    if has(CrewKind::RaiseTheRoof) && at.roof {
        return Use::Roof;
    }
    if has(CrewKind::RookPost) && at.perch {
        return Use::Rook;
    }
    if has(CrewKind::LeadRein) {
        if let Some(l) = at.behind {
            return Use::Hitch(l);
        }
    }
    if has(CrewKind::RoyalAngler) && at.standing {
        return Use::Cast;
    }
    if has(CrewKind::LeadRein) && at.alone_outside {
        return Use::WalkHome;
    }
    Use::Nothing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_common_purse_pool_refills_in_one_payment_within_the_draw_limit() {
        assert_eq!(pool_capacity(&[40, 0, 12]), 40 + 12 + 3 * 15);
        assert_eq!(draw_limit(1), 20);
        assert_eq!(draw_limit(3), 30);
        assert_eq!(draw_room(10, 25, 1), 5, "put in 10, may draw 10 + 20");
        assert_eq!(draw_room(0, 40, 2), 0);
        assert_eq!(refill(31, 100, 100), 0, "above 30 nothing");
        assert_eq!(refill(30, 100, 100), 5);
        assert_eq!(refill(0, 100, 100), 35, "one batch to 35");
        assert_eq!(refill(0, 12, 100), 12, "the pool's coins");
        assert_eq!(refill(0, 100, 7), 7, "the draw limit");
        assert_eq!(leave_share(30, 10, 100, 2), 20);
        assert_eq!(leave_share(30, 10, 20, 2), 10, "at most the pool's share");
        assert_eq!(leave_share(5, 10, 100, 2), 0);
    }

    #[test]
    fn even_keel_moves_coins_toward_the_mean_and_mints_none() {
        assert!(keel_levies(&[(0, 50)]).is_empty(), "one purse: nothing");
        assert!(keel_levies(&[(0, 20), (1, 25), (2, 22)]).is_empty(), "within 5 of the mean");
        let purses = [(0, 70), (1, 0), (2, 20)];
        let levies = keel_levies(&purses);
        assert_eq!(levies, vec![(0, 20)], "mean 30: at most 20 from the rich");
        let total: u32 = levies.iter().map(|l| l.1).sum();
        let pays = keel_pays(&purses, total);
        assert_eq!(pays.iter().map(|p| p.1).sum::<u32>(), total, "none created or lost");
        assert_eq!(pays, vec![(1, 20)], "poorest first, up to the mean");
        let pays = keel_pays(&[(0, 50), (1, 10), (2, 12)], 18);
        assert_eq!(pays.iter().map(|p| p.1).sum::<u32>(), 18);
        assert_eq!(pays, vec![(1, 10), (2, 8)], "levelled from the bottom: both at 20");
        assert_eq!(keel_pays(&[(0, 10), (1, 10)], 4), vec![(0, 4)], "nobody under the mean: the poorest");
    }

    #[test]
    fn hue_and_cry_opens_one_alarm_at_a_time_with_gaps() {
        let mut a = Alarms::default();
        assert!(a.hit(1, 10.0, 0, alarm_ms(1)));
        assert!(!a.hit(2, 0.0, 500, 10_000), "one open at a time");
        a.tick(10_000, &[0, 1, 2]);
        assert_eq!(a.open, None);
        assert!(!a.hit(2, 0.0, 17_999, 10_000), "the crew waits 8 s after the close");
        assert!(a.hit(2, 0.0, 18_000, 10_000));
        a.tick(28_000, &[0, 1, 2]);
        assert!(!a.hit(2, 0.0, 37_000, 10_000), "victim 2 struck at 18 s: 20 s apart");
        assert!(a.hit(2, 0.0, 38_000, 10_000));
        let mut b = Alarms::default();
        assert!(b.hit(1, 0.0, 0, 10_000));
        b.tick(100, &[0, 2]);
        assert_eq!(b.open, None, "the victim left");
        assert!(!b.hit(1, 0.0, 8_100, 10_000), "the victim waits 20 s");
        assert!(b.hit(1, 0.0, 20_000, 10_000));
        assert_eq!((b.raised, b.refused), (2, 1));
        assert_eq!((a.raised, a.refused), (3, 3));
        assert_eq!(alarm_ms(2), 15_000);
        assert!(answering(0.0, 1, 10.0) && !answering(0.0, -1, 10.0) && !answering(0.0, 0, 10.0) && !answering(9.5, 1, 10.0));
    }

    #[test]
    fn crew_counts_and_rooks_go_to_the_right_crewmate() {
        assert_eq!((crowd(1), crowd(2), crowd(3), crowd(6), crowd(7), crowd(8)), (1, 2, 2, 2, 3, 3));
        assert_eq!(near(&[(0, 0.0), (1, 14.0), (2, -16.0)], 0.0, SIEGE_RADIUS), vec![0, 1]);
        let others = [(1, -30.0), (2, 50.0)];
        assert_eq!(rook_to(0.0, 1, &others), Some(2), "the one faced");
        assert_eq!(rook_to(0.0, -1, &others), Some(1));
        assert_eq!(rook_to(60.0, 1, &others), Some(2), "nobody ahead: the nearest");
        assert_eq!(rook_to(0.0, 1, &[]), None);
        assert_eq!((rook_load(1), rook_load(2)), (10, 15));
        assert_eq!(rook_ms(0.0, 14.0), 1300);
    }

    #[test]
    fn the_signal_table_reads_top_to_bottom() {
        let all: BTreeMap<CrewKind, u32> = [CrewKind::LeadRein, CrewKind::RaiseTheRoof, CrewKind::RookPost, CrewKind::RoyalAngler].into_iter().map(|k| (k, 1)).collect();
        let at = SignalAt { leader: true, roof: true, perch: true, behind: Some(2), alone_outside: true, line_out: false, standing: true };
        assert_eq!(resolve(SignalAt { line_out: true, ..at }, &all), Use::PutAway, "the second press is never a rook or a roof");
        assert_eq!(resolve(SignalAt { line_out: true, ..at }, &BTreeMap::new()), Use::PutAway, "also once the writ is gone");
        assert_eq!(resolve(at, &all), Use::ShakeOff);
        assert_eq!(resolve(SignalAt { leader: false, ..at }, &all), Use::Roof);
        assert_eq!(resolve(SignalAt { leader: false, roof: false, ..at }, &all), Use::Rook);
        assert_eq!(resolve(SignalAt { leader: false, roof: false, perch: false, ..at }, &all), Use::Hitch(2));
        assert_eq!(resolve(SignalAt { leader: false, roof: false, perch: false, behind: None, ..at }, &all), Use::Cast, "standing outside alone with both writs");
        assert_eq!(resolve(SignalAt { alone_outside: true, ..SignalAt::default() }, &all), Use::WalkHome, "riding");
        assert_eq!(resolve(SignalAt { standing: true, ..SignalAt::default() }, &[(CrewKind::LeadRein, 1)].into()), Use::Nothing, "no rod");
        let rook: BTreeMap<CrewKind, u32> = [(CrewKind::RookPost, 1)].into();
        assert_eq!(resolve(at, &rook), Use::Rook, "only what is held");
        assert_eq!(resolve(SignalAt::default(), &rook), Use::Nothing);
        assert_eq!(rein_target(10.0, 1), 8.5);
        assert_eq!(rein_pay(10, 12, 0), 6, "the follower keeps 6");
        assert_eq!(rein_pay(10, 50, 25), 5, "30 a day");
    }

    /// A tower is a perch only while a rook can come: otherwise the press was swallowed, and an
    /// angler with Rook Post could never cast at a wall. While a send is left nothing changed.
    #[test]
    fn a_rook_that_cannot_come_gives_the_press_away() {
        assert_eq!(rook_takes(1, 0, false, None), 10);
        assert_eq!(rook_takes(2, 30, false, Some(ROOK_GAP_MS)), 10, "what is left of the day");
        assert_eq!(rook_takes(2, 0, true, None), 10, "alone: 10 a day");
        assert_eq!(rook_takes(2, ROOK_DAILY, false, None), 0);
        assert_eq!(rook_takes(2, 0, false, Some(ROOK_GAP_MS - 1)), 0, "not back yet");
    }

    #[test]
    fn a_leaders_run_counts_what_the_purse_really_lost() {
        let r = rein_run(None, 20, 18, 1000);
        assert_eq!(r, Some(ReinRun { before: 20, first: 1000, last: 1000 }));
        let r = rein_run(r, 18, 15, 1250);
        assert_eq!(rein_run(r, 15, 15, 1500), r, "quiet");
        let r = rein_run(r, 15, 20, 1750).unwrap();
        assert_eq!((r.before - 20, r.last), (0, 1750), "let go: the coins came back, nothing is owed");
        assert_eq!(rein_run(None, 5, 9, 0), None);
    }

    #[test]
    fn a_leaders_spilled_coins_are_never_charged_to_the_follower() {
        assert_eq!(rein_settles(10_000, 10_500, None, 11_000), None, "not quiet yet");
        assert_eq!(rein_settles(10_000, 10_500, None, 12_000), Some(true));
        assert_eq!(rein_settles(10_000, 10_500, Some(10_200), 12_000), Some(false), "the bag spilled meanwhile");
        assert_eq!(rein_settles(10_000, 10_500, Some(11_000), 12_000), Some(false), "the client's word came late");
        assert_eq!(rein_settles(10_000, 10_500, Some(8_000), 12_000), Some(true), "an older spill");
    }
}
