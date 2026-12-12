//! Own inline detour engine for x64.
//!
//! Patch shape: the target's first bytes become `jmp rel32` to a relay stub allocated within
//! +-2 GB of the target; the relay does `jmp [rip+0]` to the hook. The stolen instructions are
//! relocated into a trampoline (same near block) that ends with `jmp [rip+0]` back to the target.
//! RIP-relative operands and rel32 calls/jumps are re-encoded for the trampoline address;
//! rel8 branches, traps, returns and undecodable bytes inside the stolen range make us refuse.

pub mod chain;
pub mod decode;

use crate::win::*;
use decode::{decode, Flow};
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const PATCH_LEN: usize = 5;
const ABS_JMP_LEN: usize = 14; // FF 25 00000000 + abs64
const RANGE: usize = 0x7000_0000; // keep well inside +-2 GB
/// Relay: `jmp [rip+2]`, two `int3`, then the hook address in an 8-byte-aligned cell at +8, so the
/// hook multiplexer can swap a chain's head with one atomic store ([`chain`]).
const RELAY_LEN: usize = 16;
pub(crate) const RELAY_CELL: usize = 8;

#[derive(Debug)]
pub enum HookError {
    Null,
    Unreadable,
    AlreadyPatched,
    /// The hook multiplexer refused the link (see [`chain::ChainError`]); nothing was written.
    Chain(chain::ChainError),
    Undecodable { offset: usize, bytes: [u8; 8] },
    TooShort { offset: usize },
    Rel8Branch { offset: usize },
    RelocOutOfRange { offset: usize },
    NoNearMemory,
    Protect,
    /// A suspended thread stayed inside the bytes to patch on every attempt; nothing was written.
    Busy,
}

impl std::fmt::Display for HookError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

/// An installed hook. `trampoline` calls the original function.
#[derive(Debug, Clone, Copy)]
pub struct Hook {
    pub target: usize,
    pub trampoline: usize,
    pub relay: usize,
    pub stolen: usize,
    pub original: [u8; 16],
}

struct Block {
    base: usize,
    size: usize,
    used: usize,
}

static BLOCKS: Mutex<Vec<Block>> = Mutex::new(Vec::new());

fn granularity() -> usize {
    let mut si: SystemInfo = unsafe { std::mem::zeroed() };
    unsafe { GetSystemInfo(&mut si) };
    (si.alloc_granularity as usize).max(0x10000)
}

fn near(a: usize, b: usize) -> bool {
    a.abs_diff(b) < RANGE
}

/// Finds `n` bytes of RWX memory within range of `target` (reusing an earlier block if possible).
fn alloc_near(target: usize, n: usize) -> Option<usize> {
    let mut blocks = BLOCKS.lock().unwrap_or_else(|p| p.into_inner());
    for b in blocks.iter_mut() {
        if near(b.base, target) && near(b.base + b.size, target) && b.size - b.used >= n {
            let p = b.base + b.used;
            b.used += (n + 15) & !15;
            return Some(p);
        }
    }
    let gran = granularity();
    let size = gran;
    let lo = target.saturating_sub(RANGE) & !(gran - 1);
    let hi = target.saturating_add(RANGE);
    // Scan free regions in both directions, nearest first.
    let mut candidates: Vec<usize> = Vec::new();
    let mut addr = lo.max(gran);
    while addr < hi {
        let Some(m) = query(addr) else { break };
        let region_end = m.base + m.region_size;
        if m.state == MEM_FREE {
            let start = (m.base + gran - 1) & !(gran - 1);
            if start + size <= region_end {
                // nearest aligned spot inside the region to the target
                let mut best = start;
                if target > start {
                    let last = (region_end - size) & !(gran - 1);
                    best = (target & !(gran - 1)).clamp(start, last.max(start));
                }
                candidates.push(best);
            }
        }
        if region_end <= addr {
            break;
        }
        addr = region_end;
    }
    candidates.sort_by_key(|c| c.abs_diff(target));
    for c in candidates {
        if !near(c, target) || !near(c + size, target) {
            continue;
        }
        let p = unsafe { VirtualAlloc(c as *mut c_void, size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize;
        if p != 0 {
            blocks.push(Block { base: p, size, used: (n + 15) & !15 });
            return Some(p);
        }
    }
    None
}

fn write_abs_jmp(buf: &mut Vec<u8>, dest: usize) {
    buf.extend_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
    buf.extend_from_slice(&(dest as u64).to_le_bytes());
}

/// Plans the relocated copy of the first `>= PATCH_LEN` bytes of `code` (read from `target`)
/// for placement at `tramp`. Returns (stolen length, trampoline bytes).
pub fn relocate(code: &[u8], target: usize, tramp: usize) -> Result<(usize, Vec<u8>), HookError> {
    let mut off = 0usize;
    let mut out = Vec::with_capacity(64);
    while off < PATCH_LEN {
        let insn = decode(&code[off..]).ok_or_else(|| {
            let mut b = [0u8; 8];
            let n = (code.len() - off).min(8);
            b[..n].copy_from_slice(&code[off..off + n]);
            HookError::Undecodable { offset: off, bytes: b }
        })?;
        let src = &code[off..off + insn.len];
        let old_next = target + off + insn.len;
        let new_next = tramp + out.len() + insn.len;
        let fix = |bytes: &mut [u8], at: usize| -> Result<(), HookError> {
            let disp = i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as i64;
            let abs = old_next as i64 + disp;
            let nd = abs - new_next as i64;
            if nd < i32::MIN as i64 || nd > i32::MAX as i64 {
                return Err(HookError::RelocOutOfRange { offset: off });
            }
            bytes[at..at + 4].copy_from_slice(&(nd as i32).to_le_bytes());
            Ok(())
        };
        match insn.flow {
            Flow::Ret | Flow::Trap => return Err(HookError::TooShort { offset: off }),
            Flow::Rel8 => return Err(HookError::Rel8Branch { offset: off }),
            Flow::Jmp32 if off == 0 => return Err(HookError::AlreadyPatched),
            _ => {}
        }
        let mut bytes = src.to_vec();
        if let Some(at) = insn.rip_disp {
            if off == 0 && bytes.starts_with(&[0xFF, 0x25]) {
                return Err(HookError::AlreadyPatched);
            }
            fix(&mut bytes, at)?;
        }
        if let Some(at) = insn.rel_off {
            if matches!(insn.flow, Flow::Call32 | Flow::Jmp32 | Flow::Jcc32) {
                fix(&mut bytes, at)?;
            }
        }
        out.extend_from_slice(&bytes);
        off += insn.len;
        if matches!(insn.flow, Flow::Jmp32) {
            // unconditional jump: nothing after it in the stolen range runs; still need >= 5 bytes
            if off < PATCH_LEN {
                return Err(HookError::TooShort { offset: off });
            }
        }
    }
    write_abs_jmp(&mut out, target + off);
    Ok((off, out))
}

/// Installs an inline hook at `target` redirecting to `hook`. Safe while the target may be
/// running on other threads (see [`write_code`]).
pub unsafe fn install(target: usize, hook: usize) -> Result<Hook, HookError> {
    install_inner(target, hook, None)
}

/// Hooks `target` through the multiplexer ([`chain`]) as a plain wrap of priority 0 owned by
/// `owner` (a mod id). The handler calls on through `slot`, exactly as with [`install_into`]:
/// alone on the target, `slot` holds the trampoline; in a chain, the next handler.
pub unsafe fn hook(target: usize, owner: &'static str, hook: usize, slot: &'static AtomicUsize) -> Result<Hook, HookError> {
    chain::register(target, chain::Link::wrap(owner, 0, hook, slot))
}

/// Like [`install`], but publishes the trampoline into `slot` BEFORE the target is patched, so a
/// thread that enters the hook the instant the jump is written already finds a valid trampoline.
pub unsafe fn install_into(target: usize, hook: usize, slot: &AtomicUsize) -> Result<Hook, HookError> {
    install_inner(target, hook, Some(slot))
}

unsafe fn install_inner(target: usize, hook: usize, slot: Option<&AtomicUsize>) -> Result<Hook, HookError> {
    if target == 0 || hook == 0 {
        return Err(HookError::Null);
    }
    let mut code = [0u8; 32];
    if !read_mem(target, &mut code) {
        return Err(HookError::Unreadable);
    }
    let mut original = [0u8; 16];
    original.copy_from_slice(&code[..16]);
    if code[0] == 0xE9 || (code[0] == 0xFF && code[1] == 0x25) {
        return Err(HookError::AlreadyPatched);
    }
    // Trampoline: up to 15+5 stolen bytes (+ growth none, same lengths) + abs jmp; relay: abs jmp.
    let mem = alloc_near(target, 64 + ABS_JMP_LEN).ok_or(HookError::NoNearMemory)?;
    let tramp = mem;
    let (stolen, tbytes) = relocate(&code, target, tramp)?;
    let relay = tramp + ((tbytes.len() + 15) & !15);
    if relay + RELAY_LEN > mem + 64 + ABS_JMP_LEN || relay % 8 != 0 {
        return Err(HookError::NoNearMemory);
    }
    let mut rbytes = vec![0xFF, 0x25, 0x02, 0x00, 0x00, 0x00, 0xCC, 0xCC];
    rbytes.extend_from_slice(&(hook as u64).to_le_bytes());
    std::ptr::copy_nonoverlapping(tbytes.as_ptr(), tramp as *mut u8, tbytes.len());
    std::ptr::copy_nonoverlapping(rbytes.as_ptr(), relay as *mut u8, rbytes.len());
    FlushInstructionCache(GetCurrentProcess(), tramp as *const c_void, 64 + ABS_JMP_LEN);

    let rel = relay as i64 - (target as i64 + PATCH_LEN as i64);
    if rel < i32::MIN as i64 || rel > i32::MAX as i64 {
        return Err(HookError::NoNearMemory);
    }
    let mut patch = vec![0xE9u8];
    patch.extend_from_slice(&(rel as i32).to_le_bytes());
    patch.resize(stolen, 0x90);
    if let Some(s) = slot {
        s.store(tramp, Ordering::Release);
    }
    let first_len = decode(&code).map(|i| i.len).unwrap_or(0);
    write_code(target, &patch, &code[..stolen], first_len >= PATCH_LEN)?;
    Ok(Hook { target, trampoline: tramp, relay, stolen, original })
}

/// How the last patch was written (for logs and tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteMode {
    /// One aligned 8-byte compare-exchange: no thread can see a torn instruction.
    Atomic,
    /// Every other thread was suspended and none was inside the patched bytes.
    Suspended,
}

pub static LAST_WRITE_MODE: Mutex<Option<WriteMode>> = Mutex::new(None);
/// Patches that had to wait because a suspended thread sat inside the bytes (retry count).
pub static SUSPEND_RETRIES: AtomicUsize = AtomicUsize::new(0);
/// Test switch: always take the suspend-all-threads path (live proof of that path; the atomic
/// path is the one real il2cpp prologues normally get).
pub static FORCE_SUSPEND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Replaces `expect` (the bytes currently at `target`) with `bytes`, safe while other threads may
/// be running the code:
/// - when the bytes fit one aligned 8-byte word and `single_insn` (a thread can only stand at the
///   start of the range, never inside it), a single `lock cmpxchg` writes them;
/// - otherwise every other thread of the process is suspended, the write waits until no thread's
///   RIP lies strictly inside the range, then threads resume. Nothing allocates or logs while
///   threads are suspended (a suspended thread may hold the heap lock).
pub unsafe fn write_code(target: usize, bytes: &[u8], expect: &[u8], single_insn: bool) -> Result<WriteMode, HookError> {
    let n = bytes.len();
    let mut old = 0u32;
    if VirtualProtect(target as *mut c_void, n, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
        return Err(HookError::Protect);
    }
    let aligned = target & !7;
    let mode = if single_insn && !FORCE_SUSPEND.load(Ordering::Relaxed) && (target - aligned) + n <= 8 && expect.len() == n {
        let word = &*(aligned as *const std::sync::atomic::AtomicU64);
        let cur = word.load(Ordering::SeqCst);
        let mut cur_b = cur.to_le_bytes();
        let off = target - aligned;
        if &cur_b[off..off + n] != expect {
            let mut tmp = 0u32;
            VirtualProtect(target as *mut c_void, n, old, &mut tmp);
            return Err(HookError::AlreadyPatched);
        }
        cur_b[off..off + n].copy_from_slice(bytes);
        let new = u64::from_le_bytes(cur_b);
        match word.compare_exchange(cur, new, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => WriteMode::Atomic,
            Err(_) => {
                let mut tmp = 0u32;
                VirtualProtect(target as *mut c_void, n, old, &mut tmp);
                return Err(HookError::AlreadyPatched);
            }
        }
    } else {
        if !write_suspended(target, bytes) {
            let mut tmp = 0u32;
            VirtualProtect(target as *mut c_void, n, old, &mut tmp);
            return Err(HookError::Busy);
        }
        WriteMode::Suspended
    };
    let mut tmp = 0u32;
    VirtualProtect(target as *mut c_void, n, old, &mut tmp);
    FlushInstructionCache(GetCurrentProcess(), target as *const c_void, n);
    *LAST_WRITE_MODE.lock().unwrap_or_else(|p| p.into_inner()) = Some(mode);
    Ok(mode)
}

const MAX_THREADS: usize = 4096;

/// Suspends every other thread, waits until none is inside `(target, target+len)`, writes, resumes.
/// Returns false (nothing written) if some thread was inside the range on every attempt: writing
/// anyway could resume that thread in the middle of the new bytes.
unsafe fn write_suspended(target: usize, bytes: &[u8]) -> bool {
    // Allocated BEFORE any thread is suspended.
    let mut handles: Vec<HANDLE> = Vec::with_capacity(MAX_THREADS);
    let me = GetCurrentThreadId();
    let pid = GetCurrentProcessId();
    let lo = target as u64;
    let hi = (target + bytes.len()) as u64;
    let mut ctx: Box<Context64> = Box::new(Context64 { bytes: [0; 1232] });
    for _attempt in 0..200u32 {
        handles.clear();
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap != INVALID_HANDLE_VALUE && !snap.is_null() {
            let mut e = ThreadEntry32 { size: std::mem::size_of::<ThreadEntry32>() as u32, usage: 0, thread_id: 0, owner_pid: 0, base_pri: 0, delta_pri: 0, flags: 0 };
            let mut ok = Thread32First(snap, &mut e) != 0;
            while ok {
                if e.owner_pid == pid && e.thread_id != me && handles.len() < MAX_THREADS {
                    let h = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, 0, e.thread_id);
                    if !h.is_null() {
                        if SuspendThread(h) != u32::MAX {
                            handles.push(h);
                        } else {
                            CloseHandle(h);
                        }
                    }
                }
                e.size = std::mem::size_of::<ThreadEntry32>() as u32;
                ok = Thread32Next(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        // A thread standing exactly at `target` is fine (it will run the new jump); one strictly
        // inside the range would resume in the middle of the new bytes.
        let mut inside = false;
        for &h in &handles {
            ctx.bytes[Context64::FLAGS_OFF..Context64::FLAGS_OFF + 4].copy_from_slice(&CONTEXT_CONTROL_AMD64.to_le_bytes());
            if GetThreadContext(h, &mut *ctx) != 0 {
                let rip = ctx.rip();
                if rip > lo && rip < hi {
                    inside = true;
                    break;
                }
            }
        }
        if !inside {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target as *mut u8, bytes.len());
        }
        for &h in &handles {
            ResumeThread(h);
            CloseHandle(h);
        }
        if !inside {
            return true;
        }
        SUSPEND_RETRIES.fetch_add(1, Ordering::Relaxed);
        Sleep(1);
    }
    false
}

/// Restores the original bytes (the trampoline memory is leaked on purpose: a thread may still
/// be inside it).
pub unsafe fn remove(h: &Hook) -> bool {
    let mut cur = vec![0u8; h.stolen];
    if !read_mem(h.target, &mut cur) {
        return false;
    }
    // The patch is one jmp instruction: a thread can only stand at its start.
    write_code(h.target, &h.original[..h.stolen], &cur, true).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relocates_rip_relative_lea() {
        // mov [rsp+8],rcx ; push rdi ; sub rsp,20h ; lea rdx,[rip+0x100] ; ...
        let code = [
            0x48, 0x89, 0x4C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8D, 0x15, 0x00, 0x01, 0x00, 0x00, 0x90,
        ];
        let target = 0x1_4000_0000usize;
        let tramp = 0x1_3000_0000usize;
        let (stolen, t) = relocate(&code, target, tramp).unwrap();
        assert_eq!(stolen, 5); // only the first instruction is needed for a 5-byte jmp
        assert_eq!(&t[..5], &code[..5]);
        assert_eq!(&t[5..7], &[0xFF, 0x25]);
        assert_eq!(u64::from_le_bytes(t[11..19].try_into().unwrap()), (target + 5) as u64);

        // Force the lea into the stolen range: start at sub rsp (4 bytes) so the lea is needed.
        let code2 = &code[6..];
        let (stolen, t) = relocate(code2, target, tramp).unwrap();
        assert_eq!(stolen, 4 + 7);
        let disp = i32::from_le_bytes(t[4 + 3..4 + 7].try_into().unwrap()) as i64;
        let abs_old = (target + 11) as i64 + 0x100;
        assert_eq!(tramp as i64 + 11 + disp, abs_old);
    }

    #[test]
    fn refuses_rel8_and_short_and_patched() {
        assert!(matches!(relocate(&[0x74, 0x02, 0x90, 0x90, 0x90, 0x90, 0x90], 0x1000, 0x2000), Err(HookError::Rel8Branch { .. })));
        assert!(matches!(relocate(&[0x90, 0xC3, 0xCC, 0xCC, 0xCC, 0xCC], 0x1000, 0x2000), Err(HookError::TooShort { .. })));
        assert!(matches!(relocate(&[0xE9, 0, 0, 0, 0, 0x90], 0x1000, 0x2000), Err(HookError::AlreadyPatched)));
        assert!(matches!(relocate(&[0xC4, 0xE2, 0x79, 0x18, 0, 0], 0x1000, 0x2000), Err(HookError::Undecodable { .. })));
        // rip-relative target too far from the trampoline
        let far = [0x48, 0x8D, 0x05, 0, 0, 0, 0x7F];
        assert!(matches!(relocate(&far, 0x1_0000_0000, 0x7_0000_0000), Err(HookError::RelocOutOfRange { .. })));
    }

    #[test]
    fn relocates_call_rel32() {
        // call +0x10 ; ret
        let code = [0xE8, 0x10, 0x00, 0x00, 0x00, 0xC3];
        let target = 0x5000_0000usize;
        let tramp = 0x4000_0000usize;
        let (stolen, t) = relocate(&code, target, tramp).unwrap();
        assert_eq!(stolen, 5);
        let d = i32::from_le_bytes(t[1..5].try_into().unwrap()) as i64;
        assert_eq!(tramp as i64 + 5 + d, target as i64 + 5 + 0x10);
    }

    // Live round-trip: build a small function in executable memory with a MSVC-style prologue
    // (including a RIP-relative load), hook it, call through hook + trampoline, then unhook.
    static mut TRAMP: usize = 0;
    static mut HOOK_HITS: u32 = 0;
    extern "C" fn hook_fn(a: u64, b: u64) -> u64 {
        unsafe {
            HOOK_HITS += 1;
            let orig: extern "C" fn(u64, u64) -> u64 = std::mem::transmute(TRAMP);
            orig(a, b) + 1000
        }
    }

    #[test]
    fn live_hook_round_trip() {
        unsafe {
            let mem = VirtualAlloc(std::ptr::null_mut(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert!(mem != 0);
            // data qword at mem+0x100 = 7
            *((mem + 0x100) as *mut u64) = 7;
            // f(a,b) = a + b + [rip-rel data]
            let mut code: Vec<u8> = vec![
                0x48, 0x89, 0x54, 0x24, 0x10, // mov [rsp+10h], rdx
                0x48, 0x89, 0x4C, 0x24, 0x08, // mov [rsp+8], rcx
                0x57, // push rdi
                0x48, 0x83, 0xEC, 0x20, // sub rsp, 20h
                0x48, 0x8B, 0x05, 0, 0, 0, 0, // mov rax, [rip+X]
                0x48, 0x03, 0xC1, // add rax, rcx
                0x48, 0x03, 0xC2, // add rax, rdx
                0x48, 0x83, 0xC4, 0x20, // add rsp, 20h
                0x5F, // pop rdi
                0xC3, // ret
            ];
            let next = mem + 22;
            let disp = (mem + 0x100) as i64 - next as i64;
            code[18..22].copy_from_slice(&(disp as i32).to_le_bytes());
            std::ptr::copy_nonoverlapping(code.as_ptr(), mem as *mut u8, code.len());
            let f: extern "C" fn(u64, u64) -> u64 = std::mem::transmute(mem);
            assert_eq!(f(1, 2), 10);

            let h = install(mem, hook_fn as *const () as usize).expect("install");
            TRAMP = h.trampoline;
            assert_eq!(f(1, 2), 1010);
            assert_eq!(HOOK_HITS, 1);
            assert!(matches!(install(mem, hook_fn as *const () as usize), Err(HookError::AlreadyPatched)));
            assert!(remove(&h));
            assert_eq!(f(1, 2), 10);
        }
    }

    // Mid-run install: other threads call the function in a tight loop while it is hooked and
    // unhooked repeatedly. Covers both write paths (aligned single-instruction prologue ->
    // atomic; two-instruction prologue -> suspend + RIP check).
    // The trampoline is published through the slot BEFORE the patch goes live (install_into);
    // storing it after install() returned left a window where a caller thread jumped to 0.
    static TRAMP2: AtomicUsize = AtomicUsize::new(0);
    static HITS2: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn hook2(a: u64, b: u64) -> u64 {
        HITS2.fetch_add(1, Ordering::Relaxed);
        unsafe {
            let orig: extern "C" fn(u64, u64) -> u64 = std::mem::transmute(TRAMP2.load(Ordering::Acquire));
            orig(a, b)
        }
    }

    fn hammer_case(code: &[u8], expect_mode: WriteMode) {
        unsafe {
            let mem = VirtualAlloc(std::ptr::null_mut(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert!(mem != 0);
            std::ptr::copy_nonoverlapping(code.as_ptr(), mem as *mut u8, code.len());
            let f: extern "C" fn(u64, u64) -> u64 = std::mem::transmute(mem);
            assert_eq!(f(2, 3), 5);
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let mut ts = Vec::new();
            for _ in 0..3 {
                let stop = stop.clone();
                ts.push(std::thread::spawn(move || {
                    let f: extern "C" fn(u64, u64) -> u64 = std::mem::transmute(mem);
                    let mut n = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        assert_eq!(f(n, 1), n + 1);
                        n = n.wrapping_add(1) & 0xFFFF;
                    }
                }));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            for _ in 0..20 {
                let h = install_into(mem, hook2 as *const () as usize, &TRAMP2).expect("install while running");
                assert_eq!(*LAST_WRITE_MODE.lock().unwrap(), Some(expect_mode));
                std::thread::sleep(std::time::Duration::from_millis(5));
                assert!(remove(&h));
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            stop.store(true, Ordering::Relaxed);
            for t in ts {
                t.join().expect("caller thread crashed or saw a wrong result");
            }
            assert!(HITS2.load(Ordering::Relaxed) > 0, "hook never hit");
        }
    }

    #[test]
    fn install_while_other_threads_run_it() {
        // f(a,b)=a+b with a 5-byte first instruction at a 16-aligned address -> atomic write.
        let atomic = [
            0x48, 0x89, 0x54, 0x24, 0x10, // mov [rsp+10h], rdx
            0x48, 0x89, 0x4C, 0x24, 0x08, // mov [rsp+8], rcx
            0x48, 0x8B, 0xC1, // mov rax, rcx
            0x48, 0x03, 0xC2, // add rax, rdx
            0xC3,
        ];
        hammer_case(&atomic, WriteMode::Atomic);
        // First instruction is 1 byte (push rdi), so the jump covers two instructions -> suspend.
        let suspended = [
            0x57, // push rdi
            0x48, 0x83, 0xEC, 0x20, // sub rsp, 20h
            0x48, 0x8B, 0xC1, // mov rax, rcx
            0x48, 0x03, 0xC2, // add rax, rdx
            0x48, 0x83, 0xC4, 0x20, // add rsp, 20h
            0x5F, // pop rdi
            0xC3,
        ];
        hammer_case(&suspended, WriteMode::Suspended);
    }
}
