//! M6: game rules for N-player co-op and difficulty scaling (docs/design/RULES.md,
//! docs/design/N-PLAYER.md sections 3.5, 4 and 5).
//!
//! Every rule is host-side and only acts while this instance is a kmp host with at least one
//! caught-up client ("a session"). Outside a session every hook calls the game unchanged, so solo
//! play and vanilla behave exactly as before.
//!
//! - Any crown lost loses: `Kingdom.GetCrownsLeft` (2 callers, both in `Enemy.HandleCrownLoss`,
//!   the game's own lose decision) answers 0 when any monarch's crown is gone, so the game's own
//!   lose path and outcome selection run. The answer is never above vanilla's, so the rule can
//!   only add losses. NOT done: game over on clients. Live (M6 run 2) the host lost but
//!   `Game.SendLoseToClient` ran 0 times and no client lost; the static dump has no caller of it.
//! - All aboard to sail: `BoatSailPosition.CanPay` postfix; every monarch (host, P2, P3+) must be
//!   within the sail point's pay distance.
//! - Dog for the host only: `DogSpawn.OnTriggerEnter2D` prefix ignores a coin not thrown by the
//!   host (P3+ always; P2 too unless `rules.extras_host_only = false`). Steeds stay vanilla for
//!   everyone, special steeds included (Stephen's correction 2026-12-11, STATUS.md).
//! - Difficulty: `EnemyManager.AddEnemies` prefix multiplies the per-category wave multiplier by
//!   a factor of the player count; `EnemyManager.GetEnemies` is wrapped to log each wave built.
//!
//! Hook bodies run in `catch_unwind`; trampolines and game calls the hook makes on purpose stay
//! outside it or go through `il2cpp_runtime_invoke` (which returns managed exceptions as values).

use crate::config::Value;
use crate::coop::{field_addr, invoke_inst, lock, player, pos_x, Sess, ACS, NET};
use crate::ctl::{self, Command};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::tick_ms;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

// ------------------------------------------------------------------ config (pure)

/// `[rules]` and `[difficulty]` in kmp.toml (host side; clients ignore them).
#[derive(Clone, Debug, PartialEq)]
pub struct RulesConfig {
    /// Lose when any monarch's crown is lost (vanilla co-op: only when both are).
    pub any_crown_loss: bool,
    /// The boat sails only when every monarch is at the sail point.
    pub all_aboard: bool,
    /// Dog for the host only. false keeps vanilla P2's dog; P3+ never get one. Steeds are not affected.
    pub extras_host_only: bool,
    /// Scale Greed waves with the player count.
    pub difficulty: bool,
    /// Player count that plays vanilla waves (vanilla co-op = 2).
    pub baseline_players: i64,
    /// Extra wave size per player above the baseline: trolls, tough trolls, squids, knights,
    /// lurkers, ogres, archers.
    pub wave_per_extra_player: f64,
    /// The same for bosses, killer bosses, gauntlet bosses and crushers.
    pub boss_per_extra_player: f64,
    /// The same for crown stealers and bosses with stealers (default 0: every extra crown is
    /// already an extra way to lose).
    pub stealer_per_extra_player: f64,
    /// Cap on any factor.
    pub max_multiplier: f64,
}

impl Default for RulesConfig {
    fn default() -> Self {
        RulesConfig {
            any_crown_loss: true,
            all_aboard: true,
            extras_host_only: true,
            difficulty: true,
            baseline_players: 2,
            wave_per_extra_player: 0.25,
            boss_per_extra_player: 0.15,
            stealer_per_extra_player: 0.0,
            max_multiplier: 2.0,
        }
    }
}

pub const DEFAULT_TEXT: &str = "\n[rules]\n\
# Host-side co-op rules (kmp sessions only; solo play is untouched).\n\
any_crown_loss = true\n\
all_aboard = true\n\
# Dog for the host only (false: vanilla P2 keeps its dog; P3+ never get one). Steeds stay vanilla.\n\
extras_host_only = true\n\
\n[difficulty]\n\
# Greed waves grow with players above baseline_players: factor = min(1 + per_extra * extra, max_multiplier).\n\
enabled = true\n\
baseline_players = 2\n\
wave_per_extra_player = 0.25\n\
boss_per_extra_player = 0.15\n\
stealer_per_extra_player = 0.0\n\
max_multiplier = 2.0\n";

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) if f.is_finite() => Some(*f),
        _ => None,
    }
}

impl RulesConfig {
    pub fn is_key(k: &str) -> bool {
        k.starts_with("rules.") || k.starts_with("difficulty.")
    }

    /// Applies one `section.key`; false if the key is unknown or the value mistyped/out of range.
    pub fn apply(&mut self, k: &str, v: &Value) -> bool {
        let per = |v: &Value| num(v).filter(|x| (0.0..=5.0).contains(x));
        match (k, v) {
            ("rules.any_crown_loss", Value::Bool(b)) => self.any_crown_loss = *b,
            ("rules.all_aboard", Value::Bool(b)) => self.all_aboard = *b,
            ("rules.extras_host_only", Value::Bool(b)) => self.extras_host_only = *b,
            ("difficulty.enabled", Value::Bool(b)) => self.difficulty = *b,
            ("difficulty.baseline_players", Value::Int(i)) if (1..=64).contains(i) => self.baseline_players = *i,
            ("difficulty.wave_per_extra_player", v) => match per(v) {
                Some(x) => self.wave_per_extra_player = x,
                None => return false,
            },
            ("difficulty.boss_per_extra_player", v) => match per(v) {
                Some(x) => self.boss_per_extra_player = x,
                None => return false,
            },
            ("difficulty.stealer_per_extra_player", v) => match per(v) {
                Some(x) => self.stealer_per_extra_player = x,
                None => return false,
            },
            ("difficulty.max_multiplier", v) => match num(v).filter(|x| (1.0..=10.0).contains(x)) {
                Some(x) => self.max_multiplier = x,
                None => return false,
            },
            _ => return false,
        }
        true
    }

    /// The `[difficulty]` part, for the core players service.
    pub fn difficulty_params(&self) -> crate::players::Difficulty {
        crate::players::Difficulty {
            enabled: self.difficulty,
            baseline_players: self.baseline_players,
            wave_per_extra_player: self.wave_per_extra_player,
            boss_per_extra_player: self.boss_per_extra_player,
            stealer_per_extra_player: self.stealer_per_extra_player,
            max_multiplier: self.max_multiplier,
        }
    }

    pub fn json(&self) -> Json {
        Json::obj()
            .with("any_crown_loss", self.any_crown_loss)
            .with("all_aboard", self.all_aboard)
            .with("extras_host_only", self.extras_host_only)
            .with("difficulty", self.difficulty)
            .with("baseline_players", self.baseline_players)
            .with("wave_per_extra_player", self.wave_per_extra_player)
            .with("boss_per_extra_player", self.boss_per_extra_player)
            .with("stealer_per_extra_player", self.stealer_per_extra_player)
            .with("max_multiplier", self.max_multiplier)
    }
}

// ------------------------------------------------------------------ formulas (pure)

pub use crate::players::{category_of_name, factor_for, Cat, Factors, BOSS_TYPES, REGULAR_TYPES, STEALER_TYPES};

/// Wave factors for `players` (host included): the core players service's maths
/// (`players::factors`, moved there unchanged in R4a) on this config's `[difficulty]`.
pub fn factors(c: &RulesConfig, players: i64) -> Factors {
    crate::players::factors(&c.difficulty_params(), players)
}

/// The any-crown rule's `GetCrownsLeft`: one entry per active monarch (true = wears its crown),
/// and how many dropped crowns lie on the ground un-held by a foe. A monarch without a crown is
/// still in play while a dropped crown waits for it; once more monarchs lack a crown than crowns
/// lie on the ground, a crown is gone and the answer is 0, which makes the game's own
/// `HandleCrownLoss` lose. Otherwise every crown is still in play: the monarch count.
pub fn crowns_left(has_crown: &[bool], grounded: usize) -> i32 {
    let missing = has_crown.iter().filter(|h| !**h).count();
    if missing > grounded {
        0
    } else {
        has_crown.len() as i32
    }
}

/// What the hook returns: our count, never above vanilla's (a loss vanilla would declare, 0, or
/// the co-op challenge's `<= 1`, is kept).
pub fn combine_crowns(vanilla: i32, ours: i32) -> i32 {
    ours.min(vanilla.max(0))
}

/// All-aboard: every monarch's x within `pay_distance` of the sail point.
pub fn all_in_range(sail_x: f32, pay_distance: f32, xs: &[Option<f32>]) -> bool {
    xs.iter().all(|x| matches!(x, Some(x) if (x - sail_x).abs() < pay_distance))
}

/// What the dog trigger does with a coin from `dropper`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dropper {
    Host,
    RealP2,
    /// A P3+ monarch (host-side Pk).
    Extra,
    Other,
}

pub fn dog_allows(d: Dropper, extras_host_only: bool) -> bool {
    match d {
        Dropper::Host | Dropper::Other => true,
        Dropper::RealP2 => !extras_host_only,
        Dropper::Extra => false,
    }
}

// ------------------------------------------------------------------ runtime state

static CFG: Mutex<Option<RulesConfig>> = Mutex::new(None);
/// ctl probes: call the original CanPay without the rule.
static CANPAY_BYPASS: AtomicBool = AtomicBool::new(false);
pub static INSTALLED: AtomicBool = AtomicBool::new(false);

/// EnemyType value -> category, resolved by name at install.
static CATS: Mutex<Vec<(i32, Cat, String)>> = Mutex::new(Vec::new());

pub static C_CROWNS_CALLS: AtomicU64 = AtomicU64::new(0);
pub static C_CROWNS_OVERRIDE: AtomicU64 = AtomicU64::new(0);
pub static C_BOAT_BLOCKED: AtomicU64 = AtomicU64::new(0);
pub static C_DOG_BLOCKED: AtomicU64 = AtomicU64::new(0);
pub static C_ADD_SCALED: AtomicU64 = AtomicU64::new(0);
pub static C_WAVES: AtomicU64 = AtomicU64::new(0);
static LAST_CROWNS: Mutex<String> = Mutex::new(String::new());
static LAST_WAVE: Mutex<String> = Mutex::new(String::new());
static LAST_BOAT: Mutex<String> = Mutex::new(String::new());
static LAST_BOAT_KEY: Mutex<String> = Mutex::new(String::new());
/// (category, multiplier in, factor) per AddEnemies call of the wave being built.
static WAVE_ADDS: Mutex<Vec<(i32, f32, f64)>> = Mutex::new(Vec::new());

pub fn cfg() -> RulesConfig {
    lock(&CFG).clone().unwrap_or_default()
}

/// Host with at least one caught-up client: (players incl. host, admitted client slots).
fn session() -> Option<(i64, Vec<u8>)> {
    let g = lock(&NET);
    let n = g.as_ref()?;
    if !matches!(n.sess, Sess::Host(_)) || n.np.caught.is_empty() {
        return None;
    }
    let mut slots: Vec<u8> = n.np.admitted.iter().filter_map(|p| n.np.slots.get(p).copied()).collect();
    slots.sort_unstable();
    Some((1 + n.np.caught.len() as i64, slots))
}

/// Players counted for the wave factor: forced (tests), else the core players service's count
/// (fed by the multiplayer mod: the live session, else 1).
fn wave_players() -> i64 {
    crate::players::players().wave_players()
}

/// Sets the runtime config and hands its `[difficulty]` to the players service.
fn set_cfg(c: RulesConfig) {
    crate::players::players().set_difficulty(c.difficulty_params());
    *lock(&CFG) = Some(c);
}

fn cat_of(ty: i32) -> Cat {
    lock(&CATS).iter().find(|c| c.0 == ty).map(|c| c.1).unwrap_or(Cat::Other)
}

fn type_name(ty: i32) -> String {
    lock(&CATS).iter().find(|c| c.0 == ty).map(|c| c.2.clone()).unwrap_or_else(|| format!("#{ty}"))
}

// ------------------------------------------------------------------ game access (main thread)

pub(crate) unsafe fn managers_field(rt: &Runtime, name: &str) -> Option<Ptr> {
    let k = rt.class(ACS, "", "Managers")?;
    let m = rt.method(k, "get_Inst", 0).and_then(|m| rt.invoke(m, std::ptr::null_mut(), &mut []).ok()).filter(|p| !p.is_null())?;
    rt.get_field::<Ptr>(m, name).filter(|p| !p.is_null())
}

pub(crate) unsafe fn find_objects(rt: &Runtime, class: &str) -> Vec<Ptr> {
    let Some(k) = rt.class(ACS, "", class) else { return vec![] };
    let Some(t) = rt.type_object(k) else { return vec![] };
    let Some(ok) = rt.class("UnityEngine.CoreModule.dll", "UnityEngine", "Object") else { return vec![] };
    let Some(m) = rt.methods_named(ok, "FindObjectsOfType", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)) else { return vec![] };
    let Ok(arr) = rt.invoke(m, std::ptr::null_mut(), &mut [t]) else { return vec![] };
    array_items(rt, arr, 2000)
}

pub(crate) unsafe fn array_items(rt: &Runtime, arr: Ptr, max: usize) -> Vec<Ptr> {
    if arr.is_null() {
        return vec![];
    }
    let n = (rt.api.il2cpp_array_length)(arr) as usize;
    (0..n.min(max)).map(|i| *((arr as usize + 0x20 + i * 8) as *const Ptr)).filter(|p| !p.is_null()).collect()
}

unsafe fn bool_call(rt: &Runtime, obj: Ptr, method: &str) -> Option<bool> {
    invoke_inst(rt, obj, method, &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0)
}

unsafe fn game_object(rt: &Runtime, comp: Ptr) -> Option<Ptr> {
    invoke_inst(rt, comp, "get_gameObject", &mut []).ok().filter(|p| !p.is_null())
}

unsafe fn active(rt: &Runtime, comp: Ptr) -> bool {
    game_object(rt, comp).and_then(|g| bool_call(rt, g, "get_activeInHierarchy")).unwrap_or(false)
}

unsafe fn has_crown(rt: &Runtime, p: Ptr) -> Option<bool> {
    bool_call(rt, p, "get_hasCrown")
}

/// Every monarch the rules count, by global slot: host 0, real P2 1 (if a client holds it),
/// host-side Pk for admitted slots >= 2.
unsafe fn monarchs(rt: &Runtime, slots: &[u8]) -> Vec<(u8, Ptr)> {
    let mut v = Vec::new();
    if let Some(p) = player(rt, false) {
        v.push((0, p));
    }
    if slots.contains(&1) {
        if let Some(p) = player(rt, true) {
            v.push((1, p));
        }
    }
    for (s, p) in crate::nplayer::pk_list() {
        if slots.contains(&s) {
            v.push((s, p));
        }
    }
    v
}

struct CrownInfo {
    obj: Ptr,
    x: Option<f32>,
    held_by_foe: bool,
    owner: Ptr,
    active: bool,
    ty: i32,
}

unsafe fn crowns(rt: &Runtime) -> Vec<CrownInfo> {
    find_objects(rt, "Crown")
        .into_iter()
        .map(|c| CrownInfo {
            obj: c,
            x: pos_x(rt, c),
            held_by_foe: bool_call(rt, c, "get_heldByFoe").unwrap_or(false),
            owner: invoke_inst(rt, c, "get_owningPlayer", &mut []).unwrap_or(std::ptr::null_mut()),
            active: active(rt, c),
            ty: rt.get_field::<i32>(c, "crownType").unwrap_or(-1),
        })
        .collect()
}

/// A dropped crown that still counts: active, a regular crown, not held by a foe.
fn grounded(c: &CrownInfo) -> bool {
    c.active && !c.held_by_foe && c.ty == 0
}

fn slot_name(rt: &Runtime, owner: Ptr, ms: &[(u8, Ptr)]) -> String {
    let _ = rt;
    if owner.is_null() {
        return "none".into();
    }
    ms.iter().find(|m| m.1 == owner).map(|m| format!("slot{}", m.0)).unwrap_or_else(|| "other".into())
}

// ------------------------------------------------------------------ hooks

macro_rules! tramp {
    ($slot:ident, $ty:ty) => {
        std::mem::transmute::<usize, $ty>($slot.load(Ordering::Acquire))
    };
}

static T_CROWNS: AtomicUsize = AtomicUsize::new(0);
static T_CANPAY: AtomicUsize = AtomicUsize::new(0);
static T_ADD: AtomicUsize = AtomicUsize::new(0);
static T_GETEN: AtomicUsize = AtomicUsize::new(0);
static T_DOG: AtomicUsize = AtomicUsize::new(0);
static T_LOSE_SEND: AtomicUsize = AtomicUsize::new(0);
static T_LOSE_RECV: AtomicUsize = AtomicUsize::new(0);
/// Observation only: the game's own lose RPC (host `SendLoseToClient`, client `Recv_ClientsideLose`).
static C_LOSE_SENT: AtomicUsize = AtomicUsize::new(0);
static C_LOSE_RECV: AtomicUsize = AtomicUsize::new(0);

type CrownsFn = unsafe extern "C-unwind" fn(Ptr, *const c_void) -> i32;
type CanPayFn = unsafe extern "C-unwind" fn(Ptr, Ptr, *const c_void) -> u8;
type AddFn = unsafe extern "C-unwind" fn(Ptr, i32, Ptr, i32, f32, Ptr, *mut Ptr, *const c_void);
type GetEnFn = unsafe extern "C-unwind" fn(Ptr, Ptr, i32, i32, i32, u8, *const c_void) -> Ptr;
type ObjArgFn = unsafe extern "C-unwind" fn(Ptr, Ptr, *const c_void);
type VoidFn = unsafe extern "C-unwind" fn(Ptr, *const c_void);

/// Host: when `Game.Lose` ran in a session (tick ms), and whether the clients were told.
static LOSE_AT: AtomicU64 = AtomicU64::new(0);
static LOSE_RELAYED: AtomicBool = AtomicBool::new(false);
static LOSE_RELAYED_AT: AtomicU64 = AtomicU64::new(0);
static T_LOSE: AtomicUsize = AtomicUsize::new(0);
static C_LOSE_OP_SENT: AtomicUsize = AtomicUsize::new(0);
static C_LOSE_OP_RECV: AtomicUsize = AtomicUsize::new(0);
static C_LOSE_DEDUPED: AtomicUsize = AtomicUsize::new(0);
/// Seconds after the host's `Game.Lose` without the game's own `SendLoseToClient` before the
/// host tells the clients itself (vanilla sends it from `Game.Run` after the crown-loss sequence).
const LOSE_BACKSTOP_MS: u64 = 5_000;

type LoseFn = unsafe extern "C-unwind" fn(Ptr, u8, *const c_void);

/// Host: `Game.Lose(inCave)`. Observation + the backstop timer for telling every client.
unsafe extern "C-unwind" fn h_lose(this: Ptr, in_cave: u8, mi: *const c_void) {
    tramp!(T_LOSE, LoseFn)(this, in_cave, mi);
    let _ = catch_unwind(|| {
        // The game's Run sends SendLoseToClient from inside Lose's signal (it logs first), so a
        // relay in the last seconds already covered this loss.
        let recent = tick_ms().saturating_sub(LOSE_RELAYED_AT.load(Ordering::Acquire)) < 10_000;
        if session().is_some() && !recent {
            LOSE_AT.store(tick_ms().max(1), Ordering::Release);
            LOSE_RELAYED.store(false, Ordering::Release);
            info!("rules: host Game.Lose(inCave={in_cave}) in a session; clients get game over from SendLoseToClient (backstop {} s)", LOSE_BACKSTOP_MS / 1000);
        }
    });
}

/// Host: the game's own lose broadcast (`Game.Run`, after the crown-loss sequence). Vanilla
/// sends the static RPC to "the client"; the router broadcasts it to every caught-up peer. The
/// kmp `OP_LOSE` goes to the same peers so a client that missed the RPC still loses (clients
/// dedupe on `HasLost`).
unsafe extern "C-unwind" fn h_lose_send(this: Ptr, mi: *const c_void) {
    let n = C_LOSE_SENT.fetch_add(1, Ordering::Relaxed) + 1;
    let _ = catch_unwind(|| info!("rules: host Game.SendLoseToClient #{n} (game over goes to clients)"));
    tramp!(T_LOSE_SEND, VoidFn)(this, mi);
    let _ = catch_unwind(|| relay_lose("SendLoseToClient"));
}

fn relay_lose(why: &str) {
    if session().is_none() {
        return;
    }
    LOSE_RELAYED.store(true, Ordering::Release);
    LOSE_RELAYED_AT.store(tick_ms(), Ordering::Release);
    let peers = crate::nplayer::ctrl_to_caught(vec![crate::nplayer::OP_LOSE]);
    C_LOSE_OP_SENT.fetch_add(peers, Ordering::Relaxed);
    info!("rules: OP_LOSE ({why}) sent to {peers} caught-up peer(s)");
}

/// Host main-thread tick: the backstop when the game never sent its lose RPC.
pub fn tick_host() {
    let at = LOSE_AT.load(Ordering::Acquire);
    if at == 0 || LOSE_RELAYED.load(Ordering::Acquire) || tick_ms().saturating_sub(at) < LOSE_BACKSTOP_MS {
        return;
    }
    LOSE_AT.store(0, Ordering::Release);
    warn!("rules: {} s after Game.Lose the game has not sent SendLoseToClient; telling the clients", LOSE_BACKSTOP_MS / 1000);
    relay_lose("backstop");
}

/// Client main thread: the host said game over (kmp `OP_LOSE`). Runs the game's own client lose
/// (`Game.Recv_ClientsideLose`: HideMenu + the Run lose signal) unless it already lost.
pub unsafe fn client_lose(rt: &Runtime) {
    C_LOSE_OP_RECV.fetch_add(1, Ordering::Relaxed);
    let Some(g) = managers_field(rt, "game") else {
        warn!("rules: OP_LOSE: no Game");
        return;
    };
    if has_lost(rt) == Some(true) {
        info!("rules: OP_LOSE: already lost (the game's own RPC came first)");
        return;
    }
    let r = invoke_inst(rt, g, "Recv_ClientsideLose", &mut []);
    info!("rules: OP_LOSE: Recv_ClientsideLose {:?}; has_lost now {:?}", r.map(|_| ()), has_lost(rt));
}

/// Client: the game's lose RPC; a second one (after OP_LOSE) is dropped so the Run signal fires once.
unsafe extern "C-unwind" fn h_lose_recv(this: Ptr, mi: *const c_void) {
    let n = C_LOSE_RECV.fetch_add(1, Ordering::Relaxed) + 1;
    let dup = catch_unwind(|| {
        let lost = crate::shared().and_then(|s| has_lost(&s.rt)) == Some(true);
        info!("rules: client Game.Recv_ClientsideLose #{n} (host said game over; already lost {lost})");
        lost
    })
    .unwrap_or(false);
    if dup {
        C_LOSE_DEDUPED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    tramp!(T_LOSE_RECV, VoidFn)(this, mi);
}

/// The any-crown rule's answer, or None (vanilla) outside a session or with the rule off.
unsafe fn decide_crowns(rt: &Runtime, vanilla: i32) -> Option<i32> {
    if !cfg().any_crown_loss {
        return None;
    }
    let (_, slots) = session()?;
    let ms = monarchs(rt, &slots);
    if ms.is_empty() {
        return None;
    }
    let has: Vec<bool> = ms.iter().map(|m| has_crown(rt, m.1).unwrap_or(true)).collect();
    let cs = crowns(rt);
    let ground = cs.iter().filter(|c| grounded(c)).count();
    let ours = combine_crowns(vanilla, crowns_left(&has, ground));
    let per: Vec<String> = ms.iter().zip(&has).map(|(m, h)| format!("slot{}={}", m.0, if *h { "crown" } else { "none" })).collect();
    let cdesc: Vec<String> = cs
        .iter()
        .map(|c| format!("x={:.1} type={} foe={} active={} owner={}", c.x.unwrap_or(f32::NAN), c.ty, c.held_by_foe, c.active, slot_name(rt, c.owner, &ms)))
        .collect();
    let line = format!("GetCrownsLeft vanilla={vanilla} ours={ours}: monarchs [{}], grounded {ground}, crowns [{}]", per.join(" "), cdesc.join("; "));
    info!("rules: {line}");
    *lock(&LAST_CROWNS) = line;
    if ours != vanilla {
        C_CROWNS_OVERRIDE.fetch_add(1, Ordering::Relaxed);
    }
    Some(ours)
}

unsafe extern "C-unwind" fn h_crowns(this: Ptr, mi: *const c_void) -> i32 {
    let vanilla = tramp!(T_CROWNS, CrownsFn)(this, mi);
    C_CROWNS_CALLS.fetch_add(1, Ordering::Relaxed);
    let r = catch_unwind(|| crate::shared().and_then(|s| decide_crowns(&s.rt, vanilla)));
    match r {
        Ok(Some(v)) => v,
        _ => vanilla,
    }
}

/// Sail point x (position + pay point offset) and pay distance of a `BoatSailPosition`.
unsafe fn sail_point(rt: &Runtime, bsp: Ptr) -> Option<(f32, f32)> {
    let x = pos_x(rt, bsp)?;
    let off = field_addr(rt, bsp, "playerPayPointOffset").map(|a| *(a as *const f32)).unwrap_or(0.0);
    let d = field_addr(rt, bsp, "playerPayDistance").map(|a| *(a as *const f32))?;
    Some((x + off, d))
}

/// All-aboard check: Some(false) blocks the sail.
unsafe fn boat_rule(rt: &Runtime, bsp: Ptr) -> Option<bool> {
    if !cfg().all_aboard {
        return None;
    }
    let (_, slots) = session()?;
    let (sx, d) = sail_point(rt, bsp)?;
    let ms = monarchs(rt, &slots);
    let xs: Vec<Option<f32>> = ms.iter().map(|m| pos_x(rt, m.1)).collect();
    let ok = all_in_range(sx, d, &xs);
    let desc: Vec<String> = ms.iter().zip(&xs).map(|(m, x)| format!("slot{}:{:.1}", m.0, x.map(|x| (x - sx).abs()).unwrap_or(f32::NAN))).collect();
    let line = format!("all-aboard {}: sail x {sx:.1}, pay distance {d:.1}, distances [{}]", if ok { "ok" } else { "BLOCKED" }, desc.join(" "));
    // CanPay runs every frame near the sail point: log only when who is out of range changes.
    let out: Vec<u8> = ms.iter().zip(&xs).filter(|(_, x)| !all_in_range(sx, d, &[**x])).map(|(m, _)| m.0).collect();
    let key = format!("{:x} {out:?}", bsp as usize);
    {
        let mut k = lock(&LAST_BOAT_KEY);
        if *k != key {
            info!("rules: {line}");
            *k = key;
        }
    }
    *lock(&LAST_BOAT) = line;
    if !ok {
        C_BOAT_BLOCKED.fetch_add(1, Ordering::Relaxed);
    }
    Some(ok)
}

unsafe extern "C-unwind" fn h_canpay(this: Ptr, p: Ptr, mi: *const c_void) -> u8 {
    let r = tramp!(T_CANPAY, CanPayFn)(this, p, mi);
    if r == 0 || CANPAY_BYPASS.load(Ordering::Acquire) {
        return r;
    }
    match catch_unwind(|| crate::shared().and_then(|s| boat_rule(&s.rt, this))) {
        Ok(Some(false)) => 0,
        _ => r,
    }
}

unsafe extern "C-unwind" fn h_add(this: Ptr, ty: i32, curve: Ptr, day: i32, mult: f32, list: Ptr, log: *mut Ptr, mi: *const c_void) {
    // The threat director applies the whole capped product itself for this call (one applier,
    // DIFFICULTY.md §7.3): pass its multiplier through unchanged.
    if crate::director::owns_add() {
        return tramp!(T_ADD, AddFn)(this, ty, curve, day, mult, list, log, mi);
    }
    let f = catch_unwind(|| {
        let f = crate::players::players().wave_factor(cat_of(ty));
        lock(&WAVE_ADDS).push((ty, mult, f));
        f
    })
    .unwrap_or(1.0);
    let m = if f != 1.0 && mult.is_finite() {
        C_ADD_SCALED.fetch_add(1, Ordering::Relaxed);
        (mult as f64 * f) as f32
    } else {
        mult
    };
    tramp!(T_ADD, AddFn)(this, ty, curve, day, m, list, log, mi)
}

/// (count, per-type counts) of a `List<EnemyBlueprint>`.
unsafe fn blueprint_counts(rt: &Runtime, list: Ptr) -> (usize, Vec<(String, usize)>) {
    let size = rt.get_field::<i32>(list, "_size").unwrap_or(0).max(0) as usize;
    let items = rt.get_field::<Ptr>(list, "_items").unwrap_or(std::ptr::null_mut());
    let mut per: Vec<(i32, usize)> = Vec::new();
    for bp in array_items(rt, items, size.min(5000)) {
        let ty = rt.get_field::<i32>(bp, "type").unwrap_or(-1);
        match per.iter_mut().find(|x| x.0 == ty) {
            Some(x) => x.1 += 1,
            None => per.push((ty, 1)),
        }
    }
    per.sort_unstable();
    (size, per.into_iter().map(|(t, n)| (type_name(t), n)).collect())
}

unsafe fn wave_name(rt: &Runtime, wave: Ptr) -> String {
    invoke_inst(rt, wave, "get_name", &mut []).ok().and_then(|s| rt.read_string(s)).unwrap_or_default()
}

unsafe extern "C-unwind" fn h_geten(this: Ptr, wave: Ptr, td: i32, md: i32, days: i32, logs: u8, mi: *const c_void) -> Ptr {
    let _ = catch_unwind(|| lock(&WAVE_ADDS).clear());
    let r = tramp!(T_GETEN, GetEnFn)(this, wave, td, md, days, logs, mi);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        C_WAVES.fetch_add(1, Ordering::Relaxed);
        let Some(s) = crate::shared() else { return };
        let rt = &s.rt;
        let n = wave_players();
        let f = crate::players::players().wave_factors();
        let adds = std::mem::take(&mut *lock(&WAVE_ADDS));
        let scaled: Vec<String> = adds.iter().filter(|a| a.2 != 1.0).map(|a| format!("{} {:.2}x{:.2}", type_name(a.0), a.1, a.2)).collect();
        let (count, per) = if r.is_null() { (0, vec![]) } else { blueprint_counts(rt, r) };
        let per: Vec<String> = per.iter().map(|(t, n)| format!("{t}={n}")).collect();
        let line = format!(
            "wave '{}' day {td} (mult day {md}, island day {days}) players {n}: factors regular {:.2} boss {:.2} stealer {:.2}; scaled [{}] -> {count} enemies [{}]",
            wave_name(rt, wave),
            f.regular,
            f.boss,
            f.stealer,
            scaled.join(", "),
            per.join(" ")
        );
        info!("rules: {line}");
        *lock(&LAST_WAVE) = line;
    }));
    r
}

/// Who threw the coin that hit a dog spawn.
unsafe fn coin_dropper(rt: &Runtime, other: Ptr) -> Dropper {
    let Some(k) = rt.class(ACS, "", "DroppableCurrency") else { return Dropper::Other };
    let Some(t) = rt.type_object(k) else { return Dropper::Other };
    let Ok(dc) = invoke_inst(rt, other, "GetComponent", &mut [t]) else { return Dropper::Other };
    if dc.is_null() {
        return Dropper::Other;
    }
    let Some(d) = rt.get_field::<Ptr>(dc, "dropper").filter(|p| !p.is_null()) else { return Dropper::Other };
    if player(rt, false).and_then(|p| game_object(rt, p)) == Some(d) {
        return Dropper::Host;
    }
    if player(rt, true).and_then(|p| game_object(rt, p)) == Some(d) {
        return Dropper::RealP2;
    }
    for (_, p) in crate::nplayer::pk_list() {
        if game_object(rt, p) == Some(d) {
            return Dropper::Extra;
        }
    }
    Dropper::Other
}

/// `DogSpawn.OnTriggerEnter2D(Collider2D)`: the host-side trigger that frees a dog for the player
/// whose coin hit it (P2 if the coin's dropper is playerTwo, else P1). Skipped for a coin the rule
/// does not allow, before the trigger disables its collider, so the spawn stays usable.
unsafe extern "C-unwind" fn h_dog(this: Ptr, other: Ptr, mi: *const c_void) {
    let skip = catch_unwind(|| {
        session()?;
        let s = crate::shared()?;
        let d = coin_dropper(&s.rt, other);
        let allow = dog_allows(d, cfg().extras_host_only);
        if !allow {
            info!("rules: dog spawn ignored a coin from {d:?} (dog is host only)");
        }
        Some(!allow)
    });
    if let Ok(Some(true)) = skip {
        C_DOG_BLOCKED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    tramp!(T_DOG, ObjArgFn)(this, other, mi)
}

// ------------------------------------------------------------------ install

unsafe fn enum_values(rt: &Runtime, class: &str, names: &[&str]) -> Vec<(i32, String)> {
    let Some(k) = rt.class(ACS, "", class) else { return vec![] };
    let mut out = Vec::new();
    for n in names {
        if let Some(v) = rt.get_static_field::<i32>(k, n) {
            out.push((v, n.to_string()));
        } else {
            warn!("rules: {class}.{n} not found");
        }
    }
    out
}

pub unsafe fn install(rt: &Runtime, initial: &RulesConfig) -> Vec<String> {
    set_cfg(initial.clone());
    let mut cats = Vec::new();
    for (names, cat) in [(&REGULAR_TYPES[..], Cat::Regular), (&BOSS_TYPES[..], Cat::Boss), (&STEALER_TYPES[..], Cat::Stealer)] {
        for (v, n) in enum_values(rt, "EnemyType", names) {
            cats.push((v, cat, n));
        }
    }
    // Names for the log only.
    for (v, n) in enum_values(rt, "EnemyType", &["Object"]) {
        cats.push((v, Cat::Other, n));
    }
    info!("rules: EnemyType categories resolved: {}", cats.iter().map(|c| format!("{}={}:{:?}", c.2, c.0, c.1)).collect::<Vec<_>>().join(" "));
    *lock(&CATS) = cats;

    let mut report = Vec::new();
    let mut hook = |cname: &str, method: &str, argc: i32, h: usize, slot: &'static AtomicUsize| {
        let m = rt.class(ACS, "", cname).and_then(|k| rt.method(k, method, argc));
        let ptr = m.and_then(|m| rt.method_pointer(m)).filter(|p| rt.in_module(*p));
        match ptr {
            Some(p) => match crate::detour::hook(p, crate::mods::COOP_RULES, h, slot) {
                Ok(hk) => {
                    let line = format!("{cname}.{method} at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
                    info!("rules: hooked {line}");
                    report.push(line);
                }
                Err(e) => error!("rules: cannot hook {cname}.{method}: {e} (rule off)"),
            },
            None => error!("rules: {cname}.{method}/{argc} not found (rule off)"),
        }
    };
    hook("Kingdom", "GetCrownsLeft", 0, h_crowns as *const () as usize, &T_CROWNS);
    hook("BoatSailPosition", "CanPay", 1, h_canpay as *const () as usize, &T_CANPAY);
    hook("EnemyManager", "AddEnemies", 6, h_add as *const () as usize, &T_ADD);
    hook("EnemyManager", "GetEnemies", 5, h_geten as *const () as usize, &T_GETEN);
    hook("DogSpawn", "OnTriggerEnter2D", 1, h_dog as *const () as usize, &T_DOG);
    hook("Game", "Lose", 1, h_lose as *const () as usize, &T_LOSE);
    hook("Game", "SendLoseToClient", 0, h_lose_send as *const () as usize, &T_LOSE_SEND);
    hook("Game", "Recv_ClientsideLose", 0, h_lose_recv as *const () as usize, &T_LOSE_RECV);
    INSTALLED.store(true, Ordering::Release);
    report
}

/// `coop-rules` (ECOSYSTEM R4): the M6 host rules and the player-count wave factor applied to
/// vanilla waves (pass-through outside a hosted session). Needs `multiplayer`.
pub struct CoopRulesMod;

impl crate::mods::Mod for CoopRulesMod {
    fn id(&self) -> &'static str {
        crate::mods::COOP_RULES
    }
    fn deps(&self) -> &'static [crate::mods::Dep] {
        const D: [crate::mods::Dep; 1] = [crate::mods::Dep::on(crate::mods::MULTIPLAYER)];
        &D
    }
    unsafe fn on_load(&self, cx: &crate::mods::LoadCx) -> Result<crate::mods::Loaded, String> {
        install(cx.rt, &cx.cfg.rules);
        Ok(crate::mods::Loaded::On)
    }
    fn register_commands(&self) {
        register_commands();
    }
}

// ------------------------------------------------------------------ ctl commands

fn err(e: impl Into<String>) -> Json {
    Json::obj().with("ok", false).with("error", e.into())
}

fn register_commands() {
    for c in [
        Command { name: "rules", main_thread: true, handler: cmd_rules, help: "{set?:{key:value}, force_n?}: M6 rules state (config, session players, wave factors, crowns, has_lost, counters); set changes the runtime config (keys as in kmp.toml without the section)" },
        Command { name: "wavecalc", main_thread: true, handler: cmd_wavecalc, help: "{players?:[1,3], name?, director?:{n?, tier?, power?}}: builds the same wave with EnemyManager.GetEnemies for each player count (no spawn) and lists the enemies per type; with director (mod on) prices tonight's scheduled wave with the threat director's product and shows the plan it would make (dry run)" },
        Command { name: "wavespawn", main_thread: true, handler: cmd_wavespawn, help: "{name?}: spawns a wave now (EnemyManager.SpawnWaveImmediate; debug wave or the named/first regular wave)" },
        Command { name: "crownloss", main_thread: true, handler: cmd_crownloss, help: "{slot, phase: drop|steal}: host only. drop = the slot's monarch loses its crown (Player.LoseCrownDebug); steal = FORCED: a foe takes the nearest dropped crown (set_heldByFoe) and the game's Enemy.HandleCrownLoss runs" },
        Command { name: "boat", main_thread: true, handler: cmd_boat, help: "{force_boat?}: every BoatSailPosition: sail x, pay distance, per-slot distance, vanilla and ruled CanPay(host)" },
    ] {
        ctl::register(c);
    }
}

unsafe fn has_lost(rt: &Runtime) -> Option<bool> {
    managers_field(rt, "game").and_then(|g| bool_call(rt, g, "get_HasLost"))
}

fn cmd_rules(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    let mut changed = Vec::new();
    if let Some(Json::Obj(kv)) = req.get("set") {
        let mut c = cfg();
        for (k, v) in kv {
            let val = match v {
                Json::Bool(b) => Value::Bool(*b),
                Json::Num(n) if n.fract() == 0.0 => Value::Int(*n as i64),
                Json::Num(n) => Value::Float(*n),
                _ => return err(format!("bad value for {k}")),
            };
            let key = if k == "difficulty" { "difficulty.enabled".to_string() } else if k.contains('.') { k.clone() } else if ["any_crown_loss", "all_aboard", "extras_host_only"].contains(&k.as_str()) { format!("rules.{k}") } else { format!("difficulty.{k}") };
            if !c.apply(&key, &val) {
                return err(format!("unknown or bad key {key}"));
            }
            changed.push(key);
        }
        info!("rules: runtime config set {changed:?} -> {:?}", c);
        set_cfg(c);
    }
    if let Some(n) = req.num("force_n") {
        crate::players::players().force_wave_count(n.max(0.0) as i64);
    }
    let c = cfg();
    let sess = session();
    let n = wave_players();
    let f = factors(&c, n);
    let mut j = Json::obj().with("installed", INSTALLED.load(Ordering::Relaxed)).with("config", c.json()).with("changed", changed.into_iter().map(Json::from).collect::<Vec<_>>());
    j.set("session_players", sess.as_ref().map(|s| s.0));
    j.set("client_slots", sess.as_ref().map(|s| s.1.iter().map(|x| Json::from(*x as i32)).collect::<Vec<_>>()));
    j.set("wave_players", n);
    j.set("force_n", crate::players::players().wave_override());
    j.set("factors", Json::obj().with("regular", f.regular).with("boss", f.boss).with("stealer", f.stealer));
    unsafe {
        j.set("has_lost", has_lost(rt));
        let state = rt.call_static(ACS, "", "ProgramDirector", "get_state", &mut []).ok().and_then(|b| rt.unbox::<i32>(b));
        j.set("program_state", state);
        let slots = sess.as_ref().map(|s| s.1.clone()).unwrap_or_default();
        let ms = monarchs(rt, &slots);
        j.set(
            "monarchs",
            ms.iter().map(|(sl, p)| Json::obj().with("slot", *sl as i32).with("x", pos_x(rt, *p).map(|x| x as f64)).with("has_crown", has_crown(rt, *p))).collect::<Vec<_>>(),
        );
        // Clients: their own view of P1/P2 crowns.
        if sess.is_none() {
            let mut v = Vec::new();
            for (name, two) in [("playerOne", false), ("playerTwo", true)] {
                if let Some(p) = player(rt, two) {
                    v.push(Json::obj().with("who", name).with("has_crown", has_crown(rt, p)));
                }
            }
            j.set("local_view", v);
        }
        let cs = crowns(rt);
        j.set(
            "crowns",
            cs.iter()
                .map(|c| Json::obj().with("x", c.x.map(|x| x as f64)).with("type", c.ty).with("held_by_foe", c.held_by_foe).with("active", c.active).with("owner", slot_name(rt, c.owner, &ms)))
                .collect::<Vec<_>>(),
        );
    }
    j.set(
        "counters",
        Json::obj()
            .with("crowns_calls", C_CROWNS_CALLS.load(Ordering::Relaxed))
            .with("crowns_override", C_CROWNS_OVERRIDE.load(Ordering::Relaxed))
            .with("boat_blocked", C_BOAT_BLOCKED.load(Ordering::Relaxed))
            .with("dog_blocked", C_DOG_BLOCKED.load(Ordering::Relaxed))
            .with("add_enemies_scaled", C_ADD_SCALED.load(Ordering::Relaxed))
            .with("waves_built", C_WAVES.load(Ordering::Relaxed))
            .with("lose_sent", C_LOSE_SENT.load(Ordering::Relaxed))
            .with("lose_received", C_LOSE_RECV.load(Ordering::Relaxed))
            .with("lose_op_sent", C_LOSE_OP_SENT.load(Ordering::Relaxed))
            .with("lose_op_received", C_LOSE_OP_RECV.load(Ordering::Relaxed))
            .with("lose_deduped", C_LOSE_DEDUPED.load(Ordering::Relaxed)),
    );
    j.set("last_crowns", lock(&LAST_CROWNS).clone());
    j.set("last_wave", lock(&LAST_WAVE).clone());
    j.set("last_boat", lock(&LAST_BOAT).clone());
    j
}

/// A wave to build: the named one, else `EnemyManager.debugWave`, else the first regular wave
/// among the loaded `Wave` assets.
unsafe fn pick_wave(rt: &Runtime, em: Ptr, name: Option<&str>) -> Option<Ptr> {
    if name.is_none() {
        if let Some(w) = rt.get_field::<Ptr>(em, "debugWave").filter(|p| !p.is_null()) {
            return Some(w);
        }
    }
    let wk = rt.class(ACS, "", "Wave")?;
    let t = rt.type_object(wk)?;
    let rk = rt.class("UnityEngine.CoreModule.dll", "UnityEngine", "Resources")?;
    let m = rt.methods_named(rk, "FindObjectsOfTypeAll", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m))?;
    let arr = rt.invoke(m, std::ptr::null_mut(), &mut [t]).ok()?;
    let mut waves = array_items(rt, arr, 1000);
    waves.sort_by_key(|w| wave_name(rt, *w));
    match name {
        Some(n) => waves.into_iter().find(|w| wave_name(rt, *w) == n),
        // WaveType.Regular = 1 (resolved by name would need the enum; the field is read raw).
        None => waves.into_iter().find(|w| rt.get_field::<i32>(*w, "type") == Some(1)),
    }
}

fn cmd_wavecalc(req: &Json) -> Json {
    // `director: {n?, tier?, power?}`: the threat director's plan for tonight's scheduled wave at
    // each player count (dry run, DIFFICULTY.md §9.3).
    if let Some(d) = req.get("director") {
        let counts: Vec<i64> = match req.get("players") {
            Some(Json::Arr(a)) => a.iter().filter_map(|x| if let Json::Num(n) = x { Some(*n as i64) } else { None }).collect(),
            _ => vec![],
        };
        if counts.is_empty() {
            return crate::director::wavecalc(d);
        }
        let prev = crate::players::players().wave_override();
        let rows: Vec<Json> = counts
            .iter()
            .map(|n| {
                crate::players::players().force_wave_count((*n).max(1));
                crate::director::wavecalc(d).with("players", *n)
            })
            .collect();
        crate::players::players().force_wave_count(prev);
        return Json::obj().with("director", Json::Arr(rows));
    }
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    let counts: Vec<i64> = match req.get("players") {
        Some(Json::Arr(a)) => a.iter().filter_map(|x| if let Json::Num(n) = x { Some(*n as i64) } else { None }).collect(),
        _ => vec![1, 2, 3, 4, 6, 8],
    };
    unsafe {
        let Some(em) = managers_field(rt, "enemies") else { return err("Managers.enemies is null") };
        let Some(wave) = pick_wave(rt, em, req.str("name")) else { return err("no wave found") };
        let prev = crate::players::players().wave_override();
        let mut rows = Vec::new();
        for n in counts {
            crate::players::players().force_wave_count(n.max(1));
            let mut logs = 0u8;
            // A dry scope for the threat director: this build is a probe, never a side build of
            // tonight's frozen plan or the trigger of a late plan.
            let r = crate::director::dry_scope_tonight(|| invoke_inst(rt, em, "GetEnemies", &mut [wave, &mut logs as *mut u8 as *mut c_void]));
            let f = factors(&cfg(), n.max(1));
            match r {
                Ok(list) if !list.is_null() => {
                    let (count, per) = blueprint_counts(rt, list);
                    rows.push(
                        Json::obj()
                            .with("players", n)
                            .with("factor_regular", f.regular)
                            .with("factor_boss", f.boss)
                            .with("total", count)
                            .with("by_type", Json::Obj(per.into_iter().map(|(t, c)| (t, Json::from(c))).collect())),
                    );
                }
                Ok(_) => rows.push(Json::obj().with("players", n).with("error", "null list")),
                Err(e) => rows.push(Json::obj().with("players", n).with("error", e)),
            }
        }
        crate::players::players().force_wave_count(prev);
        let day = managers_field(rt, "director").and_then(|d| invoke_inst(rt, d, "get_CurrentDayForSpawning", &mut []).ok()).and_then(|b| rt.unbox::<i32>(b));
        info!("rules: wavecalc wave '{}' day {day:?}: {}", wave_name(rt, wave), Json::Arr(rows.clone()).dump());
        Json::obj().with("wave", wave_name(rt, wave)).with("day_for_spawning", day).with("rows", rows)
    }
}

fn cmd_wavespawn(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    unsafe {
        if let Some(r) = crate::debug::refuse_on_client(rt, "wavespawn") {
            return r;
        }
        let Some(em) = managers_field(rt, "enemies") else { return err("Managers.enemies is null") };
        let Some(wave) = pick_wave(rt, em, req.str("name")) else { return err("no wave found") };
        let before = find_objects(rt, "Enemy").len();
        let r = invoke_inst(rt, em, "SpawnWaveImmediate", &mut [wave]);
        let after = find_objects(rt, "Enemy").len();
        info!("rules: wavespawn '{}' -> {:?}; Enemy objects {before} -> {after}", wave_name(rt, wave), r.as_ref().map(|_| ()));
        match r {
            Ok(_) => Json::obj().with("wave", wave_name(rt, wave)).with("enemies_before", before).with("enemies_after_same_frame", after).with("last_wave", lock(&LAST_WAVE).clone()),
            Err(e) => err(e),
        }
    }
}

unsafe fn monarch_for_slot(rt: &Runtime, slot: u8) -> Option<Ptr> {
    match slot {
        0 => player(rt, false),
        1 => player(rt, true),
        s => crate::nplayer::pk_list().into_iter().find(|x| x.0 == s).map(|x| x.1),
    }
}

fn cmd_crownloss(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    let Some(slot) = req.num("slot").map(|v| v as u8) else { return err("need slot") };
    let phase = req.str("phase").unwrap_or("drop");
    unsafe {
        if let Some(r) = crate::debug::refuse_on_client(rt, "crownloss") {
            return r;
        }
        if session().is_none() {
            return err("not a kmp host with a caught-up client");
        }
        let Some(p) = monarch_for_slot(rt, slot) else { return err(format!("no monarch for slot {slot}")) };
        match phase {
            "drop" => {
                let before = has_crown(rt, p);
                let r = invoke_inst(rt, p, "LoseCrownDebug", &mut []);
                let after = has_crown(rt, p);
                info!("rules: crownloss slot {slot} drop: LoseCrownDebug {:?}, has_crown {before:?} -> {after:?}", r.as_ref().map(|_| ()));
                match r {
                    Ok(_) => Json::obj().with("slot", slot as i32).with("has_crown_before", before).with("has_crown_after", after),
                    Err(e) => err(e),
                }
            }
            "steal" => {
                let px = pos_x(rt, p).unwrap_or(0.0);
                let cs = crowns(rt);
                let Some(c) = cs.iter().filter(|c| grounded(c)).min_by(|a, b| {
                    let da = (a.x.unwrap_or(1e9) - px).abs();
                    let db = (b.x.unwrap_or(1e9) - px).abs();
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                }) else {
                    return err("no dropped crown on the ground (run phase drop first)");
                };
                let crown = c.obj;
                let Some(enemy) = find_objects(rt, "Enemy").into_iter().find(|e| active(rt, *e)) else { return err("no active Enemy object to carry the crown (run wavespawn first)") };
                let Some(dmg) = rt.get_field::<Ptr>(enemy, "damageable").filter(|d| !d.is_null()) else { return err("Enemy.damageable is null") };
                let mut yes = 1u8;
                let r1 = invoke_inst(rt, crown, "set_heldByFoe", &mut [&mut yes as *mut u8 as *mut c_void]);
                let lost_before = has_lost(rt);
                let calls0 = C_CROWNS_CALLS.load(Ordering::Relaxed);
                let r2 = invoke_inst(rt, enemy, "HandleCrownLoss", &mut [dmg, crown, std::ptr::null_mut()]);
                let lost_after = has_lost(rt);
                let calls = C_CROWNS_CALLS.load(Ordering::Relaxed) - calls0;
                info!(
                    "rules: crownloss slot {slot} FORCED steal by {} at x {:.1}: set_heldByFoe {:?}, HandleCrownLoss {:?}, GetCrownsLeft calls {calls}, HasLost {lost_before:?} -> {lost_after:?}",
                    rt.class_name_of(enemy),
                    pos_x(rt, enemy).unwrap_or(f32::NAN),
                    r1.as_ref().map(|_| ()),
                    r2.as_ref().map(|_| ())
                );
                Json::obj()
                    .with("slot", slot as i32)
                    .with("forced", true)
                    .with("enemy", rt.class_name_of(enemy))
                    .with("crown_x", c.x.map(|x| x as f64))
                    .with("set_held_by_foe", r1.err())
                    .with("handle_crown_loss", r2.err())
                    .with("get_crowns_left_calls", calls)
                    .with("has_lost_before", lost_before)
                    .with("has_lost_after", lost_after)
                    .with("last_crowns", lock(&LAST_CROWNS).clone())
            }
            _ => err("phase must be drop or steal"),
        }
    }
}

fn cmd_boat(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    let force = req.bool("force_boat").unwrap_or(false);
    unsafe {
        let slots = session().map(|s| s.1).unwrap_or_default();
        let ms = monarchs(rt, &slots);
        let Some(p1) = player(rt, false) else { return err("no playerOne") };
        let mut out = Vec::new();
        for bsp in find_objects(rt, "BoatSailPosition") {
            let boat_addr = field_addr(rt, bsp, "_boat");
            let boat = boat_addr.map(|a| *(a as *const Ptr)).unwrap_or(std::ptr::null_mut());
            let sp = sail_point(rt, bsp);
            let mut j = Json::obj().with("x", sp.map(|s| s.0 as f64)).with("pay_distance", sp.map(|s| s.1 as f64)).with("boat_present", !boat.is_null()).with("active", active(rt, bsp));
            if let Some((sx, _)) = sp {
                j.set("distances", ms.iter().map(|(sl, p)| Json::obj().with("slot", *sl as i32).with("d", pos_x(rt, *p).map(|x| (x - sx).abs() as f64))).collect::<Vec<_>>());
            }
            // FORCED: with no boat at the wharf vanilla CanPay is false before any distance check;
            // point `_boat` (type `Boat`) at a live `Boat` for this one synchronous probe, then
            // restore it. With no `Boat` in the scene the probe refuses: any other object there
            // would be read as a Boat by vanilla CanPay (the M6 runs pointed it at the
            // BoatSailPosition itself, so their vanilla CanPay values were wrong-type reads).
            let real_boat = if force && boat.is_null() { find_objects(rt, "Boat").into_iter().next() } else { None };
            let forced = real_boat.is_some() && boat_addr.is_some();
            if force && boat.is_null() && real_boat.is_none() {
                j.set("force_refused", "no Boat object in the scene");
            }
            if forced {
                rt.set_ref_field(bsp, boat_addr.unwrap(), real_boat.unwrap());
            }
            CANPAY_BYPASS.store(true, Ordering::Release);
            let vanilla = invoke_inst(rt, bsp, "CanPay", &mut [p1]).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0);
            CANPAY_BYPASS.store(false, Ordering::Release);
            let ruled = invoke_inst(rt, bsp, "CanPay", &mut [p1]).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0);
            if forced {
                rt.set_ref_field(bsp, boat_addr.unwrap(), std::ptr::null_mut());
            }
            j.set("forced_boat", forced);
            // The rule on its own (what the CanPay postfix would add once vanilla says yes).
            j.set("rule_eval", boat_rule(rt, bsp));
            j.set("can_pay_vanilla", vanilla);
            j.set("can_pay_rule", ruled);
            j.set("is_p2_active", rt.call_static(ACS, "", "Managers", "get_IsP2Active", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0));
            out.push(j);
        }
        let line = lock(&LAST_BOAT).clone();
        Json::obj().with("sail_positions", out).with("last_boat", line).with("rule_session", !slots.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factors_are_one_at_or_below_baseline() {
        let c = RulesConfig::default();
        for n in [0, 1, 2] {
            assert_eq!(factors(&c, n), Factors { regular: 1.0, boss: 1.0, stealer: 1.0 }, "n={n}");
        }
    }

    #[test]
    fn default_factors_grow_and_cap() {
        let c = RulesConfig::default();
        let f3 = factors(&c, 3);
        assert!((f3.regular - 1.25).abs() < 1e-9 && (f3.boss - 1.15).abs() < 1e-9 && f3.stealer == 1.0);
        let f4 = factors(&c, 4);
        assert!((f4.regular - 1.5).abs() < 1e-9 && (f4.boss - 1.3).abs() < 1e-9);
        // 2 + 4 extra = 6 players: 1 + 0.25 * 4 = 2.0 (cap); 12 players stays at the cap.
        assert_eq!(factors(&c, 6).regular, 2.0);
        assert_eq!(factors(&c, 12).regular, 2.0);
        assert!((factors(&c, 12).boss - 2.0).abs() < 1e-9);
        assert_eq!(factors(&c, 12).stealer, 1.0);
    }

    #[test]
    fn factors_off_and_custom() {
        let mut c = RulesConfig::default();
        c.difficulty = false;
        assert_eq!(factors(&c, 8).regular, 1.0);
        let mut c = RulesConfig::default();
        c.baseline_players = 1;
        c.wave_per_extra_player = 0.35;
        c.max_multiplier = 3.0;
        assert!((factors(&c, 3).regular - 1.7).abs() < 1e-9);
        assert_eq!(factors(&c, 20).regular, 3.0);
    }

    #[test]
    fn categories_by_name() {
        assert_eq!(category_of_name("TrollWeak"), Cat::Regular);
        assert_eq!(category_of_name("Lurker"), Cat::Regular);
        assert_eq!(category_of_name("Crusher"), Cat::Boss);
        assert_eq!(category_of_name("BossWithStealer"), Cat::Stealer);
        assert_eq!(category_of_name("Object"), Cat::Other);
        let f = Factors { regular: 1.5, boss: 1.3, stealer: 1.0 };
        assert_eq!(factor_for(&f, Cat::Other), 1.0);
        assert_eq!(factor_for(&f, Cat::Boss), 1.3);
    }

    #[test]
    fn config_keys_apply_and_reject_bad_values() {
        let mut c = RulesConfig::default();
        assert!(c.apply("difficulty.wave_per_extra_player", &Value::Float(0.35)));
        assert!(c.apply("difficulty.max_multiplier", &Value::Int(3)));
        assert!(c.apply("rules.extras_host_only", &Value::Bool(false)));
        assert_eq!((c.wave_per_extra_player, c.max_multiplier, c.extras_host_only), (0.35, 3.0, false));
        assert!(!c.apply("difficulty.wave_per_extra_player", &Value::Float(-1.0)));
        assert!(!c.apply("difficulty.max_multiplier", &Value::Float(0.5)));
        assert!(!c.apply("difficulty.baseline_players", &Value::Int(0)));
        assert!(!c.apply("rules.any_crown_loss", &Value::Int(1)));
        assert!(!c.apply("rules.nope", &Value::Bool(true)));
        assert_eq!(c.wave_per_extra_player, 0.35);
    }

    #[test]
    fn any_crown_rule() {
        assert_eq!(crowns_left(&[true, true, true], 0), 3);
        // Slot 2 dropped its crown and it lies on the ground: still in play.
        assert_eq!(crowns_left(&[true, true, false], 1), 3);
        // A foe holds it (not grounded): lost, although two crowns remain (vanilla would say 2).
        assert_eq!(crowns_left(&[true, true, false], 0), 0);
        assert_eq!(crowns_left(&[true, false], 0), 0);
        assert_eq!(crowns_left(&[false, false], 1), 0);
        assert_eq!(crowns_left(&[false, false], 2), 2);
    }

    #[test]
    fn crowns_never_above_vanilla() {
        assert_eq!(combine_crowns(2, 3), 2);
        assert_eq!(combine_crowns(0, 3), 0);
        assert_eq!(combine_crowns(1, 3), 1);
        assert_eq!(combine_crowns(2, 0), 0);
        assert_eq!(combine_crowns(-1, 3), 0);
    }

    #[test]
    fn boat_needs_everyone() {
        assert!(all_in_range(10.0, 3.0, &[Some(9.0), Some(11.5), Some(12.9)]));
        assert!(!all_in_range(10.0, 3.0, &[Some(9.0), Some(11.5), Some(13.0)]));
        assert!(!all_in_range(10.0, 3.0, &[Some(9.0), None]));
        assert!(all_in_range(10.0, 3.0, &[]));
    }

    #[test]
    fn dog_rule() {
        assert!(dog_allows(Dropper::Host, true));
        assert!(!dog_allows(Dropper::RealP2, true));
        assert!(dog_allows(Dropper::RealP2, false));
        assert!(!dog_allows(Dropper::Extra, false));
        assert!(dog_allows(Dropper::Other, true));
    }

    #[test]
    fn default_text_parses_clean() {
        let c = crate::config::Config::from_text(DEFAULT_TEXT);
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert_eq!(c.rules, RulesConfig::default());
    }

    #[test]
    fn installer_default_toml_parses_clean() {
        let c = crate::config::Config::from_text(include_str!("../../../tools/kmp.default.toml"));
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert_eq!(c.rules, RulesConfig::default());
        assert!(!c.tick_hooks);
    }

    #[test]
    fn written_default_parses_clean() {
        let t = format!("{}{}", crate::config::DEFAULT_TEXT, DEFAULT_TEXT);
        let c = crate::config::Config::from_text(&t);
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert_eq!(c.max_players, crate::config::DEFAULT_MAX_PLAYERS);
        assert_eq!(c.max_players, 8);
    }
}
