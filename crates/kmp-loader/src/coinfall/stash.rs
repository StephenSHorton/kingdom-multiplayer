//! The saddlebag stash and the hit ledger (docs/design/COINFALL-PASS-2.md V4, V7).
//!
//! - **Stash** (Deep Pockets, Strongbox, Plunder Sack, Goldsmith's Press): a pre-hook on
//!   `Player.CoinFellFromBag` catches a coin falling out of this machine's own monarch's full
//!   bag. While the stash has room the game's drop is skipped and the coin leaves the wallet
//!   (`Wallet.RemoveCurrency`), so it neither lands on the ground nor rolls into the river.
//!   Past the stash, Goldsmith's Press counts the spilled coins and turns each `press` of them
//!   into a gem, at most `press_cap` an island. By day, and not within 5 s of a hit, the stash
//!   refills a purse at 30 or less, one coin every 0.3 s, up to 35 (critique C2).
//! - **Armour** (Strongbox): a hit on an empty purse with `armour` coins in the stash puts them
//!   into the purse just before the game's own hit handler, which then knocks those out instead
//!   of the crown, at most `armour_hits` times a night (critique C7: only this monarch's coins).
//! - **Ledger** (Grudge Ledger): the same hook reads the purse before and after the game's hit
//!   handler; what went is written down by seat and paid back in part at dawn (V7). Host only:
//!   a co-op client's ledger is the host's to keep.
//!
//! - **Co-op** (docs/design/COINFALL-COOP-CARDS.md step 0): a client's monarch is hit on the host
//!   (run-1797208798), so the host spends that client's armour from the stash count the client
//!   reports (`STASH`), before the game's hit handler, into the host's copy of the purse; then it
//!   sends the client `HIT` (coins lost, armour spent). The client books the armour and stops its
//!   refill for 5 s, as a local hit does. Every hit the host sees goes into a queue for the crew
//!   writs (Hue and Cry, Lead Rein).
//! - **Common Purse** (`pooled`): the catch goes into the crew's pool on the host while the host's
//!   word says there is room; the refill is the host's (one payment per purse); armour spends this
//!   player's own balance in the pool.
//!
//! The vanilla bag type and its saved field are never touched. Counts live in the camp's caps
//! (`stash@0`, `grow@0`, `ledger@<seat>`), so they ride the sidecar with the rest.

use crate::coop::{invoke_inst, lock};
use crate::debug::{local_monarch, wallet_of};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::tick_ms;
use kmp_coinfall::effects::StashPlan;
use kmp_coinfall::ragged as rules;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

const REFILL_BELOW: u32 = 30;
const REFILL_TO: u32 = 35;
const REFILL_MS: u64 = 300;
const AFTER_HIT_MS: u64 = 5000;

static PLAN: Mutex<StashPlan> = Mutex::new(StashPlan { capacity: 0, armour: 0, armour_hits: 0, press: 0, press_cap: 0 });
static CAPACITY: AtomicU32 = AtomicU32::new(0);
static COINS: AtomicU32 = AtomicU32::new(0);
/// Room Plunder Sack sewed on, this reign.
static GROWN: AtomicU32 = AtomicU32::new(0);
static PRESSED: AtomicU32 = AtomicU32::new(0);
static PRESS_GEMS: AtomicU32 = AtomicU32::new(0);
static PRESS_EVERY: AtomicU32 = AtomicU32::new(0);
static PRESS_CAP: AtomicU32 = AtomicU32::new(0);
static ARMOUR_USED: AtomicU32 = AtomicU32::new(0);
static NIGHT: AtomicBool = AtomicBool::new(false);
static LAST_HIT: AtomicU64 = AtomicU64::new(0);
static NEXT_REFILL: AtomicU64 = AtomicU64::new(0);
static REFILLING: AtomicBool = AtomicBool::new(false);
/// Set while the game's hit handler runs for this machine's monarch: coins a hit knocks out
/// fall through `CoinFellFromBag` too (seen live), and those are Greed's to grab, never the
/// stash's (otherwise the stash would be free armour).
static IN_HIT: AtomicBool = AtomicBool::new(false);
static LEDGER: Mutex<BTreeMap<usize, u32>> = Mutex::new(BTreeMap::new());
/// Host: what it knows of another seat's stash, for that seat's armour (the client's `STASH`, or
/// its own balance in the Common Purse), and Kin Full's "shoulder to shoulder" for every seat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeatStash {
    pub plan: StashPlan,
    /// What its armour may spend: `said`, or its own balance in the Common Purse.
    pub coins: u32,
    /// Its own stash as it last said.
    pub said: u32,
    pub used: u32,
    /// A crewmate within 6 u and Kin Full: the first hit tonight costs nothing.
    pub shoulder: bool,
    pub shoulder_used: bool,
}
static SEATS: Mutex<BTreeMap<usize, SeatStash>> = Mutex::new(BTreeMap::new());
/// A hit the host (or a solo game) saw, for the crew writs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitSeen {
    pub seat: usize,
    pub lost: u32,
    pub armour: u32,
    /// Armour coins the hit did not knock out: they are the purse's now.
    pub left: u32,
    pub local: bool,
    pub x: f32,
}
static HITS: Mutex<Vec<HitSeen>> = Mutex::new(Vec::new());
/// Common Purse: the catch goes to the pool (room from the host), deposits waiting to be told,
/// this player's own balance, and pool coins spent here as armour.
static POOLED: AtomicBool = AtomicBool::new(false);
static POOL_ROOM: AtomicU32 = AtomicU32::new(0);
static POOL_OWN: AtomicU32 = AtomicU32::new(0);
static PUT: AtomicU32 = AtomicU32::new(0);
static TOOK: AtomicU32 = AtomicU32::new(0);
pub static C_SHOULDER: AtomicU64 = AtomicU64::new(0);
pub static C_NOTICES: AtomicU64 = AtomicU64::new(0);
static LOADED: Mutex<Option<String>> = Mutex::new(None);

pub static C_CAUGHT: AtomicU64 = AtomicU64::new(0);
pub static C_REFILLED: AtomicU64 = AtomicU64::new(0);
pub static C_SPILLED: AtomicU64 = AtomicU64::new(0);
pub static C_FELL: AtomicU64 = AtomicU64::new(0);
pub static C_ARMOUR: AtomicU64 = AtomicU64::new(0);
pub static C_HITS: AtomicU64 = AtomicU64::new(0);
static LAST_HIT_SEEN: Mutex<Option<Json>> = Mutex::new(None);

pub fn set_plan(p: StashPlan) {
    let mut g = lock(&PLAN);
    if *g != p {
        info!("coinfall: stash writs now: {p:?}");
        *g = p;
    }
    CAPACITY.store(p.capacity + GROWN.load(Ordering::Acquire), Ordering::Release);
    PRESS_EVERY.store(p.press, Ordering::Release);
    PRESS_CAP.store(p.press_cap, Ordering::Release);
}

pub fn capacity() -> u32 {
    CAPACITY.load(Ordering::Acquire)
}

pub fn coins() -> u32 {
    COINS.load(Ordering::Acquire)
}

/// The moment, from the poll: refills stop by night; a new night gives the armour back; a
/// new island the press's gems.
pub fn set_night(night: bool, island_changed: bool) {
    if NIGHT.swap(night, Ordering::AcqRel) && !night {
        ARMOUR_USED.store(0, Ordering::Release);
        for s in lock(&SEATS).values_mut() {
            s.used = 0;
            s.shoulder_used = false;
        }
    }
    if night {
        REFILLING.store(false, Ordering::Release);
    }
    if island_changed {
        PRESS_GEMS.store(0, Ordering::Release);
    }
}

/// Plunder Sack: more room, then coins into it.
pub fn grow(n: u32) {
    GROWN.fetch_add(n, Ordering::AcqRel);
    CAPACITY.fetch_add(n, Ordering::AcqRel);
}

/// Puts up to `n` coins into the stash; returns how many fit.
pub fn fill(n: u32) -> u32 {
    let room = capacity().saturating_sub(coins());
    let k = n.min(room);
    COINS.fetch_add(k, Ordering::AcqRel);
    k
}

/// Loads the stash, growth and ledger from a camp's caps once per camp and reign; then writes
/// them back on every poll.
pub fn sync(key: &str, caps: &mut BTreeMap<String, (String, u32)>) {
    let mut l = lock(&LOADED);
    if l.as_deref() != Some(key) {
        let get = |k: &str| caps.get(k).map_or(0, |e| e.1);
        COINS.store(get("stash@0"), Ordering::Release);
        GROWN.store(get("grow@0"), Ordering::Release);
        PRESS_GEMS.store(0, Ordering::Release);
        let mut led = lock(&LEDGER);
        led.clear();
        for (k, v) in caps.iter() {
            if let Some(s) = k.strip_prefix("ledger@").and_then(|s| s.parse::<usize>().ok()) {
                led.insert(s, v.1);
            }
        }
        *l = Some(key.to_string());
        return;
    }
    caps.insert("stash@0".into(), ("reign".into(), coins()));
    caps.insert("grow@0".into(), ("reign".into(), GROWN.load(Ordering::Acquire)));
    caps.retain(|k, _| !k.starts_with("ledger@"));
    for (s, v) in lock(&LEDGER).iter() {
        caps.insert(format!("ledger@{s}"), ("reign".into(), *v));
    }
}

/// Host: the seats it keeps armour for (plans and Kin Full), each sweep. Its coins are
/// what the seat last said, or its Common Purse balance where that is given.
pub fn set_seats(seats: &[(usize, StashPlan, bool, Option<u32>)]) {
    let mut g = lock(&SEATS);
    g.retain(|k, _| seats.iter().any(|s| s.0 == *k));
    for (seat, plan, shoulder, own) in seats {
        let e = g.entry(*seat).or_default();
        e.plan = *plan;
        e.shoulder = *shoulder;
        e.coins = own.unwrap_or(e.said);
    }
}

/// Host: a client's own stash count (`STASH`).
pub fn seat_coins(seat: usize, coins: u32) {
    lock(&SEATS).entry(seat).or_default().said = coins;
}

/// Host: what a client's own stash holds, as it last said.
pub fn seat_said(seat: usize) -> u32 {
    lock(&SEATS).get(&seat).map_or(0, |s| s.said)
}

/// Host: another player sits at this seat now (or nobody): what the last one said is not theirs.
pub fn forget_seat(seat: usize) {
    lock(&SEATS).remove(&seat);
}

/// Hits the host (or a solo game) saw since the last call.
pub fn take_hits() -> Vec<HitSeen> {
    std::mem::take(&mut *lock(&HITS))
}

/// Client: the host's word that Greed hit this monarch there.
///
/// The host put the armour into its own copy of this purse, so the hit took coins this wallet never
/// had. The game's word of the loss leaves it at 0, and that count goes back to the host. `left` is
/// what the hit did not knock out; it goes into the purse here, as it stays in the host's own
/// monarch's purse after a hit there.
pub unsafe fn hit_notice(rt: &Runtime, lost: u32, armour: u32, left: u32) {
    LAST_HIT.store(tick_ms(), Ordering::Release);
    REFILLING.store(false, Ordering::Release);
    C_NOTICES.fetch_add(1, Ordering::Relaxed);
    if armour > 0 {
        super::game::put(rt, left.min(armour), 0);
        if !POOLED.load(Ordering::Acquire) {
            let c = coins();
            COINS.store(c.saturating_sub(armour), Ordering::Release);
        }
        ARMOUR_USED.fetch_add(1, Ordering::AcqRel);
        C_ARMOUR.fetch_add(1, Ordering::Relaxed);
        info!("coinfall: Strongbox (on the host): {armour} stash coins took the hit instead of the crown");
    }
    *lock(&LAST_HIT_SEEN) = Some(Json::obj().with("seat", "host's word").with("lost", lost).with("armour", armour).with("at_ms", tick_ms()));
}

/// Common Purse on or off for this machine; on, the room it may catch into and its own balance.
/// Turning it on puts what the own stash holds into the pool (it replaces the stash).
pub fn set_pool(on: bool, room: u32, own: u32) {
    let was = POOLED.swap(on, Ordering::AcqRel);
    if on && !was {
        let c = COINS.swap(0, Ordering::AcqRel);
        PUT.fetch_add(c, Ordering::AcqRel);
        if c > 0 {
            info!("coinfall: Common Purse: {c} stash coins go into the crew's pool");
        }
    }
    POOL_ROOM.store(room, Ordering::Release);
    POOL_OWN.store(own, Ordering::Release);
}

pub fn pooled() -> bool {
    POOLED.load(Ordering::Acquire)
}

/// Coins caught into the pool here since the last call, and pool coins spent here as armour.
pub fn take_pool_moves() -> (u32, u32) {
    (PUT.swap(0, Ordering::AcqRel), TOOK.swap(0, Ordering::AcqRel))
}

/// Forgets the camp (stand-down): the next camp loads its own.
pub fn forget() {
    *lock(&LOADED) = None;
    COINS.store(0, Ordering::Release);
    GROWN.store(0, Ordering::Release);
    lock(&LEDGER).clear();
    lock(&SEATS).clear();
    lock(&HITS).clear();
}

/// Coins written down for a seat, taken off the ledger.
pub fn take_ledger(seat: usize) -> u32 {
    lock(&LEDGER).remove(&seat).unwrap_or(0)
}

unsafe fn wallet_add(rt: &Runtime, w: Ptr, ty: i32, n: i32) -> bool {
    let (mut t, mut n) = (ty, n);
    invoke_inst(rt, w, "AddCurrency", &mut [&mut t as *mut i32 as *mut c_void, &mut n as *mut i32 as *mut c_void]).is_ok()
}

unsafe fn wallet_remove(rt: &Runtime, w: Ptr, n: i32) -> bool {
    let (mut t, mut n) = (0i32, n);
    invoke_inst(rt, w, "RemoveCurrency", &mut [&mut t as *mut i32 as *mut c_void, &mut n as *mut i32 as *mut c_void]).is_ok()
}

unsafe fn purse(rt: &Runtime, m: Ptr) -> Option<u32> {
    crate::debug::currency(rt, wallet_of(rt, m)?, 0).map(|c| c.max(0) as u32)
}

// ------------------------------------------------------------------ hooks

static T_FELL: AtomicUsize = AtomicUsize::new(0);
type FellFn = unsafe extern "C-unwind" fn(Ptr, i32, *const c_void);

/// `Player.CoinFellFromBag(currencyType)`: a coin left a full bag.
unsafe extern "C-unwind" fn h_fell(this: Ptr, ty: i32, mi: *const c_void) {
    let caught = catch_unwind(AssertUnwindSafe(|| {
        C_FELL.fetch_add(1, Ordering::Relaxed);
        if ty != 0 || IN_HIT.load(Ordering::Acquire) {
            return false;
        }
        let Some(sh) = crate::shared() else { return false };
        let rt = &sh.rt;
        if local_monarch(rt) != Some(this) {
            return false;
        }
        let Some(w) = wallet_of(rt, this) else { return false };
        if POOLED.load(Ordering::Acquire) {
            let room = POOL_ROOM.load(Ordering::Acquire);
            if room > 0 {
                if !wallet_remove(rt, w, 1) {
                    return false;
                }
                POOL_ROOM.store(room - 1, Ordering::Release);
                PUT.fetch_add(1, Ordering::AcqRel);
                C_CAUGHT.fetch_add(1, Ordering::Relaxed);
                return true;
            }
        } else if coins() < capacity() {
            if !wallet_remove(rt, w, 1) {
                return false;
            }
            COINS.fetch_add(1, Ordering::AcqRel);
            C_CAUGHT.fetch_add(1, Ordering::Relaxed);
            return true;
        }
        let every = PRESS_EVERY.load(Ordering::Acquire);
        if every > 0 && PRESS_GEMS.load(Ordering::Acquire) < PRESS_CAP.load(Ordering::Acquire) {
            if !wallet_remove(rt, w, 1) {
                return false;
            }
            if PRESSED.fetch_add(1, Ordering::AcqRel) + 1 >= every {
                PRESSED.store(0, Ordering::Release);
                PRESS_GEMS.fetch_add(1, Ordering::AcqRel);
                wallet_add(rt, w, 1, 1);
                super::game::sparkle(rt);
                info!("coinfall: Goldsmith's Press: {every} spilled coins pressed into a gem");
            }
            return true;
        }
        false
    }))
    .unwrap_or(false);
    if caught {
        return;
    }
    C_SPILLED.fetch_add((ty == 0) as u64, Ordering::Relaxed);
    std::mem::transmute::<usize, FellFn>(T_FELL.load(Ordering::Acquire))(this, ty, mi);
}

static T_HIT: AtomicUsize = AtomicUsize::new(0);
/// `DamageSource.Stealer`: the game's hit handler goes straight for the crown.
const STEALER: i32 = 0x400;

/// A hit as it stood before the game's handler ran.
#[derive(Clone, Copy)]
struct Seen {
    seat: Option<usize>,
    coins: u32,
    armour: u32,
    local: bool,
    who: rules::Hit,
    riders: u32,
    crowned: bool,
}
type HitFn = unsafe extern "C-unwind" fn(Ptr, i32, Ptr, i32, *const c_void);

/// `Player.OnReceiveDamageHandler(damageMultiplier, damager, source)`: Greed hit a monarch.
unsafe extern "C-unwind" fn h_hit(this: Ptr, mult: i32, damager: Ptr, source: i32, mi: *const c_void) {
    let before = catch_unwind(AssertUnwindSafe(|| {
        let sh = crate::shared()?;
        let rt = &sh.rt;
        if crate::coop::is_client(rt) && local_monarch(rt) != Some(this) {
            return None;
        }
        let local = local_monarch(rt) == Some(this);
        let seat = if local { Some(0usize) } else { crate::players::players().seen(rt).into_iter().find(|m| m.monarch as Ptr == this).map(|m| m.slot as usize) };
        let coins_before = purse(rt, this)?;
        let mut armour = 0;
        let crowned = crate::coop::invoke_inst(rt, this, "get_hasCrown", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)) == Some(1);
        let host = !crate::coop::is_client(rt);
        // Who answers: one pure decision (`kmp_coinfall::ragged::hit`), in the order of
        // COINFALL-PASS-2 §4.1: Kin Full, a rider (Ragged Riders, seal 2 and up), Strongbox from
        // the stash or the Common Purse, the game. Kin Full and the riders need coins in the purse:
        // an empty one still loses the crown.
        let shoulder = seat.is_some_and(|s| host && NIGHT.load(Ordering::Acquire) && lock(&SEATS).get(&s).is_some_and(|e| e.shoulder && !e.shoulder_used));
        let (riders, seals) = seat.filter(|_| host).map_or((0, 0), super::ragged::behind);
        // The game takes no coins from a petrified monarch, and a Stealer goes for the crown.
        let coins_at_stake = riders > 0 && source != STEALER && crate::debug::call_bool(rt, this, "get_IsPetrified") == Some(false);
        let who = rules::hit(rules::Blow {
            riders,
            seals: if coins_at_stake { seals } else { 0 },
            purse: coins_before > 0,
            shoulder,
            armour: coins_before == 0 && crowned,
            hermit: source != STEALER && super::vagrants::passenger(rt, this).is_some(),
        });
        let seen = Seen { seat, coins: coins_before, armour: 0, local, who, riders, crowned };
        if let (Some(s), rules::Hit::Shouldered) = (seat, who) {
            if let Some(e) = lock(&SEATS).get_mut(&s) {
                e.shoulder_used = true;
            }
            C_SHOULDER.fetch_add(1, Ordering::Relaxed);
            info!("coinfall: Kin Full: seat {s}'s hit with a crewmate at the shoulder cost nothing");
            return Some(seen);
        }
        if let (Some(s), rules::Hit::RiderTaken) = (seat, who) {
            if local {
                LAST_HIT.store(tick_ms(), Ordering::Release);
            }
            super::ragged::dragged(s);
            return Some(seen);
        }
        let spend = who == rules::Hit::Armoured;
        if local {
            LAST_HIT.store(tick_ms(), Ordering::Release);
            let p = *lock(&PLAN);
            let pooled = POOLED.load(Ordering::Acquire);
            let have = if pooled { POOL_OWN.load(Ordering::Acquire) } else { coins() };
            if spend && p.armour > 0 && have >= p.armour && ARMOUR_USED.load(Ordering::Acquire) < p.armour_hits {
                if let Some(w) = wallet_of(rt, this) {
                    if wallet_add(rt, w, 0, p.armour as i32) {
                        if pooled {
                            POOL_OWN.fetch_sub(p.armour, Ordering::AcqRel);
                            TOOK.fetch_add(p.armour, Ordering::AcqRel);
                        } else {
                            COINS.fetch_sub(p.armour, Ordering::AcqRel);
                        }
                        ARMOUR_USED.fetch_add(1, Ordering::AcqRel);
                        C_ARMOUR.fetch_add(1, Ordering::Relaxed);
                        armour = p.armour;
                        info!("coinfall: Strongbox: {armour} stash coins took the hit instead of the crown");
                    }
                }
            }
        } else if let (Some(s), true) = (seat, host && spend) {
            // Another player's monarch, hit here: its armour comes from what it said it holds.
            let mut g = lock(&SEATS);
            if let Some(e) = g.get_mut(&s).filter(|e| e.plan.armour > 0 && e.coins >= e.plan.armour && e.used < e.plan.armour_hits) {
                if let Some(w) = wallet_of(rt, this) {
                    if wallet_add(rt, w, 0, e.plan.armour as i32) {
                        e.coins -= e.plan.armour;
                        e.said = e.said.saturating_sub(e.plan.armour);
                        e.used += 1;
                        armour = e.plan.armour;
                        C_ARMOUR.fetch_add(1, Ordering::Relaxed);
                        info!("coinfall: Strongbox: seat {s}'s {armour} stash coins took the hit instead of the crown");
                    }
                }
            }
        }
        Some(Seen { armour, ..seen })
    }))
    .ok()
    .flatten();
    let who = before.map(|b| b.who);
    if who == Some(rules::Hit::Shouldered) {
        // The game's hit handler does not run.
        return;
    }
    // Nor when Greed took a rider: the purse stays shut. The hit itself is told below.
    if who != Some(rules::Hit::RiderTaken) {
        let local = before.is_some_and(|b| b.local);
        if local {
            IN_HIT.store(true, Ordering::Release);
        }
        std::mem::transmute::<usize, HitFn>(T_HIT.load(Ordering::Acquire))(this, mult, damager, source, mi);
        if local {
            IN_HIT.store(false, Ordering::Release);
        }
    }
    let Some(Seen { seat, coins: coins_before, armour, local, who, riders, crowned }) = before else { return };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let after = purse(&sh.rt, this).unwrap_or(coins_before + armour);
        let lost = (coins_before + armour).saturating_sub(after);
        // Stash coins spent as armour are not the purse's: only the purse's own go in the ledger.
        let own = lost.saturating_sub(armour);
        C_HITS.fetch_add(1, Ordering::Relaxed);
        if let (Some(s), true) = (seat, riders > 0) {
            // Only a hit that took something shakes a rider off (a petrified monarch's takes nothing).
            let uncrowned = crowned && crate::debug::call_bool(&sh.rt, this, "get_hasCrown") == Some(false);
            let n = if lost > 0 || uncrowned { rules::fall(who, riders, uncrowned) } else { 0 };
            if let (true, Some(at)) = (n > 0, crate::debug::position(&sh.rt, this)) {
                super::ragged::fall(s, n, at);
            }
        }
        if let (Some(s), true) = (seat, own > 0 && !crate::coop::is_client(&sh.rt)) {
            *lock(&LEDGER).entry(s).or_default() += own;
        }
        if let (Some(s), false) = (seat, crate::coop::is_client(&sh.rt)) {
            let x = crate::debug::position(&sh.rt, this).map_or(0.0, |p| p[0]);
            let mut q = lock(&HITS);
            if q.len() < 64 {
                q.push(HitSeen { seat: s, lost: own, armour, left: armour.saturating_sub(lost), local, x });
            }
        }
        *lock(&LAST_HIT_SEEN) = Some(Json::obj().with("seat", seat).with("before", coins_before).with("after", after).with("armour", armour).with("lost", own).with("source", source).with("at_ms", tick_ms()));
    }));
}

pub unsafe fn install(rt: &Runtime) -> Result<(), String> {
    super::game::hook(rt, "Player", "CoinFellFromBag", 1, h_fell as *const () as usize, &T_FELL)?;
    super::game::hook(rt, "Player", "OnReceiveDamageHandler", 3, h_hit as *const () as usize, &T_HIT)
}

/// By day, away from a hit, a low purse takes a coin a beat from the stash.
pub unsafe fn tick(rt: &Runtime) {
    let now = tick_ms();
    if POOLED.load(Ordering::Acquire) || coins() == 0 || NIGHT.load(Ordering::Acquire) || now < NEXT_REFILL.load(Ordering::Acquire) || now.saturating_sub(LAST_HIT.load(Ordering::Acquire)) < AFTER_HIT_MS {
        return;
    }
    NEXT_REFILL.store(now + REFILL_MS, Ordering::Release);
    let Some(m) = local_monarch(rt) else { return };
    let Some(p) = purse(rt, m) else { return };
    let running = REFILLING.load(Ordering::Acquire);
    if p >= REFILL_TO || (!running && p > REFILL_BELOW) {
        if running {
            REFILLING.store(false, Ordering::Release);
        }
        return;
    }
    let Some(w) = wallet_of(rt, m) else { return };
    if !running {
        REFILLING.store(true, Ordering::Release);
        super::game::sparkle(rt);
    }
    if wallet_add(rt, w, 0, 1) {
        COINS.fetch_sub(1, Ordering::AcqRel);
        C_REFILLED.fetch_add(1, Ordering::Relaxed);
    }
    if coins() == 0 {
        REFILLING.store(false, Ordering::Release);
    }
}

pub fn state() -> Json {
    let p = *lock(&PLAN);
    Json::obj()
        .with("coins", coins())
        .with("capacity", capacity())
        .with("grown", GROWN.load(Ordering::Relaxed))
        .with("writ_capacity", p.capacity)
        .with("armour", Json::obj().with("coins", p.armour).with("hits_a_night", p.armour_hits).with("used_tonight", ARMOUR_USED.load(Ordering::Relaxed)).with("saved", C_ARMOUR.load(Ordering::Relaxed)))
        .with("press", Json::obj().with("every", p.press).with("cap", p.press_cap).with("counted", PRESSED.load(Ordering::Relaxed)).with("gems_this_island", PRESS_GEMS.load(Ordering::Relaxed)))
        .with("fell_from_bag", C_FELL.load(Ordering::Relaxed))
        .with("caught", C_CAUGHT.load(Ordering::Relaxed))
        .with("spilled", C_SPILLED.load(Ordering::Relaxed))
        .with("refilled", C_REFILLED.load(Ordering::Relaxed))
        .with("refilling", REFILLING.load(Ordering::Relaxed))
        .with("night", NIGHT.load(Ordering::Relaxed))
        .with("hits", C_HITS.load(Ordering::Relaxed))
        .with("last_hit", lock(&LAST_HIT_SEEN).clone())
        .with("ledger", Json::Arr(lock(&LEDGER).iter().map(|(s, v)| Json::obj().with("seat", *s).with("coins", *v)).collect()))
        .with("pooled", Json::obj().with("on", POOLED.load(Ordering::Relaxed)).with("room", POOL_ROOM.load(Ordering::Relaxed)).with("own", POOL_OWN.load(Ordering::Relaxed)).with("put_waiting", PUT.load(Ordering::Relaxed)))
        .with("host_notices", C_NOTICES.load(Ordering::Relaxed))
        .with("shouldered", C_SHOULDER.load(Ordering::Relaxed))
        .with(
            "seats",
            Json::Arr(lock(&SEATS).iter().map(|(s, e)| Json::obj().with("seat", *s).with("coins", e.coins).with("armour", e.plan.armour).with("used_tonight", e.used).with("shoulder", e.shoulder)).collect()),
        )
}
