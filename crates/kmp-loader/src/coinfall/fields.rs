//! Applies field plans (kmp-coinfall `effects`) to live game objects (AUGMENTS §5.2 "reapply
//! service", step C4).
//!
//! Every field we change is tracked with the value the game itself gave it. A sweep computes
//! `plan(vanilla value)` for each live object and writes that, so running it again changes
//! nothing, and an object no plan names any more gets its own value back (a steed that is not
//! ridden, a window that closed, the mod standing down). If the game writes the field itself in
//! between, that new value becomes the vanilla one: the game only ever stores absolute values in
//! these fields (buffs and resets; read in the ISIL of their classes).
//!
//! Only instances are written, never prefabs or shared assets, and none of these fields is in a
//! class's save data, so nothing reaches the save. New objects are picked up by the next sweep.
//! Arrows live too briefly for that: they are set as they are enabled. Wall hit points are the one
//! bonus put on a method instead of a field ([`h_wall`]).

use super::game;
use crate::coop::{field_addr, lock};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use kmp_coinfall::card::{FieldTable, FieldType};
use kmp_coinfall::effects::FieldPlan;
use std::collections::HashMap;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// `DamageSource.Arrow`: the kingdom's own arrows (Greed's projectiles have their own source).
const OWN_ARROW: i32 = 2;

struct Slot {
    /// Strong GC handle, so the pointer stays a real object until we let go.
    h: usize,
    addr: usize,
    ty: Ty,
    base: f64,
    last: f64,
    sweep: u64,
    /// Where Unity keeps the native object (0 there = destroyed).
    native: usize,
    arrow: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Ty {
    Float,
    Int,
    Bool,
    /// `IntRange {min, max}`: the plan moves both ends by the same amount.
    IntRange,
}

#[derive(Default)]
struct Service {
    slots: HashMap<(usize, &'static str), Slot>,
    sweep: u64,
    written: u64,
    restored: u64,
    /// The sweep under way: its plans (sorted by class) and how far it got.
    todo: Vec<FieldPlan>,
    at: usize,
    running: bool,
    /// Per class in the last sweep: objects found and milliseconds spent.
    seen: Vec<(String, usize, f64)>,
    rest_ms: f64,
    rng: Option<kmp_coinfall::rng::Rng>,
}

static S: Mutex<Option<Service>> = Mutex::new(None);
static ARROWS: Mutex<Vec<FieldPlan>> = Mutex::new(Vec::new());
/// Arrows need a look when they are enabled (a plan names them, or old ones must be restored).
static ARROWS_ON: AtomicBool = AtomicBool::new(false);
static T_ARROW: AtomicUsize = AtomicUsize::new(0);
pub static C_ARROWS: AtomicU64 = AtomicU64::new(0);

fn table() -> &'static FieldTable {
    static T: OnceLock<FieldTable> = OnceLock::new();
    T.get_or_init(FieldTable::builtin)
}

/// The field's type (data/fields.txt of kmp-coinfall).
fn field_type(class: &str, field: &str) -> Option<Ty> {
    // Listed as `int` by older field lists; the game's field is an `IntRange`.
    if (class, field) == ("ForageableBush", "coinYield") {
        return Some(Ty::IntRange);
    }
    Some(match table().get(class, field)?.ty {
        FieldType::Float => Ty::Float,
        FieldType::Int => Ty::Int,
        FieldType::Bool => Ty::Bool,
        FieldType::IntRange => Ty::IntRange,
        FieldType::Ref => return None,
    })
}

/// Field names come from the writ files; the few there are live for the process.
fn intern(s: &str) -> &'static str {
    static N: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut v = lock(&N);
    if let Some(x) = v.iter().find(|x| **x == s) {
        return x;
    }
    let x: &'static str = Box::leak(s.to_string().into_boxed_str());
    v.push(x);
    x
}

unsafe fn read(addr: usize, ty: Ty) -> f64 {
    match ty {
        Ty::Float => *(addr as *const f32) as f64,
        Ty::Int | Ty::IntRange => *(addr as *const i32) as f64,
        Ty::Bool => (*(addr as *const u8) != 0) as u8 as f64,
    }
}

/// Writes `v` and returns the value as stored.
unsafe fn write(addr: usize, ty: Ty, v: f64) -> f64 {
    match ty {
        Ty::Float => *(addr as *mut f32) = v as f32,
        Ty::Int => *(addr as *mut i32) = v as i32,
        Ty::Bool => *(addr as *mut u8) = (v != 0.0) as u8,
        Ty::IntRange => {
            let d = v as i32 - *(addr as *const i32);
            *(addr as *mut i32) += d;
            *((addr + 4) as *mut i32) += d;
        }
    }
    read(addr, ty)
}

impl Service {
    unsafe fn put(&mut self, rt: &Runtime, obj: Ptr, p: &FieldPlan) {
        let Some(ty) = field_type(&p.class, &p.field) else { return };
        let name = intern(&p.field);
        let sweep = self.sweep;
        let slot = match self.slots.entry((obj as usize, name)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let Some(addr) = field_addr(rt, obj, name) else { return };
                let base = read(addr, ty);
                let Some(native) = field_addr(rt, obj, "m_CachedPtr") else { return };
                e.insert(Slot { h: (rt.api.il2cpp_gchandle_new)(obj, false), addr, ty, base, last: base, sweep, native, arrow: p.class == "Arrow" })
            }
        };
        slot.sweep = sweep;
        let cur = read(slot.addr, ty);
        if cur != slot.last {
            slot.base = cur;
        }
        let roll = self.rng.get_or_insert_with(|| kmp_coinfall::rng::Rng::new(crate::win::tick_ms())).f64();
        let want = p.value(slot.base, matches!(ty, Ty::Int | Ty::IntRange), roll);
        let want = if ty == Ty::Float { want as f32 as f64 } else { want };
        if want != cur {
            slot.last = write(slot.addr, ty, want);
            self.written += 1;
            let last = slot.last;
            range_moved(rt, obj, name, cur, last);
        } else {
            slot.last = cur;
        }
    }

    /// Gives back every field the last sweep did not name. Pooled arrows are never swept: theirs
    /// stay while an arrow plan still names the field.
    unsafe fn restore_rest(&mut self, rt: &Runtime, arrows: &[FieldPlan]) {
        let sweep = self.sweep;
        let mut gone = Vec::new();
        for (k, s) in self.slots.iter() {
            let alive = *(s.native as *const usize) != 0;
            if alive && (s.sweep == sweep || (s.arrow && arrows.iter().any(|a| a.field == k.1))) {
                continue;
            }
            if alive && read(s.addr, s.ty) == s.last && s.last != s.base {
                write(s.addr, s.ty, s.base);
                self.restored += 1;
                range_moved(rt, k.0 as Ptr, k.1, s.last, s.base);
            }
            gone.push((*k, s.h));
        }
        for (k, h) in gone {
            (rt.api.il2cpp_gchandle_free)(h);
            self.slots.remove(&k);
        }
    }
}

/// Ranges the game reads once, when the unit wakes (or an archer takes or leaves a tower slot,
/// AUG-HOOKS §15.2): from then on the unit's scanner works from its own copy, so the copy has to
/// move with the field. (field, scanners that copy it.)
const RANGE_COPIES: [(&str, &[&str]); 5] = [
    ("shootRange", &["_enemyScanner", "_wildlifeScanner"]),
    ("towerShootRange", &["_enemyScanner"]),
    ("coinPickupRange", &["_currencyScanner"]),
    ("coinSpotRange", &["_coinScanner"]),
    ("_awarenessRange", &["_enemyScanner"]),
];

/// Moves the scanners' copies of a range that changed. Only a copy that still holds the old value:
/// an archer in a tower scans with its tower range, not its hunting one.
unsafe fn range_moved(rt: &Runtime, obj: Ptr, field: &str, old: f64, new: f64) {
    let Some((_, scanners)) = RANGE_COPIES.iter().find(|r| r.0 == field) else { return };
    for name in *scanners {
        let Some(sc) = crate::debug::field_ptr(rt, obj, name) else { continue };
        for f in ["range", "rangeBehind"] {
            if let Some(a) = field_addr(rt, sc, f) {
                let p = a as *mut f32;
                if *p as f64 == old {
                    *p = new as f32;
                }
            }
        }
    }
}

// ------------------------------------------------------------------ wall hit points

/// Share of a wall's own hit points added to its maximum, as f64 bits. The game uses
/// `Wall.bonusHitPointsMultiplier` only while the Worker statue is active, so writing it would do
/// nothing for most kingdoms: the bonus goes on the method every reader asks instead, on top of
/// the statue's.
static WALL_BONUS: AtomicU64 = AtomicU64::new(0);
static T_WALL: AtomicUsize = AtomicUsize::new(0);
const WALL_PLAN: (&str, &str) = ("Wall", "bonusHitPointsMultiplier");

fn wall_bonus() -> f64 {
    f64::from_bits(WALL_BONUS.load(Ordering::Acquire))
}

/// `Wall.GetTotalMaxHitPoints()`: one native body, every caller calls it directly.
unsafe extern "C-unwind" fn h_wall(this: Ptr, mi: *const c_void) -> i32 {
    let next: unsafe extern "C-unwind" fn(Ptr, *const c_void) -> i32 = std::mem::transmute(T_WALL.load(Ordering::Acquire));
    let vanilla = next(this, mi);
    let b = wall_bonus();
    if b <= 0.0 {
        return vanilla;
    }
    let own = catch_unwind(AssertUnwindSafe(|| crate::shared().and_then(|s| crate::debug::field_i32(&s.rt, crate::debug::field_ptr(&s.rt, this, "_damageable")?, "initialHitPoints")))).ok().flatten();
    vanilla.saturating_add((own.unwrap_or(0) as f64 * b).round() as i32)
}

/// Own and effective maximum hit points of the first few walls, for the state command.
unsafe fn walls_json(rt: &Runtime) -> Json {
    let v = find(rt, "Wall").into_iter().take(4).map(|w| {
        let own = crate::debug::field_ptr(rt, w, "_damageable").and_then(|d| crate::debug::field_i32(rt, d, "initialHitPoints"));
        Json::obj().with("own", own).with("max", crate::debug::call_i32(rt, w, "GetTotalMaxHitPoints"))
    });
    Json::obj().with("bonus", wall_bonus()).with("walls", v.collect::<Vec<_>>())
}

/// The live objects a plan's class means: the local monarch's own for owner-side classes, else
/// every active object of the class.
unsafe fn objects(rt: &Runtime, class: &str) -> Vec<Ptr> {
    let one = |p: Option<Ptr>| p.into_iter().collect::<Vec<_>>();
    let me = crate::debug::local_monarch(rt);
    let steed = me.and_then(|m| crate::debug::field_ptr(rt, m, "_steed"));
    match class {
        "Arrow" => vec![],
        "Kingdom" => one(crate::coop::kingdom(rt)),
        "Player" => one(me),
        "Steed" => one(steed),
        "Wallet" => one(me.and_then(|m| crate::debug::wallet_of(rt, m))),
        "SteedAbility" | "DropCoinsSteedAbility" => {
            let Some(arr) = steed.and_then(|s| crate::debug::field_ptr(rt, s, "steedAbilities")) else { return vec![] };
            let all = crate::rules::array_items(rt, arr, 16);
            all.into_iter().filter(|a| class == "SteedAbility" || rt.class_name_of(*a) == class).collect()
        }
        "ItemOfPower" => find(rt, class).into_iter().filter(|i| crate::debug::field_ptr(rt, *i, "_player") == me).collect(),
        _ => find(rt, class),
    }
}

/// The kingdom's own registers, so a class costs microseconds instead of a walk over every
/// object of the scene (about 5 ms each, seen live). Units register as they are enabled.
const REGISTERS: [(&str, &str); 10] = [
    ("Archer", "_archers"),
    ("Worker", "_workers"),
    ("Knight", "_knights"),
    ("Farmer", "_farmers"),
    ("Beggar", "_beggars"),
    ("Wall", "_walls"),
    ("Farmland", "Farmlands"),
    ("Farmhouse", "_farmHouses"),
    ("Portal", "_portals"),
    ("BeggarCamp", "<BeggarCamps>k__BackingField"),
];

unsafe fn find(rt: &Runtime, class: &str) -> Vec<Ptr> {
    let set = REGISTERS.iter().find(|r| r.0 == class).and_then(|r| crate::debug::field_ptr(rt, crate::coop::kingdom(rt)?, r.1));
    match set.and_then(|s| crate::counter::set_items(rt, s)) {
        Some(v) => v.into_iter().filter(|o| crate::overlay::alive(rt, *o)).collect(),
        None => crate::rules::find_objects(rt, class),
    }
}

/// Starts a sweep of `plans` (sorted by class, as the resolver gives them); [`step`] carries it out.
pub fn begin(mut plans: Vec<FieldPlan>) {
    let bonus = plans.iter().find(|p| (p.class.as_str(), p.field.as_str()) == WALL_PLAN).map_or(0.0, |p| p.add + p.edge);
    WALL_BONUS.store(bonus.to_bits(), Ordering::Release);
    plans.retain(|p| (p.class.as_str(), p.field.as_str()) != WALL_PLAN);
    let mut g = lock(&S);
    let s = g.get_or_insert_with(Service::default);
    if s.running {
        return;
    }
    let arrows: Vec<FieldPlan> = plans.iter().filter(|p| p.class == "Arrow").cloned().collect();
    ARROWS_ON.store(!arrows.is_empty(), Ordering::Release);
    *lock(&ARROWS) = arrows;
    s.sweep += 1;
    s.seen.clear();
    s.todo = plans;
    s.at = 0;
    s.running = true;
}

/// One class of the sweep per frame, then the give-back pass: looking a class up walks every
/// object of the scene, so a whole sweep in one frame would be felt (19-30 ms, seen live).
/// False when no sweep is under way.
pub unsafe fn step(rt: &Runtime) -> bool {
    let mut g = lock(&S);
    let Some(s) = g.as_mut().filter(|s| s.running) else { return false };
    let t0 = std::time::Instant::now();
    if s.at < s.todo.len() {
        let class = s.todo[s.at].class.clone();
        let n = s.todo[s.at..].iter().take_while(|p| p.class == class).count();
        let plans: Vec<FieldPlan> = s.todo[s.at..s.at + n].to_vec();
        s.at += n;
        let objs = objects(rt, &class);
        for o in &objs {
            for p in &plans {
                s.put(rt, *o, p);
            }
        }
        s.seen.push((class, objs.len(), t0.elapsed().as_secs_f64() * 1000.0));
    } else {
        let arrows = lock(&ARROWS).clone();
        s.restore_rest(rt, &arrows);
        s.rest_ms = t0.elapsed().as_secs_f64() * 1000.0;
        s.running = false;
    }
    true
}

/// Nothing is planned from here on: the two bonuses that work through a hook stop at once, also
/// when no object was changed yet (an arrow-only writ before the first shot).
fn forget_plans() {
    WALL_BONUS.store(0, Ordering::Release);
    ARROWS_ON.store(false, Ordering::Release);
    lock(&ARROWS).clear();
}

/// Everything back to the game's own values, now.
pub unsafe fn restore_all(rt: &Runtime) {
    forget_plans();
    if let Some(s) = lock(&S).as_mut() {
        s.running = false;
        if s.slots.is_empty() {
            return;
        }
    }
    begin(vec![]);
    while step(rt) {}
}

type VoidFn = unsafe extern "C-unwind" fn(Ptr, *const c_void);

/// `Arrow.OnEnable`: an arrow leaves the pool. Its owner is not set yet, its damage source is.
unsafe extern "C-unwind" fn h_arrow(this: Ptr, mi: *const c_void) {
    std::mem::transmute::<usize, VoidFn>(T_ARROW.load(Ordering::Acquire))(this, mi);
    if !ARROWS_ON.load(Ordering::Acquire) || crate::gun::MAKING_ROUND.load(Ordering::Acquire) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let rt = &sh.rt;
        if crate::debug::field_i32(rt, this, "_damageSource") != Some(OWN_ARROW) {
            return;
        }
        let plans = lock(&ARROWS).clone();
        let mut g = lock(&S);
        let s = g.get_or_insert_with(Service::default);
        for p in &plans {
            s.put(rt, this, p);
        }
        C_ARROWS.fetch_add(1, Ordering::Relaxed);
    }));
}

pub unsafe fn install(rt: &Runtime) -> Result<(), String> {
    game::hook(rt, "Arrow", "OnEnable", 0, h_arrow as *const () as usize, &T_ARROW)?;
    game::hook(rt, "Wall", "GetTotalMaxHitPoints", 0, h_wall as *const () as usize, &T_WALL)
}

/// Counters, and per changed field how many objects carry it with one example.
pub fn json(rt: &Runtime) -> Json {
    let g = lock(&S);
    let Some(s) = g.as_ref() else { return Json::obj().with("tracked", 0) };
    let mut per: std::collections::BTreeMap<String, (u32, f64, f64, f64)> = Default::default();
    for ((_, f), v) in &s.slots {
        let now = unsafe {
            let o = (rt.api.il2cpp_gchandle_get_target)(v.h);
            if !crate::overlay::alive(rt, o) {
                continue;
            }
            (format!("{}.{f}", rt.class_name_of(o)), read(v.addr, v.ty))
        };
        let e = per.entry(now.0).or_insert((0, v.base, v.last, now.1));
        e.0 += 1;
    }
    let r = |x: f64| (x * 10000.0).round() / 10000.0;
    // For ranges the unit's scanner works from a copy of: how many scanners hold the new value.
    let mut scanners: std::collections::BTreeMap<&str, (u32, f64)> = Default::default();
    for ((_, f), v) in &s.slots {
        let Some((_, names)) = RANGE_COPIES.iter().find(|r| r.0 == *f) else { continue };
        let range = unsafe {
            let o = (rt.api.il2cpp_gchandle_get_target)(v.h);
            crate::debug::field_ptr(rt, o, names[0]).and_then(|sc| field_addr(rt, sc, "range")).map(|a| *(a as *const f32) as f64)
        };
        if range == Some(v.last) {
            let e = scanners.entry(*f).or_insert((0, v.last));
            e.0 += 1;
        }
    }
    let mut f = Json::obj();
    for (k, (n, base, last, now)) in per {
        f.set(&k, Json::obj().with("objects", n).with("vanilla", r(base)).with("set", r(last)).with("now", r(now)));
    }
    Json::obj()
        .with("tracked", s.slots.len())
        .with("written", s.written)
        .with("restored", s.restored)
        .with("arrows_set", C_ARROWS.load(Ordering::Relaxed))
        .with("give_back_ms", r(s.rest_ms))
        .with("found", Json::Obj(s.seen.iter().map(|(k, n, ms)| (k.clone(), Json::obj().with("objects", *n).with("ms", r(*ms)))).collect()))
        .with("scanners", Json::Obj(scanners.into_iter().map(|(k, (n, v))| (k.to_string(), Json::obj().with("following", n).with("range", r(v)))).collect()))
        .with("wall_hit_points", unsafe { walls_json(rt) })
        .with("fields", f)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Standing down before any arrow was shot (Red Sky Embers alone, then hosting) must still
    /// stop the arrow hook and the wall bonus: they work without a tracked field.
    #[test]
    fn standing_down_stops_the_hooked_bonuses() {
        let plan = |class: &str, field: &str| FieldPlan { class: class.into(), field: field.into(), mul: 1.0, add: 0.2, set: None, min: None, max: None, edge: 0.0, from: vec![] };
        begin(vec![plan("Arrow", "hitDamage"), plan("Wall", "bonusHitPointsMultiplier")]);
        assert!(ARROWS_ON.load(Ordering::Acquire) && !lock(&ARROWS).is_empty() && wall_bonus() > 0.0);
        assert!(lock(&S).as_ref().is_some_and(|s| s.slots.is_empty()));
        forget_plans();
        assert!(!ARROWS_ON.load(Ordering::Acquire) && lock(&ARROWS).is_empty() && wall_bonus() == 0.0);
    }
}
