//! Localhost control channel on 127.0.0.1 only: one command table, three views.
//!
//! - **Line-JSON** (the rig, drive.py, scripts): one JSON object per line,
//!   `{"cmd": "<name>", "id": <any>, ...args}` -> `{"id": <echo>, "ok": true|false, ...}`.
//! - **REST**: `GET /v1/commands`, `POST /v1/cmd/<name>` (body = the args object) ->
//!   `{ok, value, error?, code?}`.
//! - **MCP** (streamable HTTP, single JSON responses, no SSE): `POST /mcp`; the tool list is
//!   generated from the command table.
//!
//! The protocol is picked from a connection's first byte: an upper-case ASCII letter (an HTTP
//! method) is HTTP, anything else is line-JSON. HTTP needs the per-launch token
//! (`Authorization: Bearer <token>`, published in `<home>/ctl-token.txt`), a `Host` of
//! `127.0.0.1:<port>` or `localhost:<port>`, and no `Origin` header (browser CSRF and DNS
//! rebinding). Line-JSON stays as it was (no token), so rig recipes keep working.
//!
//! Commands are registered in a table ([`register`]). Their namespace, flags, help and argument
//! schema come from `data/commands.json` (shared with the rig's MCP server). A command's full name
//! is `<ns>.<name>` (core commands have no namespace); the short name keeps working everywhere.
//! A command either runs on the network thread (cheap, no il2cpp: `ping`) or is queued for the
//! Unity main thread, where [`drain`] runs it from a main-thread engine hook. The network thread
//! waits for the reply with a timeout, so a game that is not ticking yet answers
//! `main thread not ticking`.

use crate::json::{mcp, schema, Json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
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
pub static HTTP_REQUESTS: AtomicU64 = AtomicU64::new(0);
pub static HTTP_REFUSED: AtomicU64 = AtomicU64::new(0);

const MAX_CONNECTIONS: usize = 8;
const MAX_LINE: usize = 64 * 1024;
const DEFAULT_TIMEOUT_MS: u64 = 10_000;
const MAX_JOBS_PER_TICK: usize = 16;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_BODY: usize = 64 * 1024;
const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// File in the loader home that holds this launch's HTTP/MCP token.
pub const TOKEN_FILE: &str = "ctl-token.txt";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Call log (`ctl rest: ...`, `ctl mcp:<client>: ...`). Unit tests never write the real kmp.log.
#[cfg(not(test))]
fn note(msg: &str) {
    crate::log::write("INFO", format_args!("{msg}"));
}
#[cfg(test)]
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());
#[cfg(test)]
fn note(msg: &str) {
    lock(&NOTES).push(msg.to_string());
}

// ------------------------------------------------------------------ command table

/// The catalogue entry of a command (`data/commands.json`).
pub struct Meta {
    pub name: String,
    pub ns: String,
    pub main_thread: bool,
    pub flags: Vec<String>,
    pub help: String,
    pub schema: Json,
}

const CATALOG: &str = include_str!("../data/commands.json");

pub fn catalog() -> &'static [Meta] {
    static C: OnceLock<Vec<Meta>> = OnceLock::new();
    C.get_or_init(|| parse_catalog(CATALOG).unwrap_or_default())
}

pub fn parse_catalog(text: &str) -> Result<Vec<Meta>, String> {
    let root = Json::parse(text)?;
    let Some(Json::Arr(list)) = root.get("commands") else { return Err("no commands array".into()) };
    list.iter()
        .map(|e| {
            let name = e.str("name").ok_or("entry without name")?.to_string();
            let flags = match e.get("flags") {
                Some(Json::Arr(a)) => a.iter().filter_map(|f| if let Json::Str(s) = f { Some(s.clone()) } else { None }).collect(),
                _ => Vec::new(),
            };
            Ok(Meta {
                ns: e.str("ns").unwrap_or("").to_string(),
                main_thread: e.bool("main_thread").unwrap_or(false),
                flags,
                help: e.str("help").unwrap_or("").to_string(),
                schema: e.get("schema").cloned().unwrap_or_else(|| Json::obj().with("type", "object")),
                name,
            })
        })
        .collect()
}

pub fn meta(name: &str) -> Option<&'static Meta> {
    catalog().iter().find(|m| m.name == name)
}

/// `<ns>.<name>`, or the bare name for core commands and commands missing from the catalogue.
pub fn full_name(c: &Command) -> String {
    match meta(c.name) {
        Some(m) if !m.ns.is_empty() => format!("{}.{}", m.ns, c.name),
        _ => c.name.to_string(),
    }
}

pub fn has_flag(c: &Command, flag: &str) -> bool {
    meta(c.name).map(|m| m.flags.iter().any(|f| f == flag)).unwrap_or(false)
}

/// The argument schema as the HTTP/MCP views show it: the catalogue schema (or a permissive
/// object), plus `timeout_ms` for main-thread commands.
pub fn input_schema(c: &Command) -> Json {
    let mut s = meta(c.name).map(|m| m.schema.clone()).unwrap_or_else(|| Json::obj().with("type", "object"));
    if c.main_thread {
        let mut props = match s.get("properties") {
            Some(p @ Json::Obj(_)) => p.clone(),
            _ => Json::obj(),
        };
        props.set("timeout_ms", Json::obj().with("type", "integer").with("description", "main-thread wait, 1..120000 ms (default 10000)"));
        s.set("properties", props);
    }
    s
}

/// One command for `GET /v1/commands` and `help`.
pub fn describe(c: &Command) -> Json {
    let flags: Vec<Json> = meta(c.name).map(|m| m.flags.iter().map(|f| Json::from(f.as_str())).collect()).unwrap_or_default();
    Json::obj()
        .with("name", full_name(c))
        .with("cmd", c.name)
        .with("ns", meta(c.name).map(|m| m.ns.as_str()).unwrap_or(""))
        .with("main_thread", c.main_thread)
        .with("flags", flags)
        .with("help", c.help)
        .with("schema", input_schema(c))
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

/// By short name first (what every existing caller sends), then by full `<ns>.<name>`.
pub fn find(name: &str) -> Option<Command> {
    let t = lock(&COMMANDS);
    t.iter().find(|c| c.name == name).or_else(|| t.iter().find(|c| full_name(c) == name)).copied()
}

pub fn port() -> u16 {
    PORT.load(Ordering::Relaxed)
}

// ------------------------------------------------------------------ token

/// This launch's HTTP/MCP token: `KMP_CTL_TOKEN` when set (16+ visible ASCII characters, lets a
/// rig hand each instance a known token), else 64 hex chars derived from std's OS-seeded hasher
/// keys (128 bits of OS randomness).
pub fn token() -> &'static str {
    static T: OnceLock<String> = OnceLock::new();
    T.get_or_init(|| match std::env::var("KMP_CTL_TOKEN") {
        Ok(t) if t.len() >= 16 && t.len() <= 256 && t.bytes().all(|b| b.is_ascii_graphic()) => t,
        _ => random_token(),
    })
}

fn random_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    // RandomState's keys come from the OS random source (the loader already uses std HashMaps,
    // so no new import); each new state steps the key, so the four words differ.
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    (0..4u64)
        .map(|i| {
            let mut h = RandomState::new().build_hasher();
            h.write_u64(i);
            h.write_u128(nanos);
            h.write_u32(std::process::id());
            format!("{:016x}", h.finish())
        })
        .collect()
}

/// Writes the token to `<dir>/ctl-token.txt` for local clients (agents, the rig).
/// Also writes `<dir>/ctl-token-<port>.txt`: two instances outside the rig share one home, and the
/// second launch overwrites `ctl-token.txt`, so the per-port file is the one that always matches.
pub fn write_token_file(dir: &Path, port: u16) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(format!("ctl-token-{port}.txt")), token())?;
    let p = dir.join(TOKEN_FILE);
    std::fs::write(&p, token())?;
    Ok(p)
}

fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ------------------------------------------------------------------ listener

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
                    let _ = catch_unwind(AssertUnwindSafe(|| serve(s, bound)));
                    CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                });
            }
        })
        .map_err(|e| format!("spawn: {e}"))?;
    Ok(bound)
}

fn serve(s: TcpStream, port: u16) {
    let _ = s.set_nodelay(true);
    let Ok(mut w) = s.try_clone() else { return };
    let mut r = BufReader::new(s);
    // Protocol from the first byte: HTTP methods start with an upper-case letter, JSON lines
    // with `{` or whitespace.
    match r.fill_buf() {
        Ok(b) if b.is_empty() => return,
        Ok(b) if b[0].is_ascii_uppercase() => return serve_http(r, w, port),
        Ok(_) => {}
        Err(_) => return,
    }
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

// ------------------------------------------------------------------ line-JSON view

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
    let Some(c) = find(name) else {
        return Json::obj().with("ok", false).with("error", format!("unknown command '{name}'"));
    };
    // A line that names its source (`"src": "rig"` from `kmp-rig mcp`) is logged like REST and
    // MCP calls; plain lines (recipes, drive.py) stay unlogged so kmp.log is unchanged for them.
    if let Some(src) = req.str("src") {
        let src: String = src.chars().filter(|c| c.is_ascii_graphic()).take(40).collect();
        note(&format!("ctl {src}: {}", full_name(&c)));
    }
    run_command(c, req)
}

/// Runs a command (network thread, or queued for the main thread and waited for).
fn run_command(c: Command, req: &Json) -> Json {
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

// ------------------------------------------------------------------ REST + MCP views

/// Runs `c` with an args object from REST or MCP: schema check, then the same dispatch as a line.
/// `Err((code, message))` when the args do not fit the schema.
fn invoke(c: Command, args: &Json, source: &str) -> Result<Json, (&'static str, String)> {
    let Json::Obj(_) = args else { return Err(("bad_args", "args must be a JSON object".into())) };
    schema::validate(&input_schema(&c), args).map_err(|e| ("bad_args", e))?;
    let mut req = args.clone();
    if let Json::Obj(m) = &mut req {
        m.retain(|(k, _)| k != "cmd" && k != "id");
    }
    req.set("cmd", c.name);
    REQUESTS.fetch_add(1, Ordering::Relaxed);
    note(&format!("ctl {source}: {}", full_name(&c)));
    Ok(run_command(c, &req))
}

/// Line reply -> REST shape `{ok, value, error?, code?}`.
fn rest_shape(reply: Json) -> Json {
    let ok = reply.bool("ok").unwrap_or(true);
    let error = reply.str("error").map(str::to_string);
    // A failed command may name its own code (`not_host`, `not_supported`, `bad_args`, ...).
    let code = if ok { None } else { Some(reply.str("code").map(str::to_string).unwrap_or_else(|| "failed".into())) };
    let mut value = reply;
    if let Json::Obj(m) = &mut value {
        m.retain(|(k, _)| k != "ok" && k != "error" && k != "id" && !(code.is_some() && k == "code"));
    }
    let mut out = Json::obj().with("ok", ok).with("value", value);
    if let Some(code) = code {
        out.set("error", error.unwrap_or_else(|| "failed".into()));
        out.set("code", code);
    }
    out
}

fn mcp_raw_allowed() -> bool {
    std::env::var("KMP_MCP_RAW").map(|v| v == "1").unwrap_or(false)
}

static MCP_CLIENT: Mutex<String> = Mutex::new(String::new());

struct LoaderTools {
    allow_raw: bool,
}

impl LoaderTools {
    fn visible(&self, c: &Command) -> bool {
        self.allow_raw || !has_flag(c, "raw")
    }
}

impl mcp::Tools for LoaderTools {
    fn list(&self) -> Vec<Json> {
        commands()
            .iter()
            .filter(|c| self.visible(c))
            .map(|c| {
                let flags = meta(c.name).map(|m| m.flags.join(", ")).unwrap_or_default();
                let desc = if flags.is_empty() { c.help.to_string() } else { format!("{} [{flags}]", c.help) };
                Json::obj().with("name", mcp::tool_name(&full_name(c))).with("description", desc).with("inputSchema", input_schema(c))
            })
            .collect()
    }

    fn call(&self, name: &str, args: &Json) -> Option<mcp::ToolResult> {
        let c = commands().into_iter().find(|c| self.visible(c) && mcp::tool_name(&full_name(c)) == name)?;
        let client = lock(&MCP_CLIENT).clone();
        let source = if client.is_empty() { "mcp".to_string() } else { format!("mcp:{client}") };
        Some(match invoke(c, args, &source) {
            Err((_, e)) => mcp::ToolResult::err(e),
            Ok(reply) => {
                let failed = reply.bool("ok") == Some(false);
                mcp::ToolResult { value: reply, is_error: failed }
            }
        })
    }

    fn client(&self, name: &str) {
        let n: String = name.chars().filter(|c| c.is_ascii_graphic()).take(40).collect();
        note(&format!("ctl mcp: initialize from client '{n}'"));
        *lock(&MCP_CLIENT) = n;
    }
}

pub struct HttpRequest {
    pub method: String,
    pub path: String,
    /// Header names lower-cased.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

pub struct HttpResponse {
    pub status: u16,
    pub body: String,
    pub allow: Option<&'static str>,
}

fn resp(status: u16, body: Json) -> HttpResponse {
    HttpResponse { status, body: body.dump(), allow: None }
}

fn refuse(status: u16, why: &str) -> HttpResponse {
    HTTP_REFUSED.fetch_add(1, Ordering::Relaxed);
    resp(status, Json::obj().with("ok", false).with("error", why).with("code", "refused"))
}

/// One HTTP request against this listener (bound to `port`, token `tok`). Pure: unit-testable
/// without sockets.
pub fn handle_http(req: &HttpRequest, port: u16, tok: &str) -> HttpResponse {
    HTTP_REQUESTS.fetch_add(1, Ordering::Relaxed);
    // Browsers send Origin on cross-site requests (and "null" from sandboxes): refuse them all.
    if req.header("origin").is_some() {
        return refuse(403, "requests with an Origin header are refused");
    }
    let host = req.header("host").unwrap_or("").to_ascii_lowercase();
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return refuse(403, "Host must be 127.0.0.1:<port> or localhost:<port>");
    }
    let bearer = req.header("authorization").and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer "))).map(str::trim);
    if !bearer.map(|b| same_secret(b, tok)).unwrap_or(false) {
        return refuse(401, "missing or wrong token (Authorization: Bearer <ctl-token.txt>)");
    }
    let path = req.path.split('?').next().unwrap_or("");
    match (req.method.as_str(), path) {
        ("GET", "/v1/commands") => {
            let list: Vec<Json> = commands().iter().map(describe).collect();
            resp(200, Json::obj().with("ok", true).with("commands", list))
        }
        ("POST", p) if p.starts_with("/v1/cmd/") => {
            let name = &p["/v1/cmd/".len()..];
            let Some(c) = find(name) else {
                return resp(404, Json::obj().with("ok", false).with("error", format!("unknown command '{name}'")).with("code", "unknown_command"));
            };
            let text = String::from_utf8_lossy(&req.body);
            let args = if text.trim().is_empty() {
                Json::obj()
            } else {
                match Json::parse(text.trim()) {
                    Ok(a) => a,
                    Err(e) => return resp(400, Json::obj().with("ok", false).with("error", format!("bad json: {e}")).with("code", "bad_json")),
                }
            };
            match invoke(c, &args, "rest") {
                Ok(reply) => resp(200, rest_shape(reply)),
                Err((code, e)) => resp(400, Json::obj().with("ok", false).with("error", e).with("code", code)),
            }
        }
        ("POST", "/mcp") => {
            let srv = mcp::ServerInfo { name: "kingdom-multiplayer", version: crate::VERSION, instructions: Some("Kingdom Two Crowns control channel of one game instance.") };
            let tools = LoaderTools { allow_raw: mcp_raw_allowed() };
            match mcp::handle_text(&String::from_utf8_lossy(&req.body), &srv, &tools) {
                Some(body) => HttpResponse { status: 200, body, allow: None },
                None => HttpResponse { status: 202, body: String::new(), allow: None },
            }
        }
        // No SSE stream and no sessions: GET/DELETE on the MCP endpoint are not allowed.
        (_, "/mcp") => HttpResponse { status: 405, body: String::new(), allow: Some("POST") },
        _ => resp(404, Json::obj().with("ok", false).with("error", "not found").with("code", "not_found")),
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        _ => "Error",
    }
}

fn read_crlf_line(r: &mut impl BufRead, budget: &mut usize) -> Result<String, (u16, &'static str)> {
    let mut buf = Vec::new();
    let n = r.by_ref().take(*budget as u64 + 1).read_until(b'\n', &mut buf).map_err(|_| (400, "read failed"))?;
    if n > *budget {
        return Err((431, "headers too large"));
    }
    if n == 0 || !buf.ends_with(b"\n") {
        return Err((400, "truncated request"));
    }
    *budget -= n;
    let s = String::from_utf8(buf).map_err(|_| (400, "headers are not utf-8"))?;
    Ok(s.trim_end_matches(['\r', '\n']).to_string())
}

/// Reads one request (request line, headers, `Content-Length` body).
pub fn read_http(r: &mut impl BufRead) -> Result<HttpRequest, (u16, &'static str)> {
    let mut budget = MAX_HEADER_BYTES;
    let line = read_crlf_line(r, &mut budget)?;
    let mut parts = line.split(' ');
    let (Some(method), Some(path), Some(ver)) = (parts.next(), parts.next(), parts.next()) else { return Err((400, "bad request line")) };
    if !ver.starts_with("HTTP/1.") || !path.starts_with('/') || !method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err((400, "bad request line"));
    }
    let mut headers = Vec::new();
    loop {
        let h = read_crlf_line(r, &mut budget)?;
        if h.is_empty() {
            break;
        }
        if headers.len() >= MAX_HEADERS {
            return Err((431, "too many headers"));
        }
        let Some((n, v)) = h.split_once(':') else { return Err((400, "bad header")) };
        headers.push((n.trim().to_ascii_lowercase(), v.trim().to_string()));
    }
    let req = HttpRequest { method: method.to_string(), path: path.to_string(), headers, body: Vec::new() };
    if req.header("transfer-encoding").is_some() {
        return Err((501, "chunked bodies are not supported; send Content-Length"));
    }
    let len = match req.header("content-length") {
        Some(v) => v.parse::<usize>().map_err(|_| (400, "bad Content-Length"))?,
        None if req.method == "POST" => return Err((411, "Content-Length required")),
        None => 0,
    };
    if len > MAX_BODY {
        return Err((413, "body too large"));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).map_err(|_| (400, "truncated body"))?;
    Ok(HttpRequest { body, ..req })
}

fn serve_http(mut r: BufReader<TcpStream>, mut w: TcpStream, port: u16) {
    let _ = r.get_ref().set_read_timeout(Some(HTTP_READ_TIMEOUT));
    let out = match read_http(&mut r) {
        Ok(req) => handle_http(&req, port, token()),
        Err((status, why)) => refuse(status, why),
    };
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n",
        out.status,
        reason(out.status),
        out.body.len()
    );
    if !out.body.is_empty() {
        head.push_str("Content-Type: application/json\r\n");
    }
    if let Some(a) = out.allow {
        head.push_str(&format!("Allow: {a}\r\n"));
    }
    head.push_str("\r\n");
    let _ = w.write_all(head.as_bytes());
    let _ = w.write_all(out.body.as_bytes());
    let _ = w.flush();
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

    // ---------------------------------------------------------------- namespacing + catalogue

    fn t_ping(_: &Json) -> Json {
        Json::obj().with("pong", true)
    }

    #[test]
    fn namespaced_names_resolve_and_short_names_keep_working() {
        // `move` is in the catalogue under `debug`; registering a stand-in handler under that
        // name shows both spellings reach it, and the line reply shape is unchanged.
        register(Command { name: "move", main_thread: false, handler: echo, help: "x" });
        assert_eq!(full_name(&find("move").unwrap()), "debug.move");
        assert_eq!(handle_line(r#"{"cmd":"move","id":1,"x":"a"}"#).dump(), r#"{"id":1,"ok":true,"echo":"a"}"#);
        assert_eq!(handle_line(r#"{"cmd":"debug.move","id":1,"x":"a"}"#).dump(), r#"{"id":1,"ok":true,"echo":"a"}"#);
        // not in the catalogue: core namespace, permissive schema
        register(Command { name: "t_ns_none", main_thread: false, handler: t_ping, help: "" });
        let c = find("t_ns_none").unwrap();
        assert_eq!(full_name(&c), "t_ns_none");
        assert_eq!(input_schema(&c).str("type"), Some("object"));
    }

    #[test]
    fn line_with_src_is_logged_and_plain_lines_are_not() {
        register(Command { name: "t_src", main_thread: false, handler: echo, help: "x" });
        assert_eq!(handle_line(r#"{"cmd":"t_src","id":2,"src":"rig","x":"a"}"#).dump(), r#"{"id":2,"ok":true,"echo":"a"}"#);
        assert_eq!(handle_line(r#"{"cmd":"t_src","id":3,"x":"b"}"#).dump(), r#"{"id":3,"ok":true,"echo":"b"}"#);
        let notes: Vec<String> = lock(&NOTES).iter().filter(|n| n.ends_with(": t_src")).cloned().collect();
        assert_eq!(notes, vec!["ctl rig: t_src".to_string()]);
    }

    #[test]
    fn catalogue_parses_and_schemas_are_objects() {
        let c = catalog();
        assert!(c.len() >= 30, "catalogue entries: {}", c.len());
        for m in c {
            assert_eq!(m.schema.str("type"), Some("object"), "{}", m.name);
            assert!(!m.help.is_empty(), "{}", m.name);
            assert!(m.ns.is_empty() || ["debug", "multiplayer", "coop-rules", "counter", "offscreen", "director", "content", "coinfall"].contains(&m.ns.as_str()), "{}: ns {}", m.name, m.ns);
        }
        let mut names: Vec<&str> = c.iter().map(|m| m.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), c.len(), "duplicate catalogue names");
        assert!(meta("call").unwrap().flags.iter().any(|f| f == "raw"));
        assert!(meta("invoke").unwrap().flags.iter().any(|f| f == "raw"));
    }

    /// Every `Command { name, main_thread, handler, help }` literal in the loader's sources. Read
    /// from the source text so the test needs no global registration (other tests register
    /// stand-ins under real names).
    fn registered_in_source() -> Vec<(String, bool, String)> {
        let srcs = [include_str!("commands.rs"), include_str!("coop.rs"), include_str!("nplayer.rs"), include_str!("rules.rs"), include_str!("steam_session.rs"), include_str!("mods.rs"), include_str!("players.rs"), include_str!("counter.rs"), include_str!("overlay.rs"), include_str!("debug.rs"), include_str!("offscreen.rs"), include_str!("director.rs"), include_str!("content.rs"), include_str!("sidecar.rs"), include_str!("manager.rs"), include_str!("coinfall/mod.rs")];
        let mut out = Vec::new();
        for s in srcs {
            for part in s.split("Command { name: \"").skip(1) {
                let Some((name, rest)) = part.split_once('"') else { continue };
                let main = rest.trim_start_matches(", main_thread: ").starts_with("true");
                let Some(h) = rest.split_once("help: \"").map(|(_, h)| h) else { continue };
                let Some((help, _)) = h.split_once('"') else { continue };
                out.push((name.to_string(), main, help.to_string()));
            }
        }
        out
    }

    #[test]
    fn catalogue_matches_the_registered_commands() {
        let src = registered_in_source();
        assert!(src.len() >= 30, "found {} command literals", src.len());
        for (name, main, help) in &src {
            let m = meta(name).unwrap_or_else(|| panic!("command '{name}' missing from data/commands.json"));
            assert_eq!(m.main_thread, *main, "{name}: main_thread differs from data/commands.json");
            assert_eq!(&m.help, help, "{name}: help differs from data/commands.json");
        }
        for m in catalog() {
            assert!(src.iter().any(|(n, _, _)| *n == m.name), "data/commands.json lists '{}', which no code registers", m.name);
        }
    }

    // ---------------------------------------------------------------- HTTP

    const TOK: &str = "0123456789abcdef0123456789abcdef";

    fn req(method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> HttpRequest {
        HttpRequest {
            method: method.into(),
            path: path.into(),
            headers: headers.iter().map(|(n, v)| (n.to_ascii_lowercase(), v.to_string())).collect(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn ok_headers() -> Vec<(&'static str, &'static str)> {
        vec![("Host", "127.0.0.1:4000"), ("Authorization", "Bearer 0123456789abcdef0123456789abcdef")]
    }

    #[test]
    fn http_guards_token_host_origin() {
        let h = ok_headers();
        assert_eq!(handle_http(&req("GET", "/v1/commands", &h, ""), 4000, TOK).status, 200);
        // wrong / missing token
        assert_eq!(handle_http(&req("GET", "/v1/commands", &[("Host", "127.0.0.1:4000")], ""), 4000, TOK).status, 401);
        assert_eq!(handle_http(&req("GET", "/v1/commands", &[("Host", "127.0.0.1:4000"), ("Authorization", "Bearer nope")], ""), 4000, TOK).status, 401);
        // Host: wrong port, foreign name (DNS rebinding), missing
        let auth = ("Authorization", "Bearer 0123456789abcdef0123456789abcdef");
        assert_eq!(handle_http(&req("GET", "/v1/commands", &[("Host", "127.0.0.1:4001"), auth], ""), 4000, TOK).status, 403);
        assert_eq!(handle_http(&req("GET", "/v1/commands", &[("Host", "evil.example:4000"), auth], ""), 4000, TOK).status, 403);
        assert_eq!(handle_http(&req("GET", "/v1/commands", &[auth], ""), 4000, TOK).status, 403);
        assert_eq!(handle_http(&req("GET", "/v1/commands", &[("Host", "localhost:4000"), auth], ""), 4000, TOK).status, 200);
        // any Origin, even with a good token and host
        let mut o = ok_headers();
        o.push(("Origin", "null"));
        assert_eq!(handle_http(&req("GET", "/v1/commands", &o, ""), 4000, TOK).status, 403);
        assert_eq!(handle_http(&req("POST", "/mcp", &o, "{}"), 4000, TOK).status, 403);
    }

    #[test]
    fn rest_commands_and_cmd() {
        register(Command { name: "t_rest", main_thread: false, handler: echo, help: "rest echo" });
        let h = ok_headers();
        let r = handle_http(&req("GET", "/v1/commands", &h, ""), 4000, TOK);
        let v = Json::parse(&r.body).unwrap();
        let Some(Json::Arr(list)) = v.get("commands") else { panic!("no list") };
        assert!(list.iter().any(|c| c.str("name") == Some("t_rest") && c.get("schema").is_some()));
        let r = handle_http(&req("POST", "/v1/cmd/t_rest", &h, r#"{"x":"hey"}"#), 4000, TOK);
        assert_eq!(r.status, 200);
        assert_eq!(r.body, r#"{"ok":true,"value":{"echo":"hey"}}"#);
        assert_eq!(handle_http(&req("POST", "/v1/cmd/t_rest", &h, ""), 4000, TOK).status, 200);
        assert_eq!(handle_http(&req("POST", "/v1/cmd/zzz", &h, "{}"), 4000, TOK).status, 404);
        assert_eq!(handle_http(&req("POST", "/v1/cmd/t_rest", &h, "{oops"), 4000, TOK).status, 400);
        assert_eq!(handle_http(&req("POST", "/v1/cmd/t_rest", &h, "[1]"), 4000, TOK).status, 400);
        assert_eq!(handle_http(&req("GET", "/nope", &h, ""), 4000, TOK).status, 404);
    }

    fn t_crown(req: &Json) -> Json {
        if req.num("slot") == Some(9.0) {
            return Json::obj().with("ok", false).with("error", "no slot 9");
        }
        Json::obj().with("slot", req.num("slot"))
    }

    #[test]
    fn rest_keeps_a_commands_own_error_code() {
        let r = rest_shape(Json::obj().with("ok", false).with("error", "run it on the host").with("code", "not_host").with("x", 1));
        assert_eq!(r.dump(), r#"{"ok":false,"value":{"x":1},"error":"run it on the host","code":"not_host"}"#);
        // No code of its own: "failed"; a successful reply keeps a `code` field as data.
        assert_eq!(rest_shape(Json::obj().with("ok", false).with("error", "e")).str("code"), Some("failed"));
        let r = rest_shape(Json::obj().with("code", 7));
        assert_eq!(r.dump(), r#"{"ok":true,"value":{"code":7}}"#);
    }

    #[test]
    fn rest_validates_against_the_catalogue_schema() {
        // `crownloss` requires an integer slot and phase drop|steal (data/commands.json).
        register(Command { name: "crownloss", main_thread: false, handler: t_crown, help: "x" });
        let h = ok_headers();
        let r = handle_http(&req("POST", "/v1/cmd/coop-rules.crownloss", &h, r#"{"phase":"drop"}"#), 4000, TOK);
        assert_eq!(r.status, 400);
        assert!(r.body.contains("args.slot: required"), "{}", r.body);
        assert_eq!(handle_http(&req("POST", "/v1/cmd/crownloss", &h, r#"{"slot":1,"phase":"burn"}"#), 4000, TOK).status, 400);
        let r = handle_http(&req("POST", "/v1/cmd/crownloss", &h, r#"{"slot":1,"phase":"steal"}"#), 4000, TOK);
        assert_eq!(r.body, r#"{"ok":true,"value":{"slot":1}}"#);
        let r = handle_http(&req("POST", "/v1/cmd/crownloss", &h, r#"{"slot":9}"#), 4000, TOK);
        assert_eq!(r.body, r#"{"ok":false,"value":{},"error":"no slot 9","code":"failed"}"#);
        // the line view does not validate (recipes keep their exact behaviour)
        assert_eq!(handle_line(r#"{"cmd":"crownloss","slot":"x"}"#).bool("ok"), Some(true));
    }

    #[test]
    fn mcp_over_http_lists_and_calls_and_hides_raw() {
        register(Command { name: "t_mcp", main_thread: false, handler: echo, help: "mcp echo" });
        fn t_call(_: &Json) -> Json {
            Json::obj()
        }
        register(Command { name: "call", main_thread: false, handler: t_call, help: "raw" });
        register(Command { name: "wavespawn", main_thread: false, handler: echo, help: "w" });
        let h = ok_headers();
        let post = |body: &str| handle_http(&req("POST", "/mcp", &h, body), 4000, TOK);
        let r = post(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"test"}}}"#);
        assert_eq!(r.status, 200);
        assert_eq!(Json::parse(&r.body).unwrap().get("result").unwrap().str("protocolVersion"), Some("2025-06-18"));
        assert_eq!(post(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).status, 202);
        let r = post(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
        let v = Json::parse(&r.body).unwrap();
        let Some(Json::Arr(tools)) = v.get("result").and_then(|r| r.get("tools")) else { panic!("{}", r.body) };
        let names: Vec<&str> = tools.iter().filter_map(|t| t.str("name")).collect();
        assert!(names.contains(&"t_mcp"));
        assert!(names.contains(&"debug_wavespawn"), "{names:?}");
        assert!(!names.contains(&"call"), "raw command listed: {names:?}");
        let r = post(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"t_mcp","arguments":{"x":"m"}}}"#);
        let res = Json::parse(&r.body).unwrap().get("result").cloned().unwrap();
        assert_eq!(res.bool("isError"), Some(false));
        assert_eq!(res.get("structuredContent").unwrap().str("echo"), Some("m"));
        // raw commands cannot be called through MCP either
        let r = post(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"call","arguments":{"class":"A","method":"B"}}}"#);
        assert!(Json::parse(&r.body).unwrap().get("error").is_some(), "{}", r.body);
        assert_eq!(handle_http(&req("GET", "/mcp", &h, ""), 4000, TOK).status, 405);
    }

    #[test]
    fn http_parser_limits() {
        let parse = |s: &str| read_http(&mut BufReader::new(s.as_bytes()));
        let r = parse("POST /v1/cmd/x HTTP/1.1\r\nHost: a\r\nContent-Length: 2\r\n\r\n{}").unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str(), r.body.as_slice(), r.header("host")), ("POST", "/v1/cmd/x", &b"{}"[..], Some("a")));
        assert_eq!(parse("POST /mcp HTTP/1.1\r\nHost: a\r\n\r\n").err().unwrap().0, 411);
        assert_eq!(parse("POST /mcp HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n").err().unwrap().0, 501);
        assert_eq!(parse("POST /mcp HTTP/1.1\r\nContent-Length: 999999\r\n\r\n").err().unwrap().0, 413);
        assert_eq!(parse("GET /x HTTP/1.1\r\nContent-Length: 5\r\n\r\nab").err().unwrap().0, 400);
        assert_eq!(parse("GARBAGE\r\n\r\n").err().unwrap().0, 400);
        let big = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_HEADER_BYTES));
        assert_eq!(parse(&big).err().unwrap().0, 431);
    }

    #[test]
    fn http_and_line_json_share_the_loopback_port() {
        register(Command { name: "t_both", main_thread: false, handler: echo, help: "" });
        let port = start(0).unwrap();
        // line-JSON
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(b"{\"cmd\":\"t_both\",\"x\":\"line\"}\n").unwrap();
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).unwrap();
        assert_eq!(Json::parse(line.trim()).unwrap().str("echo"), Some("line"));
        // HTTP with the launch token
        let body = r#"{"x":"http"}"#;
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let rq = format!(
            "POST /v1/cmd/t_both HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{body}",
            token(),
            body.len()
        );
        s.write_all(rq.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 200 OK\r\n"), "{out}");
        assert!(out.contains("Connection: close"));
        assert!(out.ends_with(r#"{"ok":true,"value":{"echo":"http"}}"#), "{out}");
        // without the token
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(format!("GET /v1/commands HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 401 "), "{out}");
    }

    #[test]
    fn token_is_long_and_stable() {
        let t = token();
        assert!(t.len() >= 32 && t.bytes().all(|b| b.is_ascii_graphic()));
        assert_eq!(t, token());
        assert_ne!(random_token(), random_token());
        assert!(same_secret("abc", "abc") && !same_secret("abc", "abd") && !same_secret("abc", "ab"));
    }
}
