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
//! - "After the game's own save": mods mark their state dirty and register a flusher; the core
//!   hooks the game's save-completed callbacks (`CloudSaveManager.OnFilerFileSaved*`, the two
//!   handlers the game subscribes to `Filer.OnFileSaved`) and runs the flushers after them. A mod
//!   may also write at once (an explicit opt-in that must not wait for the next save).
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

/// The campaign key from `CampaignSaveData.realStartDateTime` (seconds, set when the campaign is
/// created) and the biome index. Two campaigns started in the same second in two biomes differ.
pub fn campaign_key(real_start: i64, biome: i32) -> String {
    format!("c{}-b{}", real_start.max(0), biome.max(0))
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
    info!("sidecar: game save #{n} completed ({file}); flushing sidecars");
    *lock(&LAST_SAVE_FILE) = file;
    let fl: Vec<(&'static str, Flusher)> = lock(&FLUSHERS).clone();
    for (owner, f) in fl {
        if catch_unwind(|| f("game save")).is_err() {
            error!("sidecar: flusher of {owner} panicked");
        }
    }
}

static T_SAVED_NO_CLOUD: AtomicUsize = AtomicUsize::new(0);
static T_SAVED_CLOUD: AtomicUsize = AtomicUsize::new(0);
type SavedFn = unsafe extern "C-unwind" fn(Ptr, Ptr, Ptr, *const c_void);

unsafe fn file_name(name: Ptr) -> String {
    crate::shared().and_then(|s| s.rt.read_string(name)).unwrap_or_default()
}

unsafe extern "C-unwind" fn h_saved_no_cloud(this: Ptr, name: Ptr, data: Ptr, mi: *const c_void) {
    std::mem::transmute::<usize, SavedFn>(T_SAVED_NO_CLOUD.load(Ordering::Acquire))(this, name, data, mi);
    let _ = catch_unwind(|| after_save(file_name(name)));
}

unsafe extern "C-unwind" fn h_saved_cloud(this: Ptr, name: Ptr, data: Ptr, mi: *const c_void) {
    std::mem::transmute::<usize, SavedFn>(T_SAVED_CLOUD.load(Ordering::Acquire))(this, name, data, mi);
    let _ = catch_unwind(|| after_save(file_name(name)));
}

/// Owner id of the core's own hook links.
pub const OWNER: &str = "sidecar";

/// Hooks the game's save-completed handlers once (the first mod that needs sidecars calls it).
/// Returns how many of the two were hooked.
pub unsafe fn install(rt: &Runtime) -> usize {
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return 2;
    }
    let mut n = 0;
    for (m, h, slot) in [
        ("OnFilerFileSavedNoCloud", h_saved_no_cloud as *const () as usize, &T_SAVED_NO_CLOUD),
        ("OnFilerFileSavedWithCloud", h_saved_cloud as *const () as usize, &T_SAVED_CLOUD),
    ] {
        let p = rt.class(crate::coop::ACS, "", "CloudSaveManager").and_then(|k| rt.method(k, m, 2)).and_then(|mi| rt.method_pointer(mi)).filter(|p| rt.in_module(*p));
        match p {
            Some(p) => match crate::detour::hook(p, OWNER, h, slot) {
                Ok(hk) => {
                    n += 1;
                    info!("sidecar: hooked CloudSaveManager.{m} at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
                }
                Err(e) => error!("sidecar: cannot hook CloudSaveManager.{m}: {e}"),
            },
            None => warn!("sidecar: CloudSaveManager.{m}/2 not found"),
        }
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
        assert_eq!(campaign_key(1797067600, 3), "c1797067600-b3");
        assert_eq!(campaign_key(-5, -1), "c0-b0");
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
