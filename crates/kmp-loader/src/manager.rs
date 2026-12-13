//! The mod manager: a "Mods" entry in the game's own menu (the title menu and the pause menu are
//! the one `Menu`) that opens a screen listing Crownkit's mods and installed content packs, each
//! with its name, one line on what it does and On/Off. Pressing a row turns it on or off in the
//! player's `kmp.toml` (`[mods] <id>`, `[packs] <id>`, tomledit.rs keeps every other byte); the
//! change counts at the next game start, and the screen says so in one line.
//!
//! Part of the loader core, like the campaign registry: always on, never in the mod list or the
//! handshake (it changes nothing in the game world). In a co-op session (hosting or joined, ours
//! or the game's own) the rows are locked: everyone in a session needs the same mods.
//!
//! Drawn with the game's own parts, read at runtime (docs/design/ART.md "Mod manager"): the entry
//! and every row are clones of the game's own menu button, under the menu's own canvas, so they
//! have its sprite, font, size, colours, sounds and navigation; the panel is the game's popup
//! panel sprite. Keyboard, mouse and pad go through the game's EventSystem as on its own buttons:
//! a press on one of ours reaches `Button.OnSubmit` / `Button.OnPointerClick`, which are hooked
//! (the clone's serialized listener, the game's Options call, never runs); Cancel reaches
//! `Menu.OnCancel`, hooked while the screen is open.

use crate::coop::{invoke_inst, lock, singleton, ACS};
use crate::ctl::{self, Command};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

/// Owner id of the manager's hook links.
pub const OWNER: &str = "manager";
const UI: &str = "UnityEngine.UI.dll";
const CORE: &str = "UnityEngine.CoreModule.dll";

// ------------------------------------------------------------------ the list (pure)

/// The mods the screen lists, in this order: id, name, one line. Every mod in `mods::list()` is
/// here or in [`INTERNAL`] (unit test).
pub const LISTED: &[(&str, &str, &str)] = &[
    ("coinfall", "Coinfall", "Draft a writ after landings, blood moons and portals"),
    ("director", "Threat director", "Waves that answer to how strong you are"),
    ("multiplayer", "Online co-op", "Three or more players in one kingdom"),
    ("coop-rules", "Co-op rules", "A lost crown ends the run; all aboard to sail"),
    ("riders", "Loading riders", "A rider for every player while loading"),
    ("counter", "Villager counter", "Your people by kind, shown with Tab"),
    ("offscreen", "Off-screen markers", "A portrait at the edge for players out of view"),
    ("content", "Content packs", "Steeds and more from installed packs"),
];
/// Services that are not the player's to switch off here.
pub const INTERNAL: &[&str] = &["debug"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Mod,
    Pack,
}

/// One row of the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// `mods.<id>` or `packs.<id>`.
    pub key: String,
    pub name: String,
    pub about: String,
    pub kind: Kind,
    /// What the player's kmp.toml asks for now (with the Coinfall tie and dependencies).
    pub on: bool,
    /// Why this row cannot be pressed (tied, or needs another mod); None = it can.
    pub held: Option<String>,
}

/// An installed content pack as the screen sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackRow {
    pub id: String,
    pub name: String,
    pub version: String,
}

fn name_of(id: &str) -> &'static str {
    LISTED.iter().find(|m| m.0 == id).map(|m| m.1).unwrap_or("?")
}

/// The rows for a kmp.toml whose `[mods]` says `mods(id)` and `[packs]` says `packs(id)`.
pub fn entries(mods: &dyn Fn(&str) -> Option<bool>, packs: &dyn Fn(&str) -> Option<bool>, installed: &[PackRow]) -> Vec<Entry> {
    let wanted = |id: &str| crate::mods::wanted(id, mods);
    let deps = |id: &str| crate::mods::list().iter().find(|m| m.id() == id).map(|m| m.deps().iter().filter(|d| !d.optional).map(|d| d.id).collect::<Vec<_>>()).unwrap_or_default();
    let mut out = Vec::new();
    for (id, name, about) in LISTED {
        let missing = deps(id).into_iter().find(|d| !wanted(d));
        let tied = *id == crate::mods::DIRECTOR && wanted(crate::coinfall::ID);
        let held = match (missing, tied) {
            (Some(d), _) => Some(format!("Needs {}", name_of(d))),
            (None, true) => Some("On with Coinfall".to_string()),
            _ => None,
        };
        out.push(Entry { key: format!("mods.{id}"), name: name.to_string(), about: about.to_string(), kind: Kind::Mod, on: wanted(id) && missing.is_none(), held });
    }
    let content = wanted(crate::content::ID);
    for p in installed {
        let own = packs(&p.id).unwrap_or(true);
        out.push(Entry {
            key: format!("packs.{}", p.id),
            name: p.name.clone(),
            about: if p.version.is_empty() { "Content pack".to_string() } else { format!("Content pack, version {}", p.version) },
            kind: Kind::Pack,
            on: own && content,
            held: (!content).then(|| format!("Needs {}", name_of(crate::content::ID))),
        });
    }
    out
}

/// What pressing row `key` writes, or why it does nothing.
pub fn press(rows: &[Entry], key: &str) -> Result<(String, bool), String> {
    let e = rows.iter().find(|e| e.key == key).ok_or(format!("no row {key}"))?;
    if let Some(h) = &e.held {
        return Err(h.clone());
    }
    Ok((e.key.clone(), !e.on))
}

/// Rows whose state differs from what this launch started with: they count at the next start.
pub fn pending(now: &[Entry], boot: &[Entry]) -> Vec<String> {
    now.iter().filter(|e| boot.iter().find(|b| b.key == e.key).is_none_or(|b| b.on != e.on)).map(|e| e.key.clone()).collect()
}

/// The one status line: a problem, the session lock, or the restart note.
pub fn status_line(error: Option<&str>, locked: bool, pending: usize) -> String {
    match (error, locked, pending) {
        (Some(e), _, _) => e.to_string(),
        (None, true, _) => "Locked in co-op: everyone needs the same mods".to_string(),
        (None, false, 0) => String::new(),
        (None, false, _) => "Restart the game to apply".to_string(),
    }
}

/// Installed packs, first folder wins for an id (as content.rs reads them).
pub fn installed_packs() -> Vec<PackRow> {
    let mut out: Vec<PackRow> = Vec::new();
    for root in crate::content::pack_dirs() {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        let mut subs: Vec<std::path::PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.join("mod.toml").is_file()).collect();
        subs.sort();
        for dir in subs {
            let id = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if id.is_empty() || out.iter().any(|p| p.id == id) {
                continue;
            }
            let text = std::fs::read(dir.join("mod.toml")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            let (m, _) = crate::config::parse(&text);
            let s = |k: &str| match m.get(k) {
                Some(crate::config::Value::Str(s)) => s.clone(),
                _ => String::new(),
            };
            let name = Some(s("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
            out.push(PackRow { name, version: s("version"), id });
        }
    }
    out
}

// ------------------------------------------------------------------ the file

fn toml_path() -> std::path::PathBuf {
    crate::log::home_dir().join("kmp.toml")
}

/// The player's kmp.toml as it is now. Err = it is there and cannot be read.
fn read_config() -> Result<crate::config::Config, String> {
    match std::fs::read(toml_path()) {
        Ok(b) => Ok(crate::config::Config::from_text(&String::from_utf8_lossy(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b)))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(crate::config::Config::from_text(crate::config::DEFAULT_TEXT)),
        Err(e) => Err(format!("Can't read kmp.toml: {e}")),
    }
}

fn rows_of(c: &crate::config::Config, installed: &[PackRow]) -> Vec<Entry> {
    entries(&|id| c.mods.get(id).copied(), &|id| c.packs.get(id).copied(), installed)
}

/// What this launch started with.
fn boot_rows() -> Vec<Entry> {
    let installed = installed_packs();
    match crate::shared() {
        Some(s) => rows_of(&s.cfg, &installed),
        None => rows_of(&crate::config::Config::default(), &installed),
    }
}

/// The screen's model now: rows, status line, locked, and what is pending.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub rows: Vec<Entry>,
    pub status: String,
    pub locked: bool,
    pub pending: Vec<String>,
    pub error: Option<String>,
}

static BOOT: Mutex<Option<Vec<Entry>>> = Mutex::new(None);
/// The last write's result, kept for the status line until the screen closes.
static LAST_ERR: Mutex<Option<String>> = Mutex::new(None);
static WRITES: AtomicUsize = AtomicUsize::new(0);

fn view(locked: bool) -> View {
    let boot = lock(&BOOT).get_or_insert_with(boot_rows).clone();
    let installed = installed_packs();
    let (rows, read_err) = match read_config() {
        Ok(c) => (rows_of(&c, &installed), None),
        Err(e) => (boot.clone(), Some(e)),
    };
    let error = read_err.or_else(|| lock(&LAST_ERR).clone());
    let pend = pending(&rows, &boot);
    View { status: status_line(error.as_deref(), locked, pend.len()), locked: locked || error.is_some(), pending: pend, error, rows }
}

/// Turns row `key` on or off in kmp.toml. Never in a session; never over a file it cannot read.
fn toggle(rt: &Runtime, key: &str) -> Result<(String, bool), String> {
    if let Some(why) = unsafe { session_lock(rt) } {
        return Err(why);
    }
    let c = read_config()?;
    let rows = rows_of(&c, &installed_packs());
    let (k, v) = press(&rows, key)?;
    match crate::tomledit::write_bools(&toml_path(), &[(k.as_str(), v)], crate::config::DEFAULT_TEXT) {
        Ok(_) => {
            WRITES.fetch_add(1, Ordering::Relaxed);
            *lock(&LAST_ERR) = None;
            info!("manager: {k} = {v} written to {}", toml_path().display());
            Ok((k, v))
        }
        Err(e) => {
            warn!("manager: {k} = {v} not written: {e}");
            *lock(&LAST_ERR) = Some("Can't save kmp.toml".into());
            Err(e)
        }
    }
}

/// Why the rows are locked now: a kmp session (hosting or joined) or the game's own online co-op.
unsafe fn session_lock(rt: &Runtime) -> Option<String> {
    let kmp = crate::modnet::role() != crate::modnet::Role::None;
    let game = rt.call_static(ACS, "", "NetworkBigBoss", "get_Instance", &mut []).ok().filter(|p| !p.is_null()).and_then(|b| invoke_inst(rt, b, "get_IsOnline", &mut []).ok()).and_then(|r| rt.unbox::<u8>(r)).is_some_and(|v| v != 0);
    (kmp || game).then(|| "in a co-op session".to_string())
}

// ------------------------------------------------------------------ il2cpp helpers

unsafe fn hold(rt: &Runtime, o: Ptr) -> usize {
    if o.is_null() {
        0
    } else {
        (rt.api.il2cpp_gchandle_new)(o, false)
    }
}
unsafe fn get(rt: &Runtime, h: usize) -> Ptr {
    if h == 0 {
        std::ptr::null_mut()
    } else {
        (rt.api.il2cpp_gchandle_get_target)(h)
    }
}
unsafe fn free(rt: &Runtime, h: usize) {
    if h != 0 {
        (rt.api.il2cpp_gchandle_free)(h);
    }
}
unsafe fn obj(rt: &Runtime, o: Ptr, m: &str) -> Result<Ptr, String> {
    invoke_inst(rt, o, m, &mut [])?.as_mut().map(|p| p as Ptr).ok_or(format!("{m} is null"))
}
unsafe fn val<T: Copy>(rt: &Runtime, o: Ptr, m: &str) -> Option<T> {
    invoke_inst(rt, o, m, &mut []).ok().and_then(|b| rt.unbox::<T>(b))
}
unsafe fn set<T>(rt: &Runtime, o: Ptr, m: &str, mut v: T) -> Result<(), String> {
    invoke_inst(rt, o, m, &mut [&mut v as *mut T as *mut c_void]).map(|_| ())
}
unsafe fn alive(rt: &Runtime, o: Ptr) -> bool {
    crate::overlay::alive(rt, o)
}
unsafe fn name(rt: &Runtime, o: Ptr) -> String {
    invoke_inst(rt, o, "get_name", &mut []).ok().and_then(|s| rt.read_string(s)).unwrap_or_default()
}
unsafe fn class_full(rt: &Runtime, o: Ptr) -> String {
    let k = (rt.api.il2cpp_object_get_class)(o);
    if k.is_null() {
        return "?".into();
    }
    // The type's full name (namespace included); il2cpp mallocs it, a few bytes per call.
    let t = (rt.api.il2cpp_class_get_type)(k);
    let p = if t.is_null() { std::ptr::null() } else { (rt.api.il2cpp_type_get_name)(t) };
    if p.is_null() {
        return rt.class_name_of(o);
    }
    std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
}
unsafe fn ui_class(rt: &Runtime, c: &str) -> Option<Ptr> {
    rt.class(UI, "UnityEngine.UI", c)
}
unsafe fn comp(rt: &Runtime, go: Ptr, c: &str, children: bool) -> Option<Ptr> {
    crate::nplayer::component(rt, go, UI, "UnityEngine.UI", c, children).ok()
}
unsafe fn array(rt: &Runtime, arr: Ptr, max: usize) -> Vec<Ptr> {
    if arr.is_null() {
        return vec![];
    }
    let n = (rt.api.il2cpp_array_length)(arr) as usize;
    (0..n.min(max)).map(|i| *((arr as usize + 0x20 + i * 8) as *const Ptr)).filter(|p| !p.is_null()).collect()
}
/// Every component on `go` (and its children with `children`), inactive included.
unsafe fn components(rt: &Runtime, go: Ptr, children: bool) -> Vec<Ptr> {
    let Some(k) = rt.class(CORE, "UnityEngine", "Component") else { return vec![] };
    let Some(t) = rt.type_object(k) else { return vec![] };
    let arr = if children {
        let mut inactive: u8 = 1;
        invoke_inst(rt, go, "GetComponentsInChildren", &mut [t, &mut inactive as *mut u8 as *mut c_void])
    } else {
        invoke_inst(rt, go, "GetComponents", &mut [t])
    };
    arr.map(|a| array(rt, a, 256)).unwrap_or_default()
}
unsafe fn children(rt: &Runtime, tr: Ptr) -> Vec<Ptr> {
    let n = val::<i32>(rt, tr, "get_childCount").unwrap_or(0).clamp(0, 128);
    (0..n).filter_map(|i| invoke_inst(rt, tr, "GetChild", &mut [&i as *const i32 as *mut c_void]).ok().filter(|p| !p.is_null())).collect()
}
unsafe fn go_of(rt: &Runtime, c: Ptr) -> Ptr {
    obj(rt, c, "get_gameObject").unwrap_or(std::ptr::null_mut())
}
unsafe fn tr_of(rt: &Runtime, go: Ptr) -> Ptr {
    obj(rt, go, "get_transform").unwrap_or(std::ptr::null_mut())
}
unsafe fn active_in_hierarchy(rt: &Runtime, go: Ptr) -> bool {
    val::<u8>(rt, go, "get_activeInHierarchy").is_some_and(|v| v != 0)
}
unsafe fn set_text(rt: &Runtime, t: Ptr, s: &str) {
    let _ = invoke_inst(rt, t, "set_text", &mut [rt.new_string(s)]);
}
unsafe fn object_class(rt: &Runtime) -> Option<Ptr> {
    rt.class(CORE, "UnityEngine", "Object")
}
unsafe fn destroy_now(rt: &Runtime, o: Ptr) {
    if let Some(m) = object_class(rt).and_then(|k| rt.method(k, "DestroyImmediate", 1)) {
        let _ = rt.invoke(m, std::ptr::null_mut(), &mut [o]);
    }
}
/// `Object.Instantiate(original, parent, false)`.
unsafe fn instantiate(rt: &Runtime, original: Ptr, parent: Ptr) -> Result<Ptr, String> {
    let k = object_class(rt).ok_or("Object class")?;
    let m = rt.methods_named(k, "Instantiate", 3).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m) && rt.param_type_name(*m, 1) == "UnityEngine.Transform").ok_or("Instantiate(Object, Transform, bool)")?;
    let mut stay: u8 = 0;
    let o = rt.invoke(m, std::ptr::null_mut(), &mut [original, parent, &mut stay as *mut u8 as *mut c_void])?;
    (!o.is_null()).then_some(o).ok_or("Instantiate returned null".into())
}
unsafe fn new_go(rt: &Runtime, name: &str, parent: Ptr, layer: i32) -> Result<(Ptr, Ptr), String> {
    let gk = rt.class(CORE, "UnityEngine", "GameObject").ok_or("GameObject")?;
    let ctor = rt.methods_named(gk, ".ctor", 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.String").ok_or("GameObject(string)")?;
    let go = (rt.api.il2cpp_object_new)(gk);
    rt.invoke(ctor, go, &mut [rt.new_string(name)])?;
    let add = rt.methods_named(gk, "AddComponent", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)).ok_or("AddComponent(Type)")?;
    let rk = rt.class(CORE, "UnityEngine", "RectTransform").ok_or("RectTransform")?;
    rt.invoke(add, go, &mut [rt.type_object(rk).ok_or("type")?])?;
    set(rt, go, "set_layer", layer)?;
    let tr = tr_of(rt, go);
    let mut keep = 0u8;
    invoke_inst(rt, tr, "SetParent", &mut [parent, &mut keep as *mut u8 as *mut c_void])?;
    Ok((go, tr))
}
unsafe fn add(rt: &Runtime, go: Ptr, class: &str) -> Result<Ptr, String> {
    let gk = rt.class(CORE, "UnityEngine", "GameObject").ok_or("GameObject")?;
    let add = rt.methods_named(gk, "AddComponent", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)).ok_or("AddComponent(Type)")?;
    let k = ui_class(rt, class).ok_or(format!("{class} class"))?;
    let c = rt.invoke(add, go, &mut [rt.type_object(k).ok_or("type")?])?;
    (!c.is_null()).then_some(c).ok_or(format!("AddComponent({class}) returned null"))
}
/// Top-centre anchored rect: `x` from the parent's centre, `y` down from its top, in units.
unsafe fn place(rt: &Runtime, tr: Ptr, x: i32, y: i32, w: i32, h: i32) -> Result<(), String> {
    let a = [0.5f32, 1.0];
    set(rt, tr, "set_anchorMin", a)?;
    set(rt, tr, "set_anchorMax", a)?;
    set(rt, tr, "set_pivot", [0.5f32, 1.0])?;
    set(rt, tr, "set_sizeDelta", [w as f32, h as f32])?;
    set(rt, tr, "set_anchoredPosition", [x as f32, -y as f32])?;
    let one = [1.0f32, 1.0, 1.0];
    set(rt, tr, "set_localScale", one)
}
/// A rect's size in its own units.
unsafe fn rect_size(rt: &Runtime, tr: Ptr) -> Option<(i32, i32)> {
    val::<[f32; 4]>(rt, tr, "get_rect").map(|r| (r[2].round() as i32, r[3].round() as i32))
}
unsafe fn event_system(rt: &Runtime) -> Option<Ptr> {
    rt.call_static(UI, "UnityEngine.EventSystems", "EventSystem", "get_current", &mut []).ok().filter(|p| !p.is_null())
}
unsafe fn select(rt: &Runtime, go: Ptr) {
    if let Some(es) = event_system(rt) {
        if let Some(m) = rt.class(UI, "UnityEngine.EventSystems", "EventSystem").and_then(|k| rt.method(k, "SetSelectedGameObject", 1)) {
            let _ = rt.invoke(m, es, &mut [go]);
        }
    }
}
unsafe fn selected(rt: &Runtime) -> Ptr {
    event_system(rt).and_then(|es| obj(rt, es, "get_currentSelectedGameObject").ok()).unwrap_or(std::ptr::null_mut())
}

/// `UnityEngine.UI.Navigation`: mode, wrap, up, down, left, right (40 bytes; offsets from the dump).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Nav {
    mode: i32,
    wrap: u8,
    _pad: [u8; 3],
    up: usize,
    down: usize,
    left: usize,
    right: usize,
}
const NAV_EXPLICIT: i32 = 4;

unsafe fn nav(rt: &Runtime, sel: Ptr) -> Option<Nav> {
    val::<Nav>(rt, sel, "get_navigation")
}
unsafe fn set_nav(rt: &Runtime, sel: Ptr, n: Nav) {
    let _ = set(rt, sel, "set_navigation", n);
}

// ------------------------------------------------------------------ the game's menu

/// The game's menu and its main button column.
unsafe fn menu_parts(rt: &Runtime) -> Option<(Ptr, Ptr)> {
    let m = singleton(rt, "Menu")?;
    let mb = rt.get_field::<Ptr>(m, "mainButtons").filter(|p| !p.is_null())?;
    alive(rt, mb).then_some((m, mb))
}

/// The game's button the Mods entry is made from and goes under: Options, else the last button.
unsafe fn template(rt: &Runtime, main_buttons: Ptr) -> Option<Ptr> {
    let kids = children(rt, tr_of(rt, main_buttons));
    let buttons: Vec<Ptr> = kids.iter().map(|t| go_of(rt, *t)).filter(|g| !g.is_null() && comp(rt, *g, "Button", false).is_some()).collect();
    buttons.iter().copied().find(|g| name(rt, *g).to_ascii_lowercase().contains("option")).or_else(|| buttons.iter().copied().filter(|g| val::<u8>(rt, *g, "get_activeSelf") == Some(1)).last())
}

/// Removes what would undo our label (a localisation component) from a fresh, inactive clone.
unsafe fn strip(rt: &Runtime, clone: Ptr) -> Vec<String> {
    let mut gone = Vec::new();
    for c in components(rt, clone, true) {
        let n = class_full(rt, c);
        let l = n.to_ascii_lowercase();
        if l.contains("locali") || l.contains("translat") || l.starts_with("i2.") {
            destroy_now(rt, c);
            gone.push(n);
        }
    }
    gone
}

/// Every Button of ours and what it does when pressed.
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Open,
    Toggle(String),
    Back,
}
static BUTTONS: Mutex<Vec<(usize, Action)>> = Mutex::new(Vec::new());
static QUEUE: Mutex<Vec<Action>> = Mutex::new(Vec::new());
static SCREEN_OPEN: AtomicBool = AtomicBool::new(false);

struct Row {
    key: String,
    go: usize,
    button: usize,
    name_t: usize,
    state_t: usize,
    about_t: usize,
}

struct Screen {
    root: usize,
    rows: Vec<Row>,
    back: usize,
    status_t: usize,
    /// The game's main button column, hidden while the screen is up.
    main_buttons: usize,
    view: View,
}

#[derive(Default)]
struct Ui {
    /// Our Mods entry (GameObject) and the game's button it was made from.
    entry: usize,
    template: usize,
    /// The template's own `selectOnDown` before we went under it.
    below: usize,
    menu: usize,
    screen: Option<Screen>,
    error: Option<String>,
    built: u32,
    nav_fixes: u32,
    stripped: Vec<String>,
}

static STATE: Mutex<Option<Ui>> = Mutex::new(None);

fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> R {
    let mut g = lock(&STATE);
    f(g.get_or_insert_with(Ui::default))
}

unsafe fn note_error(u: &mut Ui, e: String) {
    if u.error.as_deref() != Some(e.as_str()) {
        warn!("manager: {e}");
    }
    u.error = Some(e);
}

/// Makes the Mods entry under the template button.
unsafe fn inject(rt: &Runtime, u: &mut Ui, main_buttons: Ptr) -> Result<(), String> {
    let t = template(rt, main_buttons).ok_or("no button in the menu's main column")?;
    let parent = tr_of(rt, main_buttons);
    // Cloned under an inactive holder, so nothing on it wakes before the label is ours.
    let (holder, holder_tr) = new_go(rt, "kmp holder", parent, val::<i32>(rt, t, "get_layer").unwrap_or(5))?;
    set(rt, holder, "SetActive", 0u8)?;
    let made = (|| -> Result<Ptr, String> {
        let c = instantiate(rt, t, holder_tr)?;
        let _ = invoke_inst(rt, c, "set_name", &mut [rt.new_string("kmp Mods")]);
        u.stripped = strip(rt, c);
        let label = comp(rt, c, "Text", true).ok_or("the menu button has no Text label")?;
        set_text(rt, label, "Mods");
        let btn = comp(rt, c, "Button", false).ok_or("no Button on the clone")?;
        neutralise(rt, btn);
        let ctr = tr_of(rt, c);
        let mut keep = 0u8;
        invoke_inst(rt, ctr, "SetParent", &mut [parent, &mut keep as *mut u8 as *mut c_void])?;
        let i = val::<i32>(rt, tr_of(rt, t), "GetSiblingIndex").unwrap_or(0) + 1;
        let _ = invoke_inst(rt, ctr, "SetSiblingIndex", &mut [&i as *const i32 as *mut c_void]);
        lock(&BUTTONS).push((btn as usize, Action::Open));
        Ok(c)
    })();
    crate::overlay::destroy(rt, holder);
    let c = made?;
    free(rt, u.entry);
    free(rt, u.template);
    u.entry = hold(rt, c);
    u.template = hold(rt, t);
    u.below = 0;
    u.built += 1;
    info!("manager: Mods entry added under '{}' in the game's menu{}", name(rt, t), if u.stripped.is_empty() { String::new() } else { format!(" (removed {})", u.stripped.join(", ")) });
    Ok(())
}

/// The clone's click event is replaced by an empty one, so the game's own listener (the button
/// it was cloned from) never runs; our hooks act on it instead.
unsafe fn neutralise(rt: &Runtime, btn: Ptr) {
    let e = ui_class(rt, "Button").and_then(|k| rt.nested_class(k, "ButtonClickedEvent")).and_then(|k| rt.new_object(k).ok());
    match e {
        Some(e) => {
            if let Err(err) = invoke_inst(rt, btn, "set_onClick", &mut [e]) {
                warn!("manager: set_onClick: {err} (the hooks still stop the old listener)");
            }
        }
        None => warn!("manager: no ButtonClickedEvent (the hooks still stop the old listener)"),
    }
}

/// Keeps the entry in the game's explicit up/down chain, under the template.
unsafe fn fix_nav(rt: &Runtime, u: &mut Ui) {
    let (e, t) = (get(rt, u.entry), get(rt, u.template));
    let (Some(es), Some(ts)) = (comp(rt, e, "Button", false), comp(rt, t, "Button", false)) else { return };
    let Some(mut tn) = nav(rt, ts) else { return };
    if tn.mode != NAV_EXPLICIT {
        return;
    }
    if tn.down != es as usize {
        // The game set (or reset) the template's down link: that is what comes under us.
        let below = tn.down as Ptr;
        free(rt, u.below);
        u.below = hold(rt, below);
        tn.down = es as usize;
        set_nav(rt, ts, tn);
        u.nav_fixes += 1;
    }
    let below = get(rt, u.below);
    let want = Nav { mode: NAV_EXPLICIT, wrap: tn.wrap, up: ts as usize, down: below as usize, ..Nav::default() };
    if nav(rt, es) != Some(want) {
        set_nav(rt, es, want);
    }
    if !below.is_null() {
        if let Some(mut bn) = nav(rt, below) {
            if bn.mode == NAV_EXPLICIT && bn.up == ts as usize {
                bn.up = es as usize;
                set_nav(rt, below, bn);
            }
        }
    }
}

// ------------------------------------------------------------------ the screen

/// Rows on screen: name on the left, On/Off on the right, the line under it.
const GAP: i32 = 2;

unsafe fn row_text(rt: &Runtime, e: &Entry, locked: bool) -> (String, [f32; 4]) {
    let (glow, _) = crate::overlay::text_palette(rt);
    let iron = [0x74 as f32 / 255.0, 0x7f as f32 / 255.0, 0x8c as f32 / 255.0, 1.0];
    let s = if e.on { "On" } else { "Off" };
    let dim = locked || e.held.is_some() || !e.on;
    (s.to_string(), if dim { iron } else { glow })
}

/// A Text in the label's font.
#[allow(clippy::too_many_arguments)]
unsafe fn label(rt: &Runtime, parent: Ptr, layer: i32, font: Ptr, size: i32, s: &str, align: i32, color: [f32; 4], x: i32, y: i32, w: i32, h: i32) -> Result<Ptr, String> {
    let (go, tr) = new_go(rt, "kmp text", parent, layer)?;
    let t = add(rt, go, "Text")?;
    invoke_inst(rt, t, "set_font", &mut [font])?;
    set(rt, t, "set_fontSize", size)?;
    set(rt, t, "set_supportRichText", 0u8)?;
    set(rt, t, "set_alignment", align)?;
    set(rt, t, "set_horizontalOverflow", 1i32)?;
    set(rt, t, "set_verticalOverflow", 1i32)?;
    set(rt, t, "set_color", color)?;
    set(rt, t, "set_raycastTarget", 0u8)?;
    set_text(rt, t, s);
    place(rt, tr, x, y, w, h)?;
    Ok(t)
}

/// The popup's own panel sprite (the one the game draws its notification popup with).
unsafe fn panel_sprite(rt: &Runtime) -> Option<(Ptr, f32)> {
    let io = crate::coinfall::ui::overlay_object(rt).ok()?;
    let popup = rt.get_field::<Ptr>(io, "notificationPopup").filter(|p| !p.is_null())?;
    let img = comp(rt, go_of(rt, popup), "Image", false)?;
    Some((obj(rt, img, "get_sprite").ok()?, val::<f32>(rt, img, "get_pixelsPerUnitMultiplier").unwrap_or(1.0)))
}

unsafe fn open(rt: &Runtime, u: &mut Ui) -> Result<(), String> {
    if u.screen.is_some() {
        return Ok(());
    }
    let (_, mb) = menu_parts(rt).ok_or("no game menu")?;
    let t = get(rt, u.template);
    if !alive(rt, t) {
        return Err("the template button is gone".into());
    }
    let locked = session_lock(rt).is_some();
    let v = view(locked);
    let layer = val::<i32>(rt, t, "get_layer").unwrap_or(5);
    let tlabel = comp(rt, t, "Text", true).ok_or("template label")?;
    let font = obj(rt, tlabel, "get_font")?;
    let big = val::<i32>(rt, tlabel, "get_fontSize").unwrap_or(14);
    let small = crate::coinfall::ui::overlay_object(rt).ok().and_then(|io| rt.get_field::<Ptr>(io, "notificationPopup")).and_then(|p| rt.get_field::<Ptr>(p, "Text2")).and_then(|t2| val::<i32>(rt, t2, "get_fontSize")).unwrap_or(8);
    let (bw, bh) = rect_size(rt, tr_of(rt, t)).unwrap_or((96, 16));
    // The screen sits where the main column is, in the same parent (the menu's own canvas).
    let parent = obj(rt, tr_of(rt, mb), "get_parent").unwrap_or_else(|_| tr_of(rt, mb));
    let (root, root_tr) = new_go(rt, "kmp Mods screen", parent, layer)?;
    set(rt, root, "SetActive", 0u8)?;
    let mut sc = Screen { root: hold(rt, root), rows: Vec::new(), back: 0, status_t: 0, main_buttons: hold(rt, mb), view: v.clone() };
    let built = (|| -> Result<(), String> {
        let n = v.rows.len() as i32 + 1;
        let row_h = bh + small + 1 + GAP;
        let name_w = v.rows.iter().map(|e| e.name.len() as i32).max().unwrap_or(8);
        let w = (bw.max(name_w * big / 2 + 8 + 3 * big)).max(260) & !1;
        let h = 10 + big + 4 + n * row_h + small + 10;
        // Centred on the column's parent: whole units from its centre.
        let a = [0.5f32, 0.5];
        set(rt, root_tr, "set_anchorMin", a)?;
        set(rt, root_tr, "set_anchorMax", a)?;
        set(rt, root_tr, "set_pivot", [0.5f32, 0.5])?;
        set(rt, root_tr, "set_sizeDelta", [w as f32 + 24.0, h as f32])?;
        set(rt, root_tr, "set_anchoredPosition", [0.0f32, 0.0])?;
        set(rt, root_tr, "set_localScale", [1.0f32, 1.0, 1.0])?;
        if let Some((sprite, mult)) = panel_sprite(rt) {
            let (pg, ptr) = new_go(rt, "kmp panel", root_tr, layer)?;
            let im = add(rt, pg, "Image")?;
            invoke_inst(rt, im, "set_sprite", &mut [sprite])?;
            set(rt, im, "set_type", 1i32)?;
            set(rt, im, "set_pixelsPerUnitMultiplier", mult)?;
            set(rt, im, "set_raycastTarget", 0u8)?;
            place(rt, ptr, 0, 0, w + 24, h)?;
        }
        let (glow, _) = crate::overlay::text_palette(rt);
        label(rt, root_tr, layer, font, big, "Mods", 4, glow, 0, 8, w, big + 2)?;
        let mut y = 8 + big + 6;
        let mut keys: Vec<(String, Ptr)> = Vec::new();
        for e in &v.rows {
            let c = instantiate(rt, t, root_tr)?;
            let _ = invoke_inst(rt, c, "set_name", &mut [rt.new_string(&format!("kmp row {}", e.key))]);
            strip(rt, c);
            let btn = comp(rt, c, "Button", false).ok_or("row Button")?;
            neutralise(rt, btn);
            let ctr = tr_of(rt, c);
            place(rt, ctr, 0, y, w, bh)?;
            let nt = comp(rt, c, "Text", true).ok_or("row label")?;
            set_text(rt, nt, &e.name);
            let _ = set(rt, nt, "set_alignment", 3i32); // MiddleLeft
            let (state, color) = row_text(rt, e, v.locked);
            let st = label(rt, ctr, layer, font, big, &state, 5, color, 0, 0, w - 8, bh)?;
            let at = label(rt, root_tr, layer, font, small, &e.about, 4, [0x74 as f32 / 255.0, 0x7f as f32 / 255.0, 0x8c as f32 / 255.0, 1.0], 0, y + bh, w, small + 1)?;
            sc.rows.push(Row { key: e.key.clone(), go: hold(rt, c), button: btn as usize, name_t: hold(rt, nt), state_t: hold(rt, st), about_t: hold(rt, at) });
            keys.push((e.key.clone(), btn));
            y += row_h;
        }
        let c = instantiate(rt, t, root_tr)?;
        let _ = invoke_inst(rt, c, "set_name", &mut [rt.new_string("kmp row back")]);
        strip(rt, c);
        let back_btn = comp(rt, c, "Button", false).ok_or("back Button")?;
        neutralise(rt, back_btn);
        place(rt, tr_of(rt, c), 0, y, bw, bh)?;
        if let Some(bt) = comp(rt, c, "Text", true) {
            set_text(rt, bt, "Back");
        }
        sc.back = hold(rt, c);
        y += bh + GAP;
        let st = label(rt, root_tr, layer, font, small, &v.status, 4, glow, 0, y, w, small + 1)?;
        sc.status_t = hold(rt, st);
        // Explicit up/down through the rows and Back, wrapping like a menu column.
        let mut sels: Vec<Ptr> = keys.iter().map(|k| k.1).collect();
        sels.push(back_btn);
        for (i, s) in sels.iter().enumerate() {
            let up = sels[(i + sels.len() - 1) % sels.len()];
            let down = sels[(i + 1) % sels.len()];
            set_nav(rt, *s, Nav { mode: NAV_EXPLICIT, up: up as usize, down: down as usize, ..Nav::default() });
        }
        let mut b = lock(&BUTTONS);
        for (k, p) in keys {
            b.push((p as usize, Action::Toggle(k)));
        }
        b.push((back_btn as usize, Action::Back));
        Ok(())
    })();
    if let Err(e) = built {
        close_screen(rt, sc, false);
        return Err(e);
    }
    set(rt, mb, "SetActive", 0u8)?;
    set(rt, root, "SetActive", 1u8)?;
    if let Some(first) = sc.rows.first() {
        select(rt, get(rt, first.go));
    }
    info!("manager: Mods screen open ({} rows, {}{})", sc.rows.len(), if v.locked { "locked: " } else { "" }, if v.status.is_empty() { "no status" } else { v.status.as_str() });
    u.screen = Some(sc);
    SCREEN_OPEN.store(true, Ordering::Release);
    Ok(())
}

unsafe fn close_screen(rt: &Runtime, sc: Screen, restore: bool) {
    let root = get(rt, sc.root);
    {
        let mut b = lock(&BUTTONS);
        let mine: Vec<usize> = sc.rows.iter().map(|r| r.button).collect();
        let back = comp(rt, get(rt, sc.back), "Button", false).map(|p| p as usize);
        b.retain(|(p, _)| !mine.contains(p) && Some(*p) != back);
    }
    crate::overlay::destroy(rt, root);
    let mb = get(rt, sc.main_buttons);
    if restore && alive(rt, mb) {
        let _ = set(rt, mb, "SetActive", 1u8);
    }
    for r in &sc.rows {
        for h in [r.go, r.name_t, r.state_t, r.about_t] {
            free(rt, h);
        }
    }
    for h in [sc.root, sc.back, sc.status_t, sc.main_buttons] {
        free(rt, h);
    }
    SCREEN_OPEN.store(false, Ordering::Release);
}

unsafe fn close(rt: &Runtime, u: &mut Ui) {
    if let Some(sc) = u.screen.take() {
        close_screen(rt, sc, true);
        info!("manager: Mods screen closed");
        let e = get(rt, u.entry);
        if alive(rt, e) {
            select(rt, e);
        }
    }
    *lock(&LAST_ERR) = None;
}

/// Shows the model again after a toggle (texts and colours only).
unsafe fn refresh(rt: &Runtime, u: &mut Ui) {
    let locked = session_lock(rt).is_some();
    let v = view(locked);
    let Some(sc) = u.screen.as_mut() else { return };
    if sc.view == v {
        return;
    }
    for r in &sc.rows {
        if let Some(e) = v.rows.iter().find(|e| e.key == r.key) {
            let (s, c) = row_text(rt, e, v.locked);
            let st = get(rt, r.state_t);
            if alive(rt, st) {
                set_text(rt, st, &s);
                let _ = set(rt, st, "set_color", c);
            }
        }
    }
    let st = get(rt, sc.status_t);
    if alive(rt, st) {
        set_text(rt, st, &v.status);
    }
    sc.view = v;
}

// ------------------------------------------------------------------ tick and hooks

/// Main thread, every pumped frame.
pub unsafe fn tick(rt: &Runtime) {
    let _ = catch_unwind(AssertUnwindSafe(|| tick_inner(rt)));
}

unsafe fn tick_inner(rt: &Runtime) {
    let actions: Vec<Action> = std::mem::take(&mut *lock(&QUEUE));
    with_ui(|u| {
        let Some((m, mb)) = menu_parts(rt) else {
            if let Some(sc) = u.screen.take() {
                close_screen(rt, sc, false);
            }
            return;
        };
        if get(rt, u.menu) != m {
            free(rt, u.menu);
            u.menu = hold(rt, m);
        }
        if !alive(rt, get(rt, u.entry)) {
            if let Err(e) = inject(rt, u, mb) {
                note_error(u, format!("cannot add the Mods entry: {e}"));
                return;
            }
        }
        for a in actions {
            match a {
                Action::Open => {
                    if let Err(e) = open(rt, u) {
                        note_error(u, format!("cannot open the Mods screen: {e}"));
                    }
                }
                Action::Back => close(rt, u),
                Action::Toggle(k) => {
                    let _ = toggle(rt, &k);
                    refresh(rt, u);
                }
            }
        }
        if let Some(sc) = &u.screen {
            // The game closed its menu (or the scene went): the screen goes with it.
            let root = get(rt, sc.root);
            let gone = !alive(rt, root) || obj(rt, tr_of(rt, root), "get_parent").map_or(true, |p| !active_in_hierarchy(rt, go_of(rt, p)));
            if gone {
                if let Some(sc) = u.screen.take() {
                    close_screen(rt, sc, true);
                    info!("manager: Mods screen closed with the game's menu");
                }
            } else if crate::total_ticks() % 30 == 0 {
                refresh(rt, u);
            }
        } else {
            fix_nav(rt, u);
        }
    });
}

static T_CLICK: AtomicUsize = AtomicUsize::new(0);
static T_SUBMIT: AtomicUsize = AtomicUsize::new(0);
static T_CANCEL: AtomicUsize = AtomicUsize::new(0);
static HITS: AtomicUsize = AtomicUsize::new(0);
static HOOKS: AtomicUsize = AtomicUsize::new(0);

type EvFn = unsafe extern "C-unwind" fn(Ptr, Ptr, Ptr);
type CancelFn = unsafe extern "C-unwind" fn(Ptr, Ptr);

/// A press on one of our buttons: queued for the next tick, and the button's own click (the
/// game's listener it was cloned with) does not run.
fn ours(this: Ptr) -> bool {
    let a = catch_unwind(AssertUnwindSafe(|| lock(&BUTTONS).iter().find(|(p, _)| *p == this as usize).map(|(_, a)| a.clone()))).ok().flatten();
    match a {
        Some(a) => {
            HITS.fetch_add(1, Ordering::Relaxed);
            lock(&QUEUE).push(a);
            true
        }
        None => false,
    }
}

unsafe extern "C-unwind" fn h_click(this: Ptr, ev: Ptr, mi: Ptr) {
    if ours(this) {
        return;
    }
    std::mem::transmute::<usize, EvFn>(T_CLICK.load(Ordering::Acquire))(this, ev, mi)
}
unsafe extern "C-unwind" fn h_submit(this: Ptr, ev: Ptr, mi: Ptr) {
    if ours(this) {
        return;
    }
    std::mem::transmute::<usize, EvFn>(T_SUBMIT.load(Ordering::Acquire))(this, ev, mi)
}
/// Cancel with the screen up goes back to the game's menu, not out of it.
unsafe extern "C-unwind" fn h_cancel(this: Ptr, mi: Ptr) {
    if SCREEN_OPEN.load(Ordering::Acquire) {
        let _ = catch_unwind(AssertUnwindSafe(|| lock(&QUEUE).push(Action::Back)));
        return;
    }
    std::mem::transmute::<usize, CancelFn>(T_CANCEL.load(Ordering::Acquire))(this, mi)
}

static INSTALLED: AtomicBool = AtomicBool::new(false);

/// Hooks the button presses and the menu's Cancel (post_init, every launch whose layout checked
/// out). Pass-through for every button that is not ours.
pub unsafe fn install(rt: &Runtime) -> usize {
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return HOOKS.load(Ordering::Relaxed);
    }
    *lock(&BOOT) = Some(boot_rows());
    let mut n = 0;
    let targets: [(&str, &str, &str, &str, i32, usize, &'static AtomicUsize); 3] = [
        (UI, "UnityEngine.UI", "Button", "OnPointerClick", 1, h_click as *const () as usize, &T_CLICK),
        (UI, "UnityEngine.UI", "Button", "OnSubmit", 1, h_submit as *const () as usize, &T_SUBMIT),
        (ACS, "", "Menu", "OnCancel", 0, h_cancel as *const () as usize, &T_CANCEL),
    ];
    for (img, ns, class, m, argc, h, slot) in targets {
        let p = rt.class(img, ns, class).and_then(|k| rt.method(k, m, argc)).and_then(|mi| rt.method_pointer(mi)).filter(|p| rt.in_module(*p));
        match p {
            Some(p) => match crate::detour::hook(p, OWNER, h, slot) {
                Ok(hk) => {
                    n += 1;
                    info!("manager: hooked {class}.{m} at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
                }
                Err(e) => error!("manager: cannot hook {class}.{m}: {e}"),
            },
            None => warn!("manager: {class}.{m}/{argc} not found; the Mods screen cannot be used"),
        }
    }
    HOOKS.store(n, Ordering::Relaxed);
    n
}

// ------------------------------------------------------------------ ctl

pub fn register_commands() {
    ctl::register(Command { name: "manager", main_thread: true, handler: cmd_manager, help: "{open?, back?, toggle?: key, probe?}: the mod manager (core): rows with key, name, about, on, held; status line, locked, pending, kmp.toml path and writes, the Mods entry and screen; open/back/toggle act as a press on the screen's buttons would (toggle: mods.<id> or packs.<id>); probe: the game's menu tree (names, rects, components, texts, navigation)" });
}

fn fail(code: &str, e: impl Into<String>) -> Json {
    Json::obj().with("ok", false).with("error", e.into()).with("code", code)
}

fn cmd_manager(req: &Json) -> Json {
    let Some(sh) = crate::shared() else { return fail("not_ready", "runtime not ready") };
    let rt = &sh.rt;
    unsafe {
        if req.bool("open") == Some(true) {
            lock(&QUEUE).push(Action::Open);
            tick_inner(rt);
        }
        if req.bool("back") == Some(true) {
            lock(&QUEUE).push(Action::Back);
            tick_inner(rt);
        }
        let mut toggled = Json::Null;
        if let Some(k) = req.str("toggle") {
            // The same path as a press on the row (rows exist only while the screen is up).
            toggled = match toggle(rt, k) {
                Ok((k, v)) => Json::obj().with("key", k).with("on", v),
                Err(e) => Json::obj().with("refused", e),
            };
            with_ui(|u| refresh(rt, u));
        }
        let mut j = state_json(rt);
        j.set("toggled", toggled);
        if req.bool("probe") == Some(true) {
            j.set("probe", probe_json(rt));
        }
        j
    }
}

unsafe fn state_json(rt: &Runtime) -> Json {
    let lockr = session_lock(rt);
    let v = view(lockr.is_some());
    let rows: Vec<Json> = v.rows.iter().map(|e| Json::obj().with("key", e.key.as_str()).with("name", e.name.as_str()).with("about", e.about.as_str()).with("kind", if e.kind == Kind::Mod { "mod" } else { "pack" }).with("on", e.on).with("held", e.held.clone())).collect();
    let (entry, screen, error, built, fixes, stripped, sel) = with_ui(|u| {
        let e = get(rt, u.entry);
        let entry = alive(rt, e).then(|| {
            let tr = tr_of(rt, e);
            Json::obj()
                .with("name", name(rt, e))
                .with("active", active_in_hierarchy(rt, e))
                .with("sibling", val::<i32>(rt, tr, "GetSiblingIndex"))
                .with("template", name(rt, get(rt, u.template)))
                .with("rect", val::<[f32; 4]>(rt, tr, "get_rect").map(|r| Json::from(r.iter().map(|x| Json::from(*x as f64)).collect::<Vec<_>>())))
        });
        let screen = u.screen.as_ref().map(|s| Json::obj().with("rows", s.rows.len()).with("status", s.view.status.as_str()).with("active", active_in_hierarchy(rt, get(rt, s.root))));
        let s = selected(rt);
        (entry, screen, u.error.clone(), u.built, u.nav_fixes, u.stripped.clone(), (!s.is_null()).then(|| name(rt, s)))
    });
    Json::obj()
        .with("rows", rows)
        .with("status", v.status.as_str())
        .with("locked", v.locked)
        .with("lock_reason", lockr)
        .with("pending", v.pending.iter().map(|s| Json::from(s.as_str())).collect::<Vec<_>>())
        .with("error", v.error.clone())
        .with("toml", toml_path().display().to_string())
        .with("writes", WRITES.load(Ordering::Relaxed))
        .with("hooks", HOOKS.load(Ordering::Relaxed))
        .with("presses", HITS.load(Ordering::Relaxed))
        .with("entry", entry)
        .with("screen", screen)
        .with("ui_error", error)
        .with("entries_built", built)
        .with("nav_fixes", fixes)
        .with("stripped", stripped.iter().map(|s| Json::from(s.as_str())).collect::<Vec<_>>())
        .with("selected", sel)
}

/// The game's menu as a tree (bring-up: what the entry and screen are made from).
unsafe fn probe_json(rt: &Runtime) -> Json {
    let Some(m) = singleton(rt, "Menu") else { return Json::obj().with("error", "no Menu") };
    let mut j = Json::obj();
    for f in ["mainButtons", "mainMenu", "kingdomText"] {
        if let Some(go) = rt.get_field::<Ptr>(m, f).filter(|p| !p.is_null()) {
            j.set(f, node_json(rt, tr_of(rt, go), 0, 3));
        }
    }
    for f in ["optionsPanel", "saveSlotsMenu"] {
        if let Some(cg) = rt.get_field::<Ptr>(m, f).filter(|p| !p.is_null()) {
            j.set(f, node_json(rt, tr_of(rt, go_of(rt, cg)), 0, 2));
        }
    }
    if let Some(mb) = rt.get_field::<Ptr>(m, "mainButtons").filter(|p| !p.is_null()) {
        let mut up = Vec::new();
        let mut t = obj(rt, tr_of(rt, mb), "get_parent").ok();
        while let Some(p) = t.filter(|_| up.len() < 8) {
            up.push(node_json(rt, p, 0, 0));
            t = obj(rt, p, "get_parent").ok();
        }
        j.set("parents", up);
    }
    let s = selected(rt);
    j.set("selected", (!s.is_null()).then(|| name(rt, s)));
    j
}

unsafe fn node_json(rt: &Runtime, tr: Ptr, depth: usize, max: usize) -> Json {
    let go = go_of(rt, tr);
    let mut j = Json::obj().with("name", name(rt, go)).with("active", val::<u8>(rt, go, "get_activeSelf").map(|v| v != 0)).with("layer", val::<i32>(rt, go, "get_layer"));
    let f = |v: Option<[f32; 2]>| v.map(|a| Json::from(vec![Json::from(a[0] as f64), Json::from(a[1] as f64)]));
    j.set("rect", val::<[f32; 4]>(rt, tr, "get_rect").map(|r| Json::from(r.iter().map(|x| Json::from(*x as f64)).collect::<Vec<_>>())));
    j.set("pos", f(val::<[f32; 2]>(rt, tr, "get_anchoredPosition")));
    j.set("amin", f(val::<[f32; 2]>(rt, tr, "get_anchorMin")));
    j.set("amax", f(val::<[f32; 2]>(rt, tr, "get_anchorMax")));
    j.set("pivot", f(val::<[f32; 2]>(rt, tr, "get_pivot")));
    j.set("scale", val::<[f32; 3]>(rt, tr, "get_localScale").map(|s| Json::from(s[0] as f64)));
    let mut cs = Vec::new();
    for c in components(rt, go, false) {
        let cn = class_full(rt, c);
        let mut cj = Json::obj().with("class", cn.as_str());
        match cn.as_str() {
            "UnityEngine.UI.Text" => {
                cj.set("text", invoke_inst(rt, c, "get_text", &mut []).ok().and_then(|s| rt.read_string(s)));
                cj.set("size", val::<i32>(rt, c, "get_fontSize"));
                cj.set("font", obj(rt, c, "get_font").ok().map(|f| name(rt, f)));
                cj.set("align", val::<i32>(rt, c, "get_alignment"));
                cj.set("color", val::<[f32; 4]>(rt, c, "get_color").map(|a| Json::from(a.iter().map(|x| Json::from(*x as f64)).collect::<Vec<_>>())));
            }
            "UnityEngine.UI.Image" => {
                cj.set("sprite", obj(rt, c, "get_sprite").ok().map(|s| name(rt, s)));
                cj.set("type", val::<i32>(rt, c, "get_type"));
                cj.set("ppu_mult", val::<f32>(rt, c, "get_pixelsPerUnitMultiplier").map(|x| x as f64));
                cj.set("color", val::<[f32; 4]>(rt, c, "get_color").map(|a| Json::from(a.iter().map(|x| Json::from(*x as f64)).collect::<Vec<_>>())));
            }
            "UnityEngine.UI.Button" | "UnityEngine.UI.Toggle" => {
                cj.set("interactable", val::<u8>(rt, c, "get_interactable").map(|v| v != 0));
                if let Some(n) = nav(rt, c) {
                    let nm = |p: usize| (p != 0).then(|| name(rt, go_of(rt, p as Ptr)));
                    cj.set("nav", Json::obj().with("mode", n.mode).with("up", nm(n.up)).with("down", nm(n.down)).with("left", nm(n.left)).with("right", nm(n.right)));
                }
                cj.set("transition", val::<i32>(rt, c, "get_transition"));
            }
            "UnityEngine.Canvas" => {
                cj.set("scale", val::<f32>(rt, c, "get_scaleFactor").map(|x| x as f64));
                cj.set("mode", val::<i32>(rt, c, "get_renderMode"));
                cj.set("order", val::<i32>(rt, c, "get_sortingOrder"));
            }
            _ => {}
        }
        cs.push(cj);
    }
    j.set("components", cs);
    if depth < max {
        let kids: Vec<Json> = children(rt, tr).into_iter().take(40).map(|k| node_json(rt, k, depth + 1, max)).collect();
        if !kids.is_empty() {
            j.set("children", kids);
        }
    }
    j
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str, packs: &[PackRow]) -> Vec<Entry> {
        rows_of(&crate::config::Config::from_text(text), packs)
    }
    fn row<'a>(r: &'a [Entry], key: &str) -> &'a Entry {
        r.iter().find(|e| e.key == key).unwrap()
    }
    fn pack() -> Vec<PackRow> {
        vec![PackRow { id: "steeds-extra".into(), name: "Extra steeds".into(), version: "0.1.0".into() }]
    }

    #[test]
    fn every_mod_is_listed_or_internal_and_the_manager_is_not_a_mod() {
        for m in crate::mods::list() {
            assert!(LISTED.iter().any(|l| l.0 == m.id()) ^ INTERNAL.contains(&m.id()), "{} listed or internal, not both", m.id());
        }
        assert!(crate::mods::list().iter().all(|m| m.id() != OWNER), "the manager is core, not in the mod list");
        for l in LISTED {
            assert!(crate::mods::list().iter().any(|m| m.id() == l.0), "{} is a real mod", l.0);
            assert!(l.1.len() <= 20 && l.2.len() <= 52, "{}: name and line stay short", l.0);
        }
    }

    #[test]
    fn defaults_show_coinfall_on_and_the_director_tied() {
        let r = rows("", &pack());
        assert!(row(&r, "mods.coinfall").on && row(&r, "mods.coinfall").held.is_none());
        let d = row(&r, "mods.director");
        assert!(d.on);
        assert_eq!(d.held.as_deref(), Some("On with Coinfall"));
        assert_eq!(press(&r, "mods.director"), Err("On with Coinfall".into()), "the director alone is not offered while Coinfall is on");
        assert_eq!(press(&r, "mods.coinfall"), Ok(("mods.coinfall".into(), false)));
        let p = row(&r, "packs.steeds-extra");
        assert!(p.on && p.kind == Kind::Pack && p.name == "Extra steeds");
        assert!(!r.iter().any(|e| e.key == "mods.debug"));
    }

    #[test]
    fn with_coinfall_off_the_director_is_its_own_switch() {
        let r = rows("[mods]\ncoinfall = false\n", &[]);
        let d = row(&r, "mods.director");
        assert!(!d.on && d.held.is_none());
        assert_eq!(press(&r, "mods.director"), Ok(("mods.director".into(), true)));
        assert!(row(&rows("[mods]\ncoinfall = false\ndirector = true\n", &[]), "mods.director").on);
    }

    #[test]
    fn a_mod_whose_dependency_is_off_shows_off_with_the_reason() {
        let r = rows("[mods]\nmultiplayer = false\n", &[]);
        for k in ["mods.coop-rules", "mods.riders", "mods.offscreen"] {
            assert!(!row(&r, k).on, "{k}");
            assert_eq!(row(&r, k).held.as_deref(), Some("Needs Online co-op"), "{k}");
            assert!(press(&r, k).is_err());
        }
        assert!(row(&r, "mods.counter").on, "the counter runs solo");
        let r = rows("[mods]\ncontent = false\n", &pack());
        let p = row(&r, "packs.steeds-extra");
        assert!(!p.on && p.held.as_deref() == Some("Needs Content packs"));
        let r = rows("[packs]\nsteeds-extra = false\n", &pack());
        assert_eq!(press(&r, "packs.steeds-extra"), Ok(("packs.steeds-extra".into(), true)));
    }

    #[test]
    fn pending_rows_and_the_status_line() {
        let boot = rows("", &pack());
        assert!(pending(&boot, &boot).is_empty());
        let now = rows("[mods]\ncounter = false\n", &pack());
        assert_eq!(pending(&now, &boot), ["mods.counter"]);
        // Coinfall off takes the tied director with it: both are pending.
        let now = rows("[mods]\ncoinfall = false\n", &pack());
        assert_eq!(pending(&now, &boot), ["mods.coinfall", "mods.director"]);
        assert_eq!(status_line(None, false, 0), "");
        assert_eq!(status_line(None, false, 2), "Restart the game to apply");
        assert_eq!(status_line(None, true, 2), "Locked in co-op: everyone needs the same mods");
        assert_eq!(status_line(Some("Can't read kmp.toml: x"), true, 0), "Can't read kmp.toml: x");
    }

    #[test]
    fn navigation_struct_matches_the_games_layout() {
        assert_eq!(std::mem::size_of::<Nav>(), 40);
        assert_eq!(std::mem::offset_of!(Nav, up), 8);
        assert_eq!(std::mem::offset_of!(Nav, right), 0x20);
    }
}
