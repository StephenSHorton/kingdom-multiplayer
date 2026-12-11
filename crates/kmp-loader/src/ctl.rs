//! Localhost control channel: line-delimited JSON over TCP on 127.0.0.1 only.
//!
//! Request: one JSON object per line, `{"cmd": "<name>", "id": <any>, ...args}`.
//! Reply: one JSON object per line, `{"id": <echo>, "ok": true|false, ...}`.
//!
//! Commands are registered in a table ([`register`]). A command either runs on the network
//! thread (cheap, no il2cpp: `ping`) or is queued for the Unity main thread, where
//! [`drain`] runs it from a main-thread engine hook. The network thread waits for the reply
//! with a timeout, so a game that is not ticking yet answers `main thread not ticking`.

use crate::json::Json;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub type Handler = fn(&Json) -> Json;

#[derive(Clone, Copy)]
pub struct Command {
    pub name: &'static str,
    /// true: queued and run on the Unity main thread; false: run on the network thread.
    pub main_thread: bool,
    pub handler: Handler,
    pub help: &'static str,
}

struct Job {
    req: Json,
    handler: Handler,
    tx: mpsc::Sender<Json>,
    /// After this instant the caller has given up: the job is dropped, never run late
    /// (a timed-out `quit` or `call` must not fire minutes after the error reply).
    deadline: Instant,
}

static COMMANDS: Mutex<Vec<Command>> = Mutex::new(Vec::new());
static QUEUE: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());
static PORT: AtomicU16 = AtomicU16::new(0);
static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
pub static REQUESTS: AtomicU64 = AtomicU64::new(0);
pub static DRAINED: AtomicU64 = AtomicU64::new(0);
pub static EXPIRED: AtomicU64 = AtomicU64::new(0);

const MAX_CONNECTIONS: usize = 8;
const MAX_LINE: usize = 64 * 1024;
const DEFAULT_TIMEOUT_MS: u64 = 10_000;
const MAX_JOBS_PER_TICK: usize = 16;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Adds (or replaces) a command. Later milestones register their own (M3: menu driving).
pub fn register(c: Command) {
    let mut t = lock(&COMMANDS);
    t.retain(|x| x.name != c.name);
    t.push(c);
}

pub fn commands() -> Vec<Command> {
    lock(&COMMANDS).clone()
}

pub fn port() -> u16 {
    PORT.load(Ordering::Relaxed)
}

/// Binds 127.0.0.1:`port` and serves on a background thread. Never binds another interface.
pub fn start(port: u16) -> Result<u16, String> {
    let l = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("bind 127.0.0.1:{port}: {e}"))?;
    let bound = l.local_addr().map(|a| a.port()).unwrap_or(port);
    PORT.store(bound, Ordering::Relaxed);
    std::thread::Builder::new()
        .name("kmp-ctl".into())
        .spawn(move || {
            for s in l.incoming() {
                let Ok(s) = s else { continue };
                if CONNECTIONS.load(Ordering::Acquire) >= MAX_CONNECTIONS {
                    let mut s = s;
                    let _ = s.write_all(b"{\"ok\":false,\"error\":\"too many connections\"}\n");
                    continue;
                }
                CONNECTIONS.fetch_add(1, Ordering::AcqRel);
                let _ = std::thread::Builder::new().name("kmp-ctl-conn".into()).spawn(move || {
                    let _ = catch_unwind(AssertUnwindSafe(|| serve(s)));
                    CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                });
            }
        })
        .map_err(|e| format!("spawn: {e}"))?;
    Ok(bound)
}

fn serve(s: TcpStream) {
    let _ = s.set_nodelay(true);
    let Ok(mut w) = s.try_clone() else { return };
    let mut r = BufReader::new(s);
    let mut line = String::new();
    loop {
        line.clear();
        match r.by_ref().take(MAX_LINE as u64 + 1).read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(n) if n > MAX_LINE => {
                let _ = w.write_all(b"{\"ok\":false,\"error\":\"line too long\"}\n");
                return;
            }
            Ok(_) => {}
        }
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let reply = handle_line(t);
        let mut out = reply.dump();
        out.push('\n');
        if w.write_all(out.as_bytes()).is_err() {
            return;
        }
    }
}

/// Parses and dispatches one request line; always returns a reply object.
pub fn handle_line(t: &str) -> Json {
    REQUESTS.fetch_add(1, Ordering::Relaxed);
    let req = match Json::parse(t) {
        Ok(v @ Json::Obj(_)) => v,
        Ok(_) => return Json::obj().with("ok", false).with("error", "request must be a JSON object"),
        Err(e) => return Json::obj().with("ok", false).with("error", format!("bad json: {e}")),
    };
    let id = req.get("id").cloned().unwrap_or(Json::Null);
    let mut reply = dispatch(&req);
    if let Json::Obj(m) = &mut reply {
        if !m.iter().any(|(k, _)| k == "ok") {
            m.insert(0, ("ok".into(), Json::Bool(true)));
        }
        m.insert(0, ("id".into(), id));
    }
    reply
}

fn dispatch(req: &Json) -> Json {
    let Some(name) = req.str("cmd") else {
        return Json::obj().with("ok", false).with("error", "missing \"cmd\"");
    };
    let Some(c) = lock(&COMMANDS).iter().find(|c| c.name == name).copied() else {
        return Json::obj().with("ok", false).with("error", format!("unknown command '{name}'"));
    };
    if !c.main_thread {
        return run(c.handler, req);
    }
    let (tx, rx) = mpsc::channel();
    let ms = req.num("timeout_ms").map(|n| n.clamp(1.0, 120_000.0) as u64).unwrap_or(DEFAULT_TIMEOUT_MS);
    let deadline = Instant::now() + Duration::from_millis(ms);
    lock(&QUEUE).push_back(Job { req: req.clone(), handler: c.handler, tx, deadline });
    match rx.recv_timeout(Duration::from_millis(ms)) {
        Ok(v) => v,
        Err(_) => Json::obj().with("ok", false).with("error", "main thread not ticking (timeout)"),
    }
}

fn run(h: Handler, req: &Json) -> Json {
    match catch_unwind(AssertUnwindSafe(|| h(req))) {
        Ok(v) => v,
        Err(_) => Json::obj().with("ok", false).with("error", "handler panicked"),
    }
}

/// Called on the Unity main thread once per tick: runs queued main-thread commands.
pub fn drain() {
    for _ in 0..MAX_JOBS_PER_TICK {
        let Some(job) = lock(&QUEUE).pop_front() else { return };
        if Instant::now() >= job.deadline {
            EXPIRED.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let reply = run(job.handler, &job.req);
        DRAINED.fetch_add(1, Ordering::Relaxed);
        let _ = job.tx.send(reply);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn echo(req: &Json) -> Json {
        Json::obj().with("echo", req.str("x").unwrap_or("").to_string())
    }
    fn on_main(_: &Json) -> Json {
        Json::obj().with("main", true)
    }

    #[test]
    fn dispatch_network_and_main_thread() {
        register(Command { name: "t_echo", main_thread: false, handler: echo, help: "" });
        register(Command { name: "t_main", main_thread: true, handler: on_main, help: "" });
        let r = handle_line(r#"{"cmd":"t_echo","id":3,"x":"hi"}"#);
        assert_eq!(r.dump(), r#"{"id":3,"ok":true,"echo":"hi"}"#);
        assert_eq!(handle_line(r#"{"cmd":"nope"}"#).bool("ok"), Some(false));
        assert_eq!(handle_line("not json").bool("ok"), Some(false));
        // main-thread command: a "main thread" drains the queue while the caller waits
        let t = std::thread::spawn(|| {
            for _ in 0..200 {
                drain();
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let r = handle_line(r#"{"cmd":"t_main","id":"a"}"#);
        assert_eq!(r.bool("main"), Some(true));
        let r = handle_line(r#"{"cmd":"t_main","timeout_ms":1}"#);
        // either drained in time or timed out; must be a well-formed reply either way
        assert!(r.get("ok").is_some());
        t.join().unwrap();
    }

    fn t_side_effect(_: &Json) -> Json {
        RAN_LATE.fetch_add(1, Ordering::Relaxed);
        Json::obj()
    }
    static RAN_LATE: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn timed_out_job_is_dropped_not_run_late() {
        // A job whose caller already gave up (deadline passed). Pushed directly so another
        // test's drain thread cannot run it before the deadline.
        let before = EXPIRED.load(Ordering::Relaxed);
        let (tx, _rx) = mpsc::channel();
        let past = Instant::now() - Duration::from_millis(1);
        lock(&QUEUE).push_back(Job { req: Json::obj(), handler: t_side_effect, tx, deadline: past });
        drain();
        assert_eq!(RAN_LATE.load(Ordering::Relaxed), 0);
        assert!(EXPIRED.load(Ordering::Relaxed) > before);
    }

    #[test]
    fn tcp_round_trip_on_loopback() {
        register(Command { name: "t_echo2", main_thread: false, handler: echo, help: "" });
        let port = start(0).unwrap();
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(b"{\"cmd\":\"t_echo2\",\"x\":\"yo\"}\n").unwrap();
        let mut r = BufReader::new(s);
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        assert_eq!(Json::parse(line.trim()).unwrap().str("echo"), Some("yo"));
    }
}
