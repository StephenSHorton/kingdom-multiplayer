//! Test-profile isolation (env `KMP_TEST_PROFILE=<name>`), used by the multi-instance rig.
//!
//! When a test profile is set, the loader FAILS CLOSED: if any isolation hook cannot be
//! installed, the process exits before managed game code runs. What it does:
//! - `UnityEngine.Application.get_persistentDataPath` returns
//!   `%LOCALAPPDATA%/kingdom-multiplayer/profiles/<name>`; every managed save/settings path
//!   (Filer `Release/`, Rewired user data, purchase cache, serializer logs) derives from it.
//!   Callers in other assemblies call the method's own code address (checked in the dump), so
//!   one detour covers them. Native Unity writers (Player.log, `Unity/` analytics cache,
//!   PlayerPrefs in the registry) are NOT covered here: the rig passes `-logFile` per
//!   instance and snapshots/restores the registry and hashes `LocalLow/noio` before and after.
//! - Steam stats/achievement writes (Steamworks.NET `SteamUserStats` wrappers) return success
//!   without calling Steam. The game never calls `SteamRemoteStorage`; Steam Auto-Cloud syncs
//!   files in the real `Release/` folder, which test instances no longer touch.
//! - PlayFab (login, cloud saves, user data, analytics events) is cut at the SDK transport:
//!   `PlayFabUnityHttp` / `PlayFabWebRequest` `MakeApiCall` and `Simple{Get,Post,Put}Call`.
//!   By default each call fails like an offline network after a short delay (the transport's
//!   own `OnError` / the caller's error callback), so the game takes its normal offline path.
//!   `KMP_PLAYFAB=drop` drops calls silently instead.
//! - Unity Services Analytics uploads (`Dispatcher.Flush`) are stubbed when present.
//! - Audio is muted every tick, `KMP_WINDOW_POS=x,y` moves this process's own window once
//!   (no activation), `KMP_FPS=n` caps the frame rate (vSync off + targetFrameRate).

use crate::il2cpp::{Ptr, Runtime};
use crate::win::*;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

pub struct Profile {
    pub name: String,
    pub dir: PathBuf,
    pub dir_str: String,
}

static PROFILE: OnceLock<Option<Profile>> = OnceLock::new();

/// Validates `KMP_TEST_PROFILE`. `Err` means it is set but unusable (caller must fail closed).
pub fn profile() -> Result<Option<&'static Profile>, String> {
    let p = PROFILE.get_or_init(|| {
        // A second copy (launcher) without a rig profile uses the fixed profile "second", so a
        // rig run (which always sets KMP_TEST_PROFILE) never writes profiles/second.
        let raw = profile_source(std::env::var_os("KMP_TEST_PROFILE"), crate::second_copy_env())?;
        // Not valid UTF-8 -> keep an invalid name so validation below fails closed.
        let name = raw.to_str().map(str::to_string).unwrap_or_else(|| "\u{FFFD}".to_string());
        Some(Profile { dir: PathBuf::new(), dir_str: String::new(), name })
    });
    let Some(p) = p.as_ref() else { return Ok(None) };
    if p.name.is_empty() || p.name.len() > 32 || !p.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(format!("KMP_TEST_PROFILE '{}' must be 1-32 chars of [A-Za-z0-9_-]", p.name));
    }
    Ok(Some(p))
}

pub fn active() -> bool {
    matches!(profile(), Ok(Some(_)))
}

/// The profile name source: the rig's `KMP_TEST_PROFILE` wins; a second copy without one uses
/// `second`.
pub fn profile_source(test: Option<std::ffi::OsString>, second_copy: bool) -> Option<std::ffi::OsString> {
    test.or_else(|| second_copy.then(|| SECOND_COPY_PROFILE.into()))
}
pub const SECOND_COPY_PROFILE: &str = "second";

static RESOLVED: OnceLock<Profile> = OnceLock::new();

/// The profile with its directory resolved and created.
pub fn resolved() -> Option<&'static Profile> {
    RESOLVED.get()
}

fn resolve_dir(name: &str) -> Result<Profile, String> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or("LOCALAPPDATA not set")?;
    resolve_dir_in(&base, name)
}

fn resolve_dir_in(base: &std::path::Path, name: &str) -> Result<Profile, String> {
    let dir = base.join("kingdom-multiplayer").join("profiles").join(name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    // Unity reports persistentDataPath with forward slashes; keep the same style.
    let dir_str = dir.to_string_lossy().replace('\\', "/");
    let lower = dir_str.to_ascii_lowercase();
    if lower.contains("/locallow/") || lower.contains("/noio/") {
        return Err(format!("profile dir {dir_str} is inside the real save tree"));
    }
    Ok(Profile { name: name.to_string(), dir, dir_str })
}

/// Exits the process at once. Used when isolation was requested but cannot be guaranteed.
pub fn fail_closed(why: &str) -> ! {
    error!("TEST PROFILE FAIL-CLOSED: {why}; terminating the game process before it can touch real saves");
    unsafe { TerminateProcess(GetCurrentProcess(), 0x4B4D50) };
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

// ------------------------------------------------------------------ counters (for `status`)

pub const STUB_NAMES: [&str; 12] = [
    "persistentDataPath",
    "SteamUserStats.SetAchievement",
    "SteamUserStats.StoreStats",
    "SteamUserStats.ResetAllStats",
    "SteamUserStats.other",
    "PlayFab.MakeApiCall",
    "PlayFab.SimpleCall",
    "PlayFab.errorsDelivered",
    "PlayFab.dropped",
    "Analytics.Flush",
    "window.moved",
    "fps.applied",
];
pub static COUNTS: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];
const C_PATH: usize = 0;
const C_SET_ACH: usize = 1;
const C_STORE: usize = 2;
const C_RESET: usize = 3;
const C_STATS_OTHER: usize = 4;
const C_PF_API: usize = 5;
const C_PF_SIMPLE: usize = 6;
const C_PF_ERR: usize = 7;
const C_PF_DROP: usize = 8;
const C_FLUSH: usize = 9;
const C_WIN: usize = 10;
const C_FPS: usize = 11;

fn bump(i: usize) -> u64 {
    COUNTS[i].fetch_add(1, Ordering::Relaxed) + 1
}

fn rt() -> Option<&'static Runtime> {
    crate::shared().map(|s| &s.rt)
}

// ------------------------------------------------------------------ hooks

static PATH_TRAMP: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C-unwind" fn hook_persistent_data_path(mi: *const c_void) -> Ptr {
    // A Rust panic must never unwind into managed frames; with no usable path we fail closed.
    match catch_unwind(AssertUnwindSafe(|| persistent_data_path(mi))) {
        Ok(p) => p,
        Err(_) => fail_closed("persistentDataPath hook panicked"),
    }
}

unsafe fn persistent_data_path(_mi: *const c_void) -> Ptr {
    let n = bump(C_PATH);
    if let (Some(rt), Some(p)) = (rt(), resolved()) {
        if n <= 3 {
            info!("persistentDataPath -> {} (call {n})", p.dir_str);
        }
        let s = rt.new_string(&p.dir_str);
        if !s.is_null() {
            return s;
        }
    }
    // Never reachable in practice (hooks are installed only after both exist); refuse rather than
    // fall through to the real path.
    fail_closed("persistentDataPath hook has no profile/runtime");
}

macro_rules! stub_true {
    ($name:ident, $ctr:expr, $label:expr) => {
        unsafe extern "C-unwind" fn $name(_a: usize, _b: usize, _c: usize, _d: usize) -> usize {
            let _ = catch_unwind(|| {
                let n = bump($ctr);
                if n <= 5 {
                    info!("test profile: stubbed {} (call {n})", $label);
                }
            });
            1
        }
    };
}
stub_true!(stub_set_achievement, C_SET_ACH, "SteamUserStats.SetAchievement");
stub_true!(stub_store_stats, C_STORE, "SteamUserStats.StoreStats");
stub_true!(stub_reset_stats, C_RESET, "SteamUserStats.ResetAllStats");
stub_true!(stub_stats_other, C_STATS_OTHER, "SteamUserStats write");
stub_true!(stub_flush, C_FLUSH, "Unity Services Analytics flush");

/// A PlayFab call waiting to be failed on the main thread (GC handles keep the objects alive).
struct Pending {
    due_ms: u64,
    kind: PendingKind,
}
enum PendingKind {
    /// PlayFabUnityHttp: call `transport.OnError(msg, container)`.
    ApiError { transport: usize, container: usize },
    /// Simple*Call: call `errorCallback.Invoke(msg)`.
    Callback { delegate: usize },
}
static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());
static PF_DROP: AtomicBool = AtomicBool::new(false);
static UNITY_HTTP_CLASS: AtomicUsize = AtomicUsize::new(0);
const PF_DELAY_MS: u64 = 1500;
const PF_ERROR: &str = "kmp test profile: PlayFab is offline in test instances";

unsafe fn container_url(rt: &Runtime, c: Ptr) -> String {
    rt.get_field::<Ptr>(c, "ApiEndpoint").and_then(|s| rt.read_string(s)).unwrap_or_else(|| "?".into())
}

unsafe extern "C-unwind" fn hook_make_api_call(this: Ptr, container: Ptr, mi: *const c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| make_api_call(this, container, mi)));
}

unsafe fn make_api_call(this: Ptr, container: Ptr, _mi: *const c_void) {
    let n = bump(C_PF_API);
    let Some(rt) = rt() else { return };
    let url = container_url(rt, container);
    let unity_http = !this.is_null() && (rt.api.il2cpp_object_get_class)(this) as usize == UNITY_HTTP_CLASS.load(Ordering::Relaxed);
    if PF_DROP.load(Ordering::Relaxed) || !unity_http || container.is_null() {
        bump(C_PF_DROP);
        info!("test profile: PlayFab call #{n} {url} dropped ({})", if unity_http { "KMP_PLAYFAB=drop" } else { "non-UnityHttp transport" });
        return;
    }
    if n <= 20 || n % 100 == 0 {
        info!("test profile: PlayFab call #{n} {url} blocked; failing it as offline in {PF_DELAY_MS} ms");
    }
    let transport = (rt.api.il2cpp_gchandle_new)(this, false);
    let container = (rt.api.il2cpp_gchandle_new)(container, false);
    let mut q = PENDING.lock().unwrap_or_else(|p| p.into_inner());
    q.push(Pending { due_ms: tick_ms() + PF_DELAY_MS, kind: PendingKind::ApiError { transport, container } });
}

unsafe fn simple_call(url: Ptr, error_cb: Ptr, verb: &str) {
    let n = bump(C_PF_SIMPLE);
    let Some(rt) = rt() else { return };
    let u = rt.read_string(url).unwrap_or_default();
    // Never log query strings (signed upload URLs carry tokens).
    let u = u.split('?').next().unwrap_or("").to_string();
    if PF_DROP.load(Ordering::Relaxed) || error_cb.is_null() {
        bump(C_PF_DROP);
        info!("test profile: PlayFab {verb} #{n} {u} dropped");
        return;
    }
    info!("test profile: PlayFab {verb} #{n} {u} blocked; failing it as offline in {PF_DELAY_MS} ms");
    let delegate = (rt.api.il2cpp_gchandle_new)(error_cb, false);
    let mut q = PENDING.lock().unwrap_or_else(|p| p.into_inner());
    q.push(Pending { due_ms: tick_ms() + PF_DELAY_MS, kind: PendingKind::Callback { delegate } });
}

unsafe extern "C-unwind" fn hook_simple_get(_this: Ptr, url: Ptr, _ok: Ptr, err: Ptr, _mi: *const c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| simple_call(url, err, "GET")));
}
unsafe extern "C-unwind" fn hook_simple_post(_this: Ptr, url: Ptr, _payload: Ptr, _ok: Ptr, err: Ptr, _mi: *const c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| simple_call(url, err, "POST")));
}
unsafe extern "C-unwind" fn hook_simple_put(_this: Ptr, url: Ptr, _payload: Ptr, _ok: Ptr, err: Ptr, _mi: *const c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| simple_call(url, err, "PUT")));
}

/// Delivers due PlayFab failures. Main thread only.
unsafe fn deliver_pending(rt: &Runtime) {
    let now = tick_ms();
    let due: Vec<Pending> = {
        let mut q = PENDING.lock().unwrap_or_else(|p| p.into_inner());
        let (due, keep): (Vec<_>, Vec<_>) = q.drain(..).partition(|p| p.due_ms <= now);
        *q = keep;
        due
    };
    for p in due {
        let msg = rt.new_string(PF_ERROR);
        let r = match p.kind {
            PendingKind::ApiError { transport, container } => {
                let t = (rt.api.il2cpp_gchandle_get_target)(transport);
                let c = (rt.api.il2cpp_gchandle_get_target)(container);
                let k = if t.is_null() { std::ptr::null_mut() } else { (rt.api.il2cpp_object_get_class)(t) };
                let r = match (k.is_null() || c.is_null(), rt.method(k, "OnError", 2)) {
                    (false, Some(m)) => rt.invoke(m, t, &mut [msg as *mut c_void, c as *mut c_void]).map(|_| ()),
                    _ => Err("OnError unavailable".into()),
                };
                (rt.api.il2cpp_gchandle_free)(transport);
                (rt.api.il2cpp_gchandle_free)(container);
                r
            }
            PendingKind::Callback { delegate } => {
                let d = (rt.api.il2cpp_gchandle_get_target)(delegate);
                let k = if d.is_null() { std::ptr::null_mut() } else { (rt.api.il2cpp_object_get_class)(d) };
                let r = match (k.is_null(), rt.method(k, "Invoke", 1)) {
                    (false, Some(m)) => rt.invoke(m, d, &mut [msg as *mut c_void]).map(|_| ()),
                    _ => Err("Invoke unavailable".into()),
                };
                (rt.api.il2cpp_gchandle_free)(delegate);
                r
            }
        };
        let n = bump(C_PF_ERR);
        if let Err(e) = r {
            warn!("test profile: delivering PlayFab offline error #{n} raised: {e}");
        } else if n <= 20 {
            info!("test profile: delivered PlayFab offline error #{n}");
        }
    }
}

// ------------------------------------------------------------------ install

struct Target {
    image: &'static str,
    ns: &'static str,
    class: &'static str,
    method: &'static str,
    argc: u32,
    hook: usize,
    /// Hook every overload with this name/argc (e.g. SetStat(string,int) and (string,float)).
    all_overloads: bool,
    required: bool,
}

const STEAMWORKS: &str = "com.rlabrecque.steamworks.net.dll";
const PLAYFAB: &str = "PlayFab.dll";

fn targets() -> Vec<Target> {
    let t = |image, ns, class, method, argc, hook: usize, required| Target { image, ns, class, method, argc, hook, all_overloads: false, required };
    let mut v = vec![
        t(STEAMWORKS, "Steamworks", "SteamUserStats", "SetAchievement", 1, stub_set_achievement as *const () as usize, true),
        t(STEAMWORKS, "Steamworks", "SteamUserStats", "StoreStats", 0, stub_store_stats as *const () as usize, true),
        t(STEAMWORKS, "Steamworks", "SteamUserStats", "ResetAllStats", 1, stub_reset_stats as *const () as usize, true),
        t(STEAMWORKS, "Steamworks", "SteamUserStats", "ClearAchievement", 1, stub_stats_other as *const () as usize, false),
        t(STEAMWORKS, "Steamworks", "SteamUserStats", "IndicateAchievementProgress", 3, stub_stats_other as *const () as usize, false),
        t(STEAMWORKS, "Steamworks", "SteamUserStats", "UpdateAvgRateStat", 3, stub_stats_other as *const () as usize, false),
        Target { all_overloads: true, ..t(STEAMWORKS, "Steamworks", "SteamUserStats", "SetStat", 2, stub_stats_other as *const () as usize, false) },
        t(PLAYFAB, "PlayFab.Internal", "PlayFabUnityHttp", "MakeApiCall", 1, hook_make_api_call as *const () as usize, true),
        t(PLAYFAB, "PlayFab.Internal", "PlayFabUnityHttp", "SimpleGetCall", 3, hook_simple_get as *const () as usize, true),
        t(PLAYFAB, "PlayFab.Internal", "PlayFabUnityHttp", "SimplePostCall", 4, hook_simple_post as *const () as usize, true),
        t(PLAYFAB, "PlayFab.Internal", "PlayFabUnityHttp", "SimplePutCall", 4, hook_simple_put as *const () as usize, true),
        t(PLAYFAB, "PlayFab.Internal", "PlayFabWebRequest", "MakeApiCall", 1, hook_make_api_call as *const () as usize, true),
        t(PLAYFAB, "PlayFab.Internal", "PlayFabWebRequest", "SimpleGetCall", 3, hook_simple_get as *const () as usize, true),
        t(PLAYFAB, "PlayFab.Internal", "PlayFabWebRequest", "SimplePostCall", 4, hook_simple_post as *const () as usize, true),
        t(PLAYFAB, "PlayFab.Internal", "PlayFabWebRequest", "SimplePutCall", 4, hook_simple_put as *const () as usize, true),
        t("Unity.Services.Analytics.dll", "Unity.Services.Analytics.Internal", "Dispatcher", "Flush", 0, stub_flush as *const () as usize, false),
    ];
    v.shrink_to_fit();
    v
}

/// Installs every isolation hook. Must run in `post_init` (before managed game code runs).
/// Returns Err on any failure of a required piece; the caller fails closed.
pub unsafe fn install(rt: &Runtime, name: &str) -> Result<(), String> {
    let p = resolve_dir(name)?;
    info!("test profile '{}': saves and settings -> {}", p.name, p.dir_str);
    let _ = RESOLVED.set(p);
    PF_DROP.store(std::env::var("KMP_PLAYFAB").map(|v| v == "drop").unwrap_or(false), Ordering::Relaxed);
    if let Some(k) = rt.class(PLAYFAB, "PlayFab.Internal", "PlayFabUnityHttp") {
        UNITY_HTTP_CLASS.store(k as usize, Ordering::Relaxed);
    }

    // 1. save path
    let app = rt.class("UnityEngine.CoreModule.dll", "UnityEngine", "Application").ok_or("UnityEngine.Application not found")?;
    let m = rt.method(app, "get_persistentDataPath", 0).ok_or("Application.get_persistentDataPath not found")?;
    let ptr = rt.method_pointer(m).filter(|p| rt.in_module(*p)).ok_or("get_persistentDataPath has no code in GameAssembly")?;
    let h = crate::detour::install_into(ptr, hook_persistent_data_path as *const () as usize, &PATH_TRAMP)
        .map_err(|e| format!("cannot hook get_persistentDataPath: {e}"))?;
    info!("test profile: hooked Application.get_persistentDataPath at GameAssembly+0x{:X} (stole {})", ptr - rt.base, h.stolen);

    // 2. stubs
    let mut installed = 0;
    for t in targets() {
        let Some(k) = rt.class(t.image, t.ns, t.class) else {
            if t.required {
                return Err(format!("{}.{} not found in {}", t.ns, t.class, t.image));
            }
            info!("test profile: optional {}.{} not present; skipped", t.class, t.method);
            continue;
        };
        let ms = if t.all_overloads { rt.methods_named(k, t.method, t.argc) } else { rt.method(k, t.method, t.argc as i32).into_iter().collect() };
        if ms.is_empty() {
            if t.required {
                return Err(format!("{}.{}/{} not found", t.class, t.method, t.argc));
            }
            continue;
        }
        for m in ms {
            let Some(ptr) = rt.method_pointer(m).filter(|p| rt.in_module(*p)) else {
                if t.required {
                    return Err(format!("{}.{} has no code pointer", t.class, t.method));
                }
                continue;
            };
            match crate::detour::install(ptr, t.hook) {
                Ok(h) => {
                    installed += 1;
                    info!("test profile: stubbed {}.{}/{} at GameAssembly+0x{:X} (stole {})", t.class, t.method, t.argc, ptr - rt.base, h.stolen);
                }
                Err(e) if t.required => return Err(format!("cannot stub {}.{}: {e}", t.class, t.method)),
                Err(e) => warn!("test profile: optional stub {}.{} refused: {e}", t.class, t.method),
            }
        }
    }
    info!("test profile: {installed} stubs installed (Steam stats, PlayFab transport, analytics)");
    Ok(())
}

// ------------------------------------------------------------------ per-tick work (main thread)

static WINDOW_DONE: AtomicBool = AtomicBool::new(false);
static WINDOW_TRIES: AtomicU64 = AtomicU64::new(0);
static FPS_LAST_MS: AtomicU64 = AtomicU64::new(0);
static RUN_BG_DONE: AtomicBool = AtomicBool::new(false);

/// `Application.runInBackground = true`: an unfocused window keeps simulating (several game
/// copies on one desktop). Main thread.
pub unsafe fn run_in_background(rt: &Runtime, why: &str) -> bool {
    match rt.icall("UnityEngine.Application::set_runInBackground") {
        Some(p) => {
            let f: unsafe extern "C" fn(bool) = std::mem::transmute(p);
            f(true);
            info!("Application.runInBackground = true ({why})");
            true
        }
        None => {
            warn!("set_runInBackground icall not found ({why})");
            false
        }
    }
}

pub unsafe fn tick(rt: &Runtime) {
    deliver_pending(rt);
    if !WINDOW_DONE.load(Ordering::Relaxed) {
        place_window();
    }
    if !RUN_BG_DONE.swap(true, Ordering::Relaxed) {
        // Several instances share one desktop: keep unfocused ones simulating.
        run_in_background(rt, "isolated instance");
    }
    if let Some(fps) = std::env::var("KMP_FPS").ok().and_then(|v| v.parse::<i32>().ok()).filter(|f| *f > 0) {
        let now = tick_ms();
        // Re-assert every 5 s: the game applies its own quality settings after loading them.
        if now.saturating_sub(FPS_LAST_MS.load(Ordering::Relaxed)) >= 5000 {
            FPS_LAST_MS.store(now, Ordering::Relaxed);
            let vs = rt.icall("UnityEngine.QualitySettings::set_vSyncCount");
            let tf = rt.icall("UnityEngine.Application::set_targetFrameRate");
            if let (Some(vs), Some(tf)) = (vs, tf) {
                let vs: unsafe extern "C" fn(i32) = std::mem::transmute(vs);
                let tf: unsafe extern "C" fn(i32) = std::mem::transmute(tf);
                vs(0);
                tf(fps);
                if bump(C_FPS) == 1 {
                    info!("test profile: frame rate capped at {fps} (vSyncCount 0)");
                }
            }
        }
    }
}

#[repr(C)]
struct EnumCtx {
    pid: u32,
    hwnd: HANDLE,
}

unsafe extern "system" fn enum_cb(hwnd: HANDLE, lp: isize) -> i32 {
    let ctx = &mut *(lp as *mut EnumCtx);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid != ctx.pid || IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let mut cls = [0u16; 64];
    let n = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32);
    if String::from_utf16_lossy(&cls[..n.max(0) as usize]) == "UnityWndClass" {
        ctx.hwnd = hwnd;
        return 0;
    }
    1
}

/// Moves this process's own game window to `KMP_WINDOW_POS=x,y` without activating it.
unsafe fn place_window() {
    let Some((x, y)) = std::env::var("KMP_WINDOW_POS").ok().and_then(|v| {
        let (a, b) = v.split_once(',')?;
        Some((a.trim().parse::<i32>().ok()?, b.trim().parse::<i32>().ok()?))
    }) else {
        WINDOW_DONE.store(true, Ordering::Relaxed);
        return;
    };
    let tries = WINDOW_TRIES.fetch_add(1, Ordering::Relaxed);
    if tries % 30 != 0 {
        return; // look for the window about every 30 ticks
    }
    if tries > 30 * 600 {
        WINDOW_DONE.store(true, Ordering::Relaxed);
        warn!("test profile: game window not found; KMP_WINDOW_POS ignored");
        return;
    }
    let mut ctx = EnumCtx { pid: GetCurrentProcessId(), hwnd: std::ptr::null_mut() };
    EnumWindows(enum_cb, &mut ctx as *mut EnumCtx as isize);
    if ctx.hwnd.is_null() {
        return;
    }
    const SWP_NOSIZE: u32 = 0x1;
    const SWP_NOZORDER: u32 = 0x4;
    const SWP_NOACTIVATE: u32 = 0x10;
    let ok = SetWindowPos(ctx.hwnd, std::ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    WINDOW_DONE.store(true, Ordering::Relaxed);
    bump(C_WIN);
    info!("test profile: moved own window to {x},{y} (ok={ok})");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_copy_profile_name() {
        assert_eq!(profile_source(None, true), Some("second".into()));
        assert_eq!(profile_source(Some("rig3".into()), true), Some("rig3".into()), "rig runs keep their own profile");
        assert_eq!(profile_source(Some("rig0".into()), false), Some("rig0".into()));
        assert_eq!(profile_source(None, false), None, "a normal launch is never isolated");
        let base = std::env::temp_dir().join(format!("kmp-second-{}", std::process::id()));
        let p = resolve_dir_in(&base, SECOND_COPY_PROFILE).unwrap();
        assert!(p.dir_str.ends_with("kingdom-multiplayer/profiles/second"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn profile_dir_is_outside_real_saves() {
        let p = resolve_dir_in(&std::env::temp_dir(), "unit-test-profile").unwrap();
        assert!(p.dir_str.ends_with("kingdom-multiplayer/profiles/unit-test-profile"));
        assert!(!p.dir_str.contains('\\'));
        let _ = std::fs::remove_dir(&p.dir);
    }
}
