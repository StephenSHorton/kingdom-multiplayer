//! `debug` mod (ECOSYSTEM mod 1c): test cheats and world queries over the ctl channel.
//!
//! Commands (namespace `debug`, flagged `cheat` / `host_only` / `any_role` in data/commands.json;
//! on whenever a ctl port is set, real sessions included):
//! `teleport`, `give`, `set_time`, `spawn`, `grant_steed`, `world`, `events_since`, `menu`.
//! World-changing commands run only where the game simulates the world (solo, or the host of a
//! session: `NetworkBigBoss.HasWorldAuth`) and answer `code: "not_host"` elsewhere. Anything the
//! game cannot do answers `code: "not_supported"` with the reason; nothing is a silent no-op.
//!
//! The mod is on only in isolated launches (rig test profile, second copy) or when the control
//! channel is configured: a normal launch never loads it. It adds no hooks. `events_since` reads
//! a ring buffer fed by edges polled in `on_tick` (day, phase, season, island, wallet, steed,
//! unit and building counts, player count, game state) plus every debug command that changed
//! something.

use crate::coop::{self, field_addr, invoke_inst, kingdom, lock, player, singleton, ACS};
use crate::ctl::{self, Command};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::tick_ms;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

pub const ID: &str = "debug";

pub struct DebugMod;

impl crate::mods::Mod for DebugMod {
    fn id(&self) -> &'static str {
        ID
    }
    /// A local test tool: not in the handshake's mods list.
    fn in_handshake(&self) -> bool {
        false
    }
    unsafe fn on_load(&self, cx: &crate::mods::LoadCx) -> Result<crate::mods::Loaded, String> {
        use crate::mods::Loaded;
        if !cx.layout_ok {
            return Ok(Loaded::Off("MethodInfo layout check failed".into()));
        }
        if cx.test || cx.cfg.effective_ctl_port() != 0 {
            info!("debug: on (test={}, ctl port {})", cx.test, cx.cfg.effective_ctl_port());
            Ok(Loaded::On)
        } else {
            Ok(Loaded::Off("no control channel (debug commands need ctl_port or a test profile)".into()))
        }
    }
    unsafe fn on_tick(&self, rt: &Runtime) {
        poll(rt);
    }
    fn register_commands(&self) {
        for c in [
            Command { name: "teleport", main_thread: true, handler: cmd_teleport, help: "{x}: move this game's own monarch to world x at once (Transform.set_position + Player.TeleportFlash, like the game's own debug teleport); any role, in a session too" },
            Command { name: "give", main_thread: true, handler: cmd_give, help: "{amount, currency?: coins|gems, slot?}: add currency to the local monarch's wallet (Wallet.AddCurrency; host or solo; another player's slot answers not_supported)" },
            Command { name: "set_time", main_thread: true, handler: cmd_set_time, help: "{day?, time?}: move the clock forward to island day and hour (DebugTools.OnButtonSkipDay + Director.AdvanceTime; host or solo, in a session too; never backwards)" },
            Command { name: "spawn", main_thread: true, handler: cmd_spawn, help: "{name?, dx?}: spawn a debug-list prefab by name next to the local monarch (DebugTools.SpawnPrefab; in a session only prefabs with a synced pool, such as the greed); no name lists the names" },
            Command { name: "grant_steed", main_thread: true, handler: cmd_grant_steed, help: "{type: name or number, slot?}: the local monarch (or on a session's host the player in slot) rides a new steed of that SteedType, or of a content-pack steed (pack/key) (BiomeSpecificAssets.GetSteedByType + Player.Ride); in a session it reaches every player when the host runs content packs, else not_supported once a client is in" },
            Command { name: "world", main_thread: true, handler: cmd_world, help: "world query: role, day, time, season, island, walls, towers, castle, unit counts, local wallet and steed; any role (read only)" },
            Command { name: "events_since", main_thread: false, handler: cmd_events_since, help: "{since?, limit?}: notable game events with sequence numbers after since (polled edges + debug commands); any role (read only)" },
            Command { name: "menu", main_thread: true, handler: cmd_menu, help: "{action: slots|save_quit|load|new|restart|delete, slot?}: campaign slots (save slots with start day, biome, reign, coat; ProgramDirector state) or press a menu action (Menu.OnButtonSaveAndQuit, SaveSlotsMenu.LoadCampaign/StartNewCampaign/RestartCampaign/DeleteCampaign)" },
        ] {
            ctl::register(c);
        }
    }
}

// ------------------------------------------------------------------ menu (campaign slots)

/// Live objects of an Assembly-CSharp class, inactive ones included
/// (`Object.FindObjectsOfType(Type, includeInactive)`).
pub(crate) unsafe fn find_all(rt: &Runtime, ns: &str, class: &str, max: usize) -> Vec<Ptr> {
    let Some(k) = rt.class(ACS, ns, class) else { return vec![] };
    let Some(t) = rt.type_object(k) else { return vec![] };
    let Some(ok) = rt.class("UnityEngine.CoreModule.dll", "UnityEngine", "Object") else { return vec![] };
    let Some(m) = rt.methods_named(ok, "FindObjectsOfType", 2).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m) && rt.param_type_name(*m, 1).contains("Boolean")) else { return vec![] };
    let mut inactive: u8 = 1;
    let Ok(arr) = rt.invoke(m, std::ptr::null_mut(), &mut [t, &mut inactive as *mut u8 as *mut c_void]) else { return vec![] };
    crate::rules::array_items(rt, arr, max)
}

unsafe fn slots_json(rt: &Runtime) -> Json {
    let mut j = Json::obj();
    let state = rt.call_static(ACS, "", "ProgramDirector", "get_state", &mut []).ok().and_then(|b| rt.unbox::<i32>(b));
    j.set("program_state", state);
    if let Some(k) = rt.class(ACS, "", "ProgramDirector") {
        j.set("selected_campaign_index", rt.get_static_field::<i32>(k, "SelectedCampaignIndex"));
    }
    let gsd = rt.call_static(ACS, "", "GlobalSaveData", "get_loaded", &mut []).ok().filter(|p| !p.is_null());
    if let Some(g) = gsd {
        j.set("current_campaign", call_i32(rt, g, "get_currentCampaign"));
        j.set("in_challenge", invoke_inst(rt, g, "get_InChallenge", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0));
        let mut slots = Vec::new();
        if let Some(list) = rt.get_field::<Ptr>(g, "campaigns").filter(|p| !p.is_null()) {
            let size = rt.get_field::<i32>(list, "_size").unwrap_or(0).max(0) as usize;
            let items = rt.get_field::<Ptr>(list, "_items").unwrap_or(std::ptr::null_mut());
            let arr_len = if items.is_null() { 0 } else { (rt.api.il2cpp_array_length)(items) as usize };
            for i in 0..size.min(arr_len).min(16) {
                let c = *((items as usize + 0x20 + i * 8) as *const Ptr);
                if c.is_null() {
                    slots.push(Json::obj().with("idx", i).with("empty", true));
                    continue;
                }
                let coat = rt.get_field::<Ptr>(c, "_coatOfArms").filter(|p| !p.is_null());
                slots.push(
                    Json::obj()
                        .with("idx", i)
                        .with("obj", format!("{:x}", c as usize))
                        .with("real_start", field_i32(rt, c, "realStartDateTime"))
                        .with("biome", field_i32(rt, c, "biomeIndex"))
                        .with("reign", field_i32(rt, c, "reign"))
                        .with("total_days", field_i32(rt, c, "totalGameDays"))
                        .with("coat", coat.map(|a| format!("p{}e{}", field_i32(rt, a, "patternIndex").unwrap_or(-1), field_i32(rt, a, "emblemIndex").unwrap_or(-1)))),
                );
            }
        }
        j.set("slots", slots);
    }
    let menus = find_all(rt, "UI", "SaveSlotsMenu", 64);
    j.set("save_slots_menus", menus.len());
    j
}

fn cmd_menu(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    let action = req.str("action").unwrap_or("slots");
    let slot = match opt_num(req, "slot") {
        Ok(v) => v.map(|x| x as i32),
        Err(e) => return e,
    };
    unsafe {
        let method = match action {
            "slots" => return slots_json(rt).with("ok", true),
            "save_quit" => {
                let Some(m) = singleton(rt, "Menu") else { return fail("not_supported", "no Menu instance") };
                return match invoke_inst(rt, m, "OnButtonSaveAndQuit", &mut []) {
                    Ok(_) => {
                        push_event("menu", "command", Json::obj().with("action", action));
                        Json::obj().with("ok", true).with("action", action)
                    }
                    Err(e) => fail("failed", e),
                };
            }
            "load" => "LoadCampaign",
            "new" => "StartNewCampaign",
            "restart" => "RestartCampaign",
            "delete" => "DeleteCampaign",
            other => return fail("bad_args", format!("action {other:?}: slots|save_quit|load|new|restart|delete")),
        };
        let Some(mut idx) = slot else { return fail("bad_args", "need slot (campaign index)") };
        if !(0..10).contains(&idx) {
            return fail("bad_args", format!("slot {idx} outside 0..9"));
        }
        let menus = find_all(rt, "UI", "SaveSlotsMenu", 64);
        let Some(menu) = menus.first().copied() else { return fail("not_supported", "no SaveSlotsMenu object (not at the title menu?)") };
        match invoke_inst(rt, menu, method, &mut [&mut idx as *mut i32 as *mut c_void]) {
            Ok(_) => {
                push_event("menu", "command", Json::obj().with("action", action).with("slot", idx));
                Json::obj().with("ok", true).with("action", action).with("slot", idx).with("method", method)
            }
            Err(e) => fail("failed", e),
        }
    }
}

// ------------------------------------------------------------------ replies

fn fail(code: &str, e: impl Into<String>) -> Json {
    Json::obj().with("ok", false).with("error", e.into()).with("code", code)
}

/// An optional number argument: absent (or null) is `None`; any other non-number is `bad_args`
/// rather than being read as absent.
fn opt_num(req: &Json, key: &str) -> Result<Option<f64>, Json> {
    match req.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Num(n)) => Ok(Some(*n)),
        Some(other) => Err(fail("bad_args", format!("{key} must be a number, got {}", other.dump()))),
    }
}

fn not_supported(why: impl Into<String>) -> Json {
    fail("not_supported", format!("not supported: {}", why.into()))
}

// ------------------------------------------------------------------ events (pure ring buffer)

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub seq: u64,
    pub t_ms: u64,
    pub kind: String,
    /// `game` (a polled edge) or `debug` (a debug command).
    pub source: &'static str,
    pub data: Json,
}

/// Fixed-capacity event log; sequence numbers start at 1 and never repeat.
pub struct EventLog {
    cap: usize,
    next_seq: u64,
    buf: VecDeque<Event>,
}

/// One `since` read: the events after the cursor, how many the cursor missed because the ring
/// dropped them, and the cursor to pass next time.
#[derive(Debug, PartialEq)]
pub struct Since {
    pub events: Vec<Event>,
    pub missed: u64,
    pub next: u64,
    pub more: bool,
}

impl EventLog {
    pub const fn new(cap: usize) -> EventLog {
        EventLog { cap, next_seq: 1, buf: VecDeque::new() }
    }

    pub fn push(&mut self, t_ms: u64, kind: &str, source: &'static str, data: Json) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        if self.cap == 0 {
            return seq;
        }
        while self.buf.len() >= self.cap {
            self.buf.pop_front();
        }
        self.buf.push_back(Event { seq, t_ms, kind: kind.into(), source, data });
        seq
    }

    pub fn last_seq(&self) -> u64 {
        self.next_seq - 1
    }

    pub fn since(&self, since: u64, limit: usize) -> Since {
        let oldest = self.buf.front().map(|e| e.seq).unwrap_or(self.next_seq);
        let missed = oldest.saturating_sub(since.saturating_add(1)).min(self.last_seq().saturating_sub(since));
        let after: Vec<&Event> = self.buf.iter().filter(|e| e.seq > since).collect();
        let more = after.len() > limit;
        let events: Vec<Event> = after.into_iter().take(limit).cloned().collect();
        let next = events.last().map(|e| e.seq).unwrap_or_else(|| since.max(oldest.saturating_sub(1)).min(self.last_seq()));
        Since { events, missed, next, more }
    }
}

const EVENT_CAP: usize = 512;
static EVENTS: Mutex<EventLog> = Mutex::new(EventLog::new(EVENT_CAP));

pub fn push_event(kind: &str, source: &'static str, data: Json) -> u64 {
    let seq = lock(&EVENTS).push(tick_ms(), kind, source, data.clone());
    info!("debug: event {seq} {source}.{kind} {}", data.dump());
    seq
}

fn cmd_events_since(req: &Json) -> Json {
    let (since, limit) = match (opt_num(req, "since"), opt_num(req, "limit")) {
        (Ok(s), Ok(l)) => (s, l),
        (Err(e), _) | (_, Err(e)) => return e,
    };
    let since = since.unwrap_or(0.0).max(0.0) as u64;
    let limit = limit.unwrap_or(100.0).clamp(1.0, 500.0) as usize;
    let log = lock(&EVENTS);
    let r = log.since(since, limit);
    let list: Vec<Json> = r
        .events
        .iter()
        .map(|e| Json::obj().with("seq", e.seq).with("t_ms", e.t_ms).with("kind", e.kind.as_str()).with("source", e.source).with("data", e.data.clone()))
        .collect();
    Json::obj().with("events", list).with("next", r.next).with("missed", r.missed).with("more", r.more).with("last_seq", log.last_seq()).with("capacity", EVENT_CAP)
}

// ------------------------------------------------------------------ pure helpers

/// What `set_time` does: skip whole days with the game's own debug skip, then move the hour.
#[derive(Debug, PartialEq)]
pub struct TimePlan {
    pub skip_days: i32,
    /// Hours for `Director.AdvanceTime` after the skip (negative only together with a skip, so
    /// the clock still only moves forward).
    pub advance_hours: f32,
    pub target_day: i32,
    pub target_time: f32,
}

pub const MAX_SKIP_DAYS: i32 = 200;

pub fn plan_time(cur_day: i32, cur_time: f32, day: Option<f64>, time: Option<f64>) -> Result<TimePlan, (&'static str, String)> {
    if day.is_none() && time.is_none() {
        return Err(("bad_args", "need day and/or time".into()));
    }
    if let Some(t) = time {
        if !(0.0..24.0).contains(&t) {
            return Err(("bad_args", format!("time {t} is not an hour in 0..24")));
        }
    }
    let t = time.map(|t| t as f32).unwrap_or(cur_time);
    let (mut skip, target_day) = match day {
        Some(d) if d.fract() != 0.0 || d < 1.0 => return Err(("bad_args", format!("day {d} is not a day number >= 1"))),
        Some(d) => ((d as i32) - cur_day, d as i32),
        None => (0, cur_day),
    };
    let mut target_day = target_day;
    if day.is_none() && t < cur_time {
        // Only an hour, earlier than now: that hour tomorrow.
        skip = 1;
        target_day = cur_day + 1;
    }
    if skip < 0 || (skip == 0 && t < cur_time) {
        return Err(("not_supported", format!("not supported: set_time only moves forward (now day {cur_day} {cur_time:.2} h, asked day {target_day} {t:.2} h); the Director schedules days, waves and seasons ahead (AddCycle) and has no rewind, so going back needs a snapshot load (not built)")));
    }
    if skip > MAX_SKIP_DAYS {
        return Err(("bad_args", format!("skip of {skip} days is over the {MAX_SKIP_DAYS}-day limit")));
    }
    Ok(TimePlan { skip_days: skip, advance_hours: t - cur_time, target_day, target_time: t })
}

pub fn season_name(v: i32) -> &'static str {
    match v {
        1 => "summer",
        2 => "autumn",
        4 => "winter",
        8 => "spring",
        _ => "unknown",
    }
}

/// `FIELD_ATTRIBUTE_STATIC | FIELD_ATTRIBUTE_LITERAL`: an enum constant.
pub fn is_static_literal(flags: i32) -> bool {
    flags & 0x50 == 0x50
}

/// `CurrencyType` members (Coins .. Egg); a value past the last one is refused.
pub const CURRENCY_TYPES: i32 = 8;

/// `CurrencyType` for `give`: coins (0) and gems (1) only. The other members (Crown, Skulls,
/// Shades, Merchandise, Candle, Egg) are biome or mode currencies: seen live, 30 Egg in a plain
/// campaign's wallet made every egg that fell from the bag throw a NullReferenceException in
/// `Wallet.DropCurrency`. Errors are `(code, message)`.
pub fn currency_of(v: Option<&Json>) -> Result<i32, (&'static str, String)> {
    let ty = match v {
        None => 0,
        Some(Json::Num(n)) if n.fract() == 0.0 && *n >= 0.0 && *n < CURRENCY_TYPES as f64 => *n as i32,
        Some(Json::Str(s)) => match s.to_ascii_lowercase().as_str() {
            "coin" | "coins" => 0,
            "gem" | "gems" => 1,
            other => return Err(("bad_args", format!("unknown currency '{other}' (coins or gems)"))),
        },
        Some(other) => return Err(("bad_args", format!("currency must be coins, gems, 0 or 1, got {}", other.dump()))),
    };
    if ty > 1 {
        return Err(("not_supported", format!("not supported: CurrencyType {ty} is a biome or mode currency; giving it where the biome has no drop prefab for it makes Wallet.DropCurrency throw (seen live with Egg), so give takes coins and gems only")));
    }
    Ok(ty)
}

/// Changed entries between two `(name, value)` lists of the same names.
pub fn changes<'a>(old: &'a [(&'static str, i64)], new: &'a [(&'static str, i64)]) -> Vec<(&'static str, i64, i64)> {
    new.iter().filter_map(|(k, v)| old.iter().find(|(o, _)| o == k).filter(|(_, ov)| ov != v).map(|(_, ov)| (*k, *ov, *v))).collect()
}

// ------------------------------------------------------------------ game access (main thread)

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    /// No campaign running (menus, biome select, loading).
    NotInGame,
    Solo,
    /// World authority with a client present.
    Host,
    Client,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::NotInGame => "not_in_game",
            Role::Solo => "solo",
            Role::Host => "host",
            Role::Client => "client",
        }
    }
}

unsafe fn static_bool(rt: &Runtime, class: &str, getter: &str) -> Option<bool> {
    rt.call_static(ACS, "", class, getter, &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0)
}

unsafe fn role(rt: &Runtime) -> Role {
    if kingdom(rt).is_none() || player(rt, false).is_none() || director(rt).is_none() {
        return Role::NotInGame;
    }
    if coop::is_client(rt) || static_bool(rt, "NetworkBigBoss", "get_HasWorldAuth") == Some(false) {
        return Role::Client;
    }
    if static_bool(rt, "NetworkBigBoss", "get_IsClientPresent") == Some(true) {
        Role::Host
    } else {
        Role::Solo
    }
}

/// For `host_only` commands outside this mod: `Some(not_host reply)` on a co-op client.
pub(crate) unsafe fn refuse_on_client(rt: &Runtime, what: &str) -> Option<Json> {
    match role(rt) {
        Role::Client => Some(fail("not_host", format!("{what} changes the world: run it on the host (this game is a client)"))),
        _ => None,
    }
}

/// World-changing commands: solo or host, else a `not_host` / `not_in_game` reply.
unsafe fn need_authority(rt: &Runtime, what: &str) -> Result<Role, Json> {
    match role(rt) {
        r @ (Role::Solo | Role::Host) => Ok(r),
        Role::Client => Err(fail("not_host", format!("{what} changes the world: run it on the host (this game is a client)"))),
        Role::NotInGame => Err(fail("not_in_game", "no campaign running")),
    }
}

pub(crate) unsafe fn director(rt: &Runtime) -> Option<Ptr> {
    let m = singleton(rt, "Managers")?;
    rt.get_field::<Ptr>(m, "director").filter(|p| !p.is_null())
}

/// The monarch this game controls: playerOne, or playerTwo on a vanilla-path client.
pub(crate) unsafe fn local_monarch(rt: &Runtime) -> Option<Ptr> {
    player(rt, coop::is_client(rt))
}

pub(crate) unsafe fn call_i32(rt: &Runtime, obj: Ptr, m: &str) -> Option<i32> {
    invoke_inst(rt, obj, m, &mut []).ok().and_then(|b| rt.unbox::<i32>(b))
}
pub(crate) unsafe fn call_f32(rt: &Runtime, obj: Ptr, m: &str) -> Option<f32> {
    invoke_inst(rt, obj, m, &mut []).ok().and_then(|b| rt.unbox::<f32>(b))
}
pub(crate) unsafe fn call_bool(rt: &Runtime, obj: Ptr, m: &str) -> Option<bool> {
    invoke_inst(rt, obj, m, &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0)
}
pub(crate) unsafe fn field_i32(rt: &Runtime, obj: Ptr, name: &str) -> Option<i32> {
    field_addr(rt, obj, name).map(|a| *(a as *const i32))
}
pub(crate) unsafe fn field_ptr(rt: &Runtime, obj: Ptr, name: &str) -> Option<Ptr> {
    field_addr(rt, obj, name).map(|a| *(a as *const Ptr)).filter(|p| !p.is_null())
}

pub(crate) unsafe fn position(rt: &Runtime, comp: Ptr) -> Option<[f32; 3]> {
    let tr = invoke_inst(rt, comp, "get_transform", &mut []).ok().filter(|p| !p.is_null())?;
    let boxed = invoke_inst(rt, tr, "get_position", &mut []).ok()?;
    rt.unbox::<[f32; 3]>(boxed)
}

unsafe fn set_position(rt: &Runtime, comp: Ptr, mut v: [f32; 3]) -> Result<(), String> {
    let tr = invoke_inst(rt, comp, "get_transform", &mut [])?;
    invoke_inst(rt, tr, "set_position", &mut [v.as_mut_ptr() as *mut c_void]).map(|_| ())
}

pub(crate) unsafe fn wallet_of(rt: &Runtime, p: Ptr) -> Option<Ptr> {
    invoke_inst(rt, p, "get_wallet", &mut []).ok().filter(|w| !w.is_null())
}

pub(crate) unsafe fn currency(rt: &Runtime, wallet: Ptr, ty: i32) -> Option<i32> {
    let mut t = ty;
    invoke_inst(rt, wallet, "GetCurrency", &mut [&mut t as *mut i32 as *mut c_void]).ok().and_then(|b| rt.unbox::<i32>(b))
}

unsafe fn steed_type_of(rt: &Runtime, p: Ptr) -> Option<i32> {
    field_ptr(rt, p, "_steed").and_then(|s| field_i32(rt, s, "steedType"))
}

/// Day, hour and clock facts of the Director.
pub(crate) struct Clock {
    pub island_day: i32,
    pub reign_days: Option<i32>,
    pub time: f32,
    pub night: Option<bool>,
    pub season: Option<i32>,
    pub year: Option<i32>,
    pub synced_day: Option<i32>,
}

pub(crate) unsafe fn clock(rt: &Runtime) -> Option<Clock> {
    let d = director(rt)?;
    let island_day = call_i32(rt, d, "get_CurrentIslandDays")?;
    let time = call_f32(rt, d, "get_currentTime")?;
    let dt = invoke_inst(rt, d, "ExtractDateTime", &mut []).ok().filter(|p| !p.is_null());
    Some(Clock {
        island_day,
        reign_days: call_i32(rt, d, "get_TotalDaysInReign"),
        time,
        night: call_bool(rt, d, "get_IsNight"),
        season: call_i32(rt, d, "get_CurrentSeason"),
        year: dt.and_then(|o| field_i32(rt, o, "currentYear")),
        synced_day: dt.and_then(|o| field_i32(rt, o, "currentDay")),
    })
}

pub(crate) unsafe fn campaign(rt: &Runtime) -> Option<Ptr> {
    rt.call_static(ACS, "", "CampaignSaveData", "get_current", &mut []).ok().filter(|p| !p.is_null())
}

/// Kingdom unit collections by property, counted with their own `Count`.
const UNITS: [(&str, &str); 9] = [
    ("archers", "get_Archers"),
    ("workers", "get_Workers"),
    ("farmers", "get_Farmers"),
    ("knights", "get_Knights"),
    ("pikemen", "get_Pikemen"),
    ("javelin_throwers", "get_JavelinThrowers"),
    ("berserkers", "get_Berserkers"),
    ("beggars", "get_Beggars"),
    ("portals", "get_AllPortals"),
];

unsafe fn unit_counts(rt: &Runtime) -> Vec<(&'static str, i64)> {
    let Some(k) = kingdom(rt) else { return vec![] };
    UNITS
        .iter()
        .filter_map(|(name, getter)| {
            let coll = invoke_inst(rt, k, getter, &mut []).ok().filter(|p| !p.is_null())?;
            call_i32(rt, coll, "get_Count").map(|n| (*name, n as i64))
        })
        .collect()
}

/// (x, level) of every live object of `class` with an int `level` field, sorted by x.
unsafe fn leveled(rt: &Runtime, class: &str) -> Vec<(f32, i32)> {
    let mut v: Vec<(f32, i32)> = crate::rules::find_objects(rt, class)
        .into_iter()
        .filter_map(|o| Some((position(rt, o)?[0], field_i32(rt, o, "level").unwrap_or(-1))))
        .collect();
    v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    v
}

fn leveled_json(v: &[(f32, i32)]) -> Json {
    Json::obj()
        .with("count", v.len())
        .with("max_level", v.iter().map(|x| x.1).max())
        .with("list", v.iter().map(|(x, l)| Json::obj().with("x", (*x as f64 * 100.0).round() / 100.0).with("level", *l)).collect::<Vec<_>>())
}

// ------------------------------------------------------------------ world

fn cmd_world(_: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        let r = role(rt);
        let mut j = Json::obj().with("role", r.label()).with("world_auth", static_bool(rt, "NetworkBigBoss", "get_HasWorldAuth")).with("is_client", coop::is_client(rt));
        j.set("players", crate::players::players().count());
        if r == Role::NotInGame {
            return j;
        }
        if let Some(c) = clock(rt) {
            j.set("day", c.island_day);
            j.set("reign_days", c.reign_days);
            j.set("time", (c.time as f64 * 1000.0).round() / 1000.0);
            j.set("night", c.night);
            j.set("season", c.season.map(season_name));
            j.set("season_value", c.season);
            j.set("year", c.year);
            j.set("synced_day", c.synced_day);
        }
        if let Some(cs) = campaign(rt) {
            j.set("island", Json::obj().with("land", call_i32(rt, cs, "get_CurrentLand")).with("biome", field_i32(rt, cs, "biomeIndex")));
        }
        let units: Vec<(&str, i64)> = unit_counts(rt);
        let mut u = Json::obj();
        for (k, v) in &units {
            u.set(k, *v);
        }
        j.set("units", u);
        // Every Wall / Tower object in the scene (FindObjectsOfType, with x and level), plus the
        // kingdom's own registered sets (Kingdom.Walls / Kingdom.Towers).
        let mut walls = leveled_json(&leveled(rt, "Wall"));
        let mut towers = leveled_json(&leveled(rt, "Tower"));
        if let Some(k) = kingdom(rt) {
            let count = |g: &str| invoke_inst(rt, k, g, &mut []).ok().filter(|p| !p.is_null()).and_then(|c| call_i32(rt, c, "get_Count"));
            walls.set("kingdom", count("get_Walls"));
            towers.set("kingdom", count("get_Towers"));
        }
        j.set("walls", walls);
        j.set("towers", towers);
        let castle = kingdom(rt).and_then(|k| invoke_inst(rt, k, "get_castle", &mut []).ok()).filter(|p| !p.is_null());
        j.set("castle", castle.map(|c| Json::obj().with("level", field_i32(rt, c, "level")).with("x", position(rt, c).map(|p| p[0] as f64))));
        if let Some(p) = local_monarch(rt) {
            let w = wallet_of(rt, p);
            j.set(
                "local",
                Json::obj()
                    .with("x", position(rt, p).map(|v| (v[0] as f64 * 100.0).round() / 100.0))
                    .with("coins", w.and_then(|w| currency(rt, w, 0)))
                    .with("gems", w.and_then(|w| currency(rt, w, 1)))
                    .with("steed_type", steed_type_of(rt, p)),
            );
        }
        j
    }
}

// ------------------------------------------------------------------ teleport

fn cmd_teleport(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    let x = match opt_num(req, "x") {
        Ok(x) => x,
        Err(e) => return e,
    };
    let Some(x) = x else { return fail("bad_args", "need x (world x to move the local monarch to)") };
    if !x.is_finite() || x.abs() > 2000.0 {
        return fail("bad_args", format!("x {x} is outside -2000..2000"));
    }
    unsafe {
        if role(rt) == Role::NotInGame {
            return fail("not_in_game", "no campaign running");
        }
        let Some(p) = local_monarch(rt) else { return fail("failed", "local monarch not found") };
        let Some(from) = position(rt, p) else { return fail("failed", "cannot read the monarch position") };
        coop::cancel_move();
        if let Err(e) = set_position(rt, p, [x as f32, from[1], from[2]]) {
            return fail("failed", e);
        }
        // The mover keeps walking to its last goal: point it at the new spot.
        if let Ok(mover) = invoke_inst(rt, p, "get_mover", &mut []) {
            let mut gx = x as f32;
            let mut sp = 0.0f32;
            let _ = invoke_inst(rt, mover, "SetGoalNoHaglet", &mut [&mut gx as *mut f32 as *mut c_void, &mut sp as *mut f32 as *mut c_void]);
        }
        let flash = invoke_inst(rt, p, "TeleportFlash", &mut []).is_ok();
        // Snap the view to the monarch: the camera seeks slowly, and during the opening it
        // holds a fixed target until the player's first real input.
        let cam = snap_camera(rt, p);
        let to = position(rt, p);
        let steed_x = field_ptr(rt, p, "_steed").and_then(|st| position(rt, st)).map(|v| v[0] as f64);
        info!("debug: teleport local monarch {:.2} -> {x:.2} (now {:?})", from[0], to.map(|v| v[0]));
        push_event("teleport", "debug", Json::obj().with("from_x", from[0] as f64).with("x", x));
        Json::obj().with("from_x", from[0] as f64).with("x", to.map(|v| v[0] as f64)).with("steed_x", steed_x).with("flash", flash).with("cameras_snapped", cam)
    }
}

/// Every game camera follows `target` again, snapped (`MainCamera.SetTarget(GameObject, snap,
/// useLead, overwrite)`). Returns how many cameras took the target; the view itself moves on
/// the camera's next LateUpdate, so its position is not read here.
unsafe fn snap_camera(rt: &Runtime, target: Ptr) -> u32 {
    let Some(go) = invoke_inst(rt, target, "get_gameObject", &mut []).ok().filter(|g| !g.is_null()) else { return 0 };
    let Some(k) = rt.class(ACS, "", "MainCamera") else { return 0 };
    let Some(m) = rt.methods_named(k, "SetTarget", 4).into_iter().next() else { return 0 };
    let mut n = 0;
    for cam in crate::rules::find_objects(rt, "MainCamera") {
        let (mut snap, mut lead, mut overwrite) = (1u8, 1u8, 1u8);
        let r = rt.invoke(m, cam, &mut [go, &mut snap as *mut u8 as *mut c_void, &mut lead as *mut u8 as *mut c_void, &mut overwrite as *mut u8 as *mut c_void]);
        if let Err(e) = r {
            warn!("debug: MainCamera.SetTarget: {e}");
            continue;
        }
        n += 1;
    }
    n
}

// ------------------------------------------------------------------ give

fn cmd_give(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    let amount = match opt_num(req, "amount") {
        Ok(a) => a,
        Err(e) => return e,
    };
    let Some(amount) = amount else { return fail("bad_args", "need amount") };
    if amount.fract() != 0.0 || amount == 0.0 || amount.abs() > 10_000.0 {
        return fail("bad_args", format!("amount {amount} must be a whole number in -10000..10000, not 0"));
    }
    let ty = match currency_of(req.get("currency")) {
        Ok(t) => t,
        Err((code, e)) => return fail(code, e),
    };
    let slot = match opt_num(req, "slot") {
        Ok(s) => s.unwrap_or(0.0),
        Err(e) => return e,
    };
    if slot.fract() != 0.0 || !(0.0..=255.0).contains(&slot) {
        return fail("bad_args", format!("slot {slot} is not a player slot"));
    }
    let slot = slot as u8;
    unsafe {
        if let Err(e) = need_authority(rt, "give") {
            return e;
        }
        let list = crate::players::players().list(rt);
        let Some(p) = list.iter().find(|e| e.slot == slot).and_then(|e| e.monarch).map(|m| m as Ptr) else {
            return fail("bad_args", format!("no player in slot {slot} (slots: {:?})", list.iter().map(|e| e.slot).collect::<Vec<_>>()));
        };
        if Some(p) != local_monarch(rt) {
            // Seen live: the host's change to a joined player's wallet stays on the host; that
            // player's own game keeps its count and never hears of it.
            return not_supported(format!("slot {slot} is a remote player: its wallet is synced from that player's own game, so a host-side change would not reach it (only the local monarch's wallet can be given to)"));
        }
        let Some(w) = wallet_of(rt, p) else { return fail("failed", "player has no wallet") };
        let before = currency(rt, w, ty);
        let mut t = ty;
        let mut n = amount.abs() as i32;
        let m = if amount > 0.0 { "AddCurrency" } else { "RemoveCurrency" };
        if let Err(e) = invoke_inst(rt, w, m, &mut [&mut t as *mut i32 as *mut c_void, &mut n as *mut i32 as *mut c_void]) {
            return fail("failed", e);
        }
        let after = currency(rt, w, ty);
        let changed = match (before, after) {
            (Some(b), Some(a)) => Some(a - b),
            _ => None,
        };
        let clamped = changed.map(|c| c != amount as i32);
        info!("debug: give slot {slot} currency {ty} {amount}: {before:?} -> {after:?}");
        push_event("give", "debug", Json::obj().with("slot", slot as u32).with("currency", ty).with("amount", amount).with("before", before).with("after", after));
        Json::obj().with("slot", slot as u32).with("currency", ty).with("before", before).with("after", after).with("changed", changed).with("clamped", clamped)
    }
}

// ------------------------------------------------------------------ set_time

/// A set_time whose day roll is still running (the Director rolls one day per frame).
static PENDING_DAY: Mutex<Option<(i32, u64)>> = Mutex::new(None);

fn cmd_set_time(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        if let Err(e) = need_authority(rt, "set_time") {
            return e;
        }
        let Some(d) = director(rt) else { return fail("failed", "Director not found") };
        let Some(c) = clock(rt) else { return fail("failed", "cannot read the Director clock") };
        if call_bool(rt, d, "get_playing") != Some(true) {
            // Director.Update returns early while not playing: the hours would pile up and roll
            // all at once when the clock starts (seen live during the opening cinematic).
            return not_supported("the Director clock is paused (opening cinematic, or a time stopper); start the campaign first");
        }
        if c.time >= 24.0 {
            return fail("busy", format!("an earlier day roll is still running (clock at {:.1} h); try again after the set_time_done event", c.time));
        }
        let (day, time) = match (opt_num(req, "day"), opt_num(req, "time")) {
            (Ok(d), Ok(t)) => (d, t),
            (Err(e), _) | (_, Err(e)) => return e,
        };
        let plan = match plan_time(c.island_day, c.time, day, time) {
            Ok(p) => p,
            Err((code, e)) => return fail(code, e),
        };
        if plan.skip_days > 0 {
            // The game's own debug day skip: advances 24 h per day, clears the scheduled events
            // and the portals' spawn queues, and tells the kingdom (Kingdom.OnDebugSkipDay).
            // It reads nothing from its DebugTools instance (checked in the dump), so a bare
            // instance serves when the game made none.
            let Some(dt) = debug_tools(rt) else { return not_supported("DebugTools class not found in this build") };
            let mut n = plan.skip_days;
            if let Err(e) = invoke_inst(rt, dt.0, "OnButtonSkipDay", &mut [&mut n as *mut i32 as *mut c_void]) {
                return fail("failed", format!("OnButtonSkipDay: {e}"));
            }
        }
        if plan.advance_hours != 0.0 {
            let mut h = plan.advance_hours;
            if let Err(e) = invoke_inst(rt, d, "AdvanceTime", &mut [&mut h as *mut f32 as *mut c_void]) {
                return fail("failed", format!("AdvanceTime: {e}"));
            }
        }
        if plan.skip_days > 0 {
            *lock(&PENDING_DAY) = Some((plan.target_day, tick_ms() + 30_000));
        }
        let now = call_f32(rt, d, "get_currentTime");
        info!("debug: set_time day {} {:.2} h -> day {} {:.2} h (skip {} days, advance {:.2} h)", c.island_day, c.time, plan.target_day, plan.target_time, plan.skip_days, plan.advance_hours);
        push_event("set_time", "debug", Json::obj().with("from_day", c.island_day).with("from_time", c.time as f64).with("day", plan.target_day).with("time", plan.target_time as f64));
        Json::obj()
            .with("from_day", c.island_day)
            .with("from_time", c.time as f64)
            .with("day", plan.target_day)
            .with("time", plan.target_time as f64)
            .with("skipped_days", plan.skip_days)
            .with("advanced_hours", plan.advance_hours as f64)
            .with("clock_now", now.map(|v| v as f64))
            .with("note", if plan.skip_days > 0 { "the Director rolls one day per frame; a day_changed event follows when the target day is reached" } else { "same day" })
    }
}

// ------------------------------------------------------------------ DebugTools (spawn, day skip)

/// The game's DebugTools object, or a bare instance of the class (no constructor, no Unity
/// object) kept alive by a GC handle. true = the game's own object.
static BARE_DEBUG_TOOLS: AtomicUsize = AtomicUsize::new(0);

unsafe fn debug_tools(rt: &Runtime) -> Option<(Ptr, bool)> {
    let k = rt.class(ACS, "", "DebugTools")?;
    if let Some(o) = singleton(rt, "DebugTools").filter(|o| rt.class_name_of(*o) == "DebugTools") {
        return Some((o, true));
    }
    let h = BARE_DEBUG_TOOLS.load(Ordering::Acquire);
    if h != 0 {
        let o = (rt.api.il2cpp_gchandle_get_target)(h);
        if !o.is_null() {
            return Some((o, false));
        }
    }
    let o = (rt.api.il2cpp_object_new)(k);
    if o.is_null() {
        return None;
    }
    let h = (rt.api.il2cpp_gchandle_new)(o, false);
    BARE_DEBUG_TOOLS.store(h, Ordering::Release);
    info!("debug: no DebugTools object in the scene; using a bare instance for SpawnPrefab/OnButtonSkipDay");
    Some((o, false))
}

const SPAWN_LISTS: [&str; 3] = ["Prefabs/DebugTools/DebugSpawnablePrefabs", "Prefabs/DebugTools/DebugSpawnablePrefabsAlt", "Prefabs/DebugTools/DebugSpawnablePrefabsAlt2"];

/// Every prefab in the game's debug spawn lists (`Resources`, `DebugToolsSpawnPrefabs.spawnPrefabs`).
unsafe fn spawnables(rt: &Runtime) -> Result<Vec<(String, Ptr)>, String> {
    let k = rt.class("UnityEngine.CoreModule.dll", "UnityEngine", "Resources").ok_or("UnityEngine.Resources not found")?;
    let load = rt.methods_named(k, "Load", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)).ok_or("Resources.Load(string) not found")?;
    let mut out = Vec::new();
    let mut found = 0;
    for path in SPAWN_LISTS {
        let asset = rt.invoke(load, std::ptr::null_mut(), &mut [rt.new_string(path)])?;
        if asset.is_null() {
            continue;
        }
        found += 1;
        let Some(list) = field_ptr(rt, asset, "spawnPrefabs") else { continue };
        let Some(items) = field_ptr(rt, list, "_items") else { continue };
        let n = field_i32(rt, list, "_size").unwrap_or(0).max(0) as usize;
        for go in crate::rules::array_items(rt, items, n) {
            if let Some(name) = invoke_inst(rt, go, "get_name", &mut []).ok().and_then(|s| rt.read_string(s)) {
                out.push((name, go));
            }
        }
    }
    if found == 0 {
        return Err("none of the debug spawn lists is in this build's Resources".into());
    }
    Ok(out)
}

/// Host in a session: an instance from the prefab's own synced pool, as the game's spawners do.
unsafe fn spawn_pooled(rt: &Runtime, prefab: Ptr, mut at: [f32; 3]) -> Result<Option<f64>, String> {
    let pool = rt.call_static(ACS, "", "Pool", "GetPoolFromPrefabAsset", &mut [prefab])?;
    if pool.is_null() || rt.get_field::<u8>(pool, "sync") != Some(1) {
        return Err("this one has none".into());
    }
    let layer = crate::rules::managers_field(rt, "world").and_then(|w| invoke_inst(rt, w, "get_gameLayer", &mut []).ok()).filter(|p| !p.is_null()).ok_or("no game layer")?;
    let mut turn = [0.0f32, 0.0, 0.0, 1.0];
    let go = invoke_inst(rt, pool, "FastSpawn", &mut [at.as_mut_ptr() as *mut c_void, turn.as_mut_ptr() as *mut c_void, layer, &mut -1i16 as *mut i16 as *mut c_void, &mut 0u8 as *mut u8 as *mut c_void])?;
    if go.is_null() {
        return Err("the pool gave nothing".into());
    }
    Ok(invoke_inst(rt, go, "get_transform", &mut []).ok().and_then(|t| invoke_inst(rt, t, "get_position", &mut []).ok()).and_then(|b| rt.unbox::<[f32; 3]>(b)).map(|v| v[0] as f64))
}

fn cmd_spawn(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        let list = match spawnables(rt) {
            Ok(l) => l,
            Err(e) => return not_supported(e),
        };
        let Some(name) = req.str("name") else {
            let names: Vec<Json> = list.iter().map(|(n, _)| Json::from(n.as_str())).collect();
            return Json::obj().with("count", names.len()).with("names", names);
        };
        let role = match need_authority(rt, "spawn") {
            Ok(r) => r,
            Err(e) => return e,
        };
        let Some((_, prefab)) = list.iter().find(|(n, _)| n == name).or_else(|| list.iter().find(|(n, _)| n.eq_ignore_ascii_case(name))) else {
            return fail("bad_args", format!("no debug prefab named '{name}' ({} names; spawn without a name lists them)", list.len()));
        };
        let Some((dt, real)) = debug_tools(rt) else { return not_supported("DebugTools class not found in this build") };
        let Some(p) = local_monarch(rt) else { return fail("failed", "local monarch not found") };
        let Some(at) = position(rt, p) else { return fail("failed", "cannot read the monarch position") };
        let dx = match opt_num(req, "dx") {
            Ok(d) => d.unwrap_or(2.0),
            Err(e) => return e,
        };
        if !dx.is_finite() || dx.abs() > 100.0 {
            return fail("bad_args", format!("dx {dx} is outside -100..100"));
        }
        let dx = dx as f32;
        if role == Role::Host && !real {
            // SpawnPrefab sends static RPC 1093 to the clients, whose handler lives on their
            // own DebugTools object; this build makes none, so a client would never get it. What
            // the game itself spawns from a synced pool (the greed) reaches them through the pool.
            return match spawn_pooled(rt, *prefab, [at[0] + dx, at[1], at[2]]) {
                Ok(x) => {
                    info!("debug: spawn '{name}' from its synced pool at x {x:?}");
                    push_event("spawn", "debug", Json::obj().with("name", name).with("x", x));
                    Json::obj().with("name", name).with("x", x).with("pool", true)
                }
                Err(e) => not_supported(format!("in a session only what the game spawns from a synced pool can be spawned ({e}); spawn other things solo or before anyone joins")),
            };
        }
        // Nullable<Vector3>: { hasValue, x, y, z }.
        let mut pos = [0u8; 16];
        pos[0] = 1;
        for (i, v) in [at[0] + dx, at[1], at[2]].iter().enumerate() {
            pos[4 + i * 4..8 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let mut offset = 0.0f32;
        let mut initial: u8 = 1;
        let mut net_id: i16 = -1;
        let r = invoke_inst(rt, dt, "SpawnPrefab", &mut [*prefab, &mut offset as *mut f32 as *mut c_void, pos.as_mut_ptr() as *mut c_void, &mut initial as *mut u8 as *mut c_void, &mut net_id as *mut i16 as *mut c_void]);
        let go = match r {
            Ok(g) if !g.is_null() => g,
            Ok(_) => return fail("failed", format!("SpawnPrefab returned null for '{name}'")),
            Err(e) => return fail("failed", format!("SpawnPrefab: {e}")),
        };
        let spawned = invoke_inst(rt, go, "get_name", &mut []).ok().and_then(|s| rt.read_string(s));
        let x = invoke_inst(rt, go, "get_transform", &mut []).ok().and_then(|t| invoke_inst(rt, t, "get_position", &mut []).ok()).and_then(|b| rt.unbox::<[f32; 3]>(b)).map(|v| v[0] as f64);
        info!("debug: spawn '{name}' -> {spawned:?} at x {x:?} (DebugTools {})", if real { "object" } else { "bare instance" });
        push_event("spawn", "debug", Json::obj().with("name", name).with("x", x));
        Json::obj().with("name", name).with("spawned", spawned).with("x", x).with("debug_tools", if real { "game object" } else { "bare instance" })
    }
}

// ------------------------------------------------------------------ grant_steed

unsafe fn steed_type_value(rt: &Runtime, v: Option<&Json>) -> Result<i32, String> {
    let k = rt.class(ACS, "", "SteedType").ok_or("SteedType not found")?;
    let total = rt.get_static_field::<i32>(k, "Total").unwrap_or(i32::MAX);
    let ty = match v {
        Some(Json::Num(n)) if n.fract() == 0.0 => *n as i32,
        Some(Json::Str(s)) => match s.parse::<i32>() {
            Ok(n) => n,
            // Only an enum constant (static literal) may be read as a static: `value__` is the
            // enum's instance field, and a static read of it goes through the class's (null)
            // static storage.
            Err(_) => match rt.field(k, s) {
                Some(f) if is_static_literal((rt.api.il2cpp_field_get_flags)(f)) => rt.get_static_field::<i32>(k, s).ok_or_else(|| format!("no SteedType named '{s}'"))?,
                // A content-pack steed (`pack/key` or its key).
                _ => match crate::content::mod_type_by_name(s) {
                    Some(t) if crate::content::may_create(rt, t) => return Ok(t),
                    Some(_) => return Err(format!("'{s}' is a content-pack steed whose pack may not be used in this session (it is not client_required, or this is the game's own Steam co-op)")),
                    None => return Err(format!("no SteedType or content steed named '{s}'")),
                },
            },
        },
        _ => return Err("need type (a SteedType name or number)".into()),
    };
    if crate::content::may_create(rt, ty) {
        return Ok(ty);
    }
    if ty < 0 || ty >= total {
        return Err(format!("steed type {ty} is outside 0..{total}"));
    }
    Ok(ty)
}

fn cmd_grant_steed(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        let ty = match steed_type_value(rt, req.get("type")) {
            Ok(t) => t,
            Err(e) => return fail("bad_args", e),
        };
        let slot = match opt_num(req, "slot") {
            Ok(n) => n.unwrap_or(0.0),
            Err(e) => return e,
        };
        if slot < 0.0 || slot.fract() != 0.0 || slot > crate::nplayer::MAX_SLOT as f64 {
            return fail("bad_args", "slot must be a player slot (0 = the host)");
        }
        let authority = need_authority(rt, "grant_steed");
        if let Err(e) = authority {
            return e;
        }
        // In a kmp session the host's steed table (steeds.rs) takes the swap to every game. It
        // runs whenever a shared pack entry is usable; without one nothing would carry it.
        if crate::coop::session_active() && crate::content::shared_live() {
            return match crate::steeds::grant(rt, slot as u8, ty) {
                Ok(after) => {
                    push_event("grant_steed", "debug", Json::obj().with("type", ty).with("slot", slot).with("after", after));
                    Json::obj().with("type", ty).with("slot", slot).with("after", after)
                }
                Err(e) => fail("failed", e),
            };
        }
        if slot != 0.0 {
            return not_supported("only the local monarch can get a steed without a kmp session that runs content packs");
        }
        if let Ok(Role::Host) = authority {
            return not_supported("without a content pack the new steed does not reach the joined games (they keep showing the old one); grant steeds solo or before anyone joins");
        }
        let Some(p) = local_monarch(rt) else { return fail("failed", "local monarch not found") };
        let before = steed_type_of(rt, p);
        let Some(holder) = rt.call_static(ACS, "", "BiomeHolder", "get_Inst", &mut []).ok().filter(|o| !o.is_null()) else { return fail("failed", "BiomeHolder not found") };
        let Some(assets) = invoke_inst(rt, holder, "get_curBiomeAssets", &mut []).ok().filter(|o| !o.is_null()) else { return fail("failed", "no biome assets") };
        let mut t = ty;
        let prefab = match invoke_inst(rt, assets, "GetSteedByType", &mut [&mut t as *mut i32 as *mut c_void]) {
            Ok(o) if !o.is_null() => o,
            Ok(_) => return not_supported(format!("this biome has no steed of type {ty}")),
            Err(e) => return fail("failed", format!("GetSteedByType: {e}")),
        };
        let prefab_ty = field_i32(rt, prefab, "steedType");
        if prefab_ty != Some(ty) {
            // GetSteedByType falls back to the regular horse when the biome lacks the type.
            return not_supported(format!("this biome has no steed of type {ty} (the game offers type {prefab_ty:?} instead)"));
        }
        if before == Some(ty) {
            return Json::obj().with("type", ty).with("before", before).with("after", before).with("note", "already riding that steed type");
        }
        let steed = match crate::nplayer::instantiate(rt, prefab) {
            Ok(o) => o,
            Err(e) => return fail("failed", e),
        };
        if let Some(at) = position(rt, p) {
            let _ = set_position(rt, steed, at);
        }
        // Player.Ride registers the new steed under its fixed net id on the host and replaces
        // the current one (as the stable and shrine paths do).
        let mut replace: u8 = 1;
        let mut apply: u8 = 1;
        if let Err(e) = invoke_inst(rt, p, "Ride", &mut [steed, &mut replace as *mut u8 as *mut c_void, &mut apply as *mut u8 as *mut c_void]) {
            return fail("failed", format!("Player.Ride: {e}"));
        }
        let after = steed_type_of(rt, p);
        info!("debug: grant_steed type {ty}: {before:?} -> {after:?}");
        push_event("grant_steed", "debug", Json::obj().with("type", ty).with("before", before).with("after", after));
        if after != Some(ty) {
            return fail("failed", format!("Player.Ride ran but the monarch rides type {after:?}, not {ty}"));
        }
        Json::obj().with("type", ty).with("before", before).with("after", after)
    }
}

// ------------------------------------------------------------------ polled edges

#[derive(Default)]
struct Seen {
    next: u64,
    next_slow: u64,
    role: Option<Role>,
    day: Option<i32>,
    night: Option<bool>,
    season: Option<i32>,
    land: Option<i32>,
    coins: Option<i32>,
    gems: Option<i32>,
    steed: Option<i32>,
    players: Option<usize>,
    units: Vec<(&'static str, i64)>,
    buildings: Vec<(&'static str, i64)>,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn edge<T: PartialEq + Copy>(slot: &mut Option<T>, now: Option<T>) -> Option<(Option<T>, T)> {
    let now = now?;
    let old = slot.replace(now);
    (old != Some(now)).then_some((old, now))
}

unsafe fn poll(rt: &Runtime) {
    let now = tick_ms();
    let mut g = lock(&SEEN);
    let seen = g.get_or_insert_with(Seen::default);
    if now < seen.next {
        return;
    }
    seen.next = now + 250;
    let r = role(rt);
    if let Some((old, new)) = edge(&mut seen.role, Some(r)) {
        if old.is_some() {
            push_event("role", "game", Json::obj().with("from", old.map(|o| o.label())).with("to", new.label()));
        }
    }
    if r == Role::NotInGame {
        // A new campaign starts from scratch: no edges against the last one.
        let (next, next_slow, role) = (seen.next, seen.next_slow, seen.role);
        *seen = Seen { next, next_slow, role, ..Seen::default() };
        return;
    }
    if let Some(c) = clock(rt) {
        if let Some((Some(old), new)) = edge(&mut seen.day, Some(c.island_day)) {
            push_event("day_changed", "game", Json::obj().with("from", old).with("to", new).with("reign_days", c.reign_days));
            let mut p = lock(&PENDING_DAY);
            if let Some((target, until)) = *p {
                if new >= target || now > until {
                    push_event("set_time_done", "debug", Json::obj().with("target_day", target).with("day", new).with("time", c.time as f64));
                    *p = None;
                }
            }
        }
        if let Some((Some(_), night)) = edge(&mut seen.night, c.night) {
            push_event(if night { "night_fell" } else { "day_broke" }, "game", Json::obj().with("day", c.island_day).with("time", (c.time as f64 * 100.0).round() / 100.0));
        }
        if let Some((Some(old), new)) = edge(&mut seen.season, c.season) {
            push_event("season_changed", "game", Json::obj().with("from", season_name(old)).with("to", season_name(new)).with("day", c.island_day));
        }
    }
    if let Some((Some(old), new)) = edge(&mut seen.land, campaign(rt).and_then(|cs| call_i32(rt, cs, "get_CurrentLand"))) {
        push_event("island_changed", "game", Json::obj().with("from", old).with("to", new));
    }
    if let Some((Some(old), new)) = edge(&mut seen.players, Some(crate::players::players().count())) {
        push_event("players_changed", "game", Json::obj().with("from", old as u64).with("to", new as u64));
    }
    if let Some(p) = local_monarch(rt) {
        if let Some((Some(old), new)) = edge(&mut seen.steed, steed_type_of(rt, p)) {
            push_event("steed_changed", "game", Json::obj().with("from", old).with("to", new));
        }
    }
    if now >= seen.next_slow {
        seen.next_slow = now + 2000;
        // Wallets on the slow poll: coins move one by one while the monarch walks over a pile.
        if let Some(w) = local_monarch(rt).and_then(|p| wallet_of(rt, p)) {
            if let Some((Some(old), new)) = edge(&mut seen.coins, currency(rt, w, 0)) {
                push_event("coins", "game", Json::obj().with("from", old).with("to", new));
            }
            if let Some((Some(old), new)) = edge(&mut seen.gems, currency(rt, w, 1)) {
                push_event("gems", "game", Json::obj().with("from", old).with("to", new));
            }
        }
        let units = unit_counts(rt);
        let ch = changes(&seen.units, &units);
        if !ch.is_empty() {
            let mut d = Json::obj();
            for (k, o, n) in ch {
                d.set(k, Json::obj().with("from", o).with("to", n));
            }
            push_event("units", "game", d);
        }
        seen.units = units;
        let walls = leveled(rt, "Wall");
        let towers = leveled(rt, "Tower");
        let b: Vec<(&'static str, i64)> = vec![
            ("walls", walls.len() as i64),
            ("wall_levels", walls.iter().map(|w| w.1 as i64).sum()),
            ("towers", towers.len() as i64),
            ("tower_levels", towers.iter().map(|w| w.1 as i64).sum()),
        ];
        let ch = changes(&seen.buildings, &b);
        if !ch.is_empty() {
            let mut d = Json::obj();
            for (k, o, n) in ch {
                d.set(k, Json::obj().with("from", o).with("to", n));
            }
            push_event("buildings", "game", d);
        }
        seen.buildings = b;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_log_sequences_and_since() {
        let mut l = EventLog::new(3);
        assert_eq!(l.since(0, 10), Since { events: vec![], missed: 0, next: 0, more: false });
        for i in 0..5u64 {
            assert_eq!(l.push(i * 10, "k", "game", Json::from(i)), i + 1);
        }
        assert_eq!(l.last_seq(), 5);
        // Ring holds 3, 4, 5: a reader at 0 missed 1 and 2.
        let r = l.since(0, 10);
        assert_eq!(r.events.iter().map(|e| e.seq).collect::<Vec<_>>(), [3, 4, 5]);
        assert_eq!((r.missed, r.next, r.more), (2, 5, false));
        // Caught up: nothing new, cursor stays.
        assert_eq!(l.since(5, 10), Since { events: vec![], missed: 0, next: 5, more: false });
        // Limit pages through.
        let r = l.since(2, 2);
        assert_eq!(r.events.iter().map(|e| e.seq).collect::<Vec<_>>(), [3, 4]);
        assert_eq!((r.missed, r.next, r.more), (0, 4, true));
        let r = l.since(r.next, 2);
        assert_eq!(r.events.iter().map(|e| e.seq).collect::<Vec<_>>(), [5]);
        // A cursor from the future (another launch) reads nothing and does not move back.
        assert_eq!(l.since(99, 10).events.len(), 0);
        assert_eq!(l.since(99, 10).missed, 0);
    }

    #[test]
    fn event_log_cursor_far_behind_counts_only_dropped() {
        let mut l = EventLog::new(2);
        for _ in 0..10 {
            l.push(0, "k", "game", Json::Null);
        }
        let r = l.since(3, 10);
        assert_eq!(r.events.iter().map(|e| e.seq).collect::<Vec<_>>(), [9, 10]);
        assert_eq!(r.missed, 5, "4..8 were dropped");
        let r = l.since(0, 1);
        assert_eq!(r.next, 9);
        assert!(r.more);
    }

    #[test]
    fn plan_time_moves_only_forward() {
        // Same day, later hour.
        assert_eq!(plan_time(3, 8.0, None, Some(20.0)).unwrap(), TimePlan { skip_days: 0, advance_hours: 12.0, target_day: 3, target_time: 20.0 });
        // An earlier hour alone means tomorrow.
        assert_eq!(plan_time(3, 8.0, None, Some(6.0)).unwrap(), TimePlan { skip_days: 1, advance_hours: -2.0, target_day: 4, target_time: 6.0 });
        // Day jump keeps the hour unless one is given.
        assert_eq!(plan_time(3, 8.0, Some(5.0), None).unwrap(), TimePlan { skip_days: 2, advance_hours: 0.0, target_day: 5, target_time: 8.0 });
        assert_eq!(plan_time(3, 8.0, Some(5.0), Some(1.5)).unwrap(), TimePlan { skip_days: 2, advance_hours: -6.5, target_day: 5, target_time: 1.5 });
        // Backwards is refused, as is an earlier hour on the same day number.
        assert_eq!(plan_time(3, 8.0, Some(2.0), None).unwrap_err().0, "not_supported");
        assert_eq!(plan_time(3, 8.0, Some(3.0), Some(7.0)).unwrap_err().0, "not_supported");
        assert!(plan_time(3, 8.0, Some(3.0), Some(7.0)).unwrap_err().1.starts_with("not supported: "));
        // Bad arguments.
        assert_eq!(plan_time(3, 8.0, None, None).unwrap_err().0, "bad_args");
        assert_eq!(plan_time(3, 8.0, None, Some(24.0)).unwrap_err().0, "bad_args");
        assert_eq!(plan_time(3, 8.0, Some(0.0), None).unwrap_err().0, "bad_args");
        assert_eq!(plan_time(3, 8.0, Some(4.5), None).unwrap_err().0, "bad_args");
        assert_eq!(plan_time(3, 8.0, Some(3.0 + MAX_SKIP_DAYS as f64 + 1.0), None).unwrap_err().0, "bad_args");
        // The final clock is always ahead of now.
        for (d, t) in [(Some(3.0), Some(9.0)), (Some(10.0), Some(0.0)), (None, Some(0.0))] {
            let p = plan_time(3, 8.0, d, t).unwrap();
            assert!(p.skip_days as f32 * 24.0 + p.advance_hours > 0.0);
        }
    }

    #[test]
    fn currencies_and_seasons() {
        assert_eq!(currency_of(None), Ok(0));
        assert_eq!(currency_of(Some(&Json::from("Gems"))), Ok(1));
        assert_eq!(currency_of(Some(&Json::from("coin"))), Ok(0));
        assert_eq!(currency_of(Some(&Json::from(1))), Ok(1));
        assert_eq!(currency_of(Some(&Json::from(3))).unwrap_err().0, "not_supported");
        assert!(currency_of(Some(&Json::from("gold"))).is_err());
        assert!(currency_of(Some(&Json::from(1.5))).is_err());
        // Only coins and gems; other CurrencyType members (up to Egg, 7) are refused as not
        // supported, anything past them is a bad argument.
        assert_eq!(currency_of(Some(&Json::from(7))).unwrap_err().0, "not_supported");
        assert_eq!(currency_of(Some(&Json::from(8))).unwrap_err().0, "bad_args");
        assert_eq!(currency_of(Some(&Json::from("gold"))).unwrap_err().0, "bad_args");
        // Only enum constants (static + literal) are read by name; `value__` is an instance field.
        assert!(is_static_literal(0x0056));
        assert!(!is_static_literal(0x0006));
        assert!(!is_static_literal(0x0016));
        assert_eq!([1, 2, 4, 8, 3].map(season_name), ["summer", "autumn", "winter", "spring", "unknown"]);
    }

    #[test]
    fn changes_lists_only_moved_entries() {
        let a = [("archers", 2), ("workers", 1)];
        let b = [("archers", 3), ("workers", 1)];
        assert_eq!(changes(&a, &b), [("archers", 2, 3)]);
        assert!(changes(&[], &b).is_empty(), "no baseline, no edge");
    }

    #[test]
    fn opt_num_refuses_non_numbers() {
        let req = Json::obj().with("a", 2.5).with("b", "2").with("c", Json::Null);
        assert_eq!(opt_num(&req, "a").ok(), Some(Some(2.5)));
        assert_eq!(opt_num(&req, "c").ok(), Some(None));
        assert_eq!(opt_num(&req, "missing").ok(), Some(None));
        let e = opt_num(&req, "b").unwrap_err();
        assert_eq!(e.str("code"), Some("bad_args"));
        assert_eq!(e.bool("ok"), Some(false));
    }

    #[test]
    fn edges_need_a_baseline() {
        let mut s: Option<i32> = None;
        assert_eq!(edge(&mut s, Some(1)), Some((None, 1)));
        assert_eq!(edge(&mut s, Some(1)), None);
        assert_eq!(edge(&mut s, None), None);
        assert_eq!(edge(&mut s, Some(2)), Some((Some(1), 2)));
    }
}
