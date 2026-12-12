//! Core mod channel over the kmp-net session (docs/design/ECOSYSTEM.md 2.5 and R7).
//!
//! - **Mods in the handshake.** Every peer sends the mods it runs (id, version, sorted by id) and
//!   their sha256 in HELLO (client) or WELCOME (host). The host logs each peer's list against its
//!   own, and `mods` / `status` show them. A joiner whose list differs (ids or versions; a mod that
//!   is installed but off is not in the list, so it counts as missing; the debug mod is never in
//!   it, nor is `content`: content packs are checked on their own after WELCOME, packnet.rs) is **refused** at the kmp handshake (`ModsMismatch`, Stephen 2026-12-12) with the
//!   differences by name; the refused player sees them in the game's dialog. The last refusals
//!   stay in `mods.net.refused` after the session is gone.
//! - **Mod messages.** Two kmp-net kinds carry `mod id str | body`: `MOD_STATE` (latest value,
//!   unreliable, host -> clients) and `MOD_RELIABLE` (ordered, both ways). The network thread files
//!   them here; a mod reads them from `on_tick` on the main thread with [`latest_state`] and
//!   [`take_reliable`]. A message for a mod that is not on here is dropped and counted, never a
//!   session violation (that would kick peers with other mod lists by the back door).
//! - Sends ([`send_state`], [`send_reliable`]) take the session lock briefly; callers must not
//!   hold their own locks that the network thread could want.

use crate::coop::{self, lock, Sess};
use crate::json::Json;
use kmp_net::wire::{self, kind, ModEntry, ModList};
use kmp_net::{PeerId, SessionError, Target};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Reliable messages kept per mod until it reads them; past this the oldest go (and are counted).
const RELIABLE_QUEUE: usize = 256;

// ------------------------------------------------------------------ mods list (pure parts)

/// The handshake list of `(id, version)` pairs: sorted by id, hash = sha256 over
/// `id \0 version \n` for each, in that order.
pub fn mod_list(mut mods: Vec<(String, String)>, sha: impl Fn(&[u8]) -> [u8; 32]) -> ModList {
    mods.sort();
    mods.dedup();
    let mut buf = Vec::new();
    for (id, v) in &mods {
        buf.extend_from_slice(id.as_bytes());
        buf.push(0);
        buf.extend_from_slice(v.as_bytes());
        buf.push(b'\n');
    }
    ModList { hash: sha(&buf), mods: mods.into_iter().map(|(id, version)| ModEntry { id, version }).collect() }
}

pub fn hex8(h: &[u8; 32]) -> String {
    h[..4].iter().map(|b| format!("{b:02x}")).collect()
}

/// What differs between `mine` and `theirs`, by name: mods only I run, mods only they run, and
/// mods we both run in different versions (`id mine->theirs`). All empty = same list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    pub only_mine: Vec<String>,
    pub only_theirs: Vec<String>,
    pub versions: Vec<String>,
}

impl Diff {
    pub fn same(&self) -> bool {
        self.only_mine.is_empty() && self.only_theirs.is_empty() && self.versions.is_empty()
    }
    pub fn text(&self, theirs_label: &str) -> String {
        if self.same() {
            return "same mods".into();
        }
        let mut parts = Vec::new();
        if !self.only_mine.is_empty() {
            parts.push(format!("missing on {theirs_label}: {}", self.only_mine.join(", ")));
        }
        if !self.only_theirs.is_empty() {
            parts.push(format!("only on {theirs_label}: {}", self.only_theirs.join(", ")));
        }
        if !self.versions.is_empty() {
            parts.push(format!("versions: {}", self.versions.join(", ")));
        }
        parts.join("; ")
    }
    fn json(&self) -> Json {
        let strs = |v: &[String]| v.iter().map(|s| Json::from(s.as_str())).collect::<Vec<Json>>();
        Json::obj().with("same", self.same()).with("only_mine", strs(&self.only_mine)).with("only_theirs", strs(&self.only_theirs)).with("versions", strs(&self.versions))
    }
}

pub fn diff(mine: &ModList, theirs: &ModList) -> Diff {
    let m: BTreeMap<&str, &str> = mine.mods.iter().map(|e| (e.id.as_str(), e.version.as_str())).collect();
    let t: BTreeMap<&str, &str> = theirs.mods.iter().map(|e| (e.id.as_str(), e.version.as_str())).collect();
    let mut d = Diff::default();
    for (id, v) in &m {
        match t.get(id) {
            None => d.only_mine.push(id.to_string()),
            Some(tv) if tv != v => d.versions.push(format!("{id} {v}->{tv}")),
            _ => {}
        }
    }
    d.only_theirs = t.keys().filter(|id| !m.contains_key(*id)).map(|s| s.to_string()).collect();
    d
}

fn list_text(l: &ModList) -> String {
    if l.mods.is_empty() {
        return "none".into();
    }
    l.mods.iter().map(|e| format!("{} {}", e.id, e.version)).collect::<Vec<_>>().join(", ")
}

fn list_json(l: &ModList) -> Json {
    Json::obj().with("hash", l.hash.iter().map(|b| format!("{b:02x}")).collect::<String>()).with("mods", l.mods.iter().map(|e| Json::obj().with("id", e.id.as_str()).with("version", e.version.as_str())).collect::<Vec<_>>())
}

/// This game's list: every mod that is on and takes part in the handshake (`Mod::in_handshake`).
pub fn local_list() -> ModList {
    let mods = crate::mods::handshake_mods().into_iter().map(|(i, v)| (i.to_string(), v.to_string())).collect();
    mod_list(mods, |b| crate::builds::sha256_bytes(b).unwrap_or([0; 32]))
}

static MINE: Mutex<Option<ModList>> = Mutex::new(None);

/// Builds our list now (the kmp identity of a new session) and keeps it for the logs.
pub fn set_mine() -> ModList {
    let l = local_list();
    *lock(&MINE) = Some(l.clone());
    l
}

/// Our list as last sent in a handshake (built now if no session started yet).
pub fn mine() -> ModList {
    lock(&MINE).clone().unwrap_or_else(local_list)
}

// ------------------------------------------------------------------ refusals (kept past the session)

/// One mods refusal: on the host, a joiner it refused; on a client, the host refusing us.
#[derive(Clone, Debug)]
struct Refusal {
    at_ms: u64,
    /// Host: the joiner's name. Client: "host".
    who: String,
    diff: wire::ModsDiff,
    /// Client: the line shown to the player.
    message: String,
}

static REFUSED: Mutex<Vec<Refusal>> = Mutex::new(Vec::new());
const REFUSED_KEEP: usize = 8;

fn keep_refusal(r: Refusal) {
    let mut g = lock(&REFUSED);
    g.push(r);
    let n = g.len();
    if n > REFUSED_KEEP {
        g.drain(..n - REFUSED_KEEP);
    }
}

/// The host's diff told from one side: `only_host` / `only_client` named for this game.
pub fn refusal_text(d: &wire::ModsDiff, host_side: bool) -> String {
    let mut parts = Vec::new();
    let (mine, theirs) = if host_side { (&d.only_host, &d.only_client) } else { (&d.only_client, &d.only_host) };
    if !mine.is_empty() {
        parts.push(format!("only here: {}", mine.join(", ")));
    }
    if !theirs.is_empty() {
        parts.push(format!("only on the {}: {}", if host_side { "joiner" } else { "host" }, theirs.join(", ")));
    }
    if !d.versions.is_empty() {
        parts.push(format!("versions (host/joiner): {}", d.versions.iter().map(|(i, a, b)| format!("{i} {a}/{b}")).collect::<Vec<_>>().join(", ")));
    }
    if d.more > 0 {
        parts.push(format!("+{} more", d.more));
    }
    parts.join("; ")
}

/// Host, network thread: a joiner was refused for its mods (`detail` = the encoded diff).
pub fn on_refused_joiner(name: &str, detail: &str) -> String {
    let diff = wire::ModsDiff::decode(detail);
    let line = format!("REFUSED joiner '{name}': mods differ ({})", refusal_text(&diff, true));
    keep_refusal(Refusal { at_ms: crate::win::tick_ms(), who: name.to_string(), diff, message: String::new() });
    line
}

/// Client: the host refused us for our mods. Returns the line for the player.
pub fn on_refused_by_host(detail: &str) -> String {
    let diff = wire::ModsDiff::decode(detail);
    let message = kmp_net::steam_lobby::mods_message(&diff);
    info!("modnet: the host refused this game: mods differ ({}); shown: {message}", refusal_text(&diff, false));
    keep_refusal(Refusal { at_ms: crate::win::tick_ms(), who: "host".into(), diff, message: message.clone() });
    message
}

fn refusals_json() -> Vec<Json> {
    let now = crate::win::tick_ms();
    let strs = |v: &[String]| v.iter().map(|s| Json::from(s.as_str())).collect::<Vec<Json>>();
    lock(&REFUSED)
        .iter()
        .rev()
        .map(|r| {
            Json::obj()
                .with("who", r.who.as_str())
                .with("age_ms", now.saturating_sub(r.at_ms))
                .with("only_host", strs(&r.diff.only_host))
                .with("only_joiner", strs(&r.diff.only_client))
                .with("versions", r.diff.versions.iter().map(|(i, a, b)| Json::obj().with("id", i.as_str()).with("host", a.as_str()).with("joiner", b.as_str())).collect::<Vec<_>>())
                .with("more", r.diff.more)
                .with("message", r.message.as_str())
        })
        .collect()
}

// ------------------------------------------------------------------ inbox (network thread -> mods)

#[derive(Default)]
struct Inbox {
    /// Latest MOD_STATE per mod: (origin, body, arrival ms).
    state: HashMap<String, (PeerId, Vec<u8>, u64)>,
    reliable: HashMap<String, VecDeque<(PeerId, Vec<u8>)>>,
    /// Host: each peer's list from HELLO. Client: the host's list from WELCOME (peer 1).
    peers: BTreeMap<PeerId, (String, ModList)>,
}

static IN: Mutex<Option<Inbox>> = Mutex::new(None);

#[derive(Default)]
struct Counters {
    recv_state: AtomicU64,
    recv_reliable: AtomicU64,
    sent_state: AtomicU64,
    sent_reliable: AtomicU64,
    send_errors: AtomicU64,
    dropped_not_on: AtomicU64,
    dropped_malformed: AtomicU64,
    dropped_queue_full: AtomicU64,
}

static C: Counters = Counters {
    recv_state: AtomicU64::new(0),
    recv_reliable: AtomicU64::new(0),
    sent_state: AtomicU64::new(0),
    sent_reliable: AtomicU64::new(0),
    send_errors: AtomicU64::new(0),
    dropped_not_on: AtomicU64::new(0),
    dropped_malformed: AtomicU64::new(0),
    dropped_queue_full: AtomicU64::new(0),
};

/// Bumped when a peer joins (host) or when this client is welcomed: a mod that publishes state
/// sends at once when it changes, so a newcomer does not wait for the next periodic send.
static JOIN_GEN: AtomicU64 = AtomicU64::new(0);

fn with_in<R>(f: impl FnOnce(&mut Inbox) -> R) -> R {
    let mut g = lock(&IN);
    f(g.get_or_insert_with(Inbox::default))
}

/// Network thread: a MOD_STATE / MOD_RELIABLE message from `origin`.
pub fn on_message(origin: PeerId, k: u8, payload: &[u8]) {
    file_message(origin, k, payload, crate::mods::is_on)
}

/// [`on_message`] with the "is this mod on here" test passed in (unit tests).
fn file_message(origin: PeerId, k: u8, payload: &[u8], is_on: impl Fn(&str) -> bool) {
    let Ok((id, body)) = wire::decode_mod_msg(payload) else {
        C.dropped_malformed.fetch_add(1, Ordering::Relaxed);
        return;
    };
    if !is_on(&id) {
        C.dropped_not_on.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let now = crate::win::tick_ms();
    with_in(|i| match k {
        kind::MOD_STATE => {
            C.recv_state.fetch_add(1, Ordering::Relaxed);
            i.state.insert(id, (origin, body.to_vec(), now));
        }
        _ => {
            C.recv_reliable.fetch_add(1, Ordering::Relaxed);
            let q = i.reliable.entry(id).or_default();
            if q.len() >= RELIABLE_QUEUE {
                q.pop_front();
                C.dropped_queue_full.fetch_add(1, Ordering::Relaxed);
            }
            q.push_back((origin, body.to_vec()));
        }
    })
}

/// Host, network thread: a peer joined with this mods list. Logs it against ours.
pub fn on_peer_joined(peer: PeerId, name: &str, mods: &ModList) -> String {
    let d = diff(&mine(), mods);
    let line = format!("peer {peer} ({name}) mods [{}] hash {}: {}", list_text(mods), hex8(&mods.hash), d.text(&format!("peer {peer}")));
    with_in(|i| {
        i.peers.insert(peer, (name.to_string(), mods.clone()));
    });
    JOIN_GEN.fetch_add(1, Ordering::AcqRel);
    line
}

/// Host: the joined peers' names.
pub fn peer_names() -> BTreeMap<PeerId, String> {
    with_in(|i| i.peers.iter().map(|(p, (n, _))| (*p, n.clone())).collect())
}

/// Host: a peer left.
pub fn on_peer_left(peer: PeerId) {
    with_in(|i| {
        i.peers.remove(&peer);
    });
}

/// Client, network thread: welcomed by a host that runs these mods.
pub fn on_welcomed(host_mods: &ModList) -> String {
    let d = diff(&mine(), host_mods);
    with_in(|i| {
        i.peers.clear();
        i.peers.insert(kmp_net::HOST_PEER, ("host".into(), host_mods.clone()));
    });
    JOIN_GEN.fetch_add(1, Ordering::AcqRel);
    format!("host mods [{}] hash {}: {}", list_text(host_mods), hex8(&host_mods.hash), d.text("the host"))
}

/// The session ended: forget everything received.
pub fn reset() {
    *lock(&IN) = None;
}

pub fn join_gen() -> u64 {
    JOIN_GEN.load(Ordering::Acquire)
}

// ------------------------------------------------------------------ mod API

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// No kmp session.
    None,
    Host,
    Client,
}

pub fn role() -> Role {
    match lock(&coop::NET).as_ref().map(|n| &n.sess) {
        Some(Sess::Host(_)) => Role::Host,
        Some(Sess::Client(_)) => Role::Client,
        None => Role::None,
    }
}

/// The latest MOD_STATE body for `mod_id` and its age in ms.
pub fn latest_state(mod_id: &str) -> Option<(Vec<u8>, u64)> {
    let now = crate::win::tick_ms();
    with_in(|i| i.state.get(mod_id).map(|(_, b, at)| (b.clone(), now.saturating_sub(*at))))
}

/// Every MOD_RELIABLE message for `mod_id` since the last call, in order, with its origin.
pub fn take_reliable(mod_id: &str) -> Vec<(PeerId, Vec<u8>)> {
    with_in(|i| i.reliable.get_mut(mod_id).map(|q| q.drain(..).collect()).unwrap_or_default())
}

/// Host: sends `body` as `mod_id`'s latest state to every joined client. Returns the number of
/// peers it went to (0 with no session or when not the host).
pub fn send_state(mod_id: &str, body: &[u8]) -> Result<usize, SessionError> {
    let payload = wire::encode_mod_msg(mod_id, body);
    let mut g = lock(&coop::NET);
    let Some(Sess::Host(h)) = g.as_mut().map(|n| &mut n.sess) else { return Ok(0) };
    let r = h.send(Target::Joined, kind::MOD_STATE, &payload);
    drop(g);
    count_send(&r, &C.sent_state);
    r
}

/// Sends `body` on `mod_id`'s reliable channel: from the host to `to` (None = every joined
/// client), from a client always to the host (`to` ignored).
pub fn send_reliable(mod_id: &str, to: Option<PeerId>, body: &[u8]) -> Result<usize, SessionError> {
    let payload = wire::encode_mod_msg(mod_id, body);
    let mut g = lock(&coop::NET);
    let r = match g.as_mut().map(|n| &mut n.sess) {
        Some(Sess::Host(h)) => h.send(to.map(Target::One).unwrap_or(Target::Joined), kind::MOD_RELIABLE, &payload),
        Some(Sess::Client(c)) => c.send(kind::MOD_RELIABLE, &payload).map(|_| 1),
        None => Ok(0),
    };
    drop(g);
    count_send(&r, &C.sent_reliable);
    r
}

fn count_send(r: &Result<usize, SessionError>, ok: &AtomicU64) {
    match r {
        Ok(n) if *n > 0 => {
            ok.fetch_add(1, Ordering::Relaxed);
        }
        Ok(_) => {}
        Err(_) => {
            C.send_errors.fetch_add(1, Ordering::Relaxed);
        }
    }
}

// ------------------------------------------------------------------ status

/// `mods` / `status`: our handshake list, each peer's (host) or the host's (client) with the
/// differences by name, and the channel counters.
pub fn status_json() -> Json {
    let mine = mine();
    let peers: Vec<Json> = with_in(|i| {
        i.peers
            .iter()
            .map(|(p, (name, l))| Json::obj().with("peer", *p as i64).with("name", name.as_str()).with("list", list_json(l)).with("same_hash", l.hash == mine.hash).with("diff", diff(&mine, l).json()))
            .collect()
    });
    let counters = Json::obj()
        .with("recv_state", C.recv_state.load(Ordering::Relaxed))
        .with("recv_reliable", C.recv_reliable.load(Ordering::Relaxed))
        .with("sent_state", C.sent_state.load(Ordering::Relaxed))
        .with("sent_reliable", C.sent_reliable.load(Ordering::Relaxed))
        .with("send_errors", C.send_errors.load(Ordering::Relaxed))
        .with("dropped_not_on", C.dropped_not_on.load(Ordering::Relaxed))
        .with("dropped_malformed", C.dropped_malformed.load(Ordering::Relaxed))
        .with("dropped_queue_full", C.dropped_queue_full.load(Ordering::Relaxed));
    let states: Vec<Json> = with_in(|i| {
        let now = crate::win::tick_ms();
        let mut ids: Vec<&String> = i.state.keys().collect();
        ids.sort();
        ids.into_iter()
            .map(|id| {
                let (o, b, at) = &i.state[id];
                Json::obj().with("mod", id.as_str()).with("from", *o as i64).with("bytes", b.len()).with("age_ms", now.saturating_sub(*at))
            })
            .collect::<Vec<Json>>()
    });
    Json::obj()
        .with("role", format!("{:?}", role()).to_lowercase())
        .with("mine", list_json(&mine))
        .with("peers", peers)
        .with("states", states)
        .with("counters", counters)
        .with("refused", refusals_json())
        .with("policy", "refuse: a joiner whose mods list (ids and versions; a mod turned off counts as missing; debug and content excluded) differs from the host's is refused at the kmp handshake; content packs (id + sha256) are matched after the welcome, the host sending what the joiner lacks, and a set that cannot match is refused the same way (status.coop.packs)")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_sha(b: &[u8]) -> [u8; 32] {
        let mut h = [0u8; 32];
        for (i, x) in b.iter().enumerate() {
            h[i % 32] ^= x.wrapping_add(i as u8);
        }
        h
    }

    fn l(v: &[(&str, &str)]) -> ModList {
        mod_list(v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), fake_sha)
    }

    #[test]
    fn list_is_sorted_and_hash_ignores_order() {
        let a = l(&[("riders", "0.2.0"), ("counter", "0.2.0"), ("multiplayer", "0.2.0")]);
        let b = l(&[("multiplayer", "0.2.0"), ("riders", "0.2.0"), ("counter", "0.2.0")]);
        assert_eq!(a, b);
        assert_eq!(a.mods.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["counter", "multiplayer", "riders"]);
        assert_ne!(a.hash, l(&[("counter", "0.2.1"), ("multiplayer", "0.2.0"), ("riders", "0.2.0")]).hash);
        // Real sha256 over the same bytes on both sides.
        let real = mod_list(vec![("a".into(), "1".into())], |b| crate::builds::sha256_bytes(b).unwrap());
        assert_eq!(real.hash, crate::builds::sha256_bytes(b"a\x001\n").unwrap());
    }

    #[test]
    fn diff_names_what_differs() {
        let host = l(&[("counter", "0.2.0"), ("multiplayer", "0.2.0"), ("riders", "0.2.0")]);
        let peer = l(&[("multiplayer", "0.2.0"), ("riders", "0.3.0"), ("extra", "1.0")]);
        let d = diff(&host, &peer);
        assert_eq!(d, Diff { only_mine: vec!["counter".into()], only_theirs: vec!["extra".into()], versions: vec!["riders 0.2.0->0.3.0".into()] });
        assert_eq!(d.text("peer 3"), "missing on peer 3: counter; only on peer 3: extra; versions: riders 0.2.0->0.3.0");
        assert!(diff(&host, &host).same());
        assert_eq!(diff(&host, &host).text("x"), "same mods");
    }

    #[test]
    fn messages_for_mods_that_are_off_are_dropped_and_counted() {
        let before = C.dropped_not_on.load(Ordering::Relaxed);
        on_message(2, kind::MOD_STATE, &wire::encode_mod_msg("no-such-mod", b"x"));
        assert_eq!(C.dropped_not_on.load(Ordering::Relaxed), before + 1);
        assert!(latest_state("no-such-mod").is_none());
        let bad = C.dropped_malformed.load(Ordering::Relaxed);
        on_message(2, kind::MOD_RELIABLE, &[9]);
        assert_eq!(C.dropped_malformed.load(Ordering::Relaxed), bad + 1);
    }

    #[test]
    fn messages_for_mods_that_are_on_reach_the_mod() {
        let on = |id: &str| id.starts_with("t-on-");
        // MOD_STATE keeps only the latest body per mod.
        file_message(1, kind::MOD_STATE, &wire::encode_mod_msg("t-on-state", b"old"), on);
        file_message(1, kind::MOD_STATE, &wire::encode_mod_msg("t-on-state", b"new"), on);
        let (b, age) = latest_state("t-on-state").unwrap();
        assert_eq!(b, b"new");
        assert!(age < 60_000);
        // MOD_RELIABLE: every message, in order, with its origin; drained by take_reliable.
        for i in 0..3u8 {
            file_message(2 + i as PeerId % 2, kind::MOD_RELIABLE, &wire::encode_mod_msg("t-on-rel", &[i]), on);
        }
        assert_eq!(take_reliable("t-on-rel"), vec![(2, vec![0]), (3, vec![1]), (2, vec![2])]);
        assert!(take_reliable("t-on-rel").is_empty());
        // A full queue drops the oldest and counts it.
        let full = C.dropped_queue_full.load(Ordering::Relaxed);
        for i in 0..(RELIABLE_QUEUE + 2) {
            file_message(2, kind::MOD_RELIABLE, &wire::encode_mod_msg("t-on-full", &(i as u32).to_le_bytes()), on);
        }
        assert_eq!(C.dropped_queue_full.load(Ordering::Relaxed), full + 2);
        let q = take_reliable("t-on-full");
        assert_eq!(q.len(), RELIABLE_QUEUE);
        assert_eq!(q[0].1, 2u32.to_le_bytes());
    }
}
