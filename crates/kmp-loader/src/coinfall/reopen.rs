//! Minimize and reopen (Stephen, 2026-12-13): the game is never paused for a draft, so a player in
//! trouble puts it away at once and has the monarch back. Sprint (as before), the reopen control
//! and danger minimize it; the reopen control brings the same screen back, with the same cards,
//! choice and mode. A badge in the top-left corner says how many screens wait.
//!
//! - **Keyboard:** `[coinfall] reopen_key`, default E. The game's keyboard maps use A/D/W/S, the
//!   arrows, Shift, Esc, Enter, Space and Tab (P1) and H/J/K/G/U, right Shift and the backtick
//!   (couch P2); its only other key read is Ctrl+F12 (bug report). E is in none of them and sits
//!   next to the P1 keys. Those keys and F12 are refused as a setting.
//! - **Pad:** `[coinfall] reopen_pad`, default R3 (right stick click). The game's pad map binds
//!   View, L3 and R3 to its unread Debug action and nothing else; View is the villager counter's,
//!   and the right stick only repeats the left stick's movement, so few players hold it while
//!   riding and R3 is the harder one to press by accident. Read through the game's own Rewired
//!   gamepad template, like the counter's button (`counter::pad_held`). The counter's own button
//!   is never read here: when both name the same button, the counter keeps it.
//! - **Danger:** greed coming within the game's own builder flee range of the monarch (`Worker.
//!   fleeRange` inside the borders, `fleeRangeOutsideKingdom` outside: 5 and 10 units in code,
//!   read from a live builder when there is one), and coins or gems leaving the purse while the
//!   draft is open (a greed hit knocks them out of the bag; the draft's own prices are taken off
//!   first), and the crown leaving the monarch's head (a hit on an empty purse). Dusk puts the
//!   draft away as before.

use crate::coop::lock;
use crate::counter::{self, PadButton};
use crate::il2cpp::Runtime;
use crate::json::Json;
use crate::win::tick_ms;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

// ------------------------------------------------------------------ settings (pure)

pub const DEFAULT_KEY: Option<i32> = Some(0x45); // E
pub const DEFAULT_PAD: PadButton = PadButton::R3;

/// Keys the game binds in play (both keyboard layouts), and F12 (Steam's screenshot, the game's
/// Ctrl+F12 bug report).
const TAKEN: &[&str] = &["a", "d", "w", "s", "h", "j", "k", "g", "u", "f12"];

/// A `reopen_key` name: one letter or digit, or F1..F11; "none" = no key. None = not a key we take.
pub fn parse_key(s: &str) -> Option<Option<i32>> {
    let s = s.trim().to_ascii_lowercase();
    if s == "none" || s == "off" {
        return Some(None);
    }
    if TAKEN.contains(&s.as_str()) {
        return None;
    }
    let b = s.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) {
        return Some(Some(b[0].to_ascii_uppercase() as i32));
    }
    let n: i32 = s.strip_prefix('f')?.parse().ok()?;
    (1..=11).contains(&n).then_some(Some(0x70 + n - 1))
}

pub fn key_name(vk: Option<i32>) -> String {
    match vk {
        None => "none".into(),
        Some(v) if (0x70..=0x7A).contains(&v) => format!("F{}", v - 0x70 + 1),
        Some(v) => ((v as u8) as char).to_string(),
    }
}

/// What the badge says about the controls: the key and the button, the ones that are set.
pub fn controls_label(key: Option<i32>, pad: PadButton) -> String {
    let pad = match pad {
        PadButton::None => None,
        PadButton::View => Some("VIEW"),
        PadButton::L3 => Some("L3"),
        PadButton::R3 => Some("R3"),
    };
    [key.map(|k| key_name(Some(k))), pad.map(String::from)].into_iter().flatten().collect::<Vec<_>>().join("/")
}

// ------------------------------------------------------------------ danger (pure)

/// How close greed may come, in world units: inside the borders and outside them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ranges {
    pub home: f32,
    pub open: f32,
    /// Read from a live builder (false = the code's own defaults).
    pub live: bool,
}

/// `Worker.fleeRange` / `fleeRangeOutsideKingdom` as written in the game's code.
pub const CODE_RANGES: Ranges = Ranges { home: 5.0, open: 10.0, live: false };

/// The nearest greed to the monarch at `x`, and whether it is within the range for where the
/// monarch stands.
pub fn nearest(x: f32, home: bool, r: Ranges, greed: &[f32]) -> Option<(f32, bool)> {
    let d = greed.iter().map(|g| (g - x).abs()).fold(f32::INFINITY, f32::min);
    d.is_finite().then_some((d, d <= if home { r.home } else { r.open }))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Danger {
    Greed,
    Purse,
    Crown,
}

impl Danger {
    pub fn name(self) -> &'static str {
        match self {
            Danger::Greed => "greed came close",
            Danger::Purse => "coins lost",
            Danger::Crown => "crown knocked off",
        }
    }
}

/// Watches an open draft for danger. Edges only: greed already close when the player opened it
/// on purpose do not shut it again; greed that come close afterwards do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Guard {
    near: bool,
    purse: Option<(u32, u32)>,
    crown: Option<bool>,
}

impl Guard {
    pub fn arm(near: bool, purse: (u32, u32), crown: Option<bool>) -> Guard {
        Guard { near, purse: Some(purse), crown }
    }
    /// The draft took its own price: that is not a loss.
    pub fn rebase(&mut self, purse: (u32, u32)) {
        self.purse = Some(purse);
    }
    /// One look. `near` = None when the greed were not looked at this time; `crown` = None when
    /// it could not be read.
    pub fn step(&mut self, near: Option<bool>, purse: (u32, u32), crown: Option<bool>) -> Option<Danger> {
        let lost = self.purse.is_some_and(|p| purse.0 < p.0 || purse.1 < p.1);
        self.purse = Some(purse);
        let knocked = self.crown == Some(true) && crown == Some(false);
        if crown.is_some() {
            self.crown = crown;
        }
        let came = near.is_some_and(|n| n && !self.near);
        if let Some(n) = near {
            self.near = n;
        }
        if knocked {
            Some(Danger::Crown)
        } else if came {
            Some(Danger::Greed)
        } else if lost {
            Some(Danger::Purse)
        } else {
            None
        }
    }
}

// ------------------------------------------------------------------ the world (main thread)

static RANGES: Mutex<Option<Ranges>> = Mutex::new(None);
static RANGES_TRIED_MS: AtomicU64 = AtomicU64::new(0);
const RANGES_RETRY_MS: u64 = 5000;

/// The builders' flee ranges, from a live builder once one is seen.
unsafe fn ranges(rt: &Runtime) -> Ranges {
    if let Some(r) = *lock(&RANGES) {
        return r;
    }
    let now = tick_ms();
    if now.saturating_sub(RANGES_TRIED_MS.swap(now, Ordering::Relaxed)) >= RANGES_RETRY_MS {
        let live = crate::rules::find_objects(rt, "Worker").into_iter().find_map(|w| Some((rt.get_field::<f32>(w, "fleeRange")?, rt.get_field::<f32>(w, "fleeRangeOutsideKingdom")?)));
        if let Some((home, open)) = live.filter(|(a, b)| *a > 0.0 && *b > 0.0) {
            let r = Ranges { home, open, live: true };
            info!("coinfall: danger ranges from a live builder: {home} inside the borders, {open} outside");
            *lock(&RANGES) = Some(r);
            return r;
        }
    }
    CODE_RANGES
}

/// What the last look at the greed found: (nearest distance, range used, close).
static LAST_LOOK: Mutex<Option<(f32, f32, bool)>> = Mutex::new(None);

/// Whether greed are within range of the local monarch now (one scene search).
pub unsafe fn greed_near(rt: &Runtime) -> bool {
    let Some(x) = crate::debug::local_monarch(rt).and_then(|m| crate::debug::position(rt, m)).map(|p| p[0]) else { return false };
    let home = super::game::at_home(rt);
    let r = ranges(rt);
    let xs: Vec<f32> = crate::rules::find_objects(rt, "Enemy")
        .into_iter()
        .filter(|e| crate::debug::call_bool(rt, *e, "get_IsDespawning") != Some(true))
        .filter_map(|e| crate::debug::position(rt, e).map(|p| p[0]))
        .collect();
    let found = nearest(x, home, r, &xs);
    *lock(&LAST_LOOK) = found.map(|(d, n)| (d, if home { r.home } else { r.open }, n));
    found.is_some_and(|f| f.1)
}

// ------------------------------------------------------------------ the reopen control

static KEY_HELD: AtomicBool = AtomicBool::new(true);
static PAD_HELD: AtomicBool = AtomicBool::new(true);
static PAD_READ_MS: AtomicU64 = AtomicU64::new(0);
const PAD_POLL_MS: u64 = 20;
/// Test rig (`press {reopen}`): the control reads as held until this time, through the same edge
/// and checks; `any_focus` skips only the focus check (a rig window is never in front).
static FAKE_UNTIL: AtomicU64 = AtomicU64::new(0);
static FAKE_ANY_FOCUS: AtomicBool = AtomicBool::new(false);
/// The test press was already taken (one press per `fake`).
static FAKE_TAKEN: AtomicBool = AtomicBool::new(false);
static PRESSES: AtomicU64 = AtomicU64::new(0);
static IGNORED: AtomicU64 = AtomicU64::new(0);
static LAST_IGNORED: Mutex<Option<String>> = Mutex::new(None);
static SAME_AS_COUNTER: AtomicBool = AtomicBool::new(false);

const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;

pub fn fake(ms: u64, any_focus: bool) {
    FAKE_ANY_FOCUS.store(any_focus, Ordering::Relaxed);
    FAKE_TAKEN.store(false, Ordering::Relaxed);
    FAKE_UNTIL.store(tick_ms() + ms, Ordering::Relaxed);
}

/// Nothing to reopen or minimize: no reads, and a key still down later is no press.
pub fn disarm() {
    KEY_HELD.store(true, Ordering::Relaxed);
    PAD_HELD.store(true, Ordering::Relaxed);
}

/// A fresh press of the reopen key or button that counts now: in this game's focused window, in
/// play, not on the Mods screen. Returns what was pressed.
pub unsafe fn pressed(rt: &Runtime, key: Option<i32>, pad: PadButton) -> Option<&'static str> {
    use crate::win::{focused, key_held};
    let now = tick_ms();
    let fake = now < FAKE_UNTIL.load(Ordering::Relaxed);
    let focus = focused();
    let k = key.is_some_and(|vk| focus && key_held(vk) && ![VK_CONTROL, VK_MENU].iter().any(|m| key_held(*m)));
    let key_fresh = counter::fresh_press(k, KEY_HELD.swap(k, Ordering::Relaxed), false, true);
    let same = pad != PadButton::None && pad == counter::pad_button();
    if SAME_AS_COUNTER.swap(same, Ordering::Relaxed) != same && same {
        warn!("coinfall: reopen_pad is the villager counter's button too; the counter keeps it");
    }
    // The test press has its own edge: one press each, whatever the pad and the focus do.
    let fake_fresh = fake && !FAKE_TAKEN.swap(true, Ordering::Relaxed);
    let mut pad_fresh = false;
    if now.saturating_sub(PAD_READ_MS.load(Ordering::Relaxed)) >= PAD_POLL_MS {
        PAD_READ_MS.store(now, Ordering::Relaxed);
        if focus {
            let p = !same && pad.element_id().is_some_and(|id| counter::pad_held(rt, id, false).held);
            pad_fresh = counter::fresh_press(p, PAD_HELD.swap(p, Ordering::Relaxed), false, true);
        } else {
            // Another window has the focus: no read, and a button still down when it comes back
            // is no press.
            PAD_HELD.store(true, Ordering::Relaxed);
        }
    }
    let pad_fresh = pad_fresh || fake_fresh;
    if !key_fresh && !pad_fresh {
        return None;
    }
    let any_focus = !key_fresh && fake_fresh && FAKE_ANY_FOCUS.load(Ordering::Relaxed);
    let why = if !(focus || any_focus) {
        Some("window not focused".to_string())
    } else if crate::manager::screen_open() {
        Some("Mods screen".into())
    } else {
        crate::overlay::not_playable_reason(rt)
    };
    if let Some(w) = why {
        IGNORED.fetch_add(1, Ordering::Relaxed);
        *lock(&LAST_IGNORED) = Some(w);
        return None;
    }
    PRESSES.fetch_add(1, Ordering::Relaxed);
    Some(if key_fresh { "reopen key" } else if fake_fresh { "reopen (test press)" } else { "reopen button" })
}

pub fn json(key: Option<i32>, pad: PadButton) -> Json {
    let look = *lock(&LAST_LOOK);
    let r = (*lock(&RANGES)).unwrap_or(CODE_RANGES);
    Json::obj()
        .with("key", key_name(key))
        .with("pad", pad.name())
        .with("pad_is_counters", SAME_AS_COUNTER.load(Ordering::Relaxed))
        .with("presses", PRESSES.load(Ordering::Relaxed))
        .with("ignored", IGNORED.load(Ordering::Relaxed))
        .with("last_ignored", lock(&LAST_IGNORED).clone())
        .with("ranges", Json::obj().with("home", r.home as f64).with("open", r.open as f64).with("live", r.live))
        .with("last_look", look.map(|(d, r, n)| Json::obj().with("nearest", d as f64).with("range", r as f64).with("near", n)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reopen_key_is_e_unless_kmp_toml_names_another_free_key() {
        assert_eq!(DEFAULT_KEY, parse_key("e").unwrap());
        assert_eq!(parse_key(" Q "), Some(Some(0x51)));
        assert_eq!(parse_key("7"), Some(Some(0x37)));
        assert_eq!(parse_key("F5"), Some(Some(0x74)));
        assert_eq!(parse_key("none"), Some(None));
        // The game's own keys, F12 and nonsense are refused.
        for k in ["a", "D", "w", "s", "h", "j", "k", "g", "u", "f12", "f13", "tab", "shift", "", "ee"] {
            assert_eq!(parse_key(k), None, "{k}");
        }
        assert_eq!(key_name(Some(0x74)), "F5");
        assert_eq!(key_name(Some(0x45)), "E");
        assert_eq!(controls_label(Some(0x45), PadButton::R3), "E/R3");
        assert_eq!(controls_label(None, PadButton::R3), "R3");
        assert_eq!(controls_label(Some(0x45), PadButton::None), "E");
        assert_eq!(controls_label(None, PadButton::None), "");
    }

    #[test]
    fn greed_count_as_close_by_the_builders_flee_range() {
        let r = CODE_RANGES;
        assert_eq!(nearest(0.0, true, r, &[]), None);
        assert_eq!(nearest(0.0, true, r, &[-30.0, 6.0]), Some((6.0, false)), "6 inside the walls is not close");
        assert_eq!(nearest(0.0, false, r, &[-30.0, 6.0]), Some((6.0, true)), "6 in the open is");
        assert_eq!(nearest(10.0, true, r, &[5.0, 40.0]), Some((5.0, true)));
    }

    #[test]
    fn danger_minimizes_on_its_edge_only() {
        const C: Option<bool> = Some(true);
        let mut g = Guard::arm(false, (10, 0), C);
        assert_eq!(g.step(None, (10, 0), C), None);
        assert_eq!(g.step(Some(false), (10, 0), C), None);
        assert_eq!(g.step(Some(true), (10, 0), C), Some(Danger::Greed), "greed came close");
        assert_eq!(g.step(Some(true), (10, 0), C), None, "still close: once");
        // Opened on purpose with greed close: no minimize until they leave and come back.
        let mut g = Guard::arm(true, (10, 0), C);
        assert_eq!(g.step(Some(true), (10, 0), C), None);
        assert_eq!(g.step(Some(false), (10, 0), C), None);
        assert_eq!(g.step(Some(true), (10, 0), C), Some(Danger::Greed));
        // Coins knocked out of the bag; the draft's own price is not a loss; more coins are not.
        let mut g = Guard::arm(false, (10, 1), C);
        assert_eq!(g.step(None, (12, 1), C), None);
        g.rebase((10, 1));
        assert_eq!(g.step(None, (10, 1), C), None);
        assert_eq!(g.step(None, (7, 1), C), Some(Danger::Purse));
        assert_eq!(g.step(None, (7, 1), C), None);
        assert_eq!(g.step(None, (7, 0), C), Some(Danger::Purse), "a gem too");
        // A hit on an empty purse knocks the crown off, with greed close since before the open.
        let mut g = Guard::arm(true, (0, 0), C);
        assert_eq!(g.step(Some(true), (0, 0), None), None, "unreadable: no change");
        assert_eq!(g.step(Some(true), (0, 0), Some(false)), Some(Danger::Crown));
        assert_eq!(g.step(Some(true), (0, 0), Some(false)), None);
        // Opened without a crown (picked up later, then lost again).
        let mut g = Guard::arm(false, (0, 0), Some(false));
        assert_eq!(g.step(None, (0, 0), Some(true)), None);
        assert_eq!(g.step(None, (0, 0), Some(false)), Some(Danger::Crown));
    }
}
