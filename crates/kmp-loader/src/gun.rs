//! The `mounted_gun` ability kind (ECOSYSTEM mod 4), single player: the chain-gun steed fires.
//!
//! **Trigger.** The steed is a warhorse clone, so the game's own ability key (sprint: standing
//! still, or a double press on the move) puts the rider in `ActionState.ManualAttack` and calls
//! `BuffUnitsSteedAbility.OnRiderActionStateChanged`. For a gun steed that handler starts the gun
//! instead of the warhorse buff; every other steed, and any steed in a session, gets the game's
//! own handler. While the gun spins up and fires the ability counts as in progress (the game keeps
//! the monarch standing); while it cools the ability is not ready. Holding the key keeps firing,
//! a tap fires a short burst.
//!
//! **States.** [`Machine`] runs `spin_up` -> `fire` -> (`overheat` ->) `spin_down` -> `rest` on
//! game time, with the one-shot lengths taken from the weapon layer's sequences and the heat from
//! the pack's `overheat_after_s` / `cool_s`. It drives the layer, so the picture is the state.
//!
//! **Rounds.** Every fire key with an emit point is one round: the game's own
//! `ArrowAttack.FireArrowInternal` on a runtime clone of its arrow attack, whose arrow prefab is a
//! runtime clone of the game's Arrow with the pack's sprite and stats. Flight, hit test, damage
//! (`Damageable.ReceiveDamage` with the Arrow source and the monarch as the shooter) and sounds
//! are the game's. The clone has its own unsynced pool (`PoolManager.CreatePoolFor`), so the
//! game's arrows are untouched and nothing of it is networked or saved. We remove a round when it
//! has hit or flown `range_px`, and draw the pack's impact there.

use crate::config::Value;
use crate::content::{fail, field_ptr, get_obj, obj_name};
use crate::coop::{field_addr, invoke_inst, lock, ACS};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::layer::{get, set_bool, set_i32, target, LayerSpec, Loaded, PPU};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

const CORE: &str = "UnityEngine.CoreModule.dll";
const PHYS: &str = "UnityEngine.Physics2DModule.dll";
/// `Player.ActionState.ManualAttack`, the state the ability key enters.
const MANUAL_ATTACK: i32 = 6;
/// The sprint / ability action of the game's input map (`Player.ReceiveInput` reads it).
const SPRINT_ACTION: i32 = 2;
/// A tap fires at least this long.
const MIN_FIRE_MS: f64 = 400.0;

// ------------------------------------------------------------------ pack (pure)

/// `[ability] kind = "mounted_gun"` of a steed entry.
#[derive(Clone, Debug, PartialEq)]
pub struct GunDef {
    pub weapon: String,
    pub projectile: String,
    pub fire_rate: f64,
    pub range_px: i64,
    pub overheat_after_s: f64,
    pub cool_s: f64,
}

/// A `type = "projectile"` entry.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjDef {
    pub key: String,
    pub base: String,
    pub sprite: String,
    pub impact: Option<String>,
    pub hit_damage: i64,
    pub can_bounce: bool,
    pub speed_px: i64,
}

type Table = BTreeMap<String, Value>;

fn text(m: &Table, k: &str) -> Option<String> {
    match m.get(k) {
        Some(Value::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

fn num(m: &Table, k: &str) -> Option<f64> {
    match m.get(k) {
        Some(Value::Float(f)) => Some(*f),
        Some(Value::Int(i)) => Some(*i as f64),
        _ => None,
    }
}

/// The steed entry's gun. `Ok(None)` when it has none, `Err` when the table is wrong.
pub fn parse_ability(m: &Table) -> Result<Option<GunDef>, String> {
    if !m.contains_key("ability.kind") {
        return Ok(None);
    }
    if text(m, "ability.kind").as_deref() != Some("mounted_gun") {
        return Err("[ability] kind must be mounted_gun".into());
    }
    let pos = |k: &str, max: f64| num(m, &format!("ability.{k}")).filter(|v| *v > 0.0 && *v <= max).ok_or_else(|| format!("[ability] {k} must be in (0, {max}]"));
    let weapon = text(m, "ability.weapon").ok_or("[ability] weapon missing")?;
    let chain = weapon == "chain_gun";
    Ok(Some(GunDef {
        projectile: text(m, "ability.projectile").ok_or("[ability] projectile missing")?,
        fire_rate: pos("fire_rate", 60.0)?,
        range_px: pos("range_px", 2048.0)? as i64,
        overheat_after_s: if chain { pos("overheat_after_s", 600.0)? } else { 1.0 },
        cool_s: if chain { pos("cool_s", 600.0)? } else { 1.0 },
        weapon,
    }))
}

/// One `type = "projectile"` entry. `Ok(None)` for any other type.
pub fn parse_projectile(file_key: &str, src: &str) -> Result<Option<ProjDef>, String> {
    let (m, errs) = crate::config::parse(src);
    if let Some(e) = errs.first() {
        return Err(e.clone());
    }
    if text(&m, "entry.type").as_deref() != Some("projectile") {
        return Ok(None);
    }
    let int = |k: &str, def: i64, lo: i64, hi: i64| match m.get(&format!("stats.{k}")) {
        None => Ok(def),
        Some(Value::Int(i)) if (lo..=hi).contains(i) => Ok(*i),
        Some(_) => Err(format!("[stats] {k} must be a whole number in {lo}..{hi}")),
    };
    Ok(Some(ProjDef {
        key: file_key.to_string(),
        base: text(&m, "base.prefab").ok_or("[base] prefab missing")?,
        sprite: text(&m, "look.sprite").ok_or("[look] sprite missing")?,
        impact: text(&m, "look.impact"),
        hit_damage: int("hit_damage", 1, 0, 1000)?,
        can_bounce: matches!(m.get("stats.can_bounce"), Some(Value::Bool(true))),
        speed_px: int("speed_px", 512, 32, 2048)?,
    }))
}

/// A gun with its art, by the steed's `pack/key`.
pub struct Gun {
    pub id: String,
    pub def: GunDef,
    pub proj: ProjDef,
    pub weapon: LayerSpec,
    pub bullet: Loaded,
    pub impact: Option<Loaded>,
}

/// Everything the gun needs from its pack, checked; an error leaves the steed look only.
pub fn load(pack_dir: &std::path::Path, id: &str, def: &GunDef, proj: Option<&ProjDef>, weapon: &LayerSpec) -> Result<Gun, String> {
    if def.weapon != "chain_gun" {
        return Err(format!("weapon '{}' is not built", def.weapon));
    }
    let proj = proj.ok_or_else(|| format!("no projectile entry '{}' in the pack", def.projectile))?;
    arrow_name(&proj.base).ok_or_else(|| format!("projectile base '{}' is not arrow or fire_arrow", proj.base))?;
    for (name, looped) in [("rest", true), ("spin_up", false), ("fire", true), ("spin_down", false), ("overheat", true)] {
        if weapon.seq(name).map(|q| q.looped) != Some(looped) {
            return Err(format!("its weapon layer needs [sequence.{name}] with loop = {looped}"));
        }
    }
    let fire = weapon.seq("fire").expect("checked");
    let rate = fire.emit.iter().filter(|e| !e.is_empty()).count() as f64 * 1000.0 / fire.length_ms();
    if (rate - def.fire_rate).abs() > 1e-6 {
        return Err(format!("fire_rate {} differs from the fire sequence's {rate} rounds per second", def.fire_rate));
    }
    let bullet = crate::layer::load_sheet(pack_dir, id, &proj.sprite, "projectile")?;
    let impact = proj.impact.as_ref().map(|r| crate::layer::load_sheet(pack_dir, id, r, "effect")).transpose()?;
    // A looped impact would never end: one more object per round, for good.
    if impact.as_ref().is_some_and(|i| i.spec.seqs[0].looped) {
        return Err("its impact must play once (loop = false)".into());
    }
    Ok(Gun { id: id.to_string(), def: def.clone(), proj: proj.clone(), weapon: weapon.clone(), bullet, impact })
}

/// GameObject name of the game's arrow prefab for a pack's `[base] prefab`.
fn arrow_name(base: &str) -> Option<&'static str> {
    match base {
        "arrow" => Some("Arrow"),
        "fire_arrow" => Some("Fire Arrow"),
        _ => None,
    }
}

// ------------------------------------------------------------------ state machine (pure)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Rest,
    SpinUp,
    Fire,
    SpinDown,
    Overheat,
}

impl Phase {
    /// The weapon layer's sequence for this phase.
    pub fn sequence(self) -> &'static str {
        match self {
            Phase::Rest => "rest",
            Phase::SpinUp => "spin_up",
            Phase::Fire => "fire",
            Phase::SpinDown => "spin_down",
            Phase::Overheat => "overheat",
        }
    }
}

/// Phase lengths in ms of game time.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub spin_up: f64,
    pub spin_down: f64,
    pub overheat_after: f64,
    pub cool: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Machine {
    pub phase: Phase,
    /// Ms into the phase.
    pub at: f64,
    /// 0 cold .. 1 overheated. Firing fills it in `overheat_after`, resting empties it in `cool`.
    pub heat: f64,
}

impl Default for Machine {
    fn default() -> Self {
        Machine::new()
    }
}

impl Machine {
    pub const fn new() -> Machine {
        Machine { phase: Phase::Rest, at: 0.0, heat: 0.0 }
    }

    fn enter(&mut self, p: Phase) {
        self.phase = p;
        self.at = 0.0;
    }

    /// The gun is spinning up or firing: the monarch stands and serves it.
    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::SpinUp | Phase::Fire)
    }

    /// Advances `dt` ms. `pull` starts the gun (not while it is overheated), `held` keeps it
    /// firing, `broken` (the monarch left the attack state) stops it at once. Returns the part of
    /// the fire phase that passed, `[from, to)` ms.
    pub fn step(&mut self, t: &Timing, pull: bool, held: bool, broken: bool, dt: f64) -> Option<(f64, f64)> {
        if pull && matches!(self.phase, Phase::Rest | Phase::SpinDown) {
            self.enter(Phase::SpinUp);
        } else if broken && self.busy() {
            self.enter(Phase::SpinDown);
        }
        let (mut left, mut fired) = (dt.max(0.0), None);
        while left > 0.0 {
            let room = match self.phase {
                Phase::Rest => f64::INFINITY,
                Phase::SpinUp => t.spin_up - self.at,
                Phase::SpinDown => t.spin_down - self.at,
                Phase::Overheat => t.cool - self.at,
                Phase::Fire => {
                    let hot = (1.0 - self.heat) * t.overheat_after;
                    if held {
                        hot
                    } else {
                        hot.min(MIN_FIRE_MS - self.at)
                    }
                }
            }
            .max(0.0);
            let used = left.min(room);
            if self.phase == Phase::Fire {
                if used > 0.0 {
                    fired = Some((self.at, self.at + used));
                }
                self.heat = (self.heat + used / t.overheat_after).min(1.0);
            } else {
                self.heat = (self.heat - used / t.cool).max(0.0);
            }
            self.at += used;
            left -= used;
            if used < room {
                break;
            }
            let next = match self.phase {
                Phase::SpinUp => Phase::Fire,
                Phase::Fire if self.heat >= 1.0 - 1e-9 => {
                    self.heat = 1.0;
                    Phase::Overheat
                }
                Phase::Fire | Phase::Overheat => Phase::SpinDown,
                Phase::SpinDown | Phase::Rest => Phase::Rest,
            };
            self.enter(next);
        }
        fired
    }
}

/// Velocity (units per second) of a round from `from` at a target centre `to`, or straight along
/// `dir` without one. Rounds are drawn unrotated, so the climb or dive is held to 1 in 2.
pub fn aim(from: [f32; 2], to: Option<[f32; 2]>, dir: f32, speed: f32) -> [f32; 2] {
    let slope = match to {
        Some(c) => {
            let dx = ((c[0] - from[0]) * dir).max(0.05);
            ((c[1] - from[1]) / dx).clamp(-0.5, 0.5)
        }
        None => 0.0,
    };
    let n = (1.0 + slope * slope).sqrt();
    [dir * speed / n, speed * slope / n]
}

// ------------------------------------------------------------------ live state

/// A round in the air, by its pooled GameObject.
struct Round {
    go: usize,
    x0: f32,
    born: f32,
    dir: f32,
    key: usize,
}

struct Fx {
    go: usize,
    sr: usize,
    start: f32,
    key: usize,
}

/// The game objects a gun fires with (GC handles), built on first use.
struct Arms {
    gun: usize,
    bullet: usize,
    attack: usize,
    mass: f32,
    rounds: Vec<usize>,
    impacts: Vec<usize>,
}

struct State {
    guns: Vec<Gun>,
    machine: Machine,
    last: f32,
    /// The steed the machine runs on.
    steed: usize,
    arms: Option<Arms>,
    rounds: Vec<Round>,
    fx: Vec<Fx>,
    /// Last shot's facing, for rounds found in the pool after it.
    dir: f32,
    /// ctl only: the key counts as held until this game time.
    forced_until: f32,
    shots: u64,
    hits: u64,
    bursts: u64,
    overheats: u64,
    errors: u64,
    last_error: Option<String>,
    /// Why the arms could not be built; the next burst tries again, not the next round.
    broken: Option<String>,
    /// The last aim target: object, hit points.
    aimed: Option<(usize, i32)>,
    log: Vec<String>,
}

static ST: Mutex<State> = Mutex::new(State {
    guns: Vec::new(),
    machine: Machine::new(),
    last: 0.0,
    steed: 0,
    arms: None,
    rounds: Vec::new(),
    fx: Vec::new(),
    dir: 1.0,
    forced_until: 0.0,
    shots: 0,
    hits: 0,
    bursts: 0,
    overheats: 0,
    errors: 0,
    last_error: None,
    broken: None,
    aimed: None,
    log: Vec::new(),
});

/// True while a round is being made (it is enabled inside the call). A round is a clone of the
/// game's arrow with the gun's own numbers: Coinfall's arrow writs leave it alone.
pub static MAKING_ROUND: AtomicBool = AtomicBool::new(false);

/// Set by the ability hook, taken by the next tick.
static PULL: AtomicBool = AtomicBool::new(false);
pub static T_RIDER: AtomicUsize = AtomicUsize::new(0);
pub type RiderFn = unsafe extern "C-unwind" fn(Ptr, i32, i32, *const c_void);

pub fn set_guns(v: Vec<Gun>) {
    lock(&ST).guns = v;
}

fn note(st: &mut State, s: String) {
    info!("gun: {s}");
    st.log.push(s);
    if st.log.len() > 40 {
        st.log.remove(0);
    }
}

/// The ability's steed is a loaded gun steed under the monarch the gun serves, and content is live
/// (single player). A second local rider's steed keeps the game's own ability.
unsafe fn is_gun_ability(rt: &Runtime, ability: Ptr) -> bool {
    let Some(steed) = field_ptr(rt, ability, "_steed") else { return false };
    let Some(id) = crate::content::field_i32(rt, steed, "steedType").and_then(crate::content::layer_id_of_type) else { return false };
    let gun = lock(&ST).guns.iter().any(|g| g.id == id);
    gun && crate::content::ridden_steed(rt) == Some(steed) && crate::content::is_solo(rt)
}

/// `BuffUnitsSteedAbility.OnRiderActionStateChanged(old, new)`: a gun steed's ability is its gun.
pub unsafe extern "C-unwind" fn h_rider(this: Ptr, old: i32, new: i32, mi: *const c_void) {
    let ours = catch_unwind(AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return false };
        is_gun_ability(&sh.rt, this)
    }))
    .unwrap_or(false);
    if !ours {
        return std::mem::transmute::<usize, RiderFn>(T_RIDER.load(Ordering::Acquire))(this, old, new, mi);
    }
    if new == MANUAL_ATTACK {
        PULL.store(true, Ordering::Release);
    }
}

// ------------------------------------------------------------------ game access

unsafe fn fld<T: Copy>(rt: &Runtime, obj: Ptr, name: &str) -> Option<T> {
    field_addr(rt, obj, name).map(|a| *(a as *const T))
}

unsafe fn put<T: Copy>(rt: &Runtime, obj: Ptr, name: &str, v: T) -> Result<(), String> {
    let a = field_addr(rt, obj, name).ok_or_else(|| format!("field {name} not found"))?;
    *(a as *mut T) = v;
    Ok(())
}

unsafe fn game_time(rt: &Runtime) -> Option<f32> {
    rt.unbox::<f32>(rt.call_static(CORE, "UnityEngine", "Time", "get_time", &mut []).ok()?)
}

unsafe fn position(rt: &Runtime, obj: Ptr) -> Option<[f32; 3]> {
    get::<[f32; 3]>(rt, get_obj(rt, obj, "get_transform")?, "get_position")
}

/// `Rewired.ReInput.players.GetPlayer(0).GetButton(sprint)`: the key the game read for the trigger.
/// `None` when it cannot be read.
unsafe fn key_held(rt: &Runtime) -> Option<bool> {
    let players = rt.call_static("Rewired_Core.dll", "Rewired", "ReInput", "get_players", &mut []).ok().filter(|p| !p.is_null())?;
    let one = |obj: Ptr, name: &str, mut v: i32| {
        let k = (rt.api.il2cpp_object_get_class)(obj);
        let m = rt.methods_named(k, name, 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.Int32")?;
        rt.invoke(m, obj, &mut [&mut v as *mut i32 as *mut c_void]).ok().filter(|p| !p.is_null())
    };
    let p = one(players, "GetPlayer", 0)?;
    rt.unbox::<u8>(one(p, "GetButton", SPRINT_ACTION)?).map(|v| v != 0)
}

/// Every loaded object of a class (`Resources.FindObjectsOfTypeAll`), assets included.
unsafe fn all_of(rt: &Runtime, class: Ptr, max: usize) -> Vec<Ptr> {
    let Some(t) = rt.type_object(class) else { return vec![] };
    let Some(m) = crate::nplayer::unity_class(rt, "Resources").and_then(|k| rt.methods_named(k, "FindObjectsOfTypeAll", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m))) else { return vec![] };
    let Ok(arr) = rt.invoke(m, std::ptr::null_mut(), &mut [t]) else { return vec![] };
    crate::rules::array_items(rt, arr, max)
}

unsafe fn pool_of(rt: &Runtime, prefab: Ptr) -> Option<Ptr> {
    if prefab.is_null() {
        return None;
    }
    rt.call_static(ACS, "", "Pool", "GetPoolFromPrefabAsset", &mut [prefab]).ok().filter(|p| crate::overlay::alive(rt, *p))
}

/// The bullet's pool, made if the game dropped it (a new level or biome resets the pools).
unsafe fn ensure_pool(rt: &Runtime, prefab: Ptr) -> Result<Ptr, String> {
    if let Some(p) = pool_of(rt, prefab) {
        return Ok(p);
    }
    let pools = crate::rules::managers_field(rt, "pools").ok_or("no PoolManager")?;
    let p = invoke_inst(rt, pools, "CreatePoolFor", &mut [prefab])?;
    if p.is_null() {
        return Err("CreatePoolFor returned null".into());
    }
    Ok(p)
}

/// The living objects of one of the pool's lists.
unsafe fn pool_list(rt: &Runtime, pool: Ptr, list: &str) -> Vec<Ptr> {
    let Some(list) = field_ptr(rt, pool, list) else { return vec![] };
    let (Some(items), Some(n)) = (field_ptr(rt, list, "_items"), fld::<i32>(rt, list, "_size")) else { return vec![] };
    crate::rules::array_items(rt, items, n.max(0) as usize).into_iter().filter(|g| crate::overlay::alive(rt, *g)).collect()
}

/// Destroys the pool's spent rounds (`Pool._cache`). The game reuses a cached object only when it
/// has a network header; ours have none, so every shot is a new clone and the spent ones would
/// stay in the level for good.
unsafe fn drop_spent(rt: &Runtime, pool: Ptr) {
    let spent = pool_list(rt, pool, "_cache");
    if spent.is_empty() {
        return;
    }
    let Some(list) = field_ptr(rt, pool, "_cache") else { return };
    if invoke_inst(rt, list, "Clear", &mut []).is_ok() {
        for go in spent {
            crate::overlay::destroy(rt, go);
        }
    }
}

unsafe fn despawn(rt: &Runtime, go: Ptr) {
    let mut sync = 0u8;
    let _ = rt.call_static(ACS, "", "Pool", "Despawn", &mut [go, &mut sync as *mut u8 as *mut c_void]);
}

unsafe fn build_arms(rt: &Runtime, gi: usize, g: &Gun) -> Result<Arms, String> {
    let want = arrow_name(&g.proj.base).ok_or("projectile base")?;
    let ak = rt.class(ACS, "", "ArrowAttack").ok_or("ArrowAttack class")?;
    // The game's own attack asset that shoots this arrow (it carries the shot sound).
    let (src, arrow) = all_of(rt, ak, 64)
        .into_iter()
        .filter_map(|a| field_ptr(rt, a, "_arrowPrefab").map(|p| (a, p)))
        .find(|(_, p)| get_obj(rt, *p, "get_gameObject").and_then(|go| obj_name(rt, go)).as_deref() == Some(want))
        .ok_or_else(|| format!("no ArrowAttack with the prefab '{want}' is loaded"))?;
    let rounds = crate::layer::build_sprites(rt, &g.bullet)?.into_iter().next().ok_or("bullet sheet has no row")?;
    let impacts = match &g.impact {
        Some(i) => crate::layer::build_sprites(rt, i)?.into_iter().next().unwrap_or_default(),
        None => Vec::new(),
    };
    // The bullet prefab: the arrow's clone under the inactive template holder (no Awake).
    let arrow_go = get_obj(rt, arrow, "get_gameObject").ok_or("arrow prefab object")?;
    let holder = crate::content::holder_transform(rt)?;
    let go = crate::content::instantiate_under(rt, arrow_go, holder)?;
    let _ = invoke_inst(rt, go, "set_name", &mut [rt.new_string(&format!("kmp {}", g.proj.key))]);
    let a = crate::nplayer::component(rt, go, ACS, "", "Arrow", false)?;
    put::<i32>(rt, a, "hitDamage", g.proj.hit_damage as i32)?;
    put::<u8>(rt, a, "canBounce", g.proj.can_bounce as u8)?;
    // Our sprite is mirrored, never rotated, and brings its own tracer.
    put::<u8>(rt, a, "shouldOrientate", 0)?;
    put::<u8>(rt, a, "_alwaysDrawTrail", 0)?;
    let rb = crate::nplayer::component(rt, go, PHYS, "UnityEngine", "Rigidbody2D", false)?;
    let mut zero = 0.0f32;
    invoke_inst(rt, rb, "set_gravityScale", &mut [&mut zero as *mut f32 as *mut c_void])?;
    let mass = get::<f32>(rt, rb, "get_mass").filter(|m| *m > 0.0).unwrap_or(1.0);
    let sr = crate::nplayer::component(rt, go, CORE, "UnityEngine", "SpriteRenderer", false)?;
    let first = rounds.first().map(|h| target(rt, *h)).filter(|s| !s.is_null()).ok_or("bullet sprite")?;
    invoke_inst(rt, sr, "set_sprite", &mut [first])?;
    // Rounds glow: the game's own lit projectile (the greed archers' shot) uses `Pow-Emissive`.
    let glow = all_of(rt, ak, 64)
        .into_iter()
        .filter_map(|a| field_ptr(rt, a, "_arrowPrefab").and_then(|p| get_obj(rt, p, "get_gameObject")))
        .filter_map(|go| crate::nplayer::component(rt, go, CORE, "UnityEngine", "SpriteRenderer", true).ok())
        .filter_map(|r| get_obj(rt, r, "get_sharedMaterial"))
        .find(|m| obj_name(rt, *m).is_some_and(|n| n.starts_with("Pow-Emissive")));
    if let Some(m) = glow {
        let _ = invoke_inst(rt, sr, "set_sharedMaterial", &mut [m]);
    }
    // The attack: the asset's clone with our bullet, no force error and no random water drop.
    let ok = crate::nplayer::unity_class(rt, "Object").ok_or("Object class")?;
    let inst = rt.methods_named(ok, "Instantiate", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)).ok_or("Object.Instantiate(Object)")?;
    let attack = rt.invoke(inst, std::ptr::null_mut(), &mut [src])?;
    if attack.is_null() {
        return Err("ArrowAttack clone is null".into());
    }
    set_i32(rt, attack, "set_hideFlags", 32);
    let _ = invoke_inst(rt, attack, "set_name", &mut [rt.new_string("kmp chain gun attack")]);
    rt.set_ref_field(attack, field_addr(rt, attack, "_arrowPrefab").ok_or("_arrowPrefab")?, a);
    put::<f32>(rt, attack, "_maxForceError", 0.0)?;
    put::<f32>(rt, attack, "_dropInWaterProbability", 0.0)?;
    info!("gun: {} armed: '{want}' cloned as '{}' (damage {}, {} px/s, mass {mass})", g.id, g.proj.key, g.proj.hit_damage, g.proj.speed_px);
    Ok(Arms { gun: gi, bullet: (rt.api.il2cpp_gchandle_new)(go, false), attack: (rt.api.il2cpp_gchandle_new)(attack, false), mass, rounds, impacts })
}

/// A living greed and where to aim at it.
struct Mark {
    obj: Ptr,
    centre: [f32; 2],
    hp: i32,
}

/// Every `Enemy` or `Wall` within `range` units of `x` with its hit points, for the report.
unsafe fn near_json(rt: &Runtime, class: &str, x: f32, range: f32) -> Vec<Json> {
    let mut v = Vec::new();
    for e in crate::rules::find_objects(rt, class) {
        let Some(p) = position(rt, e).filter(|p| (p[0] - x).abs() <= range) else { continue };
        let go = get_obj(rt, e, "get_gameObject");
        let d = go.and_then(|g| crate::nplayer::component(rt, g, ACS, "", "Damageable", true).ok());
        v.push(
            Json::obj()
                .with("name", go.and_then(|g| obj_name(rt, g)))
                .with("x", (p[0] as f64 * 100.0).round() / 100.0)
                .with("hp", d.and_then(|d| get::<i32>(rt, d, "get_hitPoints")))
                .with("dead", d.and_then(|d| get::<u8>(rt, d, "get_isDead")).map(|b| b != 0)),
        );
    }
    v.truncate(20);
    v
}

/// The nearest living greed ahead of `x` within `range` units.
unsafe fn find_mark(rt: &Runtime, x: f32, dir: f32, range: f32) -> Option<Mark> {
    let mut best: Option<(f32, Ptr, Ptr)> = None;
    for e in crate::rules::find_objects(rt, "Enemy") {
        let Some(d) = get_obj(rt, e, "get_Damageable") else { continue };
        if get::<u8>(rt, d, "get_isDead") != Some(0) || get::<u8>(rt, e, "get_IsDespawning") == Some(1) {
            continue;
        }
        let Some(p) = position(rt, e) else { continue };
        let ahead = (p[0] - x) * dir;
        if ahead > 0.0 && ahead <= range && best.is_none_or(|b| ahead < b.0) {
            best = Some((ahead, e, d));
        }
    }
    let (_, e, d) = best?;
    let go = get_obj(rt, e, "get_gameObject")?;
    // Bounds: centre, then half size.
    let centre = crate::nplayer::component(rt, go, PHYS, "UnityEngine", "Collider2D", true).ok().and_then(|c| get::<[f32; 6]>(rt, c, "get_bounds")).map(|b| [b[0], b[1]]);
    let centre = match centre {
        Some(c) if c != [0.0, 0.0] => c,
        _ => position(rt, e).map(|p| [p[0], p[1] + 0.25])?,
    };
    Some(Mark { obj: e, centre, hp: get::<i32>(rt, d, "get_hitPoints").unwrap_or(0) })
}

unsafe fn fire(rt: &Runtime, st: &mut State, gi: usize, player: Ptr, emit: &str) -> Result<(), String> {
    let dead = match &st.arms {
        Some(a) => a.gun != gi || target(rt, a.bullet).is_null() || target(rt, a.attack).is_null(),
        None => true,
    };
    if dead {
        if let Some(e) = &st.broken {
            return Err(e.clone());
        }
        match build_arms(rt, gi, &st.guns[gi]) {
            Ok(a) => st.arms = Some(a),
            Err(e) => {
                st.broken = Some(e.clone());
                return Err(e);
            }
        }
    }
    let g = &st.guns[gi];
    let arms = st.arms.as_ref().expect("built");
    let at = g.weapon.emits.iter().find(|e| e.0 == emit).map(|e| e.1).ok_or("emit point")?;
    let (mut pos, dir) = crate::layer::world_point(rt, &g.weapon, at).ok_or("the weapon layer is not shown")?;
    ensure_pool(rt, target(rt, arms.bullet))?;
    let body = position(rt, player).ok_or("monarch position")?;
    let reach = (pos[0] - body[0]) * dir + g.def.range_px as f32 / PPU;
    let mark = find_mark(rt, body[0], dir, reach);
    // Greed already inside the muzzle: the round starts at the gun's housing instead.
    if mark.as_ref().is_some_and(|m| (m.centre[0] - pos[0]) * dir < 4.0 / PPU) {
        pos[0] = body[0];
    }
    let v = aim([pos[0], pos[1]], mark.as_ref().map(|m| m.centre), dir, g.proj.speed_px as f32 / PPU);
    let mut force = [v[0] * arms.mass, v[1] * arms.mass];
    let mut perfect = 0u8;
    let src = get_obj(rt, player, "get_gameObject").ok_or("monarch object")?;
    MAKING_ROUND.store(true, Ordering::Release);
    let made = invoke_inst(rt, target(rt, arms.attack), "FireArrowInternal", &mut [src, pos.as_mut_ptr() as *mut c_void, &mut perfect as *mut u8 as *mut c_void, force.as_mut_ptr() as *mut c_void]);
    MAKING_ROUND.store(false, Ordering::Release);
    made?;
    st.dir = dir;
    st.shots += 1;
    // What the rounds do to the greed they are aimed at, for the report.
    if let Some(m) = mark {
        let obj = m.obj as usize;
        let name = get_obj(rt, m.obj, "get_gameObject").and_then(|g| obj_name(rt, g)).unwrap_or_default();
        match st.aimed.replace((obj, m.hp)) {
            Some((o, hp)) if o == obj => {
                if hp != m.hp {
                    note(st, format!("{name} at x {:.1}: {hp} -> {} hit points", m.centre[0], m.hp));
                }
            }
            _ => note(st, format!("aiming at {name}, x {:.1}, {} hit points", m.centre[0], m.hp)),
        }
    }
    Ok(())
}

/// Draws the pack's impact where a round ended.
unsafe fn impact(rt: &Runtime, st: &mut State, round: Ptr, now: f32) {
    let Some(arms) = &st.arms else { return };
    let Some(first) = arms.impacts.first().map(|h| target(rt, *h)).filter(|s| !s.is_null()) else { return };
    let make = || -> Option<Fx> {
        let t = get_obj(rt, round, "get_transform")?;
        let mut p = get::<[f32; 3]>(rt, t, "get_position")?;
        let parent = get_obj(rt, t, "get_parent")?;
        let from = crate::nplayer::component(rt, round, CORE, "UnityEngine", "SpriteRenderer", false).ok()?;
        let (go, sr) = crate::layer::new_child(rt, "kmp impact", parent, get::<i32>(rt, round, "get_layer").unwrap_or(0)).ok()?;
        // Whole game pixels, like every sprite of ours.
        p[0] = (p[0] * PPU).round() / PPU;
        p[1] = (p[1] * PPU).round() / PPU;
        let _ = invoke_inst(rt, get_obj(rt, go, "get_transform")?, "set_position", &mut [p.as_mut_ptr() as *mut c_void]);
        if let Some(m) = get_obj(rt, from, "get_sharedMaterial") {
            let _ = invoke_inst(rt, sr, "set_sharedMaterial", &mut [m]);
        }
        set_i32(rt, sr, "set_sortingLayerID", get::<i32>(rt, from, "get_sortingLayerID").unwrap_or(0));
        set_i32(rt, sr, "set_sortingOrder", get::<i32>(rt, from, "get_sortingOrder").unwrap_or(0));
        let _ = invoke_inst(rt, sr, "set_sprite", &mut [first]);
        Some(Fx { go: (rt.api.il2cpp_gchandle_new)(go, false), sr: (rt.api.il2cpp_gchandle_new)(sr, false), start: now, key: 0 })
    };
    let made = make();
    st.fx.extend(made);
}

/// Follows the rounds in the air: mirrors and animates them, ends those that hit or flew their
/// range (`clear`: all of them).
unsafe fn tick_rounds(rt: &Runtime, st: &mut State, now: f32, clear: bool) {
    let Some(arms) = &st.arms else { return };
    let Some(pool) = pool_of(rt, target(rt, arms.bullet)) else {
        st.rounds.clear();
        return;
    };
    let (sprites, gi) = (arms.rounds.clone(), arms.gun);
    let active = pool_list(rt, pool, "_activeCache");
    st.rounds.retain(|r| active.iter().any(|g| *g as usize == r.go));
    let range = st.guns[gi].def.range_px as f32 / PPU;
    for go in active {
        let Ok(a) = crate::nplayer::component(rt, go, ACS, "", "Arrow", false) else { continue };
        let Some(p) = position(rt, go) else { continue };
        let hit = fld::<u8>(rt, a, "_hasHit") == Some(1);
        let i = match st.rounds.iter().position(|r| r.go == go as usize) {
            Some(i) => i,
            None => {
                let dir = st.dir;
                st.rounds.push(Round { go: go as usize, x0: p[0], born: now, dir, key: usize::MAX });
                st.rounds.len() - 1
            }
        };
        let (flown, age) = ((p[0] - st.rounds[i].x0).abs(), now - st.rounds[i].born);
        if hit || clear || flown >= range || age > 3.0 {
            if hit && !clear {
                st.hits += 1;
                impact(rt, st, go, now);
            }
            despawn(rt, go);
            st.rounds.remove(i);
            continue;
        }
        let (key, _) = crate::layer::key_at(&st.guns[gi].bullet.spec.seqs[0], (age * 1000.0) as u64);
        if st.rounds[i].key != key {
            if let Some(sr) = field_ptr(rt, a, "_spriteRenderer") {
                set_bool(rt, sr, "set_flipX", st.rounds[i].dir < 0.0);
                show(rt, sr, &sprites, key);
            }
            st.rounds[i].key = key;
        }
    }
    drop_spent(rt, pool);
}

unsafe fn show(rt: &Runtime, sr: Ptr, sprites: &[usize], key: usize) {
    if let Some(sp) = sprites.get(key).map(|h| target(rt, *h)).filter(|s| !s.is_null()) {
        let _ = invoke_inst(rt, sr, "set_sprite", &mut [sp]);
    }
}

unsafe fn tick_fx(rt: &Runtime, st: &mut State, now: f32, clear: bool) {
    if st.fx.is_empty() {
        return;
    }
    let seq = st.arms.as_ref().and_then(|a| st.guns.get(a.gun)).and_then(|g| g.impact.as_ref()).map(|i| i.spec.seqs[0].clone());
    let sprites = st.arms.as_ref().map(|a| a.impacts.clone()).unwrap_or_default();
    for mut f in std::mem::take(&mut st.fx) {
        let (go, sr) = (target(rt, f.go), target(rt, f.sr));
        let step = seq.as_ref().map(|q| crate::layer::key_at(q, ((now - f.start).max(0.0) * 1000.0) as u64));
        match step {
            Some((key, false)) if !clear && !go.is_null() && !sr.is_null() => {
                if key != f.key {
                    show(rt, sr, &sprites, key);
                    f.key = key;
                }
                st.fx.push(f);
            }
            _ => {
                crate::overlay::destroy(rt, go);
                (rt.api.il2cpp_gchandle_free)(f.go);
                (rt.api.il2cpp_gchandle_free)(f.sr);
            }
        }
    }
}

/// Writes the gun's hold on the monarch into the steed's ability: in progress while it is served,
/// not ready while it cools.
unsafe fn hold_ability(rt: &Runtime, steed: Ptr, m: &Machine, t: &Timing, now: f32) {
    let Some(go) = get_obj(rt, steed, "get_gameObject") else { return };
    for a in crate::nplayer::components_in_children(rt, go, "BuffUnitsSteedAbility") {
        // A little ahead of the clock, so a frame without our tick cannot drop the monarch out.
        let _ = put::<f32>(rt, a, "_abilityActiveTime", if m.busy() { now + 0.2 } else { now - 0.001 });
        let wait = if m.phase == Phase::Overheat { ((t.cool - m.at) / 1000.0) as f32 } else { -0.001 };
        let _ = put::<f32>(rt, a, "_nextActivationTime", now + wait);
    }
}

/// Every pumped frame, before the layer's tick.
pub unsafe fn tick(rt: &Runtime, solo: bool) {
    let mut guard = lock(&ST);
    let st = &mut *guard;
    let pull = PULL.swap(false, Ordering::AcqRel);
    if st.guns.is_empty() {
        return;
    }
    let Some(now) = game_time(rt) else { return };
    // Game time stands still in a pause; a long hitch counts as a quarter second.
    let dt = ((now - st.last).clamp(0.0, 0.25) * 1000.0) as f64;
    st.last = now;
    let steed = if solo { crate::content::ridden_steed(rt) } else { None };
    let gi = steed.and_then(|s| crate::content::field_i32(rt, s, "steedType")).and_then(crate::content::layer_id_of_type).and_then(|id| st.guns.iter().position(|g| g.id == id));
    let on = steed.zip(gi).filter(|(s, _)| st.steed == 0 || st.steed == *s as usize);
    let (Some((steed, gi)), Some(player)) = (on, crate::coop::player(rt, false)) else {
        // Another steed, no steed, or a session: the gun is put away.
        if st.steed != 0 {
            st.machine = Machine::new();
            st.steed = 0;
            crate::layer::drive(None);
        }
        tick_rounds(rt, st, now, !solo);
        tick_fx(rt, st, now, !solo);
        return;
    };
    st.steed = steed as usize;
    let g = &st.guns[gi];
    let len = |n: &str| g.weapon.seq(n).map(|q| q.length_ms()).unwrap_or(0.0);
    let t = Timing { spin_up: len("spin_up"), spin_down: len("spin_down"), overheat_after: g.def.overheat_after_s * 1000.0, cool: g.def.cool_s * 1000.0 };
    let before = st.machine.phase;
    let busy = pull || st.machine.busy();
    let held = busy && (now < st.forced_until || key_held(rt) == Some(true));
    let broken = busy && get::<i32>(rt, player, "get_actionState") != Some(MANUAL_ATTACK);
    let fired = st.machine.step(&t, pull && !broken, held, broken, dt);
    let m = st.machine;
    if m.phase == Phase::SpinUp && before != Phase::SpinUp {
        st.bursts += 1;
        st.broken = None;
        // The game's own standing abilities stop the mount when they start (`_controlMovement`).
        if let Some(mv) = get_obj(rt, player, "get_mover") {
            let mut zero = 0.0f32;
            let _ = invoke_inst(rt, mv, "SetSpeed", &mut [&mut zero as *mut f32 as *mut c_void]);
        }
    }
    if m.phase == Phase::Overheat && before != Phase::Overheat {
        st.overheats += 1;
        let s = format!("overheated after {} rounds in all; cooling {:.1} s", st.shots, t.cool / 1000.0);
        note(st, s);
    }
    if m.phase != Phase::Rest || before != Phase::Rest || pull {
        hold_ability(rt, steed, &m, &t, now);
        crate::layer::drive((m.phase != Phase::Rest).then_some((m.phase.sequence(), m.at as u64)));
    }
    if let Some((from, to)) = fired {
        let emits: Vec<String> = st.guns[gi].weapon.seq("fire").map(|q| q.emits_between(from, to).into_iter().map(String::from).collect()).unwrap_or_default();
        for e in emits {
            if let Err(err) = fire(rt, st, gi, player, &e) {
                st.errors += 1;
                if st.last_error.as_deref() != Some(err.as_str()) {
                    warn!("gun: {err}");
                }
                st.last_error = Some(err);
            }
        }
    }
    tick_rounds(rt, st, now, false);
    tick_fx(rt, st, now, false);
}

// ------------------------------------------------------------------ ctl

/// `{pull?: true, hold_ms?}`: presses the ability key the way the game's input does
/// (`Player.UpdateActionState` with the sprint-pressed flag) and keeps it held; always reports.
pub fn cmd_gun(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    let hold = match req.get("hold_ms") {
        None => 0.0,
        Some(Json::Num(n)) if (0.0..=60000.0).contains(n) => *n,
        Some(_) => return fail("bad_args", "hold_ms must be 0..60000"),
    };
    unsafe {
        let Some(p) = crate::coop::player(rt, crate::coop::is_client(rt)) else { return fail("failed", "no local monarch") };
        if matches!(req.get("pull"), Some(Json::Bool(true))) {
            // No lock held over the call: it runs our own ability hook.
            let now = game_time(rt).unwrap_or(0.0);
            lock(&ST).forced_until = now + hold as f32 / 1000.0;
            let (mut dir, mut start, mut stop, mut pressed, mut double) = (0i32, 0u8, 0u8, 1u8, 0u8);
            let args = &mut [
                &mut dir as *mut i32 as *mut c_void,
                &mut start as *mut u8 as *mut c_void,
                &mut stop as *mut u8 as *mut c_void,
                &mut pressed as *mut u8 as *mut c_void,
                &mut double as *mut u8 as *mut c_void,
            ];
            if let Err(e) = invoke_inst(rt, p, "UpdateActionState", args) {
                return fail("failed", format!("UpdateActionState: {e}"));
            }
        }
        let x = position(rt, p).map(|x| x[0]).unwrap_or(0.0);
        let (greed, walls) = (near_json(rt, "Enemy", x, 10.0), near_json(rt, "Wall", x, 10.0));
        let steed = field_ptr(rt, p, "_steed");
        let flag = |m: &str| steed.and_then(|s| get::<u8>(rt, s, m)).map(|v| v != 0);
        let (ready, progress, key) = (flag("IsManualAttackReady"), flag("IsAbilityInProgress"), key_held(rt));
        let st = lock(&ST);
        let pool = st.arms.as_ref().and_then(|a| pool_of(rt, target(rt, a.bullet))).map(|p| {
            Json::obj()
                .with("name", get_obj(rt, p, "get_gameObject").and_then(|g| obj_name(rt, g)))
                .with("sync", fld::<u8>(rt, p, "sync").map(|v| v != 0))
                .with("total", get::<i32>(rt, p, "get_total"))
                .with("cached", get::<i32>(rt, p, "get_cached"))
                .with("objects", get_obj(rt, p, "get_transform").and_then(|t| get::<i32>(rt, t, "get_childCount")))
        });
        Json::obj()
            .with("guns", st.guns.iter().map(|g| Json::from(g.id.as_str())).collect::<Vec<_>>())
            .with("phase", st.machine.phase.sequence())
            .with("phase_ms", st.machine.at.round())
            .with("heat", (st.machine.heat * 1000.0).round() / 1000.0)
            .with("key_held", key)
            .with("action_state", get::<i32>(rt, p, "get_actionState"))
            .with("ability_ready", ready)
            .with("ability_in_progress", progress)
            .with("bursts", st.bursts)
            .with("shots", st.shots)
            .with("hits", st.hits)
            .with("overheats", st.overheats)
            .with("in_air", st.rounds.len())
            .with("impacts", st.fx.len())
            .with("pool", pool)
            .with("greed_near", greed)
            .with("walls_near", walls)
            .with("errors", st.errors)
            .with("last_error", st.last_error.clone())
            .with("log", st.log.iter().map(|l| Json::from(l.as_str())).collect::<Vec<_>>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Timing = Timing { spin_up: 500.0, spin_down: 500.0, overheat_after: 4000.0, cool: 2500.0 };

    fn run(m: &mut Machine, held: bool, ms: f64, step: f64) -> f64 {
        let (mut t, mut fired) = (0.0, 0.0);
        while t < ms {
            let d = step.min(ms - t);
            if let Some((a, b)) = m.step(&T, false, held, false, d) {
                fired += b - a;
            }
            t += d;
        }
        fired
    }

    #[test]
    fn a_held_key_fires_until_the_gun_overheats() {
        for step in [7.0, 16.0, 250.0] {
            let mut m = Machine::new();
            m.step(&T, true, true, false, 0.0);
            assert_eq!(m.phase, Phase::SpinUp);
            assert_eq!(run(&mut m, true, 499.0, step), 0.0);
            assert!(m.busy());
            let fired = run(&mut m, true, 4100.0, step);
            assert!((fired - 4000.0).abs() < 1e-6, "{fired}");
            assert_eq!(m.phase, Phase::Overheat);
            // Overheated: the trigger does nothing.
            m.step(&T, true, true, false, 1.0);
            assert_eq!(m.phase, Phase::Overheat);
            run(&mut m, true, 2500.0, step);
            assert_eq!((m.phase, m.heat), (Phase::SpinDown, 0.0));
            run(&mut m, false, 500.0, step);
            assert_eq!(m.phase, Phase::Rest);
        }
    }

    #[test]
    fn a_tap_fires_a_short_burst_and_the_heat_carries_over() {
        let mut m = Machine::new();
        m.step(&T, true, false, false, 0.0);
        assert_eq!(run(&mut m, false, 2000.0, 16.0).round(), MIN_FIRE_MS);
        assert_eq!((m.phase, m.heat), (Phase::Rest, 0.0));
        // Two seconds of fire, 0.6 s off (spin down, rest), then hot sooner.
        m.step(&T, true, true, false, 0.0);
        assert!((run(&mut m, true, 2500.0, 10.0) - 2000.0).abs() < 1e-6);
        run(&mut m, false, 600.0, 10.0);
        let heat = m.heat;
        assert!((heat - (0.5 - 600.0 / 2500.0)).abs() < 0.01, "{heat}");
        m.step(&T, true, true, false, 0.0);
        let fired = run(&mut m, true, 6000.0, 10.0);
        assert!(fired < 4000.0 && fired > 2500.0, "{fired}");
    }

    #[test]
    fn leaving_the_attack_state_stops_the_gun_at_once() {
        let mut m = Machine::new();
        m.step(&T, true, true, false, 600.0);
        assert_eq!(m.phase, Phase::Fire);
        assert_eq!(m.step(&T, false, true, true, 16.0), None);
        assert_eq!(m.phase, Phase::SpinDown);
        // The trigger works again while it runs down.
        m.step(&T, true, true, false, 16.0);
        assert_eq!(m.phase, Phase::SpinUp);
        // A paused game (no time passes) changes nothing.
        let at = m.at;
        assert_eq!(m.step(&T, false, true, false, 0.0), None);
        assert_eq!(m.at, at);
    }

    #[test]
    fn rounds_fly_at_the_target_and_stay_flat_without_one() {
        assert_eq!(aim([0.0, 1.0], None, -1.0, 16.0), [-16.0, 0.0]);
        let v = aim([0.0, 0.75], Some([3.0, 0.3]), 1.0, 16.0);
        assert!(v[0] > 15.0 && (v[1] / v[0] + 0.15).abs() < 1e-5, "{v:?}");
        assert!((v[0].hypot(v[1]) - 16.0).abs() < 1e-4);
        // Right below the muzzle: the dive is held to 1 in 2.
        let v = aim([0.0, 0.75], Some([-0.1, 0.0]), -1.0, 16.0);
        assert!((v[1] / v[0] - 0.5).abs() < 1e-5, "{v:?}");
    }

    #[test]
    fn the_example_gun_reads() {
        let (m, e) = crate::config::parse(include_str!("../../../packs/steeds-extra/content/chaingun.toml"));
        assert!(e.is_empty());
        let g = parse_ability(&m).unwrap().unwrap();
        assert_eq!((g.weapon.as_str(), g.projectile.as_str(), g.fire_rate, g.range_px, g.overheat_after_s, g.cool_s), ("chain_gun", "chaingun_bullet", 10.0, 192, 4.0, 2.5));
        let src = include_str!("../../../packs/steeds-extra/content/chaingun_bullet.toml");
        let p = parse_projectile("chaingun_bullet", src).unwrap().unwrap();
        assert_eq!((p.base.as_str(), p.hit_damage, p.can_bounce, p.speed_px, p.impact.as_deref()), ("arrow", 1, false, 512, Some("src/chaingun_impact.toml")));
        assert!(parse_projectile("chaingun_bullet", &src.replace("hit_damage = 1", "hit_damage = -1")).is_err());
        assert_eq!(parse_projectile("x", "[entry]\ntype = \"steed\"\n").unwrap(), None);
        let (bad, _) = crate::config::parse("[ability]\nkind = \"mounted_gun\"\nweapon = \"chain_gun\"\nprojectile = \"b\"\nfire_rate = 10\nrange_px = 0\n");
        assert!(parse_ability(&bad).unwrap_err().contains("range_px"));
    }
}
