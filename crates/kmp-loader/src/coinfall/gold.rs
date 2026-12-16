//! The world marker (docs/design/COINFALL-GOLD-CARDS.md §4) and the cards that stand in the world
//! (§3; numbers and rules in `kmp_coinfall::gold`).
//!
//! - **Host:** keeps every mark. [`sweep`] (with the crew's, four times a second) places and opens
//!   Torn Map's, and finds the coins that root (Penny Sapling) by whose monarch dropped them. No
//!   client message names a mark or a coin.
//! - **Who sees what:** [`views_for`] is the only way out of the host's list: for `MARK`, for the
//!   host's own screen and for what a client can read with ctl. A mark somebody must stand on is
//!   not in their list, so neither the wire nor the other machine holds the secret.
//! - **Saves:** like the Ragged Riders. The game writes purses and islands at its own moments, the
//!   sidecar at others; [`saving`] copies the marks inside the game's save, and only that copy is
//!   written (`Camp::marks`) or read back. So what a mark paid is in the save or still in the mark.
//! - **Every screen:** [`show`] draws its list as sprites of ours in the world
//!   (`tools/art/gold_cards.py`), with the steed's lit material: the biome's light comes for free.

use super::fishing::{handle, sheet, target, Pic, PPU};
use super::{economy, game, net, within_cap, Camp, ME};
use crate::content::{field_ptr, get_obj};
use crate::coop::{get_bool, invoke_inst, lock, singleton};
use crate::debug::{call_bool, local_monarch, position};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::layer::{get, set_bool};
use crate::win::tick_ms;
use kmp_coinfall::card::{CapPer, CrewKind};
use kmp_coinfall::crew as table;
use kmp_coinfall::gold::{self as rules, Hold, Kind};
use net::{MarkView, Msg};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::Mutex;

/// What is not empty is told again this often; a list this old on a client is a lost link.
const SAY_AGAIN_MS: u64 = 5000;
const STALE_MS: u64 = 15_000;
/// Looking for a place again after there was none (walls move, portals fall).
const PLACE_AGAIN_MS: u64 = 5000;
/// The coins leave a pit once it is open.
const BURST_MS: u64 = 350;

/// One mark as the host keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub id: u32,
    pub kind: Kind,
    pub land: i32,
    pub x: f32,
    pub stage: u32,
    /// The day it is for (a map's), or the last morning it has seen (a tree's).
    pub day: u32,
    /// Whose tree: the name, as the benches and ledgers know players (`crew::ledger_of`).
    pub who: String,
}

/// A coin that may root: whose, where, since when it lies there, and what keeps it from it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lying {
    seat: usize,
    at: [f32; 2],
    since: u64,
    kept: Option<&'static str>,
    /// Looking round a coin that is kept from it costs something: once a second will do.
    ask_at: u64,
}

const ASK_AGAIN_MS: u64 = 1000;
/// Coins looked round at one look: a monarch may empty a whole purse on the ground, and each coin
/// asks the game for everything that stands near it.
const ASK_AT_ONCE: usize = 2;

/// A live deer as the last look found it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Deer {
    /// Its mark's id, above any saved mark's.
    id: u32,
    x: f32,
    paid: bool,
    /// Where its "!" was last told to be.
    mark: Option<f32>,
}

/// Saved marks count up from 1.
const DEER_IDS: u32 = 1 << 20;
/// No deer gets this far between two looks: it is another one in the same pooled body.
const DEER_JUMP: f32 = 6.0;
/// The "!" is told again when its deer is this far on; each screen keeps it over the deer itself.
const DEER_MOVED: f32 = 1.5;

#[derive(Default)]
struct State {
    /// The campaign and reign whose marks these are; None on a client and outside a campaign.
    key: Option<(String, i32)>,
    marks: Vec<Mark>,
    hold: Hold,
    present: Vec<usize>,
    next_place: u64,
    /// By the coin's object. Coins are pooled: another place or owner starts again.
    coins: BTreeMap<usize, Lying>,
    /// By object. A deer that is switched off (shot, gone) is forgotten, its body is used again.
    deer: BTreeMap<usize, Deer>,
    next_deer: u32,
    /// Where each monarch was at the last look.
    was: BTreeMap<usize, f32>,
    told: BTreeMap<usize, (Vec<MarkView>, u64)>,
    /// What this screen draws, and since when it is known.
    view: Vec<MarkView>,
    view_at: u64,
    log: Vec<String>,
}

static S: Mutex<Option<State>> = Mutex::new(None);
/// The marks as the game's last island save met them. Outlives the campaign, because the game's
/// own copy of that island stays in memory too.
static SNAP: Mutex<Option<((String, i32), Vec<Mark>)>> = Mutex::new(None);

/// Never held across a game call: the save hook takes it too.
fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(lock(&S).get_or_insert_with(State::default))
}

fn note(s: String) {
    info!("coinfall: {s}");
    with(|st| {
        st.log.push(s);
        let over = st.log.len().saturating_sub(8);
        st.log.drain(..over);
    });
}

// ------------------------------------------------------------------ the host's list

/// The campaign starts, is loaded again, or the crown passed on (`saved` is empty then).
pub fn enter(key: &str, reign: i32, saved: &[Mark]) {
    let k = (key.to_string(), reign);
    let marks = lock(&SNAP).as_ref().filter(|s| s.0 == k).map_or_else(|| saved.to_vec(), |s| s.1.clone());
    // What the crew was told stays known: after a crown passed on, they must hear that it is gone.
    with(|s| *s = State { key: Some(k), marks, told: std::mem::take(&mut s.told), ..State::default() });
}

/// Not our campaign any more. The last save's copy stays.
pub fn forget() {
    with(|s| *s = State::default());
}

/// Inside the game's own save: what it meets is what counts.
pub fn saving() {
    if let Some(x) = with(|s| s.key.clone().map(|k| (k, s.marks.clone()))) {
        *lock(&SNAP) = Some(x);
    }
}

/// After a game save: the copy that save met goes into the sidecar. True when that changed it.
pub fn persist(key: &str, reign: i32, saved: &mut Vec<Mark>) -> bool {
    let g = lock(&SNAP);
    let Some((_, snap)) = g.as_ref().filter(|s| s.0 .0 == key && s.0 .1 == reign) else { return false };
    let changed = snap != saved;
    saved.clone_from(snap);
    changed
}

/// Coinfall stands down here: nothing of ours stays on screen, and no clock runs on. The marks
/// themselves belong to the campaign and wait for it.
pub unsafe fn clear(rt: &Runtime) {
    with(|s| {
        s.hold = Hold::default();
        s.present.clear();
        s.coins.clear();
        s.deer.clear();
        s.was.clear();
        s.told.clear();
        s.view.clear();
        s.next_place = 0;
    });
    if let Some(d) = lock(&DRAWN).as_mut() {
        for (_, o) in std::mem::take(&mut d.things) {
            take_down(rt, o);
        }
    }
}

/// Another player sits here now, or nobody: they are told from the start.
pub fn forget_seat(seat: usize) {
    with(|s| {
        s.told.remove(&seat);
        s.was.remove(&seat);
        s.coins.retain(|_, l| l.seat != seat);
    });
}

fn outside(borders: Option<(f32, f32)>, x: f32) -> bool {
    borders.is_some_and(|(a, b)| x < a || x > b)
}

/// What one seat may know of the marks on this land.
fn views_for(marks: &[Mark], land: i32, borders: Option<(f32, f32)>, present: &[usize], seat: usize) -> Vec<MarkView> {
    marks
        .iter()
        .filter(|m| m.land == land && (m.kind != Kind::Cross || rules::sees(present, seat, m.stage as usize)))
        // Which of the two it is, is nobody's business.
        .map(|m| MarkView { id: m.id, kind: m.kind, x: m.x, stage: if m.kind == Kind::Tree { rules::tree_look(m.stage, outside(borders, m.x)) } else { 0 } })
        .take(rules::MAX_MARKS)
        .collect()
}

fn add(s: &mut State, kind: Kind, land: i32, x: f32, stage: u32, day: u32, who: &str) {
    let id = s.marks.iter().map(|m| m.id).max().unwrap_or(0) + 1;
    s.marks.push(Mark { id, kind, land, x, stage, day, who: who.to_string() });
}

/// One tree a name: the new one takes the place of a stump, or of a tree left on another land.
/// With no room, the longest standing tree of somebody who is away makes some.
fn plant(s: &mut State, who: &str, here: &[String], land: i32, x: f32, stage: u32, day: u32) {
    s.marks.retain(|m| m.kind != Kind::Tree || m.who != who);
    if s.marks.iter().filter(|m| m.kind == Kind::Tree).count() >= rules::MAX_TREES {
        if let Some(i) = s.marks.iter().position(|m| m.kind == Kind::Tree && !here.contains(&m.who)) {
            s.marks.remove(i);
        }
    }
    add(s, Kind::Tree, land, x, stage, day, who);
}

fn stands(marks: &[Mark], who: &str, land: i32) -> bool {
    marks.iter().any(|m| m.kind == Kind::Tree && m.who == who && m.land == land && m.stage != rules::STUMP)
}

/// Every tree sees the mornings up to `morning`, also those passed on another land or while
/// Coinfall stood down.
fn mornings(marks: &mut Vec<Mark>, morning: u32) {
    marks.retain_mut(|m| {
        if m.kind != Kind::Tree || m.day >= morning {
            return true;
        }
        let days = morning - m.day;
        m.day = morning;
        rules::grow(m.stage, days).map(|s| m.stage = s).is_some()
    });
}

fn lay_map(s: &mut State, spot: rules::Spot, land: i32, day: u32) {
    s.marks.retain(|m| !m.kind.of_a_map());
    s.hold = Hold::default();
    add(s, Kind::Flag, land, spot.flag, 0, day, "");
    for (k, x) in spot.marks.into_iter().enumerate() {
        add(s, Kind::Cross, land, x, k as u32, day, "");
    }
}

/// The map's two marks while they are closed.
fn crosses(marks: &[Mark], land: i32) -> Option<[f32; 2]> {
    let at = |k: u32| marks.iter().find(|m| m.kind == Kind::Cross && m.land == land && m.stage == k).map(|m| m.x);
    Some([at(0)?, at(1)?])
}

/// The marks were held: (x, coins) of every pit there is now.
fn dig(s: &mut State, land: i32, coins: [u32; 2]) -> Vec<(f32, u32)> {
    // Alone there was one.
    s.marks.retain(|m| m.kind != Kind::Cross || m.land != land || coins[m.stage as usize % 2] > 0);
    let mut out = Vec::new();
    for m in s.marks.iter_mut().filter(|m| m.kind == Kind::Cross && m.land == land) {
        m.kind = Kind::Pit;
        out.push((m.x, coins[m.stage as usize % 2]));
    }
    out
}

/// Whether a place is open ground of this island.
unsafe fn ground(rt: &Runtime, x: f32) -> bool {
    let world = singleton(rt, "Managers").and_then(|m| field_ptr(rt, m, "world"));
    let (mut a, mut l, mut r) = (x, 0.0f32, 0.0f32);
    let p = |v: &mut f32| v as *mut f32 as *mut c_void;
    let inside = world.and_then(|w| invoke_inst(rt, w, "IsWithinBounds", &mut [p(&mut a), p(&mut l), p(&mut r)]).ok()).and_then(|b| rt.unbox::<u8>(b));
    inside == Some(1) && !super::fishing::in_cave(rt, x)
}

unsafe fn xs(rt: &Runtime, class: &str) -> Vec<f32> {
    crate::rules::find_objects(rt, class).into_iter().filter_map(|o| position(rt, o)).map(|p| p[0]).collect()
}

/// Where a monarch stands, for coins that fall beside it.
unsafe fn level(rt: &Runtime, seat: usize) -> Option<[f32; 3]> {
    economy::monarch_of(rt, seat, ME).and_then(|m| position(rt, m))
}

/// Four times a second on the host. `at`: where every present monarch is.
pub unsafe fn sweep(rt: &Runtime, c: &mut Camp, at: &BTreeMap<usize, f32>, f: Option<game::Facts>, now: u64) {
    let Some(f) = f.filter(|f| f.playing) else { return };
    let present = c.reign.present();
    with(|s| {
        if s.present != present {
            // Dealt again: whoever stood right may stand wrong now.
            s.present.clone_from(&present);
            s.hold = Hold::default();
        }
        // A map is for one day on one land.
        s.marks.retain(|m| !m.kind.of_a_map() || (m.land == f.land && m.day == f.day && !f.night));
    });
    let borders = game::borders(rt);
    torn_map(rt, c, at, &present, &f, now);
    trees(rt, c, at, &f, borders);
    saplings(rt, c, at, &present, &f, now);
    beaters(rt, c, at, &present, &f, borders);
    with(|s| s.was.clone_from(at));
    say(c, f.land, borders, &present, now);
}

fn name_of(c: &Camp, seat: usize) -> String {
    super::crew::ledger_of(seat, c.seats.get(&seat).map(|s| s.name.as_str()))
}

/// The last morning there was on this clock. The camp's own can be ahead of it (the sidecar is
/// written at dawn, the game's save may be older), the day can be (it changes at midnight).
fn morning(c: &Camp, f: &game::Facts) -> u32 {
    c.last_dawn.min(f.day)
}

/// What stands: mornings, Greed at night, and monarchs who ride through.
unsafe fn trees(rt: &Runtime, c: &Camp, at: &BTreeMap<usize, f32>, f: &game::Facts, borders: Option<(f32, f32)>) {
    let here = with(|s| {
        mornings(&mut s.marks, morning(c, f));
        s.marks.iter().any(|m| m.kind == Kind::Tree && m.land == f.land && m.stage != rules::STUMP)
    });
    if !here {
        return;
    }
    if f.night {
        let greed: Vec<f32> = crate::rules::find_objects(rt, "Enemy").into_iter().filter(|e| call_bool(rt, *e, "get_IsDespawning") != Some(true)).filter_map(|e| position(rt, e)).map(|p| p[0]).collect();
        let stripped = with(|s| {
            let mut v = Vec::new();
            for m in s.marks.iter_mut().filter(|m| m.kind == Kind::Tree && m.land == f.land && m.stage != rules::STUMP) {
                if greed.iter().any(|g| (g - m.x).abs() <= rules::STRIP) {
                    m.stage = rules::STUMP;
                    v.push(m.x);
                }
            }
            v
        });
        for x in stripped {
            note(format!("Penny Sapling: Greed stripped the tree at x {x:.1}"));
        }
    }
    // The tree is gone first, then its coins fall.
    let picked: Vec<(usize, f32, u32)> = with(|s| {
        let mut v = Vec::new();
        for (seat, x) in at {
            let Some(was) = s.was.get(seat).copied() else { continue };
            s.marks.retain(|m| {
                let n = if m.kind == Kind::Tree && m.land == f.land { rules::bears(m.stage, outside(borders, m.x)) } else { 0 };
                let take = n > 0 && rules::rode_through(was, *x, m.x);
                if take {
                    v.push((*seat, m.x, n));
                }
                !take
            });
        }
        v
    });
    for (seat, x, n) in picked {
        let feet = level(rt, seat).unwrap_or([x, 1.0, 0.0]);
        economy::queue(false, n, [x, feet[1], feet[2]], 0);
        note(format!("Penny Sapling: slot {seat} rode through the tree at x {x:.1}: {n} coins"));
    }
}

/// A holder with no tree here: whose coins may root.
struct Planter {
    seat: usize,
    who: String,
    go: Ptr,
    /// The net ids of what their own game spawns (None: the host's player).
    ids: Option<(i16, i16)>,
}

/// Whether they dropped this coin. A client's coin reaches the host as that client's own spawn,
/// without the dropper; its net id says whose it is.
unsafe fn dropped_by(rt: &Runtime, coin: Ptr, p: &Planter) -> bool {
    match p.ids {
        Some((a, b)) => crate::nplayer::net_id_of(rt, coin).is_some_and(|id| (a..=b).contains(&id)),
        None => field_ptr(rt, coin, "dropper") == Some(p.go) && crate::nplayer::net_id_of(rt, coin).is_none_or(|id| id < 15000),
    }
}

/// A coin that is only there: real, not on its way to anybody, and nobody's. Whether it has landed
/// shows in its lying still (a client's coin never touches the ground on the host: it is moved).
unsafe fn lies(rt: &Runtime, coin: Ptr) -> bool {
    let none = |f: &str| field_ptr(rt, coin, f).is_none();
    rt.get_field::<i32>(coin, "_currencyType") == Some(0)
        && get_bool(rt, coin, "_moving") == Some(false)
        && get_bool(rt, coin, "_fake") == Some(false)
        && call_bool(rt, coin, "get_pickedUp") == Some(false)
        && ["friendlyClaimer", "enemyClaimer", "parentShopRef", "_moveTargetObject"].into_iter().all(none)
}

/// Bare grass: what keeps a coin from rooting at `x`, None when nothing does.
unsafe fn taken(rt: &Runtime, x: f32, coin: Ptr, at: &BTreeMap<usize, f32>) -> Option<&'static str> {
    if at.values().any(|m| (m - x).abs() < rules::ROOT_MONARCH) {
        return Some("a monarch");
    }
    if !ground(rt, x) {
        return Some("no ground");
    }
    // The game's own question before it sets a building down (a castle is wider than its middle).
    let payables = singleton(rt, "Managers").and_then(|m| field_ptr(rt, m, "payables"));
    let (mut a, mut d, mut trees) = (x, rules::ROOT_CLEAR, 0u8);
    let built = payables.and_then(|p| invoke_inst(rt, p, "OverlapsAnyExclusions", &mut [&mut a as *mut f32 as *mut c_void, &mut d as *mut f32 as *mut c_void, &mut trees as *mut u8 as *mut c_void]).ok()).and_then(|b| rt.unbox::<u8>(b));
    if built == Some(1) {
        return Some("a building's ground");
    }
    let mounts: Vec<Ptr> = at.keys().filter_map(|s| economy::monarch_of(rt, *s, ME)).filter_map(|m| field_ptr(rt, m, "_steed")).collect();
    for class in ["Payable", "WorkableTree", "Wall", "Tower", "Castle", "Portal", "Farmland", "Character", "Beggar", "Enemy"] {
        let close = |o: &Ptr| !mounts.contains(o) && position(rt, *o).is_some_and(|p| (p[0] - x).abs() <= rules::ROOT_CLEAR);
        if crate::rules::find_objects(rt, class).iter().any(close) {
            return Some(class);
        }
    }
    // A vagrant from farther off has set out for it.
    crate::rules::find_objects(rt, "Beggar").into_iter().any(|b| field_ptr(rt, b, "coin").is_some_and(|c| c == coin)).then_some("a vagrant's coin")
}

/// A coin on the ground, the seat that dropped it, and where it is.
type Coin = (Ptr, usize, [f32; 2]);

/// The coins to look round now: still for [`rules::ROOT_MS`], those asked longest ago first, so one
/// that may root is never passed over for good.
fn ripe(coins: &mut BTreeMap<usize, Lying>, mut lying: Vec<Coin>, now: u64) -> Vec<Coin> {
    coins.retain(|k, _| lying.iter().any(|l| l.0 as usize == *k));
    lying.retain(|(coin, seat, x)| {
        let new = Lying { seat: *seat, at: *x, since: now, kept: None, ask_at: 0 };
        let l = coins.entry(*coin as usize).or_insert(new);
        if l.seat != *seat || (l.at[0] - x[0]).abs() > 0.05 || (l.at[1] - x[1]).abs() > 0.05 {
            *l = new;
        }
        now.saturating_sub(l.since) >= rules::ROOT_MS && now >= l.ask_at
    });
    lying.sort_by_key(|l| coins.get(&(l.0 as usize)).map_or(0, |c| c.ask_at));
    lying.truncate(ASK_AT_ONCE);
    lying
}

/// Penny Sapling: coins of holders with no tree here, lying still in the open.
unsafe fn saplings(rt: &Runtime, c: &Camp, at: &BTreeMap<usize, f32>, present: &[usize], f: &game::Facts, now: u64) {
    let mut planters: Vec<Planter> = Vec::new();
    for seat in present {
        let who = name_of(c, *seat);
        if !table::plan(&c.reign, *seat).contains_key(&CrewKind::PennySapling) || with(|s| stands(&s.marks, &who, f.land)) {
            continue;
        }
        if let Some(go) = economy::monarch_of(rt, *seat, ME).and_then(|m| get_obj(rt, m, "get_gameObject")) {
            let ids = crate::nplayer::client_window(*seat).filter(|_| *seat != ME);
            if *seat == ME || ids.is_some() {
                planters.push(Planter { seat: *seat, who, go, ids });
            }
        }
    }
    if planters.is_empty() {
        with(|s| s.coins.clear());
        return;
    }
    let mut lying: Vec<Coin> = Vec::new();
    for coin in crate::rules::find_objects(rt, "DroppableCurrency") {
        if !lies(rt, coin) {
            continue;
        }
        if let (Some(p), Some(x)) = (planters.iter().find(|p| dropped_by(rt, coin, p)), position(rt, coin)) {
            lying.push((coin, p.seat, [x[0], x[1]]));
        }
    }
    let ripe = with(|s| ripe(&mut s.coins, lying, now));
    for (coin, seat, [x, _]) in ripe {
        let Some(p) = planters.iter().find(|p| p.seat == seat) else { continue };
        let kept = taken(rt, x, coin, at);
        if kept.is_some() || !lies(rt, coin) {
            with(|s| {
                if let Some(l) = s.coins.get_mut(&(coin as usize)) {
                    (l.kept, l.ask_at) = (kept, now + ASK_AGAIN_MS);
                }
            });
            continue;
        }
        with(|s| s.coins.remove(&(coin as usize)));
        // Out of the world on every machine. Only a coin that is gone becomes a tree.
        let own = get_obj(rt, coin, "get_gameObject");
        let gone = super::vagrants::take(rt, coin).is_ok() && own.is_none_or(|g| !crate::overlay::alive(rt, g) || call_bool(rt, g, "get_activeInHierarchy") == Some(false));
        if !gone {
            note(format!("Penny Sapling: the coin at x {x:.1} would not go into the ground"));
            continue;
        }
        let here: Vec<String> = present.iter().map(|p| name_of(c, *p)).collect();
        with(|s| plant(s, &p.who, &here, f.land, x, 0, morning(c, f)));
        note(format!("Penny Sapling: slot {seat}'s coin took root at x {x:.1}"));
        // One tree each: their other coins stay coins. The next look sees who may still plant.
        return;
    }
}

unsafe fn torn_map(rt: &Runtime, c: &Camp, at: &BTreeMap<usize, f32>, present: &[usize], f: &game::Facts, now: u64) {
    if f.night || table::anyone(&c.reign, CrewKind::TornMap).is_none() {
        return;
    }
    if rules::map_day(f.day) && with(|s| now >= s.next_place && !s.marks.iter().any(|m| m.kind.of_a_map())) {
        with(|s| s.next_place = now + PLACE_AGAIN_MS);
        let Some(b) = game::borders(rt) else { return };
        let seed = rules::seed(&["map", &c.key, &c.reign_no.to_string(), &f.land.to_string(), &f.day.to_string()]);
        if let Some(spot) = rules::map_spot(b, &xs(rt, "Portal"), |x| ground(rt, x), seed) {
            with(|s| lay_map(s, spot, f.land, f.day));
            note(format!("Torn Map: a flag at x {:.1} (day {})", spot.flag, f.day));
        }
    }
    let people: Vec<(usize, f32)> = at.iter().map(|(s, x)| (*s, *x)).collect();
    let open = with(|s| {
        let marks = crosses(&s.marks, f.land)?;
        let flag = s.marks.iter().find(|m| m.kind == Kind::Flag && m.land == f.land)?.x;
        if !s.hold.step(rules::all_held(present, &people, marks), now) {
            return None;
        }
        s.hold = Hold::default();
        let near = table::near(&people, flag, rules::MAP_SHARE * table::reach(&c.reign));
        let coins = rules::pits(c.reign.island(), near.len(), present.len() < 2);
        Some((dig(s, f.land, coins), near))
    });
    let Some((pits, near)) = open else { return };
    // The ground there is as high as the feet of whoever stood on it.
    let feet = match near.first() {
        Some(s) => level(rt, *s),
        None => None,
    };
    let feet = feet.or(level(rt, ME)).unwrap_or([0.0, 1.0, 0.0]);
    for (x, n) in &pits {
        economy::queue(false, *n, [*x, feet[1], feet[2]], BURST_MS);
    }
    note(format!("Torn Map: dug up by slots {near:?}: {pits:?}"));
}

/// What the last look left of the deer: those gone are forgotten, those new are new.
fn look_at_deer(s: &mut State, seen: &[(usize, f32)]) {
    s.deer.retain(|k, d| seen.iter().any(|(p, x)| p == k && (x - d.x).abs() < DEER_JUMP));
    for (p, x) in seen {
        let id = DEER_IDS + s.next_deer % DEER_IDS;
        let d = s.deer.entry(*p).or_insert_with(|| {
            s.next_deer += 1;
            Deer { id, x: *x, paid: false, mark: None }
        });
        d.x = *x;
    }
}

/// Beaters: deer between two monarchs, by day.
unsafe fn beaters(rt: &Runtime, c: &mut Camp, at: &BTreeMap<usize, f32>, present: &[usize], f: &game::Facts, borders: Option<(f32, f32)>) {
    if table::anyone(&c.reign, CrewKind::Beaters).is_none() {
        with(|s| s.deer.clear());
        return;
    }
    let alive = |d: &Ptr| field_ptr(rt, *d, "_damageable").is_some_and(|h| call_bool(rt, h, "get_isDead") == Some(false));
    let deer: Vec<(Ptr, [f32; 3])> = crate::rules::find_objects(rt, "Deer").into_iter().filter(alive).filter_map(|d| Some((d, position(rt, d)?))).collect();
    with(|s| look_at_deer(s, &deer.iter().map(|(p, x)| (*p as usize, x[0])).collect::<Vec<_>>()));
    // Watched at night too: which of them paid must still be known in the morning.
    if f.night {
        with(|s| s.deer.values_mut().for_each(|d| d.mark = None));
        return;
    }
    let cap = rules::deer_per_day(present.len());
    let mut left = {
        // Asking for none only turns the day.
        within_cap(&mut c.caps, "beaters", Some((cap, CapPer::Day)), f, 0);
        cap.saturating_sub(c.caps.get("beaters").map_or(0, |e| e.1))
    };
    let people: Vec<f32> = at.values().copied().collect();
    for (d, pos) in deer {
        let key = d as usize;
        if with(|s| s.deer.get(&key).is_none_or(|x| x.paid)) {
            continue;
        }
        let pin = if left == 0 { rules::Pin::Free } else { rules::pin(pos[0], &people, table::reach(&c.reign), present.len() < 2, borders) };
        with(|s| {
            let Some(x) = s.deer.get_mut(&key) else { return };
            match &pin {
                rules::Pin::Free => x.mark = None,
                rules::Pin::Half => {
                    if x.mark.is_none_or(|m| (m - pos[0]).abs() > DEER_MOVED) {
                        x.mark = Some(pos[0]);
                    }
                }
                rules::Pin::Shut(_) => {
                    x.mark = None;
                    x.paid = true;
                }
            }
        });
        let rules::Pin::Shut(piles) = pin else { continue };
        if within_cap(&mut c.caps, "beaters", Some((cap, CapPer::Day)), f, 1) == 0 {
            continue;
        }
        left -= 1;
        for x in &piles {
            economy::queue(false, rules::DEER_EACH, [*x, pos[1], pos[2]], 0);
        }
        // It bolts from whoever is nearest.
        let close = at.iter().min_by(|a, b| (a.1 - pos[0]).abs().total_cmp(&(b.1 - pos[0]).abs())).and_then(|(s, _)| economy::monarch_of(rt, *s, ME)).and_then(|m| get_obj(rt, m, "get_gameObject"));
        if let Some(go) = close {
            if let Err(e) = invoke_inst(rt, d, "RunAwayFrom", &mut [go]) {
                note(format!("Beaters: the deer would not run: {e}"));
            }
        }
        note(format!("Beaters: a deer at x {:.1} dropped {} coins a side on {} side(s); {left} more today", pos[0], rules::DEER_EACH, piles.len()));
    }
}

fn deer_views(s: &State) -> impl Iterator<Item = MarkView> + '_ {
    s.deer.values().filter_map(|d| d.mark.map(|x| MarkView { id: d.id, kind: Kind::Deer, x, stage: 0 }))
}

/// Everyone hears their own list: on a change, when they come, and now and then.
fn say(c: &Camp, land: i32, borders: Option<(f32, f32)>, present: &[usize], now: u64) {
    let due: Vec<(usize, u16, Vec<MarkView>)> = with(|s| {
        let views = |seat: usize| views_for(&s.marks, land, borders, present, seat).into_iter().chain(deer_views(s)).take(rules::MAX_MARKS).collect::<Vec<_>>();
        let mine = views(ME);
        let mut due = Vec::new();
        for (seat, st) in &c.seats {
            let v = views(*seat);
            let told = match s.told.get(seat) {
                Some((was, at)) => *was == v && (v.is_empty() || now.saturating_sub(*at) < SAY_AGAIN_MS),
                None => v.is_empty(),
            };
            if !told {
                due.push((*seat, st.peer, v));
            }
        }
        s.view = mine;
        s.view_at = now;
        due
    });
    for (seat, peer, v) in due {
        if net::send(Some(peer), &Msg::Mark(v.clone())) {
            with(|s| s.told.insert(seat, (v, now)));
        }
    }
}

/// Client: the host's word, the whole list each time.
pub fn from_host(v: Vec<MarkView>) {
    with(|s| {
        s.view = v;
        s.view_at = tick_ms();
    });
}

// ------------------------------------------------------------------ the drawings

/// Drawn by `tools/art/gold_cards.py`.
const ART: &str = include_str!("../../data/gold_cards.txt");

/// What a mark looks like `t` ms after this screen first saw it as it is now.
fn picture(kind: Kind, stage: u32, t: u64) -> String {
    match kind {
        Kind::Flag => format!("flag{}", [0, 1, 2, 1][(t / 200 % 4) as usize]),
        Kind::Cross => "cross".into(),
        Kind::Pit if t < 500 => format!("dig{}", t / 100),
        Kind::Pit => "pit".into(),
        // Two beats, like a shout.
        Kind::Deer => format!("deer{}", t / 300 % 2),
        // A glint runs over its coins now and then.
        Kind::Tree => match stage {
            0 => "tree0".into(),
            rules::STUMP => "stump".into(),
            s => format!("tree{s}_{}", (t / 150 % 16).min(3)),
        },
    }
}

struct Thing {
    go: usize,
    sr: usize,
    look: (Kind, u32),
    since: u64,
    shown: Option<(String, f32)>,
    /// The ground here: height and depth.
    ground: [f32; 2],
    /// The deer it follows on this screen, and when to look for a nearer one.
    deer: usize,
    deer_at: u64,
}

/// What a host calls a deer at `x` is the deer nearest to it here.
const SAME_DEER: f32 = 4.0;

#[derive(Default)]
struct Drawn {
    pics: BTreeMap<String, Pic>,
    sprites: BTreeMap<String, usize>,
    things: BTreeMap<u32, Thing>,
    error: Option<String>,
}
static DRAWN: Mutex<Option<Drawn>> = Mutex::new(None);

/// How far in front of this player's steed our things stand: a mark nobody can see behind a horse
/// is no mark. Each player's steed stands a little nearer than the last (1.001 and 0.976 seen for
/// two), and the game's grass nearer still.
const IN_FRONT: f32 = 0.1;

unsafe fn take_down(rt: &Runtime, o: Thing) {
    let go = target(rt, o.go);
    if crate::overlay::alive(rt, go) {
        crate::overlay::destroy(rt, go);
    }
    for h in [o.go, o.sr, o.deer] {
        if h != 0 {
            (rt.api.il2cpp_gchandle_free)(h as _);
        }
    }
}

/// Where this screen's own copy of a deer is. Looked for now and then, read every tick.
unsafe fn follow(rt: &Runtime, o: &mut Thing, x: f32, now: u64) -> Option<f32> {
    if now >= o.deer_at {
        o.deer_at = now + 500;
        if o.deer != 0 {
            (rt.api.il2cpp_gchandle_free)(o.deer as _);
            o.deer = 0;
        }
        let near = crate::rules::find_objects(rt, "Deer").into_iter().filter_map(|d| Some((d, (position(rt, d)?[0] - x).abs()))).filter(|d| d.1 < SAME_DEER).min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((d, _)) = near {
            o.deer = handle(rt, d);
        }
    }
    (o.deer != 0).then(|| target(rt, o.deer)).filter(|d| crate::overlay::alive(rt, *d)).and_then(|d| position(rt, d)).map(|p| p[0])
}

/// A sprite of ours in the world, lit and layered like the local monarch's steed.
unsafe fn raise(rt: &Runtime, v: &MarkView, now: u64) -> Result<Thing, String> {
    let steed = local_monarch(rt).and_then(|m| field_ptr(rt, m, "_steed")).ok_or("no steed")?;
    let at = position(rt, steed).ok_or("no steed position")?;
    let anchor = field_ptr(rt, steed, "riderAnchor").and_then(|a| get_obj(rt, a, "get_gameObject")).ok_or("no rider anchor")?;
    let layer = get_obj(rt, steed, "get_gameObject").and_then(|g| get::<i32>(rt, g, "get_layer")).unwrap_or(0);
    let t = get_obj(rt, steed, "get_transform").ok_or("no steed transform")?;
    let (go, sr) = crate::layer::new_child(rt, "kmp world mark", t, layer)?;
    crate::layer::dress(rt, (0, 0), steed, anchor, go, sr, false);
    set_bool(rt, sr, "set_flipX", false);
    set_bool(rt, sr, "set_enabled", false);
    // Off the steed, into the world, upright.
    let own = get_obj(rt, go, "get_transform").ok_or("no transform")?;
    let mut keep = 0u8;
    invoke_inst(rt, own, "SetParent", &mut [std::ptr::null_mut(), &mut keep as *mut u8 as *mut c_void])?;
    let mut one = [1.0f32; 3];
    let _ = invoke_inst(rt, own, "set_localScale", &mut [one.as_mut_ptr() as *mut c_void]);
    Ok(Thing { go: handle(rt, go), sr: handle(rt, sr), look: (v.kind, v.stage), since: now, shown: None, ground: [at[1], at[2] - IN_FRONT], deer: 0, deer_at: 0 })
}

impl Drawn {
    unsafe fn sprite(&mut self, rt: &Runtime, n: &str) -> Result<(Ptr, (i32, i32)), String> {
        let p = self.pics.get(n).ok_or_else(|| format!("no drawing {n}"))?;
        if let Some(sp) = self.sprites.get(n).map(|h| target(rt, *h)).filter(|p| crate::overlay::alive(rt, *p)) {
            return Ok((sp, p.at));
        }
        let sp = crate::overlay::sprite_from_pixels(rt, &format!("kmp_gold_{n}"), p.w, p.h, &p.px)?;
        self.sprites.insert(n.to_string(), handle(rt, sp));
        Ok((sp, p.at))
    }

    unsafe fn draw(&mut self, rt: &Runtime, o: &mut Thing, v: &MarkView, now: u64) -> Result<(), String> {
        if o.look != (v.kind, v.stage) {
            o.look = (v.kind, v.stage);
            o.since = now;
        }
        let x = if v.kind == Kind::Deer { follow(rt, o, v.x, now).unwrap_or(v.x) } else { v.x };
        let want = (picture(v.kind, v.stage, now - o.since), x);
        if o.shown.as_ref() == Some(&want) {
            return Ok(());
        }
        let (go, sr) = (target(rt, o.go), target(rt, o.sr));
        let (sp, at) = self.sprite(rt, &want.0)?;
        let _ = invoke_inst(rt, sr, "set_sprite", &mut [sp]);
        // On whole game pixels.
        let px = |x: f32| (x * PPU).round() / PPU;
        let mut p = [px(want.1) + at.0 as f32 / PPU, o.ground[0] + at.1 as f32 / PPU, o.ground[1]];
        let t = get_obj(rt, go, "get_transform").ok_or("no transform")?;
        invoke_inst(rt, t, "set_position", &mut [p.as_mut_ptr() as *mut c_void])?;
        set_bool(rt, sr, "set_enabled", true);
        o.shown = Some(want);
        Ok(())
    }
}

/// Draws this screen's list.
pub unsafe fn show(rt: &Runtime) {
    let now = tick_ms();
    let want: Vec<MarkView> = with(|s| if now.saturating_sub(s.view_at) < STALE_MS { s.view.clone() } else { vec![] });
    let mut g = lock(&DRAWN);
    if want.is_empty() && g.as_ref().is_none_or(|d| d.things.is_empty()) {
        return;
    }
    let d = g.get_or_insert_with(Drawn::default);
    if d.pics.is_empty() {
        let Some((pics, _)) = sheet(ART) else { return };
        d.pics = pics;
    }
    // A world is loading: nothing to stand beside yet.
    if !want.is_empty() && local_monarch(rt).and_then(|m| field_ptr(rt, m, "_steed")).is_none() {
        return;
    }
    let mut things = std::mem::take(&mut d.things);
    for v in &want {
        let mut o = match things.remove(&v.id) {
            Some(o) if crate::overlay::alive(rt, target(rt, o.go)) => o,
            old => {
                // Gone with its scene: raised again.
                if let Some(o) = old {
                    take_down(rt, o);
                }
                match raise(rt, v, now) {
                    Ok(o) => o,
                    Err(e) => {
                        complain(d, e);
                        continue;
                    }
                }
            }
        };
        if let Err(e) = d.draw(rt, &mut o, v, now) {
            complain(d, e);
        }
        d.things.insert(v.id, o);
    }
    for (_, o) in things {
        take_down(rt, o);
    }
}

fn complain(d: &mut Drawn, e: String) {
    if d.error.as_deref() != Some(e.as_str()) {
        warn!("coinfall: a world mark cannot be drawn: {e}");
        d.error = Some(e);
    }
}

// ------------------------------------------------------------------ ctl

/// `mark {kind?, x?}`: test only, on the host. `map` lays today's map with its flag at `x`
/// (default: 10 u right of this monarch), `tree` plants one for a player, `none` takes every
/// mark away.
pub unsafe fn cmd(rt: &Runtime, c: &Camp, f: &game::Facts, seat: usize, req: &Json) -> Result<Json, String> {
    let here = local_monarch(rt).and_then(|m| position(rt, m)).map_or(0.0, |p| p[0]);
    let x = req.num("x").map_or(here + 10.0, |x| x.clamp(-2000.0, 2000.0) as f32);
    match req.str("kind") {
        None => {}
        Some("map") => {
            if f.night {
                return Err("a map is gone at dusk: by day only".into());
            }
            with(|s| lay_map(s, rules::Spot { flag: x, marks: [x - 1.5, x + 1.5] }, f.land, f.day));
        }
        Some("tree") => {
            let stage = req.num("stage").unwrap_or(0.0).max(0.0) as u32;
            if stage > rules::GROWN && stage != rules::STUMP {
                return Err("a tree's stage is 0 to 4, or 6 for a stump".into());
            }
            let here: Vec<String> = c.reign.present().into_iter().map(|p| name_of(c, p)).collect();
            with(|s| plant(s, &name_of(c, seat), &here, f.land, x, stage, morning(c, f)));
        }
        Some("none") => with(|s| s.marks.clear()),
        Some(k) => return Err(format!("no mark kind {k} (map, tree, none)")),
    }
    Ok(state())
}

fn view_json(v: &MarkView) -> Json {
    Json::obj().with("id", v.id).with("kind", v.kind.name()).with("x", v.x).with("stage", v.stage)
}

/// `marks` is the host's own list (a client has none); `view` is what this player may know.
pub fn state() -> Json {
    let shown = lock(&DRAWN).as_ref().map(|d| Json::obj().with("things", Json::Arr(d.things.iter().map(|(id, o)| Json::from(format!("{id}: {:?} on {:?}", o.shown, o.ground))).collect())).with("error", d.error.clone()));
    with(|s| {
        Json::obj()
            .with("marks", Json::Arr(s.marks.iter().map(|m| Json::obj().with("id", m.id).with("kind", m.kind.name()).with("land", m.land).with("x", m.x).with("stage", m.stage).with("day", m.day).with("who", m.who.clone())).collect()))
            .with("lying", Json::Arr(s.coins.values().map(|l| Json::obj().with("slot", l.seat).with("x", l.at[0]).with("ms", tick_ms().saturating_sub(l.since) as u32).with("kept", l.kept)).collect()))
            .with("deer", Json::Arr(s.deer.values().map(|d| Json::obj().with("x", d.x).with("paid", d.paid).with("mark", d.mark.map(f64::from))).collect()))
            .with("view", Json::Arr(s.view.iter().map(view_json).collect()))
            .with("log", Json::Arr(s.log.iter().map(|l| Json::from(l.as_str())).collect()))
    })
    .with("drawn", shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> State {
        let mut s = State::default();
        lay_map(&mut s, rules::Spot { flag: 60.0, marks: [58.0, 61.0] }, 2, 9);
        s
    }

    /// The host is shown no more than anyone else, and no list says which mark it holds or misses.
    #[test]
    fn every_seat_gets_the_flag_and_one_cross() {
        let mut s = map();
        let shown = |v: &[MarkView]| v.iter().filter(|m| m.kind == Kind::Cross).map(|m| m.x).collect::<Vec<_>>();
        let (host, client) = (views_for(&s.marks, 2, None, &[0, 1], ME), views_for(&s.marks, 2, None, &[0, 1], 1));
        assert_eq!((shown(&host), shown(&client)), (vec![58.0], vec![61.0]));
        assert!([&host, &client].iter().all(|v| v.len() == 2 && v[0].kind == Kind::Flag && v.iter().all(|m| m.stage == 0)));
        assert_eq!(shown(&views_for(&s.marks, 2, None, &[0], ME)), vec![58.0], "alone: one, in the open");
        assert!(views_for(&s.marks, 3, None, &[0, 1], ME).is_empty(), "another land's");
        // Dug up: two pits for everyone, nothing left to stand on.
        assert_eq!(dig(&mut s, 2, [10, 10]), vec![(58.0, 10), (61.0, 10)]);
        assert_eq!(crosses(&s.marks, 2), None);
        assert_eq!(views_for(&s.marks, 2, None, &[0, 1], 1).iter().filter(|m| m.kind == Kind::Pit).count(), 2);
        let mut alone = map();
        assert_eq!(dig(&mut alone, 2, [5, 0]), vec![(58.0, 5)]);
        assert_eq!(alone.marks.len(), 2, "the flag and one pit");
    }

    /// The sidecar gets the marks the game's save met, never newer ones, and only its own reign's.
    #[test]
    fn the_sidecar_gets_the_marks_the_game_save_met() {
        enter("kgold", 1, &[]);
        with(|s| lay_map(s, rules::Spot { flag: 60.0, marks: [58.0, 61.0] }, 2, 9));
        let mut saved = vec![];
        assert!(!persist("kgold", 1, &mut saved), "no game save yet");
        saving();
        with(|s| dig(s, 2, [10, 10]));
        assert!(persist("kgold", 1, &mut saved));
        assert_eq!(crosses(&saved, 2), Some([58.0, 61.0]), "unpaid coins go with an unopened mark");
        // Out to the menu and in again without a save: as the game's save was.
        forget();
        assert_eq!(with(|s| s.marks.len()), 0);
        enter("kgold", 1, &[]);
        assert!(with(|s| crosses(&s.marks, 2).is_some()));
        enter("kgold", 2, &[]);
        assert!(with(|s| s.marks.is_empty()), "the crown passed on");
        assert!(!persist("kgold", 2, &mut saved) && !persist("kother", 1, &mut saved));
        forget();
        *lock(&SNAP) = None;
    }

    /// One tree a name, through leaving, coming back and another land; never two, never lost.
    #[test]
    fn a_tree_belongs_to_a_name_and_there_is_one() {
        let mut s = State::default();
        let here = ["=ann".to_string(), "0".to_string()];
        plant(&mut s, "=ann", &here, 2, 10.0, 0, 5);
        assert!(stands(&s.marks, "=ann", 2) && !stands(&s.marks, "0", 2) && !stands(&s.marks, "=ann", 3));
        mornings(&mut s.marks, 5);
        assert_eq!(s.marks[0].stage, 0, "no morning yet");
        // Three mornings at once (away, or Coinfall stood down), told twice.
        mornings(&mut s.marks, 8);
        mornings(&mut s.marks, 8);
        mornings(&mut s.marks, 7);
        assert_eq!((s.marks[0].stage, s.marks[0].day), (3, 8));
        mornings(&mut s.marks, 30);
        assert_eq!(views_for(&s.marks, 2, Some((-5.0, 5.0)), &[0], ME)[0].stage, rules::RIPE_OUT);
        assert_eq!(views_for(&s.marks, 2, Some((-5.0, 15.0)), &[0], ME)[0].stage, rules::GROWN);
        // On another land: the old one is given up.
        plant(&mut s, "=ann", &here, 3, 4.0, 0, 30);
        assert_eq!(s.marks.iter().map(|m| (m.land, m.who.as_str())).collect::<Vec<_>>(), [(3, "=ann")]);
        // A stump goes with the next morning.
        s.marks[0].stage = rules::STUMP;
        assert!(!stands(&s.marks, "=ann", 3));
        mornings(&mut s.marks, 31);
        assert!(s.marks.is_empty());
        // Many who came and went: there is still room for a map, and those here keep theirs.
        for i in 0..40 {
            plant(&mut s, &format!("=p{i}"), &["=p0".to_string()], 3, i as f32, 0, 31);
        }
        lay_map(&mut s, rules::Spot { flag: 60.0, marks: [58.0, 61.0] }, 3, 31);
        assert_eq!(s.marks.len(), rules::MAX_MARKS);
        assert!(stands(&s.marks, "=p0", 3) && stands(&s.marks, "=p39", 3));
    }

    /// A whole purse on the ground: each coin has its turn, two a look, once it lay still.
    #[test]
    fn every_coin_on_the_ground_gets_its_turn() {
        let pile: Vec<Coin> = (1..=7).map(|i| (i as Ptr, 1, [i as f32, 0.9])).collect();
        let mut coins = BTreeMap::new();
        assert!(ripe(&mut coins, pile.clone(), 1000).is_empty() && ripe(&mut coins, pile.clone(), 2999).is_empty());
        let mut asked = std::collections::BTreeSet::new();
        for look in 0..4 {
            let now = 3000 + look * 250;
            let r = ripe(&mut coins, pile.clone(), now);
            assert!(!r.is_empty() && r.len() <= ASK_AT_ONCE);
            for c in r {
                asked.insert(c.0 as usize);
                coins.get_mut(&(c.0 as usize)).unwrap().ask_at = now + ASK_AGAIN_MS;
            }
        }
        assert_eq!(asked.len(), 7);
        // One that moved starts again; one that is gone is forgotten.
        let mut moved = pile[..2].to_vec();
        moved[0].2[0] += 1.0;
        assert_eq!(ripe(&mut coins, moved, 9000).iter().map(|c| c.0 as usize).collect::<Vec<_>>(), [2]);
        assert_eq!(coins.len(), 2);
    }

    /// Deer come from a pool: a body switched off, or somewhere else at once, is another deer.
    #[test]
    fn a_pooled_deer_starts_anew() {
        let mut s = State::default();
        look_at_deer(&mut s, &[(7, 10.0), (8, 30.0)]);
        let first = s.deer[&7].id;
        s.deer.get_mut(&7).unwrap().paid = true;
        look_at_deer(&mut s, &[(7, 10.7), (8, 30.0)]);
        assert!(s.deer[&7].paid && s.deer[&7].x == 10.7, "it ran");
        look_at_deer(&mut s, &[(8, 30.0)]);
        look_at_deer(&mut s, &[(7, 11.0), (8, 30.0)]);
        assert!(!s.deer[&7].paid && s.deer[&7].id != first, "switched off and on");
        s.deer.get_mut(&8).unwrap().paid = true;
        look_at_deer(&mut s, &[(8, -60.0)]);
        assert!(!s.deer[&8].paid, "another place at once");
        s.deer.get_mut(&8).unwrap().mark = Some(-60.0);
        assert_eq!(deer_views(&s).map(|v| (v.kind, v.x)).collect::<Vec<_>>(), [(Kind::Deer, -60.0)]);
    }

    #[test]
    fn every_mark_has_its_drawing() {
        let (pics, _) = sheet(ART).expect("sheet");
        for (kind, _) in Kind::ALL {
            for (stage, t) in (0..=kind.top_stage()).flat_map(|s| (0..3000).step_by(50).map(move |t| (s, t))) {
                let n = picture(kind, stage, t);
                assert!(pics.contains_key(&n), "{n}");
            }
        }
    }
}
