//! The host sends its content packs to joiners (Stephen 2026-12-12; ECOSYSTEM §5 Q3, mod 7;
//! docs/design/PACKS.md section 8). Data only, never code.
//!
//! Runs in the core on the kmp mod channel (`MOD_RELIABLE`, reserved id [`CHANNEL`], which no mod
//! can have), after the kmp WELCOME and before the game join:
//! 1. host -> joiner `OFFER`: every `client_required` pack it runs (id, version, sha256 of the
//!    canonical bundle, size). Sent to every joiner, also when empty.
//! 2. The joiner compares with its own installed `client_required` packs. A pack of its own the
//!    host does not run, a pack over the size caps, or `content` turned off while the host offers
//!    packs: `FAIL`, and the host refuses it with `ModsMismatch` (the same dialog as the mods check).
//!    A pack it has with the same hash is used as is ("local"); any other is requested (`REQ`).
//! 3. host -> joiner `CHUNK`s of [`CHUNK`] bytes, at most [`WINDOW`] unacknowledged (`ACK`), so a
//!    transport send buffer never overflows (a failed reliable send drops the peer).
//! 4. The joiner checks the size against the offer as bytes arrive, then the sha256, then every
//!    rule a pack on disk meets (packfiles.rs), writes it to the per-session cache
//!    `<mod home>/session-packs/<id>/` (outside every pack folder, never over the player's own
//!    packs, emptied at the next session), reads it back from disk under the same rules and parses
//!    it with the loader's own pack reader. Then `DONE` with (id, hash) of every pack it now runs.
//! 5. The host compares `DONE` with its offer: equal -> `OK` and the peer may join the game (OP_GO,
//!    `STEAM_CONNECT`); anything else, a `FAIL`, a malformed message or no `DONE` within
//!    [`SYNC_TIMEOUT_MS`] -> kick with `ModsMismatch`. The joiner enters the game's lobby only after
//!    `OK` (it arrives on the same channel after `DONE`; `STEAM_CONNECT` travels on another).
//!
//! The received packs are loaded for the session (content.rs `set_session`, shown in
//! `content.packs` and `status.coop.packs`) and stay inert like all content in a session.
//!
//! Threads: the state machines live in the session's `Net` (coop.rs) and run on the network thread
//! under the `NET` lock, with no disk IO. The joiner's cache write and read-back run on the main
//! thread ([`tick_client`]) with the lock released.

use crate::content::SessionPack;
use crate::json::Json;
use kmp_net::wire::ModsDiff;
use kmp_net::PeerId;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

/// Mod-channel id of the pack sync: a colon can never be in a mod id.
pub const CHANNEL: &str = "core:packs";
pub const CHUNK: usize = 32 * 1024;
/// Most unacknowledged chunks per transfer.
pub const WINDOW: usize = 4;
pub const MAX_OFFERS: usize = 32;
/// Most bytes a joiner downloads in one session.
pub const MAX_SESSION_BYTES: usize = 16 << 20;
/// A joiner that has not finished the sync by then is refused.
pub const SYNC_TIMEOUT_MS: u64 = 120_000;
/// A joiner welcomed by a host that sends no offer by then (a loader build without the pack
/// sync) gives up instead of waiting forever before the game's lobby.
pub const OFFER_TIMEOUT_MS: u64 = 20_000;
/// A joiner whose sync has not ended by then (counted from the welcome) leaves: past the host's
/// own [`SYNC_TIMEOUT_MS`], so a working host always refuses first and its reason is shown.
pub const CLIENT_SYNC_TIMEOUT_MS: u64 = SYNC_TIMEOUT_MS + 15_000;

const T_OFFER: u8 = 1;
const T_REQ: u8 = 2;
const T_CHUNK: u8 = 4;
const T_ACK: u8 = 5;
const T_DONE: u8 = 6;
const T_FAIL: u8 = 7;
const T_OK: u8 = 8;

/// How a pack is named in a `ModsDiff` (the refusal dialog): "steeds-extra pack".
pub fn diff_name(id: &str) -> String {
    format!("{id} pack")
}

// ------------------------------------------------------------------ encoding

/// The longest prefix of `s` within `max` bytes that ends on a character boundary (a cut inside
/// a character would make the whole message unreadable to the peer).
fn prefix(s: &str, max: usize) -> &str {
    let mut n = s.len().min(max);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}

fn put8(v: &mut Vec<u8>, s: &str) {
    let b = prefix(s, 255).as_bytes();
    v.push(b.len() as u8);
    v.extend_from_slice(b);
}

fn put16(v: &mut Vec<u8>, s: &str) {
    let b = prefix(s, 1024).as_bytes();
    v.extend_from_slice(&(b.len() as u16).to_le_bytes());
    v.extend_from_slice(b);
}

struct Rd<'a>(&'a [u8]);

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn s8(&mut self) -> Option<String> {
        let n = self.u8()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    fn s16(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    fn h32(&mut self) -> Option<[u8; 32]> {
        self.take(32).map(|b| b.try_into().unwrap())
    }
    fn end(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub version: String,
    pub hash: [u8; 32],
    pub size: u32,
}

fn enc_offer(entries: &[Entry]) -> Vec<u8> {
    let mut v = vec![T_OFFER, entries.len().min(MAX_OFFERS) as u8];
    for e in entries.iter().take(MAX_OFFERS) {
        put8(&mut v, &e.id);
        put8(&mut v, &e.version);
        v.extend_from_slice(&e.hash);
        v.extend_from_slice(&e.size.to_le_bytes());
    }
    v
}

fn dec_entries(r: &mut Rd, with_size: bool) -> Option<Vec<Entry>> {
    let n = r.u8()? as usize;
    if n > MAX_OFFERS {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let id = r.s8()?;
        let version = if with_size { r.s8()? } else { String::new() };
        let hash = r.h32()?;
        let size = if with_size { r.u32()? } else { 0 };
        out.push(Entry { id, version, hash, size });
    }
    Some(out)
}

fn enc_req(id: &str) -> Vec<u8> {
    let mut v = vec![T_REQ];
    put8(&mut v, id);
    v
}

fn enc_chunk(id: &str, offset: u32, bytes: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + id.len() + bytes.len());
    v.push(T_CHUNK);
    put8(&mut v, id);
    v.extend_from_slice(&offset.to_le_bytes());
    v.extend_from_slice(bytes);
    v
}

fn enc_ack(id: &str, got: u32) -> Vec<u8> {
    let mut v = vec![T_ACK];
    put8(&mut v, id);
    v.extend_from_slice(&got.to_le_bytes());
    v
}

fn enc_done(have: &[(String, [u8; 32])]) -> Vec<u8> {
    let mut v = vec![T_DONE, have.len().min(MAX_OFFERS) as u8];
    for (id, h) in have.iter().take(MAX_OFFERS) {
        put8(&mut v, id);
        v.extend_from_slice(h);
    }
    v
}

fn enc_fail(diff: &ModsDiff, why: &str) -> Vec<u8> {
    let mut v = vec![T_FAIL];
    put16(&mut v, &diff.encode());
    put16(&mut v, why);
    v
}

/// A peer's free text as it goes into the log and status: at most [`MAX_PEER_TEXT`] characters,
/// control characters replaced.
fn peer_text(s: &str) -> String {
    let mut t: String = s.chars().take(MAX_PEER_TEXT).map(|c| if c.is_control() { '?' } else { c }).collect();
    if s.chars().count() > MAX_PEER_TEXT {
        t.push_str("...");
    }
    t
}

const MAX_PEER_TEXT: usize = 300;

// ------------------------------------------------------------------ host

/// Test-only corruption of what a host offers (ctl `content.pack_tamper`, rig proofs only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tamper {
    Off,
    /// One byte of the bundle flipped on the wire (offer hash honest): the joiner's hash check.
    Flip,
    /// A 5 MiB file added (offer consistent): the joiner refuses on size before downloading.
    Oversize,
    /// A program file `evil.dll` added (offer consistent): the joiner's pack rules.
    BadFile,
    /// A file `../evil.toml` added (offer consistent): the joiner's path rule.
    Escape,
}

static TAMPER: AtomicU8 = AtomicU8::new(0);

impl Tamper {
    const ALL: [(&'static str, Tamper); 5] = [("off", Tamper::Off), ("flip", Tamper::Flip), ("oversize", Tamper::Oversize), ("badfile", Tamper::BadFile), ("escape", Tamper::Escape)];
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(_, t)| *t == self).map(|(n, _)| *n).unwrap_or("off")
    }
    pub fn current() -> Tamper {
        Self::ALL.get(TAMPER.load(Ordering::Acquire) as usize).map(|(_, t)| *t).unwrap_or(Tamper::Off)
    }
}

#[derive(Clone, Debug)]
pub struct Offer {
    pub entry: Entry,
    pub data: Arc<Vec<u8>>,
}

impl Offer {
    pub fn new(id: String, version: String, hash: [u8; 32], data: Arc<Vec<u8>>) -> Offer {
        Offer { entry: Entry { id, version, hash, size: data.len() as u32 }, data }
    }
}

/// What the host must do on the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostOut {
    Send(PeerId, Vec<u8>),
    /// Kick with `ModsMismatch`, this diff and a reason for the log.
    Kick(PeerId, ModsDiff, String),
    /// Logged: the peer matched the host's packs.
    Ready(PeerId, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PeerState {
    Pending,
    Ready,
    Refused,
}

struct Tx {
    idx: usize,
    sent: usize,
    acked: usize,
}

struct HostPeer {
    state: PeerState,
    since: u64,
    tx: Option<Tx>,
    queue: VecDeque<usize>,
    sent_bytes: u64,
    served: Vec<String>,
    why: String,
}

pub struct HostSync {
    /// The packs as loaded (tamper modes rebuild `offers` from these).
    orig: Vec<Offer>,
    offers: Vec<Offer>,
    tamper: Tamper,
    peers: BTreeMap<PeerId, HostPeer>,
}

/// Rebuilds a bundle with one extra (unchecked) file and returns it with its hash.
fn with_extra(data: &[u8], path: &str, bytes: Vec<u8>) -> Arc<Vec<u8>> {
    let mut files = crate::packfiles::decode(data).unwrap_or_default();
    files.push(crate::packfiles::PackFile { path: path.into(), bytes });
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Arc::new(crate::packfiles::encode_unchecked(&files.iter().collect::<Vec<_>>()))
}

impl HostSync {
    pub fn new(mut offers: Vec<Offer>, tamper: Tamper) -> HostSync {
        offers.truncate(MAX_OFFERS);
        let mut h = HostSync { orig: offers, offers: vec![], tamper, peers: BTreeMap::new() };
        h.set_tamper(tamper);
        h
    }

    /// Test only: what joiners from now on are offered (peers already syncing keep theirs).
    pub fn set_tamper(&mut self, tamper: Tamper) {
        self.tamper = tamper;
        let mut offers = self.orig.clone();
        for o in offers.iter_mut() {
            let extra = match tamper {
                Tamper::Oversize => Some(("sprites/zz-pad.png", vec![0u8; 5 << 20])),
                Tamper::BadFile => Some(("evil.dll", b"MZ\x90\x00 not data".to_vec())),
                Tamper::Escape => Some(("../evil.toml", b"x = 1\n".to_vec())),
                _ => None,
            };
            if let Some((p, b)) = extra {
                let d = with_extra(&o.data, p, b);
                *o = Offer::new(o.entry.id.clone(), o.entry.version.clone(), crate::packfiles::hash(&d), d);
            }
        }
        self.offers = offers;
    }

    pub fn offers(&self) -> &[Offer] {
        &self.offers
    }

    /// A peer passed the kmp handshake: offer our packs. With none it is ready at once.
    pub fn joined(&mut self, peer: PeerId, now: u64) -> Vec<HostOut> {
        let state = if self.offers.is_empty() { PeerState::Ready } else { PeerState::Pending };
        self.peers.insert(peer, HostPeer { state, since: now, tx: None, queue: VecDeque::new(), sent_bytes: 0, served: vec![], why: String::new() });
        let entries: Vec<Entry> = self.offers.iter().map(|o| o.entry.clone()).collect();
        vec![HostOut::Send(peer, enc_offer(&entries))]
    }

    pub fn left(&mut self, peer: PeerId) {
        self.peers.remove(&peer);
    }

    /// Whether `peer` may join the game. Unknown peers may not.
    pub fn ready(&self, peer: PeerId) -> bool {
        self.peers.get(&peer).is_some_and(|p| p.state == PeerState::Ready)
    }

    fn refuse(&mut self, peer: PeerId, diff: ModsDiff, why: String) -> Vec<HostOut> {
        let Some(p) = self.peers.get_mut(&peer) else { return vec![] };
        if p.state == PeerState::Refused {
            return vec![];
        }
        p.state = PeerState::Refused;
        p.tx = None;
        p.queue.clear();
        p.why = why.clone();
        let diff = if diff.is_empty() { ModsDiff { only_host: self.offers.iter().map(|o| diff_name(&o.entry.id)).collect(), ..Default::default() } } else { diff };
        vec![HostOut::Kick(peer, diff, why)]
    }

    pub fn message(&mut self, peer: PeerId, body: &[u8], now: u64) -> Vec<HostOut> {
        let Some(p) = self.peers.get(&peer) else { return vec![] };
        if p.state == PeerState::Refused {
            return vec![];
        }
        let mut r = Rd(body);
        match r.u8() {
            Some(T_REQ) => {
                let Some(id) = r.s8().filter(|_| r.end()) else { return self.refuse(peer, ModsDiff::default(), "malformed pack request".into()) };
                let Some(idx) = self.offers.iter().position(|o| o.entry.id == id) else { return self.refuse(peer, ModsDiff::default(), format!("asked for pack '{id}', which is not offered")) };
                let p = self.peers.get_mut(&peer).unwrap();
                if p.served.contains(&id) {
                    // Each pack goes to a joiner once: a repeated request would make the host
                    // send up to MAX_PACK_BYTES again and again until the sync timeout.
                    return self.refuse(peer, ModsDiff::default(), format!("asked for pack '{id}' again after receiving it"));
                }
                if p.state != PeerState::Pending || p.queue.contains(&idx) || p.tx.as_ref().is_some_and(|t| t.idx == idx) {
                    return vec![];
                }
                p.queue.push_back(idx);
                self.pump_peer(peer, now)
            }
            Some(T_ACK) => {
                let (Some(id), Some(got), true) = (r.s8(), r.u32(), r.end()) else { return self.refuse(peer, ModsDiff::default(), "malformed pack ack".into()) };
                let offers = &self.offers;
                let p = self.peers.get_mut(&peer).unwrap();
                if let Some(t) = p.tx.as_mut().filter(|t| offers[t.idx].entry.id == id) {
                    t.acked = t.acked.max((got as usize).min(t.sent));
                }
                self.pump_peer(peer, now)
            }
            Some(T_DONE) => {
                let Some(have) = dec_entries(&mut r, false).filter(|_| r.end()) else { return self.refuse(peer, ModsDiff::default(), "malformed pack list".into()) };
                let mine: BTreeMap<&str, [u8; 32]> = self.offers.iter().map(|o| (o.entry.id.as_str(), o.entry.hash)).collect();
                let theirs: BTreeMap<&str, [u8; 32]> = have.iter().map(|e| (e.id.as_str(), e.hash)).collect();
                let mut d = ModsDiff::default();
                for (id, h) in &mine {
                    match theirs.get(id) {
                        None => d.only_host.push(diff_name(id)),
                        Some(t) if t != h => d.versions.push((diff_name(id), crate::packfiles::hex(h)[..8].to_string(), crate::packfiles::hex(t)[..8].to_string())),
                        _ => {}
                    }
                }
                d.only_client = theirs.keys().filter(|id| !mine.contains_key(*id)).map(|id| diff_name(id)).collect();
                if !d.is_empty() {
                    return self.refuse(peer, d, "its pack set differs from the host's after the sync".into());
                }
                let p = self.peers.get_mut(&peer).unwrap();
                p.state = PeerState::Ready;
                let line = format!("packs match ({} pack(s); sent {} bytes: {})", mine.len(), p.sent_bytes, if p.served.is_empty() { "none".to_string() } else { p.served.join(", ") });
                vec![HostOut::Send(peer, vec![T_OK]), HostOut::Ready(peer, line)]
            }
            Some(T_FAIL) => {
                let (Some(diff), Some(why)) = (r.s16(), r.s16()) else { return self.refuse(peer, ModsDiff::default(), "malformed pack failure".into()) };
                self.refuse(peer, ModsDiff::decode(&diff), format!("the joiner could not match the host's packs: {}", peer_text(&why)))
            }
            _ => self.refuse(peer, ModsDiff::default(), "unknown pack message".into()),
        }
    }

    fn pump_peer(&mut self, peer: PeerId, now: u64) -> Vec<HostOut> {
        let mut out = Vec::new();
        let tamper = self.tamper;
        let offers = &self.offers;
        let Some(p) = self.peers.get_mut(&peer) else { return out };
        if p.state != PeerState::Pending {
            return out;
        }
        if now.saturating_sub(p.since) > SYNC_TIMEOUT_MS {
            return self.refuse(peer, ModsDiff::default(), format!("pack sync not finished within {} s", SYNC_TIMEOUT_MS / 1000));
        }
        loop {
            if p.tx.as_ref().is_some_and(|t| t.acked >= offers[t.idx].data.len()) {
                let t = p.tx.take().unwrap();
                p.served.push(offers[t.idx].entry.id.clone());
            }
            if p.tx.is_none() {
                match p.queue.pop_front() {
                    Some(idx) => p.tx = Some(Tx { idx, sent: 0, acked: 0 }),
                    None => break,
                }
            }
            let t = p.tx.as_mut().unwrap();
            let o = &offers[t.idx];
            let len = o.data.len();
            if t.sent >= len || t.sent - t.acked >= WINDOW * CHUNK {
                break;
            }
            let end = (t.sent + CHUNK).min(len);
            let mut bytes = o.data[t.sent..end].to_vec();
            let mid = len / 2;
            if tamper == Tamper::Flip && (t.sent..end).contains(&mid) {
                bytes[mid - t.sent] ^= 0x5a;
            }
            out.push(HostOut::Send(peer, enc_chunk(&o.entry.id, t.sent as u32, &bytes)));
            p.sent_bytes += bytes.len() as u64;
            t.sent = end;
        }
        out
    }

    /// Network thread, every pump: chunks within the window, timeouts.
    pub fn pump(&mut self, now: u64) -> Vec<HostOut> {
        let ids: Vec<PeerId> = self.peers.keys().copied().collect();
        ids.into_iter().flat_map(|p| self.pump_peer(p, now)).collect()
    }

    pub fn status_json(&self) -> Json {
        Json::obj()
            .with("role", "host")
            .with("tamper", self.tamper.name())
            .with("offers", self.offers.iter().map(|o| Json::obj().with("id", o.entry.id.as_str()).with("version", o.entry.version.as_str()).with("hash", crate::packfiles::hex(&o.entry.hash)).with("bytes", o.entry.size)).collect::<Vec<_>>())
            .with(
                "peers",
                self.peers
                    .iter()
                    .map(|(id, p)| {
                        Json::obj()
                            .with("peer", *id as i64)
                            .with("state", format!("{:?}", p.state).to_lowercase())
                            .with("sent_bytes", p.sent_bytes)
                            .with("served", p.served.iter().map(|s| Json::from(s.as_str())).collect::<Vec<_>>())
                            .with("sending", p.tx.as_ref().map(|t| Json::obj().with("id", self.offers[t.idx].entry.id.as_str()).with("sent", t.sent).with("acked", t.acked)))
                            .with("why", p.why.as_str())
                    })
                    .collect::<Vec<_>>(),
            )
    }
}

// ------------------------------------------------------------------ client

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CState {
    WaitingOffer,
    Fetching,
    /// Sent DONE, waiting for the host's OK.
    Confirming,
    Ready,
    Failed,
}

/// A received pack that passed the size, hash and pack rules, waiting for the main thread to
/// store, read back and parse it.
#[derive(Clone, Debug)]
pub struct Received {
    pub entry: Entry,
    pub data: Vec<u8>,
    pub ms: u64,
}

struct Rx {
    idx: usize,
    buf: Vec<u8>,
    started: u64,
}

pub struct ClientSync {
    /// Our own installed `client_required` packs: (id, version, hash).
    local: Vec<(String, String, [u8; 32])>,
    content_on: bool,
    pub state: CState,
    offer: Vec<Entry>,
    queue: VecDeque<usize>,
    rx: Option<Rx>,
    /// Downloads waiting for the main thread.
    to_store: Vec<Received>,
    /// Offer entries our own copy matched (built into session packs on the main thread).
    to_match: Vec<Entry>,
    /// How many offered packs still need a session pack.
    outstanding: usize,
    session: Vec<SessionPack>,
    pub fail: Option<String>,
    pub cache_wiped: bool,
    recv_bytes: u64,
    welcomed_at: Option<u64>,
}

impl ClientSync {
    pub fn new(local: Vec<(String, String, [u8; 32])>, content_on: bool) -> ClientSync {
        ClientSync { local, content_on, state: CState::WaitingOffer, offer: vec![], queue: VecDeque::new(), rx: None, to_store: vec![], to_match: vec![], outstanding: 0, session: vec![], fail: None, cache_wiped: false, recv_bytes: 0, welcomed_at: None }
    }

    pub fn ready(&self) -> bool {
        self.state == CState::Ready
    }

    /// Network thread: the kmp WELCOME arrived (the offer follows on the mod channel).
    pub fn welcomed(&mut self, now: u64) {
        self.welcomed_at.get_or_insert(now);
    }

    /// Network thread: true once, when no offer came within [`OFFER_TIMEOUT_MS`] of the welcome,
    /// or the sync did not end (host OK) within [`CLIENT_SYNC_TIMEOUT_MS`] of it, so a host that
    /// stalls never holds the joiner before the game's lobby (the caller closes the session).
    pub fn offer_overdue(&mut self, now: u64) -> bool {
        let Some(t) = self.welcomed_at else { return false };
        let age = now.saturating_sub(t);
        let why = match self.state {
            CState::WaitingOffer if age > OFFER_TIMEOUT_MS => format!("the host sent no pack offer within {} s of the welcome (a loader without the pack sync?)", OFFER_TIMEOUT_MS / 1000),
            CState::Fetching | CState::Confirming if age > CLIENT_SYNC_TIMEOUT_MS => format!("the pack sync did not finish within {} s of the welcome", CLIENT_SYNC_TIMEOUT_MS / 1000),
            _ => return false,
        };
        self.state = CState::Failed;
        self.rx = None;
        self.queue.clear();
        self.to_store.clear();
        self.fail = Some(why);
        true
    }

    fn failed(&mut self, diff: ModsDiff, why: String) -> Vec<Vec<u8>> {
        if self.state == CState::Failed {
            return vec![];
        }
        info!("packnet: cannot match the host's packs: {why}");
        self.state = CState::Failed;
        self.fail = Some(why.clone());
        self.rx = None;
        self.queue.clear();
        self.to_store.clear();
        vec![enc_fail(&diff, &why)]
    }

    fn missing(&self, idx: usize) -> ModsDiff {
        ModsDiff { only_host: vec![diff_name(&self.offer[idx].id)], ..Default::default() }
    }

    fn next_req(&mut self, now: u64) -> Vec<Vec<u8>> {
        if self.rx.is_some() {
            return vec![];
        }
        match self.queue.pop_front() {
            Some(idx) => {
                self.rx = Some(Rx { idx, buf: Vec::with_capacity(self.offer[idx].size as usize), started: now });
                vec![enc_req(&self.offer[idx].id)]
            }
            None => vec![],
        }
    }

    /// Network thread: a message from the host. Returns bodies to send to the host.
    pub fn message(&mut self, body: &[u8], now: u64) -> Vec<Vec<u8>> {
        if self.state == CState::Failed {
            return vec![];
        }
        let mut r = Rd(body);
        match r.u8() {
            Some(T_OFFER) if self.state == CState::WaitingOffer => {
                let Some(offer) = dec_entries(&mut r, true).filter(|_| r.end()) else { return self.failed(ModsDiff::default(), "malformed pack offer".into()) };
                self.offer = offer;
                self.decide(now)
            }
            Some(T_CHUNK) if self.state == CState::Fetching => {
                let (Some(id), Some(off)) = (r.s8(), r.u32()) else { return self.failed(ModsDiff::default(), "malformed pack chunk".into()) };
                let bytes = r.0;
                let Some((idx, have)) = self.rx.as_ref().filter(|rx| self.offer[rx.idx].id == id).map(|rx| (rx.idx, rx.buf.len())) else { return self.failed(ModsDiff::default(), format!("unexpected chunk of pack '{id}'")) };
                let size = self.offer[idx].size as usize;
                if off as usize != have {
                    return self.failed(self.missing(idx), format!("pack '{id}': chunk at {off}, expected {have}"));
                }
                if have + bytes.len() > size {
                    return self.failed(self.missing(idx), format!("pack '{id}': more bytes than the {size} offered"));
                }
                let rx = self.rx.as_mut().unwrap();
                rx.buf.extend_from_slice(bytes);
                self.recv_bytes += bytes.len() as u64;
                let got = rx.buf.len();
                let mut out = vec![enc_ack(&id, got as u32)];
                if got == size {
                    let rx = self.rx.take().unwrap();
                    let e = self.offer[idx].clone();
                    let h = crate::packfiles::hash(&rx.buf);
                    if h != e.hash {
                        return self.failed(self.missing(idx), format!("pack '{id}': sha256 {} does not match the offered {}", &crate::packfiles::hex(&h)[..16], &crate::packfiles::hex(&e.hash)[..16]));
                    }
                    if let Err(why) = crate::packfiles::decode(&rx.buf) {
                        return self.failed(self.missing(idx), format!("pack '{id}' breaks the pack rules: {why}"));
                    }
                    self.to_store.push(Received { entry: e, data: rx.buf, ms: now.saturating_sub(rx.started) });
                    out.extend(self.next_req(now));
                }
                out
            }
            Some(T_OK) if self.state == CState::Confirming => {
                self.state = CState::Ready;
                info!("packnet: the host confirmed our packs; joining the game");
                vec![]
            }
            _ => self.failed(ModsDiff::default(), "unexpected pack message from the host".into()),
        }
    }

    fn decide(&mut self, now: u64) -> Vec<Vec<u8>> {
        // The offer itself is the host's data: ids that could not name a pack folder, a version
        // that is not MAJOR.MINOR.PATCH, or an id offered twice end the sync before any download.
        let mut ids = std::collections::BTreeSet::new();
        for e in self.offer.clone() {
            let bad = crate::packfiles::check_pack_id(&e.id).err().or_else(|| (!crate::content::is_version(&e.version)).then(|| format!("version '{}' is not MAJOR.MINOR.PATCH", peer_text(&e.version)))).or_else(|| (!ids.insert(e.id.clone())).then(|| "offered twice".to_string()));
            if let Some(why) = bad {
                return self.failed(ModsDiff { only_host: vec![diff_name(&e.id)], ..Default::default() }, format!("the host's offer of pack '{}' is invalid: {why}", peer_text(&e.id)));
            }
        }
        let offered: BTreeMap<&str, &Entry> = self.offer.iter().map(|e| (e.id.as_str(), e)).collect();
        let extra: Vec<String> = self.local.iter().filter(|(id, _, _)| !offered.contains_key(id.as_str())).map(|(id, _, _)| diff_name(id)).collect();
        if !extra.is_empty() {
            return self.failed(ModsDiff { only_client: extra.clone(), ..Default::default() }, format!("the host does not run our {}", extra.join(", ")));
        }
        if !self.offer.is_empty() && !self.content_on {
            return self.failed(ModsDiff { only_host: vec![crate::content::ID.into()], ..Default::default() }, "the content mod is turned off here and the host runs packs".into());
        }
        let mut need = 0usize;
        for (i, e) in self.offer.clone().iter().enumerate() {
            if self.local.iter().any(|(id, _, h)| *id == e.id && *h == e.hash) {
                self.to_match.push(e.clone());
                continue;
            }
            if e.size as usize > crate::packfiles::MAX_PACK_BYTES {
                return self.failed(self.missing(i), format!("pack '{}' is {} bytes (at most {})", e.id, e.size, crate::packfiles::MAX_PACK_BYTES));
            }
            need += e.size as usize;
            self.queue.push_back(i);
        }
        if need > MAX_SESSION_BYTES {
            return self.failed(ModsDiff { only_host: self.queue.iter().map(|i| diff_name(&self.offer[*i].id)).collect(), ..Default::default() }, format!("the host's packs are {need} bytes (at most {MAX_SESSION_BYTES} per session)"));
        }
        self.outstanding = self.offer.len();
        self.state = CState::Fetching;
        if self.offer.is_empty() {
            self.state = CState::Confirming;
            return vec![enc_done(&[])];
        }
        self.next_req(now)
    }

    /// Main thread: what to store and match now (taken out).
    pub fn take_work(&mut self) -> (Vec<Received>, Vec<Entry>) {
        (std::mem::take(&mut self.to_store), std::mem::take(&mut self.to_match))
    }

    /// Main thread, after storing / matching: the results. Returns bodies to send.
    pub fn stored(&mut self, results: Vec<Result<SessionPack, (String, String)>>) -> Vec<Vec<u8>> {
        if self.state == CState::Failed {
            return vec![];
        }
        for r in results {
            match r {
                Ok(p) => {
                    self.outstanding = self.outstanding.saturating_sub(1);
                    self.session.push(p);
                }
                Err((id, why)) => return self.failed(ModsDiff { only_host: vec![diff_name(&id)], ..Default::default() }, why),
            }
        }
        if self.state == CState::Fetching && self.outstanding == 0 && self.rx.is_none() && self.queue.is_empty() {
            self.state = CState::Confirming;
            let have: Vec<(String, [u8; 32])> = self.session.iter().map(|p| (p.id.clone(), p.hash)).collect();
            self.session = crate::content::set_session(std::mem::take(&mut self.session));
            info!("packnet: running the host's {} pack(s) for this session; asking the host to confirm", have.len());
            return vec![enc_done(&have)];
        }
        vec![]
    }

    pub fn status_json(&self) -> Json {
        Json::obj()
            .with("role", "client")
            .with("state", format!("{:?}", self.state).to_lowercase())
            .with("fail", self.fail.clone())
            .with("received_bytes", self.recv_bytes)
            .with("offer", self.offer.iter().map(|e| Json::obj().with("id", e.id.as_str()).with("version", e.version.as_str()).with("hash", crate::packfiles::hex(&e.hash)).with("bytes", e.size)).collect::<Vec<_>>())
            .with("receiving", self.rx.as_ref().map(|rx| Json::obj().with("id", self.offer[rx.idx].id.as_str()).with("got", rx.buf.len()).with("of", self.offer[rx.idx].size)))
            .with("packs", self.session.iter().map(crate::content::session_json).collect::<Vec<_>>())
    }
}

// ------------------------------------------------------------------ glue

pub enum Side {
    None,
    Host(HostSync),
    Client(ClientSync),
}

impl Side {
    /// Main thread, before the session's lock is taken (reads the content registry).
    pub fn host() -> Side {
        let offers = crate::content::offers().into_iter().map(|(i, v, h, d)| Offer::new(i, v, h, d)).collect();
        Side::Host(HostSync::new(offers, Tamper::current()))
    }
    pub fn client() -> Side {
        Side::Client(ClientSync::new(crate::content::local_entries(), crate::mods::is_on(crate::content::ID)))
    }
    pub fn host_ready(&self, peer: PeerId) -> bool {
        match self {
            Side::Host(h) => h.ready(peer),
            _ => true,
        }
    }
    pub fn client_ready(&self) -> bool {
        match self {
            Side::Client(c) => c.ready(),
            _ => true,
        }
    }
    pub fn status_json(&self) -> Json {
        match self {
            Side::Host(h) => h.status_json(),
            Side::Client(c) => c.status_json(),
            Side::None => Json::obj().with("role", "none"),
        }
    }
}

/// The per-session cache of received packs (never a pack folder the loader reads at boot).
pub fn cache_root() -> PathBuf {
    crate::log::home_dir().join("session-packs")
}

/// Main thread, no lock held: stores a received pack in the cache, reads it back from disk under
/// the installed-pack rules and parses it with the loader's own pack reader.
pub fn store(root: &std::path::Path, r: &Received) -> Result<SessionPack, String> {
    crate::packfiles::check_pack_id(&r.entry.id)?;
    let files = crate::packfiles::decode(&r.data)?;
    let dir = root.join(&r.entry.id);
    crate::packfiles::write_dir(&dir, &files)?;
    let back = crate::packfiles::scan_dir(&dir)?;
    let h = crate::packfiles::hash(&crate::packfiles::encode(&back));
    if h != r.entry.hash {
        return Err(format!("pack '{}': the stored copy reads back with another hash", r.entry.id));
    }
    let (version, mp, mut defs) = crate::content::read_pack_files(&back, &r.entry.id)?;
    crate::content::check_layers(&dir, &mut defs);
    if mp != "client_required" {
        return Err(format!("pack '{}': mod.toml says multiplayer = \"{mp}\"; a host sends only client_required packs", r.entry.id));
    }
    if version != r.entry.version {
        return Err(format!("pack '{}': mod.toml says version {version}, the host offered {}", r.entry.id, r.entry.version));
    }
    Ok(SessionPack { id: r.entry.id.clone(), version, hash: h, source: "downloaded", bytes: r.data.len(), dir: dir.display().to_string(), defs, ms: r.ms })
}

/// Our own installed copy of an offered pack, as a session pack.
fn local_pack(e: &Entry) -> Result<SessionPack, String> {
    let dirs = crate::content::pack_dirs();
    let (packs, defs) = crate::content::load_packs(&dirs);
    let p = packs.iter().find(|p| p.id == e.id && p.hash == Some(e.hash)).ok_or_else(|| format!("our copy of pack '{}' changed on disk", e.id))?;
    Ok(SessionPack { id: e.id.clone(), version: p.version.clone(), hash: e.hash, source: "local", bytes: p.bytes, dir: p.dir.clone(), defs: defs.into_iter().filter(|d| d.pack == e.id).collect(), ms: 0 })
}

/// Main thread, client: store and match what the network thread received, then send DONE.
pub fn tick_client() {
    let work = {
        let mut g = crate::coop::lock(&crate::coop::NET);
        match g.as_mut().map(|n| &mut n.packs) {
            Some(Side::Client(c)) => {
                let (s, m) = c.take_work();
                if s.is_empty() && m.is_empty() {
                    return;
                }
                let wipe = !c.cache_wiped && !s.is_empty();
                if wipe {
                    c.cache_wiped = true;
                }
                (s, m, wipe)
            }
            _ => return,
        }
    };
    let (store_now, match_now, wipe) = work;
    let root = cache_root();
    if wipe {
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(&root);
    }
    let mut results = Vec::new();
    for e in &match_now {
        results.push(local_pack(e).map_err(|why| (e.id.clone(), why)));
    }
    for r in &store_now {
        let res = store(&root, r);
        match &res {
            Ok(p) => info!("packnet: received pack {} {} ({} bytes in {} ms, sha256 {}) stored in {}", p.id, p.version, p.bytes, p.ms, &crate::packfiles::hex(&p.hash)[..16], p.dir),
            Err(e) => warn!("packnet: received pack {} refused: {e}", r.entry.id),
        }
        results.push(res.map_err(|why| (r.entry.id.clone(), why)));
    }
    let mut g = crate::coop::lock(&crate::coop::NET);
    if let Some(n) = g.as_mut() {
        let out = match &mut n.packs {
            Side::Client(c) => c.stored(results),
            _ => return,
        };
        crate::coop::send_packs_client(n, out);
    }
    drop(g);
    // The host's packs are in use before its world arrives: types resolved, layers loaded, hooks in.
    if let Some(s) = crate::shared() {
        unsafe { crate::content::refresh(&s.rt) };
    }
}

/// ctl `content.pack_tamper` (test profile only): corrupt what this game offers as a host.
pub fn cmd_tamper(req: &Json) -> Json {
    if crate::testmode::resolved().is_none() {
        return Json::obj().with("ok", false).with("error", "test profile only").with("code", "not_supported");
    }
    let mode = req.str("mode").unwrap_or("off");
    let Some(i) = Tamper::ALL.iter().position(|(n, _)| *n == mode) else {
        return Json::obj().with("ok", false).with("error", "mode: off|flip|oversize|badfile|escape").with("code", "bad_args");
    };
    TAMPER.store(i as u8, Ordering::Release);
    let mut live = false;
    if let Some(Side::Host(h)) = crate::coop::lock(&crate::coop::NET).as_mut().map(|n| &mut n.packs) {
        h.set_tamper(Tamper::ALL[i].1);
        live = true;
    }
    info!("packnet: TEST tamper mode {mode} (for joiners from now on{})", if live { ", live host session too" } else { "" });
    Json::obj().with("tamper", mode).with("live_session", live)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packfiles::tests::{f, png};

    fn pack(id: &str, extra: usize) -> Vec<crate::packfiles::PackFile> {
        vec![
            f("mod.toml", format!("id = \"{id}\"\nversion = \"0.1.0\"\nkind = \"data\"\nmultiplayer = \"client_required\"\n").as_bytes()),
            f("content/grey.toml", b"[entry]\nkey = \"grey\"\ntype = \"steed\"\nname = \"Grey\"\n[base]\nprefab = \"P1Warhorse\"\n[look]\nbody = \"P1Warhorse\"\ncoat_color = \"#979cab\"\n"),
            f("sprites/big.png", &[png(64, 64, 6), vec![7u8; extra]].concat()),
        ]
    }

    fn offer(id: &str, extra: usize) -> Offer {
        let d = crate::packfiles::encode(&pack(id, extra));
        Offer::new(id.into(), "0.1.0".into(), crate::packfiles::hash(&d), Arc::new(d))
    }

    /// Runs host and client against each other until quiet; the main-thread store runs into
    /// `root`. Returns the host's kicks and readies.
    fn run(h: &mut HostSync, c: &mut ClientSync, root: &std::path::Path) -> (Vec<(ModsDiff, String)>, Vec<String>, usize) {
        let mut to_client: VecDeque<Vec<u8>> = VecDeque::new();
        let mut to_host: VecDeque<Vec<u8>> = VecDeque::new();
        let (mut kicks, mut readies, mut max_unacked) = (vec![], vec![], 0usize);
        let mut now = 1000u64;
        let apply = |outs: Vec<HostOut>, to_client: &mut VecDeque<Vec<u8>>, kicks: &mut Vec<(ModsDiff, String)>, readies: &mut Vec<String>| {
            for o in outs {
                match o {
                    HostOut::Send(2, b) => to_client.push_back(b),
                    HostOut::Kick(2, d, w) => kicks.push((d, w)),
                    HostOut::Ready(2, l) => readies.push(l),
                    o => panic!("{o:?}"),
                }
            }
        };
        apply(h.joined(2, now), &mut to_client, &mut kicks, &mut readies);
        for _ in 0..100_000 {
            now += 1;
            if let Some(b) = to_client.pop_front() {
                to_host.extend(c.message(&b, now));
            } else if let Some(b) = to_host.pop_front() {
                apply(h.message(2, &b, now), &mut to_client, &mut kicks, &mut readies);
            } else {
                let (s, m) = c.take_work();
                if s.is_empty() && m.is_empty() {
                    let p = h.pump(now);
                    if p.is_empty() {
                        break;
                    }
                    apply(p, &mut to_client, &mut kicks, &mut readies);
                } else {
                    let mut res: Vec<Result<SessionPack, (String, String)>> = s.iter().map(|r| store(root, r).map_err(|w| (r.entry.id.clone(), w))).collect();
                    res.extend(m.iter().map(|e| Ok(SessionPack { id: e.id.clone(), version: e.version.clone(), hash: e.hash, source: "local", bytes: e.size as usize, dir: String::new(), defs: vec![], ms: 0 })));
                    to_host.extend(c.stored(res));
                }
            }
            let unacked = to_client.iter().filter(|b| b[0] == T_CHUNK).map(|b| b.len()).sum::<usize>();
            max_unacked = max_unacked.max(unacked);
        }
        (kicks, readies, max_unacked)
    }

    fn root(name: &str) -> PathBuf {
        let r = std::env::temp_dir().join(format!("kmp-packnet-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        std::fs::create_dir_all(&r).unwrap();
        r
    }

    #[test]
    fn a_joiner_without_the_pack_downloads_it_and_is_confirmed() {
        let r = root("dl");
        let o = offer("steeds-x", 200_000);
        let mut h = HostSync::new(vec![o.clone()], Tamper::Off);
        let mut c = ClientSync::new(vec![], true);
        assert!(!h.ready(2));
        let (kicks, readies, max_unacked) = run(&mut h, &mut c, &r);
        assert!(kicks.is_empty(), "{kicks:?}");
        assert_eq!(readies.len(), 1, "{readies:?}");
        assert!(h.ready(2) && c.ready());
        assert!(max_unacked <= WINDOW * (CHUNK + 64), "window kept: {max_unacked}");
        assert_eq!(c.session.len(), 1);
        assert_eq!((c.session[0].source, c.session[0].hash), ("downloaded", o.entry.hash));
        assert_eq!(c.session[0].defs.len(), 1);
        assert_eq!(c.session[0].defs[0].mod_type, crate::content::MOD_TYPE_BASE, "ids from the host's set");
        // The cache holds the pack as files, read back with the same hash.
        let back = crate::packfiles::scan_dir(&r.join("steeds-x")).unwrap();
        assert_eq!(crate::packfiles::hash(&crate::packfiles::encode(&back)), o.entry.hash);
        let _ = std::fs::remove_dir_all(&r);
    }

    /// An entry without its sheet is skipped and takes no id. The host skips it when it reads its
    /// own pack; a joiner must skip it too, or every later steed would have another type there.
    #[test]
    fn a_joiner_skips_the_entries_the_host_skips() {
        use crate::packfiles::tests::f;
        let r = root("skip");
        let steed = |key: &str, extra: &str| format!("[entry]\nkey = \"{key}\"\ntype = \"steed\"\n[base]\nprefab = \"P1Warhorse\"\n[look]\nbody = \"P1Warhorse\"\n{extra}");
        let files = [
            f("content/a_gun.toml", steed("a_gun", "weapon_layer = \"src/gun.toml\"\n").as_bytes()),
            f("content/grey.toml", steed("grey", "").as_bytes()),
            f("mod.toml", b"id = \"p\"\nversion = \"0.1.0\"\nkind = \"data\"\nmultiplayer = \"client_required\"\n"),
        ];
        crate::packfiles::write_dir(&r.join("host").join("p"), &files).unwrap();
        let (_, host, bundles) = crate::content::load_packs_full(&[r.join("host")]);
        let data = bundles["p"].as_ref().clone();
        let entry = Entry { id: "p".into(), version: "0.1.0".into(), hash: crate::packfiles::hash(&data), size: data.len() as u32 };
        let mut got = store(&r.join("joiner"), &Received { entry, data, ms: 0 }).unwrap();
        crate::content::assign_ids(&mut got.defs);
        let ids = |v: &[crate::content::SteedDef]| v.iter().filter(|d| d.skipped.is_none()).map(|d| (d.key.clone(), d.mod_type)).collect::<Vec<_>>();
        assert_eq!(ids(&host), vec![("grey".to_string(), crate::content::MOD_TYPE_BASE)]);
        assert_eq!(ids(&got.defs), ids(&host));
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn matching_and_empty_sets_need_no_download() {
        let r = root("match");
        let o = offer("p", 10);
        let mut h = HostSync::new(vec![o.clone()], Tamper::Off);
        let mut c = ClientSync::new(vec![("p".into(), "0.1.0".into(), o.entry.hash)], true);
        let (kicks, _, _) = run(&mut h, &mut c, &r);
        assert!(kicks.is_empty() && c.ready() && h.ready(2));
        assert_eq!(c.session[0].source, "local");
        assert!(!r.join("p").exists());
        // No packs anywhere: the host is ready at the join (a fake client never answers).
        let mut h = HostSync::new(vec![], Tamper::Off);
        let mut c = ClientSync::new(vec![], false);
        assert!(!h.ready(2));
        let (kicks, _, _) = run(&mut h, &mut c, &r);
        assert!(kicks.is_empty() && c.ready() && h.ready(2));
        let mut h2 = HostSync::new(vec![], Tamper::Off);
        h2.joined(3, 0);
        assert!(h2.ready(3));
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn another_version_of_our_pack_is_replaced_for_the_session_only() {
        let r = root("ver");
        let o = offer("p", 10);
        let mut h = HostSync::new(vec![o.clone()], Tamper::Off);
        let mut c = ClientSync::new(vec![("p".into(), "0.0.9".into(), [9; 32])], true);
        let (kicks, _, _) = run(&mut h, &mut c, &r);
        assert!(kicks.is_empty(), "{kicks:?}");
        assert_eq!(c.session[0].source, "downloaded");
        let _ = std::fs::remove_dir_all(&r);
    }

    fn refused(t: Tamper, local: Vec<(String, String, [u8; 32])>, content_on: bool, offers: Vec<Offer>) -> (ModsDiff, String, ClientSync) {
        let r = root(&format!("{t:?}{}", local.len()));
        let mut h = HostSync::new(offers, t);
        let mut c = ClientSync::new(local, content_on);
        let (kicks, readies, _) = run(&mut h, &mut c, &r);
        assert!(readies.is_empty(), "{readies:?}");
        assert_eq!(kicks.len(), 1, "{kicks:?}");
        assert!(!h.ready(2) && !c.ready());
        assert_eq!(c.state, CState::Failed);
        let _ = std::fs::remove_dir_all(&r);
        let (d, w) = kicks.into_iter().next().unwrap();
        (d, w, c)
    }

    #[test]
    fn tampered_oversize_and_unsafe_packs_are_refused() {
        let (d, w, c) = refused(Tamper::Flip, vec![], true, vec![offer("p", 100_000)]);
        assert_eq!(d.only_host, vec!["p pack"]);
        assert!(w.contains("sha256"), "{w}");
        assert!(c.session.is_empty());
        let (d, w, c) = refused(Tamper::Oversize, vec![], true, vec![offer("p", 10)]);
        assert_eq!(d.only_host, vec!["p pack"]);
        assert!(w.contains("bytes (at most"), "{w}");
        assert_eq!(c.recv_bytes, 0, "refused before any download");
        let (_, w, _) = refused(Tamper::BadFile, vec![], true, vec![offer("p", 10)]);
        assert!(w.contains("evil.dll"), "{w}");
        let (_, w, _) = refused(Tamper::Escape, vec![], true, vec![offer("p", 10)]);
        assert!(w.contains("../evil.toml"), "{w}");
    }

    #[test]
    fn unresolvable_differences_are_refused() {
        // A pack of our own the host does not run.
        let (d, _, _) = refused(Tamper::Off, vec![("mine".into(), "1.0.0".into(), [1; 32])], true, vec![offer("p", 10)]);
        assert_eq!(d.only_client, vec!["mine pack"]);
        let (d, _, _) = refused(Tamper::Off, vec![("mine".into(), "1.0.0".into(), [1; 32])], true, vec![]);
        assert_eq!(d.only_client, vec!["mine pack"]);
        // content turned off here while the host runs packs.
        let (d, _, _) = refused(Tamper::Off, vec![], false, vec![offer("p", 10)]);
        assert_eq!(d.only_host, vec!["content"]);
        // Too much for one session.
        let many: Vec<Offer> = (0..5).map(|i| offer(&format!("p{i}"), 3_900_000)).collect();
        let (d, w, _) = refused(Tamper::Off, vec![], true, many);
        assert_eq!(d.only_host.len(), 5);
        assert!(w.contains("per session"), "{w}");
    }

    #[test]
    fn the_host_checks_what_the_joiner_says_and_times_out() {
        let o = offer("p", 10);
        let mut h = HostSync::new(vec![o.clone()], Tamper::Off);
        h.joined(2, 0);
        // A DONE that claims another hash is refused, not trusted.
        let out = h.message(2, &enc_done(&[("p".into(), [0; 32])]), 1);
        assert!(matches!(&out[..], [HostOut::Kick(2, d, _)] if d.versions.len() == 1), "{out:?}");
        // Garbage and unknown requests are refused.
        let mut h = HostSync::new(vec![o.clone()], Tamper::Off);
        h.joined(2, 0);
        assert!(matches!(&h.message(2, &[99], 1)[..], [HostOut::Kick(..)]));
        let mut h = HostSync::new(vec![o.clone()], Tamper::Off);
        h.joined(2, 0);
        assert!(matches!(&h.message(2, &enc_req("other"), 1)[..], [HostOut::Kick(..)]));
        // Silence past the timeout.
        let mut h = HostSync::new(vec![o], Tamper::Off);
        h.joined(2, 0);
        assert!(h.pump(SYNC_TIMEOUT_MS).is_empty());
        let out = h.pump(SYNC_TIMEOUT_MS + 1);
        assert!(matches!(&out[..], [HostOut::Kick(2, d, w)] if d.only_host == vec!["p pack"] && w.contains("within")), "{out:?}");
        assert!(h.pump(SYNC_TIMEOUT_MS + 2).is_empty(), "kicked once");
    }

    #[test]
    fn a_host_that_sends_more_than_it_offered_is_refused() {
        let o = offer("p", 10);
        let mut c = ClientSync::new(vec![], true);
        let mut lie = o.entry.clone();
        lie.size = 10;
        let reqs = c.message(&enc_offer(&[lie]), 0);
        assert_eq!(reqs.len(), 1);
        let out = c.message(&enc_chunk("p", 0, &o.data[..20]), 1);
        assert_eq!(out[0][0], T_FAIL);
        assert!(c.fail.as_ref().unwrap().contains("more bytes"));
    }

    #[test]
    fn a_joiner_gives_up_when_no_offer_comes() {
        let mut c = ClientSync::new(vec![], true);
        assert!(!c.offer_overdue(1_000_000), "not welcomed yet");
        c.welcomed(1000);
        assert!(!c.offer_overdue(1000 + OFFER_TIMEOUT_MS));
        assert!(c.offer_overdue(1001 + OFFER_TIMEOUT_MS));
        assert!(!c.offer_overdue(2000 + OFFER_TIMEOUT_MS), "once");
        assert_eq!(c.state, CState::Failed);
        // An offer in time is not overdue for the offer (the sync deadline is later).
        let mut c = ClientSync::new(vec![], true);
        c.welcomed(0);
        c.message(&enc_offer(&[]), 5);
        assert!(!c.offer_overdue(2 * OFFER_TIMEOUT_MS));
    }

    #[test]
    fn a_joiner_cannot_make_the_host_resend_a_served_pack() {
        let r = root("again");
        let o = offer("p", 10);
        let mut h = HostSync::new(vec![o.clone()], Tamper::Off);
        let mut c = ClientSync::new(vec![], true);
        // Drive one full download by hand, then ask again.
        let mut to_client: VecDeque<Vec<u8>> = h.joined(2, 0).into_iter().filter_map(|x| if let HostOut::Send(_, b) = x { Some(b) } else { None }).collect();
        let mut sent = 0usize;
        while let Some(b) = to_client.pop_front() {
            for m in c.message(&b, 1) {
                for x in h.message(2, &m, 1) {
                    if let HostOut::Send(_, b) = x {
                        sent += usize::from(b[0] == T_CHUNK);
                        to_client.push_back(b);
                    }
                }
            }
        }
        assert!(sent >= 1);
        let out = h.message(2, &enc_req("p"), 2);
        assert!(matches!(&out[..], [HostOut::Kick(2, _, w)] if w.contains("again")), "{out:?}");
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn an_invalid_offer_is_refused_before_any_download() {
        let o = offer("p", 10);
        for bad in [
            Entry { id: "../evil".into(), ..o.entry.clone() },
            Entry { id: "con".into(), ..o.entry.clone() },
            Entry { id: "Upper".into(), ..o.entry.clone() },
            Entry { id: "a".repeat(crate::packfiles::MAX_PACK_ID + 1), ..o.entry.clone() },
            Entry { version: "1.0".into(), ..o.entry.clone() },
        ] {
            let mut c = ClientSync::new(vec![], true);
            let out = c.message(&enc_offer(&[bad.clone()]), 0);
            assert!(out.len() == 1 && out[0][0] == T_FAIL, "{bad:?}");
            assert_eq!(c.state, CState::Failed);
            assert!(c.fail.as_ref().unwrap().contains("invalid"), "{:?}", c.fail);
        }
        let mut c = ClientSync::new(vec![], true);
        let out = c.message(&enc_offer(&[o.entry.clone(), o.entry.clone()]), 0);
        assert_eq!(out[0][0], T_FAIL);
        assert!(c.fail.unwrap().contains("twice"));
    }

    #[test]
    fn a_stalled_sync_ends_on_the_joiner_too() {
        let o = offer("p", 10);
        let mut c = ClientSync::new(vec![], true);
        c.welcomed(0);
        assert_eq!(c.message(&enc_offer(&[o.entry.clone()]), 1).len(), 1, "REQ");
        assert_eq!(c.state, CState::Fetching);
        assert!(!c.offer_overdue(CLIENT_SYNC_TIMEOUT_MS));
        assert!(CLIENT_SYNC_TIMEOUT_MS > SYNC_TIMEOUT_MS, "the host refuses first");
        assert!(c.offer_overdue(CLIENT_SYNC_TIMEOUT_MS + 1));
        assert!(c.fail.as_ref().unwrap().contains("did not finish"));
        assert!(!c.offer_overdue(CLIENT_SYNC_TIMEOUT_MS + 2), "once");
        // A finished sync never times out.
        let mut c = ClientSync::new(vec![], true);
        c.welcomed(0);
        c.message(&enc_offer(&[]), 1);
        c.message(&[T_OK], 2);
        assert!(c.ready() && !c.offer_overdue(10 * CLIENT_SYNC_TIMEOUT_MS));
    }

    #[test]
    fn a_received_pack_must_be_client_required() {
        let r = root("mp");
        let mut files = pack("p", 10);
        files[0] = f("mod.toml", b"id = \"p\"\nversion = \"0.1.0\"\nkind = \"data\"\nmultiplayer = \"local_only\"\n");
        let d = crate::packfiles::encode(&files);
        let rcv = Received { entry: Entry { id: "p".into(), version: "0.1.0".into(), hash: crate::packfiles::hash(&d), size: d.len() as u32 }, data: d, ms: 0 };
        assert!(store(&r, &rcv).unwrap_err().contains("client_required"));
        let bad_id = Received { entry: Entry { id: "..".into(), ..rcv.entry.clone() }, ..rcv.clone() };
        assert!(store(&r, &bad_id).is_err());
        assert!(!r.join("..").join("mod.toml").exists());
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn a_joiners_failure_text_is_bounded() {
        let o = offer("p", 10);
        let mut h = HostSync::new(vec![o], Tamper::Off);
        h.joined(2, 0);
        let long = format!("\u{1b}[2J{}", "x".repeat(5000));
        let out = h.message(2, &enc_fail(&ModsDiff::default(), &long), 1);
        let [HostOut::Kick(2, _, w)] = &out[..] else { panic!("{out:?}") };
        assert!(w.len() < 400 && !w.contains('\u{1b}'), "{}", w.len());
    }

    #[test]
    fn long_text_is_cut_on_a_character_boundary() {
        let why = "\u{e9}".repeat(600); // 1200 bytes
        let b = enc_fail(&ModsDiff::default(), &why);
        let mut r = Rd(&b[1..]);
        assert!(r.s16().is_some());
        let got = r.s16().expect("still UTF-8");
        assert!(got.len() <= 1024 && got.chars().all(|c| c == '\u{e9}'));
    }

    #[test]
    fn messages_round_trip() {
        let e = Entry { id: "steeds-extra".into(), version: "0.1.0".into(), hash: [3; 32], size: 1234 };
        let b = enc_offer(&[e.clone()]);
        let mut r = Rd(&b[1..]);
        assert_eq!(dec_entries(&mut r, true).unwrap(), vec![e]);
        assert!(r.end());
        let b = enc_done(&[("a".into(), [1; 32])]);
        let mut r = Rd(&b[1..]);
        assert_eq!(dec_entries(&mut r, false).unwrap()[0].hash, [1; 32]);
        assert!(CHANNEL.contains(':'));
    }
}
