//! Hand-declared Win32 / ntdll surface. Kept small on purpose (no windows-sys dependency).
#![allow(non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::c_void;

pub type HMODULE = *mut c_void;
pub type HANDLE = *mut c_void;

pub const PAGE_READWRITE: u32 = 0x04;
pub const PAGE_EXECUTE_READ: u32 = 0x20;
pub const PAGE_EXECUTE_READWRITE: u32 = 0x40;
pub const PAGE_EXECUTE: u32 = 0x10;
pub const PAGE_EXECUTE_WRITECOPY: u32 = 0x80;
pub const MEM_COMMIT: u32 = 0x1000;
pub const MEM_RESERVE: u32 = 0x2000;
pub const MEM_RELEASE: u32 = 0x8000;
pub const MEM_FREE: u32 = 0x10000;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct MemoryBasicInformation {
    pub base: usize,
    pub alloc_base: usize,
    pub alloc_protect: u32,
    pub partition_id: u16,
    pub _pad: u16,
    pub region_size: usize,
    pub state: u32,
    pub protect: u32,
    pub ty: u32,
    pub _pad2: u32,
}

#[repr(C)]
pub struct SystemInfo {
    pub processor_arch: u16,
    pub reserved: u16,
    pub page_size: u32,
    pub min_app_addr: usize,
    pub max_app_addr: usize,
    pub active_mask: usize,
    pub n_processors: u32,
    pub processor_type: u32,
    pub alloc_granularity: u32,
    pub level: u16,
    pub revision: u16,
}

#[repr(C)]
pub struct UnicodeString {
    pub length: u16,
    pub max_length: u16,
    pub buffer: *const u16,
}

#[repr(C)]
pub struct LdrDllNotificationData {
    pub flags: u32,
    pub full_dll_name: *const UnicodeString,
    pub base_dll_name: *const UnicodeString,
    pub dll_base: *mut c_void,
    pub size_of_image: u32,
}

pub type LdrDllNotificationFn = unsafe extern "system" fn(u32, *const LdrDllNotificationData, *mut c_void);
pub type LdrRegisterDllNotificationFn =
    unsafe extern "system" fn(u32, LdrDllNotificationFn, *mut c_void, *mut *mut c_void) -> i32;

#[link(name = "kernel32")]
extern "system" {
    pub fn LoadLibraryW(name: *const u16) -> HMODULE;
    pub fn GetModuleHandleW(name: *const u16) -> HMODULE;
    pub fn GetProcAddress(h: HMODULE, name: *const u8) -> *const c_void;
    pub fn GetModuleFileNameW(h: HMODULE, buf: *mut u16, size: u32) -> u32;
    pub fn GetSystemDirectoryW(buf: *mut u16, size: u32) -> u32;
    pub fn GetCurrentThreadId() -> u32;
    pub fn RtlCaptureStackBackTrace(skip: u32, n: u32, out: *mut *mut c_void, hash: *mut u32) -> u16;
    pub fn RtlLookupFunctionEntry(pc: usize, base: *mut usize, history: *mut c_void) -> *const c_void;
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn GetTickCount64() -> u64;
    pub fn DisableThreadLibraryCalls(h: HMODULE) -> i32;
    pub fn VirtualQuery(addr: *const c_void, buf: *mut MemoryBasicInformation, len: usize) -> usize;
    pub fn VirtualAlloc(addr: *mut c_void, size: usize, ty: u32, protect: u32) -> *mut c_void;
    pub fn VirtualFree(addr: *mut c_void, size: usize, ty: u32) -> i32;
    pub fn VirtualProtect(addr: *mut c_void, size: usize, new: u32, old: *mut u32) -> i32;
    pub fn FlushInstructionCache(p: HANDLE, addr: *const c_void, size: usize) -> i32;
    pub fn ReadProcessMemory(p: HANDLE, addr: *const c_void, buf: *mut c_void, size: usize, read: *mut usize) -> i32;
    pub fn GetSystemInfo(info: *mut SystemInfo);
    pub fn TerminateProcess(p: HANDLE, code: u32) -> i32;
}

// Thread enumeration / suspension (detour engine: safe patching while the game runs).
pub const TH32CS_SNAPTHREAD: u32 = 0x4;
pub const THREAD_SUSPEND_RESUME: u32 = 0x2;
pub const THREAD_GET_CONTEXT: u32 = 0x8;
pub const THREAD_QUERY_INFORMATION: u32 = 0x40;
pub const CONTEXT_CONTROL_AMD64: u32 = 0x0010_0001;
pub const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;

#[repr(C)]
pub struct ThreadEntry32 {
    pub size: u32,
    pub usage: u32,
    pub thread_id: u32,
    pub owner_pid: u32,
    pub base_pri: i32,
    pub delta_pri: i32,
    pub flags: u32,
}

/// x64 CONTEXT (1232 bytes, 16-byte aligned). Only `ContextFlags` (0x30) and `Rip` (0xF8) are used.
#[repr(C, align(16))]
pub struct Context64 {
    pub bytes: [u8; 1232],
}
impl Context64 {
    pub const FLAGS_OFF: usize = 0x30;
    pub const RIP_OFF: usize = 0xF8;
    pub fn rip(&self) -> u64 {
        u64::from_le_bytes(self.bytes[Self::RIP_OFF..Self::RIP_OFF + 8].try_into().unwrap())
    }
}

#[link(name = "kernel32")]
extern "system" {
    pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    pub fn Thread32First(snap: HANDLE, e: *mut ThreadEntry32) -> i32;
    pub fn Thread32Next(snap: HANDLE, e: *mut ThreadEntry32) -> i32;
    pub fn OpenThread(access: u32, inherit: i32, tid: u32) -> HANDLE;
    pub fn SuspendThread(h: HANDLE) -> u32;
    pub fn ResumeThread(h: HANDLE) -> u32;
    pub fn GetThreadContext(h: HANDLE, ctx: *mut Context64) -> i32;
    pub fn CloseHandle(h: HANDLE) -> i32;
    pub fn Sleep(ms: u32);
}

pub type WndEnumProc = unsafe extern "system" fn(HANDLE, isize) -> i32;

#[link(name = "user32")]
extern "system" {
    pub fn EnumWindows(cb: WndEnumProc, lp: isize) -> i32;
    pub fn GetWindowThreadProcessId(hwnd: HANDLE, pid: *mut u32) -> u32;
    pub fn IsWindowVisible(hwnd: HANDLE) -> i32;
    pub fn GetForegroundWindow() -> HANDLE;
    pub fn GetAsyncKeyState(vk: i32) -> i16;
    pub fn GetClassNameW(hwnd: HANDLE, buf: *mut u16, n: i32) -> i32;
    pub fn SetWindowPos(hwnd: HANDLE, after: HANDLE, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
}

#[link(name = "bcrypt")]
extern "system" {
    pub fn BCryptOpenAlgorithmProvider(h: *mut HANDLE, alg: *const u16, imp: *const u16, flags: u32) -> i32;
    pub fn BCryptCloseAlgorithmProvider(h: HANDLE, flags: u32) -> i32;
    pub fn BCryptCreateHash(
        alg: HANDLE,
        h: *mut HANDLE,
        obj: *mut u8,
        obj_len: u32,
        secret: *const u8,
        secret_len: u32,
        flags: u32,
    ) -> i32;
    pub fn BCryptHashData(h: HANDLE, data: *const u8, len: u32, flags: u32) -> i32;
    pub fn BCryptFinishHash(h: HANDLE, out: *mut u8, len: u32, flags: u32) -> i32;
    pub fn BCryptDestroyHash(h: HANDLE) -> i32;
}

/// True when a window of this process has the keyboard focus.
pub fn focused() -> bool {
    unsafe {
        let h = GetForegroundWindow();
        let mut pid = 0;
        !h.is_null() && GetWindowThreadProcessId(h, &mut pid) != 0 && pid == GetCurrentProcessId()
    }
}

/// Is the key with this virtual key code held right now (whichever window has the focus).
pub fn key_held(vk: i32) -> bool {
    unsafe { GetAsyncKeyState(vk) < 0 }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub unsafe fn gpa(h: HMODULE, name: &[u8], missing: &mut usize) -> usize {
    let p = GetProcAddress(h, name.as_ptr()) as usize;
    if p == 0 {
        *missing += 1;
    }
    p
}

pub fn module_path(h: HMODULE) -> String {
    let mut buf = vec![0u16; 1024];
    let n = unsafe { GetModuleFileNameW(h, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

pub fn system_dir() -> String {
    let mut buf = vec![0u16; 520];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

pub fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// Copies `out.len()` bytes from `addr` without faulting (ReadProcessMemory on self).
pub fn read_mem(addr: usize, out: &mut [u8]) -> bool {
    if addr == 0 {
        return false;
    }
    let mut got = 0usize;
    let ok = unsafe {
        ReadProcessMemory(GetCurrentProcess(), addr as *const c_void, out.as_mut_ptr() as *mut c_void, out.len(), &mut got)
    };
    ok != 0 && got == out.len()
}

pub fn read_usize(addr: usize) -> Option<usize> {
    let mut b = [0u8; 8];
    if read_mem(addr, &mut b) {
        Some(usize::from_le_bytes(b))
    } else {
        None
    }
}

/// Reads a NUL-terminated C string safely (max `max` bytes).
pub fn read_cstr(addr: usize, max: usize) -> Option<String> {
    if addr == 0 {
        return None;
    }
    let mut out = Vec::new();
    let mut chunk = [0u8; 1];
    for i in 0..max {
        if !read_mem(addr + i, &mut chunk) {
            return None;
        }
        if chunk[0] == 0 {
            return Some(String::from_utf8_lossy(&out).into_owned());
        }
        out.push(chunk[0]);
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

pub fn query(addr: usize) -> Option<MemoryBasicInformation> {
    let mut m = MemoryBasicInformation::default();
    let n = unsafe { VirtualQuery(addr as *const c_void, &mut m, std::mem::size_of::<MemoryBasicInformation>()) };
    if n == 0 {
        None
    } else {
        Some(m)
    }
}

pub fn is_executable(protect: u32) -> bool {
    matches!(protect & 0xFF, PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY)
}

/// Read a module's PE header fields: (TimeDateStamp, SizeOfImage).
pub fn pe_ident(base: usize) -> Option<(u32, u32)> {
    let mut b4 = [0u8; 4];
    if !read_mem(base + 0x3C, &mut b4) {
        return None;
    }
    let nt = base + u32::from_le_bytes(b4) as usize;
    let mut sig = [0u8; 4];
    if !read_mem(nt, &mut sig) || &sig != b"PE\0\0" {
        return None;
    }
    let mut ts = [0u8; 4];
    let mut size = [0u8; 4];
    // FILE_HEADER.TimeDateStamp at nt+8; OPTIONAL_HEADER (PE32+) SizeOfImage at nt+24+56.
    if !read_mem(nt + 8, &mut ts) || !read_mem(nt + 24 + 56, &mut size) {
        return None;
    }
    Some((u32::from_le_bytes(ts), u32::from_le_bytes(size)))
}
