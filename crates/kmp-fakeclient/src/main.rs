//! kmp-fakeclient: fake joining clients for soak tests (no game process).
//!
//! Each fake speaks kmp-net (UDP, 127.0.0.1) and, inside it, the game's joiner protocol as captured
//! from real joiners: raw connect, handshake, world-sync request, catch-up request, client ready,
//! then heartbeats and a moving monarch at a real client's rates. See docs/SOAK.md.
//!
//!   kmp-fakeclient run --host 127.0.0.1:47300 --count N --duration S [--move-pattern sweep|pace|wander|still] ...
//!   kmp-fakeclient walk <capture.bin>...     (checks the message walker against real captures)

mod fake;
mod proto;
mod walkcheck;

use fake::{Fake, FakeCfg, Pattern, Phase};
use kmp_net::udp::{UdpConfig, UdpTransport};
use kmp_net::{ClientSession, Identity, SessionConfig};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// GameAssembly.dll sha256 of the target build (TARGET.md), the kmp handshake's build hash.
fn target_sha() -> String {
    include_str!("../../../TARGET.md")
        .split(|c: char| !c.is_ascii_hexdigit())
        .find(|w| w.len() == 64)
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// kmp-loader's version (the host requires an exact match).
fn loader_version() -> String {
    include_str!("../../kmp-loader/Cargo.toml")
        .lines()
        .find_map(|l| l.trim().strip_prefix("version").map(|r| r.trim_start_matches([' ', '=']).trim().trim_matches('"').to_string()))
        .unwrap_or_else(|| "0.0.0".into())
}

fn hash_bytes(hex: &str) -> Result<[u8; 32], String> {
    if hex.len() != 64 {
        return Err(format!("build sha must be 64 hex chars, got {}", hex.len()));
    }
    let mut h = [0u8; 32];
    for (i, b) in h.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|e| e.to_string())?;
    }
    Ok(h)
}

struct Opts {
    host: SocketAddr,
    count: usize,
    duration_s: u64,
    join_timeout_s: u64,
    stagger_ms: u64,
    report: Option<String>,
    mod_version: String,
    /// The handshake mods list (`--mods id=version,...`): a host refuses a joiner whose list
    /// differs, so pass the host's (soak.ps1 reads it from the host's `mods` reply).
    mods: kmp_net::wire::ModList,
    build_sha: String,
    name: String,
    cfg: FakeCfg,
    sample_s: u64,
}

fn usage() -> ! {
    eprintln!(
        "usage: kmp-fakeclient run --host 127.0.0.1:PORT --count N --duration S [--move-pattern sweep|pace|wander|still]\n\
         \x20        [--join-timeout S] [--stagger-ms MS] [--report PATH] [--sample-s S] [--amp U] [--speed U/S]\n\
         \x20        [--pause-ms MS] [--step-ms MS] [--hb-ms MS] [--frame-ms MS] [--start-x X] [--no-skin]\n\
         \x20        [--mod-version V] [--mods id=ver,...] [--build-sha HEX] [--game-proto N] [--name PREFIX]\n\
         \x20  kmp-fakeclient walk <capture.bin>..."
    );
    std::process::exit(2)
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let num = |k: &str, d: f64| -> Result<f64, String> { opt(k).map(|v| v.parse::<f64>().map_err(|e| format!("{k}: {e}"))).unwrap_or(Ok(d)) };
    let host: SocketAddr = opt("--host").unwrap_or_else(|| "127.0.0.1:47300".into()).parse().map_err(|e| format!("--host: {e}"))?;
    if !host.ip().is_loopback() {
        return Err("--host must be a 127.0.0.1 address (the UDP backend is loopback only)".into());
    }
    let mut cfg = FakeCfg::default();
    if let Some(p) = opt("--move-pattern") {
        cfg.pattern = Pattern::parse(&p).ok_or(format!("--move-pattern {p}: sweep|pace|wander|still"))?;
    }
    cfg.amp = num("--amp", cfg.amp as f64)? as f32;
    cfg.speed = num("--speed", cfg.speed as f64)? as f32;
    cfg.pause_ms = num("--pause-ms", cfg.pause_ms as f64)? as u64;
    cfg.step_ms = num("--step-ms", cfg.step_ms as f64)?.max(1.0) as u64;
    cfg.hb_ms = num("--hb-ms", cfg.hb_ms as f64)?.max(10.0) as u64;
    cfg.frame_ms = num("--frame-ms", cfg.frame_ms as f64)?.max(1.0) as u64;
    cfg.default_x = num("--start-x", cfg.default_x as f64)? as f32;
    cfg.skin = !args.iter().any(|a| a == "--no-skin");
    cfg.game_proto = num("--game-proto", cfg.game_proto as f64)? as i32;
    let count = num("--count", 1.0)? as usize;
    if !(1..=64).contains(&count) {
        return Err("--count must be 1..64".into());
    }
    Ok(Opts {
        host,
        count,
        duration_s: num("--duration", 60.0)? as u64,
        join_timeout_s: num("--join-timeout", 60.0 + 30.0 * count as f64)? as u64,
        stagger_ms: num("--stagger-ms", 500.0)? as u64,
        report: opt("--report"),
        // The host refuses any other loader build: pass its `status.build.loader_full` (soak.ps1 does).
        mod_version: opt("--mod-version").unwrap_or_else(loader_version),
        mods: parse_mods(&opt("--mods").unwrap_or_default())?,
        build_sha: opt("--build-sha").unwrap_or_else(target_sha).to_ascii_lowercase(),
        name: opt("--name").unwrap_or_else(|| "fake".into()),
        sample_s: num("--sample-s", 5.0)?.max(1.0) as u64,
        cfg,
    })
}

/// `id=version,id=version` -> a handshake list. The host compares lists by id and version, so the
/// hash (the host's own sha256) is not needed here and stays zero.
pub fn parse_mods(s: &str) -> Result<kmp_net::wire::ModList, String> {
    let mut mods = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (id, v) = part.split_once('=').ok_or(format!("--mods: '{part}' is not id=version"))?;
        mods.push(kmp_net::wire::ModEntry { id: id.trim().into(), version: v.trim().into() });
    }
    if mods.len() > kmp_net::wire::MAX_MODS {
        return Err(format!("--mods: at most {} mods", kmp_net::wire::MAX_MODS));
    }
    mods.sort();
    Ok(kmp_net::wire::ModList { hash: [0; 32], mods })
}

// ------------------------------------------------------------------ tiny JSON writer

pub fn js(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn fnum(v: f64) -> String {
    if v.is_finite() {
        format!("{v:.3}")
    } else {
        "null".into()
    }
}

fn counters_json(c: &fake::Counters) -> String {
    format!(
        "{{\"pkts_out\":{},\"bytes_out\":{},\"msgs_out\":{},\"pkts_in\":{},\"bytes_in\":{},\"msgs_in\":{},\"ctrl_in\":{},\"hb_sent\":{},\"hb_acked\":{},\"hb_recv\":{},\"pos_sent\":{},\"relayed_in\":{},\"crpc_in\":{},\"partial_walks\":{},\"send_errors\":{}}}",
        c.pkts_out, c.bytes_out, c.msgs_out, c.pkts_in, c.bytes_in, c.msgs_in, c.ctrl_in, c.hb_sent, c.hb_acked, c.hb_recv, c.pos_sent, c.relayed_in, c.crpc_in, c.partial_walks, c.send_errors
    )
}

fn map_json<K: std::fmt::Display>(m: impl Iterator<Item = (K, u64)>) -> String {
    let v: Vec<String> = m.map(|(k, v)| format!("\"{k}\":{v}")).collect();
    format!("{{{}}}", v.join(","))
}

fn pct(v: &mut [u64], p: f64) -> Option<u64> {
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    Some(v[((v.len() - 1) as f64 * p).round() as usize])
}

/// Final per-fake record.
struct Done {
    idx: usize,
    json: String,
    phase: Phase,
}

fn fake_json<T: kmp_net::Transport>(idx: usize, f: &Fake<T>, steady_s: f64, steady: Option<&fake::Counters>) -> String {
    let r = &f.r;
    let phases: Vec<String> = r.phase_times.iter().map(|(p, t)| format!("{}:{}", js(p.name()), t)).collect();
    let mut rtt = r.hb_rtt_ms.clone();
    let rates = match steady {
        Some(s) if steady_s > 0.0 => format!(
            "{{\"seconds\":{},\"bytes_in_per_s\":{},\"bytes_out_per_s\":{},\"msgs_in_per_s\":{},\"msgs_out_per_s\":{},\"pkts_in_per_s\":{},\"pkts_out_per_s\":{},\"relayed_in_per_s\":{},\"pos_sent_per_s\":{},\"counters\":{}}}",
            fnum(steady_s),
            fnum(s.bytes_in as f64 / steady_s),
            fnum(s.bytes_out as f64 / steady_s),
            fnum(s.msgs_in as f64 / steady_s),
            fnum(s.msgs_out as f64 / steady_s),
            fnum(s.pkts_in as f64 / steady_s),
            fnum(s.pkts_out as f64 / steady_s),
            fnum(s.relayed_in as f64 / steady_s),
            fnum(s.pos_sent as f64 / steady_s),
            counters_json(s)
        ),
        _ => "null".into(),
    };
    format!(
        "{{\"idx\":{idx},\"peer\":{},\"slot\":{},\"first_joiner\":{},\"phase\":{},\"fail\":{},\"phases_ms\":{{{}}},\"world_sync_bytes\":{},\"world_sync_chunks\":{},\"catchup_inferred\":{},\"spawn_x\":{},\"x\":{},\"kmp_rtt_ms\":{},\"hb_rtt_ms\":{{\"n\":{},\"p50\":{},\"p95\":{},\"max\":{}}},\"puppets\":[{}],\"counters\":{},\"steady\":{},\"codes_in\":{},\"partial_by_code\":{},\"relayed_by_id\":{},\"events\":[{}]}}",
        r.peer,
        r.slot.map(|s| s.to_string()).unwrap_or("null".into()),
        r.first_joiner,
        js(f.phase.name()),
        r.fail.as_deref().map(js).unwrap_or("null".into()),
        phases.join(","),
        r.world_sync_bytes,
        r.world_sync_chunks,
        r.catchup_inferred.map(js).unwrap_or("null".into()),
        r.spawn_x.map(|x| fnum(x as f64)).unwrap_or("null".into()),
        fnum(r.x as f64),
        r.kmp_rtt_ms.map(|v| v.to_string()).unwrap_or("null".into()),
        rtt.len(),
        pct(&mut rtt, 0.5).map(|v| v.to_string()).unwrap_or("null".into()),
        pct(&mut rtt, 0.95).map(|v| v.to_string()).unwrap_or("null".into()),
        rtt.iter().max().map(|v| v.to_string()).unwrap_or("null".into()),
        r.puppets.iter().map(|(s, id)| format!("{{\"slot\":{s},\"id\":{id}}}")).collect::<Vec<_>>().join(","),
        counters_json(&f.c),
        rates,
        map_json(r.codes_in.iter().map(|(k, v)| (k, *v))),
        map_json(r.partial_by_code.iter().map(|(k, v)| (k, *v))),
        map_json(r.relayed_by_id.iter().map(|(k, v)| (k, *v))),
        r.events.iter().map(|e| js(e)).collect::<Vec<_>>().join(",")
    )
}

fn log(t0: Instant, s: &str) {
    use std::io::Write;
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "[{:>8.1}] {s}", t0.elapsed().as_secs_f64());
    let _ = o.flush();
}

fn run(o: Opts) -> i32 {
    let t0 = Instant::now();
    let build = match hash_bytes(&o.build_sha) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    log(t0, &format!(
        "kmp-fakeclient {}: {} fake(s) -> {} pattern {} duration {} s (mod {} build {}..)",
        env!("CARGO_PKG_VERSION"),
        o.count,
        o.host,
        o.cfg.pattern.name(),
        o.duration_s,
        o.mod_version,
        &o.build_sha[..12]
    ));
    let ms = move || t0.elapsed().as_millis() as u64;
    // Steady phase starts once every fake is ready or failed (or the join timeout hits).
    let settled = Arc::new(AtomicUsize::new(0));
    let steady_start = Arc::new(AtomicU64::new(0));
    let stop_at = Arc::new(AtomicU64::new(u64::MAX));
    let done: Arc<Mutex<Vec<Done>>> = Arc::new(Mutex::new(Vec::new()));
    // Live sample lines (aggregate) for the soak script.
    let live: Arc<Mutex<Vec<(u64, u64, u64, u64, u64)>>> = Arc::new(Mutex::new(vec![(0, 0, 0, 0, 0); o.count]));
    let mut handles = Vec::new();
    for i in 0..o.count {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(o.stagger_ms));
        }
        let (settled, steady_start, stop_at, done, live) = (settled.clone(), steady_start.clone(), stop_at.clone(), done.clone(), live.clone());
        let mut cfg = o.cfg.clone();
        cfg.seed = 0x5EED + i as u64;
        let name = format!("{}{}", o.name, i);
        let ident = Identity::new(build, &o.mod_version, &name).with_mods(o.mods.clone());
        let host = o.host;
        let total = o.count;
        let dur = o.duration_s * 1000;
        let join_to = o.join_timeout_s * 1000;
        handles.push(std::thread::Builder::new().name(name.clone()).spawn(move || {
            let t = match UdpTransport::bind(0, UdpConfig::default()) {
                Ok(t) => t,
                Err(e) => {
                    log(t0, &format!("fake {i}: bind failed: {e}"));
                    settled.fetch_add(1, Ordering::AcqRel);
                    return;
                }
            };
            let sess = match ClientSession::connect(t, host, SessionConfig::new(ident), ms()) {
                Ok(s) => s,
                Err(e) => {
                    log(t0, &format!("fake {i}: connect failed: {e:?}"));
                    settled.fetch_add(1, Ordering::AcqRel);
                    return;
                }
            };
            let mut f = Fake::new(sess, cfg, ms());
            let start = ms();
            let mut last_phase = f.phase;
            let mut counted = false;
            let mut steady_base: Option<(u64, fake::Counters)> = None;
            loop {
                let now = ms();
                let alive = f.tick(now);
                if f.phase != last_phase {
                    log(t0, &format!("fake {i} (peer {}): {} -> {}", f.r.peer, last_phase.name(), f.phase.name()));
                    last_phase = f.phase;
                }
                if !counted && (f.phase == Phase::Ready || f.phase == Phase::Failed || now - start > join_to) {
                    counted = true;
                    if settled.fetch_add(1, Ordering::AcqRel) + 1 == total {
                        steady_start.store(now.max(1), Ordering::Release);
                        stop_at.store(now + dur, Ordering::Release);
                        log(t0, &format!("all {total} fake(s) settled; steady phase for {} s", dur / 1000));
                    }
                }
                let ss = steady_start.load(Ordering::Acquire);
                if ss != 0 && steady_base.is_none() && f.phase == Phase::Ready {
                    steady_base = Some((now, f.c.clone()));
                }
                if let Ok(mut l) = live.lock() {
                    l[i] = (f.c.bytes_in, f.c.bytes_out, f.c.msgs_in, f.c.msgs_out, (f.phase == Phase::Ready) as u64);
                }
                if !alive || now >= stop_at.load(Ordering::Acquire) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let end = ms();
            let (steady_s, steady) = match &steady_base {
                Some((t, c)) if f.phase == Phase::Ready => ((end - t) as f64 / 1000.0, Some(f.c.minus(c))),
                _ => (0.0, None),
            };
            let json = fake_json(i, &f, steady_s, steady.as_ref());
            let phase = f.phase;
            f.close();
            // Let the close (and last acks) get out.
            let until = ms() + 200;
            while ms() < until {
                let _ = f.sess.tick(ms());
                std::thread::sleep(Duration::from_millis(5));
            }
            if !counted {
                settled.fetch_add(1, Ordering::AcqRel);
            }
            done.lock().unwrap_or_else(|p| p.into_inner()).push(Done { idx: i, json, phase });
        }));
    }
    // Sampler: aggregate fake-side rates every sample_s.
    let mut prev = (0u64, 0u64, 0u64, 0u64);
    let mut prev_t = ms();
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let fin = handles.iter().all(|h| h.as_ref().map(|h| h.is_finished()).unwrap_or(true));
        let now = ms();
        if now - prev_t >= o.sample_s * 1000 || fin {
            let l = live.lock().unwrap_or_else(|p| p.into_inner()).clone();
            let s = l.iter().fold((0, 0, 0, 0, 0), |a, x| (a.0 + x.0, a.1 + x.1, a.2 + x.2, a.3 + x.3, a.4 + x.4));
            let dt = (now - prev_t).max(1) as f64 / 1000.0;
            log(t0, &format!(
                "sample ready={}/{} in {:.0} B/s out {:.0} B/s msgs_in {:.1}/s msgs_out {:.1}/s",
                s.4,
                o.count,
                (s.0 - prev.0) as f64 / dt,
                (s.1 - prev.1) as f64 / dt,
                (s.2 - prev.2) as f64 / dt,
                (s.3 - prev.3) as f64 / dt
            ));
            prev = (s.0, s.1, s.2, s.3);
            prev_t = now;
        }
        if fin {
            break;
        }
    }
    for h in handles.into_iter().flatten() {
        let _ = h.join();
    }
    let mut d = std::mem::take(&mut *done.lock().unwrap_or_else(|p| p.into_inner()));
    d.sort_by_key(|x| x.idx);
    let ready = d.iter().filter(|x| x.phase == Phase::Ready).count();
    let json = format!(
        "{{\"tool\":\"kmp-fakeclient\",\"version\":{},\"host\":{},\"count\":{},\"ready\":{},\"pattern\":{},\"duration_s\":{},\"mod_version\":{},\"build_sha\":{},\"elapsed_s\":{},\"fakes\":[{}]}}",
        js(env!("CARGO_PKG_VERSION")),
        js(&o.host.to_string()),
        o.count,
        ready,
        js(o.cfg.pattern.name()),
        o.duration_s,
        js(&o.mod_version),
        js(&o.build_sha),
        fnum(t0.elapsed().as_secs_f64()),
        d.iter().map(|x| x.json.as_str()).collect::<Vec<_>>().join(",")
    );
    match &o.report {
        Some(p) => match std::fs::write(p, &json) {
            Ok(()) => log(t0, &format!("report written: {p}")),
            Err(e) => log(t0, &format!("report write failed {p}: {e}")),
        },
        None => println!("{json}"),
    }
    log(t0, &format!("done: {ready}/{} fake(s) reached ready", o.count));
    if ready == o.count {
        0
    } else {
        1
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(|s| s.as_str()) {
        Some("run") => match parse(&args[1..]) {
            Ok(o) => run(o),
            Err(e) => {
                eprintln!("{e}");
                usage()
            }
        },
        Some("walk") if args.len() > 1 => walkcheck::main(&args[1..]),
        Some("version") => {
            println!("kmp-fakeclient {} (speaks mod {} build {})", env!("CARGO_PKG_VERSION"), loader_version(), target_sha());
            0
        }
        _ => usage(),
    };
    std::process::exit(code)
}

#[cfg(test)]
mod tests;
