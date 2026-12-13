//! `counter` (ECOSYSTEM mod 2, steps 2a + 2b): the villager counter.
//!
//! - 2a: on the host and in single player, the `Kingdom` collections are read once a second
//!   (research/COUNTER.md §1): archers, builders, farmers, knights, squires, pikemen, javelin
//!   throwers, berserkers, ninjas, vagrants, peasants, stable keepers, hermits, plus camps, dogs
//!   and cats for the JSON. `counter.state` returns them.
//! - 2b: the counts on screen through the core overlay (overlay.rs): per unit type the game's own
//!   sprite of that unit (read from the game at runtime) followed by its number in our pixel
//!   digits. No words. Hidden while the game is not in a playable state (loading screen, menus).
//! - 2c: clients in co-op do not trust their own Kingdom sets (COUNTER.md §1.3). The host sends
//!   its counts on the mod channel (`MOD_STATE`, modnet.rs) once a second and at once when a peer
//!   joins; a client draws the same counter from the host's latest counts.
//!
//! - On screen only when asked (Stephen, 2026-12-12): Tab switches the counter on and off, in the
//!   middle of the view on a soft dark backdrop. The game binds Tab to a developer "Debug" action (Rewired
//!   action 10) that no code in this build reads, so the key is free.
//! - On a controller (Stephen, 2026-12-13) the View/Back button does the same (`[counter]
//!   pad_button`). The game's pad map binds View, L3 and R3 to that same unread Debug action, so
//!   View is Tab's own twin and does nothing else in play; L3 and R3 are the movement sticks'
//!   clicks, easy to press by accident, so they are only options. The pad is read through the
//!   game's Rewired: the joysticks Rewired gave the game's two local input players, each through
//!   its `GamepadTemplate` (one element id for Xbox, PlayStation, Switch and Steam Input pads).
//! - A press of either counts only in this game's focused window, in play: not on the loading
//!   screen, in a menu (text fields exist only there), on the Mods screen or while a Coinfall
//!   draft holds the monarch's input.
//!
//! Reads only: no hooks, no game object of the game's is created, moved or changed.

use crate::coop::{self, invoke_inst, lock, ACS};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::overlay::{self, Anchor};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

pub const ID: &str = "counter";

/// How a count is read.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Src {
    /// A `Kingdom` collection field (`HashSet<T>._count` or `List<T>._size`).
    Field(&'static str),
    /// A `Kingdom` collection behind a property getter (auto-properties: `BeggarCamps`, `dogs`,
    /// `cats`), counted the same way.
    Getter(&'static str),
    /// `_knights` minus the ones tagged "Squire" (a squire is a `Knight` on a "Squire" object).
    KnightsNoSquire,
    /// `_knights` tagged "Squire".
    Squires,
    /// Live objects of an Assembly-CSharp class (`Object.FindObjectsOfType`): units with no set.
    Live(&'static str),
}

/// One counted type: JSON key, source, the prefab tag / live class its icon comes from (None =
/// no icon, JSON only).
struct Kind {
    key: &'static str,
    src: Src,
    icon: Option<Icon>,
}

#[derive(Clone, Copy)]
enum Icon {
    /// `Holder.charactersList` prefab whose GameObject has this tag; without one, the sprite of
    /// the first live unit of the class with that name (copied once).
    Tag(&'static str),
}

/// Screen order (top to bottom / left to right) is this order.
const KINDS: &[Kind] = &[
    Kind { key: "archers", src: Src::Field("_archers"), icon: Some(Icon::Tag("Archer")) },
    Kind { key: "builders", src: Src::Field("_workers"), icon: Some(Icon::Tag("Worker")) },
    Kind { key: "farmers", src: Src::Field("_farmers"), icon: Some(Icon::Tag("Farmer")) },
    Kind { key: "knights", src: Src::KnightsNoSquire, icon: Some(Icon::Tag("Knight")) },
    Kind { key: "squires", src: Src::Squires, icon: Some(Icon::Tag("Squire")) },
    Kind { key: "pikemen", src: Src::Field("_pikemen"), icon: Some(Icon::Tag("Pikeman")) },
    Kind { key: "javelin_throwers", src: Src::Field("_javelinThrowers"), icon: Some(Icon::Tag("JavelinThrower")) },
    Kind { key: "berserkers", src: Src::Field("_berserkers"), icon: Some(Icon::Tag("Berserker")) },
    Kind { key: "ninjas", src: Src::Live("Ninja"), icon: Some(Icon::Tag("Ninja")) },
    Kind { key: "stable_keepers", src: Src::Field("_stableKeepers"), icon: Some(Icon::Tag("StableKeeper")) },
    Kind { key: "vagrants", src: Src::Field("_beggars"), icon: Some(Icon::Tag("Beggar")) },
    Kind { key: "peasants", src: Src::Live("Peasant"), icon: Some(Icon::Tag("Peasant")) },
    Kind { key: "hermits", src: Src::Field("hermits"), icon: None },
    Kind { key: "vagrant_camps", src: Src::Getter("get_BeggarCamps"), icon: None },
    Kind { key: "dogs", src: Src::Getter("get_dogs"), icon: None },
    Kind { key: "cats", src: Src::Getter("get_cats"), icon: None },
];

/// The controller button that shows and hides the counter (`[counter] pad_button`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadButton {
    None,
    /// View / Back / Select (Xbox), Share / Create (PlayStation), - (Switch).
    View,
    /// Left stick click.
    L3,
    /// Right stick click.
    R3,
}

impl PadButton {
    /// A kmp.toml name, any case; None = not a name we know.
    pub fn parse(s: &str) -> Option<PadButton> {
        Some(match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "none" | "off" => PadButton::None,
            "view" | "back" | "select" | "share" | "create" | "minus" => PadButton::View,
            "l3" | "left_stick" | "left_stick_click" => PadButton::L3,
            "r3" | "right_stick" | "right_stick_click" => PadButton::R3,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            PadButton::None => "none",
            PadButton::View => "view",
            PadButton::L3 => "l3",
            PadButton::R3 => "r3",
        }
    }
    /// Rewired `GamepadTemplate` element id (`elementId_center1`, `_leftStickButton`,
    /// `_rightStickButton`).
    pub(crate) fn element_id(self) -> Option<i32> {
        match self {
            PadButton::None => None,
            PadButton::View => Some(14),
            PadButton::L3 => Some(17),
            PadButton::R3 => Some(18),
        }
    }
}

/// Settings from kmp.toml `[counter]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CounterConfig {
    pub enabled: bool,
    pub pad_button: PadButton,
}

impl Default for CounterConfig {
    fn default() -> Self {
        CounterConfig { enabled: true, pad_button: PadButton::View }
    }
}

pub const DEFAULT_TEXT: &str = "\n[counter]\n\
# Villager counter: unit icons with their numbers. Tab, or View/Back on a controller, shows and hides it.\n\
enabled = true\n\
# Controller button for it: \"view\" (View/Back, Share on PlayStation), \"l3\", \"r3\" or \"none\".\n\
pad_button = \"view\"\n";

impl CounterConfig {
    pub fn is_key(k: &str) -> bool {
        k.starts_with("counter.")
    }
    /// Applies one `counter.*` key; false = unknown key or wrong type.
    pub fn apply(&mut self, k: &str, v: &crate::config::Value) -> bool {
        use crate::config::Value;
        match (k, v) {
            ("counter.enabled", Value::Bool(b)) => self.enabled = *b,
            ("counter.pad_button", Value::Str(n)) => match PadButton::parse(n) {
                Some(b) => self.pad_button = b,
                None => return false,
            },
            _ => return false,
        }
        true
    }
}

// ------------------------------------------------------------------ Tab and the pad button

const VK_TAB: i32 = 0x09;
const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;

/// Switched on by Tab, the pad button (or `counter.toggle`), and whether Tab / the pad button was
/// held at the last look.
static SHOWN: AtomicBool = AtomicBool::new(false);
static TAB_HELD: AtomicBool = AtomicBool::new(false);
static PAD_HELD: AtomicBool = AtomicBool::new(false);
/// Presses that switched the counter, and presses ignored (menu, Mods screen, draft, focus).
static PAD_TOGGLES: AtomicU64 = AtomicU64::new(0);
static TAB_TOGGLES: AtomicU64 = AtomicU64::new(0);
static IGNORED: AtomicU64 = AtomicU64::new(0);
/// Last pad read (ms): at most one per `PAD_POLL_MS`, not one per pump call.
static PAD_READ_MS: AtomicU64 = AtomicU64::new(0);
const PAD_POLL_MS: u64 = 10;
/// Test rig (`counter.pad {press}`): the pad button reads as held until this time (ms).
static PAD_FAKE_UNTIL: AtomicU64 = AtomicU64::new(0);
/// Test rig: that faked press skips the focus check (a rig window is never in front).
static PAD_FAKE_ANY_FOCUS: AtomicBool = AtomicBool::new(false);

/// A fresh press of Tab alone in this game's window. Shift+Tab (Steam overlay), Alt+Tab and
/// Ctrl+Tab are not ours, and neither is a Tab still held while the focus comes back.
pub(crate) fn fresh_press(held: bool, was_held: bool, modifier: bool, focused: bool) -> bool {
    held && !was_held && !modifier && focused
}

/// Whether a fresh press (Tab or the pad button) may switch the counter now: in this game's
/// focused window, in play (no loading screen or menu; the game's text fields are all in menus),
/// with neither the Mods screen nor a Coinfall draft up. A press that comes while it may not is
/// dropped, not kept for later.
fn may_toggle(focused: bool, playable: bool, mods_screen: bool, draft: bool) -> bool {
    focused && playable && !mods_screen && !draft
}

/// Why a press now would be ignored (None = it would count).
unsafe fn blocked_why(rt: &Runtime, any_focus: bool) -> Option<String> {
    let (focused, mods, draft) = (any_focus || crate::win::focused(), crate::manager::screen_open(), crate::coinfall::draft_up());
    let not_playable = overlay::not_playable_reason(rt);
    if may_toggle(focused, not_playable.is_none(), mods, draft) {
        return None;
    }
    Some(if !focused {
        "window not focused".into()
    } else if mods {
        "Mods screen".into()
    } else if draft {
        "Coinfall draft".into()
    } else {
        not_playable.unwrap_or_default()
    })
}

/// Switches the counter on or off (None = the other way round) and draws it without waiting for
/// the next view tick. Returns the new state.
fn toggle(on: Option<bool>) -> bool {
    let on = on.unwrap_or(!SHOWN.load(Ordering::Relaxed));
    SHOWN.store(on, Ordering::Relaxed);
    LAST_VIEW_MS.store(0, Ordering::Relaxed);
    on
}

/// One look at Tab and the pad button; a fresh press of either switches the counter if it may.
unsafe fn poll_keys(rt: &Runtime) {
    use crate::win::{focused, key_held};
    let tab = key_held(VK_TAB);
    let tab_was = TAB_HELD.swap(tab, Ordering::Relaxed);
    // Tab: the same focus and modifier check as before.
    let tab_fresh = fresh_press(tab, tab_was, [VK_SHIFT, VK_CONTROL, VK_MENU].iter().any(|k| key_held(*k)), focused());
    let now = crate::win::tick_ms();
    let (mut pad_fresh, mut fake) = (false, false);
    if now.saturating_sub(PAD_READ_MS.load(Ordering::Relaxed)) >= PAD_POLL_MS {
        PAD_READ_MS.store(now, Ordering::Relaxed);
        fake = now < PAD_FAKE_UNTIL.load(Ordering::Relaxed);
        if fake || focused() {
            let pad = fake || cfg().pad_button.element_id().is_some_and(|id| pad_held(rt, id, false).held);
            let pad_was = PAD_HELD.swap(pad, Ordering::Relaxed);
            pad_fresh = fresh_press(pad, pad_was, false, true);
        } else {
            // Another window has the focus: no read (a press would be dropped anyway), and the
            // button counts as held, so one still down when the focus comes back is no press.
            PAD_HELD.store(true, Ordering::Relaxed);
        }
    }
    if !tab_fresh && !pad_fresh {
        return;
    }
    match blocked_why(rt, !tab_fresh && fake && PAD_FAKE_ANY_FOCUS.load(Ordering::Relaxed)) {
        None => {
            toggle(None);
            let c = if pad_fresh { &PAD_TOGGLES } else { &TAB_TOGGLES };
            c.fetch_add(1, Ordering::Relaxed);
        }
        Some(why) => {
            IGNORED.fetch_add(1, Ordering::Relaxed);
            *lock(&LAST_IGNORED) = Some(why);
        }
    }
}

static LAST_IGNORED: Mutex<Option<String>> = Mutex::new(None);

/// What the pad read found: the button held on any pad, and how far the read got.
#[derive(Default)]
pub(crate) struct PadRead {
    pub(crate) held: bool,
    /// (Rewired player, joysticks it owns, (class, hardware name, has a gamepad template, button value) per joystick).
    players: Vec<(i32, Option<usize>, Vec<(String, Option<String>, bool, Option<bool>)>)>,
    error: Option<String>,
}

/// Method `name` with `argc` parameters on `class` or a parent, with a filter for overloads.
unsafe fn find_method(rt: &Runtime, mut class: Ptr, name: &str, argc: u32, ok: impl Fn(Ptr) -> bool) -> Option<Ptr> {
    while !class.is_null() {
        if let Some(m) = rt.methods_named(class, name, argc).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m) && ok(*m)) {
            return Some(m);
        }
        class = (rt.api.il2cpp_class_get_parent)(class);
    }
    None
}

unsafe fn call(rt: &Runtime, obj: Ptr, name: &str, args: &mut [*mut c_void], ok: impl Fn(Ptr) -> bool) -> Option<Ptr> {
    if obj.is_null() {
        return None;
    }
    let m = find_method(rt, (rt.api.il2cpp_object_get_class)(obj), name, args.len() as u32, ok)?;
    rt.invoke(m, obj, args).ok()
}

/// The items of a `List<T>`, a `ReadOnlyCollection<T>` or any list with `Count` / `Item`.
unsafe fn list_of(rt: &Runtime, list: Ptr, max: usize) -> Option<Vec<Ptr>> {
    if list.is_null() {
        return None;
    }
    if let (Some(items), Some(n)) = (rt.get_field::<Ptr>(list, "_items"), rt.get_field::<i32>(list, "_size")) {
        return Some(crate::rules::array_items(rt, items, (n.max(0) as usize).min(max)));
    }
    if let Some(inner) = rt.get_field::<Ptr>(list, "list").filter(|p| !p.is_null()) {
        return list_of(rt, inner, max);
    }
    let n = rt.unbox::<i32>(call(rt, list, "get_Count", &mut [], |_| true)?)?;
    let mut out = Vec::new();
    for mut i in 0..n.clamp(0, max as i32) {
        out.push(call(rt, list, "get_Item", &mut [&mut i as *mut i32 as *mut c_void], |_| true).unwrap_or(std::ptr::null_mut()));
    }
    Some(out)
}

/// Whether gamepad element `element` (a `GamepadTemplate` id) is held on a joystick that Rewired
/// gave one of the game's two local input players (0 and 1: a couch game's two monarchs; one
/// person in an online session). Pads no player owns (a second pad nobody joined with) never
/// count. Each pad is read through its gamepad template, so the id means the same button on
/// every pad Rewired knows; a joystick without that template (a wheel, an unknown device) is
/// skipped.
/// `detail`: also each player's pads with class and hardware name (ctl only, not the 10 ms read).
pub(crate) unsafe fn pad_held(rt: &Runtime, element: i32, detail: bool) -> PadRead {
    let mut r = PadRead::default();
    let Some(players) = rt.call_static("Rewired_Core.dll", "Rewired", "ReInput", "get_players", &mut []).ok().filter(|p| !p.is_null()) else {
        r.error = Some("ReInput.players unreadable (Rewired not up)".into());
        return r;
    };
    // Rewired's own form is `GetTemplate<IGamepadTemplate>()`: the interface first, the class as
    // a fallback, then a look through `Templates` by class name.
    let types: Vec<Ptr> = ["IGamepadTemplate", "GamepadTemplate"].iter().filter_map(|n| rt.class("Assembly-CSharp.dll", "Rewired", n).and_then(|k| rt.type_object(k))).collect();
    if types.is_empty() {
        r.error = Some("Rewired.IGamepadTemplate / GamepadTemplate not found".into());
        return r;
    }
    let int_arg = |m: Ptr| rt.param_type_name(m, 0) == "System.Int32";
    for mut n in 0..2i32 {
        let player = call(rt, players, "GetPlayer", &mut [&mut n as *mut i32 as *mut c_void], int_arg).filter(|p| !p.is_null());
        let helper = player.and_then(|p| rt.get_field::<Ptr>(p, "controllers")).filter(|p| !p.is_null());
        let pads = helper.and_then(|h| call(rt, h, "get_Joysticks", &mut [], |_| true)).and_then(|l| list_of(rt, l, 8));
        let mut seen = Vec::new();
        for pad in pads.iter().flatten().copied().filter(|p| !p.is_null()) {
            let hw = if detail { call(rt, pad, "get_hardwareName", &mut [], |_| true).and_then(|s| rt.read_string(s)) } else { None };
            let by_type = types.iter().find_map(|ty| call(rt, pad, "GetTemplate", &mut [*ty], |m| rt.param_type_name(m, 0) == "System.Type").filter(|p| !p.is_null()));
            let t = by_type.or_else(|| {
                let all = call(rt, pad, "get_Templates", &mut [], |_| true).and_then(|l| list_of(rt, l, 8))?;
                all.into_iter().find(|t| !t.is_null() && rt.class_name_of(*t).ends_with("GamepadTemplate"))
            });
            let mut id = element;
            let el = t.and_then(|t| call(rt, t, "GetElement", &mut [&mut id as *mut i32 as *mut c_void], int_arg)).filter(|p| !p.is_null());
            // The button element implements IControllerTemplateButton explicitly; the same class
            // has an axis `get_value` (a float), so the full name it is.
            let v = el.and_then(|e| call(rt, e, "Rewired.IControllerTemplateButton.get_value", &mut [], |_| true)).and_then(|b| rt.unbox::<u8>(b)).map(|b| b != 0);
            r.held |= v == Some(true);
            if detail {
                seen.push((rt.class_name_of(pad), hw, t.is_some(), v));
            }
        }
        if detail {
            r.players.push((n, pads.as_ref().map(|p| p.len()), seen));
        }
    }
    r
}

unsafe fn pad_json(rt: &Runtime) -> Json {
    let b = cfg().pad_button;
    let mut j = Json::obj()
        .with("button", b.name())
        .with("held", PAD_HELD.load(Ordering::Relaxed))
        .with("pad_toggles", PAD_TOGGLES.load(Ordering::Relaxed))
        .with("tab_toggles", TAB_TOGGLES.load(Ordering::Relaxed))
        .with("ignored", IGNORED.load(Ordering::Relaxed))
        .with("last_ignored", lock(&LAST_IGNORED).clone())
        .with("would_ignore_now", blocked_why(rt, false));
    // The names the read needs, resolved from the classes alone (no pad needed).
    let core = |c: &str| rt.class("Rewired_Core.dll", "Rewired", c);
    let names = Json::obj()
        .with("ReInput.get_players", core("ReInput").and_then(|k| rt.method(k, "get_players", 0)).is_some())
        .with("Player.controllers", core("Player").and_then(|k| rt.field(k, "controllers")).is_some())
        .with("Controller.GetTemplate(Type)", core("Controller").and_then(|k| find_method(rt, k, "GetTemplate", 1, |m| rt.param_type_name(m, 0) == "System.Type")).is_some())
        .with("ControllerTemplate.GetElement(Int32)", core("ControllerTemplate").and_then(|k| find_method(rt, k, "GetElement", 1, |m| rt.param_type_name(m, 0) == "System.Int32")).is_some())
        .with("IGamepadTemplate", rt.class("Assembly-CSharp.dll", "Rewired", "IGamepadTemplate").is_some())
        .with("GamepadTemplate", rt.class("Assembly-CSharp.dll", "Rewired", "GamepadTemplate").is_some());
    j.set("names", names);
    if let Some(id) = b.element_id() {
        let r = pad_held(rt, id, true);
        let players: Vec<Json> = r
            .players
            .iter()
            .map(|(n, count, pads)| {
                let pads: Vec<Json> = pads.iter().map(|(c, hw, t, v)| Json::obj().with("class", c.clone()).with("hardware", hw.clone()).with("gamepad_template", *t).with("value", *v)).collect();
                Json::obj().with("player", *n).with("joysticks", count.map(|c| c as i64)).with("pads", pads)
            })
            .collect();
        j.set("element", id);
        j.set("held_now", r.held);
        j.set("players", players);
        j.set("error", r.error);
    }
    j
}

// ------------------------------------------------------------------ state

#[derive(Clone, Debug, Default)]
struct Snapshot {
    /// (key, count) in KINDS order; None = could not be read.
    counts: Vec<(&'static str, Option<i64>)>,
    /// "solo", "host", "client" or "none" (no kingdom).
    role: &'static str,
    at_ms: u64,
    /// Client: age of the host's counts in ms (None = none received yet / not a client).
    host_age_ms: Option<u64>,
}

// ------------------------------------------------------------------ 2c: counts on the wire

/// Wire format version of the counts message.
const WIRE_V: u8 = 1;
/// A client hides counts older than this (the host sends every second).
pub const STALE_MS: u64 = 5000;

/// `v u8 | n u8 | (key str | count i32, -1 = unknown) * n`. Keys, not indices, so a host and a
/// client with different kind lists still agree on what they share.
fn encode_counts(counts: &[(&'static str, Option<i64>)]) -> Vec<u8> {
    let mut v = vec![WIRE_V, counts.len().min(255) as u8];
    for (k, n) in counts.iter().take(255) {
        v.push(k.len() as u8);
        v.extend_from_slice(k.as_bytes());
        let n = n.map(|n| n.clamp(0, i32::MAX as i64) as i32).unwrap_or(-1);
        v.extend_from_slice(&n.to_le_bytes());
    }
    v
}

/// The counts in KINDS order from a counts message; kinds it does not carry are None. None for a
/// message of another version or a broken one.
fn decode_counts(b: &[u8]) -> Option<Vec<(&'static str, Option<i64>)>> {
    if b.len() < 2 || b[0] != WIRE_V {
        return None;
    }
    let n = b[1] as usize;
    let mut i = 2;
    let mut got: Vec<(&[u8], i32)> = Vec::with_capacity(n);
    for _ in 0..n {
        let l = *b.get(i)? as usize;
        let key = b.get(i + 1..i + 1 + l)?;
        let c = i32::from_le_bytes(b.get(i + 1 + l..i + 5 + l)?.try_into().ok()?);
        got.push((key, c));
        i += 5 + l;
    }
    if i != b.len() {
        return None;
    }
    Some(KINDS.iter().map(|k| (k.key, got.iter().find(|g| g.0 == k.key.as_bytes()).and_then(|g| (g.1 >= 0).then_some(g.1 as i64)))).collect())
}

/// Client: the host's latest counts as a snapshot (counts None until the first message).
fn host_snapshot() -> Snapshot {
    let now = crate::win::tick_ms();
    match crate::modnet::latest_state(ID).and_then(|(b, age)| decode_counts(&b).map(|c| (c, age))) {
        Some((counts, age)) => Snapshot { counts, role: "client", at_ms: now.saturating_sub(age), host_age_ms: Some(age) },
        None => Snapshot { counts: KINDS.iter().map(|x| (x.key, None)).collect(), role: "client", at_ms: now, host_age_ms: None },
    }
}

/// Host: last join generation the counts went out for.
static SENT_GEN: AtomicU64 = AtomicU64::new(u64::MAX);
static SENDS: AtomicU64 = AtomicU64::new(0);

/// Host: sends the counts to every joined client.
fn broadcast(s: &Snapshot) {
    match crate::modnet::send_state(ID, &encode_counts(&s.counts)) {
        Ok(n) if n > 0 => {
            if SENDS.fetch_add(1, Ordering::Relaxed) == 0 {
                info!("counter: first counts sent to {n} client(s)");
            }
        }
        Ok(_) => {}
        Err(e) => warn!("counter: counts not sent: {e:?}"),
    }
}

static SNAP: Mutex<Option<Snapshot>> = Mutex::new(None);
static ON: AtomicBool = AtomicBool::new(false);
static LAST_COUNT_MS: AtomicU64 = AtomicU64::new(0);
static LAST_VIEW_MS: AtomicU64 = AtomicU64::new(0);
static CFG: Mutex<Option<CounterConfig>> = Mutex::new(None);
/// Why nothing is on screen right now (None = shown).
static HIDDEN_WHY: Mutex<Option<String>> = Mutex::new(None);
/// Icon sprites by kind key: GC handle of the Sprite, and where it came from.
static ICONS: Mutex<Vec<(&'static str, usize, String)>> = Mutex::new(Vec::new());

fn cfg() -> CounterConfig {
    lock(&CFG).unwrap_or_default()
}

/// The counter's controller button (Coinfall's reopen button keeps off it).
pub(crate) fn pad_button() -> PadButton {
    cfg().pad_button
}

// ------------------------------------------------------------------ reading the kingdom

/// `Count` of a `HashSet<T>` (`_count`) or `List<T>` (`_size`), read by field name.
unsafe fn coll_count(rt: &Runtime, coll: Ptr) -> Option<i64> {
    if coll.is_null() {
        return None;
    }
    rt.get_field::<i32>(coll, "_count").or_else(|| rt.get_field::<i32>(coll, "_size")).map(|n| n as i64).filter(|n| *n >= 0)
}

/// Live members of a `HashSet<T>` of references: `_slots[i].value` for `i < _lastIndex` with a
/// non-negative hash code. Capped at 4096. None if the layout does not match `_count`.
pub(crate) unsafe fn set_items(rt: &Runtime, set: Ptr) -> Option<Vec<Ptr>> {
    let count = rt.get_field::<i32>(set, "_count")?.max(0) as usize;
    if count == 0 {
        // A set that never held anything has no `_slots` array yet.
        return Some(Vec::new());
    }
    let slots = rt.get_field::<Ptr>(set, "_slots").filter(|p| !p.is_null())?;
    let last = rt.get_field::<i32>(set, "_lastIndex")?.max(0) as usize;
    let len = (rt.api.il2cpp_array_length)(slots) as usize;
    let mut out = Vec::new();
    for i in 0..last.min(len).min(4096) {
        let e = slots as usize + 0x20 + i * 16;
        let hash = *(e as *const i32);
        let v = *((e + 8) as *const Ptr);
        if hash >= 0 && !v.is_null() {
            out.push(v);
        }
    }
    (out.len() == count).then_some(out)
}

unsafe fn find_objects(rt: &Runtime, class: &str) -> Option<Vec<Ptr>> {
    let k = rt.class(ACS, "", class)?;
    let t = rt.type_object(k)?;
    let ok = crate::nplayer::unity_class(rt, "Object")?;
    let m = rt.methods_named(ok, "FindObjectsOfType", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m))?;
    let arr = rt.invoke(m, std::ptr::null_mut(), &mut [t]).ok().filter(|a| !a.is_null())?;
    let n = (rt.api.il2cpp_array_length)(arr) as usize;
    Some((0..n.min(4096)).map(|i| *((arr as usize + 0x20 + i * 8) as *const Ptr)).filter(|p| !p.is_null()).collect())
}

unsafe fn is_squire(rt: &Runtime, comp: Ptr) -> bool {
    let tag = rt.new_string("Squire");
    invoke_inst(rt, comp, "CompareTag", &mut [tag]).ok().and_then(|b| rt.unbox::<u8>(b)) == Some(1)
}

/// The role this game plays: a co-op client's sets are not trusted.
unsafe fn role(rt: &Runtime) -> &'static str {
    if coop::session_active() && coop::CLIENT.load(Ordering::Acquire) {
        return "client";
    }
    let online = rt.call_static(ACS, "", "NetworkBigBoss", "get_IsOnline", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)) == Some(1);
    if online {
        let auth = rt.call_static(ACS, "", "NetworkBigBoss", "get_HasWorldAuth", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)) == Some(1);
        return if auth { "host" } else { "client" };
    }
    "solo"
}

/// (key, count) of every counted kind now: the one reader of the `Kingdom` sets, shared with the
/// threat director's power measure (DIFFICULTY D4).
pub(crate) unsafe fn counts_now(rt: &Runtime) -> Vec<(&'static str, Option<i64>)> {
    read_counts(rt).counts
}

unsafe fn read_counts(rt: &Runtime) -> Snapshot {
    let now = crate::win::tick_ms();
    let Some(k) = coop::kingdom(rt) else {
        return Snapshot { counts: KINDS.iter().map(|x| (x.key, None)).collect(), role: "none", at_ms: now, host_age_ms: None };
    };
    let role = role(rt);
    if role == "client" {
        return host_snapshot();
    }
    let knights = rt.get_field::<Ptr>(k, "_knights").filter(|p| !p.is_null());
    let squires = knights.and_then(|s| set_items(rt, s)).map(|v| v.iter().filter(|c| is_squire(rt, **c)).count() as i64);
    let counts = KINDS
        .iter()
        .map(|x| {
            let n = match x.src {
                // A collection that is still null holds nothing.
                Src::Field(f) => rt.get_field::<Ptr>(k, f).and_then(|c| if c.is_null() { Some(0) } else { coll_count(rt, c) }),
                Src::Getter(m) => invoke_inst(rt, k, m, &mut []).ok().and_then(|c| if c.is_null() { Some(0) } else { coll_count(rt, c) }),
                Src::KnightsNoSquire => knights.and_then(|c| coll_count(rt, c)).map(|n| n - squires.unwrap_or(0)),
                Src::Squires => squires,
                Src::Live(class) => find_objects(rt, class).map(|v| v.len() as i64),
            };
            (x.key, n)
        })
        .collect();
    Snapshot { counts, role, at_ms: now, host_age_ms: None }
}

// ------------------------------------------------------------------ icons

/// A prefab's sprite: `Holder.charactersList` entry whose GameObject has the tag.
pub(crate) unsafe fn prefab_sprite(rt: &Runtime, tag: &str) -> Option<Ptr> {
    let m = coop::singleton(rt, "Managers")?;
    let holder = rt.get_field::<Ptr>(m, "holder").filter(|p| !p.is_null())?;
    let list = rt.get_field::<Ptr>(holder, "charactersList").filter(|p| !p.is_null())?;
    let items = rt.get_field::<Ptr>(list, "_items").filter(|p| !p.is_null())?;
    let n = rt.get_field::<i32>(list, "_size")?.max(0) as usize;
    for i in 0..n.min((rt.api.il2cpp_array_length)(items) as usize) {
        let c = *((items as usize + 0x20 + i * 8) as *const Ptr);
        if c.is_null() {
            continue;
        }
        let Ok(go) = invoke_inst(rt, c, "get_gameObject", &mut []) else { continue };
        let t = invoke_inst(rt, go, "get_tag", &mut []).ok().and_then(|s| rt.read_string(s));
        if t.as_deref() == Some(tag) {
            return renderer_sprite(rt, go);
        }
    }
    None
}

pub(crate) unsafe fn renderer_sprite(rt: &Runtime, go: Ptr) -> Option<Ptr> {
    let sr = crate::nplayer::component(rt, go, "UnityEngine.CoreModule.dll", "UnityEngine", "SpriteRenderer", true).ok()?;
    invoke_inst(rt, sr, "get_sprite", &mut []).ok().filter(|p| !p.is_null())
}

/// The first live unit's current sprite.
unsafe fn live_sprite(rt: &Runtime, class: &str) -> Option<Ptr> {
    for c in find_objects(rt, class)? {
        let Ok(go) = invoke_inst(rt, c, "get_gameObject", &mut []) else { continue };
        if let Some(s) = renderer_sprite(rt, go) {
            return Some(s);
        }
    }
    None
}

// ------------------------------------------------------------------ idle frames

/// Kinds whose prefab sprite is not an idle frame (knight and squire: `slash_2`; pikeman:
/// `defence_16`, the pike levelled), with the first frame of the base controller's stand clip
/// (research/SPRITES.md, the `knight` / `SquireControllerOverride` / `pikeman` / `JavelinThrower`
/// controllers; names checked in the asset census). Archer, builder, farmer, vagrant and peasant
/// prefabs already show an idle frame.
const IDLE_FRAMES: &[(&str, &str)] = &[("Knight", "knight_idle_0"), ("Squire", "squire_idle_0"), ("Pikeman", "pikeman_idle_0"), ("JavelinThrower", "Javeliner_Male_Idle_Defend_Up_Egypt_0")];

/// Icons are at most this many game pixels tall: the knight's idle frame (25), the tallest
/// standing body. A taller frame (a pike or javelin held upright) keeps its bottom rows, so every
/// icon is a standing unit at the same 1:1 scale; the weapon's shaft shows above the head.
pub const MAX_ICON_H: i32 = 25;

/// Loaded sprites with an `IDLE_FRAMES` name: (name, GC handles). Filled by one scan of every
/// loaded `Sprite` the first time such a kind is on screen (the game's sprite atlas API that
/// would look one up by name is stripped from this build).
static IDLE: Mutex<Option<Vec<(&'static str, Vec<usize>)>>> = Mutex::new(None);
/// When [`IDLE`] was last filled, and how soon a scan may run again after its frames died.
static IDLE_SCANNED_MS: AtomicU64 = AtomicU64::new(0);
const IDLE_RESCAN_MS: u64 = 30_000;

unsafe fn scan_idle_frames(rt: &Runtime) -> Vec<(&'static str, Vec<usize>)> {
    let t0 = crate::win::tick_ms();
    let mut out: Vec<(&'static str, Vec<usize>)> = IDLE_FRAMES.iter().map(|f| (f.1, Vec::new())).collect();
    let r = (|| -> Option<usize> {
        let sk = rt.class("UnityEngine.CoreModule.dll", "UnityEngine", "Sprite")?;
        let t = rt.type_object(sk)?;
        let rk = crate::nplayer::unity_class(rt, "Resources")?;
        let m = rt.methods_named(rk, "FindObjectsOfTypeAll", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m))?;
        let arr = rt.invoke(m, std::ptr::null_mut(), &mut [t]).ok().filter(|a| !a.is_null())?;
        let ok = crate::nplayer::unity_class(rt, "Object")?;
        let get_name = rt.method(ok, "get_name", 0)?;
        let n = (rt.api.il2cpp_array_length)(arr) as usize;
        let lens: Vec<usize> = IDLE_FRAMES.iter().map(|f| f.1.encode_utf16().count()).collect();
        for i in 0..n {
            let sp = *((arr as usize + 0x20 + i * 8) as *const Ptr);
            if sp.is_null() {
                continue;
            }
            let Ok(name) = rt.invoke(get_name, sp, &mut []) else { continue };
            if name.is_null() {
                continue;
            }
            // Il2CppString: length i32 at 0x10; only read the text when a length matches.
            let len = *((name as usize + 0x10) as *const i32) as usize;
            if !lens.contains(&len) {
                continue;
            }
            let Some(text) = rt.read_string(name) else { continue };
            if let Some(slot) = out.iter_mut().find(|o| o.0 == text) {
                slot.1.push((rt.api.il2cpp_gchandle_new)(sp, false));
            }
        }
        Some(n)
    })();
    let found: Vec<String> = out.iter().map(|o| format!("{} x{}", o.0, o.1.len())).collect();
    info!("counter: idle frame scan of {:?} loaded sprites took {} ms: {}", r, crate::win::tick_ms().saturating_sub(t0), found.join(", "));
    out
}

/// A loaded sprite by name (one scan of every loaded sprite: about 30 ms, so keep the result).
pub(crate) unsafe fn sprite_named(rt: &Runtime, want: &str) -> Option<Ptr> {
    let sk = rt.class("UnityEngine.CoreModule.dll", "UnityEngine", "Sprite")?;
    let t = rt.type_object(sk)?;
    let rk = crate::nplayer::unity_class(rt, "Resources")?;
    let m = rt.methods_named(rk, "FindObjectsOfTypeAll", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m))?;
    let arr = rt.invoke(m, std::ptr::null_mut(), &mut [t]).ok().filter(|a| !a.is_null())?;
    let get_name = rt.method(crate::nplayer::unity_class(rt, "Object")?, "get_name", 0)?;
    let len = want.encode_utf16().count() as i32;
    for i in 0..(rt.api.il2cpp_array_length)(arr) as usize {
        let sp = *((arr as usize + 0x20 + i * 8) as *const Ptr);
        if sp.is_null() {
            continue;
        }
        let Ok(name) = rt.invoke(get_name, sp, &mut []) else { continue };
        if !name.is_null() && (rt.api.il2cpp_string_length)(name) == len && rt.read_string(name).as_deref() == Some(want) {
            return Some(sp);
        }
    }
    None
}

/// The idle frame for prefab tag `tag`, cut to its pixels and capped at [`MAX_ICON_H`]: when the
/// name exists more than once (`squire_idle_0` does), the candidate with the smallest opaque area
/// (the base unit; the other is a larger variant). None if the tag has no idle entry or nothing
/// was found.
pub(crate) unsafe fn idle_icon(rt: &Runtime, tag: &str) -> Option<(Ptr, String)> {
    let name = IDLE_FRAMES.iter().find(|f| f.0 == tag)?.1;
    let now = crate::win::tick_ms();
    let handles = {
        let mut g = lock(&IDLE);
        // Every frame found last time is gone (unloaded with a scene change): scan again, at most
        // once per IDLE_RESCAN_MS, so a frame that is simply not loaded does not cost a scan per
        // icon rebuild.
        let stale = g.as_ref().is_some_and(|e| {
            let hs = e.iter().find(|e| e.0 == name).map(|e| e.1.as_slice()).unwrap_or(&[]);
            !hs.is_empty() && hs.iter().all(|h| !overlay::alive(rt, (rt.api.il2cpp_gchandle_get_target)(*h)))
        });
        if stale && now.saturating_sub(IDLE_SCANNED_MS.load(Ordering::Relaxed)) >= IDLE_RESCAN_MS {
            for (_, hs) in g.take().unwrap_or_default() {
                for h in hs {
                    (rt.api.il2cpp_gchandle_free)(h);
                }
            }
        }
        if g.is_none() {
            *g = Some(scan_idle_frames(rt));
            IDLE_SCANNED_MS.store(now, Ordering::Relaxed);
        }
        g.as_ref().unwrap().iter().find(|e| e.0 == name).map(|e| e.1.clone()).unwrap_or_default()
    };
    let mut best: Option<(i32, Ptr, [i32; 4])> = None;
    for h in &handles {
        let s = (rt.api.il2cpp_gchandle_get_target)(*h);
        if s.is_null() || !overlay::alive(rt, s) {
            continue;
        }
        match overlay::crop_to_pixels(rt, s, MAX_ICON_H) {
            Ok((c, b)) => {
                let area = b[2] * b[3];
                if best.map(|x| area < x.0).unwrap_or(true) {
                    // The larger candidate's cropped copy is not kept: destroy it, not leak it.
                    if let Some((_, old, _)) = best {
                        overlay::destroy(rt, old);
                    }
                    best = Some((area, c, b));
                } else {
                    overlay::destroy(rt, c);
                }
            }
            Err(e) => warn!("counter: idle frame {name} not cropped ({e})"),
        }
    }
    let (_, c, b) = best?;
    Some((c, format!("idle frame {name} (of {}), cropped to {}x{} at {},{}", handles.len(), b[2], b[3], b[0], b[1])))
}

/// Last time (ms) an icon was looked for and not found, per kind key.
static ICON_MISS: Mutex<Vec<(&'static str, u64)>> = Mutex::new(Vec::new());
/// A missing icon is looked for again at most this often (a miss walks the prefab list and
/// scans the scene for a live unit).
const ICON_RETRY_MS: u64 = 1000;

/// Fills in the icons of the kinds in `want` that are still missing. Prefab sprites are kept
/// for the session; a live unit's sprite is copied once. Only kinds that are on screen are
/// looked for, and a miss is retried at most once per [`ICON_RETRY_MS`].
unsafe fn ensure_icons(rt: &Runtime, want: &[&'static str]) {
    let now = crate::win::tick_ms();
    for k in KINDS {
        let Some(icon) = k.icon else { continue };
        if !want.contains(&k.key) {
            continue;
        }
        if lock(&ICON_MISS).iter().any(|m| m.0 == k.key && now.saturating_sub(m.1) < ICON_RETRY_MS) {
            continue;
        }
        let have = lock(&ICONS).iter().find(|x| x.0 == k.key).map(|x| x.1);
        if let Some(h) = have {
            let s = (rt.api.il2cpp_gchandle_get_target)(h);
            if !s.is_null() && overlay::alive(rt, s) {
                continue;
            }
            (rt.api.il2cpp_gchandle_free)(h);
            lock(&ICONS).retain(|x| x.0 != k.key);
        }
        let Icon::Tag(t) = icon;
        if let Some((icon, note)) = idle_icon(rt, t) {
            let h = (rt.api.il2cpp_gchandle_new)(icon, false);
            info!("counter: icon for {} from {note}", k.key);
            lock(&ICONS).push((k.key, h, note));
            lock(&ICON_MISS).retain(|m| m.0 != k.key);
            continue;
        }
        let (sprite, from) = match prefab_sprite(rt, t) {
            Some(s) => (Some(s), format!("prefab tag {t}")),
            None => (live_sprite(rt, t), format!("live {t}")),
        };
        if let Some(s) = sprite {
            let name = invoke_inst(rt, s, "get_name", &mut []).ok().and_then(|n| rt.read_string(n)).unwrap_or_default();
            // Cut the sprite down to its drawn pixels (the game's frames carry wide margins).
            let (icon, note) = match overlay::crop_to_pixels(rt, s, MAX_ICON_H) {
                Ok((c, b)) => (c, format!("{from}: {name}, cropped to {}x{} at {},{}", b[2], b[3], b[0], b[1])),
                Err(e) => {
                    warn!("counter: icon for {} not cropped ({e}); whole frame", k.key);
                    (s, format!("{from}: {name}, whole frame ({e})"))
                }
            };
            let h = (rt.api.il2cpp_gchandle_new)(icon, false);
            info!("counter: icon for {} from {note}", k.key);
            lock(&ICONS).push((k.key, h, note));
            lock(&ICON_MISS).retain(|m| m.0 != k.key);
        } else {
            let mut miss = lock(&ICON_MISS);
            miss.retain(|m| m.0 != k.key);
            miss.push((k.key, now));
        }
    }
}

fn icon_of(key: &str) -> Option<usize> {
    lock(&ICONS).iter().find(|x| x.0 == key).map(|x| x.1)
}

// ------------------------------------------------------------------ view

/// Gaps in game pixels.
const ICON_DIGIT_GAP: i32 = 1;
const CELL_GAP: i32 = 9;
const ROW_GAP: i32 = 7;
/// Most kinds in one row; more kinds go into more rows of about the same length.
const PER_ROW: usize = 6;

/// Rows shown: kinds with an icon and a count above zero.
fn shown(s: &Snapshot) -> Vec<(&'static str, i64)> {
    KINDS
        .iter()
        .filter(|k| k.icon.is_some())
        .filter_map(|k| s.counts.iter().find(|c| c.0 == k.key).and_then(|c| c.1).filter(|n| *n > 0).map(|n| (k.key, n)))
        .collect()
}

/// Where one cell's icon and number go: measured from the block's top-left corner, in
/// game pixels (x to the right, y down, each the item's own top-left corner).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellPos {
    pub icon: (i32, i32),
    pub text: (i32, i32),
}

/// Lays cells (icon width, icon height, number width) out in reading order, in rows centred over
/// each other, and returns the block's size. Inside a cell the number follows the icon and sits
/// on the row's bottom line.
pub fn layout(cells: &[(i32, i32, i32)], glyph_h: i32) -> (Vec<CellPos>, (i32, i32)) {
    if cells.is_empty() {
        return (Vec::new(), (0, 0));
    }
    let n_rows = cells.len().div_ceil(PER_ROW);
    let per = cells.len().div_ceil(n_rows);
    let cell_w = |c: &(i32, i32, i32)| c.0 + ICON_DIGIT_GAP + c.2;
    let row_w = |r: &[(i32, i32, i32)]| r.iter().map(cell_w).sum::<i32>() + CELL_GAP * (r.len() as i32 - 1);
    let w = cells.chunks(per).map(row_w).max().unwrap_or(0);
    let mut out = Vec::with_capacity(cells.len());
    let mut y = 0;
    for row in cells.chunks(per) {
        let row_h = row.iter().map(|c| c.1.max(glyph_h)).max().unwrap_or(0);
        let mut x = (w - row_w(row)) / 2;
        for c in row {
            out.push(CellPos { icon: (x, y + row_h - c.1), text: (x + c.0 + ICON_DIGIT_GAP, y + row_h - glyph_h) });
            x += cell_w(c) + CELL_GAP;
        }
        y += row_h + ROW_GAP;
    }
    (out, (w, y - ROW_GAP))
}

// ------------------------------------------------------------------ backdrop

/// Full darkness reaches this far past the counts, then fades to nothing over `BACK_FADE`.
const BACK_PAD: i32 = 4;
const BACK_FADE: i32 = 48;
/// Near black, a touch blue like the game's night: the text outline's brown lit up dark scenes.
const BACK_TONE: [u8; 3] = [6, 7, 11];
/// Opacity in the middle (of 255).
const BACK_ALPHA: f32 = 240.0;
/// The block's size is rounded up to this, so a digit more does not mean a new picture.
const BACK_STEP: i32 = 16;

/// Opacity of the backdrop pixel (`x`, `y`) of a `w` x `h` picture: even in the middle, falling
/// off smoothly with the distance from it, 0 on the rim.
fn back_alpha(x: i32, y: i32, w: i32, h: i32) -> u8 {
    let f = BACK_FADE as f32;
    let out = |v: i32, n: i32| (f - (v as f32 + 0.5)).max(v as f32 + 0.5 - (n as f32 - f)).max(0.0);
    let d = (out(x, w).hypot(out(y, h)) / f).min(1.0);
    let t = 1.0 - d;
    (BACK_ALPHA * t * t * (3.0 - 2.0 * t)).round() as u8
}

/// The backdrop on screen: (width, height, GC handle of its Sprite).
static BACK: Mutex<Option<(i32, i32, usize)>> = Mutex::new(None);

/// The backdrop for a `bw` x `bh` block: our own picture, one texel per game pixel. Returns it with its size, and the one it replaces (to be
/// freed once the new one is on screen).
unsafe fn ensure_back(rt: &Runtime, bw: i32, bh: i32) -> Result<(Ptr, i32, i32, Option<Ptr>), String> {
    let up = |v: i32| (v + BACK_STEP - 1) / BACK_STEP * BACK_STEP + 2 * (BACK_PAD + BACK_FADE);
    let (w, h) = (up(bw), up(bh));
    let mut g = lock(&BACK);
    let mut old = None;
    if let Some((ow, oh, hd)) = *g {
        let s = (rt.api.il2cpp_gchandle_get_target)(hd);
        if (ow, oh) == (w, h) && overlay::alive(rt, s) {
            return Ok((s, w, h, None));
        }
        (rt.api.il2cpp_gchandle_free)(hd);
        *g = None;
        old = Some(s);
    }
    let px: Vec<[u8; 4]> = (0..h).flat_map(|y| (0..w).map(move |x| [BACK_TONE[0], BACK_TONE[1], BACK_TONE[2], back_alpha(x, y, w, h)])).collect();
    let s = overlay::sprite_from_soft_pixels(rt, "kmp counter backdrop", w, h, &px)?;
    *g = Some((w, h, (rt.api.il2cpp_gchandle_new)(s, false)));
    Ok((s, w, h, old))
}

unsafe fn draw(rt: &Runtime, s: &Snapshot) {
    let Some((sw, sh)) = overlay::screen_px(rt) else { return };
    let mut cells = Vec::new();
    let mut parts = Vec::new();
    for (key, n) in shown(s) {
        let Some(h) = icon_of(key) else { continue };
        let sprite = (rt.api.il2cpp_gchandle_get_target)(h);
        let Some((iw, ih)) = overlay::sprite_px(rt, sprite) else { continue };
        let text = n.min(9999).to_string();
        cells.push((iw, ih, overlay::text_width(&text)));
        parts.push((key, sprite, text));
    }
    let (pos, (bw, bh)) = layout(&cells, overlay::GLYPH_H);
    let anchor = Anchor::TopLeft;
    let (left, top) = ((sw - bw) / 2, (sh - bh) / 2);
    let mut keep: Vec<String> = Vec::new();
    let mut old_back = None;
    if !cells.is_empty() {
        match ensure_back(rt, bw, bh) {
            Ok((s, w, h, old)) => {
                overlay::backdrop(rt, ID, "back", s, anchor, (sw - w) / 2, (sh - h) / 2);
                keep.push("back".into());
                old_back = old;
            }
            Err(e) => warn!("counter: no backdrop: {e}"),
        }
    }
    for ((key, sprite, text), p) in parts.into_iter().zip(pos) {
        let (ik, tk) = (format!("{key}.icon"), format!("{key}.n"));
        overlay::icon(rt, ID, &ik, sprite, anchor, left + p.icon.0, top + p.icon.1);
        overlay::text(rt, ID, &tk, &text, anchor, left + p.text.0, top + p.text.1);
        keep.push(ik);
        keep.push(tk);
    }
    overlay::retain(rt, ID, &keep);
    if let Some(o) = old_back {
        overlay::free_sprite(rt, o);
    }
}

unsafe fn view_tick(rt: &Runtime) {
    let snap = lock(&SNAP).clone();
    let why = match &snap {
        _ if !cfg().enabled => Some("disabled in kmp.toml [counter]".to_string()),
        None => Some("no counts yet".into()),
        Some(s) if s.role == "none" => Some("no kingdom".into()),
        Some(Snapshot { role: "client", host_age_ms: None, .. }) => Some("co-op client: no counts from the host yet".into()),
        Some(Snapshot { role: "client", host_age_ms: Some(a), .. }) if *a > STALE_MS => Some(format!("co-op client: the host's counts are {a} ms old")),
        Some(_) => overlay::not_playable_reason(rt),
    };
    if let (None, Some(s)) = (&why, &snap) {
        // Also while it is hidden, so the first Tab does not wait for the sprite scan.
        let want: Vec<&'static str> = shown(s).into_iter().map(|(k, _)| k).collect();
        ensure_icons(rt, &want);
    }
    let why = why.or_else(|| (!SHOWN.load(Ordering::Relaxed)).then(|| "waiting for Tab or the pad button".to_string()));
    match (&why, &snap) {
        (None, Some(s)) => {
            if overlay::ready(rt) {
                draw(rt, s);
                overlay::set_visible(rt, ID, true);
            }
        }
        _ => overlay::set_visible(rt, ID, false),
    }
    *lock(&HIDDEN_WHY) = why;
}

// ------------------------------------------------------------------ mod

pub struct CounterMod;

impl crate::mods::Mod for CounterMod {
    fn id(&self) -> &'static str {
        ID
    }
    /// Presentation only. Whether such mods count toward the join check (a player who turned it
    /// off cannot join a host who has it on) is Stephen's call, asked 2026-12-12; until he answers
    /// it counts. To exclude it, return false here: one line. A peer without it is safe either way
    /// (modnet drops and counts MOD_STATE / MOD_RELIABLE for a mod that is not on).
    fn in_handshake(&self) -> bool {
        true
    }
    unsafe fn on_load(&self, cx: &crate::mods::LoadCx) -> Result<crate::mods::Loaded, String> {
        *lock(&CFG) = Some(cx.cfg.counter);
        if !cx.cfg.counter.enabled {
            return Ok(crate::mods::Loaded::Off("disabled in kmp.toml [counter]".into()));
        }
        if !cx.layout_ok {
            return Ok(crate::mods::Loaded::Off("MethodInfo layout check failed".into()));
        }
        ON.store(true, Ordering::Release);
        Ok(crate::mods::Loaded::On)
    }
    unsafe fn on_tick(&self, rt: &Runtime) {
        let now = crate::win::tick_ms();
        poll_keys(rt);
        // Twice per frame (two pump hooks): the view at most every 100 ms, counts once a second.
        // 2c: a peer joined since the last send -> read and send now, not at the next second.
        let gen = crate::modnet::join_gen();
        let joined = SENT_GEN.load(Ordering::Relaxed) != gen;
        let last = LAST_COUNT_MS.load(Ordering::Relaxed);
        if now.saturating_sub(last) >= 1000 || joined {
            LAST_COUNT_MS.store(now, Ordering::Relaxed);
            let s = read_counts(rt);
            // Gate on the kmp session, not the role string: only a kmp host sends.
            if crate::modnet::role() == crate::modnet::Role::Host && s.role != "client" {
                SENT_GEN.store(gen, Ordering::Relaxed);
                broadcast(&s);
            } else {
                SENT_GEN.store(gen, Ordering::Relaxed);
            }
            *lock(&SNAP) = Some(s);
        }
        // A client's view follows the host's latest message, not only the once-a-second read.
        if coop::session_active() && coop::CLIENT.load(Ordering::Acquire) {
            let lv = LAST_VIEW_MS.load(Ordering::Relaxed);
            if now.saturating_sub(lv) >= 100 {
                *lock(&SNAP) = Some(host_snapshot());
            }
        }
        let lv = LAST_VIEW_MS.load(Ordering::Relaxed);
        if now.saturating_sub(lv) >= 100 {
            LAST_VIEW_MS.store(now, Ordering::Relaxed);
            view_tick(rt);
        }
    }
    fn register_commands(&self) {
        crate::ctl::register(crate::ctl::Command { name: "state", main_thread: true, handler: cmd_state, help: "villager counter: counts per unit type (host / single player: read from the Kingdom sets now; co-op client: the host's latest counts, with their age), role, whether it is on screen and why not, icon sources, counts sent (host)" });
        crate::ctl::register(crate::ctl::Command { name: "toggle", main_thread: false, handler: cmd_toggle, help: "{on?}: shows or hides the villager counter at once (no focus, menu or draft check)" });
        crate::ctl::register(crate::ctl::Command { name: "pad", main_thread: true, handler: cmd_pad, help: "{press?: true, any_focus?: true}: the controller button for the counter: the button set, the Rewired names it needs, each local player's pads and the button's value now, toggles and ignored presses; press = the button reads as held for 150 ms, through the same fresh-press and menu/Mods screen/draft/focus checks as a real one (any_focus: all but the focus check, for rig windows that are never in front)" });
    }
}

fn cmd_toggle(req: &Json) -> Json {
    Json::obj().with("ok", true).with("on", toggle(req.bool("on")))
}

fn cmd_pad(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return Json::obj().with("ok", false).with("error", "runtime not up") };
    if req.bool("press") == Some(true) {
        PAD_FAKE_ANY_FOCUS.store(req.bool("any_focus") == Some(true), Ordering::Relaxed);
        // A press starts from a released button (an unfocused window keeps it marked held).
        PAD_HELD.store(false, Ordering::Relaxed);
        PAD_FAKE_UNTIL.store(crate::win::tick_ms() + 150, Ordering::Relaxed);
    }
    unsafe { pad_json(&s.rt).with("ok", true).with("shown", SHOWN.load(Ordering::Relaxed)) }
}

fn cmd_state(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return Json::obj().with("ok", false).with("error", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        let snap = read_counts(rt);
        let mut counts = Json::obj();
        for (k, n) in &snap.counts {
            counts.set(k, *n);
        }
        let shown_now: Vec<Json> = shown(&snap).into_iter().map(|(k, n)| Json::obj().with("kind", k).with("n", n)).collect();
        let icons: Vec<Json> = lock(&ICONS).iter().map(|x| Json::obj().with("kind", x.0).with("from", x.2.clone())).collect();
        let mut j = Json::obj()
            .with("on", ON.load(Ordering::Acquire))
            .with("role", snap.role)
            .with("counts", counts)
            .with("shown", shown_now)
            .with("source", if snap.role == "client" { "host" } else { "local" })
            .with("host_age_ms", snap.host_age_ms)
            .with("sends", SENDS.load(Ordering::Relaxed))
            .with("visible", lock(&HIDDEN_WHY).is_none() && ON.load(Ordering::Acquire))
            .with("hidden_why", lock(&HIDDEN_WHY).clone())
            .with("pad_button", cfg().pad_button.name())
            .with("pad_toggles", PAD_TOGGLES.load(Ordering::Relaxed))
            .with("tab_toggles", TAB_TOGGLES.load(Ordering::Relaxed))
            .with("ignored_presses", IGNORED.load(Ordering::Relaxed))
            .with("icons", icons);
        // What is on screen comes from the last once-a-second read.
        if let Some(d) = lock(&SNAP).clone() {
            let list: Vec<Json> = shown(&d).into_iter().map(|(k, n)| Json::obj().with("kind", k).with("n", n)).collect();
            j.set("drawn", Json::obj().with("age_ms", crate::win::tick_ms().saturating_sub(d.at_ms)).with("shown", list));
        }
        if req.get("probe").is_some() {
            j.set("probe", probe(rt));
        }
        j.set("overlay", overlay::state_json(rt, Some(ID)));
        j
    }
}

/// Bring-up facts for the overlay and counts (`counter.state {probe: true}`).
unsafe fn probe(rt: &Runtime) -> Json {
    let mut j = Json::obj();
    // Font digits (COUNTER.md §5.1).
    if let Some(rk) = crate::nplayer::unity_class(rt, "Resources") {
        if let Some(m) = rt.methods_named(rk, "Load", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)) {
            let f = rt.invoke(m, std::ptr::null_mut(), &mut [rt.new_string("Fonts/Kingdom")]).ok().filter(|p| !p.is_null());
            if let Some(f) = f {
                let dynamic = invoke_inst(rt, f, "get_dynamic", &mut []).ok().and_then(|b| rt.unbox::<u8>(b));
                let size = invoke_inst(rt, f, "get_fontSize", &mut []).ok().and_then(|b| rt.unbox::<i32>(b));
                let fk = (rt.api.il2cpp_object_get_class)(f);
                let has = rt.methods_named(fk, "HasCharacter", 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.Char");
                let mut digits = String::new();
                if let Some(m) = has {
                    for c in "0123456789iIvVxX".encode_utf16() {
                        let mut c = c;
                        let r = rt.invoke(m, f, &mut [&mut c as *mut u16 as *mut c_void]).ok().and_then(|b| rt.unbox::<u8>(b));
                        digits.push(if r == Some(1) { '1' } else { '0' });
                    }
                }
                j.set("font", Json::obj().with("class", rt.class_name_of(f)).with("dynamic", dynamic.map(|b| b != 0)).with("size", size).with("has_0-9iIvVxX", digits));
            } else {
                j.set("font", "Resources.Load(Fonts/Kingdom) null");
            }
        }
    }
    j.set("overlay_probe", overlay::probe_json(rt));
    // Count read cross-check: get_Count vs field.
    if let Some(k) = coop::kingdom(rt) {
        let mut x = Json::obj();
        for f in ["_archers", "_beggars", "_berserkers"] {
            if let Some(c) = rt.get_field::<Ptr>(k, f).filter(|p| !p.is_null()) {
                let via = invoke_inst(rt, c, "get_Count", &mut []).ok().and_then(|b| rt.unbox::<i32>(b));
                x.set(f, Json::obj().with("field", coll_count(rt, c)).with("get_Count", via).with("class", rt.class_name_of(c)));
            }
        }
        j.set("count_check", x);
    }
    // Character prefabs: tag -> sprite facts.
    let mut pre = Vec::new();
    if let Some(m) = coop::singleton(rt, "Managers") {
        if let Some(list) = rt.get_field::<Ptr>(m, "holder").filter(|p| !p.is_null()).and_then(|h| rt.get_field::<Ptr>(h, "charactersList")).filter(|p| !p.is_null()) {
            let items = rt.get_field::<Ptr>(list, "_items").unwrap_or(std::ptr::null_mut());
            let n = rt.get_field::<i32>(list, "_size").unwrap_or(0).max(0) as usize;
            for i in 0..n.min(64) {
                let c = *((items as usize + 0x20 + i * 8) as *const Ptr);
                if c.is_null() {
                    continue;
                }
                let Ok(go) = invoke_inst(rt, c, "get_gameObject", &mut []) else { continue };
                let tag = invoke_inst(rt, go, "get_tag", &mut []).ok().and_then(|s| rt.read_string(s));
                let sp = renderer_sprite(rt, go);
                pre.push(Json::obj().with("class", rt.class_name_of(c)).with("tag", tag).with("sprite", sp.map(|s| overlay::sprite_json(rt, s))));
            }
        }
    }
    j.set("prefabs", pre);
    for c in ["Beggar", "Peasant"] {
        j.set(&format!("live_{c}"), live_sprite(rt, c).map(|s| overlay::sprite_json(rt, s)));
    }
    j
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_centred_and_share_a_bottom_line() {
        // 12x20 icon + 5 wide number, 10x16 icon + 9 wide number: one row, 18 + 9 + 20 wide.
        let (p, size) = layout(&[(12, 20, 5), (10, 16, 9)], 7);
        assert_eq!(size, (47, 20));
        assert_eq!(p[0], CellPos { icon: (0, 0), text: (13, 13) });
        assert_eq!(p[1], CellPos { icon: (27, 4), text: (38, 13) });
        // Seven kinds: 4 + 3, not 6 + 1; the shorter row sits in the middle.
        let (p, size) = layout(&[(12, 20, 5); 7], 7);
        assert_eq!(size, (4 * 18 + 3 * CELL_GAP, 2 * 20 + ROW_GAP));
        assert_eq!(p[3].icon.1, 0);
        assert_eq!(p[4].icon, ((18 + CELL_GAP) / 2, 20 + ROW_GAP));
        assert_eq!(layout(&[], 7), (Vec::new(), (0, 0)));
    }

    #[test]
    fn the_backdrop_is_even_inside_and_gone_at_the_rim() {
        let (w, h) = (180, 140);
        assert_eq!(back_alpha(w / 2, h / 2, w, h), BACK_ALPHA as u8);
        assert_eq!(back_alpha(BACK_FADE, BACK_FADE, w, h), BACK_ALPHA as u8, "the counts' corner is fully dark");
        for x in 0..w {
            assert!(back_alpha(x, 0, w, h) <= 1 && back_alpha(x, h - 1, w, h) <= 1);
        }
        for y in 0..h {
            assert!(back_alpha(0, y, w, h) <= 1 && back_alpha(w - 1, y, w, h) <= 1);
        }
        // Falls off without a step anyone could see as an edge, the same on both sides.
        for x in 1..=w / 2 {
            let (a, b) = (back_alpha(x - 1, h / 2, w, h) as i32, back_alpha(x, h / 2, w, h) as i32);
            assert!(b >= a && b - a <= 10, "{x}: {a} -> {b}");
            assert_eq!(b, back_alpha(w - 1 - x, h / 2, w, h) as i32);
        }
    }

    #[test]
    fn config_keys() {
        use crate::config::Value;
        let mut c = CounterConfig::default();
        assert!(c.apply("counter.enabled", &Value::Bool(false)));
        assert!(!c.enabled);
        assert!(!c.apply("counter.enabled", &Value::Int(1)));
        assert!(!c.apply("counter.size", &Value::Int(1)));
    }

    #[test]
    fn the_pad_button_is_view_unless_kmp_toml_names_another() {
        use crate::config::Value;
        let mut c = CounterConfig::default();
        assert_eq!(c.pad_button, PadButton::View);
        assert_eq!(c.pad_button.element_id(), Some(14), "GamepadTemplate.elementId_center1");
        for (name, b, id) in [("none", PadButton::None, None), ("R3", PadButton::R3, Some(18)), ("left stick", PadButton::L3, Some(17)), ("Back", PadButton::View, Some(14)), ("share", PadButton::View, Some(14))] {
            assert!(c.apply("counter.pad_button", &Value::Str(name.into())), "{name}");
            assert_eq!((c.pad_button, c.pad_button.element_id()), (b, id), "{name}");
            assert_eq!(PadButton::parse(b.name()), Some(b), "names round-trip");
        }
        // An unknown name or a wrong type is refused and the button stays as it was.
        assert!(!c.apply("counter.pad_button", &Value::Str("start".into())), "Start opens the game's menu");
        assert!(!c.apply("counter.pad_button", &Value::Str("a".into())), "A pays");
        assert!(!c.apply("counter.pad_button", &Value::Bool(false)));
        assert_eq!(c.pad_button, PadButton::View);
    }

    #[test]
    fn a_press_counts_only_in_play_in_our_window() {
        assert!(may_toggle(true, true, false, false));
        assert!(!may_toggle(false, true, false, false), "another window has the focus");
        assert!(!may_toggle(true, false, false, false), "loading screen or a menu");
        assert!(!may_toggle(true, true, true, false), "the Mods screen");
        assert!(!may_toggle(true, true, false, true), "a Coinfall draft holds the input");
        // The pad uses the same fresh-press edge as Tab: a held button switches once.
        assert!(fresh_press(true, false, false, true));
        assert!(!fresh_press(true, true, false, true));
    }

    #[test]
    fn only_a_fresh_tab_alone_in_our_window_counts() {
        assert!(fresh_press(true, false, false, true));
        assert!(!fresh_press(true, true, false, true), "held, not pressed again");
        assert!(!fresh_press(true, false, true, true), "Shift+Tab is the Steam overlay");
        assert!(!fresh_press(true, false, false, false), "another window has the focus");
        assert!(!fresh_press(false, true, false, true));
    }

    #[test]
    fn counts_roundtrip_by_key() {
        let mut counts: Vec<(&'static str, Option<i64>)> = KINDS.iter().map(|k| (k.key, Some(0))).collect();
        counts[0].1 = Some(7);
        counts[3].1 = None;
        counts[10].1 = Some(123_456);
        let b = encode_counts(&counts);
        assert_eq!(decode_counts(&b).unwrap(), counts);
        // A host that only knows some keys (or in another order): the rest are None.
        let part = encode_counts(&[("vagrants", Some(4)), ("archers", Some(2)), ("future_kind", Some(9))]);
        let d = decode_counts(&part).unwrap();
        assert_eq!(d.len(), KINDS.len());
        assert_eq!(d.iter().find(|c| c.0 == "archers").unwrap().1, Some(2));
        assert_eq!(d.iter().find(|c| c.0 == "vagrants").unwrap().1, Some(4));
        assert_eq!(d.iter().find(|c| c.0 == "builders").unwrap().1, None);
        // Other version, truncated, trailing bytes: refused.
        let mut v2 = b.clone();
        v2[0] = 2;
        assert!(decode_counts(&v2).is_none());
        assert!(decode_counts(&b[..b.len() - 1]).is_none());
        let mut long = b.clone();
        long.push(0);
        assert!(decode_counts(&long).is_none());
        assert!(decode_counts(&[]).is_none());
        // The whole message fits a MOD_STATE datagram with room to spare.
        assert!(b.len() + 1 + ID.len() < kmp_net::validate::MAX_MOD_STATE / 2);
    }

    #[test]
    fn only_positive_counts_with_an_icon_are_shown() {
        let s = Snapshot { counts: vec![("archers", Some(3)), ("builders", Some(0)), ("peasants", None), ("vagrants", Some(2)), ("dogs", Some(1))], role: "solo", at_ms: 0, host_age_ms: None };
        assert_eq!(shown(&s), vec![("archers", 3), ("vagrants", 2)]);
    }
}
