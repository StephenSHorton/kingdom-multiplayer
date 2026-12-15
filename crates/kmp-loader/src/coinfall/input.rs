//! The monarch's own verbs drive the draft (AUGMENTS §4.1): `Player.Update` hands each frame's
//! input to `UpdateActionState` (direction, sprint) and `UpdatePayState` (pay key), whatever the
//! device, so the same keys and buttons work here as in play. While a draft is open the local
//! monarch gets neutral input instead and [`Pad`] reads the real one.

use super::game;
use crate::coop::lock;
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::tick_ms;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

static T_ACTION: AtomicUsize = AtomicUsize::new(0);
static T_PAY: AtomicUsize = AtomicUsize::new(0);
type ActionFn = unsafe extern "C-unwind" fn(Ptr, i32, u8, u8, u8, u8, *const c_void);
type PayFn = unsafe extern "C-unwind" fn(Ptr, u8, u8, u8, *const c_void);

/// The monarch whose input the draft takes (0 = none).
static TAKE_FROM: AtomicUsize = AtomicUsize::new(0);
static NOW: Mutex<Keys> = Mutex::new(Keys { dir: 0, pay: false, sprint: false });
pub static C_HELD_FRAMES: AtomicU64 = AtomicU64::new(0);
/// The last monarch the game handed input to, and when. While something else has the keys (the
/// opening, a menu) the game does not call it at all.
static FED: AtomicUsize = AtomicUsize::new(0);
static FED_MS: AtomicU64 = AtomicU64::new(0);
static SEEN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Keys {
    pub dir: i32,
    pub pay: bool,
    pub sprint: bool,
}

/// Lead Rein (COINFALL-COOP-CARDS #159): the local monarch is steered while its own direction is
/// let go. `STEER` = the monarch (0 = none); `STEER_DIR` = -1, 1, or 0 to stand. The player's own
/// direction held [`crate::coinfall::crew`]'s let-go time takes the reins back.
static STEER: AtomicUsize = AtomicUsize::new(0);
static STEER_DIR: AtomicI32 = AtomicI32::new(0);
/// The player's own direction last frame, and since when it is held (0 = not held).
static RAW_DIR: AtomicI32 = AtomicI32::new(0);
static RAW_SINCE: AtomicU64 = AtomicU64::new(0);
/// The player's own gallop key last frame.
static RAW_GALLOP: AtomicBool = AtomicBool::new(false);
pub static C_STEERED: AtomicU64 = AtomicU64::new(0);

pub fn steer(monarch: Option<Ptr>, dir: i32) {
    STEER.store(monarch.map_or(0, |p| p as usize), Ordering::Release);
    STEER_DIR.store(dir.signum(), Ordering::Release);
}

/// How long the player has held a direction of their own (ms), 0 if not.
pub fn own_dir_held_ms() -> u64 {
    let t = RAW_SINCE.load(Ordering::Acquire);
    if t == 0 {
        0
    } else {
        tick_ms().saturating_sub(t)
    }
}

/// The last direction the player gave, steered or not.
pub fn own_dir() -> i32 {
    RAW_DIR.load(Ordering::Acquire)
}

/// Whether the player holds their own gallop key (Royal Angler: riding off).
pub fn own_gallop() -> bool {
    RAW_GALLOP.load(Ordering::Acquire)
}

/// Test rig: keys pressed at this same point of the input path until a time.
static PRESS: Mutex<Option<(Keys, u64)>> = Mutex::new(None);

fn pressed() -> Option<Keys> {
    let mut g = lock(&PRESS);
    let (k, until) = (*g)?;
    if tick_ms() > until {
        *g = None;
        return None;
    }
    Some(k)
}

pub fn press(k: Keys, ms: u64) {
    *lock(&PRESS) = Some((k, tick_ms() + ms));
}

unsafe extern "C-unwind" fn h_action(this: Ptr, dir: i32, start: u8, stop: u8, key: u8, double: u8, mi: *const c_void) {
    let next: ActionFn = std::mem::transmute(T_ACTION.load(Ordering::Acquire));
    // Both copies of a couch game's input come through here: remember the one we care about.
    if FED.load(Ordering::Relaxed) == this as usize {
        FED_MS.store(tick_ms(), Ordering::Release);
    }
    if TAKE_FROM.load(Ordering::Acquire) != this as usize {
        if STEER.load(Ordering::Acquire) == this as usize {
            // The test press counts as the player's own direction here too.
            let own = pressed().map_or(dir, |p| p.dir).signum();
            if RAW_DIR.swap(own, Ordering::AcqRel) != own || own == 0 {
                RAW_SINCE.store(if own == 0 { 0 } else { tick_ms() }, Ordering::Release);
            }
            if own == 0 {
                C_STEERED.fetch_add(1, Ordering::Relaxed);
                let d = STEER_DIR.load(Ordering::Acquire);
                return next(this, d, 0, (d == 0) as u8, 0, 0, mi);
            }
        } else if FED.load(Ordering::Relaxed) == this as usize {
            RAW_GALLOP.store(pressed().map_or(key != 0, |p| p.sprint), Ordering::Release);
            let own = pressed().map_or(dir, |p| p.dir).signum();
            if RAW_DIR.swap(own, Ordering::AcqRel) != own || own == 0 {
                RAW_SINCE.store(if own == 0 { 0 } else { tick_ms() }, Ordering::Release);
            }
        }
        if let Some(p) = pressed().filter(|_| TAKE_FROM.load(Ordering::Acquire) == 0 && STEER.load(Ordering::Acquire) == this as usize) {
            return next(this, p.dir, 0, 0, p.sprint as u8, 0, mi);
        }
        return next(this, dir, start, stop, key, double, mi);
    }
    let p = pressed();
    {
        let mut k = lock(&NOW);
        k.dir = p.map_or(dir, |p| p.dir).signum();
        // Not `start`: a quick double step along the row also counts as a sprint start.
        k.sprint = p.map_or(key != 0, |p| p.sprint);
    }
    SEEN.store(true, Ordering::Release);
    C_HELD_FRAMES.fetch_add(1, Ordering::Relaxed);
    next(this, 0, 0, 1, 0, 0, mi)
}

unsafe extern "C-unwind" fn h_pay(this: Ptr, key: u8, down: u8, touch: u8, mi: *const c_void) {
    let next: PayFn = std::mem::transmute(T_PAY.load(Ordering::Acquire));
    if TAKE_FROM.load(Ordering::Acquire) != this as usize {
        return next(this, key, down, touch, mi);
    }
    lock(&NOW).pay = pressed().map_or(key != 0, |p| p.pay);
    next(this, 0, 0, touch, mi)
}

pub unsafe fn install(rt: &Runtime) -> Result<(), String> {
    game::hook(rt, "Player", "UpdateActionState", 5, h_action as *const () as usize, &T_ACTION)?;
    game::hook(rt, "Player", "UpdatePayState", 3, h_pay as *const () as usize, &T_PAY)
}

/// Takes the local monarch's input (or gives it back with None).
pub fn take(monarch: Option<Ptr>) {
    let m = monarch.map_or(0, |p| p as usize);
    if TAKE_FROM.swap(m, Ordering::AcqRel) != m {
        *lock(&NOW) = Keys::default();
        SEEN.store(false, Ordering::Release);
    }
}

/// Whether a draft screen holds the local monarch's input now.
pub fn held_by_draft() -> bool {
    TAKE_FROM.load(Ordering::Acquire) != 0
}

/// Whether the game is handing `monarch` its input now.
pub fn fed(monarch: Option<Ptr>) -> bool {
    let m = monarch.map_or(0, |p| p as usize);
    if FED.swap(m, Ordering::AcqRel) != m {
        FED_MS.store(0, Ordering::Release);
    }
    m != 0 && tick_ms().saturating_sub(FED_MS.load(Ordering::Acquire)) < 1000
}

/// The keys of the last frame the monarch updated, or None before the first one.
pub fn keys() -> Option<Keys> {
    SEEN.load(Ordering::Acquire).then(|| *lock(&NOW))
}

pub fn json() -> Json {
    let k = *lock(&NOW);
    Json::obj().with("last_fed_ms_ago", tick_ms().saturating_sub(FED_MS.load(Ordering::Relaxed))).with("taking", TAKE_FROM.load(Ordering::Relaxed) != 0).with("dir", k.dir).with("pay", k.pay).with("sprint", k.sprint).with("held_frames", C_HELD_FRAMES.load(Ordering::Relaxed))
}

// ------------------------------------------------------------------ keys to choices (pure)

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    None,
    Step(i32),
    /// The pay key was held long enough.
    Commit,
    Close,
}

/// How long the pay key is held to take a choice, and how a held direction repeats.
pub const HOLD_MS: u64 = 900;
const REPEAT_FIRST_MS: u64 = 400;
const REPEAT_MS: u64 = 220;

/// Turns held keys into steps and commits. A screen starts deaf until every key is up, so the
/// gallop or the payment the monarch was in the middle of never chooses a writ.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pad {
    ready: bool,
    dir: i32,
    next_repeat: u64,
    pay_since: Option<u64>,
    spent: bool,
}

impl Pad {
    pub fn step(&mut self, k: Keys, now: u64) -> Act {
        if !self.ready {
            self.ready = k == Keys::default();
            return Act::None;
        }
        if k.sprint {
            self.ready = false;
            return Act::Close;
        }
        if !k.pay {
            self.pay_since = None;
            self.spent = false;
        } else if !self.spent {
            let t = *self.pay_since.get_or_insert(now);
            if now.saturating_sub(t) >= HOLD_MS {
                self.spent = true;
                self.pay_since = None;
                return Act::Commit;
            }
            // A direction during the hold does not slip the choice.
            self.dir = k.dir;
            return Act::None;
        }
        if k.dir != self.dir {
            self.dir = k.dir;
            self.next_repeat = now + REPEAT_FIRST_MS;
            if k.dir != 0 {
                return Act::Step(k.dir);
            }
        } else if k.dir != 0 && now >= self.next_repeat {
            self.next_repeat = now + REPEAT_MS;
            return Act::Step(k.dir);
        }
        Act::None
    }
    /// Share of the hold done, in `n` steps.
    pub fn filled(&self, now: u64, n: usize) -> usize {
        self.pay_since.map_or(0, |t| ((now.saturating_sub(t) as usize * n) / HOLD_MS as usize + 1).min(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: Keys = Keys { dir: 0, pay: false, sprint: false };
    const RIGHT: Keys = Keys { dir: 1, ..UP };
    const PAY: Keys = Keys { pay: true, ..UP };

    #[test]
    fn keys_held_before_the_screen_do_nothing() {
        let mut p = Pad::default();
        for t in 0..3000 {
            assert_eq!(p.step(if t % 2 == 0 { PAY } else { RIGHT }, t), Act::None);
        }
        assert_eq!(p.step(UP, 3000), Act::None);
        assert_eq!(p.step(RIGHT, 3001), Act::Step(1));
    }

    #[test]
    fn holding_pay_commits_once() {
        let mut p = Pad::default();
        p.step(UP, 0);
        assert_eq!(p.step(PAY, 100), Act::None);
        assert_eq!(p.filled(100, 3), 1);
        assert_eq!(p.filled(100 + 2 * HOLD_MS / 3, 3), 3);
        assert_eq!(p.step(UP, 400), Act::None, "a tap does not take a writ");
        assert_eq!(p.filled(400, 3), 0);
        assert_eq!(p.step(PAY, 1000), Act::None);
        assert_eq!(p.step(PAY, 1000 + HOLD_MS), Act::Commit);
        assert_eq!(p.step(PAY, 9000), Act::None, "and only once per press");
        p.step(UP, 9001);
        assert_eq!(p.step(PAY, 9002), Act::None);
        assert_eq!(p.step(PAY, 9002 + HOLD_MS), Act::Commit);
    }

    #[test]
    fn a_held_direction_repeats() {
        let mut p = Pad::default();
        p.step(UP, 0);
        let steps = (1..1000).filter(|t| p.step(RIGHT, *t) == Act::Step(1)).count();
        assert_eq!(steps, 1 + 3);
        assert_eq!(p.step(Keys { sprint: true, ..RIGHT }, 1001), Act::Close);
    }
}
