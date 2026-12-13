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
//! - "With the game's own save": mods mark their state dirty and register a flusher; the core runs
//!   the flushers once after every game save that succeeded. The game has two save entries, both
//!   on `GlobalSaveData`: `SaveAsync` (the saves while playing, and the deletes), which ends in its
//!   callback on a worker thread (the core tick then flushes on the main thread), and the `Save`
//!   coroutine (a lost crown, Save and Quit, leaving an island), which ends on the main thread
//!   (flushed there, before the game can quit). Both set `_lastSaveHash` only after a save that
//!   succeeded. `CloudSaveManager.OnFilerFileSaved*` were tried first: they are subscribed only
//!   while cloud callbacks are on and never fired in rig profiles. A mod may also write at once
//!   (an explicit opt-in that must not wait for the next save).
//! - Host-owned in co-op: only the instance with world authority writes (callers check).
//!
//! The campaign identity part (ids `k<id>`, slot records, delete with the campaign) is an
//! always-on core service: `install` runs from `post_init` whenever the MethodInfo layout checked
//! out, whichever mods are on, and `tick` (on the main-thread pump) adopts the campaign in play at
//! first sight. Every hook is pass-through (the game's call runs unchanged, our work runs after it
//! inside `catch_unwind`), and nothing is written into the game's save.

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

/// The OLD campaign key (before campaign ids): `CampaignSaveData.realStartDateTime` (a day of the
/// year) and the biome index. Two campaigns started on the same day in one biome shared it. Only
/// used now to adopt such files under a campaign's id key (`adopt_legacy_in`).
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

// ------------------------------------------------------------------ campaign identity (pure)
//
// The save has no stable per-campaign id: `CampaignSaveData.realStartDateTime` is the day of the
// year the campaign object was constructed (its only writer is the constructor:
// `DateTime.Now.DayOfYear`), the coat of arms is player-editable and starts from a default, and
// island 0's start `DateTime` is stamped at every load. Two campaigns started on the same day in
// one biome look alike. So the mod gives each campaign its own random id and keeps it in a
// registry file per save slot, `<home>/sidecar/campaigns/<slot>.json`, never inside the game's
// save (removing the mod leaves the save as vanilla wrote it). The id is minted when the game
// creates a campaign (`GlobalSaveData.CreateNewCampaign`), or the first time an existing
// campaign is seen in a slot with no record. A record also holds the campaign's start day and
// biome: if the slot's campaign no longer matches them (replaced while the mod was off), a new
// id is minted. Mods key their files by `k<id>`.

/// The registry folder under `<home>/sidecar/` (reserved: no mod may use this id).
pub const REGISTRY: &str = "campaigns";

/// A save slot's record.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotRec {
    /// 16 hex digits.
    pub id: String,
    /// `CampaignSaveData.realStartDateTime` (day of year) of the campaign the id belongs to.
    pub real_start: i32,
    /// `CampaignSaveData.biomeIndex`; -1 until first read in play (unknown at creation).
    pub biome: i32,
    /// How the id came about: `created` (the game made the campaign), `adopted` (first seen).
    pub how: String,
    /// Wall-clock milliseconds when the id was minted.
    pub ms: u64,
}

impl SlotRec {
    pub fn json(&self) -> Json {
        Json::obj().with("v", 1).with("id", self.id.clone()).with("real_start", self.real_start).with("biome", self.biome).with("how", self.how.clone()).with("ms", self.ms)
    }
    pub fn from_json(j: &Json) -> Option<SlotRec> {
        let id = j.str("id")?.to_string();
        if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(SlotRec {
            id,
            real_start: j.num("real_start").map(|x| x as i32).unwrap_or(0),
            biome: j.num("biome").map(|x| x as i32).unwrap_or(-1),
            how: j.str("how").unwrap_or("?").to_string(),
            ms: j.num("ms").map(|x| x.max(0.0) as u64).unwrap_or(0),
        })
    }
    /// The key mods file this campaign's state under.
    pub fn key(&self) -> String {
        key_for_id(&self.id)
    }
}

pub fn key_for_id(id: &str) -> String {
    format!("k{id}")
}

pub fn fnv64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

/// 8 hex digits naming the save folder (`Application.persistentDataPath`), so two save folders
/// that share one mod home (a second copy, test profiles) keep their slots apart.
pub fn profile_tag(persistent_path: &str) -> String {
    let norm = persistent_path.replace('\\', "/").trim_end_matches('/').to_ascii_lowercase();
    format!("{:08x}", fnv64(&norm) as u32)
}

/// Registry name of a slot: `p<tag>-s<campaign index>`, or `p<tag>-x<challenge id>` for a
/// challenge.
pub fn slot_name(tag: &str, challenge: Option<i32>, slot: i32) -> String {
    match challenge {
        Some(c) => format!("p{tag}-x{}", c.max(0)),
        None => format!("p{tag}-s{}", slot.max(0)),
    }
}

/// What a slot's record says about the campaign in it now.
#[derive(Clone, Debug, PartialEq)]
pub enum Resolve {
    /// Same campaign.
    Keep,
    /// Same campaign; its biome was not known when the id was minted: record it.
    FillBiome,
    /// No record, or a record of another campaign (`orphan` = that campaign's id).
    Mint { orphan: Option<String> },
}

pub fn resolve(rec: Option<&SlotRec>, real_start: i32, biome: i32) -> Resolve {
    match rec {
        None => Resolve::Mint { orphan: None },
        Some(r) if r.real_start != real_start => Resolve::Mint { orphan: Some(r.id.clone()) },
        Some(r) if r.biome < 0 => Resolve::FillBiome,
        Some(r) if r.biome != biome => Resolve::Mint { orphan: Some(r.id.clone()) },
        Some(_) => Resolve::Keep,
    }
}

/// After the game deleted campaign `idx`: the slot moves of the other campaigns, matched by their
/// object (`List.RemoveAt` shifts every later campaign down one slot, seen live). `None` while
/// the deleted campaign's object is still in the list (the delete has not happened yet).
pub fn moves_after_delete(before: &[usize], after: &[usize], idx: usize) -> Option<Vec<(usize, usize)>> {
    let gone = *before.get(idx)?;
    if gone == 0 || after.contains(&gone) || after.len() > before.len() {
        return None;
    }
    // Only one campaign may have left: if any other object is missing too (a reloaded save
    // builds all-new objects), this is not the delete we were told about.
    if before.iter().enumerate().any(|(j, p)| j != idx && *p != 0 && !after.contains(p)) {
        return None;
    }
    let mut moves = Vec::new();
    for (j, p) in before.iter().enumerate() {
        if j == idx || *p == 0 {
            continue;
        }
        if let Some(k) = after.iter().position(|q| q == p) {
            if k != j {
                moves.push((j, k));
            }
        }
    }
    Some(moves)
}

/// Where `CreateNewCampaign` put the campaign it returned, judged by object: the dump shows a
/// call with a challenge id whose challenge already exists replacing the normal slot
/// `campaigns[idx]`, and a call that only expanded the list returning an object that was there.
#[derive(Clone, Debug, PartialEq)]
pub enum Created {
    /// A new object in campaign slot `k`.
    Slot(usize),
    /// A new challenge campaign (not in the campaigns list).
    Challenge(i32),
    /// Nothing new: the returned object was already in that slot, or is not in the list.
    Nothing,
}

pub fn created_slot(before: &[usize], after: &[usize], made: usize, chal: i32) -> Created {
    if made == 0 {
        return Created::Nothing;
    }
    match after.iter().position(|p| *p == made) {
        Some(k) if before.get(k) != Some(&made) => Created::Slot(k),
        Some(_) => Created::Nothing,
        None if chal != 0 && !before.contains(&made) => Created::Challenge(chal),
        None => Created::Nothing,
    }
}

/// A fresh 64-bit id (not secret: it only has to differ between campaigns).
pub fn mint_id(salt: u64) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let mut z = t ^ ((std::process::id() as u64) << 32) ^ salt ^ N.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    // splitmix64 finaliser
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    format!("{z:016x}")
}

/// Deletes every mod's files of one campaign: `<root>/sidecar/<mod>/<key>.json` and
/// `<key>-prev.json` for each mod folder (not the registry). Returns the files removed.
pub fn delete_campaign_files_in(root: &Path, key: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if !valid_name(key) {
        return out;
    }
    let Ok(rd) = std::fs::read_dir(root.join("sidecar")) else { return out };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_dir() || e.file_name() == REGISTRY {
            continue;
        }
        for name in [format!("{key}.json"), format!("{key}-prev.json")] {
            let p = e.path().join(name);
            if std::fs::remove_file(&p).is_ok() {
                out.push(p);
            }
        }
    }
    out
}

/// Moves files a mod wrote under the old day+biome key (`c<day>-b<biome>`, before ids existed)
/// to the campaign's id key, for each mod folder with such a file and none under the new key.
pub fn adopt_legacy_in(root: &Path, legacy: &str, key: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if !valid_name(legacy) || !valid_name(key) {
        return out;
    }
    let Ok(rd) = std::fs::read_dir(root.join("sidecar")) else { return out };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_dir() || e.file_name() == REGISTRY {
            continue;
        }
        let from = e.path().join(format!("{legacy}.json"));
        let to = e.path().join(format!("{key}.json"));
        if from.exists() && !to.exists() && std::fs::rename(&from, &to).is_ok() {
            out.push(to);
        }
    }
    out
}

/// "Delete everything" (`GlobalSaveData._TryDelete`) for the save folder with registry tag `tag`:
/// removes every slot and challenge record `p<tag>-*.json` found on disk and every mod's files of
/// the campaigns they name. Records of other save folders stay. Returns (record name, its key,
/// files removed) per record.
pub fn wipe_tag_in(root: &Path, tag: &str) -> Vec<(String, Option<String>, Vec<PathBuf>)> {
    let mut out = Vec::new();
    let prefix = format!("p{tag}-");
    if !valid_name(&format!("{prefix}s0")) {
        return out;
    }
    let Ok(rd) = std::fs::read_dir(root.join("sidecar").join(REGISTRY)) else { return out };
    let mut names: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(str::to_string))
        .filter(|n| n.starts_with(&prefix) && valid_name(n))
        .collect();
    names.sort();
    for name in names {
        let rec = load_in(root, REGISTRY, &name).ok().flatten().and_then(|j| SlotRec::from_json(&j));
        let files = rec.as_ref().map(|r| delete_campaign_files_in(root, &r.key())).unwrap_or_default();
        let _ = delete_in(root, REGISTRY, &name);
        out.push((name, rec.map(|r| r.key()), files));
    }
    out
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
    // One flush covers an async save that ended just before.
    ASYNC_SAVED.store(false, Ordering::Release);
    let n = SAVES_SEEN.fetch_add(1, Ordering::Relaxed) + 1;
    info!("sidecar: game save #{n} ({file}); flushing sidecars");
    *lock(&LAST_SAVE_FILE) = file;
    if let Some(sh) = crate::shared() {
        unsafe { check_pending(&sh.rt) };
    }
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
/// (`Game._Run` while playing, after `Game.TriggerSave`, and the campaign deletes). Deletes whose
/// campaign has left the list are finished here; the sidecars wait for the save to succeed.
unsafe extern "C-unwind" fn h_save_async(this: Ptr, callback: Ptr, mi: *const c_void) {
    std::mem::transmute::<usize, SaveAsyncFn>(T_SAVE_ASYNC.load(Ordering::Acquire))(this, callback, mi);
    let _ = catch_unwind(|| {
        if T_SAVE_DONE.load(Ordering::Relaxed) == 0 {
            after_save("GlobalSaveData.SaveAsync (end not hooked)".to_string());
        } else if let Some(sh) = crate::shared() {
            check_pending(&sh.rt);
        }
    });
}

/// The game is quitting: an async save that ended since the last core tick is flushed now.
pub fn flush_before_quit() {
    if ASYNC_SAVED.load(Ordering::Acquire) {
        after_save("GlobalSaveData.SaveAsync, at quit".to_string());
    }
}

static T_SAVE_DONE: AtomicUsize = AtomicUsize::new(0);
static T_MN_SAVE: AtomicUsize = AtomicUsize::new(0);
/// A `SaveAsync` succeeded and the main thread has not flushed yet.
static ASYNC_SAVED: AtomicBool = AtomicBool::new(false);
static SAVES_FAILED: AtomicU64 = AtomicU64::new(0);
type SaveDoneFn = unsafe extern "C-unwind" fn(Ptr, i32, *const c_void);
/// `SaveLoadResult.Success` (a flag).
const SAVE_SUCCESS: i32 = 0x40;

fn save_failed(how: &str) {
    SAVES_FAILED.fetch_add(1, Ordering::Relaxed);
    warn!("sidecar: the game's save failed ({how}); sidecars stay as they were");
}

/// `GlobalSaveData+<>c__DisplayClass90_0.<SaveAsync>b__0(SaveLoadResult)`: that save ended. Runs on
/// whatever thread the file write ended on, so it only leaves word for the next core tick.
unsafe extern "C-unwind" fn h_save_done(this: Ptr, result: i32, mi: *const c_void) {
    std::mem::transmute::<usize, SaveDoneFn>(T_SAVE_DONE.load(Ordering::Acquire))(this, result, mi);
    let _ = catch_unwind(|| {
        if result & SAVE_SUCCESS != 0 {
            ASYNC_SAVED.store(true, Ordering::Release);
        } else {
            save_failed(&format!("SaveAsync, result 0x{result:x}"));
        }
    });
}

/// How a step of the `Save` coroutine ended, from its state before the step, whether it goes on,
/// and the two hashes after it. State 0 = its first step, which ends at once when the save data
/// is what the last save wrote.
#[derive(Debug, PartialEq, Eq)]
pub enum SaveStep {
    Running,
    /// Saved, or nothing had changed since the last save.
    Saved { unchanged: bool },
    Failed,
}

pub fn save_step(before: Option<i32>, more: bool, last: Option<i32>, new: Option<i32>) -> SaveStep {
    match before {
        _ if more => SaveStep::Running,
        Some(0) => SaveStep::Saved { unchanged: true },
        Some(1) if last == new => SaveStep::Saved { unchanged: false },
        // A hash the loader cannot read (a game update renamed a field): flush as before.
        Some(1) if last.is_none() || new.is_none() => SaveStep::Saved { unchanged: false },
        Some(1) => SaveStep::Failed,
        // Already over.
        _ => SaveStep::Running,
    }
}

/// `GlobalSaveData+<Save>d__.MoveNext`: the save the game waits for (a lost crown, Save and Quit).
/// Main thread, and the game may quit right after it, so the sidecars are written here.
unsafe extern "C-unwind" fn h_mn_save(it: Ptr, mi: *const c_void) -> u8 {
    let before = catch_unwind(|| crate::shared().and_then(|sh| iter_state(&sh.rt, it))).ok().flatten();
    let r = std::mem::transmute::<usize, MoveNextFn>(T_MN_SAVE.load(Ordering::Acquire))(it, mi);
    let _ = catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let rt = &sh.rt;
        let last = rt.get_field::<Ptr>(it, "<>4__this").filter(|g| !g.is_null()).and_then(|g| rt.get_field::<i32>(g, "_lastSaveHash"));
        match save_step(before, r != 0, last, rt.get_field::<i32>(it, "<newSaveHash>5__2")) {
            SaveStep::Running => {}
            SaveStep::Saved { unchanged } => after_save(format!("GlobalSaveData.Save{}", if unchanged { ", nothing new in it" } else { "" })),
            SaveStep::Failed => save_failed("Save"),
        }
    }));
    r
}

// ------------------------------------------------------------------ campaign identity (game side)

/// The campaign the game is in now, as mods key it.
#[derive(Clone, Debug)]
pub struct CampaignNow {
    /// `k<id>`: the sidecar key.
    pub key: String,
    /// Registry name of the slot (`p<tag>-s<n>` / `p<tag>-x<challenge>`).
    pub slot: String,
    pub id: String,
    /// Campaign slot index (`GlobalSaveData.currentCampaign`); for a challenge the normal slot.
    pub index: i32,
    /// The challenge id when the game is in a challenge.
    pub challenge: Option<i32>,
}

struct PendingDelete {
    idx: i32,
    /// Every slot's campaign object before the delete call.
    before: Vec<usize>,
    ms: u64,
}

#[derive(Default)]
struct Ident {
    tag: Option<String>,
    /// The save folder (`Application.persistentDataPath`) the tag was made from: old slot-keyed
    /// mod files there follow slot changes (content's `ridden.toml`).
    folder: Option<PathBuf>,
    /// Slot records read so far (`None` = no file).
    recs: Vec<(String, Option<SlotRec>)>,
    generation: u64,
    events: std::collections::VecDeque<Json>,
    pending: Vec<PendingDelete>,
    /// (slot, key) the last `campaign_now` answered.
    current: Option<(String, String)>,
    created: u64,
    deleted: u64,
    adopted: u64,
    /// Keys of campaigns the game deleted or replaced in this launch: never written again.
    gone: Vec<String>,
}

static IDENT: Mutex<Option<Ident>> = Mutex::new(None);

fn with_ident<R>(f: impl FnOnce(&mut Ident) -> R) -> R {
    let mut g = lock(&IDENT);
    f(g.get_or_insert_with(Ident::default))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Ident {
    fn rec(&mut self, root: &Path, name: &str) -> Option<SlotRec> {
        if let Some((_, r)) = self.recs.iter().find(|x| x.0 == name) {
            return r.clone();
        }
        let r = match load_in(root, REGISTRY, name) {
            Ok(Some(j)) => SlotRec::from_json(&j),
            Ok(None) => None,
            Err(e) => {
                error!("sidecar: campaign registry {name}: {e}");
                None
            }
        };
        self.recs.push((name.to_string(), r.clone()));
        r
    }
    fn put(&mut self, root: &Path, name: &str, r: Option<SlotRec>) {
        let res = match &r {
            Some(rec) => save_in(root, REGISTRY, name, &rec.json()).map(|_| ()),
            None => delete_in(root, REGISTRY, name).map(|_| ()),
        };
        if let Err(e) = res {
            error!("sidecar: campaign registry {name}: {e}");
        }
        self.recs.retain(|x| x.0 != name);
        self.recs.push((name.to_string(), r));
    }
    fn event(&mut self, what: &str, j: Json) {
        let line = j.with("event", what).with("ms", now_ms());
        info!("sidecar: campaign {what}: {}", line.dump());
        self.events.push_back(line);
        while self.events.len() > 32 {
            self.events.pop_front();
        }
    }
}

unsafe fn loaded_save(rt: &Runtime) -> Option<Ptr> {
    rt.call_static(crate::coop::ACS, "", "GlobalSaveData", "get_loaded", &mut []).ok().filter(|p| !p.is_null())
}

unsafe fn gsd_i32(rt: &Runtime, gsd: Ptr, m: &str) -> Option<i32> {
    crate::coop::invoke_inst(rt, gsd, m, &mut []).ok().and_then(|b| rt.unbox::<i32>(b))
}

unsafe fn gsd_bool(rt: &Runtime, gsd: Ptr, m: &str) -> Option<bool> {
    crate::coop::invoke_inst(rt, gsd, m, &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0)
}

unsafe fn save_tag(rt: &Runtime) -> String {
    if let Some(t) = with_ident(|id| id.tag.clone()) {
        return t;
    }
    let path = rt.call_static("UnityEngine.CoreModule.dll", "UnityEngine", "Application", "get_persistentDataPath", &mut []).ok().and_then(|s| rt.read_string(s)).unwrap_or_default();
    let t = profile_tag(&path);
    info!("sidecar: save folder {path:?} has registry tag {t}");
    with_ident(|id| {
        id.tag = Some(t.clone());
        id.folder = (!path.is_empty()).then(|| PathBuf::from(&path));
    });
    t
}

/// Old slot-keyed mod files (from before campaign ids) follow a slot change, so a later first
/// sight never hands a stale slot entry to another campaign.
fn legacy_slot_change(id: &Ident, change: crate::content::LegacySlotChange) {
    if let Some(f) = id.folder.as_ref() {
        crate::content::legacy_slot_change(f, change);
    }
}

/// Every slot's campaign object of the loaded save, in slot order (0 = empty).
unsafe fn slot_ptrs(rt: &Runtime) -> Vec<usize> {
    let Some(gsd) = loaded_save(rt) else { return vec![] };
    let Some(list) = rt.get_field::<Ptr>(gsd, "campaigns").filter(|p| !p.is_null()) else { return vec![] };
    let size = rt.get_field::<i32>(list, "_size").unwrap_or(0).max(0) as usize;
    let items = rt.get_field::<Ptr>(list, "_items").unwrap_or(std::ptr::null_mut());
    if items.is_null() {
        return vec![];
    }
    let n = size.min((rt.api.il2cpp_array_length)(items) as usize).min(64);
    (0..n).map(|i| *((items as usize + 0x20 + i * 8) as *const usize)).collect()
}

/// Which campaign the game is in, minting or adopting an id when the slot has none for it.
/// `cs` = `CampaignSaveData.current` (non-null). Main thread; callers checked world authority.
pub unsafe fn campaign_now(rt: &Runtime, cs: Ptr) -> Option<CampaignNow> {
    let gsd = loaded_save(rt)?;
    if gsd_bool(rt, gsd, "get_isClientDummy") == Some(true) {
        return None;
    }
    let in_ch = gsd_bool(rt, gsd, "get_InChallenge").unwrap_or(false);
    let slot = gsd_i32(rt, gsd, "get_currentCampaign")?;
    let chal = if in_ch { gsd_i32(rt, gsd, "get_currentChallenge") } else { None };
    let real = rt.get_field::<i32>(cs, "realStartDateTime").unwrap_or(0);
    let biome = rt.get_field::<i32>(cs, "biomeIndex").unwrap_or(0);
    let tag = save_tag(rt);
    prune_legacy_once(rt);
    let name = slot_name(&tag, chal, slot);
    let root = root();
    Some(with_ident(|id| {
        let rec = id.rec(&root, &name);
        let rec = match resolve(rec.as_ref(), real, biome) {
            Resolve::Keep => rec.unwrap_or_else(|| unreachable!()),
            Resolve::FillBiome => {
                let mut r = rec.unwrap_or_else(|| unreachable!());
                r.biome = biome;
                id.put(&root, &name, Some(r.clone()));
                id.event("biome recorded", Json::obj().with("slot", name.clone()).with("key", r.key()).with("biome", biome));
                r
            }
            Resolve::Mint { orphan } => {
                let r = SlotRec { id: mint_id(fnv64(&name)), real_start: real, biome, how: "adopted".into(), ms: now_ms() };
                id.put(&root, &name, Some(r.clone()));
                let moved = adopt_legacy_in(&root, &campaign_key(real as i64, biome), &r.key());
                id.adopted += 1;
                id.generation += 1;
                id.event(
                    "adopted",
                    Json::obj()
                        .with("slot", name.clone())
                        .with("key", r.key())
                        .with("real_start", real)
                        .with("biome", biome)
                        .with("replaces", orphan.map(|o| key_for_id(&o)))
                        .with("legacy_moved", moved.iter().map(|p| Json::from(p.display().to_string())).collect::<Vec<_>>()),
                );
                r
            }
        };
        let key = rec.key();
        if id.current.as_ref().map(|c| c.0 != name || c.1 != key).unwrap_or(true) {
            let from = id.current.as_ref().map(|c| format!("{} {}", c.0, c.1));
            id.event("switch", Json::obj().with("from", from).with("slot", name.clone()).with("key", key.clone()));
            id.current = Some((name.clone(), key.clone()));
        }
        CampaignNow { key, slot: name.clone(), id: rec.id, index: slot, challenge: chal }
    }))
}

static LEGACY_PRUNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Once per launch, against the save as loaded from disk (the core tick runs it at the title
/// screen, before the player can start a game; `campaign_now` is the fallback): old slot-keyed
/// entries of slots that hold no campaign go. A save with no campaign at all prunes nothing (a
/// delete everything removes the file itself). A new game in an empty slot never calls
/// `CreateNewCampaign` (seen live), so nothing else would stop its first sight from taking a
/// stale entry of that slot. Solo/host only (a client's save is a dummy).
unsafe fn prune_legacy_once(rt: &Runtime) {
    if LEGACY_PRUNED.load(Ordering::Acquire) || crate::coop::is_client(rt) {
        return;
    }
    let Some(gsd) = loaded_save(rt) else { return };
    if gsd_bool(rt, gsd, "get_isClientDummy") != Some(false) {
        return;
    }
    // The loaded save starts out empty during the splash, before the file is read (live: a
    // tick 4 s into boot saw no campaigns in a profile with three): wait for a campaign.
    let live: Vec<i32> = slot_ptrs(rt).iter().enumerate().filter(|(_, p)| **p != 0).map(|(i, _)| i as i32).collect();
    if live.is_empty() || LEGACY_PRUNED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = save_tag(rt);
    info!("sidecar: campaign slots in the loaded save: {live:?}");
    with_ident(|id| legacy_slot_change(id, crate::content::LegacySlotChange::Present(live)));
}

/// The game deleted or replaced this campaign in this launch (a mod must not write its file back).
pub fn key_deleted(key: &str) -> bool {
    with_ident(|id| id.gone.iter().any(|k| k == key))
}

/// Bumped whenever a campaign is created, deleted or adopted.
pub fn generation() -> u64 {
    with_ident(|id| id.generation)
}

/// Registry state for ctl (`director` state shows it).
pub fn identity_json() -> Json {
    with_ident(|id| {
        Json::obj()
            .with("tag", id.tag.clone())
            .with("current_slot", id.current.as_ref().map(|c| c.0.clone()))
            .with("current_key", id.current.as_ref().map(|c| c.1.clone()))
            .with("generation", id.generation)
            .with("saves_seen", saves_seen())
            .with("saves_failed", SAVES_FAILED.load(Ordering::Relaxed))
            .with("last_save", last_save_file())
            .with("created", id.created)
            .with("deleted", id.deleted)
            .with("adopted", id.adopted)
            .with("slots", id.recs.iter().map(|(n, r)| Json::obj().with("slot", n.clone()).with("rec", r.as_ref().map(|r| r.json()))).collect::<Vec<_>>())
            .with("pending_deletes", id.pending.iter().map(|p| Json::from(p.idx)).collect::<Vec<_>>())
            .with("events", id.events.iter().cloned().collect::<Vec<_>>())
    })
}

/// The slot's campaign is gone: delete its registry record and every mod's files for it
/// (ECOSYSTEM R4b "delete with the campaign").
fn finalize_delete(id: &mut Ident, root: &Path, name: &str, why: &str) {
    let rec = id.rec(root, name);
    let files = rec.as_ref().map(|r| delete_campaign_files_in(root, &r.key())).unwrap_or_default();
    if let Some(r) = rec.as_ref() {
        id.gone.push(r.key());
    }
    if rec.is_some() {
        id.put(root, name, None);
    }
    id.deleted += 1;
    id.generation += 1;
    id.event(
        "deleted",
        Json::obj().with("slot", name.to_string()).with("key", rec.map(|r| r.key())).with("why", why).with("files", files.iter().map(|p| Json::from(p.display().to_string())).collect::<Vec<_>>()),
    );
    if id.current.as_ref().map(|c| c.0 == name).unwrap_or(false) {
        id.current = None;
    }
}

/// Delete everything for one save folder: every record of the tag and every file they name.
fn wipe_tag(id: &mut Ident, root: &Path, tag: &str, why: &str) {
    let prefix = format!("p{tag}-");
    let done = wipe_tag_in(root, tag);
    for (_, key, _) in &done {
        if let Some(k) = key {
            id.gone.push(k.clone());
        }
    }
    id.recs.retain(|x| !x.0.starts_with(&prefix));
    id.pending.clear();
    if id.current.as_ref().map(|c| c.0.starts_with(&prefix)).unwrap_or(false) {
        id.current = None;
    }
    id.deleted += done.len() as u64;
    id.generation += 1;
    legacy_slot_change(id, crate::content::LegacySlotChange::Wiped);
    id.event(
        "deleted everything",
        Json::obj().with("tag", tag.to_string()).with("why", why).with(
            "records",
            done.iter()
                .map(|(n, k, f)| Json::obj().with("slot", n.clone()).with("key", k.clone()).with("files", f.iter().map(|p| Json::from(p.display().to_string())).collect::<Vec<_>>()))
                .collect::<Vec<_>>(),
        ),
    );
}

/// Static save calls (no `this`): the same ignore rules against the loaded save.
unsafe fn ignore_static_call(rt: &Runtime) -> Option<&'static str> {
    match loaded_save(rt) {
        Some(g) => ignore_save_call(rt, g),
        None => {
            if crate::coop::is_client(rt) {
                Some("co-op client")
            } else {
                None
            }
        }
    }
}

unsafe fn ignore_save_call(rt: &Runtime, this: Ptr) -> Option<&'static str> {
    let gsd = loaded_save(rt);
    if gsd != Some(this) {
        return Some("not the loaded save");
    }
    if gsd_bool(rt, this, "get_isClientDummy") == Some(true) {
        return Some("client dummy save");
    }
    if crate::coop::is_client(rt) {
        return Some("co-op client");
    }
    let state = rt.call_static(crate::coop::ACS, "", "ProgramDirector", "get_state", &mut []).ok().and_then(|b| rt.unbox::<i32>(b)).unwrap_or(0);
    // JoiningGame, ForceDisconnect, ClientForceDisconnect, CleanupBeforeConnect: join and
    // disconnect flows, where a slot change is not the player's own new campaign.
    match state {
        0x200 => return Some("ProgramDirector JoiningGame"),
        0x400 => return Some("ProgramDirector ForceDisconnect"),
        0x8000 => return Some("ProgramDirector ClientForceDisconnect"),
        0x10000 => return Some("ProgramDirector CleanupBeforeConnect"),
        _ => {}
    }
    None
}

unsafe fn on_created(this: Ptr, idx: i32, chal: i32, made: Ptr, before: Vec<usize>) {
    let Some(sh) = crate::shared() else { return };
    let rt = &sh.rt;
    if let Some(why) = ignore_save_call(rt, this) {
        info!("sidecar: CreateNewCampaign({idx}, {chal}) ignored: {why}");
        return;
    }
    if wiping() {
        info!("sidecar: CreateNewCampaign({idx}, {chal}) ignored: inside delete everything");
        return;
    }
    let tag = save_tag(rt);
    let after = slot_ptrs(rt);
    let (name, slot) = match created_slot(&before, &after, made as usize, chal) {
        Created::Slot(k) => (slot_name(&tag, None, k as i32), Some(k as i32)),
        Created::Challenge(c) => (slot_name(&tag, Some(c), 0), None),
        Created::Nothing => {
            info!("sidecar: CreateNewCampaign({idx}, {chal}) returned a campaign already in its slot (or outside the list); no new id");
            return;
        }
    };
    let real = if made.is_null() { 0 } else { rt.get_field::<i32>(made, "realStartDateTime").unwrap_or(0) };
    let root = root();
    with_ident(|id| {
        let old = id.rec(&root, &name);
        // The slot's previous campaign is replaced by this one: its files go with it.
        let removed = old.as_ref().map(|o| delete_campaign_files_in(&root, &o.key())).unwrap_or_default();
        if let Some(o) = old.as_ref() {
            id.gone.push(o.key());
        }
        let r = SlotRec { id: mint_id(fnv64(&name) ^ made as u64), real_start: real, biome: -1, how: "created".into(), ms: now_ms() };
        id.put(&root, &name, Some(r.clone()));
        id.created += 1;
        id.generation += 1;
        if let Some(k) = slot {
            id.pending.retain(|p| p.idx != k);
            legacy_slot_change(id, crate::content::LegacySlotChange::Replaced(k));
        }
        id.event(
            "created",
            Json::obj()
                .with("slot", name.clone())
                .with("idx", idx)
                .with("challenge", chal)
                .with("key", r.key())
                .with("real_start", real)
                .with("replaces", old.map(|o| o.key()))
                .with("removed", removed.iter().map(|p| Json::from(p.display().to_string())).collect::<Vec<_>>()),
        );
    });
}

unsafe fn on_delete_called(idx: i32, before: Vec<usize>, via: &'static str) {
    let Some(sh) = crate::shared() else { return };
    let rt = &sh.rt;
    let Some(gsd) = loaded_save(rt) else { return };
    if let Some(why) = ignore_save_call(rt, gsd) {
        info!("sidecar: {via}({idx}) ignored: {why}");
        return;
    }
    let tag = save_tag(rt);
    let after = slot_ptrs(rt);
    let root = root();
    with_ident(|id| {
        if apply_delete(id, &root, &tag, idx, &before, &after, via) {
            // Applied now: an older request for this slot must not apply a second time (it
            // would delete the campaign that just moved into the slot).
            id.pending.retain(|p| p.idx != idx);
        } else {
            let name = slot_name(&tag, None, idx);
            id.event("delete requested", Json::obj().with("slot", name).with("idx", idx).with("note", "campaign still in the list; checked again after the next save"));
            id.pending.retain(|p| p.idx != idx);
            id.pending.push(PendingDelete { idx, before, ms: now_ms() });
        }
    });
}

/// The delete of slot `idx` happened (its object left the list): delete its files and record,
/// and move the records of the campaigns that changed slot. False if it has not happened yet.
fn apply_delete(id: &mut Ident, root: &Path, tag: &str, idx: i32, before: &[usize], after: &[usize], why: &str) -> bool {
    let Some(moves) = moves_after_delete(before, after, idx.max(0) as usize) else { return false };
    let name = slot_name(tag, None, idx);
    finalize_delete(id, root, &name, why);
    legacy_slot_change(id, crate::content::LegacySlotChange::Deleted(idx));
    // Read every moving record first, clear the old names, then write the new ones (a shift
    // down moves s4 -> s3 while s5 -> s4).
    let recs: Vec<(String, String, Option<SlotRec>)> = moves.iter().map(|(j, k)| (slot_name(tag, None, *j as i32), slot_name(tag, None, *k as i32), None)).collect();
    let recs: Vec<(String, String, Option<SlotRec>)> = recs.into_iter().map(|(f, t, _)| { let r = id.rec(root, &f); (f, t, r) }).collect();
    for (f, _, r) in &recs {
        if r.is_some() {
            id.put(root, f, None);
        }
    }
    for (f, t, r) in recs {
        if let Some(r) = r {
            id.put(root, &t, Some(r.clone()));
            if id.current.as_ref().map(|c| c.0 == f).unwrap_or(false) {
                id.current = Some((t.clone(), r.key()));
            }
            id.event("slot moved", Json::obj().with("from", f).with("to", t).with("key", r.key()));
        }
    }
    true
}

/// After a game save: finish deletes whose campaign object has since left the list.
unsafe fn check_pending(rt: &Runtime) {
    if with_ident(|id| id.pending.is_empty()) {
        return;
    }
    let root = root();
    let now = now_ms();
    let tag = save_tag(rt);
    let after = slot_ptrs(rt);
    with_ident(|id| {
        let pend = std::mem::take(&mut id.pending);
        for p in pend {
            if apply_delete(id, &root, &tag, p.idx, &p.before, &after, "TryDeleteCampaignAsync (after save)") {
                continue;
            }
            if now.saturating_sub(p.ms) < 300_000 {
                id.pending.push(p);
            } else {
                warn!("sidecar: a delete of campaign slot {} was requested but the campaign stayed for 5 min; files kept", p.idx);
            }
        }
    });
}

static T_CREATE: AtomicUsize = AtomicUsize::new(0);
type CreateFn = unsafe extern "C-unwind" fn(Ptr, i32, i32, *const c_void) -> Ptr;
static T_DELETE: AtomicUsize = AtomicUsize::new(0);
type DeleteFn = unsafe extern "C-unwind" fn(i32, Ptr, *const c_void);

/// `GlobalSaveData.CreateNewCampaign(campaignIndex, challengeId)`: a new campaign object goes
/// into a slot (new game, restart, challenge restart, delete-all, a save into an empty slot).
unsafe extern "C-unwind" fn h_create(this: Ptr, idx: i32, chal: i32, mi: *const c_void) -> Ptr {
    let before = catch_unwind(|| crate::shared().map(|sh| slot_ptrs(&sh.rt)).unwrap_or_default()).unwrap_or_default();
    let r = std::mem::transmute::<usize, CreateFn>(T_CREATE.load(Ordering::Acquire))(this, idx, chal, mi);
    let _ = catch_unwind(std::panic::AssertUnwindSafe(|| on_created(this, idx, chal, r, before)));
    r
}

/// `GlobalSaveData.TryDeleteCampaignAsync(campaignIndex, callback)` (static): the save-slots
/// menu deletes a campaign.
unsafe extern "C-unwind" fn h_delete(idx: i32, cb: Ptr, mi: *const c_void) {
    let before = catch_unwind(|| crate::shared().map(|sh| slot_ptrs(&sh.rt)).unwrap_or_default()).unwrap_or_default();
    std::mem::transmute::<usize, DeleteFn>(T_DELETE.load(Ordering::Acquire))(idx, cb, mi);
    let _ = catch_unwind(std::panic::AssertUnwindSafe(|| on_delete_called(idx, before, "TryDeleteCampaignAsync")));
}

static T_MN_DEL_ALL: AtomicUsize = AtomicUsize::new(0);
static T_MN_DEL_CAMPAIGN: AtomicUsize = AtomicUsize::new(0);
static T_MN_DEL_CHALLENGE: AtomicUsize = AtomicUsize::new(0);
type MoveNextFn = unsafe extern "C-unwind" fn(Ptr, *const c_void) -> u8;
static T_DEL_CHALLENGE: AtomicUsize = AtomicUsize::new(0);
type DelChallengeFn = unsafe extern "C-unwind" fn(i32, *const c_void);

// The three delete coroutines (`_TryDelete`, `_TryDeleteCampaign`, `_TryDeleteChallenge`) are
// hooked at their iterator's `MoveNext`, not at the static factory: the factories run once at
// every boot without deleting anything (seen live: run-1797087793 logged all three while
// loading a normal save; the game's coroutine wrappers build an iterator up front). A delete is
// taken as real on the iterator's FIRST step (`<>1__state` 0 before the call).

/// `<>1__state` of a compiler-made iterator (offset 0x10 on all three, dump) and an int field.
unsafe fn iter_state(rt: &Runtime, it: Ptr) -> Option<i32> {
    rt.get_field::<i32>(it, "<>1__state")
}

/// A challenge campaign is deleted (`_TryDeleteChallenge` running: the challenge menu's abandon
/// and `ProgramDirector._Run`; `DeleteChallenge`): its record `p<tag>-x<id>` and files go.
unsafe fn on_challenge_deleted(chal: i32, via: &'static str) {
    let Some(sh) = crate::shared() else { return };
    let rt = &sh.rt;
    if let Some(why) = ignore_static_call(rt) {
        info!("sidecar: {via}({chal}) ignored: {why}");
        return;
    }
    let name = slot_name(&save_tag(rt), Some(chal), 0);
    let root = root();
    with_ident(|id| {
        if id.rec(&root, &name).is_some() {
            finalize_delete(id, &root, &name, via);
        } else {
            info!("sidecar: {via}({chal}): no record {name}");
        }
    });
}

/// `GlobalSaveData+<_TryDeleteCampaign>d__94.MoveNext` (used through the `TryDeleteCampaign`
/// callable by `ProgramDirector._Run`, not by the save-slots menu): on the first step the delete
/// of `campaignIndex` is registered as pending with the slots before it; the coroutine removes
/// the campaign and saves, and the pending delete is applied by object (after this step, or
/// after the save inside it).
unsafe extern "C-unwind" fn h_mn_del_campaign(it: Ptr, mi: *const c_void) -> u8 {
    let first = catch_unwind(std::panic::AssertUnwindSafe(|| {
        let sh = crate::shared()?;
        let rt = &sh.rt;
        if iter_state(rt, it)? != 0 {
            return None;
        }
        let idx = rt.get_field::<i32>(it, "campaignIndex")?;
        let gsd = loaded_save(rt)?;
        if let Some(why) = ignore_save_call(rt, gsd) {
            info!("sidecar: _TryDeleteCampaign({idx}) ignored: {why}");
            return None;
        }
        let before = slot_ptrs(rt);
        let tag = save_tag(rt);
        with_ident(|id| {
            id.event("delete requested", Json::obj().with("slot", slot_name(&tag, None, idx)).with("idx", idx).with("via", "_TryDeleteCampaign").with("note", "coroutine started; applied once the campaign leaves the list"));
            id.pending.retain(|p| p.idx != idx);
            id.pending.push(PendingDelete { idx, before, ms: now_ms() });
        });
        Some(())
    }))
    .ok()
    .flatten()
    .is_some();
    let r = std::mem::transmute::<usize, MoveNextFn>(T_MN_DEL_CAMPAIGN.load(Ordering::Acquire))(it, mi);
    if first || r == 0 {
        let _ = catch_unwind(|| {
            if let Some(sh) = crate::shared() {
                check_pending(&sh.rt);
            }
        });
    }
    r
}

/// `GlobalSaveData+<_TryDeleteChallenge>d__97.MoveNext`: first step = the challenge is deleted.
unsafe extern "C-unwind" fn h_mn_del_challenge(it: Ptr, mi: *const c_void) -> u8 {
    let _ = catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let rt = &sh.rt;
        if iter_state(rt, it) == Some(0) {
            if let Some(chal) = rt.get_field::<i32>(it, "challengeID") {
                on_challenge_deleted(chal, "_TryDeleteChallenge");
            }
        }
    }));
    std::mem::transmute::<usize, MoveNextFn>(T_MN_DEL_CHALLENGE.load(Ordering::Acquire))(it, mi)
}

unsafe extern "C-unwind" fn h_del_challenge(chal: i32, mi: *const c_void) {
    std::mem::transmute::<usize, DelChallengeFn>(T_DEL_CHALLENGE.load(Ordering::Acquire))(chal, mi);
    let _ = catch_unwind(std::panic::AssertUnwindSafe(|| on_challenge_deleted(chal, "DeleteChallenge")));
}

/// `GlobalSaveData+<_TryDelete>d__100.MoveNext` (behind the `TryDelete` callable): "delete
/// everything", reached from `ProgramDirector._Run` when the global save is corrupted or the
/// player answers the invalid-version prompt with delete. The coroutine makes a fresh global save
/// with one new campaign (`CreateNewCampaign` mints its id later). On its first step every record
/// and file of this save folder goes.
static WIPE_SINCE: AtomicU64 = AtomicU64::new(0);

/// True while a "delete everything" coroutine runs (at most 2 min): its loop calls
/// `CreateNewCampaign` for every slot index up to the old count (seen live, run-1797089266: ten
/// creates for slots 0..9 while the finished save holds one campaign), which must not mint ids.
fn wiping() -> bool {
    let t = WIPE_SINCE.load(Ordering::Relaxed);
    t != 0 && now_ms().saturating_sub(t) < 120_000
}

unsafe extern "C-unwind" fn h_mn_del_all(it: Ptr, mi: *const c_void) -> u8 {
    let r = h_mn_del_all_inner(it, mi);
    if r == 0 && WIPE_SINCE.swap(0, Ordering::Relaxed) != 0 {
        // Finished: drop whatever records slipped in during the run (none expected); the one
        // campaign the fresh save holds gets its id at first sight, like any new game.
        let _ = catch_unwind(std::panic::AssertUnwindSafe(|| {
            let Some(sh) = crate::shared() else { return };
            let tag = save_tag(&sh.rt);
            let root = root();
            with_ident(|id| wipe_tag(id, &root, &tag, "_TryDelete finished"));
        }));
    }
    r
}

unsafe fn h_mn_del_all_inner(it: Ptr, mi: *const c_void) -> u8 {
    let _ = catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let rt = &sh.rt;
        if iter_state(rt, it) != Some(0) {
            return;
        }
        if crate::coop::is_client(rt) {
            info!("sidecar: _TryDelete ignored: co-op client");
            return;
        }
        let tag = save_tag(rt);
        let root = root();
        with_ident(|id| wipe_tag(id, &root, &tag, "_TryDelete (delete everything)"));
        WIPE_SINCE.store(now_ms().max(1), Ordering::Relaxed);
    }));
    std::mem::transmute::<usize, MoveNextFn>(T_MN_DEL_ALL.load(Ordering::Acquire))(it, mi)
}

/// Owner id of the core's own hook links.
pub const OWNER: &str = "sidecar";

/// Hooks the game's save entry and the campaign create/delete calls once (`post_init` calls it
/// for every launch whose layout checked out; mods may call it again, a no-op). Returns the
/// number of hooks placed.
pub unsafe fn install(rt: &Runtime) -> usize {
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return HOOKS.load(Ordering::Relaxed);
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
    for (m, argc, h, slot) in [
        ("CreateNewCampaign", 2, h_create as *const () as usize, &T_CREATE),
        ("TryDeleteCampaignAsync", 2, h_delete as *const () as usize, &T_DELETE),
        ("DeleteChallenge", 1, h_del_challenge as *const () as usize, &T_DEL_CHALLENGE),
    ] {
        let p = rt.class(crate::coop::ACS, "", "GlobalSaveData").and_then(|k| rt.method(k, m, argc)).and_then(|mi| rt.method_pointer(mi)).filter(|p| rt.in_module(*p));
        match p {
            Some(p) => match crate::detour::hook(p, OWNER, h, slot) {
                Ok(hk) => {
                    n += 1;
                    info!("sidecar: hooked GlobalSaveData.{m} at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
                }
                Err(e) => error!("sidecar: cannot hook GlobalSaveData.{m}: {e}"),
            },
            None => warn!("sidecar: GlobalSaveData.{m}/{argc} not found (campaign ids then come from first sight only)"),
        }
    }
    let gsd = rt.class(crate::coop::ACS, "", "GlobalSaveData");
    for (prefix, h, slot) in [
        ("<Save>d__", h_mn_save as *const () as usize, &T_MN_SAVE),
        ("<_TryDelete>d__", h_mn_del_all as *const () as usize, &T_MN_DEL_ALL),
        ("<_TryDeleteCampaign>d__", h_mn_del_campaign as *const () as usize, &T_MN_DEL_CAMPAIGN),
        ("<_TryDeleteChallenge>d__", h_mn_del_challenge as *const () as usize, &T_MN_DEL_CHALLENGE),
    ] {
        let p = gsd.and_then(|k| rt.nested_class(k, prefix)).and_then(|k| rt.method(k, "MoveNext", 0)).and_then(|mi| rt.method_pointer(mi)).filter(|p| rt.in_module(*p));
        match p {
            Some(p) => match crate::detour::hook(p, OWNER, h, slot) {
                Ok(hk) => {
                    n += 1;
                    info!("sidecar: hooked GlobalSaveData+{prefix}*.MoveNext at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
                }
                Err(e) => error!("sidecar: cannot hook GlobalSaveData+{prefix}*.MoveNext: {e}"),
            },
            None => warn!("sidecar: GlobalSaveData+{prefix}*.MoveNext not found"),
        }
    }
    let p = gsd.and_then(|k| rt.nested_class_with(k, "<>c__DisplayClass", "<SaveAsync>b__0", 1)).and_then(|mi| rt.method_pointer(mi)).filter(|p| rt.in_module(*p));
    match p.map(|p| (p, crate::detour::hook(p, OWNER, h_save_done as *const () as usize, &T_SAVE_DONE))) {
        Some((p, Ok(hk))) => {
            n += 1;
            info!("sidecar: hooked the end of GlobalSaveData.SaveAsync at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
        }
        Some((_, Err(e))) => error!("sidecar: cannot hook the end of GlobalSaveData.SaveAsync: {e}; sidecars are written when it starts"),
        None => warn!("sidecar: the end of GlobalSaveData.SaveAsync was not found; sidecars are written when it starts"),
    }
    HOOKS.store(n, Ordering::Relaxed);
    info!("sidecar: campaign identity service on ({n} hooks)");
    n
}

static HOOKS: AtomicUsize = AtomicUsize::new(0);
static NEXT_TICK: AtomicU64 = AtomicU64::new(0);

/// Core tick (main-thread pump, once a second): the campaign in play on solo or host gets its id
/// at first sight, whether or not any mod asks, so a later delete or shift finds its record.
/// Read-only for the game.
pub unsafe fn tick(rt: &Runtime) {
    if !INSTALLED.load(Ordering::Relaxed) {
        return;
    }
    if ASYNC_SAVED.load(Ordering::Acquire) {
        let _ = catch_unwind(|| after_save("GlobalSaveData.SaveAsync".to_string()));
    }
    let now = crate::win::tick_ms();
    if now < NEXT_TICK.load(Ordering::Relaxed) {
        return;
    }
    NEXT_TICK.store(now + 1000, Ordering::Relaxed);
    let _ = catch_unwind(std::panic::AssertUnwindSafe(|| {
        prune_legacy_once(rt);
        if crate::coop::kingdom(rt).is_none() || crate::coop::is_client(rt) {
            return;
        }
        let auth = rt.call_static(crate::coop::ACS, "", "NetworkBigBoss", "get_HasWorldAuth", &mut []).ok().and_then(|b| rt.unbox::<u8>(b));
        if auth == Some(0) {
            return;
        }
        let state = rt.call_static(crate::coop::ACS, "", "ProgramDirector", "get_state", &mut []).ok().and_then(|b| rt.unbox::<i32>(b)).unwrap_or(0);
        if matches!(state, 0x200 | 0x400 | 0x8000 | 0x10000) {
            return;
        }
        let Some(cs) = rt.call_static(crate::coop::ACS, "", "CampaignSaveData", "get_current", &mut []).ok().filter(|p| !p.is_null()) else { return };
        let _ = campaign_now(rt, cs);
    }));
}

/// ctl `campaigns` (core): the registry state, hooks and save counters.
fn cmd_campaigns(_: &Json) -> Json {
    identity_json().with("installed", INSTALLED.load(Ordering::Relaxed)).with("hooks", HOOKS.load(Ordering::Relaxed)).with("saves_seen", saves_seen()).with("last_save_file", last_save_file())
}

pub fn register_commands() {
    crate::ctl::register(crate::ctl::Command { name: "campaigns", main_thread: true, handler: cmd_campaigns, help: "core campaign identity (R4b): registry tag, current slot and key, slot records, created/deleted/adopted counts, recent events, hooks placed, game saves seen" });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_counts_once_and_only_when_it_worked() {
        use SaveStep::*;
        assert_eq!(save_step(Some(0), true, Some(1), Some(2)), Running, "the file is being written");
        assert_eq!(save_step(Some(1), false, Some(2), Some(2)), Saved { unchanged: false });
        assert_eq!(save_step(Some(1), false, Some(1), Some(2)), Failed, "the game keeps the old hash");
        assert_eq!(save_step(Some(0), false, Some(2), Some(2)), Saved { unchanged: true }, "\"Save hash is unchanged, skipping save\"");
        assert_eq!(save_step(Some(-1), false, Some(2), Some(2)), Running, "stepped again after its end");
        assert_eq!(save_step(Some(1), false, None, Some(2)), Saved { unchanged: false }, "unreadable: flushed as before");
        assert_eq!(save_step(Some(1), false, Some(2), None), Saved { unchanged: false });
        assert_eq!(save_step(None, false, Some(2), Some(2)), Running);
    }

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
        assert_eq!(campaign_key(345, 3), "c345-b3");
        assert_eq!(campaign_key(-5, -1), "c0-b0");
        assert!(valid_name(&campaign_key(i32::MAX as i64, 99)) && valid_name(&format!("{}-prev", campaign_key(i32::MAX as i64, 99))));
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

    #[test]
    fn slot_names_and_keys_are_valid_and_apart() {
        let a = profile_tag("C:\\Users\\x\\AppData\\LocalLow\\noio\\KingdomTwoCrowns");
        let b = profile_tag("c:/users/x/appdata/locallow/noio/kingdomtwocrowns/");
        assert_eq!(a, b, "slashes, case and a trailing slash do not change the tag");
        assert_eq!(a.len(), 8);
        assert_ne!(a, profile_tag("C:/Users/x/AppData/Local/kingdom-multiplayer/profiles/rig0"));
        assert_eq!(slot_name("0badf00d", None, 3), "p0badf00d-s3");
        assert_eq!(slot_name("0badf00d", Some(12), 3), "p0badf00d-x12");
        assert!(valid_name(&slot_name(&a, Some(i32::MAX), 0)));
        let ids: Vec<String> = (0..64).map(|i| mint_id(i)).collect();
        for id in &ids {
            assert_eq!(id.len(), 16);
            assert!(valid_name(&key_for_id(id)) && valid_name(&format!("{}-prev", key_for_id(id))));
        }
        let mut d = ids.clone();
        d.sort();
        d.dedup();
        assert_eq!(d.len(), ids.len(), "minted ids differ");
    }

    #[test]
    fn slot_record_round_trip_and_bad_ids() {
        let r = SlotRec { id: "0123456789abcdef".into(), real_start: 346, biome: -1, how: "created".into(), ms: 5 };
        assert_eq!(SlotRec::from_json(&Json::parse(&r.json().dump()).unwrap()), Some(r.clone()));
        assert_eq!(r.key(), "k0123456789abcdef");
        for bad in ["", "xyz", "0123456789abcdeg", "0123456789abcdef0"] {
            assert_eq!(SlotRec::from_json(&r.json().with("id", bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn resolve_keeps_fills_and_mints() {
        let r = SlotRec { id: "00000000000000aa".into(), real_start: 346, biome: 2, how: "created".into(), ms: 0 };
        assert_eq!(resolve(None, 346, 2), Resolve::Mint { orphan: None });
        assert_eq!(resolve(Some(&r), 346, 2), Resolve::Keep);
        assert_eq!(resolve(Some(&r), 347, 2), Resolve::Mint { orphan: Some(r.id.clone()) }, "another start day: replaced while the mod was off");
        assert_eq!(resolve(Some(&r), 346, 0), Resolve::Mint { orphan: Some(r.id.clone()) }, "another biome");
        let fresh = SlotRec { biome: -1, ..r.clone() };
        assert_eq!(resolve(Some(&fresh), 346, 0), Resolve::FillBiome, "biome unknown at creation is recorded at first sight");
        assert_eq!(resolve(Some(&fresh), 345, 0), Resolve::Mint { orphan: Some(r.id.clone()) });
    }

    #[test]
    fn deleting_a_campaign_removes_every_mods_files_and_nothing_else() {
        let root = tmp_root("del");
        let v = Json::obj().with("x", 1);
        save_in(&root, "director", "kaaaa", &v).unwrap();
        save_in(&root, "director", "kaaaa-prev", &v).unwrap();
        save_in(&root, "director", "kbbbb", &v).unwrap();
        save_in(&root, "director", "profile", &v).unwrap();
        save_in(&root, "coinfall", "kaaaa", &v).unwrap();
        save_in(&root, REGISTRY, "kaaaa", &v).unwrap();
        let mut gone = delete_campaign_files_in(&root, "kaaaa");
        gone.sort();
        assert_eq!(gone.len(), 3, "{gone:?}");
        assert_eq!(load_in(&root, "director", "kaaaa").unwrap(), None);
        assert_eq!(load_in(&root, "director", "kaaaa-prev").unwrap(), None);
        assert_eq!(load_in(&root, "coinfall", "kaaaa").unwrap(), None);
        assert!(load_in(&root, "director", "kbbbb").unwrap().is_some(), "another campaign stays");
        assert!(load_in(&root, "director", "profile").unwrap().is_some(), "the unlock profile stays");
        assert!(load_in(&root, REGISTRY, "kaaaa").unwrap().is_some(), "the registry folder is not a mod folder");
        assert!(delete_campaign_files_in(&root, "../x").is_empty());
        assert!(delete_campaign_files_in(&tmp_root("none"), "kaaaa").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_day_biome_files_move_to_the_id_key_once() {
        let root = tmp_root("legacy");
        save_in(&root, "director", "c346-b0", &Json::obj().with("opted_in", true)).unwrap();
        save_in(&root, "coinfall", "c346-b0", &Json::obj().with("n", 1)).unwrap();
        save_in(&root, "coinfall", "k1", &Json::obj().with("n", 2)).unwrap();
        let moved = adopt_legacy_in(&root, "c346-b0", "k1");
        assert_eq!(moved.len(), 1, "coinfall already has a file under the new key: left alone");
        assert_eq!(load_in(&root, "director", "k1").unwrap().and_then(|j| j.bool("opted_in")), Some(true));
        assert_eq!(load_in(&root, "director", "c346-b0").unwrap(), None);
        assert_eq!(load_in(&root, "coinfall", "k1").unwrap().and_then(|j| j.num("n")), Some(2.0));
        assert!(adopt_legacy_in(&root, "c346-b0", "k2").iter().all(|p| !p.starts_with(root.join("sidecar").join("director"))), "a second campaign finds no director file to take");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_delete_shifts_later_campaigns_down_by_object() {
        // Seen live: deleting slot 3 of 5 moved slot 4's campaign to slot 3.
        assert_eq!(moves_after_delete(&[10, 11, 12, 13, 14], &[10, 11, 12, 14], 3), Some(vec![(4, 3)]));
        assert_eq!(moves_after_delete(&[10, 11, 12], &[10, 12], 1), Some(vec![(2, 1)]));
        assert_eq!(moves_after_delete(&[10, 11, 12], &[10, 11], 2), Some(vec![]), "the last slot: nothing moves");
        assert_eq!(moves_after_delete(&[10, 11, 12], &[10, 99, 12], 1), Some(vec![]), "replaced in place");
        assert_eq!(moves_after_delete(&[10, 11, 12], &[10, 11, 12], 1), None, "not deleted yet");
        assert_eq!(moves_after_delete(&[10, 0, 12], &[10, 12], 1), None, "an empty slot has nothing to delete");
        assert_eq!(moves_after_delete(&[10], &[10], 5), None, "out of range");
        assert_eq!(moves_after_delete(&[10, 11, 12], &[20, 21], 1), None, "every object new (a reload): not this delete");
        assert_eq!(moves_after_delete(&[10, 11, 12], &[10, 12, 13, 14], 1), None, "the list grew");
    }

    fn rec(id: &str) -> SlotRec {
        SlotRec { id: id.into(), real_start: 346, biome: 0, how: "created".into(), ms: 0 }
    }

    /// Records s0..s4 of tag `t` on disk with a director and a content file each.
    fn five_slots(root: &Path, t: &str) -> Vec<SlotRec> {
        let recs: Vec<SlotRec> = (0..5).map(|i| rec(&format!("00000000000000a{i}"))).collect();
        for (i, r) in recs.iter().enumerate() {
            save_in(root, REGISTRY, &slot_name(t, None, i as i32), &r.json()).unwrap();
            save_in(root, "director", &r.key(), &Json::obj().with("slot", i)).unwrap();
            save_in(root, "content", &r.key(), &Json::obj().with("v", 1)).unwrap();
        }
        recs
    }

    fn rec_on_disk(root: &Path, name: &str) -> Option<SlotRec> {
        load_in(root, REGISTRY, name).unwrap().and_then(|j| SlotRec::from_json(&j))
    }

    #[test]
    fn a_middle_delete_moves_the_later_records_and_their_files_stay() {
        let root = tmp_root("mid");
        let t = "0badf00d";
        let recs = five_slots(&root, t);
        let mut id = Ident::default();
        // The game is in slot 4's campaign when slot 2 is deleted.
        id.current = Some((slot_name(t, None, 4), recs[4].key()));
        let before = [10, 11, 12, 13, 14];
        assert!(!apply_delete(&mut id, &root, t, 2, &before, &before, "test"), "object still there: not yet");
        assert!(apply_delete(&mut id, &root, t, 2, &before, &[10, 11, 13, 14], "test"));
        assert_eq!(rec_on_disk(&root, &slot_name(t, None, 0)), Some(recs[0].clone()));
        assert_eq!(rec_on_disk(&root, &slot_name(t, None, 1)), Some(recs[1].clone()));
        assert_eq!(rec_on_disk(&root, &slot_name(t, None, 2)), Some(recs[3].clone()), "s3 moved down to s2");
        assert_eq!(rec_on_disk(&root, &slot_name(t, None, 3)), Some(recs[4].clone()), "s4 moved down to s3");
        assert_eq!(rec_on_disk(&root, &slot_name(t, None, 4)), None, "the last slot is free");
        assert_eq!(load_in(&root, "director", &recs[2].key()).unwrap(), None, "the deleted campaign's files go");
        assert_eq!(load_in(&root, "content", &recs[2].key()).unwrap(), None);
        for k in [0, 1, 3, 4] {
            assert!(load_in(&root, "director", &recs[k].key()).unwrap().is_some(), "campaign {k} keeps its file");
            assert!(load_in(&root, "content", &recs[k].key()).unwrap().is_some());
        }
        assert_eq!(id.current, Some((slot_name(t, None, 3), recs[4].key())), "the current campaign follows its slot, same key");
        assert!(id.gone.contains(&recs[2].key()) && !id.gone.contains(&recs[4].key()));
        // The moved campaign resolves to the same id in its new slot (no new id after the shift).
        assert_eq!(resolve(id.rec(&root, &slot_name(t, None, 3)).as_ref(), 346, 0), Resolve::Keep);
        // A second delete (now of slot 0) shifts everything again.
        assert!(apply_delete(&mut id, &root, t, 0, &[10, 11, 13, 14], &[11, 13, 14], "test"));
        assert_eq!(rec_on_disk(&root, &slot_name(t, None, 0)), Some(recs[1].clone()));
        assert_eq!(rec_on_disk(&root, &slot_name(t, None, 2)), Some(recs[4].clone()));
        assert_eq!(rec_on_disk(&root, &slot_name(t, None, 3)), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_shift_with_unrecorded_campaigns_moves_only_the_recorded_ones() {
        let root = tmp_root("gap");
        let t = "0badf00d";
        let r3 = rec("00000000000000b3");
        save_in(&root, REGISTRY, &slot_name(t, None, 3), &r3.json()).unwrap();
        let mut id = Ident::default();
        // Slot 1 (no record) deleted: slot 2 (no record) and slot 3 move down.
        assert!(apply_delete(&mut id, &root, t, 1, &[10, 11, 12, 13], &[10, 12, 13], "test"));
        assert_eq!(rec_on_disk(&root, &slot_name(t, None, 2)), Some(r3.clone()));
        assert_eq!(rec_on_disk(&root, &slot_name(t, None, 3)), None);
        assert_eq!(rec_on_disk(&root, &slot_name(t, None, 1)), None, "slot 2's campaign had no record: none is invented");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn delete_everything_drops_every_record_and_file_of_that_save_folder_only() {
        let root = tmp_root("wipe");
        let t = "0badf00d";
        let other = "1234abcd";
        let recs = five_slots(&root, t);
        let chal = rec("00000000000000c7");
        save_in(&root, REGISTRY, &slot_name(t, Some(7), 0), &chal.json()).unwrap();
        save_in(&root, "director", &chal.key(), &Json::obj()).unwrap();
        let keep = rec("00000000000000d0");
        save_in(&root, REGISTRY, &slot_name(other, None, 0), &keep.json()).unwrap();
        save_in(&root, "director", &keep.key(), &Json::obj()).unwrap();
        save_in(&root, "director", "profile", &Json::obj().with("unlocked", 2)).unwrap();
        let mut id = Ident::default();
        id.current = Some((slot_name(t, None, 1), recs[1].key()));
        let _ = id.rec(&root, &slot_name(t, None, 1)); // cached before the wipe
        id.pending.push(PendingDelete { idx: 3, before: vec![1, 2, 3, 4], ms: 0 });
        wipe_tag(&mut id, &root, t, "test");
        for i in 0..5 {
            assert_eq!(rec_on_disk(&root, &slot_name(t, None, i)), None, "s{i}");
            assert_eq!(load_in(&root, "director", &recs[i as usize].key()).unwrap(), None);
            assert_eq!(load_in(&root, "content", &recs[i as usize].key()).unwrap(), None);
            assert!(id.gone.contains(&recs[i as usize].key()));
        }
        assert_eq!(rec_on_disk(&root, &slot_name(t, Some(7), 0)), None, "challenge records go too");
        assert_eq!(load_in(&root, "director", &chal.key()).unwrap(), None);
        assert_eq!(rec_on_disk(&root, &slot_name(other, None, 0)), Some(keep.clone()), "another save folder's record stays");
        assert!(load_in(&root, "director", &keep.key()).unwrap().is_some());
        assert!(load_in(&root, "director", "profile").unwrap().is_some(), "the director's unlock profile is per home: kept");
        assert_eq!(id.current, None);
        assert!(id.pending.is_empty());
        assert_eq!(id.deleted, 6);
        // The cache was cleared too: a new game later in slot 1 on the same day and biome gets a
        // new id, not the deleted campaign's (the old defect).
        assert_eq!(resolve(id.rec(&root, &slot_name(t, None, 1)).as_ref(), 346, 0), Resolve::Mint { orphan: None });
        assert!(wipe_tag_in(&root, t).is_empty(), "nothing left to wipe");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn deletes_creates_and_delete_everything_carry_the_old_slot_keyed_file_along() {
        use crate::content::{sidecar_parse, sidecar_text};
        let root = tmp_root("legacyfile");
        let t = "0badf00d";
        let file = root.join("kmp").join("content").join("ridden.toml");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, sidecar_text(&[(1, 0, "x/one".into()), (3, 0, "x/three".into())])).unwrap();
        let mut id = Ident { folder: Some(root.clone()), ..Ident::default() };
        assert!(apply_delete(&mut id, &root, t, 0, &[10, 11, 12, 13], &[11, 12, 13], "test"));
        assert_eq!(sidecar_parse(&std::fs::read_to_string(&file).unwrap()), vec![(0, 0, "x/one".to_string()), (2, 0, "x/three".to_string())], "entries follow their campaigns down");
        wipe_tag(&mut id, &root, t, "test");
        assert!(!file.exists(), "delete everything drops the old file too");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_challenge_delete_drops_only_that_challenge() {
        let root = tmp_root("chal");
        let t = "0badf00d";
        let recs = five_slots(&root, t);
        let c7 = rec("00000000000000c7");
        let c8 = rec("00000000000000c8");
        save_in(&root, REGISTRY, &slot_name(t, Some(7), 0), &c7.json()).unwrap();
        save_in(&root, REGISTRY, &slot_name(t, Some(8), 0), &c8.json()).unwrap();
        save_in(&root, "director", &c7.key(), &Json::obj()).unwrap();
        save_in(&root, "director", &c8.key(), &Json::obj()).unwrap();
        let mut id = Ident::default();
        finalize_delete(&mut id, &root, &slot_name(t, Some(7), 0), "test");
        assert_eq!(rec_on_disk(&root, &slot_name(t, Some(7), 0)), None);
        assert_eq!(load_in(&root, "director", &c7.key()).unwrap(), None);
        assert_eq!(rec_on_disk(&root, &slot_name(t, Some(8), 0)), Some(c8.clone()));
        assert!(load_in(&root, "director", &c8.key()).unwrap().is_some());
        for (i, r) in recs.iter().enumerate() {
            assert_eq!(rec_on_disk(&root, &slot_name(t, None, i as i32)), Some(r.clone()), "campaign slots untouched");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_created_campaign_is_placed_by_object() {
        assert_eq!(created_slot(&[10, 11], &[10, 20], 20, 0), Created::Slot(1), "restart: slot 1 replaced");
        assert_eq!(created_slot(&[10, 11], &[10, 11, 20], 20, 0), Created::Slot(2), "list expanded");
        assert_eq!(created_slot(&[10, 11], &[10, 20], 20, 7), Created::Slot(1), "a challenge id whose challenge exists replaces the normal slot");
        assert_eq!(created_slot(&[10, 11], &[10, 11], 30, 7), Created::Challenge(7), "a new challenge campaign");
        assert_eq!(created_slot(&[10, 11], &[10, 11], 11, 0), Created::Nothing, "already in its slot");
        assert_eq!(created_slot(&[10, 11], &[10, 11], 30, 0), Created::Nothing, "outside the list");
        assert_eq!(created_slot(&[10, 11], &[10, 11], 0, 0), Created::Nothing);
    }
}
