//! `kmp-rig mcp [--allow-raw]`: a stdio MCP server (JSON-RPC 2.0, one message per line) over
//! the rig's instances.
//!
//! Tools:
//! - one per ctl command in `kmp-loader/data/commands.json` (name `<ns>_<cmd>`, core commands
//!   bare), each with an `instance` argument (an index, a list of indexes, or `"all"`). The call
//!   goes to that instance's ctl port as a line-JSON request with the command's short name, so it
//!   also works with loader builds that predate namespacing.
//! - `ctl`: any command by name (for commands newer than this rig build).
//! - `rig_status`, `rig_launch`, `rig_kill`, `rig_shot`, `rig_logs`, `rig_problems`.
//!
//! Commands flagged `raw` (`call`, `invoke`, `latehook`) are off the list unless `--allow-raw`.
//! Stdout carries protocol lines only: launch and kill run this exe as a child with its output in
//! a file.

use crate::state::{Inst, State};
use kmp_json::mcp::{self, ToolResult};
use kmp_json::{schema, Json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const CATALOG: &str = include_str!("../../kmp-loader/data/commands.json");
const SRV: mcp::ServerInfo = mcp::ServerInfo {
    name: "kmp-rig",
    version: env!("CARGO_PKG_VERSION"),
    instructions: Some(
        "Drives the kingdom-multiplayer test rig: rig_launch starts N muted, isolated Kingdom Two Crowns instances; every other tool takes an instance index and talks to that instance's control channel. rig_problems lists deduplicated WARN/ERROR/Exception lines; rig_kill ends the run.",
    ),
};
const CTL_TIMEOUT: Duration = Duration::from_secs(130);

/// What the tools need from the outside world; tests swap in a fake (temp dirs, fake ctl ports)
/// so they never touch the real rig root or a live run.
pub trait Backend {
    fn state(&self) -> Option<State>;
    fn alive(&self, pid: u32, ctime: u64) -> bool;
    /// Runs `kmp-rig launch <args>`; with `wait`, until the run is ready (or failed).
    fn launch(&self, args: &[String], wait: bool) -> Result<String, String>;
    fn kill(&self) -> Result<String, String>;
    fn shot(&self, pid: u32, run_dir: &Path, tag: &str) -> Result<PathBuf, String>;
}

pub struct RealBackend;

fn run_self(args: &[String], wait: bool) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let dir = crate::state::rig_root();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let out = dir.join(format!("mcp-{}-{}.txt", args.first().map(String::as_str).unwrap_or("x"), crate::now_unix()));
    let f = std::fs::File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let f2 = f.try_clone().map_err(|e| e.to_string())?;
    // Output goes to a file, never a pipe: the detached supervisor inherits the handle, so a pipe
    // would stay open for the whole run.
    let mut child = std::process::Command::new(exe)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(f)
        .stderr(f2)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("spawn kmp-rig {}: {e}", args.join(" ")))?;
    if !wait {
        return Ok(format!("started `kmp-rig {}` (pid {}); output in {}; poll rig_status", args.join(" "), child.id(), out.display()));
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let text = std::fs::read_to_string(&out).unwrap_or_default();
    if status.success() {
        Ok(text)
    } else {
        Err(format!("kmp-rig {} exited with {}:\n{text}", args.join(" "), status.code().unwrap_or(-1)))
    }
}

impl Backend for RealBackend {
    fn state(&self) -> Option<State> {
        crate::load_current().filter(|st| crate::foreign(&st.run_dir, &crate::my_owner()).is_none())
    }
    fn alive(&self, pid: u32, ctime: u64) -> bool {
        crate::sys::alive(pid, ctime)
    }
    fn launch(&self, args: &[String], wait: bool) -> Result<String, String> {
        let mut a = vec!["launch".to_string()];
        a.extend_from_slice(args);
        run_self(&a, wait)
    }
    fn kill(&self) -> Result<String, String> {
        run_self(&["kill".to_string()], true)
    }
    fn shot(&self, pid: u32, run_dir: &Path, tag: &str) -> Result<PathBuf, String> {
        crate::shot::capture(pid, run_dir, tag)
    }
}

struct Entry {
    full: String,
    name: String,
    main_thread: bool,
    raw: bool,
    help: String,
    schema: Json,
}

fn parse_catalog(text: &str) -> Vec<Entry> {
    let Ok(root) = Json::parse(text) else { return Vec::new() };
    let Some(Json::Arr(list)) = root.get("commands") else { return Vec::new() };
    list.iter()
        .filter_map(|e| {
            let name = e.str("name")?.to_string();
            let ns = e.str("ns").unwrap_or("");
            let raw = matches!(e.get("flags"), Some(Json::Arr(f)) if f.contains(&Json::from("raw")));
            Some(Entry {
                full: if ns.is_empty() { name.clone() } else { format!("{ns}.{name}") },
                main_thread: e.bool("main_thread").unwrap_or(false),
                raw,
                help: e.str("help").unwrap_or("").to_string(),
                schema: e.get("schema").cloned().unwrap_or_else(|| Json::obj().with("type", "object")),
                name,
            })
        })
        .collect()
}

fn instance_prop(single: bool) -> Json {
    if single {
        Json::obj().with("type", "integer").with("description", "rig instance index (0 = the first)")
    } else {
        Json::obj().with("type", Json::Arr(vec!["integer".into(), "array".into(), "string".into()])).with("description", "rig instance index, a list of indexes, or \"all\"")
    }
}

fn obj_schema(props: Vec<(&str, Json)>, required: &[&str]) -> Json {
    let mut p = Json::obj();
    for (k, v) in props {
        p.set(k, v);
    }
    let mut s = Json::obj().with("type", "object").with("properties", p);
    if !required.is_empty() {
        s.set("required", Json::Arr(required.iter().map(|r| Json::from(*r)).collect()));
    }
    s
}

fn ty(t: &str, d: &str) -> Json {
    Json::obj().with("type", t).with("description", d)
}

fn int_list(d: &str) -> Json {
    Json::obj().with("type", "array").with("items", Json::obj().with("type", "integer")).with("description", d)
}

pub struct RigTools {
    backend: Box<dyn Backend>,
    allow_raw: bool,
    entries: Vec<Entry>,
}

impl RigTools {
    pub fn new(backend: Box<dyn Backend>, allow_raw: bool) -> RigTools {
        RigTools { backend, allow_raw, entries: parse_catalog(CATALOG) }
    }

    /// The command's argument schema with `timeout_ms` (main thread) but without `instance`.
    fn arg_schema(e: &Entry) -> Json {
        let mut s = e.schema.clone();
        if e.main_thread {
            let mut props = match s.get("properties") {
                Some(p @ Json::Obj(_)) => p.clone(),
                _ => Json::obj(),
            };
            props.set("timeout_ms", ty("integer", "main-thread wait, 1..120000 ms (default 10000)"));
            s.set("properties", props);
        }
        s
    }

    fn tool_schema(e: &Entry) -> Json {
        let mut s = Self::arg_schema(e);
        let mut props = match s.get("properties") {
            Some(p @ Json::Obj(_)) => p.clone(),
            _ => Json::obj(),
        };
        props.set("instance", instance_prop(false));
        s.set("properties", props);
        let mut req = match s.get("required") {
            Some(Json::Arr(a)) => a.clone(),
            _ => Vec::new(),
        };
        req.insert(0, "instance".into());
        s.set("required", Json::Arr(req));
        s
    }

    fn state(&self) -> Result<State, String> {
        self.backend.state().ok_or_else(|| "no rig run recorded (start one with rig_launch)".to_string())
    }

    fn instances(&self, st: &State, sel: Option<&Json>) -> Result<Vec<Inst>, String> {
        let pick = |i: usize| st.insts.iter().find(|x| x.idx == i).cloned().ok_or_else(|| format!("no instance {i} in run {}", st.run_dir.display()));
        let as_idx = |v: &Json| match v {
            Json::Num(n) if *n >= 0.0 && n.fract() == 0.0 => Ok(*n as usize),
            _ => Err("instance must be a non-negative integer".to_string()),
        };
        match sel {
            None => Err("instance is required".into()),
            Some(Json::Str(s)) if s == "all" => Ok(st.insts.clone()),
            Some(Json::Arr(a)) if !a.is_empty() => a.iter().map(|v| as_idx(v).and_then(pick)).collect(),
            Some(v) => pick(as_idx(v)?).map(|i| vec![i]),
        }
    }

    /// Sends `{"cmd": <name>, ...args}` to each instance; one reply, or `{replies: [...]}`.
    fn forward(&self, name: &str, args: &Json, sel: Option<&Json>) -> ToolResult {
        let st = match self.state() {
            Ok(s) => s,
            Err(e) => return ToolResult::err(e),
        };
        let insts = match self.instances(&st, sel) {
            Ok(v) => v,
            Err(e) => return ToolResult::err(e),
        };
        // `src` makes the loader log the call as coming from the rig (ECOSYSTEM 2.3); loaders that
        // predate it ignore the extra key.
        let mut req = Json::obj().with("cmd", name).with("src", "rig");
        if let Json::Obj(m) = args {
            for (k, v) in m {
                if k != "cmd" && k != "instance" && k != "src" {
                    req.set(k, v.clone());
                }
            }
        }
        let timeout = req.num("timeout_ms").map(|ms| Duration::from_millis(ms.clamp(0.0, 120_000.0) as u64 + 5000).max(CTL_TIMEOUT)).unwrap_or(CTL_TIMEOUT);
        let line = req.dump();
        let replies: Vec<(usize, Json)> = insts
            .iter()
            .map(|i| {
                let r = match crate::ctl_request(i.port, &line, timeout) {
                    Ok(text) => Json::parse(&text).unwrap_or_else(|e| Json::obj().with("ok", false).with("error", format!("bad reply ({e}): {text}"))),
                    Err(e) => Json::obj().with("ok", false).with("error", format!("instance {} ctl: {e}", i.idx)),
                };
                (i.idx, r)
            })
            .collect();
        let failed = replies.iter().any(|(_, r)| r.bool("ok") == Some(false));
        let single = matches!(sel, Some(Json::Num(_)));
        let value = if single {
            replies.into_iter().next().map(|(_, r)| r).unwrap_or(Json::Null)
        } else {
            Json::obj().with("replies", replies.into_iter().map(|(i, r)| Json::obj().with("instance", i).with("reply", r)).collect::<Vec<_>>())
        };
        ToolResult { value, is_error: failed }
    }

    fn call_command(&self, e: &Entry, args: &Json) -> ToolResult {
        let mut a = args.clone();
        if let Json::Obj(m) = &mut a {
            m.retain(|(k, _)| k != "instance");
        }
        if let Err(err) = schema::validate(&Self::arg_schema(e), &a) {
            return ToolResult::err(err);
        }
        self.forward(&e.name, &a, args.get("instance"))
    }

    fn call_ctl(&self, args: &Json) -> ToolResult {
        let Some(cmd) = args.str("cmd") else { return ToolResult::err("cmd is required") };
        if !self.allow_raw && self.entries.iter().any(|e| e.raw && (e.name == cmd || e.full == cmd)) {
            return ToolResult::err(format!("'{cmd}' is a raw command; start `kmp-rig mcp --allow-raw` to use it"));
        }
        let inner = match args.get("args") {
            None | Some(Json::Null) => Json::obj(),
            Some(a @ Json::Obj(_)) => a.clone(),
            Some(_) => return ToolResult::err("args must be an object"),
        };
        self.forward(cmd, &inner, args.get("instance"))
    }

    fn rig_status(&self) -> ToolResult {
        let Some(st) = self.backend.state() else { return ToolResult::ok(Json::obj().with("run", Json::Null).with("message", "no rig run recorded")) };
        let insts: Vec<Json> = st
            .insts
            .iter()
            .map(|i| {
                Json::obj()
                    .with("instance", i.idx)
                    .with("pid", i.pid)
                    .with("port", i.port)
                    .with("profile", i.profile.as_str())
                    .with("ready", i.ready)
                    .with("exited", i.exited)
                    .with("alive", self.backend.alive(i.pid, i.ctime))
            })
            .collect();
        ToolResult::ok(
            Json::obj()
                .with("run", st.run_dir.display().to_string())
                .with("phase", st.phase.as_str())
                .with("message", st.message.as_str())
                .with("supervisor_alive", self.backend.alive(st.supervisor_pid, st.supervisor_ctime))
                .with("deadline_unix", st.deadline_unix)
                .with("instances", insts),
        )
    }

    fn rig_launch(&self, args: &Json) -> ToolResult {
        let mut cli: Vec<String> = Vec::new();
        for (key, flag) in [
            ("count", "--count"),
            ("base_port", "--base-port"),
            ("ttl", "--ttl"),
            ("fps", "--fps"),
            ("min_free_gb", "--min-free-gb"),
            ("boot_timeout", "--boot-timeout"),
            ("settle", "--settle"),
            ("max_players", "--max-players"),
        ] {
            if let Some(n) = args.num(key) {
                cli.push(flag.into());
                cli.push(if n.fract() == 0.0 { format!("{}", n as i64) } else { n.to_string() });
            }
        }
        for (key, flag) in [("dll", "--dll"), ("profile_prefix", "--profile-prefix")] {
            if let Some(s) = args.str(key) {
                cli.push(flag.into());
                cli.push(s.into());
            }
        }
        for (key, flag) in [("second_copy", "--second-copy"), ("local_ports", "--local-ports")] {
            if let Some(Json::Arr(a)) = args.get(key) {
                let v: Vec<String> = a.iter().filter_map(|x| if let Json::Num(n) = x { Some(format!("{}", *n as i64)) } else { None }).collect();
                cli.push(flag.into());
                cli.push(v.join(","));
            }
        }
        // Same checks as the CLI, before anything starts (--dll is checked by the launcher).
        let check: Vec<String> = {
            let mut c = cli.clone();
            if let Some(i) = c.iter().position(|a| a == "--dll") {
                c.drain(i..i + 2);
            }
            c
        };
        if let Err(e) = crate::parse_launch(&check) {
            return ToolResult::err(e);
        }
        let wait = args.bool("wait").unwrap_or(true);
        match self.backend.launch(&cli, wait) {
            Ok(out) => ToolResult::ok(Json::obj().with("ok", true).with("output", out)),
            Err(e) => ToolResult::err(e),
        }
    }

    fn one_instance(&self, args: &Json) -> Result<(State, Inst), String> {
        let st = self.state()?;
        let i = match args.get("instance") {
            Some(Json::Num(_)) => self.instances(&st, args.get("instance"))?.remove(0),
            _ => return Err("instance (an integer) is required".into()),
        };
        Ok((st, i))
    }

    fn rig_shot(&self, args: &Json) -> ToolResult {
        let (st, i) = match self.one_instance(args) {
            Ok(v) => v,
            Err(e) => return ToolResult::err(e),
        };
        match self.backend.shot(i.pid, &st.run_dir, &format!("i{}", i.idx)) {
            Ok(p) => ToolResult::ok(Json::obj().with("ok", true).with("path", p.display().to_string())),
            Err(e) => ToolResult::err(e),
        }
    }

    fn rig_logs(&self, args: &Json) -> ToolResult {
        let (_, i) = match self.one_instance(args) {
            Ok(v) => v,
            Err(e) => return ToolResult::err(e),
        };
        let path = if args.bool("player") == Some(true) { i.player_log() } else { i.kmp_log() };
        let tail = args.num("tail").map(|n| n.clamp(1.0, 2000.0) as usize).unwrap_or(60);
        let grep = args.str("grep");
        let text = match std::fs::read(&path) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => return ToolResult::err(format!("{}: {e}", path.display())),
        };
        let all: Vec<&str> = text.lines().filter(|l| grep.map(|g| l.contains(g)).unwrap_or(true)).collect();
        let lines: Vec<Json> = all[all.len().saturating_sub(tail)..].iter().map(|l| Json::from(*l)).collect();
        ToolResult::ok(Json::obj().with("path", path.display().to_string()).with("matching_lines", all.len()).with("lines", lines))
    }

    fn rig_problems(&self, args: &Json) -> ToolResult {
        let st = match self.state() {
            Ok(s) => s,
            Err(e) => return ToolResult::err(e),
        };
        let insts = match args.get("instance") {
            None => st.insts.clone(),
            sel => match self.instances(&st, sel) {
                Ok(v) => v,
                Err(e) => return ToolResult::err(e),
            },
        };
        let limit = args.num("limit").map(|n| n.clamp(1.0, 1000.0) as usize).unwrap_or(100);
        let which: Vec<&str> = match args.str("log") {
            Some("kmp") => vec!["kmp"],
            Some("player") => vec!["player"],
            _ => vec!["kmp", "player"],
        };
        let mut logs = Vec::new();
        let mut cursor = Json::obj();
        for i in &insts {
            for w in &which {
                let key = format!("{}.{w}", i.idx);
                let since = args.get("since").and_then(|s| s.num(&key)).unwrap_or(0.0).max(0.0) as usize;
                let path = if *w == "kmp" { i.kmp_log() } else { i.player_log() };
                let Ok(b) = std::fs::read(&path) else { continue };
                let text = String::from_utf8_lossy(&b);
                let (total, mut found) = problems(&text, since);
                found.truncate(limit);
                cursor.set(&key, total);
                logs.push(
                    Json::obj()
                        .with("instance", i.idx)
                        .with("log", *w)
                        .with("lines", total)
                        .with("problems", found.into_iter().map(|p| p.json()).collect::<Vec<_>>()),
                );
            }
        }
        ToolResult::ok(Json::obj().with("logs", logs).with("since", cursor))
    }
}

/// One distinct problem line. `seq` is its first line number in the log (stable while the log
/// only grows), so a later call with `since` only reports problems seen after that line.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub seq: usize,
    pub last_line: usize,
    pub count: usize,
    pub new_count: usize,
    pub text: String,
}

impl Problem {
    fn json(&self) -> Json {
        Json::obj().with("seq", self.seq).with("last_line", self.last_line).with("count", self.count).with("new", self.new_count).with("text", self.text.as_str())
    }
}

fn is_problem(line: &str) -> bool {
    line.contains("WARN") || line.contains("ERROR") || line.contains("Exception")
}

/// Dedupe key: kmp.log's `<unix ms> tid=<n>` prefix dropped, hex and digit runs folded to `#`.
pub fn problem_key(line: &str) -> String {
    let mut rest = line.trim();
    let mut it = rest.splitn(3, char::is_whitespace);
    if let (Some(a), Some(b), Some(c)) = (it.next(), it.next(), it.next()) {
        if !a.is_empty() && a.bytes().all(|x| x.is_ascii_digit()) && b.starts_with("tid=") {
            rest = c;
        }
    }
    let rest = rest.trim_start();
    let b = rest.as_bytes();
    let mut out = String::with_capacity(rest.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'0' && i + 1 < b.len() && (b[i + 1] == b'x' || b[i + 1] == b'X') {
            i += 2;
            while i < b.len() && b[i].is_ascii_hexdigit() {
                i += 1;
            }
            out.push('#');
        } else if b[i].is_ascii_digit() {
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            out.push('#');
        } else {
            let ch = rest[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// (line count, distinct problems with an occurrence after line `since`, in `seq` order).
/// A `since` past the end means the log rotated (kmp.log at `log_max_kb`): start from line 0.
pub fn problems(text: &str, since: usize) -> (usize, Vec<Problem>) {
    let since = if since > text.lines().count() { 0 } else { since };
    let mut order: Vec<String> = Vec::new();
    let mut by_key: std::collections::HashMap<String, Problem> = std::collections::HashMap::new();
    let mut total = 0;
    for (n, line) in text.lines().enumerate() {
        total = n + 1;
        if !is_problem(line) {
            continue;
        }
        let k = problem_key(line);
        let p = by_key.entry(k.clone()).or_insert_with(|| {
            order.push(k.clone());
            Problem { seq: n + 1, last_line: n + 1, count: 0, new_count: 0, text: line.trim().chars().take(400).collect() }
        });
        p.count += 1;
        p.last_line = n + 1;
        if n + 1 > since {
            p.new_count += 1;
        }
    }
    let list = order.into_iter().filter_map(|k| by_key.remove(&k)).filter(|p| p.last_line > since).collect();
    (total, list)
}

impl mcp::Tools for RigTools {
    fn list(&self) -> Vec<Json> {
        let mut out: Vec<Json> = self
            .entries
            .iter()
            .filter(|e| self.allow_raw || !e.raw)
            .map(|e| {
                Json::obj()
                    .with("name", mcp::tool_name(&e.full))
                    .with("description", format!("{} (ctl `{}` on the given rig instance)", e.help, e.name))
                    .with("inputSchema", Self::tool_schema(e))
            })
            .collect();
        let rig = |name: &str, desc: &str, schema: Json| Json::obj().with("name", name).with("description", desc).with("inputSchema", schema);
        out.push(rig(
            "ctl",
            "Any ctl command by name on the given instance(s), for commands this rig build does not list.",
            obj_schema(vec![("instance", instance_prop(false)), ("cmd", ty("string", "command name (short or <ns>.<cmd>)")), ("args", ty("object", "the command's arguments"))], &["instance", "cmd"]),
        ));
        out.push(rig("rig_status", "The current rig run: phase, message, and each instance's pid, port, profile, ready/alive.", obj_schema(vec![], &[])));
        out.push(rig(
            "rig_launch",
            "Start a rig run (muted, isolated instances from the rig's own game mirror). With wait (default) returns once every instance is at the menu or the run failed.",
            obj_schema(
                vec![
                    ("count", ty("integer", "instances, 1..16 (default 1)")),
                    ("base_port", ty("integer", "ctl port of instance 0 (default 47100)")),
                    ("ttl", ty("integer", "seconds before the run stops itself (default 900)")),
                    ("fps", ty("integer", "frame cap per instance (0 = loader default)")),
                    ("min_free_gb", ty("number", "RAM floor (default 12)")),
                    ("boot_timeout", ty("integer", "seconds per instance to reach the menu (default 180)")),
                    ("settle", ty("integer", "seconds between instances (default 15)")),
                    ("max_players", ty("integer", "max_players in each kmp.toml, 2..12")),
                    ("dll", ty("string", "version.dll to install into the rig mirror")),
                    ("profile_prefix", ty("string", "test profile prefix (default rig)")),
                    ("second_copy", int_list("instances started as a second game copy")),
                    ("local_ports", int_list("local_port per instance")),
                    ("wait", ty("boolean", "wait until ready (default true)")),
                ],
                &[],
            ),
        ));
        out.push(rig("rig_kill", "Stop the current run: kill instances, restore the registry, write isolation.txt.", obj_schema(vec![], &[])));
        out.push(rig("rig_shot", "PrintWindow capture of an instance's window into the run folder (no focus change); returns the .bmp path.", obj_schema(vec![("instance", instance_prop(true))], &["instance"])));
        out.push(rig(
            "rig_logs",
            "Tail of an instance's kmp.log (or Player.log).",
            obj_schema(
                vec![("instance", instance_prop(true)), ("player", ty("boolean", "Player.log instead of kmp.log")), ("tail", ty("integer", "lines, 1..2000 (default 60)")), ("grep", ty("string", "only lines containing this text"))],
                &["instance"],
            ),
        ));
        out.push(rig(
            "rig_problems",
            "Deduplicated WARN/ERROR/Exception lines of the instances' kmp.log and Player.log. seq = first line number; pass the returned since object back to see only newer occurrences.",
            obj_schema(
                vec![
                    ("instance", instance_prop(false)),
                    ("log", Json::obj().with("type", "string").with("enum", Json::Arr(vec!["kmp".into(), "player".into(), "both".into()]))),
                    ("since", ty("object", "{\"<instance>.<kmp|player>\": line} from a previous call")),
                    ("limit", ty("integer", "distinct problems per log, 1..1000 (default 100)")),
                ],
                &[],
            ),
        ));
        out
    }

    fn call(&self, name: &str, args: &Json) -> Option<ToolResult> {
        Some(match name {
            "ctl" => self.call_ctl(args),
            "rig_status" => self.rig_status(),
            "rig_launch" => self.rig_launch(args),
            "rig_kill" => match self.backend.kill() {
                Ok(out) => ToolResult::ok(Json::obj().with("ok", true).with("output", out)),
                Err(e) => ToolResult::err(e),
            },
            "rig_shot" => self.rig_shot(args),
            "rig_logs" => self.rig_logs(args),
            "rig_problems" => self.rig_problems(args),
            _ => {
                let e = self.entries.iter().find(|e| (self.allow_raw || !e.raw) && mcp::tool_name(&e.full) == name)?;
                self.call_command(e, args)
            }
        })
    }
}

/// Reads newline-delimited JSON-RPC from `r`, writes replies to `w` (one line each).
pub fn serve(r: impl BufRead, mut w: impl Write, tools: &dyn mcp::Tools) {
    for line in r.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(out) = mcp::handle_text(&line, &SRV, tools) {
            if writeln!(w, "{out}").and_then(|_| w.flush()).is_err() {
                break;
            }
        }
    }
}

pub fn run(args: &[String]) -> i32 {
    // Our std handles belong to the MCP client: children (launch -> detached supervisor) must not
    // inherit them, or the client's pipes stay open for the whole rig run.
    unsafe {
        for h in crate::win::STD_HANDLES {
            let h = crate::win::GetStdHandle(h);
            if !h.is_null() && h != crate::win::INVALID_HANDLE_VALUE {
                crate::win::SetHandleInformation(h, crate::win::HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
    let tools = RigTools::new(Box::new(RealBackend), args.iter().any(|a| a == "--allow-raw"));
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    serve(stdin.lock(), stdout.lock(), &tools);
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// A fake loader ctl port on 127.0.0.1 (ephemeral port, loopback only): records each request
    /// line and answers like the loader would.
    fn fake_ctl() -> (u16, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(s) = s else { continue };
                let seen = s2.clone();
                std::thread::spawn(move || {
                    let mut w = s.try_clone().unwrap();
                    let mut r = BufReader::new(s);
                    let mut line = String::new();
                    while r.read_line(&mut line).map(|n| n > 0).unwrap_or(false) {
                        let req = Json::parse(line.trim()).unwrap();
                        seen.lock().unwrap().push(line.trim().to_string());
                        let reply = match req.str("cmd") {
                            Some("status") => Json::obj().with("id", Json::Null).with("ok", true).with("state", "RunningGame").with("port", port),
                            Some("crownloss") => Json::obj().with("id", Json::Null).with("ok", false).with("error", "host only"),
                            Some(c) => Json::obj().with("id", Json::Null).with("ok", true).with("got", c),
                            None => Json::obj().with("ok", false),
                        };
                        let _ = w.write_all(format!("{}\n", reply.dump()).as_bytes());
                        line.clear();
                    }
                });
            }
        });
        (port, seen)
    }

    struct Fake {
        st: Option<State>,
        calls: Arc<Mutex<Vec<String>>>,
    }
    impl Backend for Fake {
        fn state(&self) -> Option<State> {
            self.st.clone()
        }
        fn alive(&self, _: u32, _: u64) -> bool {
            false
        }
        fn launch(&self, args: &[String], wait: bool) -> Result<String, String> {
            self.calls.lock().unwrap().push(format!("launch {} wait={wait}", args.join(" ")));
            Ok("ready".into())
        }
        fn kill(&self) -> Result<String, String> {
            self.calls.lock().unwrap().push("kill".into());
            Ok("done".into())
        }
        fn shot(&self, pid: u32, run: &Path, tag: &str) -> Result<PathBuf, String> {
            Ok(run.join(format!("shot-{tag}-{pid}.bmp")))
        }
    }

    fn temp_run(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kmp-rig-mcp-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn state(run: &Path, ports: &[u16]) -> State {
        State {
            run_dir: run.to_path_buf(),
            phase: "ready".into(),
            message: "test".into(),
            insts: ports
                .iter()
                .enumerate()
                .map(|(k, p)| Inst { idx: k, pid: 1000 + k as u32, ctime: 1, port: *p, profile: format!("rig{k}"), ready: true, exited: false, dir: run.join(format!("i{k}")) })
                .collect(),
            ..Default::default()
        }
    }

    fn tools(st: Option<State>, raw: bool) -> (RigTools, Arc<Mutex<Vec<String>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        (RigTools::new(Box::new(Fake { st, calls: calls.clone() }), raw), calls)
    }

    /// Runs a whole stdio session and returns the reply lines, parsed.
    fn session(t: &RigTools, lines: &[&str]) -> Vec<Json> {
        let input = lines.join("\n") + "\n";
        let mut out = Vec::new();
        serve(BufReader::new(input.as_bytes()), &mut out, t);
        String::from_utf8(out).unwrap().lines().map(|l| Json::parse(l).unwrap()).collect()
    }

    fn result(r: &Json) -> &Json {
        r.get("result").unwrap_or_else(|| panic!("no result: {}", r.dump()))
    }

    #[test]
    fn stdio_initialize_list_and_forward_to_fake_ctl() {
        let (p0, seen0) = fake_ctl();
        let (p1, seen1) = fake_ctl();
        let run = temp_run("fwd");
        let (t, _) = tools(Some(state(&run, &[p0, p1])), false);
        let r = session(
            &t,
            &[
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"t"}}}"#,
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"status","arguments":{"instance":1}}}"#,
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"debug_move","arguments":{"instance":"all","dx":5,"timeout_ms":100}}}"#,
                r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"coop-rules_crownloss","arguments":{"instance":0,"slot":1}}}"#,
                r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"coop-rules_crownloss","arguments":{"instance":0}}}"#,
                r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"status","arguments":{"instance":7}}}"#,
                r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"ctl","arguments":{"instance":[0],"cmd":"brandnew","args":{"a":1}}}}"#,
            ],
        );
        assert_eq!(r.len(), 8, "notification must not be answered");
        assert_eq!(result(&r[0]).str("protocolVersion"), Some("2025-06-18"));
        let Some(Json::Arr(list)) = result(&r[1]).get("tools") else { panic!() };
        let names: Vec<&str> = list.iter().filter_map(|t| t.str("name")).collect();
        for n in ["status", "debug_move", "multiplayer_host", "coop-rules_crownloss", "ctl", "rig_status", "rig_launch", "rig_kill", "rig_shot", "rig_logs", "rig_problems"] {
            assert!(names.contains(&n), "{n} missing from {names:?}");
        }
        for n in ["call", "debug_invoke", "debug_latehook"] {
            assert!(!names.contains(&n), "raw tool {n} listed");
        }
        assert!(names.iter().all(|n| n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')));
        let mv = list.iter().find(|t| t.str("name") == Some("debug_move")).unwrap();
        let req = mv.get("inputSchema").unwrap().get("required").unwrap();
        assert_eq!(req, &Json::Arr(vec!["instance".into()]));
        // status on instance 1 only, forwarded by short name
        let res = result(&r[2]);
        assert_eq!(res.bool("isError"), Some(false));
        assert_eq!(res.get("structuredContent").unwrap().num("port"), Some(p1 as f64));
        // fan out to both instances
        let res = result(&r[3]);
        let Some(Json::Arr(reps)) = res.get("structuredContent").unwrap().get("replies") else { panic!("{}", res.dump()) };
        assert_eq!(reps.len(), 2);
        assert!(seen0.lock().unwrap().iter().any(|l| l == r#"{"cmd":"move","src":"rig","dx":5,"timeout_ms":100}"#), "{:?}", seen0.lock().unwrap());
        assert!(seen1.lock().unwrap().iter().any(|l| l.starts_with(r#"{"cmd":"move""#)));
        // a ctl failure is a tool error, not a protocol error
        assert_eq!(result(&r[4]).bool("isError"), Some(true));
        // schema refusal happens before anything is sent
        assert_eq!(result(&r[5]).bool("isError"), Some(true));
        assert!(result(&r[5]).get("content").unwrap().dump().contains("slot: required"));
        assert_eq!(seen0.lock().unwrap().iter().filter(|l| l.contains("crownloss")).count(), 1);
        assert_eq!(result(&r[6]).bool("isError"), Some(true));
        assert!(seen0.lock().unwrap().iter().any(|l| l == r#"{"cmd":"brandnew","src":"rig","a":1}"#));
        let _ = std::fs::remove_dir_all(&run);
    }

    #[test]
    fn raw_commands_only_with_allow_raw() {
        let (p0, seen) = fake_ctl();
        let run = temp_run("raw");
        let (t, _) = tools(Some(state(&run, &[p0])), false);
        let r = session(&t, &[r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ctl","arguments":{"instance":0,"cmd":"invoke"}}}"#, r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"call","arguments":{"instance":0}}}"#]);
        assert_eq!(result(&r[0]).bool("isError"), Some(true));
        assert!(r[1].get("error").is_some(), "hidden raw tool must be unknown");
        assert!(seen.lock().unwrap().is_empty());
        let (t, _) = tools(Some(state(&run, &[p0])), true);
        let r = session(&t, &[r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"call","arguments":{"instance":0,"class":"A","method":"B"}}}"#]);
        assert_eq!(result(&r[0]).bool("isError"), Some(false));
        let _ = std::fs::remove_dir_all(&run);
    }

    #[test]
    fn rig_tools_use_the_backend() {
        let run = temp_run("rig");
        let (t, calls) = tools(Some(state(&run, &[1])), false);
        let r = session(
            &t,
            &[
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"rig_launch","arguments":{"count":2,"second_copy":[1],"local_ports":[47391,47391],"ttl":600}}}"#,
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"rig_launch","arguments":{"count":99}}}"#,
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"rig_kill"}}"#,
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"rig_shot","arguments":{"instance":0}}}"#,
                r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"rig_status"}}"#,
            ],
        );
        assert_eq!(result(&r[0]).bool("isError"), Some(false));
        assert_eq!(result(&r[1]).bool("isError"), Some(true));
        assert_eq!(*calls.lock().unwrap(), vec!["launch --count 2 --ttl 600 --second-copy 1 --local-ports 47391,47391 wait=true".to_string(), "kill".to_string()]);
        assert!(result(&r[3]).get("structuredContent").unwrap().str("path").unwrap().ends_with("shot-i0-1000.bmp"));
        let st = result(&r[4]).get("structuredContent").unwrap();
        assert_eq!(st.str("phase"), Some("ready"));
        let (t, _) = tools(None, false);
        let r = session(&t, &[r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"status","arguments":{"instance":0}}}"#]);
        assert!(result(&r[0]).get("content").unwrap().dump().contains("no rig run recorded"));
        let _ = std::fs::remove_dir_all(&run);
    }

    #[test]
    fn logs_and_problems_from_the_run_folder() {
        let run = temp_run("logs");
        let st = state(&run, &[1]);
        let logs = st.insts[0].kmp_log();
        std::fs::create_dir_all(logs.parent().unwrap()).unwrap();
        let kmp = "1700000000001 tid=11     INFO  boot\n\
                   1700000000002 tid=11     WARN  peer 3 late by 120 ms\n\
                   1700000000003 tid=12     WARN  peer 4 late by 95 ms\n\
                   1700000000004 tid=11     ERROR hook at 0x7ffa12 failed\n\
                   1700000000005 tid=11     INFO  fine\n";
        std::fs::write(&logs, kmp).unwrap();
        std::fs::write(st.insts[0].player_log(), "NullReferenceException: x\n  at Foo\nNullReferenceException: x\n").unwrap();
        let (t, _) = tools(Some(st), false);
        let r = session(
            &t,
            &[
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"rig_logs","arguments":{"instance":0,"tail":2}}}"#,
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"rig_problems","arguments":{}}}"#,
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"rig_problems","arguments":{"instance":0,"log":"kmp","since":{"0.kmp":3}}}}"#,
            ],
        );
        let lg = result(&r[0]).get("structuredContent").unwrap();
        assert_eq!(lg.get("lines"), Some(&Json::Arr(vec![kmp.lines().nth(3).unwrap().into(), kmp.lines().nth(4).unwrap().into()])));
        let pr = result(&r[1]).get("structuredContent").unwrap();
        let Some(Json::Arr(per_log)) = pr.get("logs") else { panic!() };
        assert_eq!(per_log.len(), 2);
        let Some(Json::Arr(kp)) = per_log[0].get("problems") else { panic!() };
        assert_eq!(kp.len(), 2, "two WARN lines differing only in numbers fold into one: {}", pr.dump());
        assert_eq!((kp[0].num("seq"), kp[0].num("count")), (Some(2.0), Some(2.0)));
        assert_eq!(kp[1].num("seq"), Some(4.0));
        let Some(Json::Arr(pp)) = per_log[1].get("problems") else { panic!() };
        assert_eq!((pp.len(), pp[0].num("count")), (1, Some(2.0)));
        assert_eq!(pr.get("since").unwrap().num("0.kmp"), Some(5.0));
        // since 3: only the ERROR line (line 4) is newer
        let pr = result(&r[2]).get("structuredContent").unwrap();
        let Some(Json::Arr(per_log)) = pr.get("logs") else { panic!() };
        let Some(Json::Arr(kp)) = per_log[0].get("problems") else { panic!() };
        assert_eq!(kp.len(), 1);
        assert_eq!(kp[0].num("seq"), Some(4.0));
        let _ = std::fs::remove_dir_all(&run);
    }

    #[test]
    fn problem_keys_fold_numbers_and_prefix() {
        assert_eq!(problem_key("1700000000002 tid=11     WARN  peer 3 late by 120 ms"), "WARN  peer # late by # ms");
        assert_eq!(problem_key("ERROR at 0xDEADbeef"), "ERROR at #");
        let (n, p) = problems("a\nWARN x 1\nWARN x 2\nok\n", 0);
        assert_eq!(n, 4);
        assert_eq!(p, vec![Problem { seq: 2, last_line: 3, count: 2, new_count: 2, text: "WARN x 1".into() }]);
        assert!(problems("WARN x 1\n", 1).1.is_empty());
        // rotated log: a cursor past the end reads from the start again
        assert_eq!(problems("WARN x 1\n", 50).1.len(), 1);
    }
}
