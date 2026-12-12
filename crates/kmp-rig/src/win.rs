//! Hand-declared Win32 surface for the rig (no windows-sys dependency).
#![allow(non_snake_case, clippy::upper_case_acronyms, dead_code)]

use std::ffi::c_void;

pub type HANDLE = *mut c_void;
pub const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;
pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_ABANDONED: u32 = 0x80;
pub const WAIT_TIMEOUT: u32 = 0x102;
pub const PROCESS_TERMINATE: u32 = 0x0001;
pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
pub const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
pub const PROCESS_VM_READ: u32 = 0x0010;
pub const SYNCHRONIZE: u32 = 0x0010_0000;
pub const STILL_ACTIVE: u32 = 259;
pub const TH32CS_SNAPPROCESS: u32 = 0x2;
pub const HANDLE_FLAG_INHERIT: u32 = 0x1;
/// STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE.
pub const STD_HANDLES: [u32; 3] = [-10i32 as u32, -11i32 as u32, -12i32 as u32];

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct FileTime {
    pub lo: u32,
    pub hi: u32,
}
impl FileTime {
    pub fn u64(&self) -> u64 {
        ((self.hi as u64) << 32) | self.lo as u64
    }
}

#[repr(C)]
pub struct ProcessEntry32W {
    pub size: u32,
    pub usage: u32,
    pub pid: u32,
    pub heap_id: usize,
    pub module_id: u32,
    pub threads: u32,
    pub parent_pid: u32,
    pub pri_class_base: i32,
    pub flags: u32,
    pub exe_file: [u16; 260],
}

#[repr(C)]
#[derive(Default)]
pub struct ProcessMemoryCounters {
    pub cb: u32,
    pub page_fault_count: u32,
    pub peak_working_set: usize,
    pub working_set: usize,
    pub quota_peak_paged_pool: usize,
    pub quota_paged_pool: usize,
    pub quota_peak_nonpaged_pool: usize,
    pub quota_nonpaged_pool: usize,
    pub pagefile_usage: usize,
    pub peak_pagefile_usage: usize,
    pub private_usage: usize,
}

#[repr(C)]
#[derive(Default)]
pub struct MemoryStatusEx {
    pub length: u32,
    pub memory_load: u32,
    pub total_phys: u64,
    pub avail_phys: u64,
    pub total_page_file: u64,
    pub avail_page_file: u64,
    pub total_virtual: u64,
    pub avail_virtual: u64,
    pub avail_extended_virtual: u64,
}

#[link(name = "kernel32")]
extern "system" {
    pub fn CreateMutexW(attr: *const c_void, initial: i32, name: *const u16) -> HANDLE;
    pub fn ReleaseMutex(h: HANDLE) -> i32;
    pub fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    pub fn CloseHandle(h: HANDLE) -> i32;
    pub fn OpenProcess(access: u32, inherit: i32, pid: u32) -> HANDLE;
    pub fn TerminateProcess(h: HANDLE, code: u32) -> i32;
    pub fn GetExitCodeProcess(h: HANDLE, code: *mut u32) -> i32;
    pub fn GetProcessTimes(h: HANDLE, c: *mut FileTime, e: *mut FileTime, k: *mut FileTime, u: *mut FileTime) -> i32;
    pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    pub fn Process32FirstW(h: HANDLE, e: *mut ProcessEntry32W) -> i32;
    pub fn Process32NextW(h: HANDLE, e: *mut ProcessEntry32W) -> i32;
    pub fn K32GetProcessMemoryInfo(h: HANDLE, c: *mut ProcessMemoryCounters, cb: u32) -> i32;
    pub fn GlobalMemoryStatusEx(m: *mut MemoryStatusEx) -> i32;
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetStdHandle(which: u32) -> HANDLE;
    pub fn SetHandleInformation(h: HANDLE, mask: u32, flags: u32) -> i32;
    pub fn GetActiveProcessorCount(group: u16) -> u32;
}

#[link(name = "bcrypt")]
extern "system" {
    pub fn BCryptOpenAlgorithmProvider(h: *mut HANDLE, alg: *const u16, imp: *const u16, flags: u32) -> i32;
    pub fn BCryptCloseAlgorithmProvider(h: HANDLE, flags: u32) -> i32;
    pub fn BCryptCreateHash(alg: HANDLE, h: *mut HANDLE, obj: *mut u8, obj_len: u32, secret: *const u8, secret_len: u32, flags: u32) -> i32;
    pub fn BCryptHashData(h: HANDLE, data: *const u8, len: u32, flags: u32) -> i32;
    pub fn BCryptFinishHash(h: HANDLE, out: *mut u8, len: u32, flags: u32) -> i32;
    pub fn BCryptDestroyHash(h: HANDLE) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Guid {
    pub d1: u32,
    pub d2: u16,
    pub d3: u16,
    pub d4: [u8; 8],
}

#[link(name = "ole32")]
extern "system" {
    pub fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    pub fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
    pub fn CoTaskMemFree(p: *mut c_void);
}

#[repr(C)]
pub struct PdhFmtCounterValueItemLarge {
    pub name: *const u16,
    pub status: u32,
    pub _pad: u32,
    pub value: i64,
}

#[link(name = "pdh")]
extern "system" {
    pub fn PdhOpenQueryW(src: *const u16, user: usize, q: *mut HANDLE) -> i32;
    pub fn PdhAddEnglishCounterW(q: HANDLE, path: *const u16, user: usize, c: *mut HANDLE) -> i32;
    pub fn PdhCollectQueryData(q: HANDLE) -> i32;
    pub fn PdhGetFormattedCounterArrayW(c: HANDLE, fmt: u32, size: *mut u32, count: *mut u32, items: *mut u8) -> i32;
    pub fn PdhCloseQuery(q: HANDLE) -> i32;
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub unsafe fn from_wide_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}
