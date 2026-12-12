//! Core `players` service (docs/design/ECOSYSTEM.md 2.2 and R4a), usable solo.
//!
//! - `count()`: the player count N. 1 in single player and whenever no source is registered; the
//!   multiplayer mod registers itself as the source (a host with caught-up clients: 1 + caught).
//! - `list()`: each counted slot with its monarch (main thread).
//! - `count_changed`: subscribers called on the main thread when the polled count changes.
//! - `wave_factor(category)`: the player-count wave factor `Nf_c(N)` from `[difficulty]`, the maths
//!   that used to live in rules.rs (moved unchanged). `coop-rules` applies it to vanilla waves.

use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::Mutex;

// ------------------------------------------------------------------ wave factor (pure)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cat {
    Regular,
    Boss,
    Stealer,
    /// Not scaled (`EnemyType.Object`, or a name we could not resolve).
    Other,
}

pub const REGULAR_TYPES: [&str; 8] = ["TrollWeak", "TrollMedium", "ToughTroll", "Ogre", "Squid", "Knight", "Archer", "Lurker"];
pub const BOSS_TYPES: [&str; 4] = ["Boss", "KillerBoss", "GauntletBoss", "Crusher"];
pub const STEALER_TYPES: [&str; 2] = ["Stealer", "BossWithStealer"];

pub fn category_of_name(name: &str) -> Cat {
    if REGULAR_TYPES.contains(&name) {
        Cat::Regular
    } else if BOSS_TYPES.contains(&name) {
        Cat::Boss
    } else if STEALER_TYPES.contains(&name) {
        Cat::Stealer
    } else {
        Cat::Other
    }
}

/// The `[difficulty]` section (kmp.toml), as the wave factor reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Difficulty {
    pub enabled: bool,
    /// Player count that plays vanilla waves (vanilla co-op = 2).
    pub baseline_players: i64,
    pub wave_per_extra_player: f64,
    pub boss_per_extra_player: f64,
    pub stealer_per_extra_player: f64,
    /// Cap on any factor.
    pub max_multiplier: f64,
}

impl Difficulty {
    /// The kmp.toml defaults (RULES §4).
    pub const DEFAULT: Difficulty = Difficulty { enabled: true, baseline_players: 2, wave_per_extra_player: 0.25, boss_per_extra_player: 0.15, stealer_per_extra_player: 0.0, max_multiplier: 2.0 };
}

impl Default for Difficulty {
    fn default() -> Self {
        Difficulty::DEFAULT
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Factors {
    pub regular: f64,
    pub boss: f64,
    pub stealer: f64,
}

/// Wave factors for `players` (host included). Exactly 1.0 at or below the baseline or with
/// difficulty off; `max_multiplier` caps every factor.
pub fn factors(c: &Difficulty, players: i64) -> Factors {
    let extra = (players - c.baseline_players).max(0) as f64;
    if !c.enabled || extra == 0.0 {
        return Factors { regular: 1.0, boss: 1.0, stealer: 1.0 };
    }
    let cap = c.max_multiplier.clamp(1.0, 10.0);
    let f = |per: f64| (1.0 + per.clamp(0.0, 5.0) * extra).min(cap);
    Factors { regular: f(c.wave_per_extra_player), boss: f(c.boss_per_extra_player), stealer: f(c.stealer_per_extra_player) }
}

pub fn factor_for(f: &Factors, cat: Cat) -> f64 {
    match cat {
        Cat::Regular => f.regular,
        Cat::Boss => f.boss,
        Cat::Stealer => f.stealer,
        Cat::Other => 1.0,
    }
}

// ------------------------------------------------------------------ the service

/// One counted player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerSlot {
    /// Global slot: 0 = host (or the solo player), 1 = the game's P2, 2+ = kmp extra players.
    pub slot: u8,
    /// The slot's `Player` object, when it exists.
    pub monarch: Option<usize>,
}

/// A monarch this game instance shows (on a co-op client too, unlike the counted list).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeenPlayer {
    /// Global slot, as in [`PlayerSlot`].
    pub slot: u8,
    /// The `Player` object.
    pub monarch: usize,
    /// This instance's own monarch.
    pub local: bool,
}

/// Who feeds the count: a mod's functions (called without any service lock held).
#[derive(Clone, Copy)]
pub struct Source {
    pub owner: &'static str,
    pub count: fn() -> usize,
    /// Main thread only.
    pub list: unsafe fn(&Runtime) -> Vec<PlayerSlot>,
    /// Main thread only: every monarch this instance shows (host and clients alike).
    pub seen: unsafe fn(&Runtime) -> Vec<SeenPlayer>,
}

pub type CountChanged = fn(old: usize, new: usize);

pub struct Players {
    source: Mutex<Option<Source>>,
    difficulty: Mutex<Difficulty>,
    /// Test override for the count the wave factor uses (0 = live count): `rules force_n`, `wavecalc`.
    wave_override: AtomicI64,
    /// Count at the last poll (0 = never polled).
    last: AtomicUsize,
    subscribers: Mutex<Vec<CountChanged>>,
}

impl Players {
    pub const fn new() -> Players {
        Players { source: Mutex::new(None), difficulty: Mutex::new(Difficulty::DEFAULT), wave_override: AtomicI64::new(0), last: AtomicUsize::new(0), subscribers: Mutex::new(Vec::new()) }
    }

    pub fn set_source(&self, s: Source) {
        *self.source.lock().unwrap_or_else(|p| p.into_inner()) = Some(s);
    }

    pub fn clear_source(&self) {
        *self.source.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    pub fn source_owner(&self) -> Option<&'static str> {
        self.source.lock().unwrap_or_else(|p| p.into_inner()).map(|s| s.owner)
    }

    fn source(&self) -> Option<Source> {
        *self.source.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The player count N (>= 1).
    pub fn count(&self) -> usize {
        self.source().map(|s| (s.count)()).unwrap_or(1).max(1)
    }

    /// Every counted slot. Main thread only. Without a source: the solo player (slot 0).
    pub unsafe fn list(&self, rt: &Runtime) -> Vec<PlayerSlot> {
        match self.source() {
            Some(s) => (s.list)(rt),
            None => vec![PlayerSlot { slot: 0, monarch: crate::coop::player(rt, false).map(|p: Ptr| p as usize) }],
        }
    }

    /// Every monarch this instance shows, its own marked `local`. Main thread only. Without a
    /// source: the solo player.
    pub unsafe fn seen(&self, rt: &Runtime) -> Vec<SeenPlayer> {
        match self.source() {
            Some(s) => (s.seen)(rt),
            None => crate::coop::player(rt, false).map(|p: Ptr| vec![SeenPlayer { slot: 0, monarch: p as usize, local: true }]).unwrap_or_default(),
        }
    }

    pub fn on_count_changed(&self, f: CountChanged) {
        self.subscribers.lock().unwrap_or_else(|p| p.into_inner()).push(f);
    }

    /// Main-thread poll: fires `count_changed` when the count moved. Returns the change.
    pub fn poll(&self) -> Option<(usize, usize)> {
        let now = self.count();
        let old = self.last.swap(now, Ordering::AcqRel);
        if old == 0 || old == now {
            return None;
        }
        let subs: Vec<CountChanged> = self.subscribers.lock().unwrap_or_else(|p| p.into_inner()).clone();
        for f in subs {
            let _ = std::panic::catch_unwind(|| f(old, now));
        }
        Some((old, now))
    }

    pub fn set_difficulty(&self, d: Difficulty) {
        *self.difficulty.lock().unwrap_or_else(|p| p.into_inner()) = d;
    }

    pub fn difficulty(&self) -> Difficulty {
        *self.difficulty.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn force_wave_count(&self, n: i64) {
        self.wave_override.store(n.max(0), Ordering::Release);
    }

    pub fn wave_override(&self) -> i64 {
        self.wave_override.load(Ordering::Acquire)
    }

    /// Players counted for the wave factor: the test override, else `count()`.
    pub fn wave_players(&self) -> i64 {
        let f = self.wave_override();
        if f > 0 {
            f
        } else {
            self.count() as i64
        }
    }

    /// All three wave factors at `wave_players()`.
    pub fn wave_factors(&self) -> Factors {
        factors(&self.difficulty(), self.wave_players())
    }

    /// `Nf_c(N)`: 1.0 at N = 1 or with `[difficulty].enabled = false`.
    pub fn wave_factor(&self, cat: Cat) -> f64 {
        factor_for(&self.wave_factors(), cat)
    }
}

impl Default for Players {
    fn default() -> Self {
        Players::new()
    }
}

static PLAYERS: Players = Players::new();

/// The process's players service.
pub fn players() -> &'static Players {
    &PLAYERS
}

fn log_change(old: usize, new: usize) {
    info!("players: count {old} -> {new}");
}

/// Core init: `[difficulty]` from kmp.toml and the log line on every change.
pub fn init(d: Difficulty) {
    players().set_difficulty(d);
    players().on_count_changed(log_change);
}

// ------------------------------------------------------------------ ctl

pub fn register_commands() {
    crate::ctl::register(crate::ctl::Command { name: "players", main_thread: true, handler: cmd_players, help: "players service: count N, slots with monarchs, source, wave factors" });
}

fn cmd_players(_: &crate::json::Json) -> Json {
    let p = players();
    let f = p.wave_factors();
    let mut j = Json::obj().with("count", p.count()).with("source", p.source_owner()).with("wave_players", p.wave_players());
    if let Some(s) = crate::shared() {
        let list = unsafe { p.list(&s.rt) };
        j.set("list", list.iter().map(|x| Json::obj().with("slot", x.slot as i32).with("monarch", x.monarch.map(|m| format!("0x{m:X}")))).collect::<Vec<_>>());
    }
    j.with("wave_factors", Json::obj().with("regular", f.regular).with("boss", f.boss).with("stealer", f.stealer))
}

#[cfg(test)]
mod tests {
    use super::*;

    static FAKE_N: AtomicUsize = AtomicUsize::new(1);
    fn fake_count() -> usize {
        FAKE_N.load(Ordering::SeqCst)
    }
    unsafe fn fake_list(_: &Runtime) -> Vec<PlayerSlot> {
        (0..fake_count() as u8).map(|slot| PlayerSlot { slot, monarch: None }).collect()
    }
    unsafe fn fake_seen(_: &Runtime) -> Vec<SeenPlayer> {
        Vec::new()
    }

    #[test]
    fn solo_without_a_source_is_one_player() {
        let p = Players::new();
        assert_eq!(p.count(), 1);
        assert_eq!(p.wave_players(), 1);
        for c in [Cat::Regular, Cat::Boss, Cat::Stealer, Cat::Other] {
            assert_eq!(p.wave_factor(c), 1.0);
        }
        assert_eq!(p.poll(), None, "first poll only records");
        assert_eq!(p.poll(), None);
    }

    static CHANGES: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
    fn record(old: usize, new: usize) {
        CHANGES.lock().unwrap().push((old, new));
    }

    #[test]
    fn count_follows_a_fake_source_and_fires_count_changed() {
        let p = Players::new();
        p.on_count_changed(record);
        p.set_source(Source { owner: "fake", count: fake_count, list: fake_list, seen: fake_seen });
        assert_eq!(p.source_owner(), Some("fake"));
        assert_eq!(p.poll(), None);
        assert_eq!(p.count(), 1);
        FAKE_N.store(3, Ordering::SeqCst);
        assert_eq!(p.count(), 3);
        assert!((p.wave_factor(Cat::Regular) - 1.25).abs() < 1e-9);
        assert_eq!(p.poll(), Some((1, 3)));
        assert_eq!(p.poll(), None);
        FAKE_N.store(0, Ordering::SeqCst);
        assert_eq!(p.count(), 1, "a source never makes N less than 1");
        assert_eq!(p.poll(), Some((3, 1)));
        assert_eq!(*CHANGES.lock().unwrap(), vec![(1, 3), (3, 1)]);
        p.clear_source();
        FAKE_N.store(5, Ordering::SeqCst);
        assert_eq!(p.count(), 1);
    }

    #[test]
    fn wave_override_changes_the_factor_not_the_count() {
        let p = Players::new();
        p.force_wave_count(4);
        assert_eq!(p.count(), 1);
        assert_eq!(p.wave_players(), 4);
        assert!((p.wave_factor(Cat::Regular) - 1.5).abs() < 1e-9);
        p.force_wave_count(0);
        assert_eq!(p.wave_factor(Cat::Regular), 1.0);
    }

    /// Literal values from rules.rs's factor tests before the move.
    #[test]
    fn wave_factor_matches_the_rules_values() {
        let p = Players::new();
        let at = |n: i64, c: Cat| {
            p.force_wave_count(n);
            p.wave_factor(c)
        };
        for n in [1, 2] {
            assert_eq!(at(n, Cat::Regular), 1.0);
            assert_eq!(at(n, Cat::Boss), 1.0);
        }
        assert!((at(3, Cat::Regular) - 1.25).abs() < 1e-9);
        assert!((at(3, Cat::Boss) - 1.15).abs() < 1e-9);
        assert_eq!(at(3, Cat::Stealer), 1.0);
        assert!((at(4, Cat::Regular) - 1.5).abs() < 1e-9);
        assert!((at(4, Cat::Boss) - 1.3).abs() < 1e-9);
        assert_eq!(at(6, Cat::Regular), 2.0);
        assert_eq!(at(12, Cat::Regular), 2.0);
        assert!((at(12, Cat::Boss) - 2.0).abs() < 1e-9);
        assert_eq!(at(12, Cat::Stealer), 1.0);
        assert_eq!(at(12, Cat::Other), 1.0);
        p.set_difficulty(Difficulty { enabled: false, ..Difficulty::DEFAULT });
        assert_eq!(at(8, Cat::Regular), 1.0);
        p.set_difficulty(Difficulty { baseline_players: 1, wave_per_extra_player: 0.35, max_multiplier: 3.0, ..Difficulty::DEFAULT });
        assert!((at(3, Cat::Regular) - 1.7).abs() < 1e-9);
        assert_eq!(at(20, Cat::Regular), 3.0);
    }
}
