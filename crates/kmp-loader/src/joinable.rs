//! Host: why the game is (not) joinable (STATUS "Session and save bugs").
//!
//! `NetworkBigBoss.joinAvailable` has one setter, called only by `EnterUnjoinableSegment` (false)
//! and `ExitUnjoinableSegment` (true). Their callers in the dump: `Game._Run` enters on its first
//! step (the level load and the opening) and exits where state Playing starts; it enters again for
//! a lost crown, the greed's defeat, a challenge's end and sailing away, `Game.PreExitCampaign`
//! for leaving the campaign, `CliffPortalState.ChangeState` for a cave and `TimeStatue` for its
//! time-up. `NetworkBigBoss.Server_OnStart` (hosting) exits.
//!
//! The trap: the opening ends only once the player has tried to move. `ProgramDirector` reports
//! RunningGame before `Game._Run` has taken that first step, so a host started in between was
//! closed again by it, and stayed closed for the whole opening: for ever when nobody is at the
//! keys. A host started one step later is joinable all through the opening. So the order must not
//! matter: once the level is loaded, a hosted game is joinable in the opening whichever came
//! first. Every other unjoinable segment is left to the game.

use crate::coop::{self, lock, ACS};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::*;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::panic::catch_unwind;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

/// `Game.State`.
pub mod state {
    pub const LOADING: i32 = 0;
    pub const INTRO: i32 = 1;
    pub const PLAYING: i32 = 2;
    pub const MENU: i32 = 4;
    pub const LOSS: i32 = 8;
    pub const SAILING: i32 = 0x20;
    pub const QUITTING: i32 = 0x200;
    pub const LOSS_RELOAD: i32 = 0x2000;
}

/// Who called `EnterUnjoinableSegment` / `ExitUnjoinableSegment`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// `Game+<_Run>d__.MoveNext`.
    Run,
    /// `Game.PreExitCampaign`.
    ExitCampaign,
    /// `CliffPortalState.ChangeState`.
    Cave,
    /// `NetworkBigBoss.Server_OnStart`.
    HostStart,
    /// This module.
    Us,
    Other,
}

/// Why the game is closed to joiners now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// `Game._Run`'s first step: the level load and the opening after it.
    Opening,
    Cave,
    /// The reign ended (a lost crown).
    Lost,
    Sailing,
    /// The campaign is being left, or anything else.
    Leaving,
}

impl Why {
    /// The word the host sends with its refusal (kmp-net `rejection_message` has the sentence).
    pub fn word(self) -> &'static str {
        match self {
            Why::Opening => "loading",
            Why::Cave => "cave",
            Why::Lost => "lost",
            Why::Sailing => "sailing",
            Why::Leaving => "leaving",
        }
    }
}

/// What an `EnterUnjoinableSegment` from `by` means while `Game.state` reads `st` (None: no game).
pub fn classify(by: By, st: Option<i32>) -> Why {
    match (by, st) {
        (By::Cave, _) => Why::Cave,
        (By::Run, None | Some(state::LOADING)) => Why::Opening,
        (_, Some(state::LOSS | state::LOSS_RELOAD)) => Why::Lost,
        (By::Run, Some(state::SAILING)) => Why::Sailing,
        _ => Why::Leaving,
    }
}

/// Whether we open the game to joiners: hosting, closed by the opening only, the level loaded,
/// and nobody in the session yet (with a client in it the game runs its own order).
pub fn release(why: Option<Why>, st: Option<i32>, open: bool, clients: bool) -> bool {
    !open && !clients && why == Some(Why::Opening) && matches!(st, Some(state::INTRO | state::MENU))
}

/// A joiner may come in: the game's own flag, and never while the level is still loading (a host
/// started in the middle of a load is flagged open at once).
pub fn open_to_join(flag: bool, st: Option<i32>) -> bool {
    flag && st != Some(state::LOADING)
}

/// How long a welcomed joiner waits for a closed host before it is told why and sent away.
/// Longer than a level load or a sail's end; a cave or an ended reign can take minutes.
pub const REFUSE_AFTER_MS: u64 = 20_000;

#[derive(Default)]
struct Seg {
    why: Option<Why>,
    since: u64,
    flag: Option<bool>,
    log: VecDeque<String>,
    releases: u64,
}
static SEG: Mutex<Option<Seg>> = Mutex::new(None);
static T_ENTER: AtomicUsize = AtomicUsize::new(0);
static T_EXIT: AtomicUsize = AtomicUsize::new(0);
static FN_RUN: AtomicUsize = AtomicUsize::new(0);
static FN_PRE_EXIT: AtomicUsize = AtomicUsize::new(0);
static FN_CAVE: AtomicUsize = AtomicUsize::new(0);
static FN_HOST: AtomicUsize = AtomicUsize::new(0);
/// A joiner has been waiting for the host to open since (ms), 0 = none.
static WAIT_SINCE: AtomicU64 = AtomicU64::new(0);
type SegFn = unsafe extern "C-unwind" fn(Ptr, *const c_void);

thread_local! {
    static OURS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn with<R>(f: impl FnOnce(&mut Seg) -> R) -> R {
    f(lock(&SEG).get_or_insert_with(Seg::default))
}

/// Start of the function the game called us from, and the return address (GameAssembly RVA).
/// The build has one unwind entry per function (unoptimised), so its start is the method pointer.
unsafe fn caller(rt: &Runtime) -> (usize, usize) {
    let mut fr = [std::ptr::null_mut::<c_void>(); 12];
    let n = RtlCaptureStackBackTrace(0, fr.len() as u32, fr.as_mut_ptr(), std::ptr::null_mut()) as usize;
    for f in fr.iter().take(n) {
        let a = *f as usize;
        if rt.in_module(a) {
            let mut base = 0usize;
            let e = RtlLookupFunctionEntry(a, &mut base, std::ptr::null_mut());
            let start = if e.is_null() { 0 } else { base + *(e as *const u32) as usize };
            return (start, a - rt.base);
        }
    }
    (0, 0)
}

unsafe fn game_state(rt: &Runtime) -> Option<i32> {
    let m = coop::singleton(rt, "Managers")?;
    let g = rt.get_field::<Ptr>(m, "game").filter(|p| !p.is_null())?;
    coop::invoke_inst(rt, g, "get_state", &mut []).ok().and_then(|b| rt.unbox::<i32>(b))
}

fn note(s: &mut Seg, line: String) {
    info!("joinable: {line}");
    s.log.push_back(format!("{} {line}", tick_ms()));
    while s.log.len() > 24 {
        s.log.pop_front();
    }
}

unsafe fn on_segment(enter: bool) {
    let Some(sh) = crate::shared() else { return };
    let rt = &sh.rt;
    let (start, rva) = caller(rt);
    let by = match start {
        _ if OURS.with(|o| o.get()) => By::Us,
        0 => By::Other,
        s if s == FN_RUN.load(Ordering::Relaxed) => By::Run,
        s if s == FN_PRE_EXIT.load(Ordering::Relaxed) => By::ExitCampaign,
        s if s == FN_CAVE.load(Ordering::Relaxed) => By::Cave,
        s if s == FN_HOST.load(Ordering::Relaxed) => By::HostStart,
        _ => By::Other,
    };
    let st = game_state(rt);
    with(|s| {
        s.why = enter.then(|| classify(by, st));
        s.since = tick_ms();
        s.flag = Some(!enter);
        let why = s.why;
        note(s, format!("{} by {by:?} (return GameAssembly+0x{rva:X}), Game.state {st:?}{}", if enter { "closed" } else { "open" }, why.map(|w| format!(": {w:?}")).unwrap_or_default()));
    });
}

unsafe extern "C-unwind" fn h_enter(this: Ptr, mi: *const c_void) {
    let _ = catch_unwind(|| on_segment(true));
    std::mem::transmute::<usize, SegFn>(T_ENTER.load(Ordering::Acquire))(this, mi)
}

unsafe extern "C-unwind" fn h_exit(this: Ptr, mi: *const c_void) {
    let _ = catch_unwind(|| on_segment(false));
    std::mem::transmute::<usize, SegFn>(T_EXIT.load(Ordering::Acquire))(this, mi)
}

/// Placed with the multiplayer seam's hooks. Pass-through.
pub unsafe fn install(rt: &Runtime) -> Vec<String> {
    let ptr = |k: Option<Ptr>, m: &str, n: i32| k.and_then(|k| rt.method(k, m, n)).and_then(|m| rt.method_pointer(m)).filter(|p| rt.in_module(*p));
    let boss = rt.class(ACS, "", "NetworkBigBoss");
    let game = rt.class(ACS, "", "Game");
    for (slot, p) in [
        (&FN_RUN, ptr(game.and_then(|g| rt.nested_class(g, "<_Run>d__")), "MoveNext", 0)),
        (&FN_PRE_EXIT, ptr(game, "PreExitCampaign", 0)),
        (&FN_CAVE, ptr(rt.class(ACS, "", "CliffPortalState"), "ChangeState", 5)),
        (&FN_HOST, ptr(boss, "Server_OnStart", 0)),
    ] {
        slot.store(p.unwrap_or(0), Ordering::Relaxed);
    }
    if FN_RUN.load(Ordering::Relaxed) == 0 {
        warn!("joinable: Game+<_Run>.MoveNext not found: a host started before the opening stays closed until the opening ends");
    }
    let mut out = Vec::new();
    for (m, h, slot) in [("EnterUnjoinableSegment", h_enter as *const () as usize, &T_ENTER), ("ExitUnjoinableSegment", h_exit as *const () as usize, &T_EXIT)] {
        let Some(p) = ptr(boss, m, 0) else {
            error!("joinable: NetworkBigBoss.{m} not found");
            continue;
        };
        match crate::detour::hook(p, crate::mods::MULTIPLAYER, h, slot) {
            Ok(hk) => {
                let line = format!("NetworkBigBoss.{m} at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
                info!("joinable: hooked {line}");
                out.push(line);
            }
            Err(e) => error!("joinable: cannot hook NetworkBigBoss.{m}: {e}"),
        }
    }
    out
}

/// The game's own flag.
unsafe fn flag(rt: &Runtime) -> Option<bool> {
    let boss = coop::static_obj(rt, "NetworkBigBoss", "get_Instance")?;
    coop::invoke_inst(rt, boss, "get_joinAvailable", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0)
}

/// Whether the host may let a joiner in now.
pub unsafe fn available(rt: &Runtime) -> Option<bool> {
    flag(rt).map(|f| open_to_join(f, game_state(rt)))
}

/// Host tick: opens the game once the opening is all that keeps it closed.
pub unsafe fn tick_host(rt: &Runtime, clients: bool) {
    let Some(open) = flag(rt) else { return };
    // A writer that is neither Enter nor Exit (none in the dump) would show here.
    with(|s| {
        if s.flag.is_some_and(|f| f != open) {
            note(s, format!("joinAvailable is {open} without a segment call"));
            s.flag = Some(open);
        }
    });
    if open {
        return;
    }
    let st = game_state(rt);
    if !release(with(|s| s.why), st, open, clients) {
        return;
    }
    let Some(boss) = coop::static_obj(rt, "NetworkBigBoss", "get_Instance") else { return };
    OURS.with(|o| o.set(true));
    let r = coop::invoke_inst(rt, boss, "ExitUnjoinableSegment", &mut []);
    OURS.with(|o| o.set(false));
    with(|s| {
        s.releases += 1;
        s.since = tick_ms();
        note(s, format!("hosted before the opening began; open to joiners now that the level is loaded ({:?})", r.map(|_| ())));
    });
}

/// Host: joiners wait and the game is closed. Once that lasted [`REFUSE_AFTER_MS`]: the word to
/// refuse them with. `waiting` false (nobody waits, or the host is open) resets the clock.
pub fn refuse_waiting(waiting: bool, now: u64) -> Option<&'static str> {
    if !waiting {
        WAIT_SINCE.store(0, Ordering::Relaxed);
        return None;
    }
    let t = WAIT_SINCE.load(Ordering::Relaxed);
    if t == 0 {
        WAIT_SINCE.store(now.max(1), Ordering::Relaxed);
        return None;
    }
    (now.saturating_sub(t) >= REFUSE_AFTER_MS).then(|| with(|s| s.why).unwrap_or(Why::Leaving).word())
}

/// For `status.coop.joinable`.
pub unsafe fn status_json(rt: &Runtime) -> Json {
    let st = game_state(rt);
    let f = flag(rt);
    with(|s| {
        Json::obj()
            .with("flag", f)
            .with("game_state", st)
            .with("closed_by", s.why.map(|w| w.word()))
            .with("releases", s.releases)
            .with("log", s.log.iter().map(|l| Json::from(l.clone())).collect::<Vec<_>>())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_opening_is_opened_by_us() {
        // Game._Run's first step: the state machine still reads Loading (or there is no game yet).
        assert_eq!(classify(By::Run, Some(state::LOADING)), Why::Opening);
        assert_eq!(classify(By::Run, None), Why::Opening);
        for (by, st, why) in [
            (By::Cave, Some(state::LOADING), Why::Cave),
            (By::Cave, Some(state::PLAYING), Why::Cave),
            (By::ExitCampaign, Some(state::MENU), Why::Leaving),
            (By::ExitCampaign, Some(state::LOSS), Why::Lost),
            (By::Run, Some(state::LOSS), Why::Lost),
            (By::Run, Some(state::PLAYING), Why::Leaving),
            (By::Run, Some(state::SAILING), Why::Sailing),
            (By::Other, Some(state::LOADING), Why::Leaving),
        ] {
            assert_eq!(classify(by, st), why, "{by:?} {st:?}");
            for s in [state::LOADING, state::INTRO, state::PLAYING, state::MENU, state::LOSS, state::SAILING, state::QUITTING] {
                assert!(!release(Some(why), Some(s), false, false), "{why:?} in {s}");
            }
        }
        assert!(release(Some(Why::Opening), Some(state::INTRO), false, false));
        assert!(release(Some(Why::Opening), Some(state::MENU), false, false), "the pause menu opened in the opening");
        assert!(!release(Some(Why::Opening), Some(state::LOADING), false, false), "not while the level loads");
        assert!(!release(Some(Why::Opening), None, false, false));
        assert!(!release(Some(Why::Opening), Some(state::INTRO), true, false), "already open");
        assert!(!release(Some(Why::Opening), Some(state::INTRO), false, true), "a client is in");
        assert!(!release(None, Some(state::INTRO), false, false), "closed by something we never saw");
    }

    #[test]
    fn nobody_joins_a_level_that_is_loading() {
        assert!(!open_to_join(true, Some(state::LOADING)));
        assert!(open_to_join(true, Some(state::INTRO)));
        assert!(open_to_join(true, Some(state::PLAYING)));
        assert!(open_to_join(true, None));
        assert!(!open_to_join(false, Some(state::PLAYING)));
    }

    #[test]
    fn a_waiting_joiner_is_told_after_the_grace() {
        with(|s| s.why = Some(Why::Lost));
        assert_eq!(refuse_waiting(true, 1_000), None);
        assert_eq!(refuse_waiting(true, 1_000 + REFUSE_AFTER_MS - 1), None);
        assert_eq!(refuse_waiting(true, 1_000 + REFUSE_AFTER_MS), Some("lost"));
        assert_eq!(refuse_waiting(false, 1_000 + REFUSE_AFTER_MS), None);
        assert_eq!(refuse_waiting(true, 90_000), None, "the clock starts again");
        refuse_waiting(false, 0);
        with(|s| s.why = None);
    }
}
