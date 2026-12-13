//! kingdom-multiplayer loader: a `version.dll` proxy for Kingdom Two Crowns.
//!
//! - Forwards all System32 `version.dll` exports (generated stubs in exports.rs).
//! - In `KingdomTwoCrowns.exe` only: watches for GameAssembly.dll with LdrRegisterDllNotification,
//!   detours `il2cpp_init` / `il2cpp_init_utf16`, and after the runtime is up (main thread):
//!   resolves the il2cpp API by name, verifies the MethodInfo layout, runs the contract check,
//!   installs the self-test tick hooks, and hashes the game files in the background (build gate).
//! - Nothing here may crash the game: every step that fails logs and disables multiplayer.
#![allow(clippy::missing_safety_doc, static_mut_refs)]

#[macro_use]
pub mod log;
pub mod builds;
pub mod coinfall;
pub mod commands;
pub mod config;
pub mod content;
pub mod contract;
pub mod coop;
pub mod counter;
pub mod ctl;
pub mod debug;
pub mod detour;
pub mod director;
mod exports;
pub mod il2cpp;
pub mod joinable;
/// JSON lives in its own crate (kmp-json) so the rig and the MCP views share it.
pub use kmp_json as json;
pub mod mods;
pub mod modnet;
pub mod nplayer;
pub mod offscreen;
pub mod packfiles;
pub mod packnet;
pub mod overlay;
pub mod png;
pub mod gun;
pub mod layer;
pub mod manager;
pub mod players;
pub mod riders;
pub mod rules;
pub mod sidecar;
pub mod steam_session;
pub mod steeds;
pub mod testmode;
pub mod tomledit;
pub mod win;

use std::ffi::{c_char, c_void};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use win::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// What players see and peers must match, before the build id: the crate version, or for a test
/// build `<crate version>-test<n>`. tools/release.ps1 -Test sets `KMP_RELEASE_VERSION` for the build
/// (nothing else does); the code mods keep [`VERSION`].
pub const RELEASE_VERSION: &str = match option_env!("KMP_RELEASE_VERSION") {
    Some(v) => v,
    None => VERSION,
};
const HOST_EXE: &str = "KingdomTwoCrowns.exe";

/// True when the MethodInfo layout check passed and every required contract entry resolved by name.
/// The build hash does not change it: an unknown build with a full contract runs co-op (with a warning).
pub static MP_ENABLED: AtomicBool = AtomicBool::new(false);
static INIT_DONE: AtomicBool = AtomicBool::new(false);
static IL2CPP_HOOKED: AtomicBool = AtomicBool::new(false);
static INIT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static INIT16_TRAMP: AtomicUsize = AtomicUsize::new(0);
static mut REAL_VERSION: HMODULE = std::ptr::null_mut();

pub struct Shared {
    pub rt: il2cpp::Runtime,
    pub cfg: config::Config,
}
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}
static SHARED: OnceLock<Shared> = OnceLock::new();

/// The il2cpp runtime + config, once `post_init` has run.
pub fn shared() -> Option<&'static Shared> {
    SHARED.get()
}

/// True when the main-thread pump runs (control channel and/or test profile).
static PUMP: AtomicBool = AtomicBool::new(false);
/// True when a test profile is active (forces mute, isolation stubs).
static TEST_MODE: AtomicBool = AtomicBool::new(false);
/// True in a second game copy started by the launcher (env `KMP_SECOND_COPY=1`):
/// docs/design/TWO-COPIES-PER-PC.md.
static SECOND_COPY: AtomicBool = AtomicBool::new(false);
/// Save isolation is mandatory (fail-closed): a test profile or a second copy.
static ISOLATED: AtomicBool = AtomicBool::new(false);

/// A rig test profile is active (forced mute, test-only drivers such as the Steam UDP swap).
pub fn test_mode() -> bool {
    TEST_MODE.load(Ordering::Acquire)
}
/// This process is the second game copy on its PC.
pub fn second_copy() -> bool {
    SECOND_COPY.load(Ordering::Acquire)
}
/// `KMP_SECOND_COPY=1` in this process's environment.
pub fn second_copy_env() -> bool {
    std::env::var("KMP_SECOND_COPY").map(|v| v.trim() == "1").unwrap_or(false)
}
/// The configured `local_port` (0 = off).
pub fn config_local_port() -> u16 {
    SHARED.get().map(|s| s.cfg.local_port as u16).unwrap_or(config::DEFAULT_LOCAL_PORT as u16)
}

/// Build gate result for `status`: (label or "unknown", gate state, GameAssembly sha256).
static BUILD_INFO: std::sync::Mutex<Option<(String, String, String)>> = std::sync::Mutex::new(None);

pub fn build_json() -> json::Json {
    let g = BUILD_INFO.lock().unwrap_or_else(|p| p.into_inner());
    let j = match g.as_ref() {
        Some((label, gate, sha)) => json::Json::obj().with("label", label.as_str()).with("gate", gate.as_str()).with("game_assembly_sha256", sha.as_str()),
        None => json::Json::obj().with("gate", "pending"),
    };
    j.with("loader_version", VERSION).with("loader_sha256", SELF_SHA.get().cloned()).with("loader_release", RELEASE_VERSION).with("loader_full", full_version()).with("test_build_stamp", test_build_stamp(testmode::resolved().is_some()))
}

/// Env `KMP_TEST_BUILD_STAMP`: stands in for the dll's build id in [`full_version`], so a rig run
/// (one mirror dll for every instance) can give one instance another build. Honoured only with a
/// test profile (`KMP_TEST_PROFILE`, rig runs); a player's game ignores it.
pub const TEST_BUILD_STAMP_ENV: &str = "KMP_TEST_BUILD_STAMP";

fn test_build_stamp(test_profile: bool) -> Option<String> {
    if !test_profile {
        return None;
    }
    std::env::var(TEST_BUILD_STAMP_ENV).ok().filter(|s| !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_'))
}

/// The loader's full version, `<release version>-<build id>` (e.g. `0.2.0-3da26f97`, a test build
/// `0.2.0-test1-3da26f97`): the build id
/// is the first 8 hex digits of this dll's own sha256. It goes in the kmp handshake
/// (`Hello.mod_version`) and the `kmp_ver` lobby tag, and peers must match it exactly (Stephen
/// 2026-12-12): every copy of one release zip (or one rig dll) matches, any other build does not.
/// `None` until the dll has hashed itself (no session starts before; a placeholder would match
/// another unhashed peer).
pub fn full_version() -> Option<String> {
    compose_full_version(RELEASE_VERSION, SELF_SHA.get().map(|s| s.as_str()), test_build_stamp(testmode::resolved().is_some()).as_deref())
}

fn compose_full_version(version: &str, self_sha: Option<&str>, test_stamp: Option<&str>) -> Option<String> {
    let id = match test_stamp {
        Some(t) => t.to_string(),
        None => self_sha.filter(|s| s.len() >= 8 && s.is_char_boundary(8)).map(|s| s[..8].to_ascii_lowercase())?,
    };
    Some(format!("{version}-{id}"))
}

#[cfg(test)]
mod full_version_tests {
    use super::*;

    #[test]
    fn full_version_is_crate_version_and_dll_build_id() {
        let sha = "3DA26F97aa00bb11cc22dd33ee44ff5566778899aabbccddeeff001122334455";
        assert_eq!(compose_full_version("0.2.0", Some(sha), None).as_deref(), Some("0.2.0-3da26f97"));
        // A test build says so, and both versions still fit the game's refusal dialog.
        let t = compose_full_version("0.2.0-test12", Some(sha), None).unwrap();
        assert_eq!(t, "0.2.0-test12-3da26f97");
        assert!(kmp_net::steam_lobby::version_message(&t, &t).contains(&t), "versions left out");
        assert!(RELEASE_VERSION.starts_with(VERSION));
        // Not hashed yet: no version, so no session can start with a placeholder.
        assert_eq!(compose_full_version("0.2.0", None, None), None);
        assert_eq!(compose_full_version("0.2.0", Some("abc"), None), None);
        // A test stamp replaces the build id.
        assert_eq!(compose_full_version("0.2.0", Some(sha), Some("stampb")).as_deref(), Some("0.2.0-stampb"));
    }

    #[test]
    fn test_build_stamp_needs_a_test_profile() {
        std::env::set_var(TEST_BUILD_STAMP_ENV, "stampb");
        assert_eq!(test_build_stamp(false), None, "a player's game (no test profile) ignores the env");
        assert_eq!(test_build_stamp(true).as_deref(), Some("stampb"));
        std::env::set_var(TEST_BUILD_STAMP_ENV, "bad stamp|x");
        assert_eq!(test_build_stamp(true), None);
        std::env::remove_var(TEST_BUILD_STAMP_ENV);
        assert_eq!(test_build_stamp(true), None);
    }
}

/// GameAssembly.dll sha256 once the build gate hashed it.
pub fn build_sha() -> Option<String> {
    BUILD_INFO.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|(_, _, sha)| sha.clone()).filter(|s| !s.is_empty())
}

/// Configured player cap for a kmp host.
pub fn config_max_players() -> u16 {
    SHARED.get().map(|s| (s.cfg.max_players.clamp(2, nplayer::MAX_PLAYERS as i64)) as u16).unwrap_or(config::DEFAULT_MAX_PLAYERS as u16)
}

pub fn total_ticks() -> u64 {
    TICK_COUNT.iter().map(|c| c.load(Ordering::Relaxed)).sum()
}

pub fn audio_volume_now() -> Option<f32> {
    SHARED.get().and_then(|s| unsafe { audio_volume(&s.rt) })
}

// ------------------------------------------------------------------ DllMain

#[no_mangle]
pub unsafe extern "system" fn DllMain(h: HMODULE, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == 1 {
        DisableThreadLibraryCalls(h);
        // Load the real version.dll by full system path (it is not a KnownDLL, hence the proxy).
        let real = format!("{}\\version.dll", system_dir());
        REAL_VERSION = LoadLibraryW(wide(&real).as_ptr());
        let missing = if REAL_VERSION.is_null() { usize::MAX } else { exports::resolve(REAL_VERSION) };
        let _ = catch_unwind(|| attach(h, missing));
    }
    1
}

fn attach(h: HMODULE, missing_exports: usize) {
    let exe = module_path(std::ptr::null_mut());
    let exe_name = exe.rsplit(['\\', '/']).next().unwrap_or("").to_string();
    if !exe_name.eq_ignore_ascii_case(HOST_EXE) {
        return; // e.g. UnityCrashHandler64.exe: plain proxy, no log, no hooks.
    }
    let test_profile = std::env::var_os("KMP_TEST_PROFILE").is_some();
    let second = second_copy_env();
    // A second copy must never touch the real saves: same fail-closed isolation as a test profile.
    let isolated = test_profile || second;
    if std::env::var("KMP_DISABLE").map(|v| v == "1").unwrap_or(false) {
        if isolated {
            log::init();
            testmode::fail_closed("KMP_DISABLE=1 together with KMP_TEST_PROFILE or KMP_SECOND_COPY");
        }
        return;
    }
    let _ = SELF_PATH.set(module_path(h));
    let cfg = config::Config::load();
    log::set_max_bytes((cfg.log_max_kb.max(64) as u64) * 1024);
    log::init();
    info!(
        "kmp-loader {RELEASE_VERSION} attached: pid={} exe={exe} self={} home={}",
        unsafe { GetCurrentProcessId() },
        module_path(h),
        log::home_dir().display()
    );
    if missing_exports == usize::MAX {
        error!("could not load the real System32 version.dll; forwarding stubs are dead");
    } else {
        info!("forwarding {} version.dll exports ({} unresolved)", exports::EXPORT_NAMES.len(), missing_exports);
    }
    for w in &cfg.warnings {
        warn!("kmp.toml: {w}");
    }
    info!(
        "config: enabled={} mute_audio={} tick_hooks={} tick_methods={:?}",
        cfg.enabled, cfg.mute_audio, cfg.tick_hooks, cfg.tick_methods
    );
    if isolated {
        match testmode::profile() {
            Ok(Some(p)) => info!(
                "{} '{}' requested: isolation hooks are mandatory (fail-closed)",
                if test_profile { "TEST PROFILE" } else { "SECOND COPY profile" },
                p.name
            ),
            Ok(None) => testmode::fail_closed("isolation requested but no profile name"),
            Err(e) => testmode::fail_closed(&e),
        }
        TEST_MODE.store(test_profile, Ordering::Release);
        SECOND_COPY.store(second, Ordering::Release);
        ISOLATED.store(true, Ordering::Release);
        if second {
            info!("SECOND COPY (KMP_SECOND_COPY=1): saves isolated, Steam lobby guard on, auto-join 127.0.0.1:{} (local_port)", cfg.local_port);
        }
    }
    if !cfg.enabled {
        if isolated {
            testmode::fail_closed("kmp.toml has enabled = false");
        }
        info!("disabled by kmp.toml; acting as a plain proxy");
        return;
    }
    let _ = PENDING_CFG.set(cfg);
    unsafe {
        let ga = GetModuleHandleW(wide("GameAssembly.dll").as_ptr());
        if !ga.is_null() {
            warn!("GameAssembly.dll already loaded at attach; trying il2cpp_init hook anyway");
            hook_il2cpp_init(ga);
        }
        let ntdll = GetModuleHandleW(wide("ntdll.dll").as_ptr());
        let reg = GetProcAddress(ntdll, b"LdrRegisterDllNotification\0".as_ptr());
        if reg.is_null() {
            if isolated {
                testmode::fail_closed("LdrRegisterDllNotification not found");
            }
            error!("LdrRegisterDllNotification not found; loader stays idle");
            return;
        }
        let reg: LdrRegisterDllNotificationFn = std::mem::transmute(reg);
        let mut cookie = std::ptr::null_mut();
        let st = reg(0, dll_notification, std::ptr::null_mut(), &mut cookie);
        if st != 0 {
            if isolated {
                testmode::fail_closed(&format!("LdrRegisterDllNotification failed: 0x{st:X}"));
            }
            error!("LdrRegisterDllNotification failed: 0x{st:X}");
        } else {
            info!("waiting for GameAssembly.dll");
        }
    }
}

static PENDING_CFG: OnceLock<config::Config> = OnceLock::new();
/// Path of this loader DLL (for its own build hash).
pub(crate) static SELF_PATH: OnceLock<String> = OnceLock::new();
static SELF_SHA: OnceLock<String> = OnceLock::new();

unsafe extern "system" fn dll_notification(reason: u32, data: *const LdrDllNotificationData, _ctx: *mut c_void) {
    if reason != 1 || data.is_null() || IL2CPP_HOOKED.load(Ordering::Acquire) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let us = (*data).base_dll_name;
        if us.is_null() || (*us).buffer.is_null() {
            return;
        }
        let name = String::from_utf16_lossy(std::slice::from_raw_parts((*us).buffer, ((*us).length / 2) as usize));
        if name.eq_ignore_ascii_case("GameAssembly.dll") {
            info!("GameAssembly.dll mapped at 0x{:X} (size 0x{:X})", (*data).dll_base as usize, (*data).size_of_image);
            hook_il2cpp_init((*data).dll_base);
        }
    }));
}

/// Runs under the loader lock: only patch code, no managed calls.
unsafe fn hook_il2cpp_init(ga: HMODULE) {
    if IL2CPP_HOOKED.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut any = false;
    for (name, hook, slot) in [
        ("il2cpp_init", il2cpp_init_hook as *const () as usize, &INIT_TRAMP),
        ("il2cpp_init_utf16", il2cpp_init_utf16_hook as *const () as usize, &INIT16_TRAMP),
    ] {
        let p = GetProcAddress(ga, format!("{name}\0").as_ptr()) as usize;
        if p == 0 {
            warn!("{name} not exported");
            continue;
        }
        match detour::install_into(p, hook, slot) {
            Ok(h) => {
                any = true;
                info!("hooked {name} at GameAssembly+0x{:X} (stole {} bytes)", p - ga as usize, h.stolen);
            }
            Err(e) => error!("cannot hook {name}: {e}"),
        }
    }
    if !any {
        if ISOLATED.load(Ordering::Acquire) {
            testmode::fail_closed("no il2cpp_init entry point hooked");
        }
        error!("no il2cpp_init entry point hooked; multiplayer disabled");
    }
}

unsafe extern "C-unwind" fn il2cpp_init_hook(domain_name: *const c_char) -> i32 {
    let f: unsafe extern "C-unwind" fn(*const c_char) -> i32 = std::mem::transmute(INIT_TRAMP.load(Ordering::Acquire));
    let r = f(domain_name);
    let _ = catch_unwind(|| post_init("il2cpp_init", r));
    r
}

unsafe extern "C-unwind" fn il2cpp_init_utf16_hook(domain_name: *const u16) -> i32 {
    let f: unsafe extern "C-unwind" fn(*const u16) -> i32 = std::mem::transmute(INIT16_TRAMP.load(Ordering::Acquire));
    let r = f(domain_name);
    let _ = catch_unwind(|| post_init("il2cpp_init_utf16", r));
    r
}

// ------------------------------------------------------------------ init after the runtime is up

fn post_init(via: &str, ret: i32) {
    if INIT_DONE.swap(true, Ordering::AcqRel) {
        return;
    }
    let cfg = PENDING_CFG.get().cloned().unwrap_or_default();
    info!("{via} returned {ret}; initialising on main thread");
    let ga = unsafe { GetModuleHandleW(wide("GameAssembly.dll").as_ptr()) };
    let mut rt = match unsafe { il2cpp::Runtime::new(ga) } {
        Ok(rt) => rt,
        Err(e) => {
            if ISOLATED.load(Ordering::Acquire) {
                testmode::fail_closed(&format!("il2cpp bindings failed: {e}"));
            }
            error!("il2cpp bindings failed: {e}; multiplayer disabled");
            return;
        }
    };
    info!(
        "il2cpp resolved: GameAssembly base=0x{:X} size=0x{:X} domain=0x{:X} images={}",
        rt.base,
        rt.size,
        rt.domain as usize,
        rt.images.len()
    );

    // Build identity from the PE header (fast); full hashes come from the background thread.
    let pe = pe_ident(rt.base);
    let known = pe.and_then(|(ts, sz)| builds::match_pe(ts, sz));
    match (&pe, &known) {
        (Some((ts, sz)), Some(b)) => info!("build: PE ts=0x{ts:x} size=0x{sz:x} matches known build {}", b.label),
        (Some((ts, sz)), None) => warn!("build: PE ts=0x{ts:x} size=0x{sz:x} is NOT a known build"),
        _ => warn!("build: PE header unreadable"),
    }

    let layout_ok = unsafe { verify_layout(&mut rt, known.as_ref()) };
    let report = if layout_ok { unsafe { contract::check(&rt) } } else { contract::Report { total: 0, ok: 0, missing_required: vec!["layout".into()], missing_optional: vec![] } };
    info!(
        "contract check: {}/{} ok, {} required missing, {} optional missing",
        report.ok,
        report.total,
        report.missing_required.len(),
        report.missing_optional.len()
    );
    let mp = layout_ok && report.missing_required.is_empty();
    MP_ENABLED.store(mp, Ordering::Release);

    let shared = SHARED.get_or_init(|| Shared { rt, cfg: cfg.clone() });
    // `test` from here on means "isolated" (test profile or second copy): the isolation hooks,
    // the seam and the pump are mandatory. Test-only behaviour checks `test_mode()`.
    let test = ISOLATED.load(Ordering::Acquire);
    let ctl_port = cfg.effective_ctl_port();
    if test && !layout_ok {
        testmode::fail_closed("MethodInfo layout check failed; isolation hooks impossible");
    }
    if test {
        if let Ok(Some(p)) = testmode::profile() {
            if let Err(e) = unsafe { testmode::install(&shared.rt, &p.name) } {
                testmode::fail_closed(&e);
            }
        }
    }
    // Mods (ECOSYSTEM R4): resolve, then `on_load` in order. `multiplayer` installs the co-op
    // seam only when `mp` (not just `layout_ok`: a build missing a required contract entry gets
    // no seam hooks) and `test || coop_hooks`; `coop-rules` and `riders` need it.
    players::init(shared.cfg.rules.difficulty_params());
    // Core campaign identity (ECOSYSTEM R4b, sidecar.rs): always on once the layout checked out,
    // whichever mods load, so a create, delete or restart is never missed. Pass-through hooks.
    if layout_ok {
        unsafe { sidecar::install(&shared.rt) };
        // The mod manager (manager.rs): core, always on, not in the mod list or the handshake.
        unsafe { manager::install(&shared.rt) };
    }
    let cx = mods::LoadCx { rt: &shared.rt, cfg: &shared.cfg, mp, test, layout_ok, missing_required: &report.missing_required };
    unsafe { mods::load_all(&cx) };
    let seam = mods::is_on(mods::MULTIPLAYER);
    // The main-thread pump drives co-op (admission, leaves, rules, Steam lobby flow) as well as
    // the control channel: without it a normal launch could host but never admit anyone. The
    // villager counter and the mod manager tick on it too, so it runs on every launch whose
    // layout checked out.
    let pump = pump_wanted(layout_ok, test, ctl_port, seam);
    // Self-test tick hooks only on a build whose contract fully resolved (co-op off = game untouched);
    // the test/ctl pump is separate.
    if layout_ok && ((cfg.tick_hooks && mp) || pump) {
        let mut methods = cfg.tick_methods.clone();
        if pump {
            // The pump needs an early, always-running Update (SteamManager) plus the main scene's.
            for m in ["SteamManager.Update", "Game.Update"] {
                if !methods.iter().any(|x| x == m) {
                    methods.insert(0, m.to_string());
                }
            }
        }
        let n = unsafe { install_tick_hooks(&shared.rt, &methods) };
        if pump && n == 0 {
            if test {
                testmode::fail_closed("no main-thread pump hook could be installed (mute impossible)");
            }
            error!("no main-thread pump hook installed; control channel commands will time out");
        }
        PUMP.store(pump, Ordering::Release);
        if seam && !test {
            info!("coop pump: {n} main-thread hooks (co-op work runs every frame; pass-through until host/join)");
        }
    }
    if ctl_port != 0 {
        commands::register_builtin();
        match ctl::start(ctl_port) {
            Ok(p) => {
                info!("control channel listening on 127.0.0.1:{p} (pump={pump}; line-JSON, HTTP /v1 and /mcp)");
                match ctl::write_token_file(&log::home_dir(), p) {
                    Ok(f) => info!("control channel HTTP/MCP token in {}", f.display()),
                    Err(e) => error!("control channel token file: {e}; HTTP/MCP unusable without KMP_CTL_TOKEN"),
                }
            }
            Err(e) => error!("control channel failed: {e}"),
        }
    }
    if mp {
        info!("loader ready: multiplayer ENABLED (contract complete; the build hash only labels the build)");
    } else {
        warn!("loader ready: multiplayer DISABLED (layout_ok={layout_ok}, missing={:?})", report.missing_required);
    }

    let ga_path = module_path(ga);
    let _ = std::thread::Builder::new().name("kmp-hash".into()).spawn(move || {
        let _ = catch_unwind(|| hash_gate(&ga_path, known));
    });
}

/// Whether the main-thread pump (SteamManager/Game.Update hooks driving `ctl::drain` and
/// `coop::tick`) runs: test profiles and the control channel need it, so does every launch where
/// the co-op seam is installed (normal players: `coop_hooks = true`, no ctl port), and since the
/// mod manager (manager.rs, core) every launch whose layout checked out: with `multiplayer`
/// turned off a player must still reach the Mods screen to turn it back on.
pub fn pump_wanted(layout_ok: bool, test: bool, ctl_port: u16, seam_installed: bool) -> bool {
    let _ = (test, ctl_port, seam_installed);
    layout_ok
}

#[cfg(test)]
mod pump_tests {
    use super::pump_wanted;

    #[test]
    fn normal_launch_with_the_seam_runs_the_pump() {
        // A player: no test profile, no ctl port, coop seam installed -> co-op must tick.
        assert!(pump_wanted(true, false, 0, true));
    }

    #[test]
    fn normal_launch_without_the_seam_still_runs_the_mod_manager() {
        // multiplayer off (or coop_hooks = false): the Mods screen must still open and tick.
        assert!(pump_wanted(true, false, 0, false));
        // A failed layout check never hooks anything.
        assert!(!pump_wanted(false, false, 0, true));
        assert!(!pump_wanted(false, true, 47100, true));
    }

    #[test]
    fn rig_and_ctl_keep_the_pump() {
        assert!(pump_wanted(true, true, 0, false));
        assert!(pump_wanted(true, false, 47100, false));
    }
}

/// Verifies that `MethodInfo` starts with `methodPointer`, using Player.Start / Player.Update.
unsafe fn verify_layout(rt: &mut il2cpp::Runtime, known: Option<&builds::Build>) -> bool {
    let Some(player) = rt.class("Assembly-CSharp.dll", "", "Player") else {
        error!("layout check: class Player not found");
        return false;
    };
    let (Some(start), Some(update)) = (rt.method(player, "Start", 0), rt.method(player, "Update", 0)) else {
        error!("layout check: Player.Start/Update not found");
        return false;
    };
    let mut slots = [0usize; 6];
    for (i, s) in slots.iter_mut().enumerate() {
        *s = read_usize(start as usize + i * 8).unwrap_or(0);
    }
    info!(
        "layout: MethodInfo(Player.Start)=0x{:X} slots[0..6]={:?}",
        start as usize,
        slots.iter().map(|s| format!("0x{s:X}")).collect::<Vec<_>>()
    );
    rt.method_ptr_offset = 0;
    let p_start = rt.method_pointer(start).unwrap_or(0);
    let p_update = rt.method_pointer(update).unwrap_or(0);
    let exec = |p: usize| query(p).map(|m| is_executable(m.protect)).unwrap_or(false);
    let names_ok = rt.method_name(start) == "Start" && rt.method_name(update) == "Update";
    let structural = rt.in_module(p_start) && rt.in_module(p_update) && p_start != p_update && exec(p_start) && exec(p_update) && names_ok;
    if !structural {
        error!(
            "layout check FAILED (structural): start=0x{p_start:X} update=0x{p_update:X} names_ok={names_ok}; hooks disabled"
        );
        return false;
    }
    info!(
        "layout structural OK: methodPointer@+0 Player.Start=GameAssembly+0x{:X} Player.Update=GameAssembly+0x{:X}",
        p_start - rt.base,
        p_update - rt.base
    );
    if let Some(b) = known {
        let mut all = true;
        for c in builds::rva_checks(&b.label) {
            let got = rt
                .class("Assembly-CSharp.dll", "", &c.class)
                .and_then(|k| rt.method(k, &c.method, c.argc))
                .and_then(|m| rt.method_pointer(m))
                .map(|p| p.wrapping_sub(rt.base));
            let ok = got == Some(c.rva);
            all &= ok;
            info!(
                "layout rva check {}.{}: expected +0x{:X} got {} -> {}",
                c.class,
                c.method,
                c.rva,
                got.map(|g| format!("+0x{g:X}")).unwrap_or("none".into()),
                if ok { "OK" } else { "MISMATCH" }
            );
        }
        if !all {
            error!("layout check FAILED against known build {}; hooks disabled", b.label);
            return false;
        }
        info!("layout check OK (known build {}: RVA match)", b.label);
    } else {
        warn!("layout check OK (structural only; unknown build, no RVA cross-check)");
    }
    true
}

fn hash_gate(ga_path: &str, known_pe: Option<builds::Build>) {
    let ga = std::path::PathBuf::from(ga_path);
    let dir = ga.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let md = dir.join("KingdomTwoCrowns_Data").join("il2cpp_data").join("Metadata").join("global-metadata.dat");
    if let Some(me) = SELF_PATH.get() {
        match builds::sha256_file(std::path::Path::new(me)) {
            Ok(h) => {
                info!("loader build: kmp-loader {RELEASE_VERSION} sha256 {h}");
                let _ = SELF_SHA.set(h);
            }
            Err(e) => warn!("loader build hash failed: {e:?}"),
        }
    }
    let t0 = tick_ms();
    let (ha, hm) = (builds::sha256_file(&ga), builds::sha256_file(&md));
    let ms = tick_ms() - t0;
    match (&ha, &hm) {
        (Ok(a), Ok(m)) => {
            info!("build gate: sha256 GameAssembly.dll={a} global-metadata.dat={m} ({ms} ms)");
            match builds::match_hashes(a, m) {
                Some(b) => {
                    info!("build gate: OK, known-good build {}", b.label);
                    *BUILD_INFO.lock().unwrap_or_else(|p| p.into_inner()) = Some((b.label.clone(), "ok".into(), a.clone()));
                }
                None => {
                    // Policy (README "Game updates"): an unknown build is allowed when every required
                    // contract entry resolved by name (post_init decided `MP_ENABLED` from that); the
                    // hash only labels it. A missing required entry already kept co-op off.
                    if MP_ENABLED.load(Ordering::Acquire) {
                        warn!("build gate: UNKNOWN build (not in known_builds); every required contract entry resolved, so co-op stays ON for this untested build");
                    } else {
                        warn!("build gate: UNKNOWN build (not in known_builds); co-op stays OFF (required contract entries missing)");
                    }
                    *BUILD_INFO.lock().unwrap_or_else(|p| p.into_inner()) = Some(("unknown".into(), "unknown-build".into(), a.clone()));
                }
            }
            if known_pe.is_some() && builds::match_hashes(a, m).is_none() {
                warn!("build gate: PE header matched a known build but file hashes did not");
            }
        }
        _ => {
            *BUILD_INFO.lock().unwrap_or_else(|p| p.into_inner()) = Some(("unknown".into(), "hash-failed".into(), String::new()));
            // Same policy as an unknown build: the contract check, not the hash, decides.
            warn!("build gate: hashing failed: {:?} / {:?}; build unidentified, co-op follows the contract check", ha.err(), hm.err());
        }
    }
    info!("multiplayer state after build gate: {}", if MP_ENABLED.load(Ordering::Acquire) { "ENABLED" } else { "DISABLED" });
}

// ------------------------------------------------------------------ self-test tick hooks

const MAX_TICK: usize = 4;
static TICK_TRAMP: [AtomicUsize; MAX_TICK] = [const { AtomicUsize::new(0) }; MAX_TICK];
static TICK_COUNT: [AtomicU64; MAX_TICK] = [const { AtomicU64::new(0) }; MAX_TICK];
static TICK_LAST: [AtomicU64; MAX_TICK] = [const { AtomicU64::new(0) }; MAX_TICK];
static TICK_NAMES: OnceLock<Vec<String>> = OnceLock::new();
static LAST_LOG_MS: AtomicU64 = AtomicU64::new(0);
static FIRST_TICK_MS: AtomicU64 = AtomicU64::new(0);
static MUTE_LOGGED: AtomicBool = AtomicBool::new(false);

type UpdateFn = unsafe extern "C-unwind" fn(*mut c_void, *const c_void);

macro_rules! tick_hook {
    ($name:ident, $i:expr) => {
        unsafe extern "C-unwind" fn $name(this: *mut c_void, mi: *const c_void) {
            let _ = catch_unwind(|| on_tick($i));
            let f: UpdateFn = std::mem::transmute(TICK_TRAMP[$i].load(Ordering::Relaxed));
            f(this, mi)
        }
    };
}
tick_hook!(tick_hook_0, 0);
tick_hook!(tick_hook_1, 1);
tick_hook!(tick_hook_2, 2);
tick_hook!(tick_hook_3, 3);
const TICK_FNS: [UpdateFn; MAX_TICK] = [tick_hook_0, tick_hook_1, tick_hook_2, tick_hook_3];

/// Returns how many hooks were installed.
unsafe fn install_tick_hooks(rt: &il2cpp::Runtime, methods: &[String]) -> usize {
    let mut names = Vec::new();
    let mut n = 0;
    for (i, spec) in methods.iter().take(MAX_TICK).enumerate() {
        names.push(spec.clone());
        let Some((cls, m)) = spec.rsplit_once('.') else {
            warn!("tick hook '{spec}': expected Class.Method");
            continue;
        };
        let Some(ptr) = rt.class("Assembly-CSharp.dll", "", cls).and_then(|k| rt.method(k, m, 0)).and_then(|mi| rt.method_pointer(mi)) else {
            warn!("tick hook '{spec}': method not found");
            continue;
        };
        if !rt.in_module(ptr) {
            warn!("tick hook '{spec}': pointer 0x{ptr:X} outside GameAssembly");
            continue;
        }
        match detour::install_into(ptr, TICK_FNS[i] as *const () as usize, &TICK_TRAMP[i]) {
            Ok(h) => {
                n += 1;
                info!("tick hook {spec} installed at GameAssembly+0x{:X} (stole {} bytes)", ptr - rt.base, h.stolen);
            }
            Err(e) => warn!("tick hook {spec}: refused: {e}"),
        }
    }
    let _ = TICK_NAMES.set(names);
    n
}

fn on_tick(i: usize) {
    TICK_COUNT[i].fetch_add(1, Ordering::Relaxed);
    let now = tick_ms();
    let _ = FIRST_TICK_MS.compare_exchange(0, now, Ordering::AcqRel, Ordering::Relaxed);
    let test = TEST_MODE.load(Ordering::Relaxed);
    let isolated = ISOLATED.load(Ordering::Relaxed);
    if let Some(s) = SHARED.get() {
        if s.cfg.mute_audio || test {
            apply_mute(&s.rt);
        }
        if PUMP.load(Ordering::Relaxed) {
            ctl::drain();
            unsafe {
                if isolated {
                    testmode::tick(&s.rt);
                }
                commands::maybe_quit(&s.rt);
                sidecar::tick(&s.rt);
                manager::tick(&s.rt);
                mods::tick(&s.rt);
            }
            players::players().poll();
        }
        if !s.cfg.tick_hooks && !test {
            return; // pump-only: no counter log lines
        }
    }
    let last = LAST_LOG_MS.load(Ordering::Relaxed);
    let since_first = now.saturating_sub(FIRST_TICK_MS.load(Ordering::Relaxed));
    // Once a second for the first two minutes, then once a minute.
    let period = if since_first < 120_000 { 1000 } else { 60_000 };
    if now.saturating_sub(last) >= period && LAST_LOG_MS.compare_exchange(last, now, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
        let names = TICK_NAMES.get().cloned().unwrap_or_default();
        let mut parts = Vec::new();
        for (j, n) in names.iter().enumerate() {
            let c = TICK_COUNT[j].load(Ordering::Relaxed);
            let d = c - TICK_LAST[j].swap(c, Ordering::Relaxed);
            parts.push(format!("{n}={c}(+{d})"));
        }
        let vol = SHARED.get().and_then(|s| unsafe { audio_volume(&s.rt) });
        info!(
            "tick t+{}ms {} audio_volume={} mp={}",
            since_first,
            parts.join(" "),
            vol.map(|v| format!("{v:.2}")).unwrap_or("?".into()),
            if MP_ENABLED.load(Ordering::Relaxed) { "on" } else { "off" }
        );
    }
}

static SET_VOL: AtomicUsize = AtomicUsize::new(0);
static GET_VOL: AtomicUsize = AtomicUsize::new(0);
static VOL_RESOLVED: AtomicBool = AtomicBool::new(false);

fn resolve_audio(rt: &il2cpp::Runtime) {
    if VOL_RESOLVED.swap(true, Ordering::AcqRel) {
        return;
    }
    unsafe {
        for n in ["UnityEngine.AudioListener::set_volume", "UnityEngine.AudioListener::set_volume(System.Single)"] {
            if let Some(p) = rt.icall(n) {
                SET_VOL.store(p as usize, Ordering::Release);
                break;
            }
        }
        for n in ["UnityEngine.AudioListener::get_volume", "UnityEngine.AudioListener::get_volume()"] {
            if let Some(p) = rt.icall(n) {
                GET_VOL.store(p as usize, Ordering::Release);
                break;
            }
        }
    }
    info!(
        "audio icalls: set_volume={} get_volume={}",
        SET_VOL.load(Ordering::Relaxed) != 0,
        GET_VOL.load(Ordering::Relaxed) != 0
    );
}

/// Called on the main thread every tick while `mute_audio` is on: keeps AudioListener.volume at 0
/// (the game may restore its own volume when settings load). Nothing is persisted.
fn apply_mute(rt: &il2cpp::Runtime) {
    resolve_audio(rt);
    let p = SET_VOL.load(Ordering::Relaxed);
    if p == 0 {
        if !MUTE_LOGGED.swap(true, Ordering::AcqRel) {
            error!("mute_audio requested but AudioListener::set_volume icall not found");
        }
        return;
    }
    unsafe {
        let set: unsafe extern "C" fn(f32) = std::mem::transmute(p);
        set(0.0);
    }
    if !MUTE_LOGGED.swap(true, Ordering::AcqRel) {
        info!("audio muted via AudioListener.volume = 0 (re-applied every tick)");
    }
}

unsafe fn audio_volume(rt: &il2cpp::Runtime) -> Option<f32> {
    resolve_audio(rt);
    let p = GET_VOL.load(Ordering::Relaxed);
    if p == 0 {
        return None;
    }
    let get: unsafe extern "C" fn() -> f32 = std::mem::transmute(p);
    Some(get())
}
