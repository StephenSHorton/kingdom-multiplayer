//! Core save sidecar service (docs/design/ECOSYSTEM.md 2.6 and step R4b).
//!
//! Per-campaign mod state that is not per object (the director's rhythm and tier, later
//! Coinfall's draft) lives in small JSON files under the mod home, never inside the game's save:
//! `<home>/sidecar/<mod>/<campaign key>.json`. The home is `%KMP_HOME%` in rig runs (each run has
//! its own) and `%LOCALAPPDATA%/kingdom-multiplayer` otherwise (DECISIONS-2026-12-11 item 6: not the
//! Steam-cloud save folder).
//!
//! - Keys and mod ids are `[A-Za-z0-9_-]{1,64}`; anything else is refused, so a path can never
//!   leave `<home>/sidecar/`.
//! - Writes are atomic: a temp file in the same folder, then a rename over the old file.
//! - "With the game's own save": mods mark their state dirty and register a flusher; the core
//!   hooks `GlobalSaveData.SaveAsync` (where every game save starts) and runs the flushers right
//!   after it. `CloudSaveManager.OnFilerFileSaved*` were tried first: they are subscribed only
//!   while cloud callbacks are on and never fired in rig profiles. A mod may also write at once
//!   (an explicit opt-in that must not wait for the next save).
//! - Host-owned in co-op: only the instance with world authority writes (callers check).

use crate::coop::lock;
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use std::ffi::c_void;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

// ------------------------------------------------------------------ paths (pure)

/// A key or mod id is 1..=64 of `[A-Za-z0-9_-]`.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The campaign key from `CampaignSaveData.realStartDateTime` (a day of the year in this build,
/// not a time), the biome index and the campaign fingerprint (island 0's start `DateTime` ticks,
/// unique per campaign). The fingerprint is what makes the key per campaign: day and biome alone
/// are shared by every campaign started on the same day of the year in that biome, in any slot.
pub fn campaign_key(real_start: i64, biome: i32, fp: u64) -> String {
    format!("c{}-b{}-f{fp:016x}", real_start.max(0), biome.max(0))
}

/// `<root>/sidecar/<mod>/<key>.json`, or why not.
pub fn path_in(root: &Path, mod_id: &str, key: &str) -> Result<PathBuf, String> {
    if !valid_name(mod_id) {
        return Err(format!("bad mod id {mod_id:?}"));
    }
    if !valid_name(key) {
        return Err(format!("bad sidecar key {key:?}"));
    }
    Ok(root.join("sidecar").join(mod_id).join(format!("{key}.json")))
}

/// Atomic write: `<file>.tmp` in the same folder, then rename over `<file>`.
pub fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let dir = path.parent().ok_or("no parent folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename {} -> {}: {e}", tmp.display(), path.display())
    })
}

pub fn save_in(root: &Path, mod_id: &str, key: &str, v: &Json) -> Result<PathBuf, String> {
    let p = path_in(root, mod_id, key)?;
    write_atomic(&p, &v.dump())?;
    Ok(p)
}

pub fn load_in(root: &Path, mod_id: &str, key: &str) -> Result<Option<Json>, String> {
    let p = path_in(root, mod_id, key)?;
    match std::fs::read_to_string(&p) {
        Ok(t) => Json::parse(&t).map(Some).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

pub fn delete_in(root: &Path, mod_id: &str, key: &str) -> Result<bool, String> {
    let p = path_in(root, mod_id, key)?;
    match std::fs::remove_file(&p) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

// ------------------------------------------------------------------ the service (mod home)

fn root() -> PathBuf {
    crate::log::home_dir()
}

pub fn path(mod_id: &str, key: &str) -> Result<PathBuf, String> {
    path_in(&root(), mod_id, key)
}

pub fn save(mod_id: &str, key: &str, v: &Json) -> Result<PathBuf, String> {
    let r = save_in(&root(), mod_id, key, v);
    match &r {
        Ok(p) => info!("sidecar: wrote {}", p.display()),
        Err(e) => error!("sidecar: {mod_id}/{key}: {e}"),
    }
    r
}

pub fn load(mod_id: &str, key: &str) -> Result<Option<Json>, String> {
    load_in(&root(), mod_id, key)
}

pub fn delete(mod_id: &str, key: &str) -> Result<bool, String> {
    delete_in(&root(), mod_id, key)
}

/// A mod's "write my dirty state now" (main thread, after a game save).
pub type Flusher = fn(reason: &str);

static FLUSHERS: Mutex<Vec<(&'static str, Flusher)>> = Mutex::new(Vec::new());
static SAVES_SEEN: AtomicU64 = AtomicU64::new(0);
static LAST_SAVE_FILE: Mutex<String> = Mutex::new(String::new());
static INSTALLED: AtomicBool = AtomicBool::new(false);

pub fn register_flusher(owner: &'static str, f: Flusher) {
    let mut g = lock(&FLUSHERS);
    g.retain(|x| x.0 != owner);
    g.push((owner, f));
}

pub fn saves_seen() -> u64 {
    SAVES_SEEN.load(Ordering::Relaxed)
}

pub fn last_save_file() -> String {
    lock(&LAST_SAVE_FILE).clone()
}

fn after_save(file: String) {
    let n = SAVES_SEEN.fetch_add(1, Ordering::Relaxed) + 1;
    info!("sidecar: game save #{n} ({file}); flushing sidecars");
    *lock(&LAST_SAVE_FILE) = file;
    let fl: Vec<(&'static str, Flusher)> = lock(&FLUSHERS).clone();
    for (owner, f) in fl {
        if catch_unwind(|| f("game save")).is_err() {
            error!("sidecar: flusher of {owner} panicked");
        }
    }
}

static T_SAVE_ASYNC: AtomicUsize = AtomicUsize::new(0);
type SaveAsyncFn = unsafe extern "C-unwind" fn(Ptr, Ptr, *const c_void);

/// `GlobalSaveData.SaveAsync(Action<SaveLoadResult>)`: the game starts writing its save file
/// (`ProgramDirector`'s run loop and `Game.TriggerSave` both end here). The sidecars are written
/// right after the call returns, in the same frame as the game's own save.
unsafe extern "C-unwind" fn h_save_async(this: Ptr, callback: Ptr, mi: *const c_void) {
    std::mem::transmute::<usize, SaveAsyncFn>(T_SAVE_ASYNC.load(Ordering::Acquire))(this, callback, mi);
    let _ = catch_unwind(|| after_save("GlobalSaveData.SaveAsync".to_string()));
}

/// Owner id of the core's own hook links.
pub const OWNER: &str = "sidecar";

/// Hooks the game's save entry once (the first mod that needs sidecars calls it). Returns 1 when
/// hooked.
pub unsafe fn install(rt: &Runtime) -> usize {
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return 1;
    }
    let mut n = 0;
    let p = rt.class(crate::coop::ACS, "", "GlobalSaveData").and_then(|k| rt.method(k, "SaveAsync", 1)).and_then(|mi| rt.method_pointer(mi)).filter(|p| rt.in_module(*p));
    match p {
        Some(p) => match crate::detour::hook(p, OWNER, h_save_async as *const () as usize, &T_SAVE_ASYNC) {
            Ok(hk) => {
                n += 1;
                info!("sidecar: hooked GlobalSaveData.SaveAsync at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
            }
            Err(e) => error!("sidecar: cannot hook GlobalSaveData.SaveAsync: {e}"),
        },
        None => warn!("sidecar: GlobalSaveData.SaveAsync/1 not found"),
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("kmp-sidecar-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn names_and_paths_stay_inside_the_sidecar_folder() {
        let root = PathBuf::from("C:/home");
        assert_eq!(path_in(&root, "director", "c1797000000-b0").unwrap(), root.join("sidecar").join("director").join("c1797000000-b0.json"));
        for bad in ["", "..", "../x", "a/b", "a\\b", "c:", "x.json", "a b", &"k".repeat(65)] {
            assert!(path_in(&root, "director", bad).is_err(), "key {bad:?} must be refused");
            assert!(path_in(&root, bad, "k").is_err(), "mod id {bad:?} must be refused");
        }
        assert!(valid_name("c-1_b2"));
        assert_eq!(campaign_key(345, 3, 0x08df_580a_27b9_adfd), "c345-b3-f08df580a27b9adfd");
        assert_eq!(campaign_key(-5, -1, 0), "c0-b0-f0000000000000000");
        assert_ne!(campaign_key(345, 0, 1), campaign_key(345, 0, 2), "two campaigns started on the same day in the same biome");
        assert!(valid_name(&campaign_key(i32::MAX as i64, 99, u64::MAX)));
    }

    #[test]
    fn save_load_replace_delete_round_trip() {
        let root = tmp_root("rt");
        assert_eq!(load_in(&root, "director", "k1").unwrap(), None);
        let v = Json::obj().with("tier", 2).with("bank", 3.5);
        let p = save_in(&root, "director", "k1", &v).unwrap();
        assert!(p.starts_with(root.join("sidecar")));
        assert_eq!(load_in(&root, "director", "k1").unwrap(), Some(v));
        let v2 = Json::obj().with("tier", 3);
        save_in(&root, "director", "k1", &v2).unwrap();
        assert_eq!(load_in(&root, "director", "k1").unwrap(), Some(v2), "a second save replaces the file");
        assert!(!p.with_extension("json.tmp").exists(), "no temp file left");
        assert!(delete_in(&root, "director", "k1").unwrap());
        assert!(!delete_in(&root, "director", "k1").unwrap());
        assert_eq!(load_in(&root, "director", "k1").unwrap(), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_corrupt_file_is_an_error_not_a_silent_default() {
        let root = tmp_root("bad");
        let p = path_in(&root, "director", "k").unwrap();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "{not json").unwrap();
        assert!(load_in(&root, "director", "k").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
