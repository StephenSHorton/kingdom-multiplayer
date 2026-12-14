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
//! The vanilla bag type and its saved field are never touched. Counts live in the camp's caps
//! (`stash@0`, `grow@0`, `ledger@<seat>`), so they ride the sidecar with the rest.

use crate::coop::{invoke_inst, lock};
use crate::debug::{local_monarch, wallet_of};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::tick_ms;
use kmp_coinfall::effects::StashPlan;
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

/// Forgets the camp (stand-down): the next camp loads its own.
pub fn forget() {
    *lock(&LOADED) = None;
    COINS.store(0, Ordering::Release);
    GROWN.store(0, Ordering::Release);
    lock(&LEDGER).clear();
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
        if coins() < capacity() {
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
        if local {
            LAST_HIT.store(tick_ms(), Ordering::Release);
            let p = *lock(&PLAN);
            let crowned = crate::coop::invoke_inst(rt, this, "get_hasCrown", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)) == Some(1);
            if coins_before == 0 && crowned && p.armour > 0 && coins() >= p.armour && ARMOUR_USED.load(Ordering::Acquire) < p.armour_hits {
                if let Some(w) = wallet_of(rt, this) {
                    if wallet_add(rt, w, 0, p.armour as i32) {
                        COINS.fetch_sub(p.armour, Ordering::AcqRel);
                        ARMOUR_USED.fetch_add(1, Ordering::AcqRel);
                        C_ARMOUR.fetch_add(1, Ordering::Relaxed);
                        armour = p.armour;
                        info!("coinfall: Strongbox: {armour} stash coins took the hit instead of the crown");
                    }
                }
            }
        }
        Some((seat, coins_before, armour, local))
    }))
    .ok()
    .flatten();
    let local = before.is_some_and(|b| b.3);
    if local {
        IN_HIT.store(true, Ordering::Release);
    }
    std::mem::transmute::<usize, HitFn>(T_HIT.load(Ordering::Acquire))(this, mult, damager, source, mi);
    if local {
        IN_HIT.store(false, Ordering::Release);
    }
    let Some((seat, coins_before, armour, _)) = before else { return };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let after = purse(&sh.rt, this).unwrap_or(coins_before + armour);
        let lost = (coins_before + armour).saturating_sub(after);
        // Stash coins spent as armour are not the purse's: only the purse's own go in the ledger.
        let own = lost.saturating_sub(armour);
        C_HITS.fetch_add(1, Ordering::Relaxed);
        if let (Some(s), true) = (seat, own > 0 && !crate::coop::is_client(&sh.rt)) {
            *lock(&LEDGER).entry(s).or_default() += own;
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
    if coins() == 0 || NIGHT.load(Ordering::Acquire) || now < NEXT_REFILL.load(Ordering::Acquire) || now.saturating_sub(LAST_HIT.load(Ordering::Acquire)) < AFTER_HIT_MS {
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
}
