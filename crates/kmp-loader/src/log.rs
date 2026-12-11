//! File log at `<home>/logs/kmp.log`, rotated at start and when it grows past the size cap.
//! `<home>` is `%KMP_HOME%` if set (test rigs), else `%LOCALAPPDATA%/kingdom-multiplayer`.

use std::fmt;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

struct LogState {
    file: Option<std::fs::File>,
    written: u64,
}

static LOG: Mutex<LogState> = Mutex::new(LogState { file: None, written: 0 });
static MAX_BYTES: AtomicU64 = AtomicU64::new(4 * 1024 * 1024);
const KEEP: usize = 3;

pub fn home_dir() -> PathBuf {
    if let Some(h) = std::env::var_os("KMP_HOME") {
        if !h.is_empty() {
            return PathBuf::from(h);
        }
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("kingdom-multiplayer")
}

pub fn log_dir() -> PathBuf {
    home_dir().join("logs")
}

fn log_path(i: usize) -> PathBuf {
    if i == 0 {
        log_dir().join("kmp.log")
    } else {
        log_dir().join(format!("kmp.{i}.log"))
    }
}

fn rotate() {
    let _ = std::fs::remove_file(log_path(KEEP));
    for i in (0..KEEP).rev() {
        let _ = std::fs::rename(log_path(i), log_path(i + 1));
    }
}

pub fn set_max_bytes(n: u64) {
    MAX_BYTES.store(n.max(64 * 1024), Ordering::Relaxed);
}

/// Opens a fresh log (rotating the previous run's file). Safe to call more than once.
pub fn init() {
    let mut g = match LOG.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    if g.file.is_some() {
        return;
    }
    let _ = std::fs::create_dir_all(log_dir());
    rotate();
    g.file = std::fs::OpenOptions::new().create(true).append(true).open(log_path(0)).ok();
    g.written = 0;
}

pub fn write(level: &str, args: fmt::Arguments) {
    let mut g = match LOG.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    if g.file.is_none() {
        let _ = std::fs::create_dir_all(log_dir());
        g.file = std::fs::OpenOptions::new().create(true).append(true).open(log_path(0)).ok();
    }
    let wall = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let line = format!("{wall} tid={:<6} {level:<5} {args}\n", unsafe { crate::win::GetCurrentThreadId() });
    if let Some(f) = g.file.as_mut() {
        let _ = f.write_all(line.as_bytes());
        let _ = f.flush();
    }
    g.written += line.len() as u64;
    if g.written > MAX_BYTES.load(Ordering::Relaxed) {
        g.file = None;
        rotate();
        g.file = std::fs::OpenOptions::new().create(true).append(true).open(log_path(0)).ok();
        g.written = 0;
    }
}

#[macro_export]
macro_rules! info { ($($t:tt)*) => { $crate::log::write("INFO", format_args!($($t)*)) } }
#[macro_export]
macro_rules! warn { ($($t:tt)*) => { $crate::log::write("WARN", format_args!($($t)*)) } }
#[macro_export]
macro_rules! error { ($($t:tt)*) => { $crate::log::write("ERROR", format_args!($($t)*)) } }
