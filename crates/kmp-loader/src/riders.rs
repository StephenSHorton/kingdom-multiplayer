//! The loading screen's riders. The game draws one rider per player, for two players; the host
//! shows that screen while somebody joins, the joiner until it is in. With more players this adds
//! a rider for each of the others: a clone of the game's own second rider object, dressed through
//! the game's own `LoaderPlayer.SetAppearance` and faded together with it. Nothing is drawn here:
//! sprites, animation and colours are the game's, positions are whole sprite pixels.
//!
//! Main thread only, except [`on_roster`].

use crate::coop::{self, field_addr, invoke_inst, lock, player};
use crate::il2cpp::{Ptr, Runtime};
use crate::nplayer as np;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

/// `CampaignSaveData.PlayerAppearance`: model at +0, backup model at +4, ruler item at +0x14.
const APPEARANCE_LEN: usize = 0x58;
/// Sprite pixels between the game's two riders (measured on a screenshot of the game's screen).
const GAP_PX: f32 = 64.0;

/// One other player as the loading screen shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub slot: u8,
    pub model: i32,
    pub steed: i32,
}

/// Client: the session's players besides the host, as the host last sent them.
static ROSTER: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static DIRTY: AtomicBool = AtomicBool::new(false);
/// The `riders` mod is on (its hooks are in). Off: rosters are accepted and ignored, the host
/// sends an empty one, and the loading screen stays the game's own two riders.
static ON: AtomicBool = AtomicBool::new(false);
/// The extra riders that exist: (slot, LoaderPlayer, GC handle).
static EXTRAS: Mutex<Vec<(u8, usize, usize)>> = Mutex::new(Vec::new());
/// What the game last put on its second rider: appearance, steed type, steed override.
static DRESS: Mutex<Option<([u8; APPEARANCE_LEN], i32, usize)>> = Mutex::new(None);
/// The game's own positions: (second rider, its LoaderPlayer.localPosition, first rider's y).
static HOME: Mutex<Option<(usize, [f32; 3], f32)>> = Mutex::new(None);

// ------------------------------------------------------------------ roster

/// `[op][n]` then n times `[slot][model i32][steed type i32]`.
pub fn roster_msg(list: &[Entry]) -> Vec<u8> {
    let mut v = vec![np::OP_ROSTER, list.len() as u8];
    for e in list {
        v.push(e.slot);
        v.extend_from_slice(&e.model.to_le_bytes());
        v.extend_from_slice(&e.steed.to_le_bytes());
    }
    v
}

fn parse_roster(b: &[u8]) -> Option<Vec<Entry>> {
    let n = *b.get(1)? as usize;
    let body = b.get(2..2 + n * 9)?;
    Some(
        body.chunks_exact(9)
            .map(|c| Entry {
                slot: c[0],
                model: i32::from_le_bytes([c[1], c[2], c[3], c[4]]),
                steed: i32::from_le_bytes([c[5], c[6], c[7], c[8]]),
            })
            .filter(|e| (1..=np::MAX_SLOT).contains(&e.slot))
            .collect(),
    )
}

/// Client, network thread: the host's roster.
pub(crate) fn on_roster(b: &[u8]) -> bool {
    let Some(r) = parse_roster(b) else { return false };
    if !ON.load(Ordering::Acquire) {
        return true;
    }
    *lock(&ROSTER) = r;
    DIRTY.store(true, Ordering::Release);
    true
}

pub(crate) fn session_ended() {
    lock(&ROSTER).clear();
}

/// Host: every admitted player (slot >= 1). A player that has not picked a skin yet gets one of
/// the four basic monarchs, so that nobody looks like a copy of somebody else.
pub(crate) unsafe fn host_roster(rt: &Runtime) -> Vec<Entry> {
    if !ON.load(Ordering::Acquire) {
        return Vec::new();
    }
    let mut slots = np::admitted_slots();
    slots.sort_unstable();
    let known: Vec<(u8, Option<i32>, i32)> = slots
        .into_iter()
        .map(|s| {
            let p = if s == 1 { player(rt, true) } else { np::pk_of(s) };
            let steed = p
                .and_then(|p| rt.get_field::<Ptr>(p, "_steed"))
                .filter(|s| !s.is_null())
                .and_then(|s| rt.get_field::<i32>(s, "steedType"))
                .unwrap_or(-1);
            (s, np::skin_of(rt, s).filter(|m| *m > 0), steed)
        })
        .collect();
    let host = player(rt, false).and_then(|p| np::model_of(rt, p)).unwrap_or(0);
    fill_models(host, &known)
}

fn fill_models(host: i32, known: &[(u8, Option<i32>, i32)]) -> Vec<Entry> {
    let mut used: Vec<i32> = known.iter().filter_map(|k| k.1).chain([host]).collect();
    known
        .iter()
        .map(|&(slot, m, steed)| {
            let model = m.unwrap_or_else(|| {
                let pick = (1..=4).find(|x| !used.contains(x)).unwrap_or(1 + (slot as i32 % 4));
                used.push(pick);
                pick
            });
            Entry { slot, model, steed }
        })
        .collect()
}

/// The players the game's two riders do not show: on the host everyone past the real P2, on a
/// client everyone but the host and itself.
unsafe fn others(rt: &Runtime) -> Vec<Entry> {
    if !coop::session_active() {
        return vec![];
    }
    if coop::CLIENT.load(Ordering::Acquire) {
        let Some(me) = np::client_slot() else { return vec![] };
        return lock(&ROSTER).iter().copied().filter(|e| e.slot != me).collect();
    }
    host_roster(rt).into_iter().filter(|e| e.slot >= 2).collect()
}

// ------------------------------------------------------------------ layout

/// Sprite-pixel offsets from the centre of the game's pair, for `n` riders (the game's two
/// first). Three fit in one row at the game's own spacing; more take two rows, closer together
/// when a row holds more than three.
fn layout(n: usize) -> Vec<(f32, f32)> {
    let rows: Vec<usize> = if n <= 3 { vec![n] } else { vec![n.div_ceil(2), n / 2] };
    let mut out = Vec::with_capacity(n);
    for (i, &c) in rows.iter().enumerate() {
        let gap = if c <= 3 { GAP_PX as i32 } else { (160 / (c as i32 - 1)) & !1 };
        let y = match (rows.len(), i) {
            (1, _) => 0,
            (_, 0) => 22,
            _ => -22,
        };
        for k in 0..c as i32 {
            out.push(((k * gap - (c as i32 - 1) * gap / 2) as f32, y as f32));
        }
    }
    out
}

unsafe fn local_pos(rt: &Runtime, c: Ptr) -> Option<[f32; 3]> {
    let t = invoke_inst(rt, c, "get_transform", &mut []).ok()?;
    rt.unbox::<[f32; 3]>(invoke_inst(rt, t, "get_localPosition", &mut []).ok()?)
}

unsafe fn set_local_pos(rt: &Runtime, c: Ptr, mut v: [f32; 3]) {
    if let Ok(t) = invoke_inst(rt, c, "get_transform", &mut []) {
        let _ = invoke_inst(rt, t, "set_localPosition", &mut [v.as_mut_ptr() as *mut c_void]);
    }
}

unsafe fn place(rt: &Runtime, p2: Ptr) {
    let Some(loader) = coop::singleton(rt, "Loader") else { return };
    let Some(p1) = rt.get_field::<Ptr>(loader, "loaderPlayerP1").filter(|p| !p.is_null()) else { return };
    let (Some(x1), Some(a), Some(b)) = (rt.get_field::<f32>(loader, "P1CoopXPos"), local_pos(rt, p1), local_pos(rt, p2)) else { return };
    let extras: Vec<Ptr> = lock(&EXTRAS).iter().map(|e| e.1 as Ptr).collect();
    let home = *lock(&HOME);
    let (p2_home, y1) = match home {
        Some((o, h, y)) if o == p2 as usize => (h, y),
        _ => {
            if extras.is_empty() {
                return; // never moved anything
            }
            *lock(&HOME) = Some((p2 as usize, b, a[1]));
            info!("riders: game layout: first x {x1} (now {a:?}), second {b:?}");
            (b, a[1])
        }
    };
    let px = (p2_home[0] - x1) / GAP_PX;
    let mid = (p2_home[0] + x1) / 2.0;
    let spots = layout(2 + extras.len());
    // The game's second rider stands left of the first: x runs the other way, y does not.
    let at = |i: usize, y: f32, z: f32| [mid + spots[i].0 * px, y + spots[i].1 * px.abs(), z];
    set_local_pos(rt, p1, at(0, y1, a[2]));
    set_local_pos(rt, p2, at(1, p2_home[1], p2_home[2]));
    for (i, e) in extras.iter().enumerate() {
        set_local_pos(rt, *e, at(2 + i, p2_home[1], p2_home[2]));
    }
}

// ------------------------------------------------------------------ the extra riders

unsafe fn destroy(rt: &Runtime, obj: Ptr, now: bool) {
    let name = if now { "DestroyImmediate" } else { "Destroy" };
    if let Some(m) = np::unity_class(rt, "Object").and_then(|k| rt.method(k, name, 1)) {
        if let Err(e) = rt.invoke(m, std::ptr::null_mut(), &mut [obj]) {
            warn!("riders: {name} failed: {e}");
        }
    }
}

/// A Unity object whose native side is gone has a null `m_CachedPtr`.
unsafe fn alive(rt: &Runtime, obj: Ptr) -> bool {
    field_addr(rt, obj, "m_CachedPtr").is_some_and(|a| *(a as *const usize) != 0)
}

unsafe fn clone_rider(rt: &Runtime, p2: Ptr, slot: u8) -> Result<Ptr, String> {
    let go2 = invoke_inst(rt, p2, "get_gameObject", &mut [])?;
    let t2 = invoke_inst(rt, p2, "get_transform", &mut [])?;
    let parent = invoke_inst(rt, t2, "get_parent", &mut [])?;
    let go = np::instantiate(rt, go2)?;
    let r = (|| {
        let nm = rt.new_string(&format!("LoaderPlayer {} (kmp)", slot + 1));
        let _ = invoke_inst(rt, go, "set_name", &mut [nm]);
        // The clone brings the horse the second rider was on; its own comes from SetAppearance.
        for st in np::components_in_children(rt, go, "Steed") {
            if let Ok(g) = invoke_inst(rt, st, "get_gameObject", &mut []) {
                destroy(rt, g, true);
            }
        }
        let mut on: u8 = 1; // Awake makes the rider's fade routine
        invoke_inst(rt, go, "SetActive", &mut [&mut on as *mut u8 as *mut c_void])?;
        let t = invoke_inst(rt, go, "get_transform", &mut [])?;
        let mut keep_world: u8 = 0;
        invoke_inst(rt, t, "SetParent", &mut [parent, &mut keep_world as *mut u8 as *mut c_void])?;
        np::component(rt, go, coop::ACS, "", "LoaderPlayer", false)
    })();
    if r.is_err() {
        destroy(rt, go, false);
    }
    r
}

fn set_model(app: &mut [u8; APPEARANCE_LEN], model: i32) {
    app[0..4].copy_from_slice(&model.to_le_bytes());
    app[4..8].copy_from_slice(&model.to_le_bytes());
}

/// Client: the model the host lists for this player.
fn own_model() -> Option<i32> {
    if !coop::CLIENT.load(Ordering::Acquire) {
        return None;
    }
    let me = np::client_slot()?;
    lock(&ROSTER).iter().find(|e| e.slot == me).map(|e| e.model).filter(|m| *m > 0)
}

unsafe fn dress(rt: &Runtime, p: Ptr, e: &Entry) {
    let Some((mut app, steed2, over)) = *lock(&DRESS) else { return };
    set_model(&mut app, e.model);
    app[0x14..0x18].copy_from_slice(&0i32.to_le_bytes());
    let mut steed = if e.steed > 0 { e.steed } else { steed2 };
    let args = &mut [app.as_mut_ptr() as *mut c_void, &mut steed as *mut i32 as *mut c_void, over as *mut c_void];
    if let Err(x) = invoke_inst(rt, p, "SetAppearance", args) {
        warn!("riders: player {} not dressed ({e:?}): {x}", e.slot + 1);
    }
}

/// Makes the extra riders match the session and places everyone.
unsafe fn sync(rt: &Runtime, p2: Ptr) {
    if lock(&DRESS).is_none() {
        return;
    }
    let want = others(rt);
    let old: Vec<(u8, usize, usize)> = std::mem::take(&mut *lock(&EXTRAS));
    for (slot, p, h) in old {
        if alive(rt, p as Ptr) && want.iter().any(|e| e.slot == slot) {
            lock(&EXTRAS).push((slot, p, h));
            continue;
        }
        if alive(rt, p as Ptr) {
            if let Ok(g) = invoke_inst(rt, p as Ptr, "get_gameObject", &mut []) {
                destroy(rt, g, false);
            }
        }
        (rt.api.il2cpp_gchandle_free)(h);
    }
    for e in &want {
        if lock(&EXTRAS).iter().any(|x| x.0 == e.slot) {
            continue;
        }
        match clone_rider(rt, p2, e.slot) {
            Ok(p) => {
                let h = (rt.api.il2cpp_gchandle_new)(p, false);
                let mut x = lock(&EXTRAS);
                x.push((e.slot, p as usize, h));
                x.sort_unstable_by_key(|x| x.0);
                info!("riders: loading screen rider for player {} ({e:?})", e.slot + 1);
            }
            Err(x) => warn!("riders: no rider for player {}: {x}", e.slot + 1),
        }
    }
    for e in &want {
        let p = lock(&EXTRAS).iter().find(|x| x.0 == e.slot).map(|x| x.1 as Ptr);
        if let Some(p) = p {
            dress(rt, p, e);
        }
    }
    place(rt, p2);
}

unsafe fn each(rt: &Runtime, method: &str) {
    let v: Vec<usize> = lock(&EXTRAS).iter().map(|e| e.1).collect();
    for p in v {
        if alive(rt, p as Ptr) {
            if let Err(e) = invoke_inst(rt, p as Ptr, method, &mut []) {
                warn!("riders: {method}: {e}");
            }
        }
    }
}

/// Client tick: the roster arrived while the loading screen was already up.
pub(crate) unsafe fn tick(rt: &Runtime) {
    if !DIRTY.swap(false, Ordering::AcqRel) {
        return;
    }
    let Some(loader) = coop::singleton(rt, "Loader") else { return };
    if invoke_inst(rt, loader, "get_isActive", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)) != Some(1) {
        return;
    }
    let Some(p2) = rt.get_field::<Ptr>(loader, "loaderPlayerP2").filter(|p| !p.is_null()) else { return };
    if coop::get_bool(rt, p2, "_hidden") == Some(false) && rt.get_field::<Ptr>(p2, "_steed").is_some_and(|s| !s.is_null()) {
        // Dress the second rider again: the hook gives it this player's own look and makes the
        // others.
        let Some((mut app, mut steed, over)) = *lock(&DRESS) else { return };
        let args = &mut [app.as_mut_ptr() as *mut c_void, &mut steed as *mut i32 as *mut c_void, over as *mut c_void];
        let _ = invoke_inst(rt, p2, "SetAppearance", args);
        let _ = invoke_inst(rt, p2, "FadeIn", &mut []);
    }
}

// ------------------------------------------------------------------ hooks

macro_rules! tramp {
    ($slot:ident, $ty:ty) => {
        std::mem::transmute::<usize, $ty>($slot.load(Ordering::Acquire))
    };
}

static T_DRESS: AtomicUsize = AtomicUsize::new(0);
static T_IN: AtomicUsize = AtomicUsize::new(0);
static T_GALLOP: AtomicUsize = AtomicUsize::new(0);
static T_OUT: AtomicUsize = AtomicUsize::new(0);
static T_HIDE: AtomicUsize = AtomicUsize::new(0);
static T_CLEAN: AtomicUsize = AtomicUsize::new(0);

type VoidFn = unsafe extern "C-unwind" fn(Ptr, *const c_void);
/// `SetAppearance(PlayerAppearance (by pointer), SteedType, Steed)`.
type DressFn = unsafe extern "C-unwind" fn(Ptr, *const u8, i32, Ptr, *const c_void);

/// `this` is the game's own second rider (the clones carry its player slot too).
unsafe fn is_second(rt: &Runtime, this: Ptr) -> bool {
    rt.get_field::<i32>(this, "_playerSlot") == Some(1) && !lock(&EXTRAS).iter().any(|e| e.1 == this as usize)
}

/// Runs `f` after the game's call when it was made on the second rider.
unsafe fn after(this: Ptr, f: unsafe fn(&Runtime, Ptr)) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(s) = crate::shared() else { return };
        if (coop::session_active() || !lock(&EXTRAS).is_empty()) && is_second(&s.rt, this) {
            f(&s.rt, this);
        }
    }));
}

unsafe extern "C-unwind" fn h_dress(this: Ptr, app: *const u8, steed: i32, over: Ptr, mi: *const c_void) {
    let mut copy = [0u8; APPEARANCE_LEN];
    if !app.is_null() {
        std::ptr::copy_nonoverlapping(app, copy.as_mut_ptr(), APPEARANCE_LEN);
    }
    // A client's second rider is itself, but the host's data for it is the real P2's look: a
    // third player saw player 2 twice.
    let own = catch_unwind(AssertUnwindSafe(|| {
        let s = crate::shared()?;
        if app.is_null() || !coop::session_active() || !is_second(&s.rt, this) {
            return None;
        }
        own_model()
    }));
    // A pack steed shows its own look here too: its template as the game's "override steed".
    let given = over;
    let over = catch_unwind(AssertUnwindSafe(|| {
        let rt = &crate::shared()?.rt;
        if !given.is_null() || !coop::session_active() {
            return None;
        }
        let slot = match rt.get_field::<i32>(this, "_playerSlot") {
            Some(0) => Some(0),
            _ if !is_second(rt, this) => None,
            _ if coop::CLIENT.load(Ordering::Acquire) => np::client_slot(),
            _ => Some(1),
        };
        crate::steeds::loader_look(rt, slot, steed)
    }))
    .ok()
    .flatten()
    .unwrap_or(given);
    if let Ok(Some(m)) = own {
        let mut mine = copy;
        set_model(&mut mine, m);
        tramp!(T_DRESS, DressFn)(this, mine.as_ptr(), steed, over, mi);
    } else {
        tramp!(T_DRESS, DressFn)(this, app, steed, over, mi);
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(s) = crate::shared() else { return };
        if coop::session_active() && !app.is_null() && is_second(&s.rt, this) {
            *lock(&DRESS) = Some((copy, steed, given as usize));
            sync(&s.rt, this);
        }
    }));
}

unsafe extern "C-unwind" fn h_in(this: Ptr, mi: *const c_void) {
    tramp!(T_IN, VoidFn)(this, mi);
    after(this, |rt, p2| {
        let have: Vec<u8> = lock(&EXTRAS).iter().map(|e| e.0).collect();
        if others(rt).iter().map(|e| e.slot).ne(have) {
            sync(rt, p2);
        }
        place(rt, p2);
        each(rt, "FadeIn");
    });
}

unsafe extern "C-unwind" fn h_gallop(this: Ptr, mi: *const c_void) {
    tramp!(T_GALLOP, VoidFn)(this, mi);
    after(this, |rt, _| each(rt, "Gallop"));
}

unsafe extern "C-unwind" fn h_out(this: Ptr, mi: *const c_void) {
    tramp!(T_OUT, VoidFn)(this, mi);
    after(this, |rt, _| each(rt, "FadeOut"));
}

unsafe extern "C-unwind" fn h_hide(this: Ptr, mi: *const c_void) {
    tramp!(T_HIDE, VoidFn)(this, mi);
    after(this, |rt, _| each(rt, "Hide"));
}

unsafe extern "C-unwind" fn h_clean(this: Ptr, mi: *const c_void) {
    tramp!(T_CLEAN, VoidFn)(this, mi);
    after(this, |rt, p2| {
        each(rt, "Clean");
        if !coop::session_active() {
            sync(rt, p2); // the session is over: the game's two riders go back to their places
        }
    });
}

pub unsafe fn install(rt: &Runtime) -> Vec<String> {
    let mut report = Vec::new();
    for (method, argc, h, slot) in [
        ("Gallop", 0, h_gallop as *const () as usize, &T_GALLOP),
        ("SetAppearance", 3, h_dress as *const () as usize, &T_DRESS),
        ("FadeIn", 0, h_in as *const () as usize, &T_IN),
        ("FadeOut", 0, h_out as *const () as usize, &T_OUT),
        ("Hide", 0, h_hide as *const () as usize, &T_HIDE),
        ("Clean", 0, h_clean as *const () as usize, &T_CLEAN),
    ] {
        let ptr = rt.class(coop::ACS, "", "LoaderPlayer").and_then(|k| rt.method(k, method, argc)).and_then(|m| rt.method_pointer(m)).filter(|p| rt.in_module(*p));
        match ptr.map(|p| (p, crate::detour::hook(p, crate::mods::RIDERS, h, slot))) {
            Some((p, Ok(hk))) => report.push(format!("LoaderPlayer.{method} at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen)),
            Some((_, Err(e))) => error!("riders: cannot hook LoaderPlayer.{method}: {e}"),
            None => error!("riders: LoaderPlayer.{method}/{argc} not found"),
        }
    }
    report
}

/// `riders` (ECOSYSTEM R4): one loading-screen rider per extra player. Needs `multiplayer`.
pub struct RidersMod;

impl crate::mods::Mod for RidersMod {
    fn id(&self) -> &'static str {
        crate::mods::RIDERS
    }
    fn deps(&self) -> &'static [crate::mods::Dep] {
        const D: [crate::mods::Dep; 1] = [crate::mods::Dep::on(crate::mods::MULTIPLAYER)];
        &D
    }
    unsafe fn on_load(&self, cx: &crate::mods::LoadCx) -> Result<crate::mods::Loaded, String> {
        let report = install(cx.rt);
        if report.is_empty() {
            return Err("no LoaderPlayer hook installed".into());
        }
        ON.store(true, Ordering::Release);
        Ok(crate::mods::Loaded::On)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roster_round_trip_and_garbage() {
        let r = vec![Entry { slot: 1, model: 2, steed: 9 }, Entry { slot: 2, model: 17, steed: -1 }];
        assert_eq!(parse_roster(&roster_msg(&r)), Some(r));
        assert_eq!(parse_roster(&roster_msg(&[])), Some(vec![]));
        assert_eq!(parse_roster(&[np::OP_ROSTER, 2, 1, 0]), None);
        assert_eq!(parse_roster(&[np::OP_ROSTER]), None);
        assert_eq!(parse_roster(&roster_msg(&[Entry { slot: 200, model: 1, steed: 1 }])), Some(vec![]));
    }

    #[test]
    fn unpicked_skins_differ_from_everyone() {
        let r = fill_models(1, &[(1, Some(3), 9), (2, None, 9), (3, None, 9)]);
        assert_eq!(r.iter().map(|e| e.model).collect::<Vec<_>>(), vec![3, 2, 4]);
    }

    /// The loading screen is about 217 x 119 sprite pixels; a rider is about 50 x 38, and the
    /// progress bar starts 37 below the riders' own line.
    #[test]
    fn layout_keeps_the_games_pair_and_fits() {
        assert_eq!(layout(2), vec![(-32.0, 0.0), (32.0, 0.0)]);
        assert_eq!(layout(3), vec![(-64.0, 0.0), (0.0, 0.0), (64.0, 0.0)]);
        for n in 2..=12 {
            let l = layout(n);
            assert_eq!(l.len(), n);
            for (i, a) in l.iter().enumerate() {
                assert!(a.0.abs() <= 80.0 && a.0.fract() == 0.0, "{n}: {a:?}");
                assert!(l[i + 1..].iter().all(|b| a != b), "{n}: two riders on one spot");
            }
        }
    }
}
