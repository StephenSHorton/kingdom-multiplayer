//! Coinfall pass 2 (docs/design/COINFALL-PASS-2.md): the coin verbs that need the game.
//!
//! - **Top-ups** (V2): a writ fills a purse up to a number instead of dropping a handful, so it
//!   never pays into a full bag. The host reads every monarch's purse (wallets are synced, so a
//!   client's reads the same on the host) and pays the gap the way PAY already does.
//! - **Castle piles** (V1): a payout at the castle falls in bursts of [`BURST`], half a second
//!   apart, instead of putting the rest into a purse; a pile at the castle has no bag to spill.
//! - **Felled trees** (V5): a post-hook on `WorkableTree.OnJobFinish` sees `_chopped` turn true
//!   (the felling stroke; every other stroke leaves it as it was) and queues the tree. The writs'
//!   floor (`min_each`) is put on the tree's own `coinYield` range around that call, so the game's
//!   own roll pays at least that, and given back right after. Extra bursts roll the same range
//!   again and fall at the tree. Host only (`HasWorldAuth`): a client's trees are the host's.
//!
//! Nothing here is saved: a cap that must outlive a relaunch is booked in the camp's caps.

use super::game;
use crate::coop::{field_addr, lock};
use crate::debug::{position, wallet_of};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::tick_ms;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

/// Coins dropped at once; more fall [`BURST_GAP_MS`] later.
const BURST: u32 = 12;
const BURST_GAP_MS: u64 = 500;
/// Between the vanilla tree burst and each extra one.
const TREE_GAP_MS: u64 = 400;

struct Drop {
    due: u64,
    gem: bool,
    n: u32,
    at: [f32; 3],
    /// A tree burst: roll this range for `n` (padded to `pad`) when it falls.
    roll: Option<(i32, i32, u32)>,
}

static QUEUE: Mutex<Vec<Drop>> = Mutex::new(Vec::new());
pub static C_QUEUED: AtomicU64 = AtomicU64::new(0);

/// Queues `n` coins (or gems) to fall at `at`, a burst at a time.
pub fn queue(gem: bool, n: u32, at: [f32; 3], after_ms: u64) {
    if n > 0 {
        C_QUEUED.fetch_add(n as u64, Ordering::Relaxed);
        lock(&QUEUE).push(Drop { due: tick_ms() + after_ms, gem, n, at, roll: None });
    }
}

/// Drops what is due (main thread, every tick).
pub unsafe fn tick(rt: &Runtime) {
    let now = tick_ms();
    let due: Vec<Drop> = {
        let mut q = lock(&QUEUE);
        let (due, keep) = std::mem::take(&mut *q).into_iter().partition(|d| d.due <= now);
        *q = keep;
        due
    };
    for d in due {
        let n = match d.roll {
            Some((lo, hi, pad)) => roll(lo, hi).max(pad),
            None => d.n,
        };
        if n == 0 {
            continue;
        }
        if d.roll.is_some() {
            C_TREE_COINS.fetch_add(n as u64, Ordering::Relaxed);
        }
        let now_n = n.min(BURST);
        if let Err(e) = game::spawn(rt, d.gem, now_n, d.at) {
            warn!("coinfall: a queued drop of {now_n} failed: {e}");
            continue;
        }
        if n > now_n {
            lock(&QUEUE).push(Drop { due: now + BURST_GAP_MS, gem: d.gem, n: n - now_n, at: d.at, roll: None });
        }
    }
}

fn roll(lo: i32, hi: i32) -> u32 {
    static RNG: Mutex<Option<kmp_coinfall::rng::Rng>> = Mutex::new(None);
    let mut g = lock(&RNG);
    let r = g.get_or_insert_with(|| kmp_coinfall::rng::Rng::new(tick_ms() ^ 0x7ee5));
    // Unity's `Random.Range(int, int)` excludes the top unless both ends meet.
    let (lo, hi) = (lo.max(0), hi.max(0));
    if hi <= lo {
        return lo as u32;
    }
    (lo + r.below((hi - lo) as usize) as i32) as u32
}

pub fn chance(p: f64) -> bool {
    static RNG: Mutex<Option<kmp_coinfall::rng::Rng>> = Mutex::new(None);
    p > 0.0 && lock(&RNG).get_or_insert_with(|| kmp_coinfall::rng::Rng::new(tick_ms() ^ 0x9e3)).f64() < p
}

// ------------------------------------------------------------------ purses

/// The monarch at a seat: ours (seat 0) or another player's as this game sees it.
pub unsafe fn monarch_of(rt: &Runtime, seat: usize, me: usize) -> Option<Ptr> {
    if seat == me {
        crate::debug::local_monarch(rt)
    } else {
        crate::players::players().seen(rt).into_iter().find(|m| m.slot as usize == seat).map(|m| m.monarch as Ptr)
    }
}

/// Coins in a seat's purse (its wallet, which the game keeps in step on every machine).
pub unsafe fn purse_of(rt: &Runtime, seat: usize, me: usize) -> Option<u32> {
    let w = wallet_of(rt, monarch_of(rt, seat, me)?)?;
    crate::debug::currency(rt, w, 0).map(|c| c.max(0) as u32)
}

/// Coins the kingdom's banker holds (`Banker._stashedCoins`), all bankers summed.
pub unsafe fn banked(rt: &Runtime) -> u32 {
    crate::rules::find_objects(rt, "Banker").into_iter().filter_map(|b| crate::debug::field_i32(rt, b, "_stashedCoins")).map(|c| c.max(0) as u32).sum()
}

/// Purses at the last dusk, by seat: a broke-at-dawn check reads both (COINFALL-PASS-2 §3.1,
/// Pauper's Dawn: dropping coins at the wall before dawn does not make a monarch broke).
static DUSK: Mutex<BTreeMap<usize, u32>> = Mutex::new(BTreeMap::new());

pub unsafe fn note_dusk(rt: &Runtime, seats: &[usize], me: usize) {
    let mut d = lock(&DUSK);
    d.clear();
    for s in seats {
        if let Some(p) = purse_of(rt, *s, me) {
            d.insert(*s, p);
        }
    }
}

/// What a top-up to `to` pays the monarch at `seat` now: the gap, or 0 when the purse is over
/// `at_most`. The broke check counts the purse at dusk too and the banker's coins shared out.
pub unsafe fn top_up_gap(rt: &Runtime, seat: usize, me: usize, to: u32, at_most: Option<u32>, players: u32) -> Result<(u32, Json), String> {
    let now = purse_of(rt, seat, me).ok_or("no purse to read")?;
    let mut seen = Json::obj().with("purse", now).with("to", to);
    if let Some(m) = at_most {
        let dusk = lock(&DUSK).get(&seat).copied();
        let bank = banked(rt) / players.max(1);
        let measure = now.max(dusk.unwrap_or(now)) + bank;
        seen = seen.with("at_most", m).with("dusk", dusk).with("bank_share", bank);
        if measure > m {
            return Ok((0, seen.with("why", "not broke")));
        }
    }
    Ok((to.saturating_sub(now), seen))
}

// ------------------------------------------------------------------ trees

/// What the held tree writs add up to (set by the poll, read by the hook).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TreePlan {
    pub bursts: u32,
    pub min_each: u32,
    pub gem_chance: f64,
    pub gem_cap: u32,
}

static PLAN: Mutex<TreePlan> = Mutex::new(TreePlan { bursts: 0, min_each: 0, gem_chance: 0.0, gem_cap: 0 });
static PAD: AtomicU32 = AtomicU32::new(0);

pub fn set_plan(p: TreePlan) {
    PAD.store(p.min_each, Ordering::Release);
    *lock(&PLAN) = p;
}

pub fn plan() -> TreePlan {
    *lock(&PLAN)
}

/// A tree that fell: where, and the coin range it rolled from (before our floor).
#[derive(Clone, Copy, Debug)]
pub struct Felled {
    pub at: [f32; 3],
    pub yield_range: (i32, i32),
    pub padded: bool,
}

static FELLED: Mutex<Vec<Felled>> = Mutex::new(Vec::new());
pub static C_FELLED: AtomicU64 = AtomicU64::new(0);
pub static C_TREE_COINS: AtomicU64 = AtomicU64::new(0);
pub static C_TREE_GEMS: AtomicU64 = AtomicU64::new(0);
static LAST_TREE: Mutex<Option<Json>> = Mutex::new(None);

pub fn take_felled() -> Vec<Felled> {
    std::mem::take(&mut *lock(&FELLED))
}

static T_TREE: AtomicUsize = AtomicUsize::new(0);
type JobFn = unsafe extern "C-unwind" fn(Ptr, Ptr, *const c_void) -> u8;

unsafe fn chopped(rt: &Runtime, tree: Ptr) -> Option<bool> {
    crate::coop::get_bool(rt, tree, "_chopped")
}

unsafe fn host(rt: &Runtime) -> bool {
    !crate::coop::is_client(rt) && rt.call_static(crate::coop::ACS, "", "NetworkBigBoss", "get_HasWorldAuth", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)) != Some(0)
}

/// `WorkableTree.OnJobFinish(worker)`: one builder stroke; the last one fells the tree.
unsafe extern "C-unwind" fn h_tree(this: Ptr, worker: Ptr, mi: *const c_void) -> u8 {
    let next: JobFn = std::mem::transmute(T_TREE.load(Ordering::Acquire));
    let pad = PAD.load(Ordering::Acquire);
    let before = catch_unwind(AssertUnwindSafe(|| {
        let sh = crate::shared()?;
        let rt = &sh.rt;
        if chopped(rt, this)? || !host(rt) {
            return None;
        }
        let a = field_addr(rt, this, "coinYield")? as *mut i32;
        let range = (*a, *a.add(1));
        if pad > 0 {
            // The floor on the game's own roll, given back after the call.
            *a = range.0.max(pad as i32);
            *a.add(1) = range.1.max(pad as i32);
        }
        Some((a as usize, range))
    }))
    .ok()
    .flatten();
    let r = next(this, worker, mi);
    if let Some((a, range)) = before {
        let a = a as *mut i32;
        *a = range.0;
        *a.add(1) = range.1;
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let Some(sh) = crate::shared() else { return };
            if chopped(&sh.rt, this) == Some(true) {
                C_FELLED.fetch_add(1, Ordering::Relaxed);
                let at = position(&sh.rt, this).unwrap_or([0.0; 3]);
                lock(&FELLED).push(Felled { at, yield_range: range, padded: pad > 0 });
            }
        }));
    }
    r
}

pub unsafe fn install(rt: &Runtime) -> Result<(), String> {
    if let Err(e) = game::hook(rt, "Farmland", "DropCoins", 0, h_harvest as *const () as usize, &T_HARVEST) {
        warn!("coinfall: the granary sees no harvests in this build: {e}");
    }
    game::hook(rt, "WorkableTree", "OnJobFinish", 1, h_tree as *const () as usize, &T_TREE)
}

// ------------------------------------------------------------------ harvests (V6)

static T_HARVEST: AtomicUsize = AtomicUsize::new(0);
type DropFn = unsafe extern "C-unwind" fn(Ptr, *const c_void) -> Ptr;
/// Harvests since the last poll: whether each field was blessed.
static HARVESTS: Mutex<Vec<bool>> = Mutex::new(Vec::new());
pub static C_HARVESTS: AtomicU64 = AtomicU64::new(0);

/// `Farmland.DropCoins()`: a field's harvest starts dropping its coins (host).
unsafe extern "C-unwind" fn h_harvest(this: Ptr, mi: *const c_void) -> Ptr {
    let blessed = catch_unwind(AssertUnwindSafe(|| {
        let sh = crate::shared()?;
        if !host(&sh.rt) {
            return None;
        }
        Some(crate::coop::get_bool(&sh.rt, this, "isEmpowered").unwrap_or(false))
    }))
    .ok()
    .flatten();
    let r = std::mem::transmute::<usize, DropFn>(T_HARVEST.load(Ordering::Acquire))(this, mi);
    if let Some(b) = blessed {
        C_HARVESTS.fetch_add(1, Ordering::Relaxed);
        lock(&HARVESTS).push(b);
    }
    r
}

pub fn take_harvests() -> Vec<bool> {
    std::mem::take(&mut *lock(&HARVESTS))
}

/// The extra bursts for one felled tree. `gem_ok` says whether the day's gem cap has room;
/// returns whether a gem fell.
pub fn burst_tree(t: &Felled, p: &TreePlan, gem_ok: bool) -> bool {
    for k in 0..p.bursts {
        let mut q = lock(&QUEUE);
        q.push(Drop { due: tick_ms() + TREE_GAP_MS * (k as u64 + 1), gem: false, n: 0, at: t.at, roll: Some((t.yield_range.0, t.yield_range.1, p.min_each)) });
    }
    let gem = gem_ok && chance(p.gem_chance);
    if gem {
        C_TREE_GEMS.fetch_add(1, Ordering::Relaxed);
        lock(&QUEUE).push(Drop { due: tick_ms() + TREE_GAP_MS * (p.bursts as u64 + 1), gem: true, n: 1, at: t.at, roll: None });
    }
    *lock(&LAST_TREE) = Some(
        Json::obj()
            .with("x", t.at[0] as f64)
            .with("yield_min", t.yield_range.0)
            .with("yield_max", t.yield_range.1)
            .with("padded_to", if t.padded { p.min_each } else { 0 })
            .with("extra_bursts", p.bursts)
            .with("gem", gem),
    );
    gem
}

pub fn state() -> Json {
    let p = plan();
    Json::obj()
        .with("trees", Json::obj().with("felled", C_FELLED.load(Ordering::Relaxed)).with("extra_coins", C_TREE_COINS.load(Ordering::Relaxed)).with("gems", C_TREE_GEMS.load(Ordering::Relaxed)).with("bursts", p.bursts).with("min_each", p.min_each).with("gem_chance", p.gem_chance).with("gem_cap", p.gem_cap).with("last", lock(&LAST_TREE).clone()))
        .with("queued_coins", C_QUEUED.load(Ordering::Relaxed))
        .with("harvests", C_HARVESTS.load(Ordering::Relaxed))
        .with("dusk_purses", Json::Arr(lock(&DUSK).iter().map(|(s, p)| Json::obj().with("seat", *s).with("coins", *p)).collect()))
}
