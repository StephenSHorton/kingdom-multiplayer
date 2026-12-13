//! kmp-rig: runs several Kingdom Two Crowns instances on one PC to test clients.
//!
//!   kmp-rig launch --count N [--base-port 47100] [--ttl 900] [--fps N] [--min-free-gb 12] [--dll <version.dll>] [--max-players N] [--extra-toml <file>] [--mods-off i:id,..] [--stamp i:stamp,..] [--seed-home <dir> [--keep-seed-toml]] [--packs <i>:<pack folder>,...]
//!   kmp-rig status
//!   kmp-rig cmd <i> '<json>'          e.g. kmp-rig cmd 0 '{"cmd":"status"}'
//!   kmp-rig logs <i> [--player] [--tail N]
//!   kmp-rig shot <i>                  PrintWindow capture into the run folder (no focus change)
//!   kmp-rig kill
//!   kmp-rig mcp [--allow-raw]       stdio MCP server over the run's instances (mcp.rs, docs/TESTING.md)
//!
//! `launch` starts a detached supervisor (`kmp-rig supervise ...`) and waits until every
//! instance reached the main menu (or failed). The supervisor holds the rig mutex
//! `Global\kingdom-multiplayer-rig` for the whole run, refuses to start while any game is
//! running, checks the game build, refreshes the rig's own mirror of the game folder
//! (`%LOCALAPPDATA%\kingdom-multiplayer\rig-game`, see mirror.rs; the Steam folder and its
//! `version.dll` are only read), exports the game's registry key and hashes the real save
//! trees (LocalLow/noio, Steam userdata/*/701160), starts each instance with its own
//! KMP_TEST_PROFILE / KMP_CTL_PORT / KMP_HOME / -logFile / window offset / SteamAppId, watches
//! audio (emergency session mute), and on `kill`, TTL expiry or all instances exiting: kills
//! instances by tracked PID + creation time, restores the registry, re-hashes the save trees
//! and writes `isolation.txt`. A crashed supervisor's registry backup is restored by the next
//! run (`<rig>/registry-pending.txt`).

mod audio;
mod mcp;
mod mirror;
mod shot;
mod state;
mod sys;
mod win;

use state::{Inst, State};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const RIG_MUTEX: &str = "Global\\kingdom-multiplayer-rig";
const GAME_DIR: &str = "C:\\Program Files (x86)\\Steam\\steamapps\\common\\Kingdom Two Crowns";
const GAME_EXE: &str = "KingdomTwoCrowns.exe";
/// The loader's known-good build list (same file kmp-loader compiles in). A new pin is one
/// `build` line there; the rig accepts any GameAssembly.dll sha256 listed.
const KNOWN_BUILDS: &str = include_str!("../../kmp-loader/data/known_builds.txt");

/// (label, GameAssembly.dll sha256) of every `build` line in known_builds.txt.
fn known_game_builds(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|raw| {
            let t: Vec<&str> = raw.split('#').next().unwrap_or("").split_whitespace().collect();
            match t.as_slice() {
                ["build", label, _ts, _size, ga, _md] if ga.len() == 64 => Some((label.to_string(), ga.to_ascii_lowercase())),
                _ => None,
            }
        })
        .collect()
}
const REG_KEY: &str = "HKCU\\Software\\noio\\KingdomTwoCrowns";
const STEAM_USERDATA: &str = "C:\\Program Files (x86)\\Steam\\userdata";
const EST_INSTANCE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("launch") => cmd_launch(&args[1..]),
        Some("supervise") => cmd_supervise(&args[1..]),
        Some("status") => cmd_status(),
        Some("cmd") => cmd_cmd(&args[1..]),
        Some("logs") => cmd_logs(&args[1..]),
        Some("kill") => cmd_kill(),
        Some("shot") => cmd_shot(&args[1..]),
        Some("mcp") => mcp::run(&args[1..]),
        _ => {
            eprintln!("usage: kmp-rig launch --count N [--base-port P] [--ttl S] [--fps N] [--min-free-gb G] [--dll PATH] [--max-players N] [--extra-toml FILE] [--mods-off i:id,..] [--stamp i:stamp,..] [--seed-home DIR [--keep-seed-toml]] [--packs I:DIR,...] [--foreground]\n       kmp-rig status | cmd <i> <json> | logs <i> [--player] [--tail N] | shot <i> | kill | mcp [--allow-raw]");
            2
        }
    };
    std::process::exit(code);
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

#[derive(Clone)]
struct LaunchOpts {
    count: usize,
    base_port: u16,
    ttl: u64,
    fps: u32,
    min_free_gb: f64,
    boot_timeout: u64,
    settle: u64,
    /// Loader build to install into the rig's mirror (never the Steam folder) after the rig mutex is taken.
    dll: Option<PathBuf>,
    /// `max_players` written into each instance's kmp.toml (0 = leave the loader default).
    max_players: u32,
    /// Test profile name prefix (`rig` -> profiles rig0, rig1, ...). Lets agents that run at the
    /// same time keep their own save profiles.
    profile_prefix: String,
    /// Instances started as a second game copy (env `KMP_SECOND_COPY=1`; docs/design/TWO-COPIES-PER-PC.md).
    second_copy: Vec<usize>,
    /// `local_port` per instance (kmp.toml); instances past the list get 0 (off), so rig runs
    /// never use the players' default port.
    local_ports: Vec<u16>,
    /// A TOML file appended to every instance's kmp.toml (e.g. `[mods] director = true`), so a
    /// rig run can turn on an off-by-default mod without touching the player's own config.
    extra_toml: Option<PathBuf>,
    /// A folder copied into every instance's mod home before the game starts (`<dir>/i<k>` when
    /// it exists, else the whole folder), e.g. a previous run's `home/sidecar/` tree, so a relaunch
    /// sees the sidecars before the first campaign loads.
    seed_home: Option<PathBuf>,
    /// With `--seed-home`: a seeded `kmp.toml` is kept as it is (no rig header, no `--mods-off`,
    /// no `--extra-toml`), so a relaunch reads the file a player's game left (the mod manager's
    /// writes). Test profiles mute the game whatever the file says.
    keep_seed_toml: bool,
    /// `[mods] <id> = false` per instance (`--mods-off 1:riders,2:counter`): peers with different
    /// mod lists, for the handshake's mods log (R7).
    mods_off: Vec<(usize, String)>,
    /// Env `KMP_TEST_BUILD_STAMP` per instance (`--stamp 1:other`): that instance reports another
    /// loader build (`<version>-other`) in its handshake and lobby tags, so the exact-version
    /// refusal can be seen with the one mirror dll. The loader honours it only with a test profile.
    stamps: Vec<(usize, String)>,
    /// Content packs copied into one instance's `<home>/packs/<folder>` before it boots
    /// (`--packs 0:C:/path/packs/steeds-extra`), so peers run different pack sets (the host sends
    /// its packs to joiners). Never the `KMP_PACKS` environment, which every instance shares.
    packs: Vec<(usize, PathBuf)>,
}

fn parse_stamps(v: Option<&str>) -> Result<Vec<(usize, String)>, String> {
    let mut out: Vec<(usize, String)> = Vec::new();
    for e in v.unwrap_or("").split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let (i, st) = e.split_once(':').ok_or_else(|| format!("bad --stamp entry '{e}' (want <instance>:<stamp>)"))?;
        let i = i.trim().parse::<usize>().map_err(|_| format!("bad --stamp instance in '{e}'"))?;
        let st = st.trim();
        if st.is_empty() || st.len() > 32 || !st.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_') {
            return Err(format!("bad --stamp value in '{e}' (1..32 of [A-Za-z0-9._])"));
        }
        if out.iter().any(|(j, _)| *j == i) {
            return Err(format!("--stamp {i}: given twice"));
        }
        out.push((i, st.to_string()));
    }
    Ok(out)
}

fn parse_packs(v: Option<&str>) -> Result<Vec<(usize, PathBuf)>, String> {
    let mut out = Vec::new();
    for e in v.unwrap_or("").split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let (i, dir) = e.split_once(':').ok_or_else(|| format!("bad --packs entry '{e}' (want <instance>:<pack folder>)"))?;
        let i = i.trim().parse::<usize>().map_err(|_| format!("bad --packs instance in '{e}'"))?;
        let p = std::fs::canonicalize(dir.trim()).map_err(|err| format!("--packs {dir}: {err}"))?;
        if !p.join("mod.toml").is_file() {
            return Err(format!("--packs {}: no mod.toml (not a pack folder)", p.display()));
        }
        out.push((i, p));
    }
    Ok(out)
}

/// Copies a pack folder (files and one level of subfolders, as the pack layout allows).
fn copy_pack(src: &Path, dst: &Path) -> std::io::Result<usize> {
    let _ = std::fs::remove_dir_all(dst);
    std::fs::create_dir_all(dst)?;
    let mut n = 0;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let t = e.file_type()?;
        if t.is_dir() {
            std::fs::create_dir_all(dst.join(e.file_name()))?;
            for e2 in std::fs::read_dir(e.path())? {
                let e2 = e2?;
                if e2.file_type()?.is_file() {
                    std::fs::copy(e2.path(), dst.join(e.file_name()).join(e2.file_name()))?;
                    n += 1;
                }
            }
        } else if t.is_file() {
            std::fs::copy(e.path(), dst.join(e.file_name()))?;
            n += 1;
        }
    }
    Ok(n)
}

fn parse_mods_off(v: Option<&str>) -> Result<Vec<(usize, String)>, String> {
    let mut out = Vec::new();
    for e in v.unwrap_or("").split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let (i, id) = e.split_once(':').ok_or_else(|| format!("bad --mods-off entry '{e}' (want <instance>:<mod id>)"))?;
        let i = i.trim().parse::<usize>().map_err(|_| format!("bad --mods-off instance in '{e}'"))?;
        let id = id.trim();
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(format!("bad --mods-off mod id in '{e}'"));
        }
        out.push((i, id.to_string()));
    }
    Ok(out)
}

/// Copies every file under `from` into `to` (folders made as needed). Returns the files copied.
fn copy_tree(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<usize> {
    let mut n = 0;
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let ft = e.file_type()?;
        let dst = to.join(e.file_name());
        if ft.is_dir() {
            n += copy_tree(&e.path(), &dst)?;
        } else if ft.is_file() {
            std::fs::copy(e.path(), &dst)?;
            n += 1;
        }
    }
    Ok(n)
}

fn parse_list<T: std::str::FromStr>(v: Option<&str>, name: &str) -> Result<Vec<T>, String> {
    match v {
        None => Ok(vec![]),
        Some(s) => s.split(',').filter(|x| !x.trim().is_empty()).map(|x| x.trim().parse::<T>().map_err(|_| format!("bad {name} entry '{x}'"))).collect(),
    }
}

fn parse_launch(args: &[String]) -> Result<LaunchOpts, String> {
    let num = |n: &str, d: f64| -> Result<f64, String> { opt(args, n).map(|v| v.parse::<f64>().map_err(|_| format!("bad {n}"))).unwrap_or(Ok(d)) };
    let o = LaunchOpts {
        count: num("--count", 1.0)? as usize,
        base_port: num("--base-port", 47100.0)? as u16,
        ttl: num("--ttl", 900.0)? as u64,
        fps: num("--fps", 0.0)? as u32,
        min_free_gb: num("--min-free-gb", 12.0)?,
        boot_timeout: num("--boot-timeout", 180.0)? as u64,
        settle: num("--settle", 15.0)? as u64,
        max_players: num("--max-players", 0.0)? as u32,
        profile_prefix: opt(args, "--profile-prefix").unwrap_or("rig").to_string(),
        second_copy: parse_list(opt(args, "--second-copy"), "--second-copy")?,
        local_ports: parse_list(opt(args, "--local-ports"), "--local-ports")?,
        mods_off: parse_mods_off(opt(args, "--mods-off"))?,
        stamps: parse_stamps(opt(args, "--stamp"))?,
        packs: parse_packs(opt(args, "--packs"))?,
        extra_toml: match opt(args, "--extra-toml") {
            Some(p) => {
                let p = std::fs::canonicalize(p).map_err(|e| format!("--extra-toml {p}: {e}"))?;
                if !p.is_file() {
                    return Err(format!("--extra-toml {}: not a file", p.display()));
                }
                Some(p)
            }
            None => None,
        },
        seed_home: match opt(args, "--seed-home") {
            Some(p) => {
                let p = std::fs::canonicalize(p).map_err(|e| format!("--seed-home {p}: {e}"))?;
                if !p.is_dir() {
                    return Err(format!("--seed-home {}: not a folder", p.display()));
                }
                Some(p)
            }
            None => None,
        },
        keep_seed_toml: flag(args, "--keep-seed-toml"),
        dll: match opt(args, "--dll") {
            Some(p) => {
                let p = std::fs::canonicalize(p).map_err(|e| format!("--dll {p}: {e}"))?;
                if !p.is_file() {
                    return Err(format!("--dll {}: not a file", p.display()));
                }
                Some(p)
            }
            None => None,
        },
    };
    // 12 = kmp-loader nplayer::MAX_PLAYERS (one id block per player).
    if o.max_players != 0 && !(2..=12).contains(&o.max_players) {
        return Err("--max-players must be 2..12".into());
    }
    if o.profile_prefix.is_empty() || o.profile_prefix.len() > 24 || !o.profile_prefix.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("--profile-prefix: 1..24 of [A-Za-z0-9_-]".into());
    }
    if o.count == 0 || o.count > 16 {
        return Err("--count must be 1..16".into());
    }
    if let Some(i) = o.second_copy.iter().find(|i| **i >= o.count) {
        return Err(format!("--second-copy {i}: no such instance (count {})", o.count));
    }
    if o.local_ports.len() > o.count {
        return Err("--local-ports: more entries than instances".into());
    }
    if let Some((i, _)) = o.mods_off.iter().find(|(i, _)| *i >= o.count) {
        return Err(format!("--mods-off {i}: no such instance (count {})", o.count));
    }
    if let Some((i, _)) = o.stamps.iter().find(|(i, _)| *i >= o.count) {
        return Err(format!("--stamp {i}: no such instance (count {})", o.count));
    }
    if let Some((i, _)) = o.packs.iter().find(|(i, _)| *i >= o.count) {
        return Err(format!("--packs {i}: no such instance (count {})", o.count));
    }
    Ok(o)
}

fn launch_args(o: &LaunchOpts, run: &Path) -> Vec<String> {
    let mut v: Vec<String> = vec![
        "supervise".into(),
        "--run-dir".into(),
        run.to_string_lossy().into_owned(),
        "--count".into(),
        o.count.to_string(),
        "--base-port".into(),
        o.base_port.to_string(),
        "--ttl".into(),
        o.ttl.to_string(),
        "--fps".into(),
        o.fps.to_string(),
        "--min-free-gb".into(),
        o.min_free_gb.to_string(),
        "--boot-timeout".into(),
        o.boot_timeout.to_string(),
        "--settle".into(),
        o.settle.to_string(),
        "--max-players".into(),
        o.max_players.to_string(),
        "--profile-prefix".into(),
        o.profile_prefix.clone(),
    ];
    if !o.second_copy.is_empty() {
        v.push("--second-copy".into());
        v.push(o.second_copy.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","));
    }
    if !o.local_ports.is_empty() {
        v.push("--local-ports".into());
        v.push(o.local_ports.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","));
    }
    if !o.mods_off.is_empty() {
        v.push("--mods-off".into());
        v.push(o.mods_off.iter().map(|(i, id)| format!("{i}:{id}")).collect::<Vec<_>>().join(","));
    }
    if !o.stamps.is_empty() {
        v.push("--stamp".into());
        v.push(o.stamps.iter().map(|(i, st)| format!("{i}:{st}")).collect::<Vec<_>>().join(","));
    }
    if !o.packs.is_empty() {
        v.push("--packs".into());
        v.push(o.packs.iter().map(|(i, p)| format!("{i}:{}", p.display())).collect::<Vec<_>>().join(","));
    }
    if let Some(t) = &o.extra_toml {
        v.push("--extra-toml".into());
        v.push(t.to_string_lossy().into_owned());
    }
    if let Some(t) = &o.seed_home {
        v.push("--seed-home".into());
        v.push(t.to_string_lossy().into_owned());
    }
    if o.keep_seed_toml {
        v.push("--keep-seed-toml".into());
    }
    if let Some(d) = &o.dll {
        v.push("--dll".into());
        v.push(d.to_string_lossy().into_owned());
    }
    v
}

fn steam_dll_sha() -> String {
    sys::sha256_file(&Path::new(GAME_DIR).join("version.dll")).unwrap_or_else(|_| "absent".into())
}

fn new_run_dir() -> PathBuf {
    new_run_dir_in(&state::rig_root(), now_unix())
}

/// A run folder no other launch has: `run-<unix>`, or `run-<unix>-<n>` when another launcher took
/// that second. The folder is created exclusively (`create_dir`, not `create_dir_all`): two agents
/// launching in the same second used to share one folder, and the loser's supervisor, failing on
/// the rig mutex, overwrote the winner's state.txt (phase failed, no instances), so the winner's
/// `kmp-rig status` / `kill` lost track of its own game (seen live 2026-12-12).
fn new_run_dir_in(root: &Path, t: u64) -> PathBuf {
    let _ = std::fs::create_dir_all(root);
    for n in 1..1000u32 {
        let d = if n == 1 { root.join(format!("run-{t}")) } else { root.join(format!("run-{t}-{n}")) };
        match std::fs::create_dir(&d) {
            Ok(()) => return d,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return d,
        }
    }
    root.join(format!("run-{t}-{}", std::process::id()))
}

// ------------------------------------------------------------------ launch (client side)

fn cmd_launch(args: &[String]) -> i32 {
    let o = match parse_launch(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let run = new_run_dir();
    if flag(args, "--foreground") {
        return supervise(&o, &run);
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("kmp-rig.exe"));
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x8;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    let spawn = |flags: u32| {
        Command::new(&exe).args(launch_args(&o, &run)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(flags).spawn()
    };
    let child = spawn(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| spawn(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP));
    let child = match child {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cannot start supervisor: {e}");
            return 1;
        }
    };
    println!("supervisor pid {} run {}", child.id(), run.display());
    let limit = Instant::now() + Duration::from_secs(o.count as u64 * (o.boot_timeout + o.settle + 30) + 120);
    let mut last = String::new();
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let Some(st) = State::load(&run) else {
            if Instant::now() > limit {
                eprintln!("supervisor never wrote state; see {}", run.join("rig.log").display());
                return 1;
            }
            continue;
        };
        let line = format!("[{}] {}", st.phase, st.message);
        if line != last {
            println!("{line}");
            last = line;
        }
        match st.phase.as_str() {
            "ready" => {
                print_status(&st);
                return 0;
            }
            "failed" | "done" => {
                eprintln!("run ended: {}; log {}", st.message, run.join("rig.log").display());
                return 1;
            }
            _ => {}
        }
        if Instant::now() > limit {
            eprintln!("timed out waiting for the run to become ready; `kmp-rig kill` cleans up");
            return 1;
        }
    }
}

// ------------------------------------------------------------------ supervisor

struct Logger {
    path: PathBuf,
}
impl Logger {
    fn say(&self, m: &str) {
        let line = format!("{} {m}\n", now_unix());
        eprint!("{line}");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.path) {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

fn cmd_supervise(args: &[String]) -> i32 {
    let o = match parse_launch(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let run = opt(args, "--run-dir").map(PathBuf::from).unwrap_or_else(new_run_dir);
    supervise(&o, &run)
}

fn save_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(up) = std::env::var_os("USERPROFILE") {
        roots.push(PathBuf::from(up).join("AppData").join("LocalLow").join("noio"));
    }
    if let Ok(rd) = std::fs::read_dir(STEAM_USERDATA) {
        for e in rd.flatten() {
            let p = e.path().join("701160");
            if p.is_dir() {
                roots.push(p);
            }
        }
    }
    roots
}

fn reg(args: &[&str]) -> bool {
    Command::new("reg").args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn pending_marker() -> PathBuf {
    state::rig_root().join("registry-pending.txt")
}

/// Restores the game's registry key from a backup made by a run (marker: `<backup>` or `absent`).
fn restore_registry(log: &Logger) -> bool {
    let Ok(t) = std::fs::read_to_string(pending_marker()) else { return true };
    let t = t.trim().to_string();
    reg(&["delete", REG_KEY, "/f"]);
    let ok = if t == "absent" { true } else { reg(&["import", &t]) };
    log.say(&format!("registry restore from {t}: ok={ok}"));
    if ok {
        let _ = std::fs::remove_file(pending_marker());
    }
    ok
}

fn game_running() -> Vec<u32> {
    sys::processes().into_iter().filter(|p| p.exe.eq_ignore_ascii_case(GAME_EXE)).map(|p| p.pid).collect()
}

fn ctl_request(port: u16, line: &str, timeout: Duration) -> Result<String, String> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(800)).map_err(|e| format!("connect {port}: {e}"))?;
    s.set_read_timeout(Some(timeout)).ok();
    s.write_all(format!("{}\n", line.trim()).as_bytes()).map_err(|e| e.to_string())?;
    let mut r = BufReader::new(s);
    let mut out = String::new();
    r.read_line(&mut out).map_err(|e| e.to_string())?;
    Ok(out.trim().to_string())
}

fn json_field<'a>(reply: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{key}\":\"");
    let i = reply.find(&pat)? + pat.len();
    let rest = &reply[i..];
    Some(&rest[..rest.find('"')?])
}

struct Sample {
    lines: Vec<String>,
}

/// Measures every live instance: RAM, CPU over `window`, GPU dedicated; plus system totals.
fn measure(insts: &[Inst], window: Duration) -> Sample {
    let live: Vec<&Inst> = insts.iter().filter(|i| !i.exited && sys::alive(i.pid, i.ctime)).collect();
    let c0: Vec<u64> = live.iter().map(|i| sys::cpu_time(i.pid).unwrap_or(0)).collect();
    let t0 = Instant::now();
    std::thread::sleep(window);
    let dt = t0.elapsed().as_secs_f64();
    let gpu = sys::gpu_dedicated();
    let ncpu = sys::logical_cpus() as f64;
    let mut lines = Vec::new();
    let (mut ws_sum, mut priv_sum, mut gpu_sum, mut cpu_sum) = (0u64, 0u64, 0u64, 0f64);
    for (k, i) in live.iter().enumerate() {
        let m = sys::memory(i.pid);
        let c1 = sys::cpu_time(i.pid).unwrap_or(0);
        let core_pct = (c1.saturating_sub(c0[k]) as f64 / 1e7) / dt * 100.0;
        let g = gpu.get(&i.pid).copied().unwrap_or(0);
        let (ws, pv, pk) = m.map(|m| (m.working_set, m.private, m.peak_working_set)).unwrap_or((0, 0, 0));
        ws_sum += ws;
        priv_sum += pv;
        gpu_sum += g;
        cpu_sum += core_pct;
        lines.push(format!(
            "instance {} pid {}: ws {:.0} MB, private {:.0} MB, peak ws {:.0} MB, gpu dedicated {:.0} MB, cpu {:.0}% of one core ({:.1}% of {} threads)",
            i.idx,
            i.pid,
            ws as f64 / 1048576.0,
            pv as f64 / 1048576.0,
            pk as f64 / 1048576.0,
            g as f64 / 1048576.0,
            core_pct,
            core_pct / ncpu,
            ncpu
        ));
    }
    let (avail, total) = sys::system_memory();
    let smi = Command::new("nvidia-smi")
        .args(["--query-gpu=memory.used,memory.total,utilization.gpu", "--format=csv,noheader"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().replace('\n', "; "))
        .unwrap_or_default();
    lines.push(format!(
        "total for {} instances: ws {:.0} MB, private {:.0} MB, gpu dedicated {:.0} MB, cpu {:.0}% of one core; system RAM free {:.1} of {:.1} GB; nvidia-smi (used, total, util): {}",
        live.len(),
        ws_sum as f64 / 1048576.0,
        priv_sum as f64 / 1048576.0,
        gpu_sum as f64 / 1048576.0,
        cpu_sum,
        avail as f64 / 1073741824.0,
        total as f64 / 1073741824.0,
        smi
    ));
    Sample { lines }
}

fn supervise(o: &LaunchOpts, run: &Path) -> i32 {
    let _ = std::fs::create_dir_all(run);
    let log = Logger { path: run.join("rig.log") };
    let me = unsafe { win::GetCurrentProcessId() };
    let mut st = State {
        run_dir: run.to_path_buf(),
        supervisor_pid: me,
        supervisor_ctime: sys::creation_time(me).unwrap_or(0),
        phase: "starting".into(),
        message: "waiting for rig mutex".into(),
        deadline_unix: now_unix() + o.ttl,
        insts: Vec::new(),
    };
    let _ = st.save();
    let mutex = match sys::Mutex::take(RIG_MUTEX, 60_000) {
        Ok(m) => m,
        Err(e) => {
            log.say(&e);
            st.phase = "failed".into();
            st.message = e;
            let _ = st.save();
            return 3;
        }
    };
    let _ = std::fs::write(run.join("owner"), my_owner());
    let _ = state::set_current(run);
    log.say(&format!("rig mutex taken; run {}", run.display()));
    if !restore_registry(&log) {
        return fail(&mut st, &log, "a previous run left a registry backup that could not be restored", mutex);
    }
    let running = game_running();
    if !running.is_empty() {
        return fail(&mut st, &log, &format!("{GAME_EXE} already running (pids {running:?}); refusing (it may be Stephen's game)"), mutex);
    }
    let steam_game = PathBuf::from(GAME_DIR);
    let steam_dll_before = steam_dll_sha();
    let _ = std::fs::write(run.join("steam-version-dll.txt"), format!("before {steam_dll_before}\n"));
    log.say(&format!("Steam game folder version.dll sha256 {steam_dll_before} (never written by the rig)"));
    let ga_sha = match sys::sha256_file(&steam_game.join("GameAssembly.dll")) {
        Ok(h) => match known_game_builds(KNOWN_BUILDS).into_iter().find(|(_, s)| *s == h) {
            Some((label, _)) => {
                log.say(&format!("GameAssembly.dll sha256 matches known build {label}"));
                h
            }
            None => return fail(&mut st, &log, &format!("GameAssembly.dll sha256 {h} is not in known_builds.txt (TARGET.md); STOP"), mutex),
        },
        Err(e) => return fail(&mut st, &log, &e, mutex),
    };
    // Every instance runs from the rig's own mirror of the game folder (mirror.rs).
    let game = mirror::mirror_root();
    match mirror::ensure(&steam_game, &game, GAME_EXE, &ga_sha) {
        Ok(r) if r.rebuilt => log.say(&format!("mirror {} rebuilt ({}): {} files hard-linked, {} copied", game.display(), r.why, r.linked, r.copied)),
        Ok(r) => log.say(&format!("mirror {} current ({})", game.display(), r.why)),
        Err(e) => return fail(&mut st, &log, &format!("mirror build failed: {e}"), mutex),
    }
    match sys::sha256_file(&game.join("GameAssembly.dll")) {
        Ok(h) if h == ga_sha => {}
        Ok(h) => return fail(&mut st, &log, &format!("mirror GameAssembly.dll sha256 {h} != Steam folder {ga_sha}"), mutex),
        Err(e) => return fail(&mut st, &log, &e, mutex),
    }
    if let Some(src) = &o.dll {
        match mirror::install_dll(src, &game) {
            Ok((prev, got)) => {
                let _ = std::fs::write(run.join("dll.txt"), format!("source {}\ninstalled {}\nsha256 {got}\nprevious {prev}\n", src.display(), game.join("version.dll").display()));
                log.say(&format!("version.dll installed into the mirror from {} (sha256 {got}, previous {prev})", src.display()));
            }
            Err(e) => return fail(&mut st, &log, &format!("--dll install failed: {e}"), mutex),
        }
    } else if let Ok(h) = sys::sha256_file(&game.join("version.dll")) {
        let _ = std::fs::write(run.join("dll.txt"), format!("source (already in the mirror)\ninstalled {}\nsha256 {h}\n", game.join("version.dll").display()));
        log.say(&format!("mirror version.dll already installed (sha256 {h}); no --dll given"));
    } else {
        return fail(&mut st, &log, &format!("no version.dll in the mirror {}; pass --dll <path>", game.display()), mutex);
    }
    if let Err(e) = mirror::check_own_file(&game.join("version.dll")) {
        return fail(&mut st, &log, &e, mutex);
    }

    // Registry backup (PlayerPrefs + Unity Screenmanager values are shared by all instances).
    let backup = run.join("noio-registry.reg");
    let marker = if reg(&["query", REG_KEY]) {
        if !reg(&["export", REG_KEY, &backup.to_string_lossy(), "/y"]) {
            return fail(&mut st, &log, "registry export failed; refusing to launch", mutex);
        }
        backup.to_string_lossy().into_owned()
    } else {
        "absent".to_string()
    };
    if std::fs::write(pending_marker(), &marker).is_err() {
        return fail(&mut st, &log, "cannot write registry-pending marker", mutex);
    }
    log.say(&format!("registry exported ({marker})"));
    let roots = save_roots();
    let before = sys::snapshot(&roots);
    log.say(&format!("save snapshot: {} files under {:?}", before.len(), roots));
    let _ = std::fs::write(run.join("before.txt"), before.iter().map(|(k, v)| format!("{v}  {k}\n")).collect::<String>());

    st.phase = "launching".into();
    let mut measures: Vec<String> = Vec::new();
    let mut emergency_muted: Vec<u32> = Vec::new();
    let mut peak_max = 0f32;
    let mut audio_samples = 0u64;
    for k in 0..o.count {
        let (avail, _) = sys::system_memory();
        let floor = (o.min_free_gb * 1073741824.0) as u64;
        if avail < floor + EST_INSTANCE_BYTES {
            let m = format!("RAM floor: {:.1} GB free, need {:.1} GB floor + {:.1} GB for instance {k}; not starting more", avail as f64 / 1073741824.0, o.min_free_gb, EST_INSTANCE_BYTES as f64 / 1073741824.0);
            log.say(&m);
            measures.push(m);
            break;
        }
        let dir = run.join(format!("i{k}"));
        let home = dir.join("home");
        let _ = std::fs::create_dir_all(&home);
        let mut toml = String::from("enabled = true\nmute_audio = true\ntick_hooks = true\ntick_methods = [\"SteamManager.Update\", \"Game.Update\"]\nlog_max_kb = 8192\n");
        if o.max_players != 0 {
            toml.push_str(&format!("max_players = {}\n", o.max_players));
        }
        toml.push_str(&format!("local_port = {}\n", o.local_ports.get(k).copied().unwrap_or(0)));
        let off: Vec<&str> = o.mods_off.iter().filter(|(i, _)| *i == k).map(|(_, id)| id.as_str()).collect();
        if !off.is_empty() {
            toml.push_str("[mods]\n");
            for id in &off {
                toml.push_str(&format!("{id} = false\n"));
            }
        }
        if let Some(t) = &o.extra_toml {
            match std::fs::read_to_string(t) {
                Ok(extra) => {
                    toml.push('\n');
                    toml.push_str(&extra);
                    toml.push('\n');
                    if k == 0 {
                        log.say(&format!("kmp.toml: appended {} ({} bytes) to every instance", t.display(), extra.len()));
                    }
                }
                Err(e) => log.say(&format!("kmp.toml: cannot read --extra-toml {}: {e}", t.display())),
            }
        }
        if let Some(seed) = &o.seed_home {
            let per = seed.join(format!("i{k}"));
            let from = if per.is_dir() { per } else { seed.clone() };
            match copy_tree(&from, &home) {
                Ok(n) => log.say(&format!("seed-home: copied {n} file(s) from {} into i{k}/home", from.display())),
                Err(e) => log.say(&format!("seed-home: {}: {e}", from.display())),
            }
        }
        let second = o.second_copy.contains(&k);
        if o.keep_seed_toml && home.join("kmp.toml").is_file() {
            log.say(&format!("i{k}: kept the seeded kmp.toml as it is (--keep-seed-toml)"));
        } else {
            let _ = std::fs::write(home.join("kmp.toml"), toml);
        }
        for (_, src) in o.packs.iter().filter(|(i, _)| *i == k) {
            let name = src.file_name().map(|n| n.to_os_string()).unwrap_or_default();
            match copy_pack(src, &home.join("packs").join(&name)) {
                Ok(n) => log.say(&format!("i{k}: pack {} copied into its home/packs ({n} files)", src.display())),
                Err(e) => log.say(&format!("i{k}: pack {}: copy failed: {e}", src.display())),
            }
        }
        let port = o.base_port + k as u16;
        let profile = format!("{}{k}", o.profile_prefix);
        let pos = format!("{},{}", 40 + k * 520, 40 + k * 80);
        let mut cmd = Command::new(game.join(GAME_EXE));
        cmd.current_dir(&game)
            .args(["-screen-fullscreen", "0", "-screen-width", "960", "-screen-height", "540", "-logFile"])
            .arg(dir.join("Player.log"))
            .env("SteamAppId", "701160")
            .env("SteamGameId", "701160")
            .env("KMP_HOME", &home)
            .env("KMP_TEST_PROFILE", &profile)
            .env("KMP_CTL_PORT", port.to_string())
            .env("KMP_WINDOW_POS", &pos)
            .env_remove("KMP_DISABLE")
            .env_remove("KMP_PLAYFAB")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if second {
            cmd.env("KMP_SECOND_COPY", "1");
            log.say(&format!("instance {k}: second copy (KMP_SECOND_COPY=1), local_port {}", o.local_ports.get(k).copied().unwrap_or(0)));
        } else {
            cmd.env_remove("KMP_SECOND_COPY");
        }
        match o.stamps.iter().find(|(i, _)| *i == k) {
            Some((_, st)) => {
                cmd.env("KMP_TEST_BUILD_STAMP", st);
                log.say(&format!("instance {k}: test build stamp '{st}' (KMP_TEST_BUILD_STAMP): reports another loader build"));
            }
            None => {
                cmd.env_remove("KMP_TEST_BUILD_STAMP");
            }
        }
        if o.fps > 0 {
            cmd.env("KMP_FPS", o.fps.to_string());
        } else {
            cmd.env_remove("KMP_FPS");
        }
        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                log.say(&format!("instance {k}: spawn failed: {e}"));
                break;
            }
        };
        let pid = child.id();
        let ctime = sys::creation_time(pid).unwrap_or(0);
        st.insts.push(Inst { idx: k, pid, ctime, port, profile: profile.clone(), ready: false, exited: false, dir: dir.clone() });
        st.message = format!("instance {k} started (pid {pid}, port {port}, profile {profile}); waiting for the menu");
        let _ = st.save();
        log.say(&st.message);

        // Wait for the menu (control channel), watching audio meanwhile. With a saved campaign the
        // title menu runs as `RunningGame`; a fresh profile stops at the biome select screen in
        // `ShowingSplash`. Ready = RunningGame, or ShowingSplash held for 3 polls in a row.
        let t0 = Instant::now();
        let mut ready = false;
        let mut last_state = String::new();
        let mut same = 0;
        while t0.elapsed() < Duration::from_secs(o.boot_timeout) {
            std::thread::sleep(Duration::from_millis(1000));
            audio_watch(&st.insts, &log, &mut emergency_muted, &mut peak_max, &mut audio_samples);
            if !sys::alive(pid, ctime) {
                break;
            }
            if let Ok(r) = ctl_request(port, r#"{"cmd":"status"}"#, Duration::from_secs(3)) {
                let state = json_field(&r, "state").unwrap_or("?").to_string();
                if state != last_state {
                    log.say(&format!("instance {k} state {state} at {:.1}s", t0.elapsed().as_secs_f64()));
                    last_state = state.clone();
                    same = 0;
                }
                same += 1;
                if state == "RunningGame" || (state == "ShowingSplash" && same >= 3) {
                    ready = true;
                    log.say(&format!("instance {k} at the menu ({state}) after {:.1}s: {r}", t0.elapsed().as_secs_f64()));
                    break;
                }
            }
        }
        if !ready {
            let alive = sys::alive(pid, ctime);
            let m = format!("instance {k} did not reach the menu within {}s (alive={alive}); see {}", o.boot_timeout, dir.display());
            log.say(&m);
            measures.push(m);
            st.insts[k].exited = !alive;
            let _ = st.save();
            break;
        }
        st.insts[k].ready = true;
        let _ = st.save();
        // settle, then measure with k+1 instances up
        let settle_end = Instant::now() + Duration::from_secs(o.settle);
        while Instant::now() < settle_end {
            std::thread::sleep(Duration::from_millis(1000));
            audio_watch(&st.insts, &log, &mut emergency_muted, &mut peak_max, &mut audio_samples);
        }
        let s = measure(&st.insts, Duration::from_secs(5));
        measures.push(format!("--- with {} instance(s) at the menu", k + 1));
        for l in s.lines {
            log.say(&l);
            measures.push(l);
        }
        let _ = std::fs::write(run.join("measure.txt"), measures.join("\n") + "\n");
    }
    let _ = std::fs::write(run.join("measure.txt"), measures.join("\n") + "\n");
    let n_ready = st.insts.iter().filter(|i| i.ready).count();
    if n_ready == 0 {
        st.phase = "stopping".into();
        st.message = "no instance reached the menu".into();
    } else {
        st.phase = "ready".into();
        st.message = format!("{n_ready}/{} instances at the menu (title menu or fresh-profile biome select); TTL {}s; `kmp-rig kill` to stop", o.count, o.ttl);
    }
    let _ = st.save();
    log.say(&st.message);

    // Watch until stop file, TTL, or every instance gone.
    let stop = run.join("stop");
    while st.phase == "ready" {
        std::thread::sleep(Duration::from_millis(1000));
        audio_watch(&st.insts, &log, &mut emergency_muted, &mut peak_max, &mut audio_samples);
        if stop.exists() {
            log.say("stop requested");
            break;
        }
        if now_unix() >= st.deadline_unix {
            log.say("TTL reached");
            break;
        }
        let mut changed = false;
        for i in st.insts.iter_mut() {
            if !i.exited && !sys::alive(i.pid, i.ctime) {
                i.exited = true;
                changed = true;
                log.say(&format!("instance {} (pid {}) exited", i.idx, i.pid));
            }
        }
        if changed {
            let _ = st.save();
        }
        if st.insts.iter().all(|i| i.exited) {
            log.say("all instances exited");
            break;
        }
    }
    st.phase = "stopping".into();
    let _ = st.save();
    teardown(&mut st, &log, &emergency_muted, &before, &roots, peak_max, audio_samples);
    drop(mutex);
    0
}

fn fail(st: &mut State, log: &Logger, why: &str, mutex: sys::Mutex) -> i32 {
    log.say(&format!("FAILED: {why}"));
    st.phase = "failed".into();
    st.message = why.to_string();
    let _ = st.save();
    drop(mutex);
    1
}

fn audio_watch(insts: &[Inst], log: &Logger, muted: &mut Vec<u32>, peak_max: &mut f32, samples: &mut u64) {
    let pids: Vec<u32> = insts.iter().filter(|i| !i.exited).map(|i| i.pid).collect();
    if pids.is_empty() {
        return;
    }
    match audio::query(&pids) {
        Ok(v) => {
            *samples += 1;
            for s in v {
                if s.peak > *peak_max {
                    *peak_max = s.peak;
                }
                if s.peak > 0.01 && !muted.contains(&s.pid) {
                    let n = audio::set_mute(&[s.pid], true).unwrap_or(0);
                    muted.push(s.pid);
                    log.say(&format!("EMERGENCY session mute pid {} (peak {:.4}), {n} sessions", s.pid, s.peak));
                }
            }
        }
        Err(e) => {
            if *samples == 0 {
                log.say(&format!("audio query failed: {e}"));
            }
        }
    }
}

fn kill_tree(i: &Inst, log: &Logger) {
    let kids: Vec<(u32, u64)> = sys::processes().into_iter().filter(|p| p.parent == i.pid).filter_map(|p| sys::creation_time(p.pid).map(|c| (p.pid, c))).collect();
    if sys::alive(i.pid, i.ctime) {
        let ok = sys::kill_verified(i.pid, i.ctime);
        log.say(&format!("killed instance {} pid {} (ok={ok})", i.idx, i.pid));
    }
    for (pid, c) in kids {
        // children created after the game started are its own (crash handler)
        if c >= i.ctime && sys::kill_verified(pid, c) {
            log.say(&format!("killed child pid {pid} of instance {}", i.idx));
        }
    }
}

fn teardown(st: &mut State, log: &Logger, muted: &[u32], before: &std::collections::BTreeMap<String, String>, roots: &[PathBuf], peak_max: f32, samples: u64) {
    for pid in muted {
        // Windows persists per-app mute by exe path: never leave the game muted for Stephen.
        let _ = audio::set_mute(&[*pid], false);
    }
    for i in st.insts.clone() {
        kill_tree(&i, log);
    }
    for i in st.insts.iter_mut() {
        i.exited = true;
    }
    std::thread::sleep(Duration::from_millis(1500));
    let left = game_running();
    let tracked: Vec<u32> = st.insts.iter().map(|i| i.pid).collect();
    if !left.is_empty() {
        log.say(&format!("WARNING: {GAME_EXE} still running after teardown: {left:?} (tracked {tracked:?}); not killing untracked processes"));
    }
    let reg_ok = restore_registry(log);
    let after = sys::snapshot(roots);
    let changes = sys::diff(before, &after);
    let mut rep = String::new();
    rep += &format!("save trees: {roots:?}\nfiles before {} after {}\nchanges: {}\n", before.len(), after.len(), changes.len());
    for c in &changes {
        rep += &format!("  {c}\n");
    }
    rep += &format!("registry restored: {reg_ok}\naudio: {samples} samples, max session peak {peak_max:.4}, emergency mutes {}\n", muted.len());
    rep += &format!("game processes left: {left:?}\n");
    let before_dll = std::fs::read_to_string(st.run_dir.join("steam-version-dll.txt")).unwrap_or_default();
    rep += &format!("Steam game folder version.dll sha256: {} after {}\n", before_dll.trim(), steam_dll_sha());
    let _ = std::fs::write(st.run_dir.join("isolation.txt"), &rep);
    for l in rep.lines() {
        log.say(l);
    }
    st.phase = "done".into();
    st.message = format!("stopped; {} save-tree changes; registry restored={reg_ok}; audio peak {peak_max:.4}", changes.len());
    let _ = st.save();
    log.say(&st.message);
}

// ------------------------------------------------------------------ short commands

fn load_current() -> Option<State> {
    let run = state::current_run()?;
    State::load(&run)
}

/// The tree this rig (or drive.py, which computes the same text) works for: `KMP_RIG_OWNER`, else the
/// repo or worktree the exe was built in, else the exe's folder.
fn owner_of(exe: &Path) -> String {
    let dir = exe.ancestors().skip(1).find(|d| d.join("Cargo.toml").is_file() && d.join("crates").is_dir()).or(exe.parent()).unwrap_or(exe);
    dir.to_string_lossy().trim_start_matches("\\\\?\\").replace('\\', "/").trim_end_matches('/').to_ascii_lowercase()
}

fn my_owner() -> String {
    match std::env::var("KMP_RIG_OWNER") {
        Ok(o) if !o.trim().is_empty() => o.trim().to_string(),
        _ => owner_of(&std::env::current_exe().unwrap_or_default()),
    }
}

/// None = this caller may control the run; else why not. A run without an owner file is anyone's.
fn foreign(run: &Path, me: &str) -> Option<String> {
    let o = std::fs::read_to_string(run.join("owner")).ok()?;
    let o = o.trim();
    (!o.is_empty() && o != me).then(|| format!("REFUSED: {} belongs to {o}, not to {me}. It is another agent's game: wait for it to end.", run.display()))
}

/// The current run, for commands that change it: only its owner's. Exits with code 4 otherwise
/// (two agents once drove one run, and neither result could be used, 2026-12-12).
fn load_own() -> Option<State> {
    let st = load_current()?;
    if let Some(why) = foreign(&st.run_dir, &my_owner()) {
        eprintln!("{why}");
        std::process::exit(4);
    }
    Some(st)
}

fn print_status(st: &State) {
    println!("run {} phase {}: {}", st.run_dir.display(), st.phase, st.message);
    let sup_alive = sys::alive(st.supervisor_pid, st.supervisor_ctime);
    println!("supervisor pid {} alive={sup_alive}", st.supervisor_pid);
    for i in &st.insts {
        let alive = sys::alive(i.pid, i.ctime);
        let s = if alive { ctl_request(i.port, r#"{"cmd":"status"}"#, Duration::from_secs(5)).unwrap_or_else(|e| format!("ctl error: {e}")) } else { String::new() };
        println!("[{}] pid {} port {} profile {} alive={alive} ready={} {}", i.idx, i.pid, i.port, i.profile, i.ready, s);
    }
    if st.insts.iter().any(|i| sys::alive(i.pid, i.ctime)) {
        for l in measure(&st.insts, Duration::from_secs(1)).lines {
            println!("{l}");
        }
    }
}

fn cmd_status() -> i32 {
    match load_current() {
        Some(st) => {
            print_status(&st);
            0
        }
        None => {
            println!("no rig run recorded");
            1
        }
    }
}

fn cmd_cmd(args: &[String]) -> i32 {
    let (Some(i), Some(json)) = (args.first().and_then(|v| v.parse::<usize>().ok()), args.get(1)) else {
        eprintln!("usage: kmp-rig cmd <i> <json>");
        return 2;
    };
    let Some(st) = load_own() else {
        eprintln!("no rig run recorded");
        return 1;
    };
    let Some(inst) = st.insts.iter().find(|x| x.idx == i) else {
        eprintln!("no instance {i}");
        return 1;
    };
    match ctl_request(inst.port, json, Duration::from_secs(130)) {
        Ok(r) => {
            println!("{r}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn cmd_shot(args: &[String]) -> i32 {
    let Some(i) = args.first().and_then(|v| v.parse::<usize>().ok()) else {
        eprintln!("usage: kmp-rig shot <i>");
        return 2;
    };
    let Some(st) = load_own() else {
        eprintln!("no rig run recorded");
        return 1;
    };
    let Some(inst) = st.insts.iter().find(|x| x.idx == i) else {
        eprintln!("no instance {i}");
        return 1;
    };
    match shot::capture(inst.pid, &st.run_dir, &format!("i{i}")) {
        Ok(p) => {
            println!("{}", p.display());
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn cmd_logs(args: &[String]) -> i32 {
    let Some(i) = args.first().and_then(|v| v.parse::<usize>().ok()) else {
        eprintln!("usage: kmp-rig logs <i> [--player] [--tail N]");
        return 2;
    };
    let Some(st) = load_current() else {
        eprintln!("no rig run recorded");
        return 1;
    };
    let Some(inst) = st.insts.iter().find(|x| x.idx == i) else {
        eprintln!("no instance {i}");
        return 1;
    };
    let path = if flag(args, "--player") { inst.player_log() } else { inst.kmp_log() };
    let tail = opt(args, "--tail").and_then(|v| v.parse::<usize>().ok()).unwrap_or(60);
    match std::fs::read(&path) {
        Ok(b) => {
            let t = String::from_utf8_lossy(&b);
            let lines: Vec<&str> = t.lines().collect();
            for l in &lines[lines.len().saturating_sub(tail)..] {
                println!("{l}");
            }
            0
        }
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            1
        }
    }
}

fn cmd_kill() -> i32 {
    let Some(mut st) = load_own() else {
        println!("no rig run recorded");
        return 0;
    };
    let log = Logger { path: st.run_dir.join("rig.log") };
    if sys::alive(st.supervisor_pid, st.supervisor_ctime) {
        let _ = std::fs::write(st.run_dir.join("stop"), b"stop");
        println!("asked supervisor {} to stop; waiting", st.supervisor_pid);
        let t0 = Instant::now();
        while sys::alive(st.supervisor_pid, st.supervisor_ctime) && t0.elapsed() < Duration::from_secs(180) {
            std::thread::sleep(Duration::from_millis(500));
        }
        if let Some(s2) = State::load(&st.run_dir) {
            st = s2;
        }
        if !sys::alive(st.supervisor_pid, st.supervisor_ctime) {
            println!("[{}] {}", st.phase, st.message);
            if let Ok(t) = std::fs::read_to_string(st.run_dir.join("isolation.txt")) {
                print!("{t}");
            }
            return if st.phase == "done" { 0 } else { 1 };
        }
        println!("supervisor did not stop in time; killing tracked instances directly");
    }
    // Supervisor is gone (crashed or killed): clean up its tracked instances ourselves.
    let _m = sys::Mutex::take(RIG_MUTEX, 30_000);
    for i in &st.insts {
        kill_tree(i, &log);
    }
    let ok = restore_registry(&log);
    st.phase = "done".into();
    st.message = format!("killed by `kmp-rig kill` without a supervisor; registry restored={ok}");
    let _ = st.save();
    println!("{}", st.message);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_dirs_in_the_same_second_are_distinct() {
        let root = std::env::temp_dir().join(format!("kmp-rig-rundir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let a = new_run_dir_in(&root, 1797073995);
        let b = new_run_dir_in(&root, 1797073995);
        let c = new_run_dir_in(&root, 1797073995);
        assert_eq!(a, root.join("run-1797073995"));
        assert_eq!(b, root.join("run-1797073995-2"));
        assert_eq!(c, root.join("run-1797073995-3"));
        assert!(a.is_dir() && b.is_dir() && c.is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_run_is_controlled_only_by_its_owner() {
        let root = std::env::temp_dir().join(format!("kmp-rig-owner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tree = root.join("Tree");
        std::fs::create_dir_all(tree.join("crates")).unwrap();
        std::fs::create_dir_all(tree.join("target/release")).unwrap();
        std::fs::write(tree.join("Cargo.toml"), "").unwrap();
        let me = owner_of(&tree.join("target").join("release").join("kmp-rig.exe"));
        assert!(me.ends_with("/tree") && !me.contains('\\'), "{me}");
        assert_eq!(foreign(&root, &me), None);
        std::fs::write(root.join("owner"), &me).unwrap();
        assert_eq!(foreign(&root, &me), None);
        assert!(foreign(&root, "c:/other").unwrap().starts_with("REFUSED"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn known_builds_listed_for_the_rig() {
        let b = known_game_builds(KNOWN_BUILDS);
        assert!(!b.is_empty());
        assert!(b.iter().all(|(_, s)| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())));
        let t = "# c\nbuild A 1 2 AAAA 0000\nbuild B 1 2 ".to_string() + &"ab".repeat(32) + " " + &"cd".repeat(32) + "\nrva B Player Start 0 1\n";
        assert_eq!(known_game_builds(&t), vec![("B".to_string(), "ab".repeat(32))]);
    }

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn second_copy_and_local_ports_parse_and_round_trip_to_the_supervisor() {
        let o = parse_launch(&args("--count 4 --second-copy 1,3 --local-ports 47391,47391,47392,47392")).unwrap();
        assert_eq!(o.second_copy, vec![1, 3]);
        assert_eq!(o.local_ports, vec![47391, 47391, 47392, 47392]);
        let back = parse_launch(&launch_args(&o, Path::new("x"))[1..]).unwrap();
        assert_eq!((back.second_copy, back.local_ports), (vec![1, 3], vec![47391, 47391, 47392, 47392]));
        // Defaults: no second copies, every local_port 0.
        let d = parse_launch(&args("--count 2")).unwrap();
        assert!(d.second_copy.is_empty() && d.local_ports.is_empty());
        assert!(parse_launch(&args("--count 2 --second-copy 2")).is_err());
        assert!(parse_launch(&args("--count 2 --local-ports 1,2,3")).is_err());
        assert!(parse_launch(&args("--count 2 --local-ports 1,x")).is_err());
    }

    #[test]
    fn stamp_parses_and_round_trips_to_the_supervisor() {
        let o = parse_launch(&args("--count 2 --stamp 1:stampb")).unwrap();
        assert_eq!(o.stamps, vec![(1, "stampb".to_string())]);
        let back = parse_launch(&launch_args(&o, Path::new("x"))[1..]).unwrap();
        assert_eq!(back.stamps, o.stamps);
        assert!(parse_launch(&args("--count 2")).unwrap().stamps.is_empty());
        assert!(parse_launch(&args("--count 2 --stamp 2:x")).is_err());
        assert!(parse_launch(&args("--count 2 --stamp 1:a-b")).is_err());
        assert!(parse_launch(&args("--count 2 --stamp 1:a,1:b")).is_err());
        assert!(parse_launch(&args("--count 2 --stamp x")).is_err());
    }

    #[test]
    fn mods_off_parses_and_round_trips_to_the_supervisor() {
        let o = parse_launch(&args("--count 3 --mods-off 1:riders,2:counter,2:coop-rules")).unwrap();
        assert_eq!(o.mods_off, vec![(1, "riders".to_string()), (2, "counter".to_string()), (2, "coop-rules".to_string())]);
        let back = parse_launch(&launch_args(&o, Path::new("x"))[1..]).unwrap();
        assert_eq!(back.mods_off, o.mods_off);
        assert!(parse_launch(&args("--count 2")).unwrap().mods_off.is_empty());
        assert!(parse_launch(&args("--count 2")).unwrap().packs.is_empty());
        assert!(parse_launch(&args("--count 2 --mods-off 2:riders")).is_err());
        assert!(parse_launch(&args("--count 2 --mods-off riders")).is_err());
        assert!(parse_launch(&args("--count 2 --mods-off 1:a=b")).is_err());
    }

    #[test]
    fn packs_parse_and_round_trip_to_the_supervisor() {
        let pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs/steeds-extra");
        let o = parse_launch(&args(&format!("--count 2 --packs 0:{}", pack.display()))).unwrap();
        assert_eq!(o.packs.len(), 1);
        assert_eq!(o.packs[0].0, 0);
        let back = parse_launch(&launch_args(&o, Path::new("x"))[1..]).unwrap();
        assert_eq!(back.packs, o.packs);
        assert!(parse_launch(&args(&format!("--count 1 --packs 1:{}", pack.display()))).is_err(), "no such instance");
        assert!(parse_launch(&args(&format!("--count 1 --packs 0:{}", pack.join("content").display()))).is_err(), "not a pack");
        let dst = std::env::temp_dir().join(format!("kmp-rig-pack-{}", std::process::id()));
        assert!(copy_pack(&pack, &dst).unwrap() >= 3);
        assert!(dst.join("content").join("grey_warhorse.toml").is_file());
        let _ = std::fs::remove_dir_all(&dst);
    }

    #[test]
    fn extra_toml_must_exist_and_round_trips_to_the_supervisor() {
        let f = std::env::temp_dir().join(format!("kmp-rig-extra-{}.toml", std::process::id()));
        std::fs::write(&f, "[mods]\ndirector = true\n").unwrap();
        let o = parse_launch(&args(&format!("--count 1 --extra-toml {}", f.display()))).unwrap();
        assert_eq!(o.extra_toml, Some(std::fs::canonicalize(&f).unwrap()));
        let back = parse_launch(&launch_args(&o, Path::new("x"))[1..]).unwrap();
        assert_eq!(back.extra_toml, o.extra_toml);
        assert!(parse_launch(&args("--count 1")).unwrap().extra_toml.is_none());
        let _ = std::fs::remove_file(&f);
        assert!(parse_launch(&args(&format!("--count 1 --extra-toml {}", f.display()))).is_err());
    }

    #[test]
    fn keep_seed_toml_round_trips_to_the_supervisor() {
        let d = std::env::temp_dir();
        let o = parse_launch(&args(&format!("--count 1 --seed-home {} --keep-seed-toml", d.display()))).unwrap();
        assert!(o.keep_seed_toml);
        assert!(parse_launch(&launch_args(&o, Path::new("x"))[1..]).unwrap().keep_seed_toml);
        assert!(!parse_launch(&args("--count 1")).unwrap().keep_seed_toml);
    }
}
