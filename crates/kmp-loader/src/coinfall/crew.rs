//! Crew writs in the game (docs/design/COINFALL-COOP-CARDS.md; numbers and pure rules in
//! `kmp_coinfall::crew`).
//!
//! - **The signal** (§2.8, critique K1): `[coinfall] signal_key` (default Q) and `signal_pad`
//!   (default L3). The monarch's steed rears through the game's own `Player.Rear(true)` (its
//!   animation, sound and rear message on every screen) and the host is told (`SIGNAL`). The
//!   host reads the context from the table in `kmp_coinfall::crew::resolve` and uses it once.
//! - **Host:** a sweep four times a second over every monarch it sees: alarms (Hue and Cry), the
//!   siege at a portal, two crowns at a build (Raise the Roof), rooks perched and in flight, the
//!   reins, the Common Purse's pool and refills, Even Keel's levies. What every screen draws goes
//!   out in one `CREW` message when it changes.
//! - **Owner:** its own monarch only: the signal, a rook's load (a pre-hook on
//!   `Player.TryDropCurrency`), the steering of a led steed, the crew windows of its steed
//!   (`Now.near_crew`, `Now.answering`), the stash count it tells the host (`STASH`), and the cues.
//! - **Cues** (pixel art on the overlay, projected from world points at one game pixel per
//!   pixel): the alarm's "!" over the struck monarch, the rook (our own 7x5 bird, two wing frames)
//!   with its load in the overlay's digits, crown pips over a siege or a build (the game's crown
//!   sprite), the rein (a stepped 1-px rope), the Common Purse's tally under the draft badge (the
//!   game's coin sprite, our digits, one rope pixel per monarch). Coins that arrive by rook or
//!   Even Keel play the bag's own upgrade sparkle.

use super::{economy, fishing, game, gold, net, stash, within_cap, Camp, Live, ME, NEXT_SWEEP};
use crate::coop::{invoke_inst, lock};
use crate::debug::{call_bool, local_monarch, position};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::overlay::{self, Anchor};
use crate::win::tick_ms;
use kmp_coinfall::card::{CapPer, CrewKind, Event};
use kmp_coinfall::crew as rules;
use kmp_coinfall::effects::{self, Now};
use kmp_coinfall::engine::Cost;
use net::{CrewView, Flight, Msg, PoolView};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

const OWNER: &str = super::ID;
const SWEEP_MS: u64 = 250;
const VIEW_EVERY_MS: u64 = 1000;
const STASH_TELL_MS: u64 = 500;
/// What is not empty is said again this often: a game that stood down for a moment (a loading
/// screen, a lost link) forgot it, and nobody else knows that it did.
const SAY_AGAIN_MS: u64 = 5000;
const REFILL_EVERY_MS: u64 = 1000;
/// After a refill, the synced purse needs a moment before it is read again.
const REFILL_SETTLE_MS: u64 = 3000;
const LEVY_WAIT_MS: u64 = 3000;
/// Kin Raised's stamina near a crewmate, and Kin Full's shoulder.
const NEAR_CREW: f32 = 8.0;
const SHOULDER: f32 = 6.0;
const ALONE: f32 = 12.0;

pub const DEFAULT_KEY: Option<i32> = Some(0x51); // Q
pub const DEFAULT_PAD: crate::counter::PadButton = crate::counter::PadButton::L3;

// ------------------------------------------------------------------ state

#[derive(Clone, Copy, Debug)]
enum Purpose {
    Keel,
    Rein { leader: usize },
}

/// Coins asked of a client's purse, not answered yet.
#[derive(Clone, Copy, Debug)]
struct Levy {
    seat: usize,
    why: Purpose,
    asked: u32,
}

#[derive(Clone, Copy, Debug)]
struct HostFlight {
    f: Flight,
    from: usize,
    to: usize,
    t0: u64,
}

#[derive(Default)]
struct Host {
    last_signal: BTreeMap<usize, u64>,
    alarms: rules::Alarms,
    /// seat -> (until, coins it takes)
    perched: BTreeMap<usize, (u64, u32)>,
    last_send: BTreeMap<usize, u64>,
    flights: Vec<HostFlight>,
    next_id: u32,
    siege: Option<(f32, Vec<usize>)>,
    /// Monarchs within the reward reach of the siege's portal, at the last sweep.
    siege_reward: Vec<usize>,
    roof: Option<(f32, Vec<usize>, usize)>,
    reins: Vec<(usize, usize)>,
    shaken: BTreeMap<(usize, usize), u64>,
    home: Vec<usize>,
    x: BTreeMap<usize, f32>,
    facing: BTreeMap<usize, i32>,
    moving: BTreeMap<usize, u64>,
    leader_purse: BTreeMap<usize, u32>,
    /// A leader's purse drops not settled yet.
    rein_due: BTreeMap<usize, rules::ReinRun>,
    /// Coins a seat's purse ever lost without paying (see [`not_paid`]), and when its purse last lost coins other than by
    /// paying (a spill, a hit, a rook, a levy).
    fell: BTreeMap<usize, u32>,
    other_loss: BTreeMap<usize, u64>,
    levies: BTreeMap<u32, Levy>,
    next_levy: u32,
    keel: Option<(Vec<(usize, u32)>, u32, u64)>,
    last_hit: BTreeMap<usize, u64>,
    last_refill: BTreeMap<usize, u64>,
    water: fishing::Water,
    pool_told: BTreeMap<usize, (PoolView, u64)>,
    /// Who sits where, as of the last sweep: (peer, name).
    names: BTreeMap<usize, (u16, String)>,
    sent_view: Option<(CrewView, u64)>,
    next_sweep: u64,
    next_refill: u64,
    log: Vec<String>,
}

#[derive(Default)]
struct Own {
    /// The host's last CREW, and when it came.
    view: CrewView,
    view_at: u64,
    told_stash: (u32, u32, u32),
    told_at: u64,
    pool: PoolView,
    near_crew: bool,
    answering: bool,
    siege: bool,
    was_led: bool,
}

#[derive(Default)]
struct State {
    host: Host,
    own: Own,
}

static S: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = lock(&S);
    f(g.get_or_insert_with(State::default))
}

fn note(h: &mut Host, s: String) {
    info!("coinfall: {s}");
    h.log.push(s);
    let over = h.log.len().saturating_sub(12);
    h.log.drain(..over);
}

pub static C_SIGNALS: AtomicU64 = AtomicU64::new(0);
pub static C_SIGNALS_IGNORED: AtomicU64 = AtomicU64::new(0);
pub static C_REARS: AtomicU64 = AtomicU64::new(0);
static LAST_SIGNAL_USE: Mutex<Option<String>> = Mutex::new(None);
static LAST_IGNORED: Mutex<Option<String>> = Mutex::new(None);

/// The rook on this monarch's head: until when, how many it takes, how many are in it.
static ROOK_UNTIL: AtomicU64 = AtomicU64::new(0);
static ROOK_MAX: AtomicU32 = AtomicU32::new(0);
static ROOK_LOADED: AtomicU32 = AtomicU32::new(0);
/// When the last perch seen here ends: a new one comes only after the 8 s gap.
static ROOK_SEEN_END: AtomicU64 = AtomicU64::new(0);
/// Where the monarch stood when the rook landed (bits of f32), and when it takes the next coin.
static ROOK_X: AtomicU32 = AtomicU32::new(0);
static ROOK_NEXT: AtomicU64 = AtomicU64::new(0);
/// The rook takes a coin this often while its monarch stands under the tower (the game's own
/// pay cadence), and flies early when the monarch rides off.
const ROOK_TAKE_MS: u64 = 400;
const ROOK_STAND: f32 = 0.6;
const ROOK_LEAVE: f32 = 1.5;
pub static C_ROOK_COINS: AtomicU64 = AtomicU64::new(0);

/// The crew windows for this machine's own monarch (and the host's siege), read by the sweep.
pub fn flags(mut now: Now) -> Now {
    with(|s| {
        now.near_crew = s.own.near_crew;
        now.answering = s.own.answering;
        now.siege = s.own.siege;
    });
    now
}

/// A new campaign or the end of one: nothing carries over, and nothing of ours stays on screen.
/// Coins in a rook that has not flown yet go back into the purse.
pub unsafe fn reset(rt: &Runtime) {
    *lock(&S) = None;
    ROOK_UNTIL.store(0, Ordering::Release);
    let loaded = ROOK_LOADED.swap(0, Ordering::AcqRel);
    if loaded > 0 {
        game::put(rt, loaded, 0);
    }
    overlay::retain(rt, OWNER, &[]);
    fishing::clear(rt);
    gold::clear(rt);
    stash::set_pool(false, 0, 0);
    crate::coinfall::input::steer(None, 0);
}

// ------------------------------------------------------------------ the signal key

static KEY_HELD: AtomicBool = AtomicBool::new(true);
static PAD_HELD: AtomicBool = AtomicBool::new(true);
static PAD_READ_MS: AtomicU64 = AtomicU64::new(0);
static FAKE_UNTIL: AtomicU64 = AtomicU64::new(0);
static FAKE_ANY_FOCUS: AtomicBool = AtomicBool::new(false);
static FAKE_TAKEN: AtomicBool = AtomicBool::new(false);
static NEXT_OWN_SIGNAL: AtomicU64 = AtomicU64::new(0);

/// Test rig (`press {signal: true}`): the signal reads as pressed once, through the same checks.
pub fn fake(ms: u64, any_focus: bool) {
    FAKE_ANY_FOCUS.store(any_focus, Ordering::Relaxed);
    FAKE_TAKEN.store(false, Ordering::Relaxed);
    FAKE_UNTIL.store(tick_ms() + ms, Ordering::Relaxed);
}

/// The signal's controller button, none when the villager counter or the reopen control has it.
pub fn pad_of(s: &super::Settings) -> crate::counter::PadButton {
    use crate::counter::PadButton;
    if s.signal_pad == crate::counter::pad_button() || (s.signal_pad == s.reopen_pad && s.reopen_pad != PadButton::None) {
        PadButton::None
    } else {
        s.signal_pad
    }
}

/// The signal's key, none when it is the reopen key (one press would do both).
pub fn key_of(s: &super::Settings) -> Option<i32> {
    s.signal_key.filter(|k| s.reopen_key != Some(*k))
}

/// A fresh signal press that counts now.
unsafe fn signal_pressed(rt: &Runtime, s: &super::Settings) -> Option<&'static str> {
    use crate::win::{focused, key_held};
    let now = tick_ms();
    let focus = focused();
    let k = key_of(s).is_some_and(|vk| focus && key_held(vk) && ![0x11, 0x12].iter().any(|m| key_held(*m)));
    let key_fresh = crate::counter::fresh_press(k, KEY_HELD.swap(k, Ordering::Relaxed), false, true);
    let fake = now < FAKE_UNTIL.load(Ordering::Relaxed) && !FAKE_TAKEN.swap(true, Ordering::Relaxed);
    let mut pad_fresh = false;
    if now.saturating_sub(PAD_READ_MS.load(Ordering::Relaxed)) >= 20 {
        PAD_READ_MS.store(now, Ordering::Relaxed);
        let pad = pad_of(s);
        if focus {
            let p = pad.element_id().is_some_and(|id| crate::counter::pad_held(rt, id, false).held);
            pad_fresh = crate::counter::fresh_press(p, PAD_HELD.swap(p, Ordering::Relaxed), false, true);
        } else {
            PAD_HELD.store(true, Ordering::Relaxed);
        }
    }
    if !key_fresh && !pad_fresh && !fake {
        return None;
    }
    let any_focus = fake && FAKE_ANY_FOCUS.load(Ordering::Relaxed);
    let why = if !(focus || any_focus) {
        Some("window not focused".to_string())
    } else if crate::manager::screen_open() {
        Some("Mods screen".into())
    } else if super::input::held_by_draft() {
        Some("a draft is open".into())
    } else if now < NEXT_OWN_SIGNAL.load(Ordering::Relaxed) {
        Some("cooldown (1 s)".into())
    } else {
        crate::overlay::not_playable_reason(rt)
    };
    if let Some(w) = why {
        C_SIGNALS_IGNORED.fetch_add(1, Ordering::Relaxed);
        *lock(&LAST_IGNORED) = Some(w);
        return None;
    }
    NEXT_OWN_SIGNAL.store(now + rules::SIGNAL_COOLDOWN_MS, Ordering::Relaxed);
    Some(if key_fresh { "key" } else if pad_fresh { "button" } else { "test press" })
}

/// The game's own rear on this machine's monarch: every screen sees it through the game.
unsafe fn rear(rt: &Runtime) {
    let Some(m) = local_monarch(rt) else { return };
    let mut force = 1u8;
    if invoke_inst(rt, m, "Rear", &mut [&mut force as *mut u8 as *mut c_void]).is_ok() {
        C_REARS.fetch_add(1, Ordering::Relaxed);
    }
}

// ------------------------------------------------------------------ the rook's load (owner)

static T_DROP: AtomicUsize = AtomicUsize::new(0);
/// Coins the local monarch tossed on the ground.
static C_TOSSED: AtomicU64 = AtomicU64::new(0);

/// Coins this machine's purse lost without paying for anything in the world: spilled from a full
/// bag, tossed on the ground, or taken by this mod. Only ever grows.
fn not_paid() -> u32 {
    (stash::C_FELL.load(Ordering::Relaxed) + C_TOSSED.load(Ordering::Relaxed) + game::C_CHARGED.load(Ordering::Relaxed)) as u32
}
type DropFn = unsafe extern "C-unwind" fn(Ptr, i32, *const c_void);

/// `Player.TryDropCurrency(currencyType)`: with a rook perched, the coin goes into it instead.
unsafe extern "C-unwind" fn h_drop(this: Ptr, ty: i32, mi: *const c_void) {
    let taken = catch_unwind(AssertUnwindSafe(|| {
        if ty != 0 || tick_ms() >= ROOK_UNTIL.load(Ordering::Acquire) || ROOK_LOADED.load(Ordering::Acquire) >= ROOK_MAX.load(Ordering::Acquire) {
            return false;
        }
        let Some(sh) = crate::shared() else { return false };
        if local_monarch(&sh.rt) != Some(this) || !game::charge(&sh.rt, 1, 0) {
            return false;
        }
        ROOK_LOADED.fetch_add(1, Ordering::AcqRel);
        C_ROOK_COINS.fetch_add(1, Ordering::Relaxed);
        true
    }))
    .unwrap_or(false);
    if taken {
        return;
    }
    // Its purse, when it is this machine's own monarch and a coin.
    let purse = || {
        catch_unwind(AssertUnwindSafe(|| {
            let sh = crate::shared().filter(|_| ty == 0)?;
            (local_monarch(&sh.rt) == Some(this)).then(|| game::purse(&sh.rt).0)
        }))
        .ok()
        .flatten()
    };
    let before = purse();
    std::mem::transmute::<usize, DropFn>(T_DROP.load(Ordering::Acquire))(this, ty, mi);
    if let (Some(a), Some(b)) = (before, purse()) {
        C_TOSSED.fetch_add(a.saturating_sub(b) as u64, Ordering::Relaxed);
    }
}

pub unsafe fn install(rt: &Runtime) -> Result<(), String> {
    game::hook(rt, "Player", "TryDropCurrency", 1, h_drop as *const () as usize, &T_DROP)
}

/// The load goes when the rook is full or its time is up: (coins) to send, once.
fn rook_ready() -> Option<u32> {
    let loaded = ROOK_LOADED.load(Ordering::Acquire);
    let until = ROOK_UNTIL.load(Ordering::Acquire);
    if until == 0 || (tick_ms() < until && loaded < ROOK_MAX.load(Ordering::Acquire)) {
        return None;
    }
    ROOK_UNTIL.store(0, Ordering::Release);
    ROOK_LOADED.store(0, Ordering::Release);
    Some(loaded)
}

// ------------------------------------------------------------------ messages

/// Host: a crew message from the player at `seat`.
pub unsafe fn from_client(rt: &Runtime, l: &mut Live, seat: usize, m: Msg) {
    let Some(c) = l.camp.as_mut() else { return };
    let f = l.facts;
    with(|s| {
        let h = &mut s.host;
        match m {
            Msg::Stash { coins, cap: _, put, fell } => {
                note_fell(h, seat, fell);
                stash::seat_coins(seat, coins);
                if put > 0 {
                    deposit(rt, c, h, seat, put, f);
                }
            }
            Msg::Signal => on_signal(rt, c, h, seat, f),
            Msg::Send { n: _, coins } => on_send(rt, c, h, seat, coins, f),
            Msg::Levied { n, taken } => on_levied(rt, c, h, seat, n, taken),
            Msg::Let => {
                let before = h.reins.len() + h.home.len();
                h.reins.retain(|r| r.1 != seat);
                h.home.retain(|x| *x != seat);
                if h.reins.len() + h.home.len() != before {
                    note(h, format!("Lead Rein: slot {seat} let go"));
                }
                if h.water.put_away(seat, true) {
                    note(h, format!("Royal Angler: slot {seat} rides off; the line is in"));
                }
            }
            _ => {}
        }
    });
}

/// Client: a crew message from the host.
pub unsafe fn from_host(rt: &Runtime, m: Msg) {
    match m {
        Msg::PayShown(c) => {
            game::put(rt, c.coins, c.gems);
            game::sparkle(rt);
        }
        Msg::Pool(p) => {
            stash::set_pool(p.cap > 0, p.room, p.own);
            with(|s| s.own.pool = p);
        }
        Msg::Crew(v) => with(|s| {
            s.own.view = v;
            s.own.view_at = tick_ms();
        }),
        Msg::Hit { lost, armour, left } => stash::hit_notice(rt, lost, armour, left),
        Msg::Levy { n, coins } => {
            let have = game::purse(rt).0;
            let k = coins.min(have);
            let taken = if k > 0 && game::charge(rt, k, 0) { k } else { 0 };
            net::send(Some(kmp_net::HOST_PEER), &Msg::Levied { n, taken });
        }
        _ => {}
    }
}

/// Coins into a seat's purse with the bag's sparkle. The seat must be taken: coins for a player
/// who left would be gone (callers choose who gets them instead).
unsafe fn give(rt: &Runtime, c: &Camp, seat: usize, coins: u32) {
    if coins == 0 {
        return;
    }
    match c.seats.get(&seat) {
        Some(s) => {
            net::send(Some(s.peer), &Msg::PayShown(Cost { coins, gems: 0 }));
        }
        None if seat == ME => {
            game::put(rt, coins, 0);
            game::sparkle(rt);
        }
        None => {}
    }
}

// ------------------------------------------------------------------ host: the pool

fn pool_on(c: &Camp) -> bool {
    c.reign.players() > 1 && rules::anyone(&c.reign, CrewKind::CommonPurse).is_some()
}

fn cap_n(c: &Camp, k: &str) -> u32 {
    c.caps.get(k).map_or(0, |e| e.1)
}

fn day_n(c: &Camp, k: &str, f: Option<super::game::Facts>) -> u32 {
    let Some(f) = f else { return 0 };
    c.caps.get(k).filter(|e| e.0 == super::period(CapPer::Day, &f)).map_or(0, |e| e.1)
}

fn add_day(c: &mut Camp, k: &str, f: Option<super::game::Facts>, n: u32) {
    if let Some(f) = f {
        within_cap(&mut c.caps, k, Some((u32::MAX, CapPer::Day)), &f, n);
    }
}

fn pool_cap(c: &Camp) -> u32 {
    let caps: Vec<u32> = c.reign.present().into_iter().map(|p| effects::stash_plan(&c.reign, p).capacity).collect();
    rules::pool_capacity(&caps)
}

fn set_pool_count(c: &mut Camp, n: u32) {
    c.caps.insert("pool".into(), ("reign".into(), n));
}

/// The day's ledgers of the pool, what a seat put in and what it drew. They go by the player's
/// name, as the bench does: the next one at a seat does not inherit them, and leaving and coming
/// back does not open a new draw limit.
fn dep_key(c: &Camp, seat: usize) -> String {
    format!("pool_dep@{}", ledger_of(seat, c.seats.get(&seat).map(|s| s.name.as_str())))
}
fn draw_key(c: &Camp, seat: usize) -> String {
    format!("pool_draw@{}", ledger_of(seat, c.seats.get(&seat).map(|s| s.name.as_str())))
}
pub(super) fn ledger_of(seat: usize, name: Option<&str>) -> String {
    match name.filter(|n| !super::nameless(n)) {
        Some(n) => format!("={n}"),
        None => seat.to_string(),
    }
}

/// What a seat put in less what it drew today.
fn own_balance(c: &Camp, seat: usize, f: Option<super::game::Facts>) -> u32 {
    day_n(c, &dep_key(c, seat), f).saturating_sub(day_n(c, &draw_key(c, seat), f)).min(cap_n(c, "pool"))
}

/// Who left takes their share of the pool to the bench (booked as drawn), who is back puts it into
/// the pool again (booked as put in). Returns the seats that changed hands.
fn bench_pool(c: &mut Camp, h: &mut Host, f: Option<super::game::Facts>) -> Vec<usize> {
    let names: BTreeMap<usize, (u16, String)> = c.seats.iter().map(|(k, s)| (*k, (s.peer, s.name.clone()))).collect();
    let was = std::mem::replace(&mut h.names, names.clone());
    let changed: Vec<usize> = was.keys().chain(names.keys()).copied().filter(|s| was.get(s) != names.get(s)).collect::<BTreeSet<_>>().into_iter().collect();
    // Also when the pool closes with them (one monarch left): their share is not that one's.
    let held = rules::anyone(&c.reign, CrewKind::CommonPurse).is_some();
    let present = c.reign.players();
    for seat in &changed {
        let Some((_, name)) = was.get(seat).filter(|_| held) else { continue };
        let who = ledger_of(*seat, Some(name));
        let (dep, draw) = (format!("pool_dep@{who}"), format!("pool_draw@{who}"));
        if super::nameless(name) {
            // Nobody to keep it for: it stays the crew's, and the seat's ledgers start empty.
            c.caps.remove(&dep);
            c.caps.remove(&draw);
            continue;
        }
        let share = rules::leave_share(day_n(c, &dep, f), day_n(c, &draw, f), cap_n(c, "pool"), present + 1);
        if share > 0 {
            set_pool_count(c, cap_n(c, "pool") - share);
            add_day(c, &draw, f, share);
            let k = format!("pool_bench@{name}");
            let had = cap_n(c, &k);
            c.caps.insert(k, ("reign".into(), had + share));
            note(h, format!("Common Purse: {name} left; their share of {share} waits on the bench"));
        }
    }
    for seat in &changed {
        let Some((_, name)) = names.get(seat) else { continue };
        if let Some(e) = c.caps.remove(&format!("pool_bench@{name}")) {
            set_pool_count(c, cap_n(c, "pool") + e.1);
            add_day(c, &dep_key(c, *seat), f, e.1);
            note(h, format!("Common Purse: {name} is back; {} goes back into the pool", e.1));
        }
    }
    changed
}

/// Coins a seat caught into the pool: what fits goes in, the rest back to its purse.
unsafe fn deposit(rt: &Runtime, c: &mut Camp, h: &mut Host, seat: usize, put: u32, f: Option<super::game::Facts>) {
    if !pool_on(c) {
        give(rt, c, seat, put);
        return;
    }
    let count = cap_n(c, "pool");
    let fits = put.min(pool_cap(c).saturating_sub(count));
    set_pool_count(c, count + fits);
    add_day(c, &dep_key(c, seat), f, fits);
    if put > fits {
        note(h, format!("Common Purse: slot {seat} caught {put}, {} did not fit and went back", put - fits));
        give(rt, c, seat, put - fits);
    }
}

unsafe fn pool_tick(rt: &Runtime, c: &mut Camp, h: &mut Host, f: Option<super::game::Facts>, now: u64) -> PoolView {
    let on = pool_on(c);
    // Seat 0 is this machine.
    let (put, took) = stash::take_pool_moves();
    if put > 0 {
        deposit(rt, c, h, ME, put, f);
    }
    if took > 0 {
        let n = cap_n(c, "pool").saturating_sub(took);
        set_pool_count(c, n);
        add_day(c, &draw_key(c, ME), f, took);
    }
    let present = c.reign.present();
    if !on {
        // The writ is gone (or the crew is one): what the pool held goes back to the purses.
        let left = cap_n(c, "pool");
        if left > 0 && !present.is_empty() {
            let each = left / present.len() as u32;
            for (i, seat) in present.iter().enumerate() {
                let n = each + (i == 0) as u32 * (left % present.len() as u32);
                super::pay_purse(rt, c, *seat, Cost { coins: n, gems: 0 });
            }
            note(h, format!("Common Purse: closed; {left} coins went back to the purses"));
            set_pool_count(c, 0);
        }
        stash::set_pool(false, 0, 0);
        for (seat, s) in &c.seats {
            if h.pool_told.get(seat).is_some_and(|p| p.0.cap > 0) {
                net::send(Some(s.peer), &Msg::Pool(PoolView::default()));
            }
        }
        h.pool_told.clear();
        return PoolView::default();
    }
    let cap = pool_cap(c);
    // A leaver's room goes with them, the coins do not: until it drains, the pool may be overfull.
    let mut count = cap_n(c, "pool");
    // Batched refills by day (amendment 5): one payment per purse at 30 or less.
    let night = f.is_none_or(|f| f.night);
    if !night && now >= h.next_refill {
        h.next_refill = now + REFILL_EVERY_MS;
        let island = c.reign.island();
        for seat in &present {
            let hit_ago = now.saturating_sub(h.last_hit.get(seat).copied().unwrap_or(0));
            // Not while a rook takes coins from this purse (the refill would feed the rook).
            if h.perched.contains_key(seat) || hit_ago < 5000 || now.saturating_sub(h.last_refill.get(seat).copied().unwrap_or(0)) < REFILL_SETTLE_MS {
                continue;
            }
            let Some(purse) = economy::purse_of(rt, *seat, ME) else { continue };
            let room = rules::draw_room(day_n(c, &dep_key(c, *seat), f), day_n(c, &draw_key(c, *seat), f), island);
            let n = rules::refill(purse, count, room);
            if n > 0 {
                count -= n;
                add_day(c, &draw_key(c, *seat), f, n);
                h.last_refill.insert(*seat, now);
                super::pay_purse(rt, c, *seat, Cost { coins: n, gems: 0 });
                note(h, format!("Common Purse: {n} coins to slot {seat} (purse {purse}, pool now {count})"));
            }
        }
    }
    set_pool_count(c, count);
    let room = cap.saturating_sub(count);
    stash::set_pool(true, room, own_balance(c, ME, f));
    let mine = PoolView { count, cap, room, own: own_balance(c, ME, f) };
    let mut seats = Vec::new();
    for (seat, s) in &c.seats {
        let v = PoolView { count, cap, room, own: own_balance(c, *seat, f) };
        seats.push((*seat, s.peer, v));
    }
    for (seat, peer, v) in seats {
        let told = h.pool_told.get(&seat).is_some_and(|t| t.0 == v && now.saturating_sub(t.1) < SAY_AGAIN_MS);
        if !told && net::send(Some(peer), &Msg::Pool(v)) {
            h.pool_told.insert(seat, (v, now));
        }
    }
    mine
}

/// Coins a seat may still catch when its bag spills: into the Common Purse, or its own stash.
fn spill_room(c: &Camp, seat: usize) -> u32 {
    if pool_on(c) {
        pool_cap(c).saturating_sub(cap_n(c, "pool"))
    } else if seat == ME {
        stash::capacity().saturating_sub(stash::coins())
    } else {
        effects::stash_plan(&c.reign, seat).capacity.saturating_sub(stash::seat_said(seat))
    }
}

/// Test command `fish`.
pub fn fish(c: &mut Camp, req: &Json, seat: usize) -> Json {
    with(|s| fishing::cmd(c, &mut s.host.water, req, seat))
}

// ------------------------------------------------------------------ host: the signal

fn borders_now(rt: &Runtime) -> Option<(f32, f32)> {
    unsafe { game::borders(rt) }
}

fn inside(b: Option<(f32, f32)>, x: f32) -> bool {
    b.is_some_and(|(a, z)| x >= a && x <= z)
}

unsafe fn objects_x(rt: &Runtime, class: &str) -> Vec<(Ptr, f32)> {
    crate::rules::find_objects(rt, class).into_iter().filter_map(|o| position(rt, o).map(|p| (o, p[0]))).collect()
}

/// The builds under way. The game switches the building itself off while its scaffold stands
/// (`InitializeBuild`), so a search for live objects never finds one: start at the scaffolds.
unsafe fn sites(rt: &Runtime) -> Vec<(Ptr, f32)> {
    let up = crate::rules::find_objects(rt, "Scaffolding");
    if up.is_empty() {
        return Vec::new();
    }
    crate::debug::find_all(rt, "", "ConstructionBuildingComponent", 2000)
        .into_iter()
        .filter(|o| crate::debug::field_ptr(rt, *o, "_scaffolding").is_some_and(|s| up.contains(&s)) && call_bool(rt, *o, "get_NeedsMoreWork") == Some(true))
        .filter_map(|o| position(rt, o).map(|p| (o, p[0])))
        .collect()
}

unsafe fn on_signal(rt: &Runtime, c: &mut Camp, h: &mut Host, seat: usize, f: Option<super::game::Facts>) {
    let now = tick_ms();
    C_SIGNALS.fetch_add(1, Ordering::Relaxed);
    if h.last_signal.get(&seat).is_some_and(|t| now.saturating_sub(*t) < rules::SIGNAL_COOLDOWN_MS) {
        return;
    }
    h.last_signal.insert(seat, now);
    let held = rules::plan(&c.reign, seat);
    let Some(x) = economy::monarch_of(rt, seat, ME).and_then(|m| position(rt, m)).map(|p| p[0]) else { return };
    let reach = rules::reach(&c.reign);
    let b = borders_now(rt);
    let castle = game::castle_x(rt);
    let mut at = rules::SignalAt { leader: h.reins.iter().any(|r| r.0 == seat), ..Default::default() };
    at.roof = h.roof.as_ref().is_some_and(|r| r.1.contains(&seat));
    at.line_out = h.water.out(seat);
    let rook = held.get(&CrewKind::RookPost).map_or(0, |seals| {
        let sent = day_n(c, &format!("rook@{seat}"), f);
        rules::rook_takes(*seals, sent, c.reign.players() <= 1, h.last_send.get(&seat).map(|t| now.saturating_sub(*t)))
    });
    if let Some(seals) = held.get(&CrewKind::RookPost).filter(|_| rook > 0) {
        let mut perches = objects_x(rt, "Tower");
        if *seals >= 2 {
            perches.extend(objects_x(rt, "Wall"));
        }
        at.perch = inside(b, x) && castle.is_none_or(|cx| (cx - x).abs() > rules::ROOK_CASTLE) && perches.iter().any(|p| (p.1 - x).abs() <= rules::ROOK_PERCH * reach);
    }
    let follower = |s: usize| h.reins.iter().any(|r| r.1 == s);
    if !follower(seat) {
        at.behind = h.x.iter().filter(|(o, _)| **o != seat).find_map(|(o, ox)| {
            let face = h.facing.get(o).copied().unwrap_or(0);
            let walking = h.moving.get(o).is_some_and(|t| now.saturating_sub(*t) < 1000);
            let behind = face != 0 && (x - ox) * face as f32 <= 0.0 && (x - ox).abs() <= rules::REIN_HITCH * reach;
            let room = h.reins.iter().filter(|r| r.0 == *o).count() < rules::REIN_FOLLOWERS;
            let shaken = h.shaken.get(&(*o, seat)).is_some_and(|t| now.saturating_sub(*t) < rules::REIN_SHAKEN_MS);
            (walking && behind && room && !follower(*o) && !shaken).then_some(*o)
        });
    }
    at.standing = !follower(seat) && !h.home.contains(&seat) && h.water.standing(seat, now);
    at.alone_outside = !inside(b, x) && h.x.iter().all(|(o, ox)| *o == seat || (ox - x).abs() > ALONE * reach);
    let u = rules::resolve(at, &held);
    let said = match u {
        rules::Use::ShakeOff => {
            for r in h.reins.iter().filter(|r| r.0 == seat) {
                h.shaken.insert(*r, now);
            }
            h.reins.retain(|r| r.0 != seat);
            "Lead Rein: shook off the followers".to_string()
        }
        rules::Use::Roof => raise_roof(rt, c, h, f),
        rules::Use::Rook => {
            h.perched.insert(seat, (now + rules::ROOK_OPEN_MS, rook));
            h.last_send.insert(seat, now);
            format!("Rook Post: a rook on slot {seat}'s steed, takes {rook}")
        }
        rules::Use::Hitch(leader) => {
            h.reins.push((leader, seat));
            format!("Lead Rein: slot {seat} hitched to slot {leader}")
        }
        rules::Use::WalkHome => {
            if !h.home.contains(&seat) {
                h.home.push(seat);
            }
            "Lead Rein: the steed walks itself home".into()
        }
        rules::Use::PutAway => {
            h.water.put_away(seat, true);
            "Royal Angler: the line is in".into()
        }
        rules::Use::Cast => h.water.cast(rt, c, seat),
        rules::Use::Nothing if held.contains_key(&CrewKind::RookPost) && rook == 0 => "nothing here (no rook: not back yet, or no more sends today)".into(),
        rules::Use::Nothing => "nothing here".into(),
    };
    *lock(&LAST_SIGNAL_USE) = Some(format!("slot {seat}: {said}"));
    note(h, format!("signal from slot {seat} at x {x:.1}: {said}"));
}

// ------------------------------------------------------------------ host: rooks

unsafe fn on_send(rt: &Runtime, c: &mut Camp, h: &mut Host, seat: usize, coins: u32, f: Option<super::game::Facts>) {
    h.perched.remove(&seat);
    if coins == 0 {
        return;
    }
    let Some(fx) = f else {
        give(rt, c, seat, coins);
        return;
    };
    let solo = c.reign.players() <= 1;
    let daily = if solo { rules::ROOK_SOLO_DAILY } else { rules::ROOK_DAILY };
    let ok = within_cap(&mut c.caps, &format!("rook@{seat}"), Some((daily, CapPer::Day)), &fx, coins);
    if ok < coins {
        give(rt, c, seat, coins - ok);
    }
    if ok == 0 {
        return;
    }
    let from_x = h.x.get(&seat).copied().unwrap_or(0.0);
    let others: Vec<(usize, f32)> = h.x.iter().filter(|(s, _)| **s != seat).map(|(s, x)| (*s, *x)).collect();
    let (to, to_x) = match rules::rook_to(from_x, h.facing.get(&seat).copied().unwrap_or(0), &others) {
        Some(t) => (t, h.x[&t]),
        None => {
            // Alone: into one's own stash, or at the castle.
            let k = if seat == ME { stash::fill(ok) } else { 0 };
            if ok > k {
                if let Some(cx) = game::castle_x(rt) {
                    let _ = game::spawn(rt, false, ok - k, [cx, 0.0, 0.0]);
                }
            }
            note(h, format!("Rook Post (alone): {k} into the stash, {} at the castle", ok - k));
            return;
        }
    };
    let b = borders_now(rt);
    let lost = fx.night && (!inside(b, from_x) || !inside(b, to_x)) && economy::chance(rules::ROOK_NIGHT_LOSS);
    h.next_id += 1;
    let ms = rules::rook_ms(from_x, to_x) as u32;
    h.flights.push(HostFlight { f: Flight { id: h.next_id, from_x, to_x, ms, left_ms: ms, coins: ok, lost }, from: seat, to, t0: tick_ms() });
    note(h, format!("Rook Post: {ok} coins fly from slot {seat} to slot {to} ({ms} ms{})", if lost { ", taken by Greed on the way" } else { "" }));
}

unsafe fn flights_tick(rt: &Runtime, c: &Camp, h: &mut Host, now: u64) {
    let present = c.reign.present();
    let mut landed = Vec::new();
    h.flights.retain_mut(|fl| {
        let el = now.saturating_sub(fl.t0) as u32;
        fl.f.left_ms = fl.f.ms.saturating_sub(el);
        if fl.f.left_ms == 0 {
            landed.push(*fl);
            false
        } else {
            true
        }
    });
    for fl in landed {
        if fl.f.lost {
            continue;
        }
        let Some(to) = [fl.to, fl.from].into_iter().find(|s| present.contains(s)) else {
            // Both left: the coins stay the kingdom's, at the castle.
            if let Some(cx) = game::castle_x(rt) {
                let _ = game::spawn(rt, false, fl.f.coins, [cx, 0.0, 0.0]);
            }
            continue;
        };
        give(rt, c, to, fl.f.coins);
        note(h, format!("Rook Post: {} coins reached slot {to}", fl.f.coins));
    }
}

// ------------------------------------------------------------------ host: Raise the Roof

unsafe fn raise_roof(rt: &Runtime, c: &mut Camp, h: &mut Host, f: Option<super::game::Facts>) -> String {
    let Some((x, slots, site)) = h.roof.clone() else { return "Raise the Roof: no build".into() };
    let Some(fx) = f else { return "Raise the Roof: no clock".into() };
    let seals = rules::anyone(&c.reign, CrewKind::RaiseTheRoof).unwrap_or(1);
    let site = site as Ptr;
    // Looked up again: the sweep's pointer is up to a quarter of a second old.
    if !sites(rt).iter().any(|o| o.0 == site) {
        h.roof = None;
        return "Raise the Roof: the build is gone".into();
    }
    if within_cap(&mut c.caps, "roof", Some((rules::roof_per_day(seals), CapPer::Day)), &fx, 1) == 0 {
        return "Raise the Roof: no more today".into();
    }
    if invoke_inst(rt, site, "ForceComplete", &mut []).is_err() {
        if let Some(e) = c.caps.get_mut("roof") {
            e.1 = e.1.saturating_sub(1);
        }
        return "Raise the Roof: the build could not be finished".into();
    }
    // ForceComplete finishes it here only. The game's own last hammer blow (UpdateBuildPoints) then
    // tells the clients with this call, which does nothing while no client has caught up.
    if let Err(e) = invoke_inst(rt, site, "SendConstructionCompleteRPC", &mut []) {
        warn!("coinfall: Raise the Roof: the clients were not told the build is done: {e:?}");
    }
    h.roof = None;
    format!("Raise the Roof: the build at x {x:.1} rose at once (slots {slots:?})")
}

// ------------------------------------------------------------------ host: Even Keel

/// The writ's events (called from the poll, after that event's top-ups).
pub unsafe fn event(rt: &Runtime, c: &mut Camp, event: Event) {
    if !matches!(event, Event::Land | Event::SeasonWinter) || rules::anyone(&c.reign, CrewKind::EvenKeel).is_none() {
        return;
    }
    with(|s| {
        let h = &mut s.host;
        if h.keel.is_some() {
            // A landfall on the first snow: one sharing-out at a time, or the first one's coins
            // would go with its ledger.
            note(h, format!("Even Keel ({}): still sharing out the last one", event.name()));
            return;
        }
        let present = c.reign.present();
        if present.len() <= 1 {
            if event == Event::Land {
                let have = game::purse(rt).0;
                let gap = rules::KEEL_SOLO_TOP_UP.saturating_sub(have);
                if gap > 0 {
                    game::put(rt, gap, 0);
                    game::sparkle(rt);
                }
                note(h, format!("Even Keel (alone): topped up {gap} at landfall"));
            }
            return;
        }
        let purses: Vec<(usize, u32)> = present.iter().filter_map(|p| Some((*p, economy::purse_of(rt, *p, ME)?))).collect();
        let levies = rules::keel_levies(&purses);
        if levies.is_empty() {
            note(h, format!("Even Keel: purses {purses:?} are even already"));
            return;
        }
        let mut taken = 0;
        for (seat, n) in &levies {
            h.other_loss.insert(*seat, tick_ms());
            if *seat == ME {
                if game::charge(rt, *n, 0) {
                    taken += n;
                }
            } else if let Some(st) = c.seats.get(seat) {
                h.next_levy += 1;
                h.levies.insert(h.next_levy, Levy { seat: *seat, why: Purpose::Keel, asked: *n });
                net::send(Some(st.peer), &Msg::Levy { n: h.next_levy, coins: *n });
            }
        }
        note(h, format!("Even Keel ({}): purses {purses:?}, levies {levies:?}", event.name()));
        h.keel = Some((purses, taken, tick_ms() + LEVY_WAIT_MS));
    });
}

unsafe fn on_levied(rt: &Runtime, c: &Camp, h: &mut Host, from: usize, n: u32, taken: u32) {
    // Only the one who was asked answers it, and with no more than was asked.
    let Some(Levy { seat, why, asked }) = h.levies.get(&n).copied().filter(|l| l.seat == from) else {
        // Too late (the share-out is over): the coins go back to the purse they came from.
        let taken = taken.min(rules::KEEL_MAX_GIVE.max(rules::REIN_DAILY));
        note(h, format!("a levy of {taken} from slot {from} came too late and went back"));
        give(rt, c, from, taken);
        return;
    };
    h.levies.remove(&n);
    let taken = taken.min(asked);
    match why {
        Purpose::Keel => {
            if let Some(k) = h.keel.as_mut() {
                k.1 += taken;
            } else {
                give(rt, c, seat, taken);
            }
        }
        Purpose::Rein { leader } if !c.reign.is_present(leader) => give(rt, c, seat, taken),
        Purpose::Rein { leader } => {
            give(rt, c, leader, taken);
            note(h, format!("Lead Rein: slot {seat}'s purse paid {taken} back to slot {leader}"));
        }
    }
}

unsafe fn keel_tick(rt: &Runtime, c: &Camp, h: &mut Host, now: u64) {
    let waiting = h.levies.values().any(|v| matches!(v.why, Purpose::Keel));
    let Some((purses, total, deadline)) = h.keel.clone() else { return };
    if waiting && now < deadline {
        return;
    }
    h.levies.retain(|_, v| !matches!(v.why, Purpose::Keel));
    h.keel = None;
    // Who left meanwhile gets none of it.
    let purses: Vec<(usize, u32)> = purses.into_iter().filter(|p| c.reign.is_present(p.0)).collect();
    let pays = rules::keel_pays(&purses, total);
    for (seat, n) in &pays {
        give(rt, c, *seat, *n);
    }
    note(h, format!("Even Keel: {total} coins shared out {pays:?}"));
}

// ------------------------------------------------------------------ host: the sweep

/// The siege's portal: where the most monarchs are within reach.
unsafe fn siege_sweep(rt: &Runtime, c: &Camp, h: &mut Host) -> bool {
    h.siege = None;
    h.siege_reward.clear();
    if !c.reign.kingdom().iter().any(|k| c.reign.card(*k).effects.contains(&kmp_coinfall::card::Effect::Crew(CrewKind::TwoCrownSiege))) {
        return false;
    }
    let reach = rules::reach(&c.reign);
    let need = rules::crowd(c.reign.players());
    let xs: Vec<(usize, f32)> = h.x.iter().map(|(s, x)| (*s, *x)).collect();
    let best = objects_x(rt, "Portal").into_iter().map(|(_, px)| (px, rules::near(&xs, px, rules::SIEGE_RADIUS * reach))).max_by_key(|p| p.1.len());
    let Some((px, near)) = best else { return false };
    h.siege_reward = rules::near(&xs, px, rules::SIEGE_REWARD_RADIUS * reach);
    let on = near.len() >= need;
    if on {
        h.siege = Some((px, near));
    }
    on
}

/// A portal fell (the poll's edge): the crew's Crown screen, once an island.
pub fn portal_fell(c: &mut Camp, f: &super::game::Facts) -> bool {
    with(|s| {
        let h = &mut s.host;
        let need = rules::crowd(c.reign.players());
        if h.siege_reward.len() < need || !c.reign.kingdom().iter().any(|k| c.reign.card(*k).effects.contains(&kmp_coinfall::card::Effect::Crew(CrewKind::TwoCrownSiege))) {
            return false;
        }
        if within_cap(&mut c.caps, "siege", Some((1, CapPer::Island)), f, 1) == 0 {
            return false;
        }
        let id = c.reign.open_crew_crown();
        note(h, format!("Two-Crown Siege: {} crowns broke the portal; the crew drafts a Crown (screen {id})", h.siege_reward.len()));
        true
    })
}

unsafe fn roof_sweep(rt: &Runtime, c: &Camp, h: &mut Host) {
    h.roof = None;
    if rules::anyone(&c.reign, CrewKind::RaiseTheRoof).is_none() {
        return;
    }
    let reach = rules::reach(&c.reign);
    let crowned: Vec<(usize, f32)> = h.x.iter().filter(|(s, _)| economy::monarch_of(rt, **s, ME).and_then(|m| call_bool(rt, m, "get_hasCrown")) == Some(true)).map(|(s, x)| (*s, *x)).collect();
    let need = if c.reign.players() <= 1 { 1 } else { 2 };
    for (site, x) in sites(rt) {
        let near = rules::near(&crowned, x, rules::ROOF_REACH * reach);
        if near.len() >= need {
            h.roof = Some((x, near, site as usize));
            return;
        }
    }
}

unsafe fn reins_tick(rt: &Runtime, c: &mut Camp, h: &mut Host, f: Option<super::game::Facts>) {
    let present = c.reign.present();
    let b = borders_now(rt);
    let dusk_out = |x: f32| f.is_some_and(|f| f.night) && !inside(b, x);
    let x = h.x.clone();
    let mut broke = Vec::new();
    h.reins.retain(|(l, fo)| {
        let (Some(lx), Some(fx)) = (x.get(l), x.get(fo)) else { return false };
        let keep = present.contains(l) && present.contains(fo) && (lx - fx).abs() <= rules::REIN_BREAK && !dusk_out(*lx) && !dusk_out(*fx);
        if !keep {
            broke.push((*l, *fo));
        }
        keep
    });
    for r in broke {
        note(h, format!("Lead Rein: the rein {r:?} broke"));
    }
    h.home.retain(|s| present.contains(s) && x.get(s).is_some_and(|x| !inside(b, *x)));
    // What a leader pays, the follower's purse pays back (critique K20). Drops are gathered until
    // the purse is quiet: one that spilled, was hit, fed a rook or was levied meanwhile pays
    // nothing (seen live: an overfull bag spilling into the Common Purse was charged as building).
    note_fell(h, ME, not_paid());
    let now = tick_ms();
    let leaders: BTreeSet<usize> = h.reins.iter().map(|r| r.0).collect();
    h.leader_purse.retain(|l, _| leaders.contains(l));
    h.rein_due.retain(|l, _| leaders.contains(l));
    for l in leaders {
        let Some(now_p) = economy::purse_of(rt, l, ME) else { continue };
        let was = h.leader_purse.insert(l, now_p).unwrap_or(now_p);
        if let Some(r) = rules::rein_run(h.rein_due.get(&l).copied(), was, now_p, now) {
            h.rein_due.insert(l, r);
        }
        if h.perched.contains_key(&l) {
            h.other_loss.insert(l, now);
        }
        let Some(run) = h.rein_due.get(&l).copied() else { continue };
        let paid = run.before.saturating_sub(now_p);
        let other = h.other_loss.get(&l).copied().max(h.last_hit.get(&l).copied());
        let Some(payment) = rules::rein_settles(run.first, run.last, other, now) else { continue };
        h.rein_due.remove(&l);
        if !payment {
            continue;
        }
        let followers: Vec<usize> = h.reins.iter().filter(|r| r.0 == l).map(|r| r.1).collect();
        for fo in followers {
            let Some(fp) = economy::purse_of(rt, fo, ME) else { continue };
            let today = day_n(c, &format!("rein@{fo}"), f);
            let n = rules::rein_pay(paid, fp, today);
            if n == 0 {
                continue;
            }
            add_day(c, &format!("rein@{fo}"), f, n);
            if fo == ME {
                if game::charge(rt, n, 0) {
                    give(rt, c, l, n);
                    note(h, format!("Lead Rein: our purse paid {n} back to slot {l}"));
                }
            } else if let Some(st) = c.seats.get(&fo) {
                h.next_levy += 1;
                h.levies.insert(h.next_levy, Levy { seat: fo, why: Purpose::Rein { leader: l }, asked: n });
                net::send(Some(st.peer), &Msg::Levy { n: h.next_levy, coins: n });
            }
            break;
        }
    }
}

/// A seat's count of coins lost without paying ([`not_paid`]) went up.
fn note_fell(h: &mut Host, seat: usize, fell: u32) {
    if h.fell.insert(seat, fell).is_some_and(|was| was != fell) {
        h.other_loss.insert(seat, tick_ms());
    }
}

/// Host: hits it saw (step 0's notice, Hue and Cry, a hit breaks a rein).
unsafe fn hits(c: &mut Camp, h: &mut Host, now: u64, f: Option<super::game::Facts>) {
    let hue = rules::anyone(&c.reign, CrewKind::HueAndCry);
    for hit in stash::take_hits() {
        h.last_hit.insert(hit.seat, now);
        if !hit.local {
            if let Some(st) = c.seats.get(&hit.seat) {
                net::send(Some(st.peer), &Msg::Hit { lost: hit.lost, armour: hit.armour, left: hit.left });
            }
        }
        if hit.armour > 0 && !hit.local && pool_on(c) {
            // Armour from the Common Purse: the seat's own balance in it pays (amendment 6).
            let n = cap_n(c, "pool").saturating_sub(hit.armour);
            set_pool_count(c, n);
            add_day(c, &draw_key(c, hit.seat), f, hit.armour);
        }
        if h.water.put_away(hit.seat, false) {
            note(h, format!("Royal Angler: slot {} was hit; the line and the row are gone", hit.seat));
        }
        let before = h.reins.len();
        h.reins.retain(|r| r.0 != hit.seat && r.1 != hit.seat);
        if h.reins.len() != before {
            note(h, format!("Lead Rein: slot {} was hit; the rein broke", hit.seat));
        }
        if let (Some(seals), true) = (hue, hit.lost > 0) {
            if h.alarms.hit(hit.seat, hit.x, now, rules::alarm_ms(seals)) {
                note(h, format!("Hue and Cry: slot {} struck at x {:.1}; the alarm is up", hit.seat, hit.x));
            }
        }
    }
}

unsafe fn host_tick(rt: &Runtime, l: &mut Live, now: u64) {
    let f = l.facts;
    let Some(c) = l.camp.as_mut() else { return };
    with(|s| {
        let h = &mut s.host;
        hits(c, h, now, f);
        for seat in bench_pool(c, h, f) {
            // A new face (or an empty seat): nothing kept for the last one, and everything told.
            stash::forget_seat(seat);
            h.pool_told.remove(&seat);
            h.levies.retain(|_, l| l.seat != seat);
            h.reins.retain(|r| r.0 != seat && r.1 != seat);
            h.home.retain(|s| *s != seat);
            h.perched.remove(&seat);
            h.leader_purse.remove(&seat);
            h.rein_due.remove(&seat);
            h.fell.remove(&seat);
            h.water.forget_seat(seat);
            gold::forget_seat(seat);
            h.sent_view = None;
        }
        fishing::tick(rt, c, &mut h.water, spill_room, now >= h.next_sweep);
        if now < h.next_sweep {
            return;
        }
        h.next_sweep = now + SWEEP_MS;
        let present = c.reign.present();
        for seat in &present {
            let Some(x) = economy::monarch_of(rt, *seat, ME).and_then(|m| position(rt, m)).map(|p| p[0]) else { continue };
            h.water.saw(*seat, x, now);
            if let Some(was) = h.x.insert(*seat, x) {
                let d = x - was;
                if d.abs() > 0.02 {
                    h.facing.insert(*seat, d.signum() as i32);
                    h.moving.insert(*seat, now);
                }
            }
        }
        h.x.retain(|k, _| present.contains(k));
        h.alarms.tick(now, &present);
        h.perched.retain(|_, p| p.0 > now);
        flights_tick(rt, c, h, now);
        keel_tick(rt, c, h, now);
        let siege = siege_sweep(rt, c, h);
        roof_sweep(rt, c, h);
        reins_tick(rt, c, h, f);
        gold::sweep(rt, c, &h.x, f, now);
        let mine = pool_tick(rt, c, h, f, now);
        s.own.pool = mine;
        // Armour and Kin Full for every seat the host hits.
        let kin_full = rules::kin(&c.reign) == kmp_coinfall::engine::Threshold::Full;
        let reach = rules::reach(&c.reign);
        let pooled = pool_on(c);
        let seats: Vec<_> = present
            .iter()
            .map(|p| {
                let x = h.x.get(p).copied();
                let shoulder = kin_full && x.is_some_and(|x| h.x.iter().any(|(o, ox)| o != p && (ox - x).abs() <= SHOULDER * reach));
                (*p, effects::stash_plan(&c.reign, *p), shoulder, pooled.then(|| own_balance(c, *p, f)))
            })
            .collect();
        stash::set_seats(&seats);
        // This machine's own windows.
        let me_x = h.x.get(&ME).copied();
        let near = me_x.is_some_and(|x| h.x.iter().any(|(o, ox)| *o != ME && (ox - x).abs() <= NEAR_CREW * reach));
        let target = h.alarms.open.filter(|a| a.victim != ME || present.len() <= 1).map(|a| if a.victim == ME { game::castle_x(rt).unwrap_or(a.x) } else { a.x });
        let answering = match (me_x, target) {
            (Some(x), Some(t)) => rules::answering(x, h.facing.get(&ME).copied().unwrap_or(0), t) && h.moving.get(&ME).is_some_and(|m| now.saturating_sub(*m) < 600),
            _ => false,
        };
        let o = &mut s.own;
        if (o.near_crew, o.answering, o.siege) != (near, answering, siege) {
            o.near_crew = near;
            o.answering = answering;
            o.siege = siege;
            NEXT_SWEEP.store(0, Ordering::Release);
        }
        // What every screen draws.
        let view = CrewView {
            alarm: h.alarms.open.map(|a| (a.victim as u32, a.x, a.until.saturating_sub(now) as u32)),
            perched: h.perched.iter().map(|(s, p)| (*s as u32, p.0.saturating_sub(now) as u32, p.1)).collect(),
            flights: h.flights.iter().map(|f| f.f).collect(),
            siege: h.siege.as_ref().map(|(x, v)| (*x, v.iter().map(|s| *s as u32).collect())),
            roof: h.roof.as_ref().map(|(x, v, _)| (*x, v.iter().map(|s| *s as u32).collect())),
            reins: h.reins.iter().map(|r| (r.0 as u32, r.1 as u32)).collect(),
            home: h.home.iter().map(|s| *s as u32).collect(),
            lines: h.water.views(c),
        };
        let timed = view.alarm.is_some() || !view.perched.is_empty() || !view.flights.is_empty() || !view.lines.is_empty();
        let every = if timed { VIEW_EVERY_MS } else { SAY_AGAIN_MS };
        let send = match &h.sent_view {
            Some((v, at)) => v.shape() != view.shape() || (view != CrewView::default() && now.saturating_sub(*at) >= every),
            None => true,
        };
        if send {
            for st in c.seats.values() {
                net::send(Some(st.peer), &Msg::Crew(view.clone()));
            }
            h.sent_view = Some((view.clone(), now));
        }
        s.own.view = view;
        s.own.view_at = now;
    });
}

// ------------------------------------------------------------------ owner

unsafe fn own_tick(rt: &Runtime, l: &mut Live, me: usize, host: bool) {
    let now = tick_ms();
    let s = super::settings();
    let line_out = with(|st| now.saturating_sub(st.own.view_at) < fishing::STALE_MS && st.own.view.lines.iter().any(|l| l.slot as usize == me));
    if let Some(src) = signal_pressed(rt, &s) {
        let rod = super::table(l).is_some_and(|t| rules::plan(t.r, t.me).contains_key(&CrewKind::RoyalAngler));
        // A cast or a line coming in answers for itself; a rearing steed would shake the rod.
        if !fishing::pressed(rod, line_out) {
            rear(rt);
        }
        info!("coinfall: signal ({src})");
        if host {
            let f = l.facts;
            if let Some(c) = l.camp.as_mut() {
                with(|st| on_signal(rt, c, &mut st.host, ME, f));
            }
        } else {
            net::send(Some(kmp_net::HOST_PEER), &Msg::Signal);
        }
    }
    let monarch = local_monarch(rt);
    let my_x = monarch.and_then(|m| position(rt, m)).map(|p| p[0]);
    if fishing::own_stop(my_x, line_out) {
        if host {
            with(|st| st.host.water.put_away(ME, true));
        } else {
            net::send(Some(kmp_net::HOST_PEER), &Msg::Let);
        }
    }
    let (view, view_at) = with(|st| (st.own.view.clone(), st.own.view_at));
    let age = now.saturating_sub(view_at) as u32;
    // The rook: perched on this steed in the host's word.
    if let Some(p) = view.perched.iter().find(|p| p.0 as usize == me) {
        let left = p.1.saturating_sub(age) as u64;
        if left > 0 && now > ROOK_SEEN_END.load(Ordering::Acquire) + 1000 {
            ROOK_SEEN_END.store(now + left, Ordering::Release);
            ROOK_X.store(my_x.unwrap_or(0.0).to_bits(), Ordering::Release);
            ROOK_NEXT.store(now + ROOK_TAKE_MS, Ordering::Release);
            ROOK_MAX.store(p.2, Ordering::Release);
            ROOK_LOADED.store(0, Ordering::Release);
            ROOK_UNTIL.store(now + left, Ordering::Release);
        }
    }
    // Every tower in the game is a payable, so the pay key there pays the tower: the rook takes
    // coins from the purse itself while the monarch stands, one at the game's pay cadence.
    if now < ROOK_UNTIL.load(Ordering::Acquire) {
        let at = f32::from_bits(ROOK_X.load(Ordering::Acquire));
        let d = my_x.map_or(f32::MAX, |x| (x - at).abs());
        if d > ROOK_LEAVE {
            ROOK_UNTIL.store(now, Ordering::Release);
        } else if d <= ROOK_STAND && now >= ROOK_NEXT.load(Ordering::Acquire) && ROOK_LOADED.load(Ordering::Acquire) < ROOK_MAX.load(Ordering::Acquire) {
            ROOK_NEXT.store(now + ROOK_TAKE_MS, Ordering::Release);
            if game::charge(rt, 1, 0) {
                ROOK_LOADED.fetch_add(1, Ordering::AcqRel);
                C_ROOK_COINS.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    if let Some(k) = rook_ready() {
        if host {
            let f = l.facts;
            if let Some(c) = l.camp.as_mut() {
                with(|st| on_send(rt, c, &mut st.host, ME, k, f));
            }
        } else {
            net::send(Some(kmp_net::HOST_PEER), &Msg::Send { n: 0, coins: k });
        }
    }
    // A client tells the host its stash (for armour on the host) and what it caught into the pool.
    if !host {
        let (coins, cap) = (stash::coins(), stash::capacity());
        let (put, _) = stash::take_pool_moves();
        let fell = not_paid();
        let told = with(|st| (st.own.told_stash, st.own.told_at));
        let ago = now.saturating_sub(told.1);
        if put > 0 || ((coins, cap, fell) != told.0 && ago >= STASH_TELL_MS) || (coins > 0 && ago >= SAY_AGAIN_MS) {
            net::send(Some(kmp_net::HOST_PEER), &Msg::Stash { coins, cap, put, fell });
            with(|st| {
                st.own.told_stash = (coins, cap, fell);
                st.own.told_at = now;
            });
        }
    }
    // Lead Rein: a led steed is steered from here; the player's own direction takes it back.
    let leader = view.reins.iter().find(|r| r.1 as usize == me).map(|r| r.0 as usize);
    let home = view.home.contains(&(me as u32));
    let target = match (leader, home) {
        (Some(ld), _) => economy::monarch_of(rt, ld, me).and_then(|m| position(rt, m)).map(|p| {
            let face = with(|st| st.host.facing.get(&ld).copied()).unwrap_or_else(|| (p[0] - my_x.unwrap_or(p[0])).signum() as i32);
            rules::rein_target(p[0], face)
        }),
        (None, true) => game::castle_x(rt),
        _ => None,
    };
    let led = target.is_some();
    match (target, my_x) {
        (Some(t), Some(x)) => {
            let dir = if (t - x).abs() < 0.4 { 0 } else { (t - x).signum() as i32 };
            super::input::steer(monarch, dir);
            if super::input::own_dir_held_ms() >= rules::REIN_LET_GO_MS {
                super::input::steer(None, 0);
                if host {
                    with(|st| {
                        st.host.reins.retain(|r| r.1 != ME);
                        st.host.home.retain(|x| *x != ME);
                    });
                } else {
                    net::send(Some(kmp_net::HOST_PEER), &Msg::Let);
                }
            }
        }
        _ => super::input::steer(None, 0),
    }
    // A led steed does not tire; a leader tires x1.15 a follower (the field plan's windows read
    // `answering` for the speed; the rein's stamina is a direct write below).
    if led {
        crate::coinfall::game::rest_steed(rt);
    }
    with(|st| st.own.was_led = led);
    // A client's crew windows, from the host's view and the puppets.
    if !host {
        let alarm = view.alarm.filter(|a| a.2 > age);
        let xs: Vec<(usize, f32)> = crate::players::players().seen(rt).into_iter().filter_map(|m| Some((m.slot as usize, position(rt, m.monarch as Ptr)?[0]))).collect();
        let reach = super::table(l).map_or(1.0, |t| rules::reach(t.r));
        let near = my_x.is_some_and(|x| xs.iter().any(|(s, ox)| *s != me && (ox - x).abs() <= NEAR_CREW * reach));
        let dir = super::input::own_dir();
        let answering = match (my_x, alarm) {
            (Some(x), Some(a)) if a.0 as usize != me => rules::answering(x, dir, a.1),
            _ => false,
        };
        with(|st| {
            let o = &mut st.own;
            if (o.near_crew, o.answering) != (near, answering) {
                o.near_crew = near;
                o.answering = answering;
                NEXT_SWEEP.store(0, Ordering::Release);
            }
        });
    }
}

/// Every frame while Coinfall acts.
pub unsafe fn tick(rt: &Runtime, l: &mut Live) {
    let role = crate::modnet::role();
    let now = tick_ms();
    let host = role != crate::modnet::Role::Client;
    let me = if host { ME } else { crate::nplayer::client_slot().map_or(usize::MAX, |s| s as usize) };
    if host {
        host_tick(rt, l, now);
    }
    own_tick(rt, l, me, host);
    let (lines, age) = with(|s| (s.own.view.lines.clone(), tick_ms().saturating_sub(s.own.view_at)));
    fishing::show(rt, &lines, age, me);
    gold::show(rt);
    cues(rt, me);
}

// ------------------------------------------------------------------ cues (pixel art)

struct Art {
    bang: usize,
    rook: [usize; 2],
    glint: usize,
    crown: Option<usize>,
    coin: Option<usize>,
    ropes: BTreeMap<(i32, i32), usize>,
    tie: BTreeMap<usize, usize>,
}

static ART: Mutex<Option<Art>> = Mutex::new(None);
const RED: [u8; 4] = [0xf9, 0x5e, 0x39, 255];
const COPPER: [u8; 4] = [0xcb, 0xa2, 0x4c, 255];
const LEATHER: [u8; 4] = [0x6b, 0x4a, 0x2a, 255];
/// The Common Purse's tally sits in the bottom-left corner, over the water: the draft badge has
/// the top-left one, and its size on screen is the canvas's, not the overlay's (seen live).
const POOL_Y: i32 = 4;

fn rgba(c: [f32; 4]) -> [u8; 4] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

unsafe fn handle(rt: &Runtime, s: Ptr) -> usize {
    (rt.api.il2cpp_gchandle_new)(s, false)
}

unsafe fn target(rt: &Runtime, h: usize) -> Ptr {
    (rt.api.il2cpp_gchandle_get_target)(h as _)
}

/// Our own pixels: `rows` of '#' (outline dark), 'o' (fill), '*' (glint), '.' clear.
unsafe fn sprite(rt: &Runtime, name: &str, rows: &[&str], fill: [u8; 4], dark: [u8; 4]) -> Option<usize> {
    let w = rows[0].len() as i32;
    let px: Vec<[u8; 4]> = rows.iter().flat_map(|r| r.chars()).map(|ch| match ch {
        '#' => dark,
        'o' => fill,
        '*' => COPPER,
        _ => [0; 4],
    }).collect();
    overlay::sprite_from_pixels(rt, name, w, rows.len() as i32, &px).ok().map(|s| handle(rt, s))
}

unsafe fn art(rt: &Runtime) -> Option<std::sync::MutexGuard<'static, Option<Art>>> {
    let mut g = lock(&ART);
    let fresh = g.as_ref().is_some_and(|a| overlay::alive(rt, target(rt, a.bang)));
    if !fresh {
        let (_, dark) = overlay::text_palette(rt);
        let dark = rgba(dark);
        // The alarm: a 3x7 "!" in the gem's red, outlined.
        let bang = sprite(rt, "kmp_crew_bang", &["#####", "#ooo#", "#ooo#", "#ooo#", "#ooo#", "#####", "#ooo#", "#####"], RED, dark)?;
        // The rook: 7x5, wings up and down.
        let up = sprite(rt, "kmp_crew_rook_up", &["#.....#", "##...##", ".#####.", "..###o#", "...#..."], dark, dark)?;
        let down = sprite(rt, "kmp_crew_rook_down", &[".......", "..###..", "#######", "#.###o#", "...#..."], dark, dark)?;
        let glint = sprite(rt, "kmp_crew_glint", &["*"], COPPER, dark)?;
        // crowns_1 crops to a 6x1 strip (seen live); crown_loading_0 is the badge's own crown.
        let crown = ["crown_loading_0"].iter().find_map(|n| crate::counter::sprite_named(rt, n)).and_then(|s| overlay::crop_to_pixels(rt, s, 0).ok()).map(|(s, _)| handle(rt, s));
        let coin = crate::counter::sprite_named(rt, "coin_spin_0").and_then(|s| overlay::crop_to_pixels(rt, s, 0).ok()).map(|(s, _)| handle(rt, s));
        *g = Some(Art { bang, rook: [up, down], glint, crown, coin, ropes: BTreeMap::new(), tie: BTreeMap::new() });
    }
    Some(g)
}

/// A stepped 1-px rope `w` pixels long that sags `sag` pixels in the middle.
unsafe fn rope(rt: &Runtime, a: &mut Art, w: i32, sag: i32) -> Option<Ptr> {
    let key = (w, sag);
    if let Some(h) = a.ropes.get(&key) {
        return Some(target(rt, *h));
    }
    let h = sag + 1;
    let mut px = vec![[0u8; 4]; (w * h) as usize];
    for x in 0..w {
        // A parabola on whole pixels: 0 at the ends, `sag` in the middle.
        let t = x as f32 / (w - 1).max(1) as f32;
        let y = (4.0 * sag as f32 * t * (1.0 - t)).round() as i32;
        px[(y * w + x) as usize] = LEATHER;
    }
    // Kept for good: a rein is never longer than its breaking length, so there are few of them.
    let s = overlay::sprite_from_pixels(rt, "kmp_crew_rope", w, h, &px).ok()?;
    a.ropes.insert(key, handle(rt, s));
    Some(s)
}

/// The Common Purse's tie: one copper pixel per monarch, dark between.
unsafe fn tie(rt: &Runtime, a: &mut Art, n: usize) -> Option<Ptr> {
    if let Some(h) = a.tie.get(&n) {
        return Some(target(rt, *h));
    }
    let (_, dark) = overlay::text_palette(rt);
    let w = (n * 2 + 1) as i32;
    let mut px = Vec::new();
    for row in 0..2 {
        for x in 0..w {
            px.push(if x % 2 == 1 && row == 0 { COPPER } else { rgba(dark) });
        }
    }
    let s = overlay::sprite_from_pixels(rt, "kmp_crew_tie", w, 2, &px).ok()?;
    a.tie.insert(n, handle(rt, s));
    Some(s)
}

/// Where a world point is on the overlay, in game pixels from the bottom left.
struct Proj {
    left: f32,
    bottom: f32,
    ppu: f32,
    w: i32,
}

impl Proj {
    fn at(&self, x: f32, y: f32) -> (i32, i32) {
        (((x - self.left) * self.ppu).round() as i32, ((y - self.bottom) * self.ppu).round() as i32)
    }
    fn on(&self, px: i32) -> bool {
        px > -16 && px < self.w + 16
    }
}

unsafe fn cues(rt: &Runtime, me: usize) {
    let now = tick_ms();
    let (view, age, pool) = with(|s| (s.own.view.clone(), now.saturating_sub(s.own.view_at) as u32, s.own.pool));
    let mut keep: Vec<String> = Vec::new();
    let (Some(wv), Some((sw, sh))) = (overlay::world_view(rt), overlay::screen_px(rt)) else { return };
    if crate::overlay::not_playable_reason(rt).is_some() {
        overlay::retain(rt, OWNER, &[]);
        return;
    }
    let p = Proj { left: wv.x - wv.half_w, bottom: wv.y - wv.half_h, ppu: sh as f32 / (2.0 * wv.half_h), w: sw };
    let Some(mut g) = art(rt) else { return };
    let Some(a) = g.as_mut() else { return };
    let monarchs: BTreeMap<usize, [f32; 3]> = crate::players::players().seen(rt).into_iter().filter_map(|m| Some((m.slot as usize, position(rt, m.monarch as Ptr)?))).collect();
    let show = |key: String, h: usize, x: i32, y: i32, keep: &mut Vec<String>| {
        if p.on(x) {
            overlay::icon(rt, OWNER, &key, target(rt, h), Anchor::BottomLeft, x, y);
            keep.push(key);
        }
    };
    // Hue and Cry: "!" over the struck crown, two frames on, two off.
    if let Some((victim, x, left)) = view.alarm.filter(|a| a.2 > age) {
        let _ = left;
        let at = monarchs.get(&(victim as usize)).copied().unwrap_or([x, 0.0, 0.0]);
        if (now / 200) % 2 == 0 {
            let (px, py) = p.at(at[0], at[1] + 3.0);
            show("alarm".into(), a.bang, px - 2, py, &mut keep);
        }
    }
    // Rooks: perched (with its load) and flying.
    let frame = ((now / 125) % 2) as usize;
    for (slot, left, max) in &view.perched {
        if *left <= age {
            continue;
        }
        let Some(at) = monarchs.get(&(*slot as usize)) else { continue };
        let (px, py) = p.at(at[0], at[1] + 3.0);
        show(format!("rook_p{slot}"), a.rook[0], px - 3, py, &mut keep);
        let loaded = if *slot as usize == me { ROOK_LOADED.load(Ordering::Relaxed) } else { 0 };
        if p.on(px) {
            let k = format!("rook_n{slot}");
            // The overlay's digits have no "/": the coins in it, under its own number.
            let _ = max;
            overlay::text(rt, OWNER, &k, &loaded.to_string(), Anchor::BottomLeft, px - 1, py + 7);
            keep.push(k);
        }
    }
    for f in &view.flights {
        let left = f.left_ms.saturating_sub(age);
        if left == 0 {
            continue;
        }
        let t = 1.0 - left as f32 / f.ms.max(1) as f32;
        let x = f.from_x + (f.to_x - f.from_x) * t;
        let (px, py) = p.at(x, wv.y - wv.half_h + 2.0 * wv.half_h * 0.7);
        show(format!("rook_f{}", f.id), a.rook[frame], px - 3, py, &mut keep);
        if !f.lost {
            show(format!("rook_g{}", f.id), a.glint, px, py - 1, &mut keep);
        }
    }
    // Crown pips over a siege's portal or a build two crowns stand at.
    if let Some(crown) = a.crown {
        let cw = overlay::sprite_px(rt, target(rt, crown)).map_or(8, |s| s.0);
        for (what, at) in [("siege", &view.siege), ("roof", &view.roof)] {
            let Some((x, slots)) = at else { continue };
            let (px, py) = p.at(*x, wv.y - wv.half_h + 2.0 * wv.half_h * 0.62);
            let total = slots.len() as i32 * (cw + 2) - 2;
            for (i, s) in slots.iter().enumerate() {
                show(format!("{what}_{s}"), crown, px - total / 2 + i as i32 * (cw + 2), py, &mut keep);
            }
        }
    }
    // Reins: a stepped rope from the follower's bridle to the leader's saddle.
    for (ld, fo) in &view.reins {
        let (Some(la), Some(fa)) = (monarchs.get(&(*ld as usize)), monarchs.get(&(*fo as usize))) else { continue };
        let (lx, ly) = p.at(la[0], la[1] + 1.2);
        let (fx, _) = p.at(fa[0], fa[1] + 1.2);
        let w = (lx - fx).abs().max(2);
        let sag = if w > 40 { 1 } else { 2 };
        if let Some(r) = rope(rt, a, w, sag) {
            let k = format!("rein_{ld}_{fo}");
            if p.on(lx.min(fx)) {
                overlay::icon(rt, OWNER, &k, r, Anchor::BottomLeft, lx.min(fx), ly - sag);
                keep.push(k);
            }
        }
    }
    // The Common Purse: the game's coin, the pool in our digits, the crew's tie under them.
    if pool.cap > 0 || stash::pooled() {
        let n = monarchs.len().clamp(1, 8);
        if let Some(c) = a.coin {
            overlay::icon(rt, OWNER, "pool_coin", target(rt, c), Anchor::BottomLeft, 4, POOL_Y + 3);
            keep.push("pool_coin".into());
        }
        overlay::text(rt, OWNER, "pool_n", &pool.count.to_string(), Anchor::BottomLeft, 16, POOL_Y + 5);
        keep.push("pool_n".into());
        if let Some(t) = tie(rt, a, n) {
            overlay::icon(rt, OWNER, "pool_tie", t, Anchor::BottomLeft, 4, POOL_Y);
            keep.push("pool_tie".into());
        }
    }
    drop(g);
    overlay::retain(rt, OWNER, &keep);
}

// ------------------------------------------------------------------ state for ctl

pub fn state() -> Json {
    with(|s| {
        let h = &s.host;
        let o = &s.own;
        Json::obj()
            .with("signals", C_SIGNALS.load(Ordering::Relaxed))
            .with("signals_ignored", C_SIGNALS_IGNORED.load(Ordering::Relaxed))
            .with("last_ignored", lock(&LAST_IGNORED).clone())
            .with("rears", C_REARS.load(Ordering::Relaxed))
            .with("last_signal", lock(&LAST_SIGNAL_USE).clone())
            .with("near_crew", o.near_crew)
            .with("answering", o.answering)
            .with("siege", o.siege)
            .with("led", o.was_led)
            .with("steered_frames", super::input::C_STEERED.load(Ordering::Relaxed))
            .with("alarms", Json::obj().with("raised", h.alarms.raised).with("refused", h.alarms.refused))
            .with(
                "rook",
                Json::obj()
                    .with("open_ms", ROOK_UNTIL.load(Ordering::Relaxed).saturating_sub(tick_ms()))
                    .with("max", ROOK_MAX.load(Ordering::Relaxed))
                    .with("loaded", ROOK_LOADED.load(Ordering::Relaxed))
                    .with("coins_taken", C_ROOK_COINS.load(Ordering::Relaxed)),
            )
            .with("pool", Json::obj().with("count", o.pool.count).with("cap", o.pool.cap).with("room", o.pool.room).with("own", o.pool.own).with("told", Json::Arr(h.pool_told.iter().map(|(k, (v, _))| Json::obj().with("slot", *k).with("count", v.count).with("cap", v.cap).with("own", v.own)).collect())))
            .with("fishing", fishing::state(None, &h.water).with("drawn", fishing::drawn()))
            .with("view", net_view(&o.view))
            .with("x", Json::Obj(h.x.iter().map(|(k, v)| (k.to_string(), Json::from(*v))).collect()))
            .with("log", Json::Arr(h.log.iter().map(|s| Json::from(s.as_str())).collect()))
    })
    .with("places", places())
}

/// Where the crew writs can act on this island: portals, builds under way, towers.
fn places() -> Json {
    let Some(sh) = crate::shared() else { return Json::Null };
    let rt = &sh.rt;
    let xs = |v: Vec<(Ptr, f32)>| Json::Arr(v.into_iter().map(|(_, x)| Json::from((x * 100.0).round() / 100.0)).collect());
    unsafe {
        Json::obj().with("portals", xs(objects_x(rt, "Portal"))).with("builds", xs(sites(rt))).with("borders", borders_now(rt).map(|b| Json::Arr(vec![Json::from(b.0), Json::from(b.1)])))
    }
}

fn net_view(v: &CrewView) -> Json {
    Json::parse(std::str::from_utf8(&net::encode(&Msg::Crew(v.clone()))[2..]).unwrap_or("{}")).unwrap_or(Json::obj())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(v: &[(u16, usize, &str)]) -> Vec<(u16, usize, String)> {
        v.iter().map(|(p, s, n)| (*p, *s, n.to_string())).collect()
    }

    /// The Common Purse over a crew that changes: no coin is made or lost, a share goes and comes
    /// back with its name, and nobody inherits the ledgers of the one who sat there before.
    #[test]
    fn a_leavers_share_waits_on_the_bench_and_the_seat_starts_clean() {
        let mut c = super::super::new_camp("kpool", 1);
        let card = c.reign.index_of("shared_saddlebags").unwrap();
        c.reign.grant(kmp_coinfall::engine::Owner::Crew, card);
        let f = Some(game::Facts { day: 3, ..Default::default() });
        let mut h = Host::default();
        let total = |c: &Camp| cap_n(c, "pool") + c.caps.iter().filter(|e| e.0.starts_with("pool_bench@")).map(|e| e.1 .1).sum::<u32>();
        c.sync_seats(&at(&[(2, 1, "ann"), (3, 2, "bo")]));
        assert_eq!(bench_pool(&mut c, &mut h, f), [1, 2]);
        set_pool_count(&mut c, 60);
        let k = dep_key(&c, 1);
        add_day(&mut c, &k, f, 12);
        assert_eq!((own_balance(&c, 1, f), own_balance(&c, 2, f)), (12, 0));
        assert!(bench_pool(&mut c, &mut h, f).is_empty(), "nobody moved");
        // Another player takes Ann's seat between two sweeps.
        c.sync_seats(&at(&[(4, 1, "cy"), (3, 2, "bo")]));
        assert_eq!(bench_pool(&mut c, &mut h, f), [1]);
        assert_eq!((cap_n(&c, "pool"), cap_n(&c, "pool_bench@ann"), own_balance(&c, 1, f)), (48, 12, 0));
        // Cy leaves: there is nothing of theirs in it.
        c.sync_seats(&at(&[(3, 2, "bo")]));
        bench_pool(&mut c, &mut h, f);
        assert_eq!((cap_n(&c, "pool"), total(&c)), (48, 60));
        // Ann is back at another seat: her share is in the pool and hers to spend again.
        c.sync_seats(&at(&[(3, 2, "bo"), (5, 3, "ann")]));
        bench_pool(&mut c, &mut h, f);
        assert_eq!((cap_n(&c, "pool"), total(&c), own_balance(&c, 3, f)), (60, 60, 12));
        // The last crewmates leave: the pool closes for the host, Ann's share still waits for her.
        c.sync_seats(&[]);
        bench_pool(&mut c, &mut h, f);
        assert!(!pool_on(&c));
        assert_eq!((cap_n(&c, "pool"), cap_n(&c, "pool_bench@ann")), (48, 12));
    }

    /// Royal Angler's own recast stops at 30 coins unless 20 more have somewhere to go: the
    /// Common Purse where the crew has one, else the angler's own stash as it last said.
    #[test]
    fn a_full_bag_with_no_room_behind_it_ends_the_recast() {
        use kmp_coinfall::fishing::recasts;
        let mut c = super::super::new_camp("kroom", 1);
        c.sync_seats(&at(&[(2, 1, "ann")]));
        assert_eq!(spill_room(&c, 1), effects::stash_plan(&c.reign, 1).capacity, "no word of its stash yet");
        assert!(recasts(29, 0, 5) && !recasts(30, 19, 5) && recasts(30, 20, 5) && !recasts(0, 99, 0));
        let card = c.reign.index_of("shared_saddlebags").unwrap();
        c.reign.grant(kmp_coinfall::engine::Owner::Crew, card);
        let cap = pool_cap(&c);
        set_pool_count(&mut c, cap - 20);
        assert!(recasts(45, spill_room(&c, 1), 5));
        set_pool_count(&mut c, cap - 19);
        assert!(!recasts(45, spill_room(&c, 1), 5));
        set_pool_count(&mut c, cap + 10);
        assert_eq!(spill_room(&c, 1), 0, "a leaver's room went with them");
    }

    /// GOLD-CARDS 2.8: what an angler's full bag spills into the Common Purse is theirs to draw
    /// back. The pool's own ledger does it (a spill is a deposit by name), so no second credit.
    #[test]
    fn a_catch_that_spills_into_the_common_purse_can_be_drawn_back() {
        let mut c = super::super::new_camp("kdraw", 1);
        let card = c.reign.index_of("shared_saddlebags").unwrap();
        c.reign.grant(kmp_coinfall::engine::Owner::Crew, card);
        c.sync_seats(&at(&[(2, 1, "ann"), (3, 2, "bo")]));
        let f = Some(game::Facts { day: 3, ..Default::default() });
        let room = |c: &Camp, s: usize| rules::draw_room(day_n(c, &dep_key(c, s), f), day_n(c, &draw_key(c, s), f), 1);
        let (ann, bo) = (room(&c, 1), room(&c, 2));
        let k = dep_key(&c, 1);
        add_day(&mut c, &k, f, 20);
        assert_eq!((room(&c, 1), room(&c, 2)), (ann + 20, bo), "the whole purse, and only hers");
        let k = draw_key(&c, 1);
        add_day(&mut c, &k, f, ann + 20);
        assert_eq!(room(&c, 1), 0, "once");
    }
}
