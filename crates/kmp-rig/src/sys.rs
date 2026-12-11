//! Process, memory, CPU, GPU-memory and hashing helpers.

use crate::win::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct Mutex(HANDLE);
unsafe impl Send for Mutex {}

impl Mutex {
    /// Takes a named mutex, waiting up to `ms`. An abandoned mutex (dead owner) counts as taken.
    pub fn take(name: &str, ms: u32) -> Result<Mutex, String> {
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 0, wide(name).as_ptr());
            if h.is_null() {
                return Err(format!("CreateMutex {name} failed"));
            }
            match WaitForSingleObject(h, ms) {
                WAIT_OBJECT_0 => Ok(Mutex(h)),
                WAIT_ABANDONED => {
                    eprintln!("[rig] mutex {name} was abandoned by a dead owner; taken");
                    Ok(Mutex(h))
                }
                _ => {
                    CloseHandle(h);
                    Err(format!("mutex {name} is held by another run"))
                }
            }
        }
    }
}

impl Drop for Mutex {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    pub exe: String,
}

pub fn processes() -> Vec<Proc> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: ProcessEntry32W = std::mem::zeroed();
        e.size = std::mem::size_of::<ProcessEntry32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let n = e.exe_file.iter().position(|c| *c == 0).unwrap_or(260);
            out.push(Proc { pid: e.pid, parent: e.parent_pid, exe: String::from_utf16_lossy(&e.exe_file[..n]) });
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// Process creation time (FILETIME ticks); identifies a pid across reuse.
pub fn creation_time(pid: u32) -> Option<u64> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let (mut c, mut e, mut k, mut u) = (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u);
        CloseHandle(h);
        (ok != 0).then(|| c.u64())
    }
}

/// CPU time used so far (kernel + user), in 100 ns units.
pub fn cpu_time(pid: u32) -> Option<u64> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let (mut c, mut e, mut k, mut u) = (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u);
        CloseHandle(h);
        (ok != 0).then(|| k.u64() + u.u64())
    }
}

/// True if `pid` is running AND was created at `ctime` (guards against pid reuse).
pub fn alive(pid: u32, ctime: u64) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let running = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE;
        CloseHandle(h);
        running && creation_time(pid) == Some(ctime)
    }
}

/// Terminates `pid` only if it is still the process created at `ctime`, then waits for it.
pub fn kill_verified(pid: u32, ctime: u64) -> bool {
    if !alive(pid, ctime) {
        return false;
    }
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let ok = TerminateProcess(h, 1) != 0;
        WaitForSingleObject(h, 15_000);
        CloseHandle(h);
        ok
    }
}

pub struct Mem {
    pub working_set: u64,
    pub private: u64,
    pub peak_working_set: u64,
}

pub fn memory(pid: u32) -> Option<Mem> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut c = ProcessMemoryCounters { cb: std::mem::size_of::<ProcessMemoryCounters>() as u32, ..Default::default() };
        let ok = K32GetProcessMemoryInfo(h, &mut c, c.cb);
        CloseHandle(h);
        (ok != 0).then(|| Mem { working_set: c.working_set as u64, private: c.private_usage as u64, peak_working_set: c.peak_working_set as u64 })
    }
}

/// (available, total) physical memory in bytes.
pub fn system_memory() -> (u64, u64) {
    let mut m = MemoryStatusEx { length: std::mem::size_of::<MemoryStatusEx>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m) };
    (m.avail_phys, m.total_phys)
}

pub fn logical_cpus() -> u32 {
    unsafe { GetActiveProcessorCount(0xFFFF) }.max(1)
}

/// Dedicated GPU memory per pid (bytes), from the "GPU Process Memory" performance counters.
pub fn gpu_dedicated() -> BTreeMap<u32, u64> {
    let mut out = BTreeMap::new();
    unsafe {
        let mut q: HANDLE = std::ptr::null_mut();
        if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != 0 {
            return out;
        }
        let mut c: HANDLE = std::ptr::null_mut();
        if PdhAddEnglishCounterW(q, wide("\\GPU Process Memory(*)\\Dedicated Usage").as_ptr(), 0, &mut c) != 0 || PdhCollectQueryData(q) != 0 {
            PdhCloseQuery(q);
            return out;
        }
        const PDH_FMT_LARGE: u32 = 0x400;
        const PDH_MORE_DATA: i32 = 0x800007D2u32 as i32;
        let (mut size, mut count) = (0u32, 0u32);
        let r = PdhGetFormattedCounterArrayW(c, PDH_FMT_LARGE, &mut size, &mut count, std::ptr::null_mut());
        if r == PDH_MORE_DATA && size > 0 {
            let mut buf = vec![0u8; size as usize + 64];
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_LARGE, &mut size, &mut count, buf.as_mut_ptr()) == 0 {
                let items = buf.as_ptr() as *const PdhFmtCounterValueItemLarge;
                for i in 0..count as usize {
                    let it = &*items.add(i);
                    let name = from_wide_ptr(it.name);
                    // "pid_1234_luid_0x..._phys_0"
                    if let Some(pid) = name.strip_prefix("pid_").and_then(|r| r.split('_').next()).and_then(|p| p.parse::<u32>().ok()) {
                        *out.entry(pid).or_insert(0) += it.value.max(0) as u64;
                    }
                }
            }
        }
        PdhCloseQuery(q);
    }
    out
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    unsafe {
        let mut alg: HANDLE = std::ptr::null_mut();
        if BCryptOpenAlgorithmProvider(&mut alg, wide("SHA256").as_ptr(), std::ptr::null(), 0) != 0 {
            return Err("BCryptOpenAlgorithmProvider".into());
        }
        let mut h: HANDLE = std::ptr::null_mut();
        if BCryptCreateHash(alg, &mut h, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) != 0 {
            BCryptCloseAlgorithmProvider(alg, 0);
            return Err("BCryptCreateHash".into());
        }
        let mut buf = vec![0u8; 1 << 20];
        let mut res = Ok(());
        loop {
            match f.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    BCryptHashData(h, buf.as_ptr(), n as u32, 0);
                }
                Err(e) => {
                    res = Err(format!("{}: {e}", path.display()));
                    break;
                }
            }
        }
        let mut out = [0u8; 32];
        BCryptFinishHash(h, out.as_mut_ptr(), 32, 0);
        BCryptDestroyHash(h);
        BCryptCloseAlgorithmProvider(alg, 0);
        res?;
        Ok(out.iter().map(|b| format!("{b:02x}")).collect())
    }
}

/// sha256 of every file under each root (missing roots are skipped).
pub fn snapshot(roots: &[PathBuf]) -> BTreeMap<String, String> {
    fn walk(p: &Path, out: &mut BTreeMap<String, String>) {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let path = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => walk(&path, out),
                Ok(t) if t.is_file() => {
                    let h = sha256_file(&path).unwrap_or_else(|e| format!("unreadable: {e}"));
                    out.insert(path.to_string_lossy().into_owned(), h);
                }
                _ => {}
            }
        }
    }
    let mut out = BTreeMap::new();
    for r in roots {
        walk(r, &mut out);
    }
    out
}

pub fn diff(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> Vec<String> {
    let mut v = Vec::new();
    for (k, h) in after {
        match before.get(k) {
            None => v.push(format!("added {k}")),
            Some(b) if b != h => v.push(format!("changed {k}")),
            _ => {}
        }
    }
    for k in before.keys() {
        if !after.contains_key(k) {
            v.push(format!("removed {k}"));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vector() {
        let p = std::env::temp_dir().join("kmp-rig-sha-test.txt");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn diff_reports_changes() {
        let a: BTreeMap<_, _> = [("x".to_string(), "1".to_string()), ("y".to_string(), "2".to_string())].into();
        let b: BTreeMap<_, _> = [("x".to_string(), "1".to_string()), ("y".to_string(), "3".to_string()), ("z".to_string(), "4".to_string())].into();
        assert_eq!(diff(&a, &b), vec!["changed y".to_string(), "added z".to_string()]);
    }

    #[test]
    fn own_process_is_visible() {
        let me = unsafe { GetCurrentProcessId() };
        let ct = creation_time(me).unwrap();
        assert!(alive(me, ct));
        assert!(!alive(me, ct + 1));
        assert!(processes().iter().any(|p| p.pid == me));
        assert!(memory(me).unwrap().working_set > 0);
        assert!(system_memory().1 > 0);
    }
}
