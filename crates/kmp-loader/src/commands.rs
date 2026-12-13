//! Built-in control-channel commands (M2). Later milestones add theirs with `ctl::register`.
//!
//! - `ping` (network thread): liveness, pid, version, ticks so far.
//! - `help` (network thread): the command table (`cmd` short name, `name` = `<ns>.<cmd>`).
//! - `status` (main thread): game state, scene, players, net flags, build gate, profile.
//! - `quit` (main thread): replies, then calls `UnityEngine.Application.Quit()` on the next tick.
//! - `call` (main thread): invokes a static, zero-argument managed method by name and returns
//!   its value when it is a string / bool / int / float (debug aid for later milestones).
//! - `log` (network thread): writes a marker line into kmp.log.

use crate::ctl::{self, Command};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

pub static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn register_builtin() {
    let cmds = [
        Command { name: "ping", main_thread: false, handler: ping, help: "liveness: pid, version, ticks" },
        Command { name: "help", main_thread: false, handler: help, help: "list commands" },
        Command { name: "log", main_thread: false, handler: log_marker, help: "{msg}: write a marker line to kmp.log" },
        Command { name: "status", main_thread: true, handler: status, help: "game state, scene, players, net, build, profile" },
        Command { name: "quit", main_thread: true, handler: quit, help: "Application.Quit() on the next tick" },
        Command { name: "call", main_thread: true, handler: call, help: "{class, method, image?, ns?}: static 0-arg managed call" },
    ];
    for c in cmds {
        ctl::register(c);
    }
    crate::mods::register_commands();
    crate::overlay::register_commands();
    crate::players::register_commands();
    crate::sidecar::register_commands();
    crate::manager::register_commands();
}

fn ping(_: &Json) -> Json {
    Json::obj()
        .with("pong", true)
        .with("pid", unsafe { crate::win::GetCurrentProcessId() })
        .with("version", crate::VERSION)
        .with("ticks", crate::total_ticks())
        .with("profile", crate::testmode::resolved().map(|p| p.name.clone()))
}

fn help(_: &Json) -> Json {
    let list: Vec<Json> = ctl::commands()
        .iter()
        .map(|c| Json::obj().with("cmd", c.name).with("main_thread", c.main_thread).with("help", c.help).with("name", ctl::full_name(c)))
        .collect();
    Json::obj().with("commands", list)
}

fn log_marker(req: &Json) -> Json {
    let msg = req.str("msg").unwrap_or("");
    info!("ctl marker: {}", msg.chars().take(500).collect::<String>());
    Json::obj()
}

const STATE_NAMES: [(i32, &str); 17] = [
    (1, "LoadingLoaderScene"),
    (2, "InitialisingFiler"),
    (4, "Engagement"),
    (8, "LoadingGlobalSaveData"),
    (0x10, "LoadingIslandSaveData"),
    (0x20, "ShowingSplash"),
    (0x40, "LoadingMainScene"),
    (0x80, "BuildingLevel"),
    (0x100, "RunningGame"),
    (0x200, "JoiningGame"),
    (0x400, "ForceDisconnect"),
    (0x800, "PlayfabLogin"),
    (0x1000, "ResolvePlayfabSaveData"),
    (0x2000, "Preload"),
    (0x4000, "ShowSaveWarningScreen"),
    (0x8000, "ClientForceDisconnect"),
    (0x10000, "CleanupBeforeConnect"),
];

pub fn state_name(v: i32) -> String {
    STATE_NAMES.iter().find(|(n, _)| *n == v).map(|(_, s)| s.to_string()).unwrap_or_else(|| format!("0x{v:X}"))
}

const ACS: &str = "Assembly-CSharp.dll";
const CORE: &str = "UnityEngine.CoreModule.dll";

fn err(e: impl Into<String>) -> Json {
    Json::from(e.into())
}

unsafe fn static_bool(rt: &Runtime, class: &str, method: &str) -> Json {
    match rt.call_static(ACS, "", class, method, &mut []) {
        Ok(b) => rt.unbox::<u8>(b).map(|v| Json::Bool(v != 0)).unwrap_or(Json::Null),
        Err(e) => Json::obj().with("error", e),
    }
}

unsafe fn active_scene(rt: &Runtime) -> Result<String, String> {
    let boxed = rt.call_static(CORE, "UnityEngine.SceneManagement", "SceneManager", "GetActiveScene", &mut [])?;
    if boxed.is_null() {
        return Err("GetActiveScene returned null".into());
    }
    // Scene's only field is its handle; pass a pointer to it as GetNameInternal(SceneHandle).
    let handle = (rt.api.il2cpp_object_unbox)(boxed);
    let name = rt.call_static(CORE, "UnityEngine.SceneManagement", "Scene", "GetNameInternal", &mut [handle as *mut c_void])?;
    Ok(rt.read_string(name).unwrap_or_default())
}

unsafe fn managers(rt: &Runtime) -> Option<Ptr> {
    let k = rt.class(ACS, "", "Managers")?;
    if let Some(m) = rt.method(k, "get_Inst", 0) {
        if let Ok(p) = rt.invoke(m, std::ptr::null_mut(), &mut []) {
            if !p.is_null() {
                return Some(p);
            }
        }
    }
    // Fallback: the generic base class keeps the singleton in a static `_Inst`.
    let parent = (rt.api.il2cpp_class_get_parent)(k);
    if parent.is_null() {
        return None;
    }
    rt.get_static_field::<Ptr>(parent, "_Inst").filter(|p| !p.is_null())
}

unsafe fn players(rt: &Runtime) -> Json {
    let Some(m) = managers(rt) else { return Json::obj().with("error", "Managers not available") };
    let Some(kingdom) = rt.get_field::<Ptr>(m, "kingdom").filter(|p| !p.is_null()) else {
        return Json::obj().with("error", "Managers.kingdom is null");
    };
    let p1 = rt.get_field::<Ptr>(kingdom, "playerOne").unwrap_or(std::ptr::null_mut());
    let p2 = rt.get_field::<Ptr>(kingdom, "playerTwo").unwrap_or(std::ptr::null_mut());
    let mut j = Json::obj().with("player_one", !p1.is_null()).with("player_two", !p2.is_null());
    if let Some(arr) = rt.get_field::<Ptr>(kingdom, "_activePlayers").filter(|p| !p.is_null()) {
        let n = (rt.api.il2cpp_array_length)(arr) as usize;
        let mut set = 0;
        for i in 0..n.min(64) {
            // Il2CppArray: klass, monitor, bounds, max_length, then elements at +0x20 (x64).
            if crate::win::read_usize(arr as usize + 0x20 + i * 8).unwrap_or(0) != 0 {
                set += 1;
            }
        }
        j.set("active_slots", n);
        j.set("active", set);
    }
    j
}

fn status(_: &Json) -> Json {
    let Some(s) = crate::shared() else { return Json::obj().with("ok", false).with("error", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        let state = match rt.call_static(ACS, "", "ProgramDirector", "get_state", &mut []) {
            Ok(b) => rt.unbox::<i32>(b).map(|v| Json::from(state_name(v))).unwrap_or(Json::Null),
            Err(e) => err(e),
        };
        let scene = match active_scene(rt) {
            Ok(n) => Json::from(n),
            Err(e) => err(format!("error: {e}")),
        };
        let net = Json::obj()
            .with("online", static_bool(rt, "NetworkBigBoss", "get_IsOnline"))
            .with("world_auth", static_bool(rt, "NetworkBigBoss", "get_HasWorldAuth"))
            .with("client_present", static_bool(rt, "NetworkBigBoss", "get_IsClientPresent"))
            .with("client_caught_up", static_bool(rt, "NetworkBigBoss", "get_HasClientCaughtUp"))
            .with("is_host", static_bool(rt, "ProgramDirector", "get_IsHost"))
            .with("is_client", static_bool(rt, "ProgramDirector", "get_IsClient"));
        let path = rt
            .call_static(CORE, "UnityEngine", "Application", "get_persistentDataPath", &mut [])
            .ok()
            .and_then(|p| rt.read_string(p));
        let stubs: Vec<Json> = crate::testmode::STUB_NAMES
            .iter()
            .zip(crate::testmode::COUNTS.iter())
            .map(|(n, c)| Json::obj().with("name", *n).with("calls", c.load(Ordering::Relaxed)))
            .collect();
        Json::obj()
            .with("pid", crate::win::GetCurrentProcessId())
            .with("state", state)
            .with("scene", scene)
            .with("players", players(rt))
            .with("net", net)
            .with("mp_enabled", crate::MP_ENABLED.load(Ordering::Relaxed))
            .with("build", crate::build_json())
            .with("profile", crate::testmode::resolved().map(|p| p.name.clone()))
            .with("persistent_data_path", path)
            .with("ticks", crate::total_ticks())
            .with("audio_volume", crate::audio_volume_now().map(|v| v as f64))
            .with("ctl_requests", ctl::REQUESTS.load(Ordering::Relaxed))
            .with("test_stubs", stubs)
            .with("coop", crate::coop::status_json(rt))
    }
}

fn quit(_: &Json) -> Json {
    QUIT_REQUESTED.store(true, Ordering::Release);
    info!("ctl: quit requested; Application.Quit() on the next tick");
    Json::obj().with("quitting", true)
}

/// Main thread, from the pump: performs a requested quit after its reply went out.
pub unsafe fn maybe_quit(rt: &Runtime) {
    if !QUIT_REQUESTED.swap(false, Ordering::AcqRel) {
        return;
    }
    let r = rt
        .class(CORE, "UnityEngine", "Application")
        .and_then(|k| rt.methods_named(k, "Quit", 0).into_iter().next())
        .ok_or_else(|| "Application.Quit() not found".to_string())
        .and_then(|m| rt.invoke(m, std::ptr::null_mut(), &mut []));
    match r {
        Ok(_) => info!("Application.Quit() called"),
        Err(e) => error!("Application.Quit() failed: {e}"),
    }
}

fn call(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return Json::obj().with("ok", false).with("error", "runtime not up") };
    let rt = &s.rt;
    let (Some(class), Some(method)) = (req.str("class"), req.str("method")) else {
        return Json::obj().with("ok", false).with("error", "need class and method");
    };
    let image = req.str("image").unwrap_or(ACS);
    let ns = req.str("ns").unwrap_or("");
    unsafe {
        let Some(k) = rt.class(image, ns, class) else { return Json::obj().with("ok", false).with("error", "class not found") };
        let Some(m) = rt.method(k, method, 0) else { return Json::obj().with("ok", false).with("error", "method/0 not found") };
        if !rt.is_static(m) {
            return Json::obj().with("ok", false).with("error", "only static methods");
        }
        match rt.invoke(m, std::ptr::null_mut(), &mut []) {
            Err(e) => Json::obj().with("ok", false).with("error", e),
            Ok(r) if r.is_null() => Json::obj().with("type", "null").with("value", Json::Null),
            Ok(r) => {
                let ty = rt.class_name_of(r);
                let value = match ty.as_str() {
                    "String" => rt.read_string(r).map(Json::from).unwrap_or(Json::Null),
                    "Boolean" => rt.unbox::<u8>(r).map(|v| Json::Bool(v != 0)).unwrap_or(Json::Null),
                    "Int32" => rt.unbox::<i32>(r).map(Json::from).unwrap_or(Json::Null),
                    "UInt32" => rt.unbox::<u32>(r).map(Json::from).unwrap_or(Json::Null),
                    "Int64" => rt.unbox::<i64>(r).map(Json::from).unwrap_or(Json::Null),
                    "Single" => rt.unbox::<f32>(r).map(Json::from).unwrap_or(Json::Null),
                    "Double" => rt.unbox::<f64>(r).map(Json::from).unwrap_or(Json::Null),
                    _ => Json::from(format!("<{ty} object>")),
                };
                Json::obj().with("type", ty).with("value", value)
            }
        }
    }
}
