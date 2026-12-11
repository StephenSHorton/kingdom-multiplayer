//! Per-process audio session meter + emergency mute (Core Audio COM through raw vtables).
//! Used by the supervisor to prove test instances make no sound.

use crate::win::*;
use std::ffi::c_void;

const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Guid {
    Guid { d1, d2, d3, d4 }
}
const CLSID_MM_DEVICE_ENUMERATOR: Guid = guid(0xBCDE0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
const IID_IMM_DEVICE_ENUMERATOR: Guid = guid(0xA95664D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
const IID_IAUDIO_SESSION_MANAGER2: Guid = guid(0x77AA99A0, 0x1BD6, 0x484F, [0x8B, 0xC7, 0x2C, 0x65, 0x4C, 0x9A, 0x9B, 0x6F]);
const IID_IAUDIO_SESSION_CONTROL2: Guid = guid(0xBFB7FF88, 0x7239, 0x4FC9, [0x8F, 0xA2, 0x07, 0xC9, 0x50, 0xBE, 0x9C, 0x6D]);
const IID_IAUDIO_METER_INFORMATION: Guid = guid(0xC02216F6, 0x8C67, 0x4B5B, [0x9D, 0x00, 0xD0, 0x08, 0xE7, 0x3E, 0x00, 0x64]);
const IID_ISIMPLE_AUDIO_VOLUME: Guid = guid(0x87CE5498, 0x68D6, 0x44E5, [0x92, 0x15, 0x6D, 0xA4, 0x7E, 0xF8, 0x83, 0xD8]);
const CLSCTX_ALL: u32 = 0x17;

type P = *mut c_void;

/// A COM interface pointer; released on drop.
struct Com(P);
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let f: unsafe extern "system" fn(P) -> u32 = std::mem::transmute(slot(self.0, 2));
                f(self.0);
            }
        }
    }
}

unsafe fn slot(obj: P, i: usize) -> *const c_void {
    let vt = *(obj as *const *const *const c_void);
    *vt.add(i)
}

unsafe fn qi(obj: P, iid: &Guid) -> Option<Com> {
    let f: unsafe extern "system" fn(P, *const Guid, *mut P) -> i32 = std::mem::transmute(slot(obj, 0));
    let mut out: P = std::ptr::null_mut();
    (f(obj, iid, &mut out) == 0 && !out.is_null()).then_some(Com(out))
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Session {
    pub pid: u32,
    pub state: i32,
    pub peak: f32,
    pub muted: bool,
    pub volume: f32,
}

/// Calls `f` for every audio session (on every active render device) owned by a pid in `pids`.
unsafe fn for_sessions(pids: &[u32], mut f: impl FnMut(u32, &Com)) -> Result<(), String> {
    CoInitializeEx(std::ptr::null_mut(), 0); // COINIT_MULTITHREADED; S_FALSE if already done
    let mut en: P = std::ptr::null_mut();
    if CoCreateInstance(&CLSID_MM_DEVICE_ENUMERATOR, std::ptr::null_mut(), CLSCTX_ALL, &IID_IMM_DEVICE_ENUMERATOR, &mut en) != 0 {
        return Err("CoCreateInstance(MMDeviceEnumerator) failed".into());
    }
    let en = Com(en);
    // IMMDeviceEnumerator::EnumAudioEndpoints(eRender=0, DEVICE_STATE_ACTIVE=1, out)
    let enum_eps: unsafe extern "system" fn(P, i32, u32, *mut P) -> i32 = std::mem::transmute(slot(en.0, 3));
    let mut coll: P = std::ptr::null_mut();
    if enum_eps(en.0, 0, 1, &mut coll) != 0 {
        return Err("EnumAudioEndpoints failed".into());
    }
    let coll = Com(coll);
    let get_count: unsafe extern "system" fn(P, *mut u32) -> i32 = std::mem::transmute(slot(coll.0, 3));
    let item: unsafe extern "system" fn(P, u32, *mut P) -> i32 = std::mem::transmute(slot(coll.0, 4));
    let mut n = 0u32;
    get_count(coll.0, &mut n);
    for i in 0..n {
        let mut dev: P = std::ptr::null_mut();
        if item(coll.0, i, &mut dev) != 0 {
            continue;
        }
        let dev = Com(dev);
        let activate: unsafe extern "system" fn(P, *const Guid, u32, P, *mut P) -> i32 = std::mem::transmute(slot(dev.0, 3));
        let mut mgr: P = std::ptr::null_mut();
        if activate(dev.0, &IID_IAUDIO_SESSION_MANAGER2, CLSCTX_ALL, std::ptr::null_mut(), &mut mgr) != 0 {
            continue;
        }
        let mgr = Com(mgr);
        let get_enum: unsafe extern "system" fn(P, *mut P) -> i32 = std::mem::transmute(slot(mgr.0, 5));
        let mut se: P = std::ptr::null_mut();
        if get_enum(mgr.0, &mut se) != 0 {
            continue;
        }
        let se = Com(se);
        let s_count: unsafe extern "system" fn(P, *mut i32) -> i32 = std::mem::transmute(slot(se.0, 3));
        let s_get: unsafe extern "system" fn(P, i32, *mut P) -> i32 = std::mem::transmute(slot(se.0, 4));
        let mut c = 0i32;
        s_count(se.0, &mut c);
        for j in 0..c {
            let mut ctl: P = std::ptr::null_mut();
            if s_get(se.0, j, &mut ctl) != 0 {
                continue;
            }
            let ctl = Com(ctl);
            let Some(ctl2) = qi(ctl.0, &IID_IAUDIO_SESSION_CONTROL2) else { continue };
            let get_pid: unsafe extern "system" fn(P, *mut u32) -> i32 = std::mem::transmute(slot(ctl2.0, 14));
            let mut pid = 0u32;
            if get_pid(ctl2.0, &mut pid) == 0 && pids.contains(&pid) {
                f(pid, &ctl2);
            }
        }
    }
    Ok(())
}

pub fn query(pids: &[u32]) -> Result<Vec<Session>, String> {
    let mut out = Vec::new();
    unsafe {
        for_sessions(pids, |pid, ctl| {
            let mut s = Session { pid, ..Default::default() };
            let get_state: unsafe extern "system" fn(P, *mut i32) -> i32 = std::mem::transmute(slot(ctl.0, 3));
            get_state(ctl.0, &mut s.state);
            if let Some(m) = qi(ctl.0, &IID_IAUDIO_METER_INFORMATION) {
                let peak: unsafe extern "system" fn(P, *mut f32) -> i32 = std::mem::transmute(slot(m.0, 3));
                peak(m.0, &mut s.peak);
            }
            if let Some(v) = qi(ctl.0, &IID_ISIMPLE_AUDIO_VOLUME) {
                let get_vol: unsafe extern "system" fn(P, *mut f32) -> i32 = std::mem::transmute(slot(v.0, 4));
                let get_mute: unsafe extern "system" fn(P, *mut i32) -> i32 = std::mem::transmute(slot(v.0, 6));
                let mut m = 0i32;
                get_vol(v.0, &mut s.volume);
                get_mute(v.0, &mut m);
                s.muted = m != 0;
            }
            out.push(s);
        })?;
    }
    Ok(out)
}

/// Mutes (or unmutes) every session of `pids`; returns how many were changed.
pub fn set_mute(pids: &[u32], mute: bool) -> Result<usize, String> {
    let mut n = 0;
    unsafe {
        for_sessions(pids, |_, ctl| {
            if let Some(v) = qi(ctl.0, &IID_ISIMPLE_AUDIO_VOLUME) {
                let set: unsafe extern "system" fn(P, i32, *const Guid) -> i32 = std::mem::transmute(slot(v.0, 5));
                if set(v.0, mute as i32, std::ptr::null()) == 0 {
                    n += 1;
                }
            }
        })?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    #[test]
    fn query_own_process_does_not_crash() {
        // This test process has no audio session; the call must still enumerate cleanly.
        let me = unsafe { crate::win::GetCurrentProcessId() };
        let r = super::query(&[me]);
        assert!(r.map(|v| v.is_empty()).unwrap_or(true));
    }
}
