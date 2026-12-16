//! Ragged Riders, Poorhouse and Hand-Me-Downs in the game (docs/design/COINFALL-PASS-2.md §4.1; the
//! rules and the book of people are `kmp_coinfall::ragged`). Not the `riders` mod, which draws the
//! loading screen: everything here is called "ragged".
//!
//! - **Who decides:** the host (or a solo game), for every monarch. Four times a second [`sweep`]
//!   looks at each monarch who holds the writ. A client only hears counts (`RAGGED`), draws the
//!   sprites and plays the game's own passenger sounds. It can claim nothing.
//! - **One seat** (Stephen, 2026-12-15): riders sit where a hermit passenger sits, and a monarch
//!   carries one or the other. The game swaps passengers: `Player.PickUpPassenger` first puts the
//!   one aboard down, then seats the new one, and nothing about a hermit's price looks at the seat.
//!   So a paid hermit always boards, and the riders step down as the first hermit would
//!   ([`h_board`]). With a hermit aboard or on its way, a camp gives nobody. Nothing is written into
//!   the game's hermit-typed, saved passenger field.
//! - **People are conserved:** a vagrant leaves the world through [`vagrants::take`] into the book and
//!   comes back through [`vagrants::put`]. Hooks run in the middle of the game's own calls, so they
//!   only move people into `drops`; the next tick puts them down.
//! - **Saves:** the game writes an island's vagrants in `IslandSaveData.Save`. [`h_save`] copies the
//!   book at that very moment, and only that copy goes to the sidecar (after the game's file is
//!   written) or is read back, so a person is in the save or in the sidecar and never in both.

use super::{game, net, vagrants, Camp, ME};
use crate::coop::{invoke_inst, lock, ACS};
use crate::debug::{call_bool, call_i32, field_ptr, local_monarch, position};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::tick_ms;
use kmp_coinfall::card::{CrewKind, Tool};
use kmp_coinfall::effects::{self, RecruitTools};
use kmp_coinfall::ragged::{self as rules, Book, Counts};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

const SWEEP_MS: u64 = 250;
/// Absolute counts are said again this often, so a lost word mends itself.
const SAY_AGAIN_MS: u64 = 5000;
/// People owed to a castle wait this long after a landing: the old land may still be around.
const SETTLE_MS: u64 = 4000;
/// `Player.ActionState.Transformed` (a ruler's or Loki's other shape): the game puts a passenger down.
const TRANSFORMED: i32 = 7;

/// People who got off in the middle of a game call.
#[derive(Clone, Copy, Debug)]
struct Drop {
    at: [f32; 3],
    n: u32,
    /// Knocked off: they run for a camp. Else they wait at the castle when inside the borders.
    flee: bool,
}

#[derive(Default)]
struct State {
    /// The campaign whose book this is; None on a client and outside a campaign.
    key: Option<String>,
    book: Book,
    /// Seals of Ragged Riders by seat.
    seals: BTreeMap<usize, u32>,
    drops: Vec<Drop>,
    landed: u64,
    next_sweep: u64,
    said: Option<(Vec<(u32, u32)>, Vec<u16>, u64)>,
    /// Riders by slot as every screen shows them, and whether a first count was shown (a count that
    /// was there before us makes no sound).
    view: BTreeMap<u32, u32>,
    heard: Option<Vec<(u32, u32)>>,
    shown_once: bool,
    last: Option<String>,
    /// Climbed on, delivered, stepped down, knocked off, dragged off, poorhouse hires, tools.
    n: [u64; 7],
}

static S: Mutex<Option<State>> = Mutex::new(None);
/// The book as the game's last island save met it: (campaign, counts). Outlives the campaign, because
/// the game's own copy of that island stays in memory too.
static SNAP: Mutex<Option<(String, Counts)>> = Mutex::new(None);

/// Never held across a game call: the hooks below take it too.
fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(lock(&S).get_or_insert_with(State::default))
}

fn note(s: String) {
    info!("coinfall: {s}");
    with(|st| st.last = Some(s));
}

fn count(i: usize, n: u32) {
    with(|st| st.n[i] += n as u64);
}

// ------------------------------------------------------------------ the host's book

/// The campaign starts or is loaded again.
pub fn enter(key: &str, caps: &Counts) {
    let snap = lock(&SNAP).as_ref().filter(|s| s.0 == key).map(|s| s.1.clone());
    let book = Book::load(snap.as_ref().unwrap_or(caps));
    if book.total() > 0 {
        info!("coinfall: Ragged Riders: {} people aboard or owed from the last save", book.total());
    }
    TIDY.store(false, Ordering::Relaxed);
    with(|s| *s = State { key: Some(key.to_string()), book, landed: tick_ms(), ..State::default() });
}

/// Not our campaign any more. The last save's copy stays.
pub fn forget() {
    TIDY.store(false, Ordering::Relaxed);
    with(|s| *s = State::default());
}

/// The crown passed on: everyone carried belongs to the new reign's castle.
pub fn new_reign(old: &Counts, new: &mut Counts) {
    rules::keep_saved(old, new);
    with(|s| s.book.end());
}

/// Each poll: who sits where, what they hold, and the land being played.
pub fn table(c: &Camp, roster: &[(u16, usize, String)], land: i32) {
    TIDY.store(true, Ordering::Relaxed);
    let who: Vec<(usize, u16, String)> = roster.iter().map(|r| (r.1, r.0, r.2.clone())).collect();
    let seals = c.reign.present().into_iter().filter_map(|p| Some((p, *kmp_coinfall::crew::plan(&c.reign, p).get(&CrewKind::RaggedRiders)?))).collect();
    let landed = with(|s| {
        s.book.sync(&who);
        s.seals = seals;
        let n = s.book.land(land);
        if n > 0 {
            s.landed = tick_ms();
        }
        n
    });
    if landed > 0 {
        note(format!("Ragged Riders: {landed} riders came ashore; they wait for the castle"));
    }
}

/// After a game save: the copy that save met goes into the sidecar's counts. True when that changed
/// something.
pub fn persist(key: &str, caps: &mut Counts) -> bool {
    let g = lock(&SNAP);
    let Some((_, snap)) = g.as_ref().filter(|s| s.0 == key) else { return false };
    let mut now = caps.clone();
    now.retain(|k, _| !k.starts_with("ragged "));
    now.extend(snap.clone());
    let changed = now != *caps;
    *caps = now;
    changed
}

/// Coinfall is switched off here while people are aboard: the castle gets them all.
pub unsafe fn disband(rt: &Runtime) {
    if with(|s| s.key.is_none() || (s.book.total() == 0 && s.drops.is_empty())) {
        return;
    }
    if !crate::debug::campaign(rt).and_then(|c| game::facts(rt, c)).is_some_and(|f| f.playing) {
        return;
    }
    with(|s| {
        s.seals.clear();
        s.book.end();
    });
    put_down(rt);
    pay_owed(rt, true);
}

unsafe fn seat_of(rt: &Runtime, monarch: Ptr) -> Option<usize> {
    if local_monarch(rt) == Some(monarch) {
        return Some(ME);
    }
    crate::players::players().seen(rt).into_iter().find(|m| m.monarch as Ptr == monarch).map(|m| m.slot as usize)
}

/// (riders, seals) behind a seat, for the hit. Nobody while Coinfall stands down with people in the
/// book (the game's own online co-op, opened with riders aboard): a hit there is the game's alone.
pub fn behind(seat: usize) -> (u32, u32) {
    let acting = super::ACTING.load(Ordering::Acquire);
    with(|s| if acting && s.key.is_some() { (s.book.aboard(seat), s.seals.get(&seat).copied().unwrap_or(0)) } else { (0, 0) })
}

/// Greed drags one rider off for good (§4.1, seal 2 and up).
pub fn dragged(seat: usize) {
    if with(|s| s.book.take(seat, 1)) > 0 {
        count(4, 1);
        note(format!("Ragged Riders: Greed dragged a rider off slot {seat} instead of the coins"));
    }
}

/// Riders fall off after a hit and run for a camp.
pub fn fall(seat: usize, n: u32, at: [f32; 3]) {
    let k = get_off(seat, n, at, true);
    if k > 0 {
        count(3, k);
        note(format!("Ragged Riders: {k} riders fell off slot {seat} at x {:.1}", at[0]));
    }
}

fn step_down(seat: usize, n: u32, at: [f32; 3], why: &str) {
    let k = get_off(seat, n, at, false);
    if k > 0 {
        count(2, k);
        note(format!("Ragged Riders: {k} riders stepped down from slot {seat} at x {:.1} ({why})", at[0]));
    }
}

fn get_off(seat: usize, n: u32, at: [f32; 3], flee: bool) -> u32 {
    with(|s| {
        let k = s.book.take(seat, n);
        if k > 0 {
            s.drops.push(Drop { at, n: k, flee });
        }
        k
    })
}

/// People in `drops` come back into the world; who cannot be put there is owed to the castle.
unsafe fn put_down(rt: &Runtime) {
    let drops = with(|s| std::mem::take(&mut s.drops));
    if drops.is_empty() {
        return;
    }
    let home = game::borders(rt);
    for d in drops {
        let inside = home.is_some_and(|(a, b)| d.at[0] >= a && d.at[0] <= b);
        for i in 0..d.n {
            let at = [d.at[0] + spread(i, d.n), d.at[1], d.at[2]];
            let stays = inside && !d.flee;
            if let Err(e) = vagrants::put(rt, at, stays, !stays) {
                with(|s| s.book.owe(1));
                note(format!("Ragged Riders: could not put a rider down ({e}); the castle gets them"));
            }
        }
    }
}

/// Half a unit to either side, so they do not stand as one.
fn spread(i: u32, n: u32) -> f32 {
    if n < 2 {
        0.0
    } else {
        i as f32 / (n - 1) as f32 - 0.5
    }
}

/// Riders delivered at the castle wait there as vagrants.
unsafe fn pay_owed(rt: &Runtime, playing: bool) {
    let due = with(|s| s.book.owed() > 0 && tick_ms().saturating_sub(s.landed) >= SETTLE_MS);
    if !due || !playing {
        return;
    }
    let (Some(x), Some(me)) = (game::castle_x(rt), local_monarch(rt).and_then(|m| position(rt, m))) else { return };
    let n = with(|s| s.book.pay(u32::MAX));
    let mut failed = 0;
    for i in 0..n {
        if let Err(e) = vagrants::put(rt, [x + spread(i, n), me[1], me[2]], true, false) {
            failed += 1;
            with(|s| s.last = Some(format!("the castle could not take a rider: {e}")));
        }
    }
    if failed > 0 {
        with(|s| {
            s.book.owe(failed);
            // Not again before a while.
            s.landed = tick_ms();
        });
    }
    if n > failed {
        count(1, n - failed);
        note(format!("Ragged Riders: {} people wait at the castle now", n - failed));
    }
}

/// The hermit's seat is taken: one sits there, one was paid and is climbing on, or the monarch is
/// in a shape that carries nobody.
unsafe fn seat_taken(rt: &Runtime, m: Ptr, hermits: &[Ptr]) -> bool {
    vagrants::passenger(rt, m).is_some() || hermits.iter().any(|h| field_ptr(rt, *h, "_playerPassengerTo") == Some(m)) || call_i32(rt, m, "get_actionState") == Some(TRANSFORMED)
}

unsafe fn sweep(rt: &Runtime) {
    let seats: Vec<(usize, u32, u32)> = with(|s| {
        let mut v: BTreeMap<usize, (u32, u32)> = s.seals.iter().map(|(p, n)| (*p, (rules::capacity(*n), 0))).collect();
        for (p, n) in s.book.loads() {
            v.entry(p).or_default().1 = n;
        }
        v.into_iter().map(|(p, (cap, n))| (p, cap, n)).collect()
    });
    if seats.is_empty() {
        return;
    }
    let hermits = crate::rules::find_objects(rt, "Hermit");
    let castle = game::castle_x(rt);
    let mut people: Option<Vec<vagrants::Vagrant>> = None;
    for (seat, cap, aboard) in seats {
        let Some(m) = super::economy::monarch_of(rt, seat, ME) else { continue };
        let Some(at) = position(rt, m) else { continue };
        let taken = seat_taken(rt, m, &hermits);
        let off = rules::step_down(taken, aboard, cap);
        if off > 0 {
            step_down(seat, off, at, if taken { "the seat is taken" } else { "no room" });
        }
        let aboard = aboard - off;
        if call_bool(rt, m, "get_isRunning") != Some(false) {
            continue;
        }
        if castle.is_some_and(|x| (x - at[0]).abs() <= rules::DELIVER) {
            let n = with(|s| {
                let n = s.book.take(seat, u32::MAX);
                s.book.owe(n);
                n
            });
            if n > 0 {
                note(format!("Ragged Riders: slot {seat} brought {n} riders to the castle"));
            }
            continue;
        }
        let room = rules::room(taken, aboard, cap);
        if room == 0 || call_bool(rt, m, "get_hasCrown") != Some(true) {
            continue;
        }
        if people.is_none() {
            people = Some(vagrants::all(rt));
        }
        let Some(all) = people.as_mut() else { continue };
        all.sort_by(|a, b| (a.at[0] - at[0]).abs().total_cmp(&(b.at[0] - at[0]).abs()));
        let mut got = 0;
        all.retain(|v| {
            // Not `camp`: after a load the game hands camps out again only within the first minute
            // (seen live). Who waits at the castle is a settler.
            if got >= room || v.settler || !v.free || (v.at[0] - at[0]).abs() > rules::PICK_UP {
                return true;
            }
            match vagrants::take(rt, v.obj) {
                Ok(()) => {
                    got += 1;
                    if !with(|s| s.book.climb(seat)) {
                        with(|s| s.drops.push(Drop { at: v.at, n: 1, flee: false }));
                    }
                }
                Err(e) => with(|s| s.last = Some(format!("a vagrant could not climb on: {e}"))),
            }
            false
        });
        if got > 0 {
            count(0, got);
            note(format!("Ragged Riders: {got} vagrants climbed on behind slot {seat} at x {:.1} ({}/{cap})", at[0], aboard + got));
        }
    }
}

/// Host: everybody hears the counts, on a change, when someone comes or goes, and now and then.
fn say(c: &Camp, now: u64) {
    let peers: Vec<u16> = c.seats.values().map(|s| s.peer).collect();
    let (counts, send) = with(|s| {
        let v: Vec<(u32, u32)> = s.book.loads().into_iter().map(|(p, n)| (p as u32, n)).collect();
        let quiet = v.is_empty() && s.seals.is_empty();
        let send = !peers.is_empty()
            && match &s.said {
                Some((was, to, at)) => *was != v || *to != peers || (!quiet && now.saturating_sub(*at) >= SAY_AGAIN_MS),
                None => !quiet,
            };
        if send {
            s.said = Some((v.clone(), peers.clone(), now));
        }
        (v, send)
    });
    if send {
        for p in peers {
            net::send(Some(p), &net::Msg::Ragged(counts.clone()));
        }
    }
}

/// Client: the host's counts.
pub fn from_host(v: Vec<(u32, u32)>) {
    with(|s| s.heard = Some(v));
}

/// Every frame. `acting`: Coinfall plays here.
pub unsafe fn tick(rt: &Runtime, camp: Option<&mut Camp>, facts: Option<game::Facts>, acting: bool) {
    let now = tick_ms();
    let client = crate::modnet::role() == crate::modnet::Role::Client;
    if let (Some(c), Some(f), true, false) = (camp, facts, acting, client) {
        if f.playing {
            recruits(rt, c, &f);
            if with(|s| now >= s.next_sweep) {
                with(|s| s.next_sweep = now + SWEEP_MS);
                sweep(rt);
                pay_owed(rt, true);
            }
            put_down(rt);
        }
        say(c, now);
    }
    if !acting {
        // The last campaign's Hand-Me-Downs must not note down recruits here for a later one.
        *lock(&PLAN) = None;
        for h in std::mem::take(&mut *lock(&HIRED)) {
            free(rt, h);
        }
    }
    let (want, known) = with(|s| {
        if !acting {
            s.heard = None;
            s.shown_once = false;
            return (BTreeMap::new(), false);
        }
        match (client, &s.heard) {
            (true, Some(v)) => (v.iter().copied().collect(), true),
            (true, None) => (BTreeMap::new(), false),
            _ => (s.book.loads().into_iter().map(|(p, n)| (p as u32, n)).collect(), true),
        }
    });
    show(rt, want, known, now);
}

// ------------------------------------------------------------------ Poorhouse, Hand-Me-Downs

/// Poorhouse #144, once a dawn for the kingdom: free peasants from those who wait at the castle.
pub unsafe fn dawn(rt: &Runtime, c: &Camp) {
    if !kmp_coinfall::crew::plan(&c.reign, ME).contains_key(&CrewKind::Poorhouse) {
        return;
    }
    let Some(x) = game::castle_x(rt) else { return };
    let mut v: Vec<_> = vagrants::all(rt).into_iter().filter(|v| v.free && (v.settler || (v.at[0] - x).abs() <= rules::WAITS)).collect();
    v.sort_by(|a, b| (a.at[0] - x).abs().total_cmp(&(b.at[0] - x).abs()));
    let mut hired = 0;
    for w in v.iter().take(rules::poorhouse(v.len() as u32) as usize) {
        let r = invoke_inst(rt, w.obj, "get_gameObject", &mut []).and_then(|g| crate::nplayer::component(rt, g, ACS, "", "Character", false)).and_then(|ch| promote(rt, ch, "Peasant"));
        match r {
            Ok(()) => hired += 1,
            Err(e) => warn!("coinfall: Poorhouse: {e}"),
        }
    }
    count(5, hired);
    note(format!("Poorhouse: {} vagrants waited at the castle, {hired} taken in as peasants", v.len()));
}

/// `Character.Promote(string, IUnitController)`.
unsafe fn promote_method(rt: &Runtime) -> Result<Ptr, String> {
    let k = rt.class(ACS, "", "Character").ok_or("Character")?;
    rt.methods_named(k, "Promote", 2).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.String").ok_or("Character.Promote(string, controller)".into())
}

unsafe fn promote(rt: &Runtime, who: Ptr, tag: &str) -> Result<(), String> {
    rt.invoke(promote_method(rt)?, who, &mut [rt.new_string(tag) as *mut c_void, std::ptr::null_mut()]).map(|_| ())
}

/// Peasants hired since the last tick, as GC handles. Kept only while someone could hand them a tool.
static HIRED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static PLAN: Mutex<Option<RecruitTools>> = Mutex::new(None);

/// Hand-Me-Downs: some recruits get a tool at once.
unsafe fn recruits(rt: &Runtime, c: &mut Camp, f: &game::Facts) {
    static RNG: Mutex<Option<kmp_coinfall::rng::Rng>> = Mutex::new(None);
    let roll = || lock(&RNG).get_or_insert_with(|| kmp_coinfall::rng::Rng::new(tick_ms())).f64();
    let plan = effects::recruit_tools(&c.reign);
    if *lock(&PLAN) != plan {
        lock(&PLAN).clone_from(&plan);
    }
    let hired = std::mem::take(&mut *lock(&HIRED));
    for h in hired {
        let who = target(rt, h);
        free(rt, h);
        let Some(p) = &plan else { continue };
        if p.tools.is_empty() || !crate::overlay::alive(rt, who) || roll() >= p.chance {
            continue;
        }
        if super::within_cap(&mut c.caps, &p.key, Some((p.cap, p.cap_per)), f, 1) == 0 {
            continue;
        }
        let tool = p.tools[((roll() * p.tools.len() as f64) as usize).min(p.tools.len() - 1)];
        match promote(rt, who, trade(tool)) {
            Ok(()) => {
                count(6, 1);
                note(format!("Hand-Me-Downs: a recruit arrived as {}", trade(tool)));
            }
            Err(e) => warn!("coinfall: Hand-Me-Downs: {e}"),
        }
    }
}

/// The tag of who carries a tool.
fn trade(t: Tool) -> &'static str {
    match t {
        Tool::Bow => "Archer",
        Tool::Hammer => "Worker",
        Tool::Scythe => "Farmer",
    }
}

// ------------------------------------------------------------------ hooks

static T_BOARD: AtomicUsize = AtomicUsize::new(0);
static T_PROMOTE: AtomicUsize = AtomicUsize::new(0);
static T_GONE: AtomicUsize = AtomicUsize::new(0);
static T_SAVE: AtomicUsize = AtomicUsize::new(0);
/// Coinfall has played in this campaign since it was loaded, so some settlers may be ours. A campaign
/// without Coinfall keeps the game's own ways.
static TIDY: AtomicBool = AtomicBool::new(false);
static C_SAVES: AtomicU64 = AtomicU64::new(0);
type BoardFn = unsafe extern "C-unwind" fn(Ptr, Ptr, u8, *const c_void);
type PromoteFn = unsafe extern "C-unwind" fn(Ptr, Ptr, Ptr, *const c_void) -> Ptr;
type GoneFn = unsafe extern "C-unwind" fn(Ptr, *const c_void);
type SaveFn = unsafe extern "C-unwind" fn(i32, i32, i32, *const c_void);

/// `Player.PickUpPassenger(hermit, playSound)`: the game empties the seat first, so do the riders.
unsafe extern "C-unwind" fn h_board(this: Ptr, hermit: Ptr, sound: u8, mi: *const c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let rt = &sh.rt;
        if hermit.is_null() || with(|s| s.book.loads().is_empty()) || crate::coop::is_client(rt) {
            return;
        }
        if let (Some(seat), Some(at)) = (seat_of(rt, this), position(rt, this)) {
            step_down(seat, u32::MAX, at, "a hermit climbs on");
        }
    }));
    std::mem::transmute::<usize, BoardFn>(T_BOARD.load(Ordering::Acquire))(this, hermit, sound, mi);
}

/// `Character.Promote("Peasant", ...)` of a vagrant: someone was hired.
unsafe extern "C-unwind" fn h_promote(this: Ptr, tag: Ptr, by: Ptr, mi: *const c_void) -> Ptr {
    let hired = catch_unwind(AssertUnwindSafe(|| {
        if lock(&PLAN).is_none() {
            return false;
        }
        let Some(sh) = crate::shared() else { return false };
        let rt = &sh.rt;
        !crate::coop::is_client(rt)
            && rt.read_string(tag).as_deref() == Some("Peasant")
            && invoke_inst(rt, this, "get_gameObject", &mut []).and_then(|g| crate::nplayer::component(rt, g, ACS, "", "Beggar", false)).is_ok_and(|b| !b.is_null())
    }))
    .unwrap_or(false);
    let new = std::mem::transmute::<usize, PromoteFn>(T_PROMOTE.load(Ordering::Acquire))(this, tag, by, mi);
    // A unit a player steers keeps its trade: that player chose it.
    if hired && !new.is_null() && by.is_null() {
        if let Some(sh) = crate::shared() {
            let mut g = lock(&HIRED);
            if g.len() < 64 {
                g.push(handle(&sh.rt, new));
            }
        }
    }
    new
}

/// `Beggar.OnDisable`: pooled vagrants keep their fields. The next one out of the pool, a camp's,
/// must not think it lives at the castle.
unsafe extern "C-unwind" fn h_gone(this: Ptr, mi: *const c_void) {
    std::mem::transmute::<usize, GoneFn>(T_GONE.load(Ordering::Acquire))(this, mi);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(sh) = crate::shared() {
            if TIDY.load(Ordering::Relaxed) {
                vagrants::set_settler(&sh.rt, this, false);
            }
        }
    }));
}

/// `IslandSaveData.Save(campaign, land, challenge)`: the game writes down who is in the world.
unsafe extern "C-unwind" fn h_save(campaign: i32, land: i32, challenge: i32, mi: *const c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        super::gold::saving();
        let snap = with(|s| {
            let key = s.key.clone()?;
            let mut v = Counts::new();
            s.book.save(s.drops.iter().map(|d| d.n).sum(), &mut v);
            Some((key, v))
        });
        if let Some(x) = snap {
            C_SAVES.fetch_add(1, Ordering::Relaxed);
            *lock(&SNAP) = Some(x);
        }
    }));
    std::mem::transmute::<usize, SaveFn>(T_SAVE.load(Ordering::Acquire))(campaign, land, challenge, mi);
}

pub unsafe fn install(rt: &Runtime) -> Result<(), String> {
    game::hook(rt, "IslandSaveData", "Save", 3, h_save as *const () as usize, &T_SAVE)?;
    game::hook(rt, "Player", "PickUpPassenger", 2, h_board as *const () as usize, &T_BOARD)?;
    game::hook(rt, "Beggar", "OnDisable", 0, h_gone as *const () as usize, &T_GONE)?;
    game::hook_method(rt, promote_method(rt)?, "Character.Promote", h_promote as *const () as usize, &T_PROMOTE)
}

// ------------------------------------------------------------------ sprites and sounds

/// The pictures, drawn by `tools/art/ragged_riders.py`.
const ART: &str = include_str!("../../data/ragged_riders.txt");

struct Sheet {
    w: i32,
    h: i32,
    pivot: (i32, i32),
    /// For 1, 2, ... riders: rows from the top.
    pics: Vec<Vec<[u8; 4]>>,
}

fn sheet(text: &str) -> Option<Sheet> {
    let (mut size, mut pivot) = ((0, 0), (0, 0));
    let mut colours = BTreeMap::new();
    let mut pics: Vec<Vec<[u8; 4]>> = vec![];
    for l in text.lines().map(|l| l.trim_end()).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let w: Vec<&str> = l.split(' ').collect();
        let pair = || Some((w.get(1)?.parse::<i32>().ok()?, w.get(2)?.parse::<i32>().ok()?));
        match w[0] {
            "size" => size = pair()?,
            "pivot" => pivot = pair()?,
            "colour" => {
                let v = u32::from_str_radix(w.get(2)?.strip_prefix('#')?, 16).ok()?;
                colours.insert(w.get(1)?.chars().next()?, [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]);
            }
            "riders" => pics.push(vec![]),
            row => {
                if row.len() as i32 != size.0 {
                    return None;
                }
                for ch in row.chars() {
                    pics.last_mut()?.push(if ch == '.' { [0; 4] } else { *colours.get(&ch)? });
                }
            }
        }
    }
    (pics.len() as u32 == rules::MAX_RIDERS && pics.iter().all(|p| p.len() as i32 == size.0 * size.1)).then_some(Sheet { w: size.0, h: size.1, pivot, pics })
}

struct Worn {
    steed: usize,
    seat: usize,
    go: usize,
    sr: usize,
    n: u32,
    dressed: u64,
}
#[derive(Default)]
struct Drawn {
    sprites: Vec<usize>,
    pivot: (i32, i32),
    worn: BTreeMap<u32, Worn>,
    error: Option<String>,
}
static DRAWN: Mutex<Option<Drawn>> = Mutex::new(None);

unsafe fn handle(rt: &Runtime, o: Ptr) -> usize {
    (rt.api.il2cpp_gchandle_new)(o, false) as usize
}
unsafe fn target(rt: &Runtime, h: usize) -> Ptr {
    (rt.api.il2cpp_gchandle_get_target)(h as _)
}
unsafe fn free(rt: &Runtime, h: usize) {
    (rt.api.il2cpp_gchandle_free)(h as _);
}

unsafe fn take_off(rt: &Runtime, w: Worn) {
    let go = target(rt, w.go);
    if crate::overlay::alive(rt, go) {
        crate::overlay::destroy(rt, go);
    }
    free(rt, w.go);
    free(rt, w.sr);
}

/// Sprites and sounds of the counts every screen shows. `known`: the counts are the host's word.
unsafe fn show(rt: &Runtime, want: BTreeMap<u32, u32>, known: bool, now: u64) {
    let idle = want.is_empty() && with(|s| s.view.is_empty()) && lock(&DRAWN).as_ref().is_none_or(|d| d.worn.is_empty());
    if idle {
        with(|s| s.shown_once = known);
        return;
    }
    let seen = crate::players::players().seen(rt);
    let (was, loud) = with(|s| {
        let loud = std::mem::replace(&mut s.shown_once, known) && known;
        (std::mem::replace(&mut s.view, want.clone()), loud)
    });
    for p in seen.iter().filter(|_| loud) {
        let (a, b) = (was.get(&(p.slot as u32)).copied().unwrap_or(0), want.get(&(p.slot as u32)).copied().unwrap_or(0));
        if a != b {
            sound(rt, p.monarch as Ptr, b > a);
        }
    }
    let mut g = lock(&DRAWN);
    let d = g.get_or_insert_with(Drawn::default);
    let gone: Vec<u32> = d.worn.keys().copied().filter(|k| !want.contains_key(k)).collect();
    for k in gone {
        if let Some(w) = d.worn.remove(&k) {
            take_off(rt, w);
        }
    }
    for (slot, n) in want {
        let m = seen.iter().find(|p| p.slot as u32 == slot).map(|p| p.monarch as Ptr);
        if let Err(e) = wear(rt, d, slot, n, m, now) {
            if d.error.as_deref() != Some(e.as_str()) {
                warn!("coinfall: the riders behind slot {slot} cannot be drawn: {e}");
                d.error = Some(e);
            }
        }
    }
}

unsafe fn wear(rt: &Runtime, d: &mut Drawn, slot: u32, n: u32, monarch: Option<Ptr>, now: u64) -> Result<(), String> {
    let t = |o: Ptr, m: &str| invoke_inst(rt, o, m, &mut []).ok().filter(|p| crate::overlay::alive(rt, *p));
    let steed = monarch.and_then(|m| field_ptr(rt, m, "_steed")).filter(|s| crate::overlay::alive(rt, *s));
    // The hermit's own seat; a steed without one (a pack's) uses the rider's anchor.
    let seat = steed.and_then(|s| t(s, "get_Passenger").or_else(|| field_ptr(rt, s, "riderAnchor")));
    let fits = d.worn.get(&slot).is_some_and(|w| Some(w.steed) == steed.map(|s| s as usize) && Some(w.seat) == seat.map(|s| s as usize) && crate::overlay::alive(rt, target(rt, w.go)));
    if !fits {
        if let Some(w) = d.worn.remove(&slot) {
            take_off(rt, w);
        }
    }
    let (Some(steed), Some(seat)) = (steed, seat) else { return Ok(()) };
    if d.sprites.is_empty() || !crate::overlay::alive(rt, target(rt, d.sprites[0])) {
        let s = sheet(ART).ok_or("the built-in sheet is broken")?;
        d.sprites.clear();
        d.pivot = s.pivot;
        for (i, p) in s.pics.iter().enumerate() {
            let sp = crate::overlay::sprite_from_pixels(rt, &format!("kmp_ragged_{}", i + 1), s.w, s.h, p)?;
            d.sprites.push(handle(rt, sp));
        }
    }
    let anchor = field_ptr(rt, steed, "riderAnchor").and_then(|a| t(a, "get_gameObject")).ok_or("no rider anchor")?;
    let w = match d.worn.entry(slot) {
        std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
        std::collections::btree_map::Entry::Vacant(e) => {
            let layer = t(steed, "get_gameObject").and_then(|g| crate::layer::get::<i32>(rt, g, "get_layer")).unwrap_or(0);
            let (go, sr) = crate::layer::new_child(rt, "kmp ragged riders", seat, layer)?;
            e.insert(Worn { steed: steed as usize, seat: seat as usize, go: handle(rt, go), sr: handle(rt, sr), n: 0, dressed: 0 })
        }
    };
    let (go, sr) = (target(rt, w.go), target(rt, w.sr));
    if w.n != n {
        let sp = target(rt, d.sprites[(n.clamp(1, rules::MAX_RIDERS) - 1) as usize]);
        let _ = invoke_inst(rt, sr, "set_sprite", &mut [sp]);
        w.n = n;
    }
    if w.dressed == 0 || now.saturating_sub(w.dressed) >= 250 {
        w.dressed = now.max(1);
        crate::layer::dress(rt, (-d.pivot.0, -d.pivot.1), steed, anchor, go, sr, true);
    }
    Ok(())
}

/// The game's own sounds for a passenger getting on or off, at that monarch.
unsafe fn sound(rt: &Runtime, monarch: Ptr, on: bool) {
    let Some(a) = field_ptr(rt, monarch, if on { "pickupPassengerSound" } else { "dumpPassengerSound" }) else { return };
    let Some(at) = position(rt, monarch) else { return };
    play(rt, a, at);
}

/// One of the game's own sounds (an `AudioEmitter`) at a place in the world.
pub(super) unsafe fn play(rt: &Runtime, a: Ptr, mut at: [f32; 3]) {
    // Play(Vector3, bool forceSpatial, bool fromEvent, bool forceNoneSpatial), as the game calls it.
    let Some(m) = rt.class(ACS, "", "AudioEmitter").and_then(|k| rt.methods_named(k, "Play", 4).into_iter().find(|m| rt.param_type_name(*m, 3) == "System.Boolean")) else { return };
    let mut no = [0u8; 3];
    let p = no.as_mut_ptr();
    let _ = rt.invoke(m, a, &mut [at.as_mut_ptr() as *mut c_void, p as *mut c_void, p.add(1) as *mut c_void, p.add(2) as *mut c_void]);
}

// ------------------------------------------------------------------ state

pub fn state() -> Json {
    let pairs = |v: Vec<(String, u32)>| Json::Obj(v.into_iter().map(|(k, n)| (k, Json::from(n))).collect());
    let mut j = with(|s| {
        Json::obj()
            .with("aboard", pairs(s.view.iter().map(|(p, n)| (p.to_string(), *n)).collect()))
            .with("seals", pairs(s.seals.iter().map(|(p, n)| (p.to_string(), *n)).collect()))
            .with("away", pairs(s.book.away().iter().map(|(k, n)| (k.clone(), *n)).collect()))
            .with("owed", s.book.owed())
            .with("falling", s.drops.iter().map(|d| d.n).sum::<u32>())
            .with("in_the_book", s.book.total())
            .with("climbed", s.n[0])
            .with("delivered", s.n[1])
            .with("stepped_down", s.n[2])
            .with("knocked_off", s.n[3])
            .with("dragged_off", s.n[4])
            .with("poorhouse", s.n[5])
            .with("tools", s.n[6])
            .with("last", s.last.clone())
    });
    j.set("saves_seen", C_SAVES.load(Ordering::Relaxed));
    j.set("saved", lock(&SNAP).as_ref().map(|s| pairs(s.1.iter().map(|(k, v)| (k.clone(), v.1)).collect())));
    j.set("drawn", lock(&DRAWN).as_ref().map(|d| Json::obj().with("slots", pairs(d.worn.iter().map(|(s, w)| (s.to_string(), w.n)).collect())).with("error", d.error.clone())));
    j
}

/// Test only: everyone aboard comes ashore as after a crossing.
pub fn landfall() -> u32 {
    with(|s| {
        s.landed = tick_ms();
        s.book.land(i32::MIN)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ragged_sheet_holds_one_picture_per_head_count() {
        let s = sheet(ART).expect("sheet");
        let drawn: Vec<usize> = s.pics.iter().map(|p| p.iter().filter(|c| c[3] > 0).count()).collect();
        assert!(drawn.windows(2).all(|w| w[0] < w[1]), "more riders, more pixels: {drawn:?}");
        assert!(s.pivot.0 > 0 && s.pivot.0 < s.w && s.pivot.1.abs() < 12, "the seat is at the first one's feet: {:?}", s.pivot);
        assert!(sheet("size 2 1\npivot 0 0\nriders 1\na.\n").is_none(), "an unknown colour");
    }

    /// Opening the game's own online co-op with riders aboard: the book keeps them, and a hit must
    /// take the player's coins and not a rider nobody sees.
    #[test]
    fn a_hit_meets_riders_only_while_coinfall_plays() {
        let was = super::super::ACTING.load(Ordering::Acquire);
        with(|s| {
            *s = State { key: Some("ragged hit".into()), ..State::default() };
            s.book.sync(&[]);
            s.book.climb(ME);
            s.seals.insert(ME, 2);
        });
        super::super::ACTING.store(false, Ordering::Release);
        assert_eq!(behind(ME), (0, 0));
        super::super::ACTING.store(true, Ordering::Release);
        assert_eq!(behind(ME), (1, 2));
        super::super::ACTING.store(was, Ordering::Release);
        assert_eq!(with(|s| s.book.total()), 1, "still in the book");
        with(|s| *s = State::default());
    }

    /// The sidecar follows the game's save, not the moment it is written.
    #[test]
    fn the_sidecar_gets_the_people_the_game_save_met() {
        let mut caps: Counts = [("granary".to_string(), ("reign".to_string(), 4)), ("ragged aboard".to_string(), ("reign".to_string(), 2))].into();
        *lock(&SNAP) = None;
        assert!(!persist("ragged test", &mut caps), "no save seen: nothing moves");
        *lock(&SNAP) = Some(("ragged test".into(), [("ragged owed".to_string(), ("reign".to_string(), 3))].into()));
        assert!(!persist("another campaign", &mut caps));
        assert!(persist("ragged test", &mut caps));
        assert_eq!((caps.len(), caps["granary"].1, caps["ragged owed"].1), (2, 4, 3));
        assert!(!persist("ragged test", &mut caps), "once");
        *lock(&SNAP) = None;
    }
}
