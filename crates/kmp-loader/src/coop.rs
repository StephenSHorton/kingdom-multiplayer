//! M3: the game's own 2-player co-op over our transport (RESEARCH.md option C).
//!
//! Seam (docs/design/TRANSPORT-SEAM.md): the Steamworks.NET P2P wrappers. Every game call site
//! of `SteamNetworking.SendP2PPacket / IsP2PPacketAvailable / ReadP2PPacket / GetP2PSessionState`
//! and `SteamMatchmaking.GetLobbyOwner` calls the wrapper's own address (checked in the dump), so
//! one detour per wrapper covers the connection (`SteamNetworkConnection`) and the connect
//! bootstrap (`UNetRouter.RunP2PConnection`). While a kmp session is active, packets addressed to
//! synthetic Steam ids ride kmp-net (reliable ordered, GAME channel); anything else goes to the
//! real wrapper. With no session the hooks are pure pass-through.
//!
//! - Host: `host` starts a kmp-net host on 127.0.0.1 and does what `UNetRouter.CommonCoreHost`
//!   does (router `isHost = true`, `NetworkBigBoss.Server_OnStart`) without a Steam lobby. When a
//!   kmp peer's first game packet (the one-byte `STEAM_CONNECT`) arrives, the main thread calls
//!   the game's own `SteamPlatformManager.OnP2PSessionRequested` for that peer's synthetic id.
//! - Client: `join` connects a kmp-net client; once welcomed, the main thread calls
//!   `SteamPlatformManager.OnLobbyEntered` with a synthetic lobby, so the game runs its whole
//!   vanilla join path (JoinRemoteGame, AwaitConnectionProcess, RunP2PConnection, world sync).
//! - Capture: every packet (both directions) and every outgoing game message (code, length) is
//!   logged to `<KMP_HOME>/capture.tsv` (+ full bytes in `capture.bin`).
//!
//! Hooks are installed only with a test profile or `coop_hooks = true` (normal launches stay
//! vanilla). Nothing here may unwind into game frames.

use crate::ctl::{self, Command};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::*;
use kmp_net::any::{AnyAddr, AnyTransport};
use kmp_net::udp::{UdpConfig, UdpTransport};
use kmp_net::{ClientEvent, ClientSession, ClientState, HostEvent, HostSession, Identity, SessionConfig, Target};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::io::Write;
use std::net::SocketAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

pub(crate) const ACS: &str = "Assembly-CSharp.dll";
const STEAMWORKS: &str = "com.rlabrecque.steamworks.net.dll";

/// `NetworkMessageCodes.STEAM_CONNECT`.
const STEAM_CONNECT: u8 = 20;

// ------------------------------------------------------------------ synthetic Steam ids
//
// Both rig instances log in to the same Steam account, so real ids cannot tell peers apart.
// Synthetic ids keep Steam's layout (universe 1) with account numbers in 0x7E00_0000.. so they
// never collide with the local account. They never reach Steam: every wrapper that would pass one
// to Steam is hooked.

const FAKE_USER_BASE: u64 = 0x0110_0001_7E00_0000; // universe 1, individual, instance 1
pub(crate) const FAKE_LOBBY: u64 = 0x0184_0000_7E00_0001; // universe 1, chat, lobby instance flag

pub fn fake_user(peer: u16) -> u64 {
    FAKE_USER_BASE | peer as u64
}
pub fn peer_of(id: u64) -> Option<u16> {
    (id & !0xFFFF == FAKE_USER_BASE && id & 0xFFFF != 0).then_some((id & 0xFFFF) as u16)
}
fn is_fake(id: u64) -> bool {
    peer_of(id).is_some() || id == FAKE_LOBBY
}

// ------------------------------------------------------------------ session state

/// M7: one transport type (kmp-net `AnyTransport`): UDP for `host`/`join` and the rig's
/// Steam-flow swap, Steam (ISteamNetworkingMessages) for real players (steam_session.rs).
pub(crate) enum Sess {
    Host(HostSession<AnyTransport>),
    Client(ClientSession<AnyTransport>),
}

#[derive(Default)]
pub(crate) struct Stats {
    pub pkts_out: u64,
    pub bytes_out: u64,
    pub pkts_in: u64,
    pub bytes_in: u64,
    pub send_errors: u64,
    pub violations: u64,
    pub oversize_reads: u64,
}

pub(crate) struct Net {
    pub sess: Sess,
    /// Packets for the game: (synthetic sender id, Steam channel, bytes).
    inbox: VecDeque<(u64, i32, Vec<u8>)>,
    /// Host: peers whose session request was handed to the game.
    pub accepted: HashSet<u16>,
    /// Host: peers waiting for the main thread to run OnP2PSessionRequested.
    pending_accept: VecDeque<u16>,
    /// Client: welcomed by the host (main thread then enters the synthetic lobby).
    welcomed: bool,
    my_peer: u16,
    events: VecDeque<String>,
    pub stats: Stats,
    /// M4: N-player routing state (nplayer.rs).
    pub np: crate::nplayer::NpNet,
    peers_seen: HashMap<u16, String>,
    port: u16,
    /// Client: 127.0.0.1 port to forward a second local copy from once welcomed (0 = none).
    pub fwd_port: u16,
    fwd_opened: bool,
    /// Client in an N-player session (max > 2): enter the game's lobby only once the host says
    /// it is our turn (OP_GO). The game's own connect gives up 20 s after the lobby enter, and a
    /// join queued behind another peer's catch-up can wait longer than that.
    need_go: bool,
    /// Client: OP_GO received.
    pub(crate) go: bool,
    /// Host: the peer last told OP_GO and when (one join at a time).
    go_out: Option<(u16, u64)>,
    /// Started by the second copy's auto-join.
    pub auto: bool,
    /// Content packs: the host's offer and transfers, or the joiner's download (packnet.rs).
    pub(crate) packs: crate::packnet::Side,
}

pub(crate) static NET: Mutex<Option<Net>> = Mutex::new(None);
/// True while a kmp session exists: the wrapper hooks route synthetic ids.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// True while this side runs a kmp client session (lock-free check for game-thread hooks).
pub(crate) static CLIENT: AtomicBool = AtomicBool::new(false);

pub(crate) fn session_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

/// Set when the game shuts the Steam API down (quit): no more Steam calls from here on.
static STEAM_DOWN: AtomicBool = AtomicBool::new(false);

pub(crate) fn steam_down() -> bool {
    STEAM_DOWN.load(Ordering::Acquire)
}
static LOBBY_ENTERED: AtomicBool = AtomicBool::new(false);
static NET_THREAD: AtomicBool = AtomicBool::new(false);

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

pub(crate) fn push_event(n: &mut Net, s: String) {
    info!("coop: {s}");
    n.events.push_back(format!("{} {s}", tick_ms()));
    while n.events.len() > 64 {
        n.events.pop_front();
    }
}

/// Our kmp identity. `None` until the build gate has hashed GameAssembly.dll: the hash is what keeps
/// two different game builds out of one session (the host refuses a different hash), so a session
/// never starts with a placeholder hash (zeros would match another unhashed peer on any build).
pub(crate) fn identity() -> Option<Identity> {
    let sha = crate::build_sha()?;
    let h = sha_bytes(&sha)?;
    // Exact build: the full version (crate version + this dll's build id); None until hashed.
    let version = crate::full_version()?;
    let name = crate::testmode::resolved().map(|p| p.name.clone()).unwrap_or_else(|| "kmp".into());
    // R7: the mods this game runs go in HELLO / WELCOME (kept for the logs and `mods`).
    Some(Identity::new(h, &version, &name).with_mods(crate::modnet::set_mine()))
}

fn sha_bytes(sha: &str) -> Option<[u8; 32]> {
    if sha.len() != 64 {
        return None;
    }
    let mut h = [0u8; 32];
    for (i, b) in h.iter_mut().enumerate() {
        *b = u8::from_str_radix(sha.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(h)
}

pub(crate) const NO_BUILD_HASH: &str = "game build not hashed yet (build gate pending or failed); retry in a moment";

/// Encodes one game packet for kmp-net: `[steam channel u8][bytes]`.
pub(crate) fn frame(channel: i32, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(data.len() + 1);
    v.push(channel.clamp(0, 255) as u8);
    v.extend_from_slice(data);
    v
}

fn net_thread() {
    if NET_THREAD.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new().name("kmp-net".into()).spawn(|| {
        // Ends once the game shuts Steam down: the session's transport would call into it.
        while !steam_down() {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let mut g = lock(&NET);
                if steam_down() {
                    return;
                }
                if let Some(n) = g.as_mut() {
                    pump(n);
                }
            }));
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        info!("coop: net thread stopped (Steam shut down)");
    });
}

/// Network thread: ticks the session, files incoming game packets. No il2cpp calls here.
fn pump(n: &mut Net) {
    pump_session(n);
    drain_mux_log(n);
}

fn pump_session(n: &mut Net) {
    let now = tick_ms();
    match &mut n.sess {
        Sess::Host(h) => {
            let evs = h.tick(now);
            for e in evs {
                match e {
                    HostEvent::PeerJoined { peer, name, mod_version, mods } => {
                        n.peers_seen.insert(peer, name.clone());
                        push_event(n, format!("peer {peer} joined ({name}, mod {mod_version})"));
                        // R7: logged and shown, never refused (the mismatch policy is open).
                        let line = crate::modnet::on_peer_joined(peer, &name, &mods);
                        push_event(n, line);
                        // Content packs: offer ours; the peer joins the game once they match.
                        let outs = match &mut n.packs {
                            crate::packnet::Side::Host(ps) => ps.joined(peer, now),
                            _ => vec![],
                        };
                        apply_packs_host(n, outs);
                    }
                    HostEvent::PeerLeft { peer, reason } => {
                        // The game-side teardown runs on the main thread (nplayer process_leaves);
                        // `accepted` is cleared there too, after the peer's last packets.
                        let slot = n.np.on_left(peer);
                        if slot.is_none() {
                            n.accepted.remove(&peer);
                        }
                        n.inbox.retain(|(from, _, _)| peer_of(*from) != Some(peer));
                        crate::modnet::on_peer_left(peer);
                        if let crate::packnet::Side::Host(ps) = &mut n.packs {
                            ps.left(peer);
                        }
                        push_event(n, format!("peer {peer} left (slot {slot:?}): {reason:?}"));
                    }
                    HostEvent::Message { from, kind, payload } if kind == kmp_net::kind::GAME && !payload.is_empty() => {
                        if payload[0] == crate::nplayer::CTRL_CH {
                            crate::nplayer::on_ctrl(n, from, &payload[1..]);
                            continue;
                        }
                        let ch = payload[0] as i32;
                        let data = payload[1..].to_vec();
                        if !n.accepted.contains(&from) {
                            if data == [STEAM_CONNECT] && !n.packs.host_ready(from) {
                                n.np.st.dropped_before_admit += 1;
                                push_event(n, format!("peer {from}: STEAM_CONNECT before its content packs matched, dropped"));
                                continue;
                            }
                            if data == [STEAM_CONNECT] {
                                // Steam would raise P2PSessionRequest_t here; the packet itself
                                // only opens the session. The first peer takes the game's
                                // vanilla accept path; later ones wait for admission (M4).
                                capture(false, fake_user(from), ch, &data, "session-request");
                                match n.np.on_connect(from, crate::config_max_players()) {
                                    Some(true) => {
                                        n.accepted.insert(from);
                                        n.pending_accept.push_back(from);
                                        push_event(n, format!("peer {from}: STEAM_CONNECT -> session request (slot 1)"));
                                    }
                                    Some(false) => {
                                        let s = n.np.slots.get(&from).copied().unwrap_or(0);
                                        push_event(n, format!("peer {from}: STEAM_CONNECT -> queued for admission as slot {s}"));
                                    }
                                    None => push_event(n, format!("peer {from}: STEAM_CONNECT ignored (already queued or no free slot)")),
                                }
                                continue;
                            }
                            n.np.st.dropped_before_admit += 1;
                            push_event(n, format!("peer {from}: {} bytes before admission, dropped", data.len()));
                            continue;
                        }
                        n.stats.pkts_in += 1;
                        n.stats.bytes_in += data.len() as u64;
                        capture(false, fake_user(from), ch, &data, "");
                        // M4: a client's own monarch traffic goes on to the other clients.
                        let relays = n.np.relay(from, &data);
                        if let Sess::Host(h) = &mut n.sess {
                            for (p, bytes) in relays {
                                if h.send(Target::One(p), kmp_net::kind::GAME, &frame(ch, &bytes)).is_ok() {
                                    capture(true, fake_user(p), ch, &bytes, "relay");
                                } else {
                                    n.stats.send_errors += 1;
                                }
                            }
                        }
                        n.inbox.push_back((fake_user(from), ch, data));
                    }
                    HostEvent::Message { from, kind, payload } if kind == kmp_net::kind::MOD_RELIABLE && is_packs_msg(&payload) => {
                        let body = kmp_net::wire::decode_mod_msg(&payload).map(|(_, b)| b.to_vec()).unwrap_or_default();
                        let outs = match &mut n.packs {
                            crate::packnet::Side::Host(ps) => ps.message(from, &body, now),
                            _ => vec![],
                        };
                        apply_packs_host(n, outs);
                    }
                    HostEvent::Message { from, kind, payload } if kind == kmp_net::kind::MOD_RELIABLE || kind == kmp_net::kind::MOD_STATE => crate::modnet::on_message(from, kind, &payload),
                    HostEvent::Message { from, kind, .. } => push_event(n, format!("peer {from}: unexpected kind {kind}")),
                    HostEvent::HandshakeRejected { conn, reason, name, detail } => {
                        if reason == kmp_net::RejectReason::ModsMismatch {
                            let line = crate::modnet::on_refused_joiner(&name, &detail);
                            push_event(n, format!("handshake rejected conn {conn}: {line}"));
                        } else {
                            push_event(n, format!("handshake rejected conn {conn} ({name}): {reason:?} {detail}"));
                        }
                    }
                    HostEvent::Violation { peer, violation } => {
                        n.stats.violations += 1;
                        push_event(n, format!("VIOLATION peer {peer}: {violation:?}"));
                    }
                }
            }
            let outs = match &mut n.packs {
                crate::packnet::Side::Host(ps) => ps.pump(now),
                _ => vec![],
            };
            apply_packs_host(n, outs);
        }
        Sess::Client(c) => {
            let evs = c.tick(now);
            for e in evs {
                match e {
                    ClientEvent::Welcomed { peer, session, max_peers, host_mods, .. } => {
                        n.welcomed = true;
                        n.my_peer = peer;
                        n.need_go = max_peers > 2;
                        push_event(n, format!("welcomed as peer {peer} (session {session:016x}, max {max_peers})"));
                        let line = crate::modnet::on_welcomed(&host_mods);
                        push_event(n, line);
                        if let crate::packnet::Side::Client(pc) = &mut n.packs {
                            pc.welcomed(now);
                        }
                    }
                    ClientEvent::Rejected(r) => {
                        push_event(n, format!("rejected: {r:?}"));
                        if r.reason == kmp_net::RejectReason::ModsMismatch {
                            let m = crate::modnet::on_refused_by_host(&r.detail);
                            push_event(n, format!("refused by the host for its mods: {m}"));
                        }
                    }
                    ClientEvent::PeerJoined(p) => push_event(n, format!("peer joined: {p:?}")),
                    ClientEvent::PeerLeft(p) => push_event(n, format!("peer left: {p}")),
                    ClientEvent::Message { origin, kind, payload } if kind == kmp_net::kind::GAME && !payload.is_empty() => {
                        if payload[0] == crate::nplayer::CTRL_CH {
                            crate::nplayer::on_ctrl(n, origin, &payload[1..]);
                            continue;
                        }
                        let ch = payload[0] as i32;
                        let data = payload[1..].to_vec();
                        // Clients only ever talk to the host (star); origin 1 = the host.
                        let from = fake_user(if origin == 0 { kmp_net::HOST_PEER } else { origin });
                        n.stats.pkts_in += 1;
                        n.stats.bytes_in += data.len() as u64;
                        capture(false, from, ch, &data, "");
                        n.inbox.push_back((from, ch, data));
                    }
                    ClientEvent::Message { kind, payload, .. } if kind == kmp_net::kind::MOD_RELIABLE && is_packs_msg(&payload) => {
                        let body = kmp_net::wire::decode_mod_msg(&payload).map(|(_, b)| b.to_vec()).unwrap_or_default();
                        let outs = match &mut n.packs {
                            crate::packnet::Side::Client(pc) => pc.message(&body, now),
                            _ => vec![],
                        };
                        send_packs_client(n, outs);
                    }
                    ClientEvent::Message { origin, kind, payload } if kind == kmp_net::kind::MOD_RELIABLE || kind == kmp_net::kind::MOD_STATE => crate::modnet::on_message(origin, kind, &payload),
                    ClientEvent::Message { kind, .. } => push_event(n, format!("unexpected kind {kind}")),
                    ClientEvent::Violation(v) => {
                        n.stats.violations += 1;
                        push_event(n, format!("VIOLATION {v:?}"));
                    }
                    ClientEvent::Disconnected(r) => push_event(n, format!("disconnected: {r:?}")),
                }
            }
            let overdue = match &mut n.packs {
                crate::packnet::Side::Client(pc) => pc.offer_overdue(now).then(|| pc.fail.clone().unwrap_or_default()),
                _ => None,
            };
            if let Some(why) = overdue {
                warn!("packnet: {why}; leaving the session");
                push_event(n, format!("content pack sync: {why}: session closed"));
                if let Sess::Client(c) = &mut n.sess {
                    c.close();
                }
            }
        }
    }
}

fn is_packs_msg(payload: &[u8]) -> bool {
    kmp_net::wire::decode_mod_msg(payload).is_ok_and(|(id, _)| id == crate::packnet::CHANNEL)
}

/// Host, network thread: carries out what the pack sync asks (sends, refusals, logs).
fn apply_packs_host(n: &mut Net, outs: Vec<crate::packnet::HostOut>) {
    use crate::packnet::HostOut;
    for o in outs {
        match o {
            HostOut::Send(peer, body) => {
                let payload = kmp_net::wire::encode_mod_msg(crate::packnet::CHANNEL, &body);
                if let Sess::Host(h) = &mut n.sess {
                    if h.send(Target::One(peer), kmp_net::kind::MOD_RELIABLE, &payload).is_err() {
                        n.stats.send_errors += 1;
                    }
                }
            }
            HostOut::Kick(peer, diff, why) => {
                let detail = diff.encode();
                let name = n.peers_seen.get(&peer).cloned().unwrap_or_default();
                let line = crate::modnet::on_refused_joiner(&name, &detail);
                push_event(n, format!("peer {peer}: {line}: {why}"));
                if let Sess::Host(h) = &mut n.sess {
                    let _ = h.kick(peer, kmp_net::RejectReason::ModsMismatch, &detail);
                }
            }
            HostOut::Ready(peer, line) => push_event(n, format!("peer {peer}: {line}")),
        }
    }
}

/// Client: sends pack-sync bodies to the host.
pub(crate) fn send_packs_client(n: &mut Net, outs: Vec<Vec<u8>>) {
    for body in outs {
        let payload = kmp_net::wire::encode_mod_msg(crate::packnet::CHANNEL, &body);
        if let Sess::Client(c) = &mut n.sess {
            if c.send(kmp_net::kind::MOD_RELIABLE, &payload).is_err() {
                n.stats.send_errors += 1;
            }
        }
    }
}

/// Network thread, after each session tick: the transport wrapper's log lines (local copies,
/// forwarding) go to kmp.log and the `net` events.
fn drain_mux_log(n: &mut Net) {
    let lines = match &mut n.sess {
        Sess::Host(h) => h.transport_mut().take_log(),
        Sess::Client(c) => c.transport_mut().take_log(),
    };
    for l in lines {
        push_event(n, l);
    }
}

/// Client, once caught up (the host speaks our protocol and our own join is done, so the
/// second copy's join does not queue behind ours past the game's 20 s connect timeout): listen on
/// 127.0.0.1:`fwd_port` and forward a second local copy's traffic to the host as a sub-peer.
fn open_forwarding(n: &mut Net) {
    if n.fwd_opened || n.fwd_port == 0 {
        return;
    }
    n.fwd_opened = true;
    let port = n.fwd_port;
    let Sess::Client(c) = &mut n.sess else { return };
    match UdpTransport::bind(port, UdpConfig { accept_incoming: true, ..Default::default() }) {
        Ok(u) => {
            let desc = u.local_addr().map(|a| a.to_string()).unwrap_or_else(|_| format!("127.0.0.1:{port}"));
            c.transport_mut().attach_local(u, &desc);
            c.transport_mut().set_forwarding(true);
        }
        Err(e) => push_event(n, format!("local copy: cannot listen on 127.0.0.1:{port} ({e}); no second copy can join through this one")),
    }
}

/// Host: listen for a second copy on this PC at 127.0.0.1:`port` next to the primary link.
pub(crate) fn attach_local_host(t: &mut AnyTransport, port: u16) {
    if port == 0 {
        return;
    }
    match UdpTransport::bind(port, UdpConfig { accept_incoming: true, ..Default::default() }) {
        Ok(u) => {
            let desc = u.local_addr().map(|a| a.to_string()).unwrap_or_else(|_| format!("127.0.0.1:{port}"));
            t.attach_local(u, &desc);
        }
        Err(e) => warn!("local copy: cannot listen on 127.0.0.1:{port} ({e}); a second copy on this PC cannot join"),
    }
}

/// Sends one game packet to the synthetic peer `to`. Called from the SendP2PPacket hook.
fn net_send(to: u64, channel: i32, data: &[u8]) -> bool {
    let mut g = lock(&NET);
    let Some(n) = g.as_mut() else { return false };
    let payload = frame(channel, data);
    let r = match (&mut n.sess, peer_of(to)) {
        (Sess::Host(h), Some(p)) => h.send(Target::One(p), kmp_net::kind::GAME, &payload).map(|_| ()),
        (Sess::Client(c), Some(_)) => c.send(kmp_net::kind::GAME, &payload),
        _ => return false,
    };
    match r {
        Ok(()) => {
            n.stats.pkts_out += 1;
            n.stats.bytes_out += data.len() as u64;
            drop(g);
            capture(true, to, channel, data, "");
            true
        }
        Err(e) => {
            n.stats.send_errors += 1;
            push_event(n, format!("send to {to:x} failed: {e:?}"));
            false
        }
    }
}

// ------------------------------------------------------------------ capture

struct Cap {
    tsv: std::fs::File,
    bin: std::fs::File,
    t0: u64,
}
static CAP: Mutex<Option<Cap>> = Mutex::new(None);
static CAP_LINES: AtomicU64 = AtomicU64::new(0);
const CAP_HEX_MAX: usize = 1024;

fn cap_open() {
    let mut g = lock(&CAP);
    if g.is_some() {
        return;
    }
    let dir = crate::log::home_dir();
    let tsv = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("capture.tsv"));
    let bin = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("capture.bin"));
    if let (Ok(mut tsv), Ok(bin)) = (tsv, bin) {
        let _ = writeln!(tsv, "# t_ms\tkind\tdir\tpeer\tch\tlen\tmsgs\tfirst_code\tnote\thex(first {CAP_HEX_MAX} bytes)");
        *g = Some(Cap { tsv, bin, t0: tick_ms() });
        info!("coop: capture -> {}", dir.join("capture.tsv").display());
    }
}

fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().min(CAP_HEX_MAX) * 2);
    for x in b.iter().take(CAP_HEX_MAX) {
        s.push_str(&format!("{x:02x}"));
    }
    s
}

/// Logs one whole packet. Game packets are `[i16 count][u8 code][payload]...`.
pub(crate) fn capture(out: bool, peer: u64, ch: i32, data: &[u8], note: &str) {
    let mut g = lock(&CAP);
    let Some(c) = g.as_mut() else { return };
    let t = tick_ms() - c.t0;
    let (count, first) = if data.len() >= 3 { (i16::from_le_bytes([data[0], data[1]]) as i64, data[2] as i64) } else { (-1, data.first().map(|b| *b as i64).unwrap_or(-1)) };
    let _ = writeln!(
        c.tsv,
        "{t}\tpkt\t{}\t{}\t{ch}\t{}\t{count}\t{first}\t{note}\t{}",
        if out { "out" } else { "in" },
        peer_of(peer).map(|p| p.to_string()).unwrap_or_else(|| format!("{peer:x}")),
        data.len(),
        hex(data)
    );
    let mut rec = Vec::with_capacity(data.len() + 24);
    rec.extend_from_slice(&t.to_le_bytes());
    rec.push(out as u8);
    rec.extend_from_slice(&peer.to_le_bytes());
    rec.push(ch.clamp(0, 255) as u8);
    rec.extend_from_slice(&(data.len() as u32).to_le_bytes());
    rec.extend_from_slice(data);
    let _ = c.bin.write_all(&rec);
    CAP_LINES.fetch_add(1, Ordering::Relaxed);
}

fn capture_msg(code: u8, len: i64, flushed: bool, target: u64) {
    let mut g = lock(&CAP);
    let Some(c) = g.as_mut() else { return };
    let t = tick_ms() - c.t0;
    let _ = writeln!(
        c.tsv,
        "{t}\tmsg\tout\t{}\t-\t{len}\t-\t{code}\t{}\t",
        peer_of(target).map(|p| p.to_string()).unwrap_or_else(|| format!("{target:x}")),
        if flushed { "batch-flushed" } else { "" }
    );
    CAP_LINES.fetch_add(1, Ordering::Relaxed);
}

// ------------------------------------------------------------------ wrapper hooks

macro_rules! tramp {
    ($slot:ident, $ty:ty) => {
        std::mem::transmute::<usize, $ty>($slot.load(Ordering::Acquire))
    };
}

static T_SEND: AtomicUsize = AtomicUsize::new(0);
static T_AVAIL: AtomicUsize = AtomicUsize::new(0);
static T_READ: AtomicUsize = AtomicUsize::new(0);
static T_STATE: AtomicUsize = AtomicUsize::new(0);
static T_ACCEPT: AtomicUsize = AtomicUsize::new(0);
static T_CLOSE: AtomicUsize = AtomicUsize::new(0);
static T_OWNER: AtomicUsize = AtomicUsize::new(0);
static T_NUMMEM: AtomicUsize = AtomicUsize::new(0);
static T_MEMBYIDX: AtomicUsize = AtomicUsize::new(0);
static T_LEAVE: AtomicUsize = AtomicUsize::new(0);
static T_CSEND: AtomicUsize = AtomicUsize::new(0);

type SendFn = unsafe extern "C-unwind" fn(u64, Ptr, u32, i32, i32, *const c_void) -> bool;
type AvailFn = unsafe extern "C-unwind" fn(*mut u32, i32, *const c_void) -> bool;
type ReadFn = unsafe extern "C-unwind" fn(Ptr, u32, *mut u32, *mut u64, i32, *const c_void) -> bool;
type StateFn = unsafe extern "C-unwind" fn(u64, *mut u8, *const c_void) -> bool;
type IdBoolFn = unsafe extern "C-unwind" fn(u64, *const c_void) -> bool;
type OwnerFn = unsafe extern "C-unwind" fn(u64, *const c_void) -> u64;
type NumMemFn = unsafe extern "C-unwind" fn(u64, *const c_void) -> i32;
type MemByIdxFn = unsafe extern "C-unwind" fn(u64, i32, *const c_void) -> u64;
type LeaveFn = unsafe extern "C-unwind" fn(u64, *const c_void);
type ConnSendFn = unsafe extern "C-unwind" fn(Ptr, u8, Ptr, bool, *const c_void);

static THREAD_LOGGED: AtomicBool = AtomicBool::new(false);
pub static HOOK_HITS: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];
const HIT_NAMES: [&str; 11] =
    ["SendP2PPacket", "IsP2PPacketAvailable", "ReadP2PPacket", "GetP2PSessionState", "AcceptP2PSessionWithUser", "CloseP2PSessionWithUser", "GetLobbyOwner", "GetNumLobbyMembers", "GetLobbyMemberByIndex", "LeaveLobby", "SteamNetworkConnection.Send"];

fn hit(i: usize) {
    HOOK_HITS[i].fetch_add(1, Ordering::Relaxed);
    if ACTIVE.load(Ordering::Relaxed) && !THREAD_LOGGED.swap(true, Ordering::AcqRel) {
        info!("coop: first routed wrapper call {} on thread {}", HIT_NAMES[i], unsafe { GetCurrentThreadId() });
    }
}

/// Il2CppArray<byte>: data at +0x20, max_length at +0x18.
unsafe fn byte_array(arr: Ptr) -> Option<(*mut u8, usize)> {
    if arr.is_null() {
        return None;
    }
    let len = read_usize(arr as usize + 0x18)?;
    Some(((arr as usize + 0x20) as *mut u8, len))
}

// Every hook body runs inside catch_unwind and returns `Some(value)` when it served the call
// itself; `None` (or a caught panic) falls through to the real wrapper, outside the catch.

unsafe extern "C-unwind" fn h_send(id: u64, data: Ptr, len: u32, ty: i32, ch: i32, mi: *const c_void) -> bool {
    let r = catch_unwind(AssertUnwindSafe(|| {
        hit(0);
        if !(ACTIVE.load(Ordering::Acquire) && is_fake(id)) {
            return None;
        }
        let Some((p, cap)) = byte_array(data) else { return Some(false) };
        let n = (len as usize).min(cap);
        let bytes = std::slice::from_raw_parts(p, n);
        if ty != 2 {
            // Every vanilla send is k_EP2PSendReliable (2); note anything else.
            info!("coop: SendP2PPacket send type {ty} on channel {ch} (carried reliable)");
        }
        // Host (M4): split the batch per recipient by the per-message records.
        if let Some(r) = crate::nplayer::route_send(ch, bytes) {
            return Some(r);
        }
        Some(net_send(id, ch, bytes))
    }));
    match r {
        Ok(Some(v)) => v,
        Ok(None) => tramp!(T_SEND, SendFn)(id, data, len, ty, ch, mi),
        // A synthetic id must never reach Steam; report the send as failed.
        Err(_) if is_fake(id) => false,
        Err(_) => tramp!(T_SEND, SendFn)(id, data, len, ty, ch, mi),
    }
}

unsafe extern "C-unwind" fn h_avail(size: *mut u32, ch: i32, mi: *const c_void) -> bool {
    let r = catch_unwind(AssertUnwindSafe(|| {
        hit(1);
        if !ACTIVE.load(Ordering::Acquire) {
            return None;
        }
        let g = lock(&NET);
        let Some(n) = g.as_ref() else { return Some(false) };
        Some(match n.inbox.iter().find(|(_, c, _)| *c == ch) {
            Some((_, _, d)) => {
                if !size.is_null() {
                    *size = d.len() as u32;
                }
                true
            }
            None => false,
        })
    }));
    match r {
        Ok(Some(v)) => v,
        Ok(None) => tramp!(T_AVAIL, AvailFn)(size, ch, mi),
        Err(_) => false,
    }
}

unsafe extern "C-unwind" fn h_read(dest: Ptr, cap: u32, size: *mut u32, remote: *mut u64, ch: i32, mi: *const c_void) -> bool {
    let r = catch_unwind(AssertUnwindSafe(|| {
        hit(2);
        if !ACTIVE.load(Ordering::Acquire) {
            return None;
        }
        let mut g = lock(&NET);
        let Some(n) = g.as_mut() else { return Some(false) };
        let Some(i) = n.inbox.iter().position(|(_, c, _)| *c == ch) else { return Some(false) };
        let (mut from, _, d) = n.inbox.remove(i).unwrap();
        // Host (M4): the game's one connection targets the first peer's id and drops packets from
        // any other sender, so every peer is reported as that id; Receive picks the real peer up.
        if let (Sess::Host(_), Some(first)) = (&n.sess, n.np.first) {
            crate::nplayer::LAST_READ_PEER.store(peer_of(from).unwrap_or(first), Ordering::Release);
            from = fake_user(first);
        }
        let Some((p, arr_len)) = byte_array(dest) else { return Some(false) };
        let room = (cap as usize).min(arr_len);
        if d.len() > room {
            n.stats.oversize_reads += 1;
            push_event(n, format!("packet of {} bytes does not fit the {room}-byte read buffer; dropped", d.len()));
            return Some(false);
        }
        std::ptr::copy_nonoverlapping(d.as_ptr(), p, d.len());
        if !size.is_null() {
            *size = d.len() as u32;
        }
        if !remote.is_null() {
            *remote = from;
        }
        Some(true)
    }));
    match r {
        Ok(Some(v)) => v,
        Ok(None) => tramp!(T_READ, ReadFn)(dest, cap, size, remote, ch, mi),
        Err(_) => false,
    }
}

unsafe extern "C-unwind" fn h_state(id: u64, out: *mut u8, mi: *const c_void) -> bool {
    let r = catch_unwind(AssertUnwindSafe(|| {
        hit(3);
        if !(ACTIVE.load(Ordering::Acquire) && is_fake(id)) {
            return None;
        }
        if !out.is_null() {
            // P2PSessionState_t: m_bConnectionActive (byte 0) = 1, everything else 0.
            std::ptr::write_bytes(out, 0, 20);
            *out = 1;
        }
        Some(true)
    }));
    match r {
        Ok(Some(v)) => v,
        Err(_) if is_fake(id) => false,
        _ => tramp!(T_STATE, StateFn)(id, out, mi),
    }
}

unsafe extern "C-unwind" fn h_accept(id: u64, mi: *const c_void) -> bool {
    let r = catch_unwind(|| {
        hit(4);
        (ACTIVE.load(Ordering::Acquire) && is_fake(id)).then_some(true)
    });
    match r {
        Ok(Some(v)) => v,
        _ if is_fake(id) => true,
        _ => tramp!(T_ACCEPT, IdBoolFn)(id, mi),
    }
}

unsafe extern "C-unwind" fn h_close(id: u64, mi: *const c_void) -> bool {
    let _ = catch_unwind(|| {
        hit(5);
        if is_fake(id) {
            info!("coop: CloseP2PSessionWithUser({id:x}) (synthetic, not sent to Steam)");
        }
    });
    if is_fake(id) {
        return true;
    }
    tramp!(T_CLOSE, IdBoolFn)(id, mi)
}

unsafe extern "C-unwind" fn h_owner(lobby: u64, mi: *const c_void) -> u64 {
    let _ = catch_unwind(|| hit(6));
    if lobby == FAKE_LOBBY {
        return fake_user(kmp_net::HOST_PEER);
    }
    tramp!(T_OWNER, OwnerFn)(lobby, mi)
}

unsafe extern "C-unwind" fn h_num_members(lobby: u64, mi: *const c_void) -> i32 {
    if lobby == FAKE_LOBBY {
        return catch_unwind(|| {
            hit(7);
            1 + lobby_peers().len() as i32
        })
        .unwrap_or(1);
    }
    let _ = catch_unwind(|| hit(7));
    tramp!(T_NUMMEM, NumMemFn)(lobby, mi)
}

unsafe extern "C-unwind" fn h_member(lobby: u64, i: i32, mi: *const c_void) -> u64 {
    if lobby == FAKE_LOBBY {
        return catch_unwind(|| {
            hit(8);
            if i <= 0 {
                fake_user(kmp_net::HOST_PEER)
            } else {
                lobby_peers().get(i as usize - 1).map(|p| fake_user(*p)).unwrap_or(0)
            }
        })
        .unwrap_or(0);
    }
    let _ = catch_unwind(|| hit(8));
    tramp!(T_MEMBYIDX, MemByIdxFn)(lobby, i, mi)
}

unsafe extern "C-unwind" fn h_leave(lobby: u64, mi: *const c_void) {
    let _ = catch_unwind(|| {
        hit(9);
        if lobby == FAKE_LOBBY {
            info!("coop: LeaveLobby(synthetic lobby) (not sent to Steam)");
            // M7: leave the real Steam lobby behind it, end our session.
            crate::steam_session::on_fake_lobby_left();
            local_client_left_lobby();
        }
    });
    if lobby == FAKE_LOBBY {
        return;
    }
    tramp!(T_LEAVE, LeaveFn)(lobby, mi)
}

/// The game left the synthetic lobby (quit to menu) while in a kmp client session that the Steam
/// flow does not own (ctl `join`, the second copy's auto-join): close it 3 s later, like `leave`.
fn local_client_left_lobby() {
    let local_client = lock(&NET).as_ref().map(|n| matches!(n.sess, Sess::Client(_))).unwrap_or(false);
    if local_client && !crate::steam_session::joined_through_steam() {
        crate::nplayer::arm_leave_close(3000);
        auto_pause_after_leave();
    }
}

/// Host-side lobby members (joined kmp peers).
fn lobby_peers() -> Vec<u16> {
    let g = lock(&NET);
    match g.as_ref().map(|n| &n.sess) {
        Some(Sess::Host(h)) => h.peers().iter().map(|p| p.peer).collect(),
        _ => vec![],
    }
}

// SteamNetworkConnection.Send(byte code, MessageBase msg, bool checkQueue): per-message capture.
static OFF_NUM: AtomicUsize = AtomicUsize::new(0);
static OFF_SIZE: AtomicUsize = AtomicUsize::new(0);
static OFF_TARGET: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C-unwind" fn h_conn_send(this: Ptr, code: u8, msg: Ptr, check: bool, mi: *const c_void) {
    let (on, os, ot) = (OFF_NUM.load(Ordering::Relaxed), OFF_SIZE.load(Ordering::Relaxed), OFF_TARGET.load(Ordering::Relaxed));
    let ok = !this.is_null() && on != 0 && os != 0 && ACTIVE.load(Ordering::Relaxed);
    let before = catch_unwind(|| {
        hit(10);
        if ok {
            (*((this as usize + on) as *const i16), *((this as usize + os) as *const i32))
        } else {
            (0, 0)
        }
    })
    .unwrap_or((0, 0));
    // M4 host: record each message's span and scope so the flush can be split per recipient.
    let route = ok && crate::nplayer::ROUTING.load(Ordering::Acquire);
    if route {
        let _ = catch_unwind(|| crate::nplayer::conn_send_begin(code));
    }
    // If the real Send throws, the end below never runs: the guard drops the half record so a
    // later flush does not take this message for its tail.
    struct SendGuard(bool);
    impl Drop for SendGuard {
        fn drop(&mut self) {
            if self.0 {
                let _ = catch_unwind(crate::nplayer::conn_send_abort);
            }
        }
    }
    let guard = SendGuard(route);
    tramp!(T_CSEND, ConnSendFn)(this, code, msg, check, mi);
    if ok {
        let _ = catch_unwind(|| {
            let (n1, s1) = (*((this as usize + on) as *const i16), *((this as usize + os) as *const i32));
            if route {
                crate::nplayer::conn_send_end(code, before, (n1, s1));
            }
            let target = if ot != 0 { *((this as usize + ot) as *const u64) } else { 0 };
            if n1 == before.0 + 1 && s1 > before.1 {
                capture_msg(code, (s1 - before.1) as i64, false, target);
            } else {
                // The batch was flushed inside Send (full buffer): the message starts a new group.
                capture_msg(code, (s1 - 2) as i64, true, target);
            }
        });
    }
    // conn_send_end took the record; the guard finds nothing left.
    drop(guard);
}

struct HookSpec {
    image: &'static str,
    ns: &'static str,
    class: &'static str,
    method: &'static str,
    argc: i32,
    hook: usize,
    slot: &'static AtomicUsize,
}

static INSTALLED: AtomicBool = AtomicBool::new(false);
static INSTALL_REPORT: OnceLock<Vec<String>> = OnceLock::new();

/// Installs the seam hooks (post_init, before game code runs). Pass-through until `host`/`join`.
pub unsafe fn install(rt: &Runtime) -> Result<usize, String> {
    let s = |class, method, argc, hook: usize, slot| HookSpec { image: STEAMWORKS, ns: "Steamworks", class, method, argc, hook, slot };
    let specs = [
        s("SteamNetworking", "SendP2PPacket", 5, h_send as *const () as usize, &T_SEND),
        s("SteamNetworking", "IsP2PPacketAvailable", 2, h_avail as *const () as usize, &T_AVAIL),
        s("SteamNetworking", "ReadP2PPacket", 5, h_read as *const () as usize, &T_READ),
        s("SteamNetworking", "GetP2PSessionState", 2, h_state as *const () as usize, &T_STATE),
        s("SteamNetworking", "AcceptP2PSessionWithUser", 1, h_accept as *const () as usize, &T_ACCEPT),
        s("SteamNetworking", "CloseP2PSessionWithUser", 1, h_close as *const () as usize, &T_CLOSE),
        s("SteamMatchmaking", "GetLobbyOwner", 1, h_owner as *const () as usize, &T_OWNER),
        s("SteamMatchmaking", "GetNumLobbyMembers", 1, h_num_members as *const () as usize, &T_NUMMEM),
        s("SteamMatchmaking", "GetLobbyMemberByIndex", 2, h_member as *const () as usize, &T_MEMBYIDX),
        s("SteamMatchmaking", "LeaveLobby", 1, h_leave as *const () as usize, &T_LEAVE),
        HookSpec { image: ACS, ns: "", class: "SteamNetworkConnection", method: "Send", argc: 3, hook: h_conn_send as *const () as usize, slot: &T_CSEND },
    ];
    let mut report = Vec::new();
    let mut n = 0;
    for sp in specs.iter() {
        let ptr = rt
            .class(sp.image, sp.ns, sp.class)
            .and_then(|k| rt.method(k, sp.method, sp.argc))
            .and_then(|m| rt.method_pointer(m))
            .filter(|p| rt.in_module(*p))
            .ok_or_else(|| format!("{}.{}/{} not found", sp.class, sp.method, sp.argc))?;
        let h = crate::detour::hook(ptr, crate::mods::MULTIPLAYER, sp.hook, sp.slot).map_err(|e| format!("cannot hook {}.{}: {e}", sp.class, sp.method))?;
        let line = format!("{}.{} at GameAssembly+0x{:X} (stole {})", sp.class, sp.method, ptr - rt.base, h.stolen);
        info!("coop: hooked {line}");
        report.push(line);
        n += 1;
    }
    if let Some(k) = rt.class(ACS, "", "SteamNetworkConnection") {
        for (name, slot) in [("_numMessages", &OFF_NUM), ("_messageGroupSize", &OFF_SIZE), ("_targetID", &OFF_TARGET)] {
            if let Some(f) = rt.field(k, name) {
                slot.store((rt.api.il2cpp_field_get_offset)(f), Ordering::Relaxed);
            }
        }
    }
    // Quit: retire the session before the game shuts Steam down. Optional: a miss only loses
    // the clean shutdown, so it never fails the seam.
    report.push(install_shutdown_hook(rt));
    // M4: N-player host hooks (dispatch context, join scope, id remap, flag getters).
    report.extend(crate::nplayer::install(rt));
    report.extend(crate::joinable::install(rt));
    // M6 rules + difficulty and the loading-screen riders are their own mods now (coop-rules,
    // riders; mods.rs), loaded right after this one.
    // M7: the player-facing Steam lobby flow + vanilla isolation.
    report.extend(crate::steam_session::install(rt));
    let _ = INSTALL_REPORT.set(report);
    INSTALLED.store(true, Ordering::Release);
    Ok(n)
}

// ------------------------------------------------------------------ the multiplayer mod

/// `multiplayer` (ECOSYSTEM R4): the transport seam, N-player routing and the Steam lobby flow
/// (coop.rs, nplayer.rs, steam_session.rs). Installed only on a build whose contract fully
/// resolved, and with `coop_hooks` (always for an isolated launch); it registers itself as the
/// players service's count source.
pub struct MultiplayerMod;

impl crate::mods::Mod for MultiplayerMod {
    fn id(&self) -> &'static str {
        crate::mods::MULTIPLAYER
    }
    unsafe fn on_load(&self, cx: &crate::mods::LoadCx) -> Result<crate::mods::Loaded, String> {
        use crate::mods::Loaded;
        let want = cx.test || cx.cfg.coop_hooks;
        if cx.mp && want {
            match install(cx.rt) {
                Ok(n) => {
                    info!("coop seam: {n} hooks installed (pass-through until host/join)");
                    crate::players::players().set_source(crate::players::Source { owner: crate::mods::MULTIPLAYER, count: players_count, list: players_list, seen: crate::nplayer::seen_monarchs });
                    Ok(Loaded::On)
                }
                Err(e) => {
                    error!("coop seam: install failed: {e}; host/join disabled");
                    Err(e)
                }
            }
        } else if cx.layout_ok && want {
            error!("coop seam: not installed, required contract entries missing: {:?}", cx.missing_required);
            Ok(Loaded::Off(format!("required contract entries missing: {:?}", cx.missing_required)))
        } else if !cx.cfg.coop_hooks && !cx.test {
            info!("coop seam: off (coop_hooks = false in kmp.toml); the game runs vanilla");
            Ok(Loaded::Off("coop_hooks = false in kmp.toml".into()))
        } else {
            Ok(Loaded::Off("MethodInfo layout check failed".into()))
        }
    }
    unsafe fn on_tick(&self, rt: &Runtime) {
        tick(rt);
    }
    fn register_commands(&self) {
        register_commands();
        crate::nplayer::register_commands();
    }
}

/// Players service count: a host with caught-up clients counts 1 + caught; anything else 1
/// (clients and solo: the wave factor is the host's).
fn players_count() -> usize {
    let g = lock(&NET);
    match g.as_ref() {
        Some(n) if matches!(n.sess, Sess::Host(_)) && !n.np.caught.is_empty() => 1 + n.np.caught.len(),
        _ => 1,
    }
}

/// Players service list: slot 0 (this game's player one), then each caught-up client's slot
/// with its monarch (P2 for slot 1, the extra monarch for slot 2+).
unsafe fn players_list(rt: &Runtime) -> Vec<crate::players::PlayerSlot> {
    use crate::players::PlayerSlot;
    let mut slots: Vec<u8> = match lock(&NET).as_ref() {
        Some(n) if matches!(n.sess, Sess::Host(_)) => n.np.caught.iter().filter_map(|p| n.np.slots.get(p).copied()).collect(),
        _ => Vec::new(),
    };
    slots.sort_unstable();
    let pks = crate::nplayer::pk_list();
    let mut v = vec![PlayerSlot { slot: 0, monarch: player(rt, false).map(|p| p as usize) }];
    for s in slots {
        let m = if s == 1 { player(rt, true) } else { pks.iter().find(|x| x.0 == s).map(|x| x.1) };
        v.push(PlayerSlot { slot: s, monarch: m.map(|p| p as usize) });
    }
    v
}

// ------------------------------------------------------------------ quit: Steam shutdown

static T_SHUTDOWN: AtomicUsize = AtomicUsize::new(0);
type ShutdownFn = unsafe extern "C-unwind" fn(*const c_void);

unsafe fn install_shutdown_hook(rt: &Runtime) -> String {
    let ptr = rt
        .class(STEAMWORKS, "Steamworks", "SteamAPI")
        .and_then(|k| rt.method(k, "Shutdown", 0))
        .and_then(|m| rt.method_pointer(m))
        .filter(|p| rt.in_module(*p));
    let Some(ptr) = ptr else {
        error!("coop: SteamAPI.Shutdown not found; a quit mid-session may crash on exit");
        return "SteamAPI.Shutdown: not found".into();
    };
    match crate::detour::hook(ptr, crate::mods::MULTIPLAYER, h_steam_shutdown as *const () as usize, &T_SHUTDOWN) {
        Ok(h) => {
            let line = format!("SteamAPI.Shutdown at GameAssembly+0x{:X} (stole {})", ptr - rt.base, h.stolen);
            info!("coop: hooked {line}");
            line
        }
        Err(e) => {
            error!("coop: cannot hook SteamAPI.Shutdown: {e}; a quit mid-session may crash on exit");
            format!("SteamAPI.Shutdown: {e}")
        }
    }
}

/// `Steamworks.SteamAPI.Shutdown()` (SteamManager.OnDestroy on quit). Ends the kmp session and
/// the net thread while Steam still works; after the real Shutdown the transport's cached Steam
/// pointers are dead (live: the client's net thread faulted into Steam's unloaded crash handler).
unsafe extern "C-unwind" fn h_steam_shutdown(mi: *const c_void) {
    if !STEAM_DOWN.swap(true, Ordering::AcqRel) {
        let _ = catch_unwind(crate::sidecar::flush_before_quit);
        let _ = catch_unwind(AssertUnwindSafe(retire_for_shutdown));
    }
    tramp!(T_SHUTDOWN, ShutdownFn)(mi)
}

fn retire_for_shutdown() {
    // The net thread checks STEAM_DOWN after taking NET, so once we hold it no pump runs.
    // Bounded: never hang the game's quit on a stuck thread.
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
    let net = loop {
        match NET.try_lock() {
            Ok(mut g) => break Some(g.take()),
            Err(std::sync::TryLockError::Poisoned(p)) => break Some(p.into_inner().take()),
            Err(std::sync::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    };
    match net {
        Some(Some(mut n)) => {
            // Steam still works here: tell the peers we are gone.
            match &mut n.sess {
                Sess::Client(c) => c.close(),
                Sess::Host(h) => h.shutdown(),
            }
            drop(n);
            info!("coop: Steam shutting down: kmp session closed");
        }
        Some(None) => {}
        None => warn!("coop: Steam shutting down: net thread still busy after 500 ms; session left as is"),
    }
    kmp_net::steam::mark_steam_dead();
    session_closed();
    crate::steam_session::on_steam_shutdown();
}

// ------------------------------------------------------------------ game access helpers (main thread)

pub(crate) unsafe fn singleton(rt: &Runtime, class: &str) -> Option<Ptr> {
    let k = rt.class(ACS, "", class)?;
    if let Some(m) = rt.method(k, "get_Inst", 0) {
        if let Ok(p) = rt.invoke(m, std::ptr::null_mut(), &mut []) {
            if !p.is_null() {
                return Some(p);
            }
        }
    }
    let parent = (rt.api.il2cpp_class_get_parent)(k);
    if parent.is_null() {
        return None;
    }
    rt.get_static_field::<Ptr>(parent, "_Inst").filter(|p| !p.is_null())
}

pub(crate) unsafe fn static_obj(rt: &Runtime, class: &str, getter: &str) -> Option<Ptr> {
    rt.call_static(ACS, "", class, getter, &mut []).ok().filter(|p| !p.is_null())
}

pub(crate) unsafe fn field_addr(rt: &Runtime, obj: Ptr, name: &str) -> Option<usize> {
    if obj.is_null() {
        return None;
    }
    let k = (rt.api.il2cpp_object_get_class)(obj);
    let mut kk = k;
    // Walk up for inherited fields.
    while !kk.is_null() {
        if let Some(f) = rt.field(kk, name) {
            return Some(obj as usize + (rt.api.il2cpp_field_get_offset)(f));
        }
        kk = (rt.api.il2cpp_class_get_parent)(kk);
    }
    None
}

pub(crate) unsafe fn set_bool(rt: &Runtime, obj: Ptr, name: &str, v: bool) -> bool {
    match field_addr(rt, obj, name) {
        Some(a) => {
            *(a as *mut u8) = v as u8;
            true
        }
        None => false,
    }
}

pub(crate) unsafe fn get_bool(rt: &Runtime, obj: Ptr, name: &str) -> Option<bool> {
    field_addr(rt, obj, name).map(|a| *(a as *const u8) != 0)
}

pub(crate) unsafe fn invoke_inst(rt: &Runtime, obj: Ptr, method: &str, args: &mut [*mut c_void]) -> Result<Ptr, String> {
    if obj.is_null() {
        return Err(format!("{method}: null object"));
    }
    let mut k = (rt.api.il2cpp_object_get_class)(obj);
    while !k.is_null() {
        if let Some(m) = rt.method(k, method, args.len() as i32) {
            return rt.invoke(m, obj, args);
        }
        k = (rt.api.il2cpp_class_get_parent)(k);
    }
    Err(format!("{method}/{} not found on {}", args.len(), rt.class_name_of(obj)))
}

pub(crate) unsafe fn router(rt: &Runtime) -> Option<Ptr> {
    static_obj(rt, "NetworkBigBoss", "get_UNetRouter")
}

unsafe fn platform(rt: &Runtime) -> Option<Ptr> {
    let k = rt.class(ACS, "", "SteamPlatformManager")?;
    rt.get_static_field::<Ptr>(k, "Inst").filter(|p| !p.is_null())
}

pub(crate) unsafe fn kingdom(rt: &Runtime) -> Option<Ptr> {
    let m = singleton(rt, "Managers")?;
    rt.get_field::<Ptr>(m, "kingdom").filter(|p| !p.is_null())
}

pub(crate) unsafe fn player(rt: &Runtime, two: bool) -> Option<Ptr> {
    let k = kingdom(rt)?;
    rt.get_field::<Ptr>(k, if two { "playerTwo" } else { "playerOne" }).filter(|p| !p.is_null())
}

/// World x of a component's transform.
pub unsafe fn pos_x(rt: &Runtime, comp: Ptr) -> Option<f32> {
    let tr = invoke_inst(rt, comp, "get_transform", &mut []).ok().filter(|p| !p.is_null())?;
    let boxed = invoke_inst(rt, tr, "get_position", &mut []).ok()?;
    rt.unbox::<[f32; 3]>(boxed).map(|v| v[0])
}

pub(crate) unsafe fn is_client(rt: &Runtime) -> bool {
    rt.call_static(ACS, "", "ProgramDirector", "get_IsClient", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0).unwrap_or(false)
}

// ------------------------------------------------------------------ commands

fn register_commands() {
    for c in [
        Command { name: "newgame", main_thread: true, handler: cmd_newgame, help: "{biome?, change?}: at biome select, start a new campaign (presses select through biome/difficulty/skin)" },
        Command { name: "host", main_thread: true, handler: cmd_host, help: "{port?}: start a kmp host on 127.0.0.1:port and make the game host (no Steam lobby)" },
        Command { name: "join", main_thread: true, handler: cmd_join, help: "{port}: connect to the kmp host on 127.0.0.1:port and join through the game's own lobby path" },
        Command { name: "move", main_thread: true, handler: cmd_move, help: "{dx?|x?, speed?}: walk the local monarch (Mover.SetGoalNoHaglet)" },
        Command { name: "invoke", main_thread: true, handler: cmd_invoke, help: "{class, field?, method, args?:[{i}|{f}|{b}|{none}], ret?: bool|i32|f32}: instance call on a singleton or one of its fields (a.b: a field of that field; none: no object) (bring-up)" },
        Command { name: "latehook", main_thread: false, handler: cmd_latehook, help: "{class?, method?, ms?, suspend?}: install a counting hook on a running per-frame method from the ctl thread, wait, remove it (detour safety proof)" },
        Command { name: "timescale", main_thread: true, handler: cmd_timescale, help: "{v}: UnityEngine.Time.timeScale (tests: reach the game's own save points sooner)" },
        Command { name: "net", main_thread: false, handler: cmd_net, help: "kmp session, peers, packet counters, events, hook hits" },
        Command { name: "drop", main_thread: true, handler: cmd_drop, help: "{currency?}: the local monarch drops one currency item (Player.TryDropCurrency; 0 = coins)" },
        Command { name: "objects", main_thread: true, handler: cmd_objects, help: "{class}: count and x of the live objects of an Assembly-CSharp class (Object.FindObjectsOfType)" },
    ] {
        ctl::register(c);
    }
}

fn err(e: impl Into<String>) -> Json {
    Json::obj().with("ok", false).with("error", e.into())
}

// --- newgame: press "select" on BiomeSelect until the campaign runs.

struct NewGame {
    deadline: u64,
    next: u64,
    biome_steps: i32,
    presses: u32,
    change: i32,
    /// Right-steps on the skin screen before the select (a joiner picking its own skin).
    skin_steps: i32,
    seen_shown: bool,
    /// Joiner: since when the game has said "caught up, no skin select for you" (0 = it has not).
    no_select_since: u64,
}
static NEWGAME: Mutex<Option<NewGame>> = Mutex::new(None);

fn cmd_newgame(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    unsafe {
        let Some(loader) = singleton(rt, "Loader") else { return err("Loader not present (not at biome select?)") };
        let Some(bs) = rt.get_field::<Ptr>(loader, "_biomeSelect").filter(|p| !p.is_null()) else { return err("Loader._biomeSelect is null") };
        let shown = invoke_inst(rt, bs, "get_IsShown", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0);
        let steps = req.num("biome").unwrap_or(0.0) as i32;
        *lock(&NEWGAME) = Some(NewGame {
            deadline: tick_ms() + 120_000,
            next: tick_ms() + 300,
            biome_steps: steps,
            presses: 0,
            change: req.num("change").unwrap_or(-1.0) as i32,
            skin_steps: req.num("skin").unwrap_or(0.0) as i32,
            seen_shown: false,
            no_select_since: 0,
        });
        info!("coop: newgame armed (biome steps {steps}, biome select shown={shown:?})");
        Json::obj().with("armed", true).with("biome_select_shown", shown)
    }
}

unsafe fn tick_newgame(rt: &Runtime) {
    let mut g = lock(&NEWGAME);
    let Some(ng) = g.as_mut() else { return };
    let now = tick_ms();
    if now > ng.deadline {
        warn!("coop: newgame gave up after 120 s ({} presses)", ng.presses);
        *g = None;
        return;
    }
    if now < ng.next {
        return;
    }
    ng.next = now + 1500;
    let state = rt.call_static(ACS, "", "ProgramDirector", "get_state", &mut []).ok().and_then(|b| rt.unbox::<i32>(b)).unwrap_or(0);
    if state == 0x100 {
        info!("coop: newgame done: ProgramDirector RunningGame after {} presses", ng.presses);
        *g = None;
        return;
    }
    let Some(loader) = singleton(rt, "Loader") else { return };
    let Some(bs) = rt.get_field::<Ptr>(loader, "_biomeSelect").filter(|p| !p.is_null()) else { return };
    let shown = invoke_inst(rt, bs, "get_IsShown", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0).unwrap_or(false);
    // A joining client plays inside ProgramDirector JoiningGame for the whole session (its
    // _Run block hides the loader and runs Game.Run there; vanilla, not a stuck state). Its skin
    // select is done once the selector closed after we pressed it.
    if state == 0x200 && !shown && (ng.seen_shown || ng.presses > 0) {
        info!("coop: newgame done: joiner skin select closed after {} presses (ProgramDirector JoiningGame is the client's in-game state)", ng.presses);
        *g = None;
        return;
    }
    if !shown {
        if state == 0x200 && no_skin_select(rt) {
            if ng.no_select_since == 0 {
                ng.no_select_since = now;
            }
            if now - ng.no_select_since >= NO_SELECT_SETTLE_MS {
                info!("coop: newgame done: the host offers this joiner no skin select (slot 1 keeps the look saved in the host's campaign; ALLOW_PLAYER_REROLL was 0)");
                *g = None;
            }
        } else {
            ng.no_select_since = 0;
        }
        return;
    }
    ng.seen_shown = true;
    if ng.skin_steps > 0 && get_bool(rt, bs, "<SkinSelected>k__BackingField") != Some(true) {
        while ng.skin_steps > 0 {
            // Side.Right = 1; animate = false
            let mut side: i32 = 1;
            let mut anim: u8 = 0;
            match invoke_inst(rt, bs, "ChangeSelectedSkin", &mut [&mut side as *mut i32 as *mut c_void, &mut anim as *mut u8 as *mut c_void]) {
                Ok(_) => info!("coop: newgame: ChangeSelectedSkin(Right)"),
                Err(e) => warn!("coop: ChangeSelectedSkin failed: {e}"),
            }
            ng.skin_steps -= 1;
        }
    }
    // A joiner's skin screen: the select on a locked skin (DLC or not unlocked in the host's
    // campaign) opens the Royal Wardrobe store popup instead of picking it, and the joiner timed
    // out there (the 6th joiner; a seeded campaign whose unlocks differ). Step right past every
    // skin in `_lockedSkinSelectors` before pressing select.
    if state == 0x200 && get_bool(rt, bs, "<BiomeSelected>k__BackingField") == Some(true) && get_bool(rt, bs, "<SkinSelected>k__BackingField") != Some(true) {
        let mut steps = 0;
        while steps < 32 && active_skin_locked(rt, bs) == Some(true) {
            let mut side: i32 = 1;
            let mut anim: u8 = 0;
            if invoke_inst(rt, bs, "ChangeSelectedSkin", &mut [&mut side as *mut i32 as *mut c_void, &mut anim as *mut u8 as *mut c_void]).is_err() {
                break;
            }
            steps += 1;
        }
        if steps > 0 {
            info!("coop: newgame: stepped past {steps} locked skin(s)");
        }
    }
    while ng.biome_steps > 0 {
        // Side.Right = 1
        let mut side: i32 = 1;
        let mut snd: u8 = 0;
        if let Err(e) = invoke_inst(rt, bs, "ChangeSelectedBiome", &mut [&mut side as *mut i32 as *mut c_void, &mut snd as *mut u8 as *mut c_void]) {
            warn!("coop: ChangeSelectedBiome failed: {e}");
        }
        ng.biome_steps -= 1;
    }
    // The select button: BiomeSelect.MoveScreenVertical(-1) (biome -> difficulty -> skin -> start),
    // the same call its input routine makes for "select" (a negative change moves forward).
    let mut change: i32 = ng.change;
    let r = invoke_inst(rt, bs, "MoveScreenVertical", &mut [&mut change as *mut i32 as *mut c_void]);
    ng.presses += 1;
    if ng.presses <= 6 || r.is_err() {
        info!(
            "coop: newgame select #{} -> {:?} (state {}, biomeSelected={:?}, skinSelected={:?})",
            ng.presses,
            r.map(|_| ()),
            crate::commands::state_name(state),
            get_bool(rt, bs, "<BiomeSelected>k__BackingField"),
            get_bool(rt, bs, "<SkinSelected>k__BackingField")
        );
    }
}

/// How long [`no_skin_select`] must hold before `newgame` believes it.
const NO_SELECT_SETTLE_MS: u64 = 3000;

/// Client: this copy has caught up and the host's ALLOW_PLAYER_REROLL answer was no, so the game
/// will not open the skin select. ProgramDirector's joining block reads
/// `NetworkBigBoss.allowClientApperanceReroll` once the catch-up ended and goes straight to the
/// game when it is false. The host answers no for slot 1 when its campaign already has a P2 look
/// (`player2SelectedAppearance`, saved with the campaign), so every joiner of a saved two-player
/// campaign meets this. The flag is false before the answer too, hence the caught-up check: the
/// host sends the answer inside the catch-up, before the catch-up's end.
unsafe fn no_skin_select(rt: &Runtime) -> bool {
    let caught_up = router(rt).and_then(|r| get_bool(rt, r, "client_hasCaughtUp")) == Some(true);
    caught_up && static_obj(rt, "NetworkBigBoss", "get_Instance").and_then(|b| get_bool(rt, b, "allowClientApperanceReroll")) == Some(false)
}

/// Whether the skin screen's active selector is one of the locked ones.
unsafe fn active_skin_locked(rt: &Runtime, bs: Ptr) -> Option<bool> {
    let list_items = |name: &str| -> Option<Vec<Ptr>> {
        let l = rt.get_field::<Ptr>(bs, name).filter(|p| !p.is_null())?;
        let n = rt.get_field::<i32>(l, "_size")?.max(0) as usize;
        let items = rt.get_field::<Ptr>(l, "_items")?;
        Some(crate::rules::array_items(rt, items, n.min(256)))
    };
    let filtered = list_items("_filteredSkinSelectors")?;
    let locked = list_items("_lockedSkinSelectors").unwrap_or_default();
    let i = rt.get_field::<i32>(bs, "_activeSkinSelectorIndex")?;
    let n = filtered.len() as i32;
    if n == 0 {
        return None;
    }
    let cur = filtered[i.rem_euclid(n) as usize];
    Some(locked.contains(&cur))
}

/// `invoke {class, method, args?: [{"i": n} | {"f": x} | {"b": bool}]}`: instance call on a
/// singleton (`get_Inst`/`_Inst`, `get_Instance`, static `Inst`). For bring-up and tests.
fn cmd_invoke(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    let (Some(class), Some(method)) = (req.str("class"), req.str("method")) else { return err("need class and method") };
    unsafe {
        // `find: true`: the first live object of the class (Object.FindObjectsOfType), for
        // test-only calls on scene objects that are not singletons (e.g. Wharf.LaunchBoat).
        let obj = if req.bool("find") == Some(true) {
            crate::rules::find_objects(rt, class).into_iter().next()
        } else {
            singleton(rt, class).or_else(|| static_obj(rt, class, "get_Instance")).or_else(|| rt.class(ACS, "", class).and_then(|k| rt.get_static_field::<Ptr>(k, "Inst")).filter(|p| !p.is_null()))
        };
        let Some(mut obj) = obj else { return err(format!("{class}: no instance")) };
        // Optional `field`: call on an object field of the singleton instead ("a.b": of that one's).
        for f in req.str("field").into_iter().flat_map(|f| f.split('.')) {
            match field_addr(rt, obj, f).map(|a| *(a as *const Ptr)).filter(|p| !p.is_null()) {
                Some(p) => obj = p,
                None => return err(format!("{class}.{f} is null or missing")),
            }
        }
        let mut store: Vec<[u8; 8]> = Vec::new();
        if let Some(Json::Arr(a)) = req.get("args") {
            for v in a {
                let mut b = [0u8; 8];
                if let Some(i) = v.num("i") {
                    b[..4].copy_from_slice(&(i as i32).to_le_bytes());
                } else if let Some(f) = v.num("f") {
                    b[..4].copy_from_slice(&(f as f32).to_le_bytes());
                } else if let Some(x) = v.bool("b") {
                    b[0] = x as u8;
                } else if let Some(i) = v.num("ni") {
                    // Nullable<int> with a value: { hasValue, value }
                    b[0] = 1;
                    b[4..].copy_from_slice(&(i as i32).to_le_bytes());
                } else if v.get("null").is_some() || v.get("none").is_some() {
                    // Nullable<T> without a value: all zero
                } else {
                    return err("arg must be {i}, {f}, {b}, {ni}, {null} or {none}");
                }
                store.push(b);
            }
        }
        let mut args: Vec<*mut c_void> = store.iter_mut().map(|b| b.as_mut_ptr() as *mut c_void).collect();
        // `{none}`: no object at all (a reference argument), not a zeroed value.
        if let Some(Json::Arr(a)) = req.get("args") {
            for (p, _) in args.iter_mut().zip(a).filter(|(_, v)| v.get("none").is_some()) {
                *p = std::ptr::null_mut();
            }
        }
        match invoke_inst(rt, obj, method, &mut args) {
            Ok(r) => {
                info!("coop: invoke {class}.{method} ok");
                let mut j = Json::obj().with("returned_null", r.is_null());
                // `ret: "bool" | "i32" | "f32"`: unbox a value-type return.
                match req.str("ret") {
                    Some("bool") => j.set("value", rt.unbox::<u8>(r).map(|v| v != 0)),
                    Some("i32") => j.set("value", rt.unbox::<i32>(r).map(|v| v as i64)),
                    Some("f32") => j.set("value", rt.unbox::<f32>(r).map(|v| v as f64)),
                    _ => {}
                }
                j
            }
            Err(e) => err(e),
        }
    }
}

// --- host

/// The kmp session was closed (client `leave`): the wrapper hooks go back to pass-through.
pub(crate) fn session_closed() {
    ACTIVE.store(false, Ordering::Release);
    crate::modnet::reset();
    crate::content::clear_session();
    crate::steeds::reset();
    CLIENT.store(false, Ordering::Release);
    // The host's routing flags are cleared by the leave path only after our own "peer left"
    // event; a session ended any other way (the game's heartbeat timeout -> LeaveLobby) left them
    // on, and the getter override kept telling the game a client was present (live run 1:
    // hundreds of thousands of NullReferenceExceptions from CRPCs on a disposed connection).
    crate::nplayer::session_ended();
    LOBBY_ENTERED.store(false, Ordering::Release);
}

/// True once the client entered the synthetic lobby (the game's join path is running).
pub(crate) fn lobby_entered() -> bool {
    LOBBY_ENTERED.load(Ordering::Acquire)
}

pub(crate) fn start_session(sess: Sess, port: u16) {
    LOBBY_ENTERED.store(false, Ordering::Release);
    crate::modnet::reset();
    crate::content::clear_session();
    crate::nplayer::clear_host_skins();
    crate::steeds::reset();
    // Read before the session lock: these read the content registry.
    let packs = match &sess {
        Sess::Host(_) => crate::packnet::Side::host(),
        Sess::Client(_) => crate::packnet::Side::client(),
    };
    CLIENT.store(matches!(sess, Sess::Client(_)), Ordering::Release);
    let mut g = lock(&NET);
    *g = Some(Net {
        sess,
        inbox: VecDeque::new(),
        accepted: HashSet::new(),
        pending_accept: VecDeque::new(),
        welcomed: false,
        my_peer: 0,
        events: VecDeque::new(),
        stats: Stats::default(),
        np: Default::default(),
        peers_seen: HashMap::new(),
        port,
        // A first copy forwards a second copy on this PC; a second copy never forwards.
        fwd_port: if crate::second_copy() { 0 } else { crate::config_local_port() },
        fwd_opened: false,
        need_go: false,
        go: false,
        go_out: None,
        auto: false,
        packs,
    });
    drop(g);
    cap_open();
    ACTIVE.store(true, Ordering::Release);
    net_thread();
}

fn cmd_host(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    if !INSTALLED.load(Ordering::Acquire) {
        return err("coop hooks not installed");
    }
    if lock(&NET).is_some() {
        return err("a kmp session already exists");
    }
    let port = req.num("port").unwrap_or(47300.0) as u16;
    let Some(id) = identity() else { return err(NO_BUILD_HASH) };
    unsafe {
        let Some(r) = router(rt) else { return err("UNetRouter not available") };
        let t = match UdpTransport::bind(port, UdpConfig { accept_incoming: true, ..Default::default() }) {
            Ok(t) => t,
            Err(e) => return err(format!("bind 127.0.0.1:{port}: {e}")),
        };
        let bound = t.local_addr().map(|a| a.port()).unwrap_or(port);
        let cfg = SessionConfig::new(id);
        let max = crate::config_max_players();
        let mut at = AnyTransport::from(t);
        let local_port = req.num("local_port").map(|v| v as u16).unwrap_or_else(crate::config_local_port);
        attach_local_host(&mut at, local_port);
        let host = HostSession::new(at, cfg, max, tick_ms());
        let sid = host.session_id();
        start_session(Sess::Host(host), bound);
        // UNetRouter.CommonCoreHost without the Haglet trigger (that one belongs to the menu's
        // _StartHosting routine, which we do not run): isHost = true, then Server_OnStart.
        let ok_host = set_bool(rt, r, "isHost", true);
        let boss = rt.get_field::<Ptr>(r, "_boss").filter(|p| !p.is_null()).or_else(|| static_obj(rt, "NetworkBigBoss", "get_Instance"));
        let so = boss.map(|b| invoke_inst(rt, b, "Server_OnStart", &mut []));
        if let Some(pm) = platform(rt) {
            set_bool(rt, pm, "lobbyHost", true);
            set_bool(rt, pm, "inLobby", true);
            if let Some(a) = field_addr(rt, pm, "activeLobbyID") {
                std::ptr::write_unaligned(a as *mut u64, FAKE_LOBBY);
            }
        }
        info!("coop: HOST on 127.0.0.1:{bound} session {sid:016x}, max players {max}, isHost set={ok_host}, Server_OnStart={so:?}");
        Json::obj()
            .with("port", bound)
            .with("session", format!("{sid:016x}"))
            .with("max_players", max)
            .with("server_on_start", match so {
                Some(Ok(_)) => Json::from("ok"),
                Some(Err(e)) => Json::from(e),
                None => Json::from("no NetworkBigBoss"),
            })
    }
}

// --- join

fn cmd_join(req: &Json) -> Json {
    if crate::shared().is_none() {
        return err("runtime not up");
    }
    if !INSTALLED.load(Ordering::Acquire) {
        return err("coop hooks not installed");
    }
    if lock(&NET).is_some() {
        return err("a kmp session already exists");
    }
    let port = req.num("port").unwrap_or(47300.0) as u16;
    let fwd = req.num("forward_port").map(|v| v as u16);
    match join_udp(port, fwd, false) {
        Ok(fp) => Json::obj().with("connecting", format!("127.0.0.1:{port}")).with("forward_port", fp),
        Err(e) => err(e),
    }
}

/// Starts a kmp client to 127.0.0.1:`port` (ctl `join`, the second copy's auto-join).
/// `forward_port`: override of the local port this client forwards a second copy from.
/// Returns the forward port in use (0 = none).
fn join_udp(port: u16, forward_port: Option<u16>, auto: bool) -> Result<u16, String> {
    let Some(id) = identity() else { return Err(NO_BUILD_HASH.into()) };
    let t = UdpTransport::bind(0, UdpConfig::default()).map_err(|e| format!("bind: {e}"))?;
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let c = ClientSession::connect(AnyTransport::from(t), AnyAddr::Udp(addr), SessionConfig::new(id), tick_ms()).map_err(|e| format!("connect: {e:?}"))?;
    start_session(Sess::Client(c), port);
    let fp = {
        let mut g = lock(&NET);
        let n = g.as_mut().unwrap();
        if let Some(f) = forward_port {
            n.fwd_port = f;
        }
        n.auto = auto;
        n.fwd_port
    };
    LOBBY_ENTERED.store(false, Ordering::Release);
    info!(
        "coop: JOIN 127.0.0.1:{port}{}: kmp handshake sent; the game enters the lobby once welcomed{}",
        if auto { " (second copy auto-join)" } else { "" },
        if fp != 0 { format!("; forwards a local copy from 127.0.0.1:{fp} once welcomed") } else { String::new() }
    );
    Ok(fp)
}

// --- second copy: auto-join the first copy on this PC (docs/design/TWO-COPIES-PER-PC.md)

/// Next time the auto-join may try (tick_ms).
static AUTO_NEXT: AtomicU64 = AtomicU64::new(0);
/// When the game first ran a campaign or the title menu (settle before joining).
static AUTO_READY_SINCE: AtomicU64 = AtomicU64::new(0);
static AUTO_ENDED_LEFT: AtomicBool = AtomicBool::new(false);
const AUTO_RETRY_MS: u64 = 10_000;
const AUTO_SETTLE_MS: u64 = 5_000;
/// After a leave, wait this long before joining again (close the window to stop).
pub(crate) const AUTO_REJOIN_PAUSE_MS: u64 = 20_000;

/// A leave (the game's quit-to-menu or ctl `leave`): the second copy joins again only later.
pub(crate) fn auto_pause_after_leave() {
    if crate::second_copy() {
        AUTO_NEXT.store(tick_ms() + AUTO_REJOIN_PAUSE_MS, Ordering::Release);
        info!("second copy: left; joining the first copy again in {} s", AUTO_REJOIN_PAUSE_MS / 1000);
    }
}

/// Pure decision for one auto-join tick (unit-tested).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AutoStep {
    Wait,
    /// A try that ended before the game joined: drop it, retry later.
    DropFailed,
    /// The session ended while the game was in the joined world: leave it (game disconnect).
    LeaveGame,
    Join,
}

pub(crate) fn auto_step(port: u16, session: Option<(ClientState, bool)>, lobby_entered: bool, running_game: bool, now: u64, next: u64, ready_since: u64) -> AutoStep {
    match session {
        Some((ClientState::Closed, true)) if !lobby_entered => AutoStep::DropFailed,
        Some((ClientState::Closed, _)) if lobby_entered => AutoStep::LeaveGame,
        Some(_) => AutoStep::Wait,
        None if port == 0 || !running_game || now < next || ready_since == 0 || now < ready_since + AUTO_SETTLE_MS => AutoStep::Wait,
        None => AutoStep::Join,
    }
}

unsafe fn tick_autojoin(rt: &Runtime) {
    let now = tick_ms();
    if now < AUTO_NEXT.load(Ordering::Acquire) {
        return;
    }
    let (session, reason) = {
        let g = lock(&NET);
        match g.as_ref() {
            Some(n) => match &n.sess {
                Sess::Client(c) => (Some((c.state(), n.auto)), c.leave_reason()),
                Sess::Host(_) => (Some((ClientState::Joined, false)), None),
            },
            None => (None, None),
        }
    };
    let state = rt.call_static(ACS, "", "ProgramDirector", "get_state", &mut []).ok().and_then(|b| rt.unbox::<i32>(b)).unwrap_or(0);
    let running = state == 0x100;
    if running {
        let _ = AUTO_READY_SINCE.compare_exchange(0, now, Ordering::AcqRel, Ordering::Relaxed);
    }
    let port = crate::config_local_port();
    match auto_step(port, session, LOBBY_ENTERED.load(Ordering::Acquire), running, now, AUTO_NEXT.load(Ordering::Acquire), AUTO_READY_SINCE.load(Ordering::Acquire)) {
        AutoStep::Wait => {}
        AutoStep::DropFailed => {
            let rejection = take_refused_session();
            let not_now = rejection.clone().filter(|r| r.reason == kmp_net::RejectReason::NotAccepting);
            if let Some(r) = rejection.filter(|r| matches!(r.reason, kmp_net::RejectReason::ModsMismatch | kmp_net::RejectReason::ModVersion)) {
                // Mods and the loader build are fixed for the life of the process: retrying cannot help.
                AUTO_NEXT.store(u64::MAX, Ordering::Release);
                let m = kmp_net::steam_lobby::rejection_message(&r, None);
                info!("second copy: the first copy refused this copy ({:?}); not retrying: {m}", r.reason);
                crate::steam_session::tell_player(rt, &m);
                return;
            }
            AUTO_NEXT.store(now + AUTO_RETRY_MS, Ordering::Release);
            // The first copy takes no players now: said once, then tried again without a word.
            static TOLD: AtomicBool = AtomicBool::new(false);
            if let Some(r) = not_now.filter(|_| !TOLD.swap(true, Ordering::AcqRel)) {
                crate::steam_session::tell_player(rt, &kmp_net::steam_lobby::rejection_message(&r, None));
            }
            info!("second copy: join 127.0.0.1:{port} ended before the game joined ({reason:?}); retry in {} s", AUTO_RETRY_MS / 1000);
        }
        AutoStep::LeaveGame => {
            if !AUTO_ENDED_LEFT.swap(true, Ordering::AcqRel) {
                info!("second copy: the session to the first copy ended ({reason:?}); leaving the game");
                crate::nplayer::leave_game(rt);
                AUTO_NEXT.store(now + AUTO_REJOIN_PAUSE_MS, Ordering::Release);
            }
        }
        AutoStep::Join => {
            AUTO_ENDED_LEFT.store(false, Ordering::Release);
            AUTO_NEXT.store(now + AUTO_RETRY_MS, Ordering::Release);
            match join_udp(port, Some(0), true) {
                Ok(_) => info!("second copy: auto-join 127.0.0.1:{port} (the first copy on this PC)"),
                Err(e) => warn!("second copy: auto-join 127.0.0.1:{port} not started: {e}"),
            }
        }
    }
}

/// Drops a client session that closed before the game joined; returns the host's REJECT if any.
fn take_refused_session() -> Option<kmp_net::wire::Reject> {
    let taken = lock(&NET).take();
    let r = match taken.as_ref().map(|n| &n.sess) {
        Some(Sess::Client(c)) => c.rejection().cloned(),
        _ => None,
    };
    drop(taken);
    session_closed();
    r
}

/// Main thread: a ctl `join` (UDP, not the Steam flow and not the second copy's auto-join) that
/// the host refused before the game joined. The player gets the reason in the game's dialog (the
/// same one the Steam flow uses), and the session is dropped so a later join can run.
unsafe fn tick_refused_join(rt: &Runtime) {
    let refused = lock(&NET).as_ref().map(|n| match &n.sess {
        Sess::Client(c) => !n.auto && c.state() == ClientState::Closed && !LOBBY_ENTERED.load(Ordering::Acquire) && matches!(c.leave_reason(), Some(kmp_net::LeaveReason::Rejected(_))),
        _ => false,
    });
    if refused != Some(true) || crate::steam_session::joined_through_steam() {
        return;
    }
    let cap = lock(&NET).as_ref().and_then(|n| match &n.sess {
        Sess::Client(c) => Some(c.roster().1).filter(|c| *c > 0),
        _ => None,
    });
    let Some(r) = take_refused_session() else { return };
    let m = kmp_net::steam_lobby::rejection_message(&r, cap);
    info!("coop: join refused by the host ({:?}): {m}", r.reason);
    crate::steam_session::tell_player(rt, &m);
}

/// Main thread, client: open forwarding once this copy's own join caught up.
unsafe fn tick_forward_open(rt: &Runtime) {
    let due = lock(&NET).as_ref().map(|n| matches!(n.sess, Sess::Client(_)) && n.welcomed && !n.fwd_opened && n.fwd_port != 0).unwrap_or(false);
    if !due {
        return;
    }
    let caught_up = router(rt).and_then(|r| get_bool(rt, r, "client_hasCaughtUp")).unwrap_or(false);
    if caught_up {
        if let Some(n) = lock(&NET).as_mut() {
            push_event(n, format!("caught up: forwarding for a second copy on this PC opens on 127.0.0.1:{}", n.fwd_port));
            open_forwarding(n);
            drain_mux_log(n);
        }
    }
}

/// Second copy at the biome select (fresh profile, or the game dropped back there after a failed
/// join): start a local campaign in its own profile, so it is in a game and can join.
static AUTO_NEWGAME_NEXT: AtomicU64 = AtomicU64::new(0);
unsafe fn tick_auto_newgame(rt: &Runtime) {
    let now = tick_ms();
    if now < AUTO_NEWGAME_NEXT.load(Ordering::Relaxed) || lock(&NET).is_some() || lock(&NEWGAME).is_some() {
        return;
    }
    let state = rt.call_static(ACS, "", "ProgramDirector", "get_state", &mut []).ok().and_then(|b| rt.unbox::<i32>(b)).unwrap_or(0);
    if state != 0x20 {
        return;
    }
    AUTO_NEWGAME_NEXT.store(now + 30_000, Ordering::Relaxed);
    *lock(&NEWGAME) = Some(NewGame { deadline: now + 120_000, next: now + 3000, biome_steps: 0, presses: 0, change: -1, skin_steps: 0, seen_shown: false, no_select_since: 0 });
    info!("second copy: at the biome select; starting a local campaign (own profile) so it can join the first copy");
}

/// Main thread: a local copy is connected (host-local or forwarded) -> keep this window
/// simulating when the other window has focus.
static BG_FOR_LOCAL: AtomicBool = AtomicBool::new(false);
unsafe fn tick_local_background(rt: &Runtime) {
    if BG_FOR_LOCAL.load(Ordering::Relaxed) {
        return;
    }
    let n = lock(&NET).as_ref().map(|n| match &n.sess {
        Sess::Host(h) => h.transport().local_peers(),
        Sess::Client(c) => c.transport().local_peers(),
    });
    if n.unwrap_or(0) > 0 && !BG_FOR_LOCAL.swap(true, Ordering::AcqRel) {
        crate::testmode::run_in_background(rt, "a second game copy on this PC is connected");
    }
}

/// Client: enter the game's lobby once welcomed and, in an N-player session, told it is our turn.
pub(crate) fn lobby_enter_ready(welcomed: bool, need_go: bool, go: bool) -> bool {
    welcomed && (!need_go || go)
}

/// How long the host waits for a peer it told OP_GO to send its STEAM_CONNECT before it tells
/// the next one.
pub(crate) const GO_TIMEOUT_MS: u64 = 30_000;

/// Host: which waiting peer (kmp-joined, not yet connected in the game) to tell OP_GO now, if
/// any. `waiting` is in join order; `busy` = a game join is in progress or queued, or the host is
/// not joinable.
pub(crate) fn next_go(waiting: &[u16], busy: bool, out: Option<(u16, u64)>, now: u64) -> Option<u16> {
    if let Some((p, t)) = out {
        if waiting.contains(&p) && now.saturating_sub(t) < GO_TIMEOUT_MS {
            return None;
        }
    }
    if busy {
        return None;
    }
    // After a timeout, the next one in line gets its turn (the late one waits for a later turn).
    let skip = out.filter(|(p, t)| waiting.contains(p) && now.saturating_sub(*t) >= GO_TIMEOUT_MS).map(|(p, _)| p);
    waiting.iter().copied().find(|p| Some(*p) != skip).or(skip)
}

/// Client: once welcomed (and admitted), run the game's own lobby-entered handler for the
/// synthetic lobby.
unsafe fn tick_client(rt: &Runtime) {
    if LOBBY_ENTERED.load(Ordering::Acquire) {
        return;
    }
    let ready = lock(&NET).as_ref().map(|n| matches!(n.sess, Sess::Client(_)) && lobby_enter_ready(n.welcomed && n.packs.client_ready(), n.need_go, n.go)).unwrap_or(false);
    if !ready {
        return;
    }
    LOBBY_ENTERED.store(true, Ordering::Release);
    let Some(pm) = platform(rt) else {
        error!("coop: SteamPlatformManager.Inst is null; cannot enter the lobby");
        return;
    };
    // LobbyEnter_t { ulong m_ulSteamIDLobby; uint m_rgfChatPermissions; bool m_bLocked; uint m_EChatRoomEnterResponse = 1 (success) }
    let mut ev = [0u8; 24];
    ev[0..8].copy_from_slice(&FAKE_LOBBY.to_le_bytes());
    ev[16..20].copy_from_slice(&1u32.to_le_bytes());
    let r = invoke_inst(rt, pm, "OnLobbyEntered", &mut [ev.as_mut_ptr() as *mut c_void]);
    info!("coop: SteamPlatformManager.OnLobbyEntered(synthetic lobby) -> {r:?}");
}

static HOLD_LOGGED: AtomicU64 = AtomicU64::new(0);

/// Host: one game join at a time. Tell the next kmp-joined peer that has not connected in the
/// game yet that it may enter the lobby (OP_GO), once no other join is in progress.
unsafe fn tick_go(rt: &Runtime) {
    let snapshot = lock(&NET).as_ref().and_then(|n| match &n.sess {
        Sess::Host(h) => {
            let waiting: Vec<u16> = h.peers().iter().map(|p| p.peer).filter(|p| !n.np.slots.contains_key(p) && !n.accepted.contains(p) && n.packs.host_ready(*p)).collect();
            let busy = n.np.joining.is_some() || !n.np.admit_queue.is_empty() || !n.pending_accept.is_empty();
            Some((waiting, busy, n.go_out))
        }
        _ => None,
    });
    let Some((waiting, busy, out)) = snapshot else { return };
    let now = tick_ms();
    if waiting.is_empty() {
        crate::joinable::refuse_waiting(false, now);
        return;
    }
    let open = crate::nplayer::join_available(rt) == Some(true);
    // The host cannot take players (the reign ended, a cave, a sail): after a while say so to
    // everyone who waits, instead of leaving them with no word.
    if let Some(why) = crate::joinable::refuse_waiting(!open, now) {
        if let Some(n) = lock(&NET).as_mut() {
            for p in waiting {
                if let Sess::Host(h) = &mut n.sess {
                    let _ = h.kick(p, kmp_net::RejectReason::NotAccepting, why);
                }
                push_event(n, format!("peer {p}: told that this game takes no players now ({why})"));
            }
        }
        crate::joinable::refuse_waiting(false, now);
        return;
    }
    let busy = busy || !open;
    if let Some(p) = next_go(&waiting, busy, out, now) {
        if let Some(n) = lock(&NET).as_mut() {
            n.go_out = Some((p, now));
            push_event(n, format!("peer {p}: your turn to join (OP_GO); {} waiting", waiting.len()));
        }
        crate::nplayer::send_go(p);
    }
}

/// Host: hand new peers to the game's own session-request handler; mirror the game's
/// "client caught up" flag into the kmp session (peers() / status).
unsafe fn tick_host(rt: &Runtime) {
    // Per-peer caught-up is now an edge inside the joiner's catch-up (nplayer.rs), not a mirror
    // of the one router flag; admissions of later peers and the swap invariant run here too.
    let clients = lock(&NET).as_ref().is_some_and(|n| !n.np.slots.is_empty());
    crate::joinable::tick_host(rt, clients);
    crate::nplayer::tick_host(rt);
    tick_go(rt);
    let next = lock(&NET).as_ref().and_then(|n| n.pending_accept.front().copied());
    let Some(peer) = next else { return };
    // The game denies a join while the host is in an unjoinable segment (NetworkBigBoss
    // joinAvailable false: cave, sail away, campaign exit) and the client then gives up. Hold the
    // peer on our side until the host is joinable instead.
    if crate::nplayer::join_available(rt) != Some(true) {
        let now = tick_ms();
        if now.saturating_sub(HOLD_LOGGED.load(Ordering::Relaxed)) > 5000 {
            HOLD_LOGGED.store(now, Ordering::Relaxed);
            info!("coop: peer {peer} held: host not joinable (NetworkBigBoss.joinAvailable false)");
        }
        return;
    }
    if let Some(n) = lock(&NET).as_mut() {
        n.pending_accept.pop_front();
    }
    crate::nplayer::send_hello(peer, 1);
    let Some(pm) = platform(rt) else {
        error!("coop: SteamPlatformManager.Inst is null; cannot accept peer {peer}");
        return;
    };
    // P2PSessionRequest_t { CSteamID m_steamIDRemote }
    let mut ev = fake_user(peer).to_le_bytes();
    let r = crate::nplayer::first_accept_scope(rt, peer, || invoke_inst(rt, pm, "OnP2PSessionRequested", &mut [ev.as_mut_ptr() as *mut c_void]));
    info!("coop: SteamPlatformManager.OnP2PSessionRequested(peer {peer}) -> {r:?}");
}

// --- move

struct MoveJob {
    goal: f32,
    speed: f32,
    until: u64,
    next: u64,
}
static MOVE: Mutex<Option<MoveJob>> = Mutex::new(None);

/// Drops a running `move` job (a teleport must not be walked back).
pub(crate) fn cancel_move() {
    *lock(&MOVE) = None;
}

fn cmd_move(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    unsafe {
        let two = is_client(rt);
        let Some(p) = player(rt, two) else { return err("local monarch not found") };
        let Some(x0) = pos_x(rt, p) else { return err("cannot read monarch position") };
        let goal = match (req.num("x"), req.num("dx")) {
            (Some(x), _) => x as f32,
            (None, Some(dx)) => x0 + dx as f32,
            _ => x0 + 8.0,
        };
        let speed = req.num("speed").unwrap_or(4.0) as f32;
        *lock(&MOVE) = Some(MoveJob { goal, speed, until: tick_ms() + req.num("ms").unwrap_or(8000.0) as u64, next: 0 });
        info!("coop: move local monarch ({}) from x={x0:.2} to {goal:.2} at {speed}", if two { "playerTwo" } else { "playerOne" });
        Json::obj().with("player", if two { "playerTwo" } else { "playerOne" }).with("from_x", x0 as f64).with("goal_x", goal as f64)
    }
}

/// Re-applies the mover goal every 250 ms (player input handling may reset it) until reached.
unsafe fn tick_move(rt: &Runtime) {
    let mut g = lock(&MOVE);
    let Some(j) = g.as_mut() else { return };
    let now = tick_ms();
    if now > j.until {
        *g = None;
        return;
    }
    if now < j.next {
        return;
    }
    j.next = now + 250;
    let two = is_client(rt);
    let Some(p) = player(rt, two) else { return };
    let Some(x) = pos_x(rt, p) else { return };
    if (x - j.goal).abs() < 0.3 {
        info!("coop: move reached x={x:.2}");
        *g = None;
        return;
    }
    let Ok(mover) = invoke_inst(rt, p, "get_mover", &mut []) else { return };
    let mut gx = j.goal;
    let mut sp = j.speed;
    if let Err(e) = invoke_inst(rt, mover, "SetGoalNoHaglet", &mut [&mut gx as *mut f32 as *mut c_void, &mut sp as *mut f32 as *mut c_void]) {
        warn!("coop: SetGoalNoHaglet failed: {e}");
        *g = None;
    }
}

// --- latehook: the mid-game install proof (STATUS open issue: detours installed while running)

static T_LATE: AtomicUsize = AtomicUsize::new(0);
static LATE_HITS: AtomicU64 = AtomicU64::new(0);
type UpdateFn = unsafe extern "C-unwind" fn(Ptr, *const c_void);

unsafe extern "C-unwind" fn h_late(this: Ptr, mi: *const c_void) {
    // An atomic add cannot panic; nothing else runs before the trampoline.
    LATE_HITS.fetch_add(1, Ordering::Relaxed);
    tramp!(T_LATE, UpdateFn)(this, mi)
}

/// Runs on the ctl thread while the main thread is executing game code, so the patch really is
/// written under a running target. Hook is a pass-through counter; it is removed again at the end.
fn cmd_latehook(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    let class = req.str("class").unwrap_or("Mover").to_string();
    let method = req.str("method").unwrap_or("Update").to_string();
    let ms = req.num("ms").unwrap_or(2000.0) as u64;
    unsafe {
        // Metadata lookups only (class/method by name): no managed objects, no attach needed.
        let r = (|| {
            let ptr = rt
                .class(ACS, "", &class)
                .and_then(|k| rt.method(k, &method, 0))
                .and_then(|m| rt.method_pointer(m))
                .filter(|p| rt.in_module(*p))
                .ok_or_else(|| format!("{class}.{method}/0 not found"))?;
            LATE_HITS.store(0, Ordering::Relaxed);
            let force = req.bool("suspend").unwrap_or(false);
            crate::detour::FORCE_SUSPEND.store(force, Ordering::Relaxed);
            let retries0 = crate::detour::SUSPEND_RETRIES.load(Ordering::Relaxed);
            let t0 = std::time::Instant::now();
            let h = crate::detour::install_into(ptr, h_late as *const () as usize, &T_LATE).map_err(|e| format!("install: {e}"))?;
            let install_us = t0.elapsed().as_micros() as u64;
            let mode = format!("{:?}", *crate::detour::LAST_WRITE_MODE.lock().unwrap_or_else(|p| p.into_inner()));
            std::thread::sleep(std::time::Duration::from_millis(ms));
            let hits = LATE_HITS.load(Ordering::Relaxed);
            let t1 = std::time::Instant::now();
            let removed = crate::detour::remove(&h);
            let remove_us = t1.elapsed().as_micros() as u64;
            let remove_mode = format!("{:?}", *crate::detour::LAST_WRITE_MODE.lock().unwrap_or_else(|p| p.into_inner()));
            // Calls made while the removal itself ran (threads suspended for tens of ms in the
            // suspend path) are not "after removal": count from when remove() returned.
            let at_removed = LATE_HITS.load(Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(300));
            let after = LATE_HITS.load(Ordering::Relaxed) - at_removed;
            crate::detour::FORCE_SUSPEND.store(false, Ordering::Relaxed);
            let retries = crate::detour::SUSPEND_RETRIES.load(Ordering::Relaxed) - retries0;
            info!("coop: latehook {class}.{method} at GameAssembly+0x{:X}: install {mode} in {install_us} us (retries {retries}), {hits} calls in {ms} ms, removed={removed} ({remove_mode}, {remove_us} us), calls after removal {after}", ptr - rt.base);
            Ok::<Json, String>(
                Json::obj()
                    .with("target", format!("{class}.{method}"))
                    .with("rva", format!("0x{:X}", ptr - rt.base))
                    .with("stolen", h.stolen)
                    .with("install_mode", mode)
                    .with("install_us", install_us)
                    .with("suspend_retries", retries)
                    .with("calls_while_hooked", hits)
                    .with("removed", removed)
                    .with("remove_mode", remove_mode)
                    .with("remove_us", remove_us)
                    .with("calls_after_removal", after),
            )
        })();
        r.unwrap_or_else(err)
    }
}

/// `drop {currency?}`: the local monarch drops one item (host world change for M4's observable).
fn cmd_drop(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    unsafe {
        let two = is_client(rt);
        let Some(p) = player(rt, two) else { return err("local monarch not found") };
        let before = rt.get_field::<Ptr>(p, "wallet").filter(|w| !w.is_null()).or_else(|| invoke_inst(rt, p, "get_wallet", &mut []).ok());
        let mut cur: i32 = req.num("currency").unwrap_or(0.0) as i32;
        let coins = |w: Option<Ptr>| {
            let mut c: i32 = 0;
            w.and_then(|w| invoke_inst(rt, w, "GetCurrency", &mut [&mut c as *mut i32 as *mut c_void]).ok()).and_then(|b| rt.unbox::<i32>(b))
        };
        let n0 = coins(before);
        let r = invoke_inst(rt, p, "TryDropCurrency", &mut [&mut cur as *mut i32 as *mut c_void]);
        let n1 = coins(before);
        info!("coop: drop currency {cur}: {r:?} (wallet {n0:?} -> {n1:?})");
        match r {
            Ok(_) => Json::obj().with("dropped", true).with("wallet_before", n0).with("wallet_after", n1),
            Err(e) => err(e),
        }
    }
}

/// `objects {class}`: live objects of an Assembly-CSharp class, with their x (sorted).
fn cmd_objects(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    let Some(class) = req.str("class") else { return err("need class") };
    unsafe {
        let Some(k) = rt.class(ACS, "", class) else { return err(format!("{class} not found")) };
        let Some(t) = rt.type_object(k) else { return err("type object") };
        let Some(ok) = rt.class("UnityEngine.CoreModule.dll", "UnityEngine", "Object") else { return err("UnityEngine.Object") };
        let Some(m) = rt.methods_named(ok, "FindObjectsOfType", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)) else { return err("FindObjectsOfType(Type) not found") };
        let arr = match rt.invoke(m, std::ptr::null_mut(), &mut [t]) {
            Ok(a) if !a.is_null() => a,
            Ok(_) => return err("null array"),
            Err(e) => return err(e),
        };
        let len = (rt.api.il2cpp_array_length)(arr) as usize;
        let mut xs: Vec<f64> = Vec::new();
        for i in 0..len.min(500) {
            let o = *((arr as usize + 0x20 + i * 8) as *const Ptr);
            if let Some(x) = pos_x(rt, o) {
                xs.push((x as f64 * 100.0).round() / 100.0);
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        Json::obj().with("class", class).with("count", len).with("xs", xs.into_iter().map(Json::from).collect::<Vec<_>>())
    }
}

fn cmd_timescale(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let v = req.num("v").unwrap_or(1.0).clamp(0.0, 20.0) as f32;
    unsafe {
        let Some(p) = s.rt.icall("UnityEngine.Time::set_timeScale") else { return err("Time::set_timeScale icall not found") };
        let f: unsafe extern "C" fn(f32) = std::mem::transmute(p);
        f(v);
    }
    info!("coop: Time.timeScale = {v}");
    Json::obj().with("time_scale", v as f64)
}

// --- net / status

fn cmd_net(_: &Json) -> Json {
    let g = lock(&NET);
    let hits: Vec<Json> = HIT_NAMES.iter().zip(HOOK_HITS.iter()).map(|(n, c)| Json::obj().with("name", *n).with("calls", c.load(Ordering::Relaxed))).collect();
    let mut j = Json::obj().with("hooks_installed", INSTALLED.load(Ordering::Relaxed)).with("active", ACTIVE.load(Ordering::Relaxed)).with("hook_hits", hits).with("capture_lines", CAP_LINES.load(Ordering::Relaxed));
    if let Some(n) = g.as_ref() {
        let (mode, peers) = match &n.sess {
            Sess::Host(h) => (
                "host",
                h.peers().iter().map(|p| Json::obj().with("peer", p.peer).with("name", p.name.clone()).with("caught_up", p.caught_up).with("rtt_ms", p.rtt_ms)).collect::<Vec<_>>(),
            ),
            Sess::Client(c) => ("client", vec![Json::obj().with("state", format!("{:?}", c.state())).with("peer_id", c.peer_id()).with("rtt_ms", c.rtt_ms())]),
        };
        j.set("mode", mode);
        j.set("port", n.port);
        j.set("peers", peers);
        j.set("accepted", n.accepted.iter().map(|p| Json::from(*p)).collect::<Vec<_>>());
        j.set("inbox", n.inbox.len());
        j.set(
            "stats",
            Json::obj()
                .with("pkts_out", n.stats.pkts_out)
                .with("bytes_out", n.stats.bytes_out)
                .with("pkts_in", n.stats.pkts_in)
                .with("bytes_in", n.stats.bytes_in)
                .with("send_errors", n.stats.send_errors)
                .with("violations", n.stats.violations)
                .with("oversize_reads", n.stats.oversize_reads),
        );
        j.set("events", n.events.iter().map(|e| Json::from(e.clone())).collect::<Vec<_>>());
        j.set("lobby_entered", LOBBY_ENTERED.load(Ordering::Relaxed));
        j.set("local", local_json(n));
        j.set("np", crate::nplayer::net_json(n));
        j.set("packs", n.packs.status_json());
    }
    j
}

/// Two copies per PC: the transport wrapper's state.
fn local_json(n: &Net) -> Json {
    let t = match &n.sess {
        Sess::Host(h) => h.transport(),
        Sess::Client(c) => c.transport(),
    };
    let st = t.stats();
    let subs: Vec<Json> = t.sub_peers().iter().map(|(v, c, s)| Json::obj().with("conn", format!("0x{v:08x}")).with("link_conn", *c).with("sub", *s)).collect();
    Json::obj()
        .with("transport", t.kind())
        .with("listener", t.local_desc().to_string())
        .with("local_peers", t.local_peers())
        .with("forward_port", n.fwd_port)
        .with("forwarding", n.fwd_opened)
        .with("auto_join", n.auto)
        .with("second_copy", crate::second_copy())
        .with("sub_peers", subs)
        .with(
            "stats",
            Json::obj()
                .with("subs_opened", st.subs_opened)
                .with("subs_closed", st.subs_closed)
                .with("subs_refused", st.subs_refused)
                .with("local_direct_opened", st.local_direct_opened)
                .with("fwd_msgs_up", st.fwd_msgs_up)
                .with("fwd_bytes_up", st.fwd_bytes_up)
                .with("fwd_msgs_down", st.fwd_msgs_down)
                .with("fwd_bytes_down", st.fwd_bytes_down)
                .with("dropped_closed_sub", st.dropped_closed_sub)
                .with("dropped_oversize", st.dropped_oversize)
                .with("dropped_unexpected", st.dropped_unexpected),
        )
}

/// Extra fields for `status` (main thread): router flags, joinAvailable, monarch positions.
pub unsafe fn status_json(rt: &Runtime) -> Json {
    let mut j = Json::obj();
    if let Some(r) = router(rt) {
        let mut f = Json::obj();
        for name in ["isHost", "isClient", "host_hasClientConnected", "host_hasClientCaughtUp", "client_hasCaughtUp"] {
            f.set(name, get_bool(rt, r, name));
        }
        j.set("router", f);
    }
    let boss = static_obj(rt, "NetworkBigBoss", "get_Instance");
    j.set("join_available", boss.and_then(|_| crate::nplayer::join_available(rt)));
    j.set("joinable", crate::joinable::status_json(rt));
    let mut pos = Json::obj();
    for (name, two) in [("p1_x", false), ("p2_x", true)] {
        pos.set(name, player(rt, two).and_then(|p| pos_x(rt, p)).map(|x| x as f64));
    }
    j.set("positions", pos);
    // M4: every player by global slot (host 0, first client 1, later clients 2..).
    j.set("players", crate::nplayer::players_json(rt));
    j.set("time_scale", rt.icall("UnityEngine.Time::get_timeScale").map(|p| std::mem::transmute::<*const c_void, unsafe extern "C" fn() -> f32>(p)() as f64));
    let g = lock(&NET);
    if let Some(n) = g.as_ref() {
        j.set("kmp_mode", match n.sess {
            Sess::Host(_) => "host",
            Sess::Client(_) => "client",
        });
        if let Sess::Client(c) = &n.sess {
            j.set("kmp_client_state", format!("{:?}", c.state()));
            j.set("kmp_joined", c.state() == ClientState::Joined);
        }
        if let Sess::Host(h) = &n.sess {
            j.set("kmp_peers", h.peers().len());
            j.set("caught_up_peers", n.np.caught.len());
            j.set("joining", n.np.joining);
        }
        j.set("my_slot", n.np.my_slot.map(|s| s as i32));
        j.set("kmp_violations", n.stats.violations);
    }
    drop(g);
    // R7: which mods each peer runs (host) or the host runs (client), with the differences.
    j.set("mods", crate::modnet::status_json());
    // Content packs: the host's offer and each joiner's sync, or what this joiner received.
    j.set("packs", lock(&NET).as_ref().map(|n| n.packs.status_json()));
    j
}

/// Main-thread work, from the pump.
pub unsafe fn tick(rt: &Runtime) {
    if !INSTALLED.load(Ordering::Relaxed) {
        return;
    }
    tick_newgame(rt);
    if ACTIVE.load(Ordering::Relaxed) {
        let host = matches!(lock(&NET).as_ref().map(|n| &n.sess), Some(Sess::Host(_)));
        if host {
            tick_host(rt);
        } else {
            crate::packnet::tick_client();
            tick_client(rt);
            crate::nplayer::tick_client(rt);
        }
    }
    tick_move(rt);
    crate::steam_session::tick(rt);
    tick_refused_join(rt);
    tick_local_background(rt);
    tick_forward_open(rt);
    if crate::second_copy() {
        tick_auto_newgame(rt);
        tick_autojoin(rt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha_bytes_needs_a_full_hash() {
        let hex = "4ab99cf565637f1064fd63eb387028311583bfed9a78db4398068d7aa62f2c71";
        let h = sha_bytes(hex).unwrap();
        assert_eq!((h[0], h[31]), (0x4a, 0x71));
        assert!(sha_bytes("").is_none());
        assert!(sha_bytes(&hex[..62]).is_none());
        assert!(sha_bytes(&("zz".to_string() + &hex[2..])).is_none());
    }

    #[test]
    fn synthetic_ids_round_trip_and_never_match_real_ones() {
        assert_eq!(peer_of(fake_user(1)), Some(1));
        assert_eq!(peer_of(fake_user(7)), Some(7));
        assert_eq!(peer_of(FAKE_USER_BASE), None);
        assert_eq!(peer_of(0x0110_0001_04B3_A990), None); // a real-looking account id
        assert!(is_fake(FAKE_LOBBY));
        assert!(!is_fake(0));
    }

    #[test]
    fn lobby_enter_waits_for_its_turn_in_n_player_sessions() {
        assert!(!lobby_enter_ready(false, false, false));
        assert!(lobby_enter_ready(true, false, false), "2-player session: enter at the welcome");
        assert!(!lobby_enter_ready(true, true, false), "N-player: not our turn yet");
        assert!(lobby_enter_ready(true, true, true));
    }

    #[test]
    fn host_hands_out_one_join_turn_at_a_time() {
        // Nobody waiting / host busy: nothing.
        assert_eq!(next_go(&[], false, None, 0), None);
        assert_eq!(next_go(&[3, 4], true, None, 0), None);
        // Idle: the first in line.
        assert_eq!(next_go(&[3, 4], false, None, 0), Some(3));
        // 3 was told and has not connected yet: wait, even if the host looks idle.
        assert_eq!(next_go(&[3, 4], false, Some((3, 0)), GO_TIMEOUT_MS - 1), None);
        // 3 connected (no longer waiting) and its join is done: 4's turn.
        assert_eq!(next_go(&[4], false, Some((3, 0)), 5000), Some(4));
        // 3 never connected: after the timeout the next one goes; 3 alone gets it again.
        assert_eq!(next_go(&[3, 4], false, Some((3, 0)), GO_TIMEOUT_MS), Some(4));
        assert_eq!(next_go(&[3], false, Some((3, 0)), GO_TIMEOUT_MS), Some(3));
        // A told peer that left frees the turn.
        assert_eq!(next_go(&[4], false, Some((3, 0)), 1), Some(4));
    }

    #[test]
    fn auto_join_steps() {
        use ClientState::*;
        let ready = 1000;
        let t = ready + AUTO_SETTLE_MS;
        // No session, game running long enough, due: join.
        assert_eq!(auto_step(47390, None, false, true, t, 0, ready), AutoStep::Join);
        // Not yet settled, not running, port off, or not due: wait.
        assert_eq!(auto_step(47390, None, false, true, t - 1, 0, ready), AutoStep::Wait);
        assert_eq!(auto_step(47390, None, false, false, t, 0, ready), AutoStep::Wait);
        assert_eq!(auto_step(0, None, false, true, t, 0, ready), AutoStep::Wait);
        assert_eq!(auto_step(47390, None, false, true, t, t + 1, ready), AutoStep::Wait);
        assert_eq!(auto_step(47390, None, false, true, t, 0, 0), AutoStep::Wait);
        // A try that failed before the game joined is dropped; a manual (ctl) session is not.
        assert_eq!(auto_step(47390, Some((Closed, true)), false, true, t, 0, ready), AutoStep::DropFailed);
        assert_eq!(auto_step(47390, Some((Closed, false)), false, true, t, 0, ready), AutoStep::Wait);
        // Ended while in the joined world: leave the game (then rejoin after the pause).
        assert_eq!(auto_step(47390, Some((Closed, true)), true, true, t, 0, ready), AutoStep::LeaveGame);
        // A live session: nothing to do.
        assert_eq!(auto_step(47390, Some((Joined, true)), true, true, t, 0, ready), AutoStep::Wait);
        assert_eq!(auto_step(47390, Some((Handshaking, true)), false, true, t, 0, ready), AutoStep::Wait);
    }

    #[test]
    fn frame_prefixes_channel() {
        assert_eq!(frame(0, &[1, 2]), vec![0, 1, 2]);
        assert_eq!(frame(300, &[]), vec![255]);
    }
}
