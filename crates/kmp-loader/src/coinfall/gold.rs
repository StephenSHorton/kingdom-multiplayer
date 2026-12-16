//! The world marker (docs/design/COINFALL-GOLD-CARDS.md §4) and the cards that stand in the world
//! (§3; numbers and rules in `kmp_coinfall::gold`).
//!
//! - **Host:** keeps every mark. [`sweep`] (with the crew's, four times a second) places and opens
//!   Torn Map's. No client message names a mark or a coin.
//! - **Who sees what:** [`views_for`] is the only way out of the host's list: for `MARK`, for the
//!   host's own screen and for what a client can read with ctl. A mark somebody must stand on is
//!   not in their list, so neither the wire nor the other machine holds the secret.
//! - **Saves:** like the Ragged Riders. The game writes purses and islands at its own moments, the
//!   sidecar at others; [`saving`] copies the marks inside the game's save, and only that copy is
//!   written (`Camp::marks`) or read back. So what a mark paid is in the save or still in the mark.
//! - **Every screen:** [`show`] draws its list as sprites of ours in the world
//!   (`tools/art/gold_cards.py`), with the steed's lit material: the biome's light comes for free.

use super::fishing::{handle, sheet, target, Pic, PPU};
use super::{economy, game, net, Camp, ME};
use crate::content::{field_ptr, get_obj};
use crate::coop::{invoke_inst, lock, singleton};
use crate::debug::{local_monarch, position};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::layer::{get, set_bool};
use crate::win::tick_ms;
use kmp_coinfall::card::CrewKind;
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
    /// The day it is for (a map's).
    pub day: u32,
}

#[derive(Default)]
struct State {
    /// The campaign and reign whose marks these are; None on a client and outside a campaign.
    key: Option<(String, i32)>,
    marks: Vec<Mark>,
    hold: Hold,
    present: Vec<usize>,
    next_place: u64,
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
    with(|s| *s = State { key: Some(k), marks, ..State::default() });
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
    });
}

/// What one seat may know of the marks on this land.
fn views_for(marks: &[Mark], land: i32, present: &[usize], seat: usize) -> Vec<MarkView> {
    marks
        .iter()
        .filter(|m| m.land == land && (m.kind != Kind::Cross || rules::sees(present, seat, m.stage as usize)))
        // Which of the two it is, is nobody's business.
        .map(|m| MarkView { id: m.id, kind: m.kind, x: m.x, stage: if m.kind.of_a_map() { 0 } else { m.stage } })
        .take(rules::MAX_MARKS)
        .collect()
}

fn add(s: &mut State, kind: Kind, land: i32, x: f32, stage: u32, day: u32) {
    let id = s.marks.iter().map(|m| m.id).max().unwrap_or(0) + 1;
    s.marks.push(Mark { id, kind, land, x, stage, day });
}

fn lay_map(s: &mut State, spot: rules::Spot, land: i32, day: u32) {
    s.marks.retain(|m| !m.kind.of_a_map());
    s.hold = Hold::default();
    add(s, Kind::Flag, land, spot.flag, 0, day);
    for (k, x) in spot.marks.into_iter().enumerate() {
        add(s, Kind::Cross, land, x, k as u32, day);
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
    torn_map(rt, c, at, &present, &f, now);
    say(c, f.land, &present, now);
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

/// Everyone hears their own list: on a change, when they come, and now and then.
fn say(c: &Camp, land: i32, present: &[usize], now: u64) {
    let due: Vec<(usize, u16, Vec<MarkView>)> = with(|s| {
        s.view = views_for(&s.marks, land, present, ME);
        s.view_at = now;
        let mut due = Vec::new();
        for (seat, st) in &c.seats {
            let v = views_for(&s.marks, land, present, *seat);
            let told = match s.told.get(seat) {
                Some((was, at)) => *was == v && (v.is_empty() || now.saturating_sub(*at) < SAY_AGAIN_MS),
                None => v.is_empty(),
            };
            if !told {
                due.push((*seat, st.peer, v));
            }
        }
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
fn picture(kind: Kind, _stage: u32, t: u64) -> String {
    match kind {
        Kind::Flag => format!("flag{}", [0, 1, 2, 1][(t / 200 % 4) as usize]),
        Kind::Cross => "cross".into(),
        Kind::Pit if t < 500 => format!("dig{}", t / 100),
        Kind::Pit => "pit".into(),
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
}

#[derive(Default)]
struct Drawn {
    pics: BTreeMap<String, Pic>,
    sprites: BTreeMap<String, usize>,
    things: BTreeMap<u32, Thing>,
    error: Option<String>,
}
static DRAWN: Mutex<Option<Drawn>> = Mutex::new(None);

/// How far behind the steeds (which stand at one depth) our things stand.
const BEHIND: f32 = 0.02;

unsafe fn take_down(rt: &Runtime, o: Thing) {
    let go = target(rt, o.go);
    if crate::overlay::alive(rt, go) {
        crate::overlay::destroy(rt, go);
    }
    for h in [o.go, o.sr] {
        (rt.api.il2cpp_gchandle_free)(h as _);
    }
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
    Ok(Thing { go: handle(rt, go), sr: handle(rt, sr), look: (v.kind, v.stage), since: now, shown: None, ground: [at[1], at[2] + BEHIND] })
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
        let want = (picture(v.kind, v.stage, now - o.since), v.x);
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
/// (default: 10 u right of this monarch), `none` takes every mark away.
pub unsafe fn cmd(rt: &Runtime, f: &game::Facts, req: &Json) -> Result<Json, String> {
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
        Some("none") => with(|s| s.marks.clear()),
        Some(k) => return Err(format!("no mark kind {k} (map, none)")),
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
            .with("marks", Json::Arr(s.marks.iter().map(|m| Json::obj().with("id", m.id).with("kind", m.kind.name()).with("land", m.land).with("x", m.x).with("stage", m.stage).with("day", m.day)).collect()))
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
        let (host, client) = (views_for(&s.marks, 2, &[0, 1], ME), views_for(&s.marks, 2, &[0, 1], 1));
        assert_eq!((shown(&host), shown(&client)), (vec![58.0], vec![61.0]));
        assert!([&host, &client].iter().all(|v| v.len() == 2 && v[0].kind == Kind::Flag && v.iter().all(|m| m.stage == 0)));
        assert_eq!(shown(&views_for(&s.marks, 2, &[0], ME)), vec![58.0], "alone: one, in the open");
        assert!(views_for(&s.marks, 3, &[0, 1], ME).is_empty(), "another land's");
        // Dug up: two pits for everyone, nothing left to stand on.
        assert_eq!(dig(&mut s, 2, [10, 10]), vec![(58.0, 10), (61.0, 10)]);
        assert_eq!(crosses(&s.marks, 2), None);
        assert_eq!(views_for(&s.marks, 2, &[0, 1], 1).iter().filter(|m| m.kind == Kind::Pit).count(), 2);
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
