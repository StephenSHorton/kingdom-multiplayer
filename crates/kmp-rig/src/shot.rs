//! `kmp-rig shot <i>`: grabs an instance's game window with PrintWindow (no focus change, no
//! input) into `<run>/shot-i<i>-<unix>.bmp`.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

type HWND = *mut c_void;
type HDC = *mut c_void;
type HGDIOBJ = *mut c_void;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    l: i32,
    t: i32,
    r: i32,
    b: i32,
}

#[repr(C)]
#[derive(Default)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    xppm: i32,
    yppm: i32,
    clr_used: u32,
    clr_important: u32,
}

type EnumProc = unsafe extern "system" fn(HWND, isize) -> i32;

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(f: EnumProc, l: isize) -> i32;
    fn GetWindowThreadProcessId(h: HWND, pid: *mut u32) -> u32;
    fn IsWindowVisible(h: HWND) -> i32;
    fn GetClientRect(h: HWND, r: *mut Rect) -> i32;
    fn GetWindowRect(h: HWND, r: *mut Rect) -> i32;
    fn GetDC(h: HWND) -> HDC;
    fn ReleaseDC(h: HWND, dc: HDC) -> i32;
    fn PrintWindow(h: HWND, dc: HDC, flags: u32) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(dc: HDC) -> HDC;
    fn CreateCompatibleBitmap(dc: HDC, w: i32, h: i32) -> HGDIOBJ;
    fn SelectObject(dc: HDC, o: HGDIOBJ) -> HGDIOBJ;
    fn DeleteObject(o: HGDIOBJ) -> i32;
    fn DeleteDC(dc: HDC) -> i32;
    fn GetDIBits(dc: HDC, bmp: HGDIOBJ, start: u32, lines: u32, bits: *mut u8, bi: *mut BitmapInfoHeader, usage: u32) -> i32;
}

struct Find {
    pid: u32,
    best: HWND,
    area: i64,
}

unsafe extern "system" fn enum_cb(h: HWND, l: isize) -> i32 {
    let f = &mut *(l as *mut Find);
    let mut pid = 0;
    GetWindowThreadProcessId(h, &mut pid);
    if pid == f.pid && IsWindowVisible(h) != 0 {
        let mut r = Rect::default();
        GetWindowRect(h, &mut r);
        let a = (r.r - r.l) as i64 * (r.b - r.t) as i64;
        if a > f.area {
            f.area = a;
            f.best = h;
        }
    }
    1
}

/// Captures the biggest visible window of `pid`. PW_RENDERFULLCONTENT (2) so DirectX content is
/// included.
pub fn capture(pid: u32, out_dir: &Path, tag: &str) -> Result<PathBuf, String> {
    unsafe {
        let mut f = Find { pid, best: std::ptr::null_mut(), area: 0 };
        EnumWindows(enum_cb, &mut f as *mut Find as isize);
        if f.best.is_null() {
            return Err(format!("no visible window for pid {pid}"));
        }
        let mut r = Rect::default();
        GetClientRect(f.best, &mut r);
        let (w, h) = (r.r - r.l, r.b - r.t);
        if w <= 0 || h <= 0 {
            return Err("window has no client area (minimised?)".into());
        }
        let wdc = GetDC(f.best);
        let mdc = CreateCompatibleDC(wdc);
        let bmp = CreateCompatibleBitmap(wdc, w, h);
        let old = SelectObject(mdc, bmp);
        // PW_CLIENTONLY (1) | PW_RENDERFULLCONTENT (2)
        let ok = PrintWindow(f.best, mdc, 3);
        let mut bi = BitmapInfoHeader { size: 40, width: w, height: h, planes: 1, bit_count: 24, ..Default::default() };
        let stride = ((w * 3 + 3) & !3) as usize;
        let mut px = vec![0u8; stride * h as usize];
        SelectObject(mdc, old);
        let got = GetDIBits(mdc, bmp, 0, h as u32, px.as_mut_ptr(), &mut bi, 0);
        DeleteObject(bmp);
        DeleteDC(mdc);
        ReleaseDC(f.best, wdc);
        if ok == 0 || got == 0 {
            return Err(format!("PrintWindow={ok} GetDIBits={got}"));
        }
        let mut file = Vec::with_capacity(54 + px.len());
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&((54 + px.len()) as u32).to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        file.extend_from_slice(&54u32.to_le_bytes());
        let hdr: [u8; 40] = std::mem::transmute(bi);
        file.extend_from_slice(&hdr);
        file.extend_from_slice(&px);
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let path = out_dir.join(format!("shot-{tag}-{secs}.bmp"));
        std::fs::write(&path, file).map_err(|e| e.to_string())?;
        Ok(path)
    }
}
