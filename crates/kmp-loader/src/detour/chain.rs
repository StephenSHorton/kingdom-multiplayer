//! Hook multiplexer (docs/design/ECOSYSTEM.md R3, research/HOOK-MUX.md).
//!
//! The core owns one detour per target. Every mod that hooks the target adds a [`Link`] to the
//! target's chain; the links run in a fixed order and each calls on through its own slot, the same
//! `AtomicUsize` a handler already reads its trampoline from (`tramp!`):
//!
//! ```text
//! target -> relay -> A ; A.slot = B ; B.slot = C ; C.slot = trampoline -> original
//! ```
//!
//! - Order: wraps by `priority` (lower runs first, closer to the caller), ties by owner id; then at
//!   most one `Replace`, always last (closest to the original). A second `Replace` is refused, and
//!   so are a second link of one owner on one target and a slot or handler already in a chain.
//! - A chain of one link is exactly what `install_into` made before R3: the relay jumps to the
//!   handler and its slot holds the trampoline.
//! - Linking in is safe while the target runs on other threads: the new handler's slot is set
//!   first, then one atomic store (the previous link's slot, or the relay's 8-byte-aligned cell
//!   for a new head) makes it reachable. Unlinking is the reverse; an unlinked handler's slot
//!   keeps pointing on, so a thread still inside it finishes normally.
//! - The registry lock is held only while registering; the hot path never touches it.

use super::{Hook, HookError, RELAY_CELL};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Runs its own code around the call and normally calls on (it may skip the rest of the chain).
    Wrap,
    /// Owns the result: sits last, right before the original. At most one per target.
    Replace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChainError {
    /// The owner already has a link on this target.
    DuplicateOwner(&'static str),
    /// The target already has a `Replace` link (owner named).
    SecondReplace(&'static str),
    /// The slot already serves a link (on this or another target).
    SlotInUse,
    /// The handler already serves a link (on this or another target).
    HookInUse,
    /// No link of this owner on the target.
    NotLinked,
}

/// One mod's handler on one target.
#[derive(Clone, Copy)]
pub struct Link {
    /// Mod id that owns the link.
    pub owner: &'static str,
    pub priority: i32,
    pub kind: Kind,
    /// The handler's address.
    pub hook: usize,
    /// Where the handler reads its "call next" address.
    pub slot: &'static AtomicUsize,
}

impl Link {
    pub fn wrap(owner: &'static str, priority: i32, hook: usize, slot: &'static AtomicUsize) -> Link {
        Link { owner, priority, kind: Kind::Wrap, hook, slot }
    }
    pub fn replace(owner: &'static str, hook: usize, slot: &'static AtomicUsize) -> Link {
        Link { owner, priority: 0, kind: Kind::Replace, hook, slot }
    }
    fn key(&self) -> LinkKey {
        LinkKey { owner: self.owner, priority: self.priority, kind: self.kind, hook: self.hook, slot: self.slot as *const AtomicUsize as usize }
    }
}

/// The parts of a link the ordering rules look at (pure, for tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkKey {
    pub owner: &'static str,
    pub priority: i32,
    pub kind: Kind,
    pub hook: usize,
    pub slot: usize,
}

impl LinkKey {
    fn order(&self) -> (u8, i32, &'static str) {
        (matches!(self.kind, Kind::Replace) as u8, self.priority, self.owner)
    }
}

/// Where `new` goes in `chain` (already in order), or why it is refused. `elsewhere` lists the
/// links of every other target (slots and handlers are unique across all chains).
pub fn plan_insert(chain: &[LinkKey], elsewhere: &[LinkKey], new: &LinkKey) -> Result<usize, ChainError> {
    for l in chain {
        if l.owner == new.owner {
            return Err(ChainError::DuplicateOwner(l.owner));
        }
        if l.kind == Kind::Replace && new.kind == Kind::Replace {
            return Err(ChainError::SecondReplace(l.owner));
        }
    }
    for l in chain.iter().chain(elsewhere) {
        if l.slot == new.slot {
            return Err(ChainError::SlotInUse);
        }
        if l.hook == new.hook {
            return Err(ChainError::HookInUse);
        }
    }
    Ok(chain.iter().position(|l| l.order() > new.order()).unwrap_or(chain.len()))
}

struct Chain {
    detour: Hook,
    links: Vec<Link>,
}

impl Chain {
    fn head_cell(&self) -> &AtomicU64 {
        unsafe { &*((self.detour.relay + RELAY_CELL) as *const AtomicU64) }
    }
    /// Points whatever precedes position `i` (the relay for 0, else link `i-1`'s slot) at `to`.
    fn point_before(&self, i: usize, to: usize) {
        if i == 0 {
            self.head_cell().store(to as u64, Ordering::Release);
        } else {
            self.links[i - 1].slot.store(to, Ordering::Release);
        }
    }
    /// What position `i` calls on to (the next link's handler, or the trampoline).
    fn next_of(&self, i: usize) -> usize {
        self.links.get(i + 1).map(|l| l.hook).unwrap_or(self.detour.trampoline)
    }
}

static CHAINS: Mutex<Vec<Chain>> = Mutex::new(Vec::new());

/// Adds `link` to `target`'s chain, installing the detour on the first link. Returns the
/// target's detour (the same for every link of the target).
pub unsafe fn register(target: usize, link: Link) -> Result<Hook, HookError> {
    let mut chains = CHAINS.lock().unwrap_or_else(|p| p.into_inner());
    let key = link.key();
    let idx = chains.iter().position(|c| c.detour.target == target);
    let elsewhere: Vec<LinkKey> = chains.iter().enumerate().filter(|(i, _)| Some(*i) != idx).flat_map(|(_, c)| c.links.iter().map(|l| l.key())).collect();
    match idx {
        None => {
            plan_insert(&[], &elsewhere, &key).map_err(HookError::Chain)?;
            let h = super::install_into(target, link.hook, link.slot)?;
            chains.push(Chain { detour: h, links: vec![link] });
            Ok(h)
        }
        Some(ci) => {
            let c = &mut chains[ci];
            let keys: Vec<LinkKey> = c.links.iter().map(|l| l.key()).collect();
            let pos = plan_insert(&keys, &elsewhere, &key).map_err(HookError::Chain)?;
            // The new handler calls on to whatever sat at `pos`, before anything can reach it.
            let next = c.links.get(pos).map(|l| l.hook).unwrap_or(c.detour.trampoline);
            link.slot.store(next, Ordering::Release);
            c.point_before(pos, link.hook);
            c.links.insert(pos, link);
            Ok(c.detour)
        }
    }
}

/// Takes `owner`'s link off `target`. The last link removes the detour (original bytes back).
pub unsafe fn unregister(target: usize, owner: &str) -> Result<(), HookError> {
    let mut chains = CHAINS.lock().unwrap_or_else(|p| p.into_inner());
    let ci = chains.iter().position(|c| c.detour.target == target).ok_or(HookError::Chain(ChainError::NotLinked))?;
    let c = &mut chains[ci];
    let pos = c.links.iter().position(|l| l.owner == owner).ok_or(HookError::Chain(ChainError::NotLinked))?;
    if c.links.len() == 1 {
        if !super::remove(&c.detour) {
            return Err(HookError::Protect);
        }
        chains.remove(ci);
        return Ok(());
    }
    let next = c.next_of(pos);
    c.point_before(pos, next);
    c.links.remove(pos);
    Ok(())
}

/// One target's chain as the `mods` command shows it: (target, [(owner, priority, kind)]).
pub fn snapshot() -> Vec<(usize, Vec<(&'static str, i32, Kind)>)> {
    let chains = CHAINS.lock().unwrap_or_else(|p| p.into_inner());
    chains.iter().map(|c| (c.detour.target, c.links.iter().map(|l| (l.owner, l.priority, l.kind)).collect())).collect()
}

/// How many targets `owner` has a link on.
pub fn links_of(owner: &str) -> usize {
    let chains = CHAINS.lock().unwrap_or_else(|p| p.into_inner());
    chains.iter().filter(|c| c.links.iter().any(|l| l.owner == owner)).count()
}

/// Targets with two or more links.
pub fn shared_targets() -> usize {
    let chains = CHAINS.lock().unwrap_or_else(|p| p.into_inner());
    chains.iter().filter(|c| c.links.len() > 1).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::*;

    fn k(owner: &'static str, priority: i32, kind: Kind, n: usize) -> LinkKey {
        LinkKey { owner, priority, kind, hook: 0x1000 + n, slot: 0x2000 + n }
    }

    #[test]
    fn plan_orders_by_priority_then_owner_and_replace_last() {
        let mut chain: Vec<LinkKey> = Vec::new();
        for (i, l) in [k("b", 10, Kind::Wrap, 1), k("r", -50, Kind::Replace, 2), k("a", 10, Kind::Wrap, 3), k("c", -5, Kind::Wrap, 4), k("d", 99, Kind::Wrap, 5)].into_iter().enumerate() {
            let pos = plan_insert(&chain, &[], &l).unwrap_or_else(|e| panic!("link {i}: {e:?}"));
            chain.insert(pos, l);
        }
        let owners: Vec<&str> = chain.iter().map(|l| l.owner).collect();
        assert_eq!(owners, ["c", "a", "b", "d", "r"]);
    }

    #[test]
    fn plan_refuses_duplicates_and_a_second_replace() {
        let chain = [k("multiplayer", 0, Kind::Wrap, 1), k("director", 0, Kind::Replace, 2)];
        let other = [k("x", 0, Kind::Wrap, 9)];
        assert_eq!(plan_insert(&chain, &[], &k("multiplayer", 5, Kind::Wrap, 3)), Err(ChainError::DuplicateOwner("multiplayer")));
        assert_eq!(plan_insert(&chain, &[], &k("content", 0, Kind::Replace, 3)), Err(ChainError::SecondReplace("director")));
        let mut same_slot = k("content", 0, Kind::Wrap, 3);
        same_slot.slot = other[0].slot;
        assert_eq!(plan_insert(&chain, &other, &same_slot), Err(ChainError::SlotInUse));
        let mut same_hook = k("content", 0, Kind::Wrap, 3);
        same_hook.hook = chain[0].hook;
        assert_eq!(plan_insert(&chain, &other, &same_hook), Err(ChainError::HookInUse));
        // Same priority as multiplayer: the owner id breaks the tie ("content" < "multiplayer").
        assert_eq!(plan_insert(&chain, &other, &k("content", 0, Kind::Wrap, 3)), Ok(0));
        assert_eq!(plan_insert(&chain, &other, &k("zeta", 0, Kind::Wrap, 3)), Ok(1), "wraps stay before the replace");
    }

    // ---------------------------------------------------------------- live chains on fake targets

    type F = extern "C" fn(u64, u64) -> u64;

    /// f(a, b) = a + b behind a MSVC-style prologue (5-byte first instruction).
    unsafe fn fake_target() -> usize {
        let code = [
            0x48, 0x89, 0x54, 0x24, 0x10, // mov [rsp+10h], rdx
            0x48, 0x89, 0x4C, 0x24, 0x08, // mov [rsp+8], rcx
            0x48, 0x8B, 0xC1, // mov rax, rcx
            0x48, 0x03, 0xC2, // add rax, rdx
            0xC3,
        ];
        let mem = VirtualAlloc(std::ptr::null_mut(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
        assert!(mem != 0);
        std::ptr::copy_nonoverlapping(code.as_ptr(), mem as *mut u8, code.len());
        mem
    }

    fn next(slot: &AtomicUsize) -> F {
        unsafe { std::mem::transmute::<usize, F>(slot.load(Ordering::Acquire)) }
    }

    // Order: each handler returns next * 10 + its digit, so the result spells the call order
    // from the original outwards.
    static S1: AtomicUsize = AtomicUsize::new(0);
    static S2: AtomicUsize = AtomicUsize::new(0);
    static S3: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn d1(a: u64, b: u64) -> u64 {
        next(&S1)(a, b) * 10 + 1
    }
    extern "C" fn d2(a: u64, b: u64) -> u64 {
        next(&S2)(a, b) * 10 + 2
    }
    extern "C" fn d3(a: u64, b: u64) -> u64 {
        next(&S3)(a, b) * 10 + 3
    }

    #[test]
    fn links_run_in_priority_order_whatever_the_registration_order() {
        unsafe {
            let t = fake_target();
            let f: F = std::mem::transmute(t);
            let orig: [u8; 16] = std::ptr::read(t as *const [u8; 16]);
            // Tail first, then a new head, then the middle.
            register(t, Link::wrap("m3", 30, d3 as *const () as usize, &S3)).unwrap();
            assert_eq!(f(0, 0), 3);
            register(t, Link::wrap("m1", 10, d1 as *const () as usize, &S1)).unwrap();
            assert_eq!(f(0, 0), 31);
            register(t, Link::wrap("m2", 20, d2 as *const () as usize, &S2)).unwrap();
            assert_eq!(f(0, 0), 321, "m1 runs first (outermost), m3 last, then the original");
            assert_eq!(f(4, 5), 9321);
            // A second link of one owner, or one slot twice, is refused and changes nothing.
            assert!(matches!(register(t, Link::wrap("m2", 0, d2 as *const () as usize, &S2)), Err(HookError::Chain(ChainError::DuplicateOwner("m2")))));
            assert!(matches!(register(t, Link::wrap("m9", 0, d2 as *const () as usize, &S2)), Err(HookError::Chain(ChainError::SlotInUse))));
            assert_eq!(f(0, 0), 321);
            assert_eq!(snapshot().into_iter().find(|c| c.0 == t).unwrap().1.iter().map(|l| l.0).collect::<Vec<_>>(), ["m1", "m2", "m3"]);
            // Unlink middle, head, tail: the last one restores the original bytes.
            unregister(t, "m2").unwrap();
            assert_eq!(f(0, 0), 31);
            unregister(t, "m1").unwrap();
            assert_eq!(f(0, 0), 3);
            unregister(t, "m3").unwrap();
            assert_eq!(f(1, 2), 3);
            assert_eq!(std::ptr::read(t as *const [u8; 16]), orig);
            assert!(matches!(unregister(t, "m3"), Err(HookError::Chain(ChainError::NotLinked))));
        }
    }

    // Replace sits last even with a lower priority number, and may skip the original.
    static SR: AtomicUsize = AtomicUsize::new(0);
    static SW: AtomicUsize = AtomicUsize::new(0);
    static SR2: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn h_replace(a: u64, b: u64) -> u64 {
        if a == 7 {
            99
        } else {
            next(&SR)(a, b)
        }
    }
    extern "C" fn h_wrap(a: u64, b: u64) -> u64 {
        next(&SW)(a, b) * 10 + 1
    }
    extern "C" fn h_replace2(a: u64, b: u64) -> u64 {
        next(&SR2)(a, b)
    }

    #[test]
    fn replace_sits_last_and_a_second_one_is_refused() {
        unsafe {
            let t = fake_target();
            let f: F = std::mem::transmute(t);
            register(t, Link { owner: "rules", priority: -100, kind: Kind::Replace, hook: h_replace as *const () as usize, slot: &SR }).unwrap();
            register(t, Link::wrap("counter", 100, h_wrap as *const () as usize, &SW)).unwrap();
            assert_eq!(f(7, 0), 991, "the wrap still runs around the replace that skipped the original");
            assert_eq!(f(1, 1), 21);
            assert!(matches!(register(t, Link::replace("director", h_replace2 as *const () as usize, &SR2)), Err(HookError::Chain(ChainError::SecondReplace("rules")))));
            assert_eq!(f(1, 1), 21);
        }
    }

    // HOOK-MUX §4.2 fixture 1: SteedTypeToCode as a pipeline. The content stage maps a modded
    // steed id to its base type before the call; nplayer remaps the code after it. f(ty, slot)
    // stands for the original (code = ty + slot).
    static S_CONTENT: AtomicUsize = AtomicUsize::new(0);
    static S_NPLAYER: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn content_remap(ty: u64, slot: u64) -> u64 {
        let base = if ty == 100 { 3 } else { ty };
        next(&S_CONTENT)(base, slot)
    }
    extern "C" fn nplayer_remap(ty: u64, slot: u64) -> u64 {
        let code = next(&S_NPLAYER)(ty, slot);
        if slot >= 2 && code == 3 + slot {
            700 + slot
        } else {
            code
        }
    }

    #[test]
    fn steed_code_pipeline_runs_content_then_nplayer() {
        unsafe {
            let t = fake_target();
            let f: F = std::mem::transmute(t);
            register(t, Link::wrap("multiplayer", 0, nplayer_remap as *const () as usize, &S_NPLAYER)).unwrap();
            register(t, Link::wrap("content", -10, content_remap as *const () as usize, &S_CONTENT)).unwrap();
            assert_eq!(f(100, 2), 702, "modded id -> base type -> per-slot code");
            assert_eq!(f(3, 2), 702);
            assert_eq!(f(100, 0), 3);
            assert_eq!(f(5, 4), 9);
        }
    }

    // HOOK-MUX §4.2 fixture 2: AddEnemies with one applier. The director (when loaded) applies
    // the whole product and marks the call; coop-rules applies its factor only on unmarked calls.
    // f(mult, _) stands for the original (returns the multiplier it got, x100).
    static S_DIRECTOR: AtomicUsize = AtomicUsize::new(0);
    static S_RULES: AtomicUsize = AtomicUsize::new(0);
    thread_local!(static APPLIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    extern "C" fn director_pre(mult: u64, x: u64) -> u64 {
        APPLIED.with(|a| a.set(true));
        let r = next(&S_DIRECTOR)(mult * 3, x);
        APPLIED.with(|a| a.set(false));
        r
    }
    extern "C" fn rules_pre(mult: u64, x: u64) -> u64 {
        let m = if APPLIED.with(|a| a.get()) { mult } else { mult * 125 / 100 };
        next(&S_RULES)(m, x)
    }

    #[test]
    fn add_enemies_has_one_applier() {
        unsafe {
            let t = fake_target();
            let f: F = std::mem::transmute(t);
            register(t, Link::wrap("coop-rules", 0, rules_pre as *const () as usize, &S_RULES)).unwrap();
            assert_eq!(f(100, 0), 125, "director off: rules applies its factor");
            register(t, Link::wrap("director", -10, director_pre as *const () as usize, &S_DIRECTOR)).unwrap();
            assert_eq!(f(100, 0), 300, "director on: its product only, rules' pre is skipped, not stacked");
            unregister(t, "director").unwrap();
            assert_eq!(f(100, 0), 125);
        }
    }

    // Linking and unlinking while three threads call the target in a tight loop.
    static SH1: AtomicUsize = AtomicUsize::new(0);
    static SH2: AtomicUsize = AtomicUsize::new(0);
    static SH3: AtomicUsize = AtomicUsize::new(0);
    static HITS: AtomicUsize = AtomicUsize::new(0);
    static HEAD_HITS: AtomicUsize = AtomicUsize::new(0);
    static TAIL_HITS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn p1(a: u64, b: u64) -> u64 {
        HEAD_HITS.fetch_add(1, Ordering::Relaxed);
        next(&SH1)(a, b)
    }
    extern "C" fn p2(a: u64, b: u64) -> u64 {
        HITS.fetch_add(1, Ordering::Relaxed);
        next(&SH2)(a, b)
    }
    extern "C" fn p3(a: u64, b: u64) -> u64 {
        TAIL_HITS.fetch_add(1, Ordering::Relaxed);
        next(&SH3)(a, b)
    }

    #[test]
    fn linking_while_other_threads_run_the_target() {
        unsafe {
            let t = fake_target();
            register(t, Link::wrap("base", 0, p2 as *const () as usize, &SH2)).unwrap();
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let mut ts = Vec::new();
            for _ in 0..3 {
                let stop = stop.clone();
                ts.push(std::thread::spawn(move || {
                    let f: F = std::mem::transmute(t);
                    let mut n = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        assert_eq!(f(n, 1), n + 1);
                        n = n.wrapping_add(1) & 0xFFFF;
                    }
                }));
            }
            // The callers must really be running before (and while) links change.
            let wait_hits = |n: usize| {
                let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
                while HITS.load(Ordering::Relaxed) < n && std::time::Instant::now() < end {
                    std::thread::yield_now();
                }
            };
            wait_hits(1000);
            let start = HITS.load(Ordering::Relaxed);
            for i in 0..200 {
                if i % 20 == 0 {
                    wait_hits(HITS.load(Ordering::Relaxed) + 100);
                }
                register(t, Link::wrap("head", -1, p1 as *const () as usize, &SH1)).unwrap();
                register(t, Link::wrap("tail", 1, p3 as *const () as usize, &SH3)).unwrap();
                // While linked, the callers must really go through head and tail as well.
                if i % 20 == 0 {
                    let (h0, t0) = (HEAD_HITS.load(Ordering::Relaxed), TAIL_HITS.load(Ordering::Relaxed));
                    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
                    while (HEAD_HITS.load(Ordering::Relaxed) < h0 + 50 || TAIL_HITS.load(Ordering::Relaxed) < t0 + 50) && std::time::Instant::now() < end {
                        std::thread::yield_now();
                    }
                }
                std::thread::yield_now();
                unregister(t, "head").unwrap();
                unregister(t, "tail").unwrap();
            }
            stop.store(true, Ordering::Relaxed);
            for th in ts {
                if let Err(e) = th.join() {
                    let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
                    panic!("a caller thread saw a wrong result: {msg:?}");
                }
            }
            assert!(HITS.load(Ordering::Relaxed) > start + 1000, "callers ran while links changed");
            assert!(HEAD_HITS.load(Ordering::Relaxed) >= 500, "the linked head ran: {}", HEAD_HITS.load(Ordering::Relaxed));
            assert!(TAIL_HITS.load(Ordering::Relaxed) >= 500, "the linked tail ran: {}", TAIL_HITS.load(Ordering::Relaxed));
            // Every link is off again: only the base handler runs.
            let (h, tl) = (HEAD_HITS.load(Ordering::Relaxed), TAIL_HITS.load(Ordering::Relaxed));
            let f: F = std::mem::transmute(t);
            assert_eq!(f(2, 3), 5);
            assert_eq!((HEAD_HITS.load(Ordering::Relaxed), TAIL_HITS.load(Ordering::Relaxed)), (h, tl));
        }
    }
}
