//! Royal Angler #171 in the game (docs/design/COINFALL-GOLD-CARDS.md §2; numbers, dice and the
//! line's clock in `kmp_coinfall::fishing`).
//!
//! - **Host:** [`Water`] holds every line, row and position. The signal casts or puts away
//!   ([`Water::cast`], [`Water::put_away`]), [`tick`] runs the lines and pays what comes up with
//!   the mod's own coin drop at that monarch's feet. No message from a client names a catch, a
//!   coin or a fish. Fish missing and pulls made go by player name in the camp's caps
//!   (`shoal@`, `pulls@`), so they ride the sidecar and a seat change moves nothing.
//! - **Owner:** [`own_stop`]: its own direction puts the rod away at once, on its own screen
//!   first; the host hears it as `LET`.
//! - **Every screen:** [`show`] draws the lines of the host's view: our own sprites
//!   (`tools/art/royal_angler.py`) as children of the angler's steed, with the steed's own lit
//!   material, so they take the biome's light, turn with the steed and go when it goes.
//!   Where the water is: the game drops coins into it at y -0.8 to -0.2 on every island, and the
//!   bank ends at 0.3 (read live), so the bobber sits at 0.

use super::{economy, game, net, Camp, ME};
use crate::content::{field_ptr, get_obj};
use crate::coop::{get_bool, invoke_inst, lock};
use crate::debug::{call_bool, position};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::layer::{get, set_bool};
use crate::win::tick_ms;
use kmp_coinfall::card::CrewKind;
use kmp_coinfall::crew as table;
use kmp_coinfall::engine::Cost;
use kmp_coinfall::fishing::{self as rules, Catch, Line, Phase, Row, Step};
use net::{LineView, Msg};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

// ------------------------------------------------------------------ host

/// How far back "standing still" looks: the owner's own machine, and the host, which gets
/// another player's place a moment late.
const STILL_MS: u64 = 1000;
const STILL_HOST_MS: u64 = 750;
/// The coins fall when the catch reaches the bank.
const LAND_MS: u64 = 300;

#[derive(Debug)]
struct Cast {
    line: Line,
    /// The steed it was cast from: a swap ends it.
    steed: usize,
}

/// Everything of the lines the host keeps in memory. A campaign change, a stand-down or a new
/// face on a seat wipes it; only the fish and the pull counts are saved.
#[derive(Debug, Default)]
pub struct Water {
    clock: u64,
    last: u64,
    lines: BTreeMap<usize, Cast>,
    rows: BTreeMap<usize, Row>,
    seen: BTreeMap<usize, VecDeque<(u64, f32)>>,
    /// Test command: the next pull's number, by seat.
    forced: BTreeMap<usize, f64>,
    pulls: u32,
    coins: u32,
    last_catch: Option<String>,
}

/// Where a monarch was, oldest first, for as long as "standing still" asks.
fn remember(v: &mut VecDeque<(u64, f32)>, x: f32, now: u64) {
    if v.back().is_none_or(|b| now.saturating_sub(b.0) >= 100) {
        v.push_back((now, x));
    }
    while v.front().is_some_and(|f| now.saturating_sub(f.0) > 2 * STILL_MS) {
        v.pop_front();
    }
}

/// Still over the last `ms`, and known for about that long.
fn still(v: &VecDeque<(u64, f32)>, now: u64, ms: u64) -> bool {
    v.front().is_some_and(|f| now.saturating_sub(f.0) + 300 >= ms) && rules::standing(v.iter().filter(|p| now.saturating_sub(p.0) <= ms).map(|p| p.1))
}

fn key(kind: &str, c: &Camp, seat: usize) -> String {
    format!("{kind}@{}", super::crew::ledger_of(seat, c.seats.get(&seat).map(|s| s.name.as_str())))
}

fn count(c: &Camp, k: &str) -> u32 {
    c.caps.get(k).map_or(0, |e| e.1)
}

fn missing(c: &Camp, seat: usize) -> u32 {
    count(c, &key("shoal", c, seat)).min(rules::SHOAL)
}

fn set(c: &mut Camp, k: String, n: u32) {
    if n == 0 {
        c.caps.remove(&k);
    } else {
        c.caps.insert(k, ("reign".into(), n));
    }
}

/// A seat's luck for its next pull: by campaign, reign, name and how many pulls that name made.
fn luck(c: &Camp, seat: usize) -> (f64, u64) {
    let who = super::crew::ledger_of(seat, c.seats.get(&seat).map(|s| s.name.as_str()));
    rules::luck(&c.key, c.reign_no, &who, count(c, &key("pulls", c, seat)))
}

/// One pull is made: a fish less, and the next pull meets the next number.
fn book_pull(c: &mut Camp, seat: usize) {
    let (s, p) = (key("shoal", c, seat), key("pulls", c, seat));
    let (gone, made) = (missing(c, seat) + 1, count(c, &p) + 1);
    set(c, s, gone.min(rules::SHOAL));
    set(c, p, made);
}

/// New mornings: fish come back for everyone, here or away. Called with the days since the last
/// one, before it is marked as handled.
pub fn dawn(c: &mut Camp, days: u32) {
    let anglers = c.reign.present().into_iter().filter(|p| seals(c, *p).is_some()).count();
    let keys: Vec<String> = c.caps.keys().filter(|k| k.starts_with("shoal@")).cloned().collect();
    for k in keys {
        let left = rules::regrow(count(c, &k), days, anglers);
        set(c, k, left);
    }
}

fn seals(c: &Camp, seat: usize) -> Option<u32> {
    table::plan(&c.reign, seat).get(&CrewKind::RoyalAngler).copied()
}

/// Nobody fishes on a boat, in a cave or without a crown.
unsafe fn dry(rt: &Runtime, m: Ptr, x: f32) -> Option<&'static str> {
    if get_bool(rt, m, "isOnBoat") == Some(true) {
        return Some("on a boat");
    }
    if call_bool(rt, m, "get_hasCrown") == Some(false) {
        return Some("no crown");
    }
    in_cave(rt, x).then_some("in a cave")
}

pub(super) unsafe fn in_cave(rt: &Runtime, mut x: f32) -> bool {
    let cave = crate::coop::singleton(rt, "Managers").and_then(|g| field_ptr(rt, g, "caveHelper"));
    let inside = cave.and_then(|h| invoke_inst(rt, h, "IsPositionInCave", &mut [&mut x as *mut f32 as *mut c_void]).ok()).and_then(|b| rt.unbox::<u8>(b));
    inside.unwrap_or(0) != 0
}

/// The game stands still (the solo menu): so do the lines.
unsafe fn paused(rt: &Runtime) -> bool {
    rt.icall("UnityEngine.Time::get_timeScale").is_some_and(|p| std::mem::transmute::<*const c_void, unsafe extern "C" fn() -> f32>(p as *const c_void)() == 0.0)
}

unsafe fn steed_of(rt: &Runtime, m: Ptr) -> usize {
    field_ptr(rt, m, "_steed").map_or(0, |s| s as usize)
}

impl Water {
    pub fn out(&self, seat: usize) -> bool {
        self.lines.contains_key(&seat)
    }

    pub fn saw(&mut self, seat: usize, x: f32, now: u64) {
        remember(self.seen.entry(seat).or_default(), x, now);
    }

    pub fn standing(&self, seat: usize, now: u64) -> bool {
        self.seen.get(&seat).is_some_and(|v| still(v, now, STILL_HOST_MS))
    }

    /// The line comes in with nothing on it. `row` false: the pulls in a row are lost with it.
    pub fn put_away(&mut self, seat: usize, row: bool) -> bool {
        let was = self.lines.remove(&seat).is_some();
        if was && row {
            self.rows.entry(seat).or_default().away(self.clock);
        }
        if !row {
            self.rows.remove(&seat);
        }
        was
    }

    /// Another player sits here now, or nobody.
    pub fn forget_seat(&mut self, seat: usize) {
        self.put_away(seat, false);
        self.seen.remove(&seat);
        self.forced.remove(&seat);
    }

    /// The signal of an angler who stands still.
    pub unsafe fn cast(&mut self, rt: &Runtime, c: &Camp, seat: usize) -> String {
        let Some((m, at)) = economy::monarch_of(rt, seat, ME).and_then(|m| Some((m, position(rt, m)?))) else { return "Royal Angler: no monarch".into() };
        if let Some(why) = dry(rt, m, at[0]) {
            return format!("Royal Angler: no water here ({why})");
        }
        self.throw(c, seat, at[0], steed_of(rt, m));
        format!("Royal Angler: slot {seat} casts ({} fish, row {})", rules::SHOAL - missing(c, seat), self.rows[&seat].at(self.clock))
    }

    fn throw(&mut self, c: &Camp, seat: usize, x: f32, steed: usize) {
        self.rows.entry(seat).or_default().cast(self.clock);
        let line = Line::cast(x, self.clock, luck(c, seat).1, rules::SHOAL - missing(c, seat));
        self.lines.insert(seat, Cast { line, steed });
    }

    fn company(&self, c: &Camp, seat: usize) -> bool {
        let at = |s: usize| self.seen.get(&s).and_then(|v| v.back()).map(|p| p.1);
        let reach = rules::COMPANY * table::reach(&c.reign);
        at(seat).is_some_and(|x| c.reign.present().into_iter().any(|o| o != seat && at(o).is_some_and(|ox| (ox - x).abs() <= reach)))
    }

    /// What every screen draws.
    pub fn views(&self, c: &Camp) -> Vec<LineView> {
        self.lines
            .iter()
            .map(|(seat, l)| LineView {
                slot: *seat as u32,
                state: match l.line.phase {
                    Phase::Out => 0,
                    Phase::Bite => 1,
                    Phase::Catch => 2,
                    Phase::Quiet => 3,
                },
                left: l.line.until.saturating_sub(self.clock) as u32,
                catch: l.line.look,
                fish: rules::rings(missing(c, *seat)),
                row: if l.line.phase == Phase::Quiet { 0 } else { rules::shadow(self.rows.get(seat).map_or(0, |r| r.at(self.clock)), seals(c, *seat).unwrap_or(1), self.company(c, *seat)) },
            })
            .collect()
    }

    /// The pull: one roll, booked by name. Returns what came up.
    fn pull(&mut self, c: &mut Camp, seat: usize, seals: u32) -> Catch {
        let row = self.rows.get(&seat).map_or(0, |r| r.at(self.clock));
        let u = self.forced.remove(&seat).unwrap_or_else(|| luck(c, seat).0);
        let what = rules::roll(row, seals, self.company(c, seat), u);
        let look = what.look(count(c, &key("pulls", c, seat)));
        book_pull(c, seat);
        self.rows.entry(seat).or_default().landed(self.clock);
        if let Some(l) = self.lines.get_mut(&seat) {
            l.line.caught(look, self.clock);
        }
        self.pulls += 1;
        self.coins += what.coins();
        self.last_catch = Some(format!("slot {seat}: {what:?} ({} coins) at row {row}, {} fish left", what.coins(), rules::SHOAL - missing(c, seat)));
        what
    }
}

/// Every frame on the host. `room` = free coins in a seat's stash or the Common Purse; `check` =
/// the crew sweep is due, so places are looked at too.
pub unsafe fn tick(rt: &Runtime, c: &mut Camp, w: &mut Water, room: impl Fn(&Camp, usize) -> u32, check: bool) {
    let now = tick_ms();
    let passed = now.saturating_sub(std::mem::replace(&mut w.last, now)).min(250);
    if !paused(rt) {
        w.clock += passed;
    }
    for seat in w.lines.keys().copied().collect::<Vec<_>>() {
        let monarch = economy::monarch_of(rt, seat, ME).filter(|_| c.reign.is_present(seat));
        let here = monarch.and_then(|m| Some((m, position(rt, m)?, seals(c, seat)?)));
        let Some((m, at, held)) = here else {
            w.put_away(seat, false);
            continue;
        };
        let l = &w.lines[&seat];
        let gone = if steed_of(rt, m) != l.steed {
            Some("another steed")
        } else if check {
            dry(rt, m, at[0])
        } else {
            None
        };
        if let Some(why) = gone {
            w.put_away(seat, false);
            info!("coinfall: Royal Angler: slot {seat}'s line is gone ({why})");
            continue;
        }
        if (at[0] - l.line.x).abs() > rules::DRIFT {
            w.put_away(seat, true);
            info!("coinfall: Royal Angler: slot {seat} rode off; the line is in");
            continue;
        }
        let (clock, steed) = (w.clock, l.steed);
        match w.lines.get_mut(&seat).map(|l| l.line.step(clock)) {
            Some(Step::Pull) => {
                let what = w.pull(c, seat, held);
                economy::queue(false, what.coins(), at, LAND_MS);
                if what == Catch::Purse {
                    match c.seats.get(&seat) {
                        Some(s) => {
                            net::send(Some(s.peer), &Msg::PayShown(Cost::default()));
                        }
                        None => game::sparkle(rt),
                    }
                }
                info!("coinfall: Royal Angler: {}", w.last_catch.as_deref().unwrap_or(""));
            }
            Some(Step::Again) => {
                let purse = economy::purse_of(rt, seat, ME).unwrap_or(u32::MAX);
                if rules::recasts(purse, room(c, seat), rules::SHOAL - missing(c, seat)) {
                    w.throw(c, seat, at[0], steed);
                } else {
                    w.put_away(seat, true);
                }
            }
            Some(Step::ComesIn) => {
                w.put_away(seat, true);
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ owner

/// When the signal was last pressed here, and whether this machine already put its own rod away
/// (the host's word is still on its way).
static PRESSED: AtomicU64 = AtomicU64::new(0);
static STOWED: AtomicBool = AtomicBool::new(false);
static OWN_AT: Mutex<VecDeque<(u64, f32)>> = Mutex::new(VecDeque::new());

/// A signal press on this machine. `held`: this monarch holds the rod. True = no rear: an angler
/// who stands still, or has a line out, gets the cast (or the rook, or the roof) as the answer.
pub fn pressed(held: bool, line_out: bool) -> bool {
    let now = tick_ms();
    PRESSED.store(now, Ordering::Release);
    // A new cast can reach the host before it ever said the old line is in: without this the new
    // line would stay hidden here, and riding off would not put it away.
    STOWED.store(false, Ordering::Release);
    line_out || (held && still(&lock(&OWN_AT), now, STILL_MS))
}

/// Every frame: whether the owner's own direction just ended the line it has out.
pub fn own_stop(x: Option<f32>, line_out: bool) -> bool {
    use super::input;
    let now = tick_ms();
    if let Some(x) = x {
        remember(&mut lock(&OWN_AT), x, now);
    }
    if !line_out {
        STOWED.store(false, Ordering::Release);
        return false;
    }
    let since = now.saturating_sub(PRESSED.load(Ordering::Acquire));
    rules::rides_off(input::own_dir_held_ms(), input::own_dir(), input::own_gallop(), since, input::held_by_draft()) && !STOWED.swap(true, Ordering::AcqRel)
}

// ------------------------------------------------------------------ the drawings

/// Drawn by `tools/art/royal_angler.py`.
const ART: &str = include_str!("../../data/royal_angler.txt");

pub(super) struct Pic {
    pub w: i32,
    pub h: i32,
    /// The picture's bottom left corner from its own point.
    pub at: (i32, i32),
    tip: (i32, i32),
    pub px: Vec<[u8; 4]>,
}

/// The line's colour: the rod's grey tip.
const LINE: char = 'M';

/// A sheet of `tools/art`: its pictures by name, and its colours by letter.
pub(super) fn sheet(text: &str) -> Option<(BTreeMap<String, Pic>, BTreeMap<char, [u8; 4]>)> {
    let mut colours = BTreeMap::new();
    let mut pics: BTreeMap<String, Pic> = BTreeMap::new();
    let mut cur = String::new();
    for l in text.lines().map(|l| l.trim_end()).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let w: Vec<&str> = l.split(' ').collect();
        let n = |i: usize| w.get(i)?.parse::<i32>().ok();
        match w[0] {
            "colour" => {
                let v = u32::from_str_radix(w.get(2)?.strip_prefix('#')?, 16).ok()?;
                colours.insert(w.get(1)?.chars().next()?, [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]);
            }
            "pic" => {
                cur = w.get(1)?.to_string();
                pics.insert(cur.clone(), Pic { w: n(2)?, h: n(3)?, at: (n(4)?, n(5)?), tip: (0, 0), px: vec![] });
            }
            "tip" => pics.get_mut(&cur)?.tip = (n(1)?, n(2)?),
            row => {
                let p = pics.get_mut(&cur)?;
                if row.len() as i32 != p.w {
                    return None;
                }
                for ch in row.chars() {
                    p.px.push(if ch == '.' { [0; 4] } else { *colours.get(&ch)? });
                }
            }
        }
    }
    pics.values().all(|p| p.px.len() as i32 == p.w * p.h).then_some((pics, colours))
}

/// The seven things a line shows, back to front.
const PARTS: usize = 7;
const SHADOW: usize = 0;
const RIPPLES: usize = 1;
const SPLASH: usize = 2;
const STRING: usize = 3;
const FLOAT: usize = 4;
const ROD: usize = 5;
const CATCH: usize = 6;

#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Pic(String),
    /// The line from a rod's tip to the bobber: its run in pixels, across and down.
    Line(i32, i32),
}

/// One part this frame: what, where (pixels from the steed, facing right), mirrored.
#[derive(Clone, Debug, PartialEq)]
struct Put {
    part: usize,
    shape: Shape,
    at: (i32, i32),
    flip: bool,
}

/// What a line looks like `t` ms into its state. `hand` and `bob` are the hand and the bobber's
/// waterline in pixels from the steed's feet.
fn scene(v: &LineView, t: u64, hand: (i32, i32), bob: (i32, i32), tip: impl Fn(&str) -> (i32, i32)) -> Vec<Put> {
    const CAST: u64 = 400;
    const SPLASHED: u64 = 750;
    let mut out: Vec<Put> = Vec::new();
    let put = |out: &mut Vec<Put>, part: usize, n: String, at: (i32, i32)| out.push(Put { part, shape: Shape::Pic(n), at, flip: false });
    let thrown = matches!(v.state, 0 | 3);
    let rod = match v.state {
        0 | 3 if t < CAST => format!("rod_cast{}", t / 100),
        1 if t >= 700 => format!("rod_pull{}", 1 + ((t - 700) / 150).min(1)),
        1 => "rod_pull0".into(),
        2 if t < 400 => "rod_pull2".into(),
        _ => "rod_rest".into(),
    };
    let rod_tip = tip(&rod);
    put(&mut out, ROD, rod, hand);
    let end = (hand.0 + rod_tip.0, hand.1 + rod_tip.1);
    // The bobber flies out in steps of a fifteenth of a second.
    if thrown && (250..SPLASHED).contains(&t) {
        let k = ((t - 250) / 67) as f32 / 7.0;
        let from = (hand.0 + 19, hand.1 + 5);
        let x = from.0 as f32 + (bob.0 - from.0) as f32 * k;
        let y = from.1 as f32 + (bob.1 - from.1) as f32 * k * k + 14.0 * k * (1.0 - k);
        put(&mut out, FLOAT, "bobber1".into(), (x.round() as i32, y.round() as i32));
    }
    let splash_at = if thrown { SPLASHED } else { 0 };
    if (splash_at..splash_at + 300).contains(&t) {
        put(&mut out, SPLASH, format!("splash{}", (t - splash_at) / 100), bob);
    }
    if v.state == 1 || (thrown && t >= SPLASHED) {
        let dip = if v.state == 1 { 1 + (t / 125 % 2) as i32 } else { 0 };
        let b = (bob.0, bob.1 - dip);
        let top = (b.0, b.1 + 2);
        out.push(Put { part: STRING, shape: Shape::Line(top.0 - end.0, end.1 - top.1), at: (end.0, top.1), flip: false });
        put(&mut out, FLOAT, format!("bobber{}", t / 250 % 2), b);
        if v.fish > 0 {
            put(&mut out, RIPPLES, format!("ripple{}_{}", v.fish.min(3), t / 167 % 3), bob);
        }
        if v.row > 0 {
            // Round the bobber on whole pixels, or right under it when it bites.
            let (at, flip) = if v.state == 1 {
                ((bob.0 + 2, bob.1 - 5), false)
            } else {
                let a = ((t / 250) % 24) as f32 / 24.0 * std::f32::consts::TAU;
                ((bob.0 + (13.0 * a.cos()).round() as i32, bob.1 - 5 + (3.0 * a.sin()).round() as i32), a.sin() > 0.0)
            };
            out.push(Put { part: SHADOW, shape: Shape::Pic(format!("shadow{}_{}", v.row.min(3), t / 250 % 2)), at, flip });
        }
    }
    if v.state == 2 && v.catch > 0 {
        // Out of the water in five steps onto the stone edge of the bank (nothing stands there to
        // hide it), where a rare one pours.
        let bank = (hand.0 + 24, -9);
        let k = (t / 67).min(5) as f32 / 5.0;
        let x = bob.0 as f32 + (bank.0 - bob.0) as f32 * k;
        let y = bob.1 as f32 + (bank.1 - bob.1) as f32 * k + 100.0 * k * (1.0 - k);
        let n = match t.checked_sub(400) {
            Some(p) if v.catch >= 4 => format!("catch{}_{}", v.catch, p / 120 % 3),
            _ => format!("catch{}", v.catch),
        };
        put(&mut out, CATCH, n, (x.round() as i32, y.round() as i32));
    }
    out
}

/// The line hangs from the tip and runs out to the bobber: a stepped curve, one pixel wide, in a
/// box `w` wide and `h` high (rows from the top). `w` may be negative: the bobber lies behind.
fn hang(w: i32, h: i32, c: [u8; 4]) -> (i32, i32, Vec<[u8; 4]>) {
    let (bw, bh) = (w.abs() + 1, h.max(0) + 1);
    let mut px = vec![[0u8; 4]; (bw * bh) as usize];
    let (w1, h1) = ((bw - 1) as f32, (bh - 1) as f32);
    let (cx, cy) = (w1 * 0.2, h1 * 0.7);
    let mut last: Option<(i32, i32)> = None;
    for i in 0..=40 {
        let t = i as f32 / 40.0;
        let p = ((2.0 * t * (1.0 - t) * cx + t * t * w1).round() as i32, (2.0 * t * (1.0 - t) * cy + t * t * h1).round() as i32);
        let from = last.unwrap_or(p);
        let n = (p.0 - from.0).abs().max((p.1 - from.1).abs()).max(1);
        for k in 0..=n {
            let at = |a: i32, b: i32| (a as f32 + (b - a) as f32 * k as f32 / n as f32).round() as i32;
            let (x, y) = (at(from.0, p.0), at(from.1, p.1));
            let x = if w < 0 { bw - 1 - x } else { x };
            px[(y * bw + x) as usize] = c;
        }
        last = Some(p);
    }
    (bw, bh, px)
}

struct Part {
    go: usize,
    sr: usize,
    shown: Option<Put>,
}

/// One angler's drawings, on their steed.
struct Rig {
    steed: usize,
    hand: (i32, i32),
    bob: (i32, i32),
    rod_z: f32,
    parts: Vec<Part>,
    /// The state being drawn, and since when.
    state: (u32, u32),
    since: u64,
}

#[derive(Default)]
struct Drawn {
    pics: BTreeMap<String, Pic>,
    line: [u8; 4],
    sprites: BTreeMap<String, usize>,
    /// By run. The hand is the same on one steed, so there are a handful a steed.
    lines: BTreeMap<(i32, i32), usize>,
    rigs: BTreeMap<u32, Rig>,
    splash: Option<usize>,
    error: Option<String>,
}
static DRAWN: Mutex<Option<Drawn>> = Mutex::new(None);

/// The rider's hand from the seat, the cast's reach, and the waterline in world units.
const HAND: (i32, i32) = (8, 34);
const REACH: i32 = 34;
const WATER_Y: f32 = 0.0;
/// A coin that falls into the water is drawn at this depth by the game, in front of the bank.
const WATER_Z: f32 = -2.0;
pub(super) const PPU: f32 = 32.0;
/// A view older than this is a lost link, not a line.
pub const STALE_MS: u64 = 4000;

pub(super) unsafe fn handle(rt: &Runtime, o: Ptr) -> usize {
    (rt.api.il2cpp_gchandle_new)(o, false) as usize
}

pub(super) unsafe fn target(rt: &Runtime, h: usize) -> Ptr {
    (rt.api.il2cpp_gchandle_get_target)(h as _)
}

unsafe fn take_down(rt: &Runtime, r: Rig) {
    for p in r.parts {
        let go = target(rt, p.go);
        if crate::overlay::alive(rt, go) {
            crate::overlay::destroy(rt, go);
        }
        (rt.api.il2cpp_gchandle_free)(p.go as _);
        (rt.api.il2cpp_gchandle_free)(p.sr as _);
    }
}

/// A new campaign, a stand-down: no line stays on any screen.
pub unsafe fn clear(rt: &Runtime) {
    if let Some(d) = lock(&DRAWN).as_mut() {
        for (_, r) in std::mem::take(&mut d.rigs) {
            take_down(rt, r);
        }
    }
    STOWED.store(false, Ordering::Release);
    lock(&OWN_AT).clear();
}

unsafe fn raise(rt: &Runtime, steed: Ptr) -> Result<Rig, String> {
    let s = position(rt, steed).ok_or("no steed position")?;
    let seat = field_ptr(rt, steed, "riderAnchor").and_then(|a| position(rt, a)).ok_or("no rider anchor")?;
    let t = get_obj(rt, steed, "get_transform").ok_or("no steed transform")?;
    let mirrored = get::<[f32; 3]>(rt, t, "get_lossyScale").is_some_and(|v| v[0] < 0.0);
    let px = |v: f32| (v * PPU).round() as i32;
    let seat_x = px(seat[0] - s[0]) * if mirrored { -1 } else { 1 };
    let hand = (seat_x + HAND.0, px(seat[1] - s[1]) + HAND.1);
    let layer = get_obj(rt, steed, "get_gameObject").and_then(|g| get::<i32>(rt, g, "get_layer")).unwrap_or(0);
    let mut r = Rig { steed: steed as usize, hand, bob: (hand.0 + REACH, px(WATER_Y - s[1])), rod_z: -0.001, parts: vec![], state: (u32::MAX, 0), since: 0 };
    let anchor = field_ptr(rt, steed, "riderAnchor").and_then(|a| get_obj(rt, a, "get_gameObject")).ok_or("no rider anchor")?;
    for _ in 0..PARTS {
        let (go, sr) = crate::layer::new_child(rt, "kmp royal angler", t, layer)?;
        // The steed's lit material and the rider's sorting; its depth is the rod's.
        crate::layer::dress(rt, (0, 0), steed, anchor, go, sr, false);
        if let Some(p) = get_obj(rt, go, "get_transform").and_then(|t| get::<[f32; 3]>(rt, t, "get_localPosition")) {
            r.rod_z = p[2];
        }
        set_bool(rt, sr, "set_enabled", false);
        r.parts.push(Part { go: handle(rt, go), sr: handle(rt, sr), shown: None });
    }
    Ok(r)
}

/// Each part's depth from the steed: the rod just before the rider, the rest where the game's
/// coins meet the water. Later parts lie in front.
fn depth(part: usize, rod_z: f32, steed_z: f32) -> f32 {
    match part {
        ROD => rod_z,
        _ => WATER_Z - steed_z - 0.001 * part as f32,
    }
}

impl Drawn {
    /// The sprite of a shape and its left bottom corner from the shape's point.
    unsafe fn sprite(&mut self, rt: &Runtime, s: &Shape) -> Result<(Ptr, (i32, i32)), String> {
        let alive = |h: Option<&usize>| h.map(|h| target(rt, *h)).filter(|p| crate::overlay::alive(rt, *p));
        match s {
            Shape::Pic(n) => {
                let p = self.pics.get(n).ok_or_else(|| format!("no drawing {n}"))?;
                if let Some(sp) = alive(self.sprites.get(n)) {
                    return Ok((sp, p.at));
                }
                let sp = crate::overlay::sprite_from_pixels(rt, &format!("kmp_angler_{n}"), p.w, p.h, &p.px)?;
                self.sprites.insert(n.clone(), handle(rt, sp));
                Ok((sp, p.at))
            }
            Shape::Line(w, h) => {
                let at = ((*w).min(0), 0);
                if let Some(sp) = alive(self.lines.get(&(*w, *h))) {
                    return Ok((sp, at));
                }
                let (bw, bh, px) = hang(*w, *h, self.line);
                let sp = crate::overlay::sprite_from_pixels(rt, "kmp_angler_line", bw, bh, &px)?;
                self.lines.insert((*w, *h), handle(rt, sp));
                Ok((sp, at))
            }
        }
    }

    unsafe fn draw(&mut self, rt: &Runtime, r: &mut Rig, v: &LineView, now: u64) -> Result<(), String> {
        if r.state != (v.state, v.catch) {
            r.state = (v.state, v.catch);
            r.since = now;
        }
        let z = position(rt, r.steed as Ptr).map_or(0.0, |p| p[2]);
        let puts = scene(v, now - r.since, r.hand, r.bob, |n| self.pics.get(n).map_or((0, 0), |p| p.tip));
        for part in 0..PARTS {
            let want = puts.iter().find(|p| p.part == part);
            if r.parts[part].shown.as_ref() == want {
                continue;
            }
            let (go, sr) = (target(rt, r.parts[part].go), target(rt, r.parts[part].sr));
            if let Some(p) = want {
                let (sp, at) = self.sprite(rt, &p.shape)?;
                let _ = invoke_inst(rt, sr, "set_sprite", &mut [sp]);
                set_bool(rt, sr, "set_flipX", p.flip);
                // A mirrored sprite turns about its left edge.
                let x = p.at.0 + if p.flip { -at.0 } else { at.0 };
                let mut l = [x as f32 / PPU, (p.at.1 + at.1) as f32 / PPU, depth(part, r.rod_z, z)];
                if let Some(t) = get_obj(rt, go, "get_transform") {
                    let _ = invoke_inst(rt, t, "set_localPosition", &mut [l.as_mut_ptr() as *mut c_void]);
                }
            }
            set_bool(rt, sr, "set_enabled", want.is_some());
            r.parts[part].shown = want.cloned();
        }
        Ok(())
    }
}

/// Draws the lines of the host's view (`age` ms old) on this screen.
pub unsafe fn show(rt: &Runtime, lines: &[LineView], age: u64, me: usize) {
    let now = tick_ms();
    let want: Vec<&LineView> = lines.iter().filter(|v| age < STALE_MS && !(v.slot as usize == me && STOWED.load(Ordering::Acquire))).collect();
    let mut g = lock(&DRAWN);
    if want.is_empty() && g.as_ref().is_none_or(|d| d.rigs.is_empty()) {
        return;
    }
    let d = g.get_or_insert_with(Drawn::default);
    if d.pics.is_empty() {
        let Some((pics, colours)) = sheet(ART) else { return };
        d.pics = pics;
        d.line = colours.get(&LINE).copied().unwrap_or_default();
    }
    let seen = crate::players::players().seen(rt);
    let mut rigs = std::mem::take(&mut d.rigs);
    for v in want {
        let steed = seen.iter().find(|p| p.slot as u32 == v.slot).and_then(|p| field_ptr(rt, p.monarch as Ptr, "_steed")).filter(|s| crate::overlay::alive(rt, *s));
        let Some(steed) = steed else { continue };
        let old = match rigs.remove(&v.slot) {
            Some(r) if r.steed == steed as usize && r.parts.iter().all(|p| crate::overlay::alive(rt, target(rt, p.go))) => Some(r),
            Some(r) => {
                take_down(rt, r);
                None
            }
            None => None,
        };
        let mut r = match old.map_or_else(|| raise(rt, steed), Ok) {
            Ok(r) => r,
            Err(e) => {
                note_error(d, e);
                continue;
            }
        };
        let was = r.state.0;
        if let Err(e) = d.draw(rt, &mut r, v, now) {
            note_error(d, e);
        }
        // The game's own splash, when something goes into the water or comes out of it.
        if was != v.state && matches!(v.state, 0 | 2 | 3) {
            splash(rt, d, steed);
        }
        d.rigs.insert(v.slot, r);
    }
    for (_, r) in rigs {
        take_down(rt, r);
    }
}

fn note_error(d: &mut Drawn, e: String) {
    if d.error.as_deref() != Some(e.as_str()) {
        warn!("coinfall: Royal Angler cannot be drawn: {e}");
        d.error = Some(e);
    }
}

unsafe fn splash(rt: &Runtime, d: &mut Drawn, steed: Ptr) {
    let known = d.splash.map(|h| target(rt, h)).filter(|s| crate::overlay::alive(rt, *s));
    let sound = known.or_else(|| {
        // Every coin carries it, the prefabs too.
        let s = crate::debug::find_all(rt, "", "DroppableCurrency", 64).into_iter().find_map(|c| field_ptr(rt, c, "splashSound"));
        d.splash = s.map(|s| handle(rt, s));
        s
    });
    if let (Some(s), Some(at)) = (sound, position(rt, steed)) {
        super::ragged::play(rt, s, at);
    }
}

// ------------------------------------------------------------------ ctl

/// `fish {slot?, row?, missing?, u?}`: test only, on the host.
pub fn cmd(c: &mut Camp, w: &mut Water, req: &Json, seat: usize) -> Json {
    if let Some(n) = req.num("missing") {
        let k = key("shoal", c, seat);
        set(c, k, (n.max(0.0) as u32).min(rules::SHOAL));
    }
    if let Some(n) = req.num("row") {
        let clock = w.clock;
        w.rows.entry(seat).or_default().force((n.max(0.0) as u32).min(1000), clock);
    }
    if let Some(u) = req.num("u") {
        w.forced.insert(seat, u.clamp(0.0, 1.0));
    }
    state(Some(c), w)
}

/// For ctl: every line, and the water of everyone seated.
pub fn state(c: Option<&Camp>, w: &Water) -> Json {
    let lines = w.lines.iter().map(|(s, l)| Json::obj().with("slot", *s as u32).with("phase", format!("{:?}", l.line.phase)).with("x", l.line.x).with("left_ms", l.line.until.saturating_sub(w.clock) as u32).with("look", l.line.look));
    let mut j = Json::obj().with("clock", w.clock as f64).with("lines", Json::Arr(lines.collect())).with("pulls", w.pulls).with("coins", w.coins).with("last", w.last_catch.clone());
    if let Some(c) = c {
        let seats = c.reign.present().into_iter().map(|s| {
            Json::obj()
                .with("slot", s as u32)
                .with("holds", seals(c, s))
                .with("fish", rules::SHOAL - missing(c, s))
                .with("pulls", count(c, &key("pulls", c, s)))
                .with("row", w.rows.get(&s).map_or(0, |r| r.at(w.clock)))
                .with("standing", w.standing(s, tick_ms()))
                .with("company", w.company(c, s))
                .with("next", format!("{:.4}", w.forced.get(&s).copied().unwrap_or(luck(c, s).0)))
        });
        j.set("seats", Json::Arr(seats.collect()));
    }
    j
}

/// What this screen draws, for ctl.
pub fn drawn() -> Json {
    let g = lock(&DRAWN);
    let Some(d) = g.as_ref() else { return Json::Null };
    let rig = |r: &Rig| {
        let on = r.parts.iter().filter_map(|p| p.shown.as_ref()).map(|p| Json::from(format!("{:?} at {:?}", p.shape, p.at))).collect();
        Json::obj().with("state", r.state.0).with("hand", format!("{:?}", r.hand)).with("bobber", format!("{:?}", r.bob)).with("parts", Json::Arr(on))
    };
    Json::obj().with("slots", Json::Obj(d.rigs.iter().map(|(s, r)| (s.to_string(), rig(r))).collect())).with("splash_sound", d.splash.is_some()).with("error", d.error.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(v: &[(u16, usize, &str)]) -> Vec<(u16, usize, String)> {
        v.iter().map(|(p, s, n)| (*p, *s, n.to_string())).collect()
    }
    fn camp(roster: &[(u16, usize, &str)]) -> Camp {
        let mut c = super::super::new_camp("kfish", 1);
        c.sync_seats(&at(roster));
        c
    }
    fn hold(c: &mut Camp, seat: usize) {
        let ix = c.reign.index_of("royal_angler").unwrap();
        c.reign.grant(kmp_coinfall::engine::Owner::Player(seat), ix).unwrap();
    }

    #[test]
    fn a_nudge_of_the_stick_right_after_the_press_is_ignored() {
        let off = |held, since| rules::rides_off(held, 1, false, since, false);
        assert!(!off(390, 390), "the click of L3 pushed the stick");
        assert!(off(150, 400) && off(400, 400), "still pushed after the grace: riding off");
        assert!(!off(149, 5000));
        assert!(rules::rides_off(10, -1, true, 5000, false), "a gallop at once");
        assert!(!rules::rides_off(0, 0, true, 5000, false), "the sprint key alone (it also closes a draft) is no riding off");
        assert!(!rules::rides_off(9000, 1, true, 9000, true), "a draft has the keys");
    }

    /// Riding off, then casting again before the host's view without the line came: the view never
    /// shows a moment without one, so the press itself must forget the old rod.
    #[test]
    fn a_press_after_riding_off_shows_and_minds_the_new_line() {
        STOWED.store(true, Ordering::Release);
        pressed(true, true);
        assert!(!STOWED.load(Ordering::Acquire));
    }

    #[test]
    fn fish_and_pulls_go_by_name_not_by_seat() {
        let mut c = camp(&[(2, 1, "ann"), (3, 2, "bo")]);
        for _ in 0..3 {
            book_pull(&mut c, 1);
        }
        book_pull(&mut c, ME);
        let next = luck(&c, 1);
        assert_eq!((missing(&c, 1), missing(&c, 2), missing(&c, ME)), (3, 0, 1));
        // Cy takes Ann's seat: full water, his own luck.
        c.sync_seats(&at(&[(4, 1, "cy"), (3, 2, "bo")]));
        assert_eq!(missing(&c, 1), 0);
        assert_ne!(luck(&c, 1), next);
        // Ann is back at another seat: the same water, the same next pull.
        c.sync_seats(&at(&[(4, 1, "cy"), (3, 2, "bo"), (5, 3, "ann")]));
        assert_eq!((missing(&c, 3), luck(&c, 3)), (3, next));
        // A nameless player's water stays with the seat: leaving does not refill it.
        let mut c = camp(&[(2, 1, "kmp")]);
        book_pull(&mut c, 1);
        c.sync_seats(&[]);
        c.sync_seats(&at(&[(9, 1, "")]));
        assert_eq!(missing(&c, 1), 1);
    }

    #[test]
    fn dawns_fill_the_water_of_everyone_also_who_is_away() {
        let mut c = camp(&[(2, 1, "ann")]);
        hold(&mut c, 1);
        for _ in 0..9 {
            book_pull(&mut c, 1);
        }
        book_pull(&mut c, ME);
        assert_eq!(missing(&c, 1), rules::SHOAL);
        dawn(&mut c, 1);
        assert_eq!((missing(&c, 1), missing(&c, ME)), (6, 0));
        // A second present holder: two a dawn each. One on the bench counts for nothing.
        hold(&mut c, ME);
        dawn(&mut c, 1);
        assert_eq!(missing(&c, 1), 4);
        c.sync_seats(&[]);
        dawn(&mut c, 1);
        c.sync_seats(&at(&[(2, 1, "ann")]));
        assert_eq!((missing(&c, 1), count(&c, "pulls@=ann")), (1, 9), "the pull count is for good");
    }

    /// The pull as the host runs it: three ordinary ones, the row, the fish and the next cast.
    #[test]
    fn a_pull_books_one_fish_one_number_and_the_row() {
        let mut c = camp(&[]);
        hold(&mut c, ME);
        let mut w = Water { clock: 10_000, ..Water::default() };
        for n in 0..3 {
            w.throw(&c, ME, 5.0, 1);
            assert_eq!(w.views(&c)[0].catch, 0);
            w.forced.insert(ME, 0.99);
            w.clock += 9000;
            assert_eq!(w.pull(&mut c, ME, 1), Catch::Coin);
            assert_eq!(w.views(&c)[0], LineView { slot: 0, state: 2, left: 1000, catch: 1 + n, fish: rules::rings(n + 1), row: [0, 1, 2][n as usize] });
            w.clock += 1000;
        }
        // Put away in mid-cast: no fish, no number, the row waits five seconds.
        w.throw(&c, ME, 5.0, 1);
        let before = c.caps.clone();
        assert!(w.put_away(ME, true));
        assert_eq!((w.rows[&ME].at(w.clock + 5000), w.rows[&ME].at(w.clock + 5001)), (3, 0));
        assert_eq!(c.caps, before);
        // The fourth pull in a row may be a pike; Greed takes the row with the line.
        w.throw(&c, ME, 5.0, 1);
        w.forced.insert(ME, 0.06);
        assert_eq!(w.pull(&mut c, ME, 1), Catch::Pike);
        w.put_away(ME, false);
        w.throw(&c, ME, 5.0, 1);
        w.forced.insert(ME, 0.0);
        assert_eq!(w.pull(&mut c, ME, 1), Catch::Coin, "row 0 again: the purse is shut");
    }

    #[test]
    fn standing_still_needs_a_moment() {
        let mut v = VecDeque::new();
        for i in 0..4 {
            remember(&mut v, 3.0, i * 250);
        }
        assert!(still(&v, 750, STILL_MS) && still(&v, 750, STILL_HOST_MS));
        remember(&mut v, 4.0, 1000);
        assert!(!still(&v, 1000, STILL_HOST_MS));
        for i in 5..9 {
            remember(&mut v, 4.0, i * 250);
        }
        assert!(still(&v, 2000, STILL_HOST_MS));
        let mut fresh = VecDeque::new();
        remember(&mut fresh, 1.0, 5000);
        remember(&mut fresh, 1.0, 5250);
        assert!(!still(&fresh, 5250, STILL_HOST_MS), "just came");
    }

    /// Every drawing a line can ask for is in the sheet, at every moment of every state.
    #[test]
    fn every_moment_of_a_line_has_its_drawing() {
        let (pics, colours) = sheet(ART).expect("sheet");
        let line = colours[&LINE];
        for state in 0..=3 {
            for (catch, n) in (0..=rules::LOOKS).flat_map(|c| (0..4).map(move |n| (c, n))) {
                for t in (0..12_000).step_by(37) {
                    let v = LineView { slot: 0, state, left: 0, catch, fish: n, row: n };
                    for p in scene(&v, t, (8, 31), (42, -28), |n| pics[n].tip) {
                        match p.shape {
                            Shape::Pic(n) => assert!(pics.contains_key(&n), "{n}"),
                            Shape::Line(w, h) => {
                                let (bw, bh, px) = hang(w, h, line);
                                assert!(h > 0 && px.len() as i32 == bw * bh && px.iter().any(|c| c[3] > 0));
                            }
                        }
                    }
                }
            }
        }
    }
}
