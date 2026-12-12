//! Host session: handshake, peer table for N peers, validation, heartbeats, timeouts,
//! and relay helpers. Star topology: clients talk only to the host.

use crate::limits::{channel, Reliability};
use crate::rng::Rng;
use crate::session::{LeaveReason, SessionConfig, SessionError, Target};
use crate::transport::{ConnId, Transport, TransportEvent};
use crate::validate::{PeerValidator, SeqOut, Verdict, Violation};
use crate::wire::{self, kind, Hello, ModList, ModsDiff, PeerEntry, PeerId, Reject, RejectReason, Welcome, HOST_PEER, MAX_HELLO};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostEvent {
    /// `mods`: what the peer says it runs (PROTO 3); the same list as ours unless
    /// `refuse_mods_mismatch` is off.
    PeerJoined { peer: PeerId, name: String, mod_version: String, mods: ModList },
    PeerLeft { peer: PeerId, reason: LeaveReason },
    /// An application message from a joined peer. `from` comes from the connection.
    Message { from: PeerId, kind: u8, payload: Vec<u8> },
    /// A connection was refused during the handshake. `name` is the joiner's name when its HELLO
    /// was read, `detail` the text sent with the reject.
    HandshakeRejected { conn: ConnId, reason: RejectReason, name: String, detail: String },
    /// A message failed validation and was dropped. Never silent.
    Violation { peer: PeerId, violation: Violation },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Handshaking { since: u64 },
    Joined,
    Closing { until: u64 },
}

struct Peer {
    id: PeerId,
    state: State,
    name: String,
    mod_version: String,
    mods: ModList,
    caught_up: bool,
    last_recv: u64,
    last_ping: u64,
    rtt_ms: Option<u64>,
    val: PeerValidator,
    seq_out: SeqOut,
    strikes: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerInfo {
    pub peer: PeerId,
    pub name: String,
    pub mod_version: String,
    pub mods: ModList,
    pub caught_up: bool,
    pub rtt_ms: Option<u64>,
}

pub struct HostSession<T: Transport> {
    t: T,
    cfg: SessionConfig,
    max_peers: u16,
    session: u64,
    peers: HashMap<ConnId, Peer>,
    by_id: BTreeMap<PeerId, ConnId>,
    next_peer: PeerId,
    accepting: bool,
    now: u64,
    events: Vec<HostEvent>,
    stats_violations: u64,
}

impl<T: Transport> HostSession<T> {
    /// `max_peers` counts everyone, the host included.
    pub fn new(transport: T, cfg: SessionConfig, max_peers: u16, now_ms: u64) -> Self {
        let mut session = 0;
        let mut rng = Rng::from_entropy();
        while session == 0 {
            session = rng.next_u64();
        }
        HostSession {
            t: transport,
            cfg,
            max_peers: max_peers.max(1),
            session,
            peers: HashMap::new(),
            by_id: BTreeMap::new(),
            next_peer: HOST_PEER + 1,
            accepting: true,
            now: now_ms,
            events: Vec::new(),
            stats_violations: 0,
        }
    }

    pub fn session_id(&self) -> u64 {
        self.session
    }
    pub fn transport(&self) -> &T {
        &self.t
    }
    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.t
    }
    /// When false, new handshakes get `NotAccepting` (e.g. during scene transitions).
    pub fn set_accepting(&mut self, on: bool) {
        self.accepting = on;
    }
    pub fn violations(&self) -> u64 {
        self.stats_violations
    }

    /// Joined peers (host excluded), in peer-id order.
    pub fn peers(&self) -> Vec<PeerInfo> {
        self.by_id
            .values()
            .filter_map(|c| self.peers.get(c))
            .filter(|p| p.state == State::Joined)
            .map(|p| PeerInfo { peer: p.id, name: p.name.clone(), mod_version: p.mod_version.clone(), mods: p.mods.clone(), caught_up: p.caught_up, rtt_ms: p.rtt_ms })
            .collect()
    }

    /// The transport connection of a joined peer (the Steam backend maps it to a Steam id).
    pub fn conn_of(&self, peer: PeerId) -> Option<ConnId> {
        self.by_id.get(&peer).copied()
    }

    pub fn set_caught_up(&mut self, peer: PeerId, v: bool) -> Result<(), SessionError> {
        let c = *self.by_id.get(&peer).ok_or(SessionError::UnknownPeer(peer))?;
        self.peers.get_mut(&c).unwrap().caught_up = v;
        Ok(())
    }

    pub fn kick(&mut self, peer: PeerId, reason: RejectReason, detail: &str) -> Result<(), SessionError> {
        let c = *self.by_id.get(&peer).ok_or(SessionError::UnknownPeer(peer))?;
        self.reject(c, reason, detail);
        Ok(())
    }

    /// Sends from the host itself (origin = host). Returns how many peers it went to.
    /// A peer whose reliable send fails is dropped (`PeerLeft { reason: SendFailed }`
    /// on the next tick) and not counted; the other targets still get the message.
    pub fn send(&mut self, target: Target, kind: u8, payload: &[u8]) -> Result<usize, SessionError> {
        self.send_as(HOST_PEER, target, kind, payload)
    }

    /// Relays a message that came from `origin` (a joined peer, as given by
    /// `HostEvent::Message::from`). The origin field is stamped by the host.
    pub fn relay(&mut self, origin: PeerId, target: Target, kind: u8, payload: &[u8]) -> Result<usize, SessionError> {
        self.send_as(origin, target, kind, payload)
    }

    fn targets(&self, target: Target) -> Result<Vec<ConnId>, SessionError> {
        let joined = |p: &&Peer| p.state == State::Joined;
        Ok(match target {
            Target::One(id) => {
                let c = *self.by_id.get(&id).ok_or(SessionError::UnknownPeer(id))?;
                if self.peers[&c].state != State::Joined {
                    return Err(SessionError::UnknownPeer(id));
                }
                vec![c]
            }
            Target::CaughtUp | Target::CaughtUpExcept(_) | Target::Joined | Target::JoinedExcept(_) => {
                let except = match target {
                    Target::CaughtUpExcept(e) | Target::JoinedExcept(e) => Some(e),
                    _ => None,
                };
                let need_caught_up = matches!(target, Target::CaughtUp | Target::CaughtUpExcept(_));
                self.by_id
                    .values()
                    .filter(|c| {
                        let p = &self.peers[c];
                        joined(&p) && Some(p.id) != except && (!need_caught_up || p.caught_up)
                    })
                    .copied()
                    .collect()
            }
        })
    }

    fn send_as(&mut self, origin: PeerId, target: Target, kind: u8, payload: &[u8]) -> Result<usize, SessionError> {
        let rule = *self.cfg.rules.get(kind).ok_or(SessionError::UnknownKind(kind))?;
        if !rule.from_host || kind < kind::APP_FIRST {
            return Err(SessionError::NotAllowed(kind));
        }
        if payload.len() > rule.max_payload {
            return Err(SessionError::TooLarge { len: payload.len(), max: rule.max_payload });
        }
        let conns = self.targets(target)?;
        let mut buf = wire::encode(kind, origin, self.session, 0, payload);
        let mut n = 0;
        let mut broken = Vec::new();
        // Every target is attempted; one failing peer never stops the fan-out.
        for c in conns {
            let p = self.peers.get_mut(&c).unwrap();
            let seq = p.seq_out.next(rule.channel, rule.reliability);
            buf[12..16].copy_from_slice(&seq.to_le_bytes());
            match self.t.send(c, rule.channel, rule.reliability, &buf) {
                Ok(()) => n += 1,
                // A lost reliable message breaks that peer's stream (its seq is spent).
                Err(_) if rule.reliability == Reliability::ReliableOrdered => broken.push(c),
                Err(_) => {}
            }
        }
        for c in broken {
            if let Some(p) = self.peers.remove(&c) {
                self.t.disconnect(c);
                if p.state == State::Joined {
                    self.left(c, p.id, LeaveReason::SendFailed);
                }
            }
        }
        Ok(n)
    }

    /// Session-internal send to one connection (no whitelist direction check needed).
    fn send_internal(&mut self, c: ConnId, kind: u8, payload: &[u8]) {
        let Some(rule) = self.cfg.rules.get(kind).copied() else { return };
        let session = self.session;
        let Some(p) = self.peers.get_mut(&c) else { return };
        let seq = p.seq_out.next(rule.channel, rule.reliability);
        let b = wire::encode(kind, HOST_PEER, session, seq, payload);
        let _ = self.t.send(c, rule.channel, rule.reliability, &b);
    }

    fn broadcast_internal(&mut self, kind: u8, payload: &[u8], except: Option<ConnId>) {
        let conns: Vec<ConnId> = self.peers.iter().filter(|(c, p)| p.state == State::Joined && Some(**c) != except).map(|(c, _)| *c).collect();
        for c in conns {
            self.send_internal(c, kind, payload);
        }
    }

    /// Sends REJECT, then closes the connection after `reject_linger_ms`.
    fn reject(&mut self, c: ConnId, reason: RejectReason, detail: &str) {
        let Some(p) = self.peers.get(&c) else { return };
        let was = p.state;
        let id = p.id;
        if matches!(was, State::Closing { .. }) {
            return;
        }
        self.send_internal(c, kind::REJECT, &Reject { reason, detail: detail.into() }.encode());
        let until = self.now + self.cfg.timing.reject_linger_ms;
        let p = self.peers.get_mut(&c).unwrap();
        p.state = State::Closing { until };
        let name = p.name.clone();
        match was {
            State::Handshaking { .. } => self.events.push(HostEvent::HandshakeRejected { conn: c, reason, name, detail: detail.into() }),
            State::Joined => self.left(c, id, LeaveReason::Rejected(reason)),
            State::Closing { .. } => {}
        }
    }

    /// Bookkeeping for a joined peer leaving (the conn may still be lingering).
    fn left(&mut self, c: ConnId, id: PeerId, reason: LeaveReason) {
        self.by_id.remove(&id);
        self.events.push(HostEvent::PeerLeft { peer: id, reason });
        self.broadcast_internal(kind::PEER_LEFT, &id.to_le_bytes(), Some(c));
    }

    fn joined_count(&self) -> usize {
        self.peers.values().filter(|p| p.state == State::Joined).count()
    }

    fn violation(&mut self, c: ConnId, v: Violation, reliability: Reliability) {
        self.stats_violations += 1;
        let p = self.peers.get_mut(&c).unwrap();
        p.strikes += 1;
        let (id, strikes) = (p.id, p.strikes);
        self.events.push(HostEvent::Violation { peer: id, violation: v.clone() });
        // A dropped reliable message desyncs the stream: kick at once.
        if v.breaks_stream(reliability) || strikes >= self.cfg.timing.max_strikes {
            self.reject(c, RejectReason::Misbehaving, &format!("{v:?}"));
        }
    }

    fn on_hello(&mut self, c: ConnId, ch: u8, rel: Reliability, data: &[u8]) {
        let env = match wire::decode(data) {
            Ok(e) => e,
            Err(_) => return self.reject(c, RejectReason::Malformed, "bad envelope"),
        };
        if env.kind != kind::HELLO || ch != channel::CONTROL || rel != Reliability::ReliableOrdered || env.session != 0 || env.seq != 0 || env.payload.len() > MAX_HELLO {
            return self.reject(c, RejectReason::Malformed, "expected hello");
        }
        // The proto first: another protocol may lay HELLO out differently (PROTO 3 added the
        // mods list), and such a peer must hear Protocol, not Malformed.
        let mine = self.cfg.identity.proto;
        match wire::peek_proto(env.payload) {
            Some(p) if p != mine => return self.reject(c, RejectReason::Protocol, &format!("proto {p} != {mine}")),
            None => return self.reject(c, RejectReason::Malformed, "bad hello"),
            _ => {}
        }
        let Ok(h) = Hello::decode(env.payload) else { return self.reject(c, RejectReason::Malformed, "bad hello") };
        // Named from here on, so every refusal below reports who it was (HandshakeRejected.name).
        self.peers.get_mut(&c).unwrap().name = h.name.clone();
        let me = &self.cfg.identity;
        if h.game_build_hash != me.game_build_hash {
            return self.reject(c, RejectReason::GameBuild, "game build differs");
        }
        // Exact build match (Stephen 2026-12-12): the full loader version, not just the crate's.
        if h.mod_version != me.mod_version {
            let d = wire::VersionDiff { host: me.mod_version.clone(), joiner: h.mod_version.clone() };
            return self.reject(c, RejectReason::ModVersion, &d.encode());
        }
        // Mods before capacity: a joiner with other mods must fix that whether or not there is room.
        if self.cfg.refuse_mods_mismatch {
            let d = ModsDiff::between(&me.mods, &h.mods);
            if !d.is_empty() {
                return self.reject(c, RejectReason::ModsMismatch, &d.encode());
            }
        }
        if !self.accepting {
            return self.reject(c, RejectReason::NotAccepting, "not accepting joins now");
        }
        if self.joined_count() + 1 >= self.max_peers as usize {
            return self.reject(c, RejectReason::Full, "session full");
        }
        if self.next_peer == u16::MAX {
            return self.reject(c, RejectReason::Full, "peer ids exhausted");
        }
        let id = self.next_peer;
        self.next_peer += 1;
        let mut list = vec![PeerEntry { peer: HOST_PEER, name: self.cfg.identity.name.clone() }];
        list.extend(self.peers().into_iter().map(|p| PeerEntry { peer: p.peer, name: p.name }));
        {
            let p = self.peers.get_mut(&c).unwrap();
            p.id = id;
            p.state = State::Joined;
            p.name = h.name.clone();
            p.mod_version = h.mod_version.clone();
            p.mods = h.mods.clone();
            p.caught_up = false;
            p.last_ping = self.now;
            p.val.accept_hello();
        }
        self.by_id.insert(id, c);
        let w = Welcome { peer: id, session: self.session, max_peers: self.max_peers, peers: list, host_mods: self.cfg.identity.mods.clone() };
        self.send_internal(c, kind::WELCOME, &w.encode());
        self.broadcast_internal(kind::PEER_JOINED, &wire::encode_peer_joined(&PeerEntry { peer: id, name: h.name.clone() }), Some(c));
        self.events.push(HostEvent::PeerJoined { peer: id, name: h.name, mod_version: h.mod_version, mods: h.mods });
    }

    fn on_message(&mut self, c: ConnId, ch: u8, rel: Reliability, data: Vec<u8>) {
        let Some(p) = self.peers.get_mut(&c) else { return };
        p.last_recv = self.now;
        match p.state {
            State::Closing { .. } => {}
            State::Handshaking { .. } => self.on_hello(c, ch, rel, &data),
            State::Joined => {
                let env = match wire::decode(&data) {
                    Ok(e) => e,
                    Err(_) => return self.violation(c, Violation::Malformed, rel),
                };
                let (session, now) = (self.session, self.now);
                let res = p.val.check(&self.cfg.rules, false, &env, ch, rel, session, now);
                match res {
                    Ok(Verdict::Stale) => {}
                    Ok(Verdict::Deliver) => match env.kind {
                        kind::PING => {
                            let pl = env.payload.to_vec();
                            self.send_internal(c, kind::PONG, &pl);
                        }
                        kind::PONG => {
                            if let Ok(t) = wire::decode_u64(env.payload) {
                                p.rtt_ms = Some(now.saturating_sub(t));
                            }
                        }
                        k if k >= kind::APP_FIRST => {
                            // env.origin is ignored: the sender is the connection's peer.
                            let ev = HostEvent::Message { from: p.id, kind: k, payload: env.payload.to_vec() };
                            self.events.push(ev);
                        }
                        _ => {}
                    },
                    Err(v) => self.violation(c, v, rel),
                }
            }
        }
    }

    /// Polls the transport, runs handshakes, validation, heartbeats and timeouts.
    pub fn tick(&mut self, now_ms: u64) -> Vec<HostEvent> {
        self.now = self.now.max(now_ms);
        let now = self.now;
        let mut evs = Vec::new();
        self.t.poll(now, &mut evs);
        for ev in evs {
            match ev {
                TransportEvent::Connected(c) => {
                    self.peers.entry(c).or_insert(Peer {
                        id: 0,
                        state: State::Handshaking { since: now },
                        name: String::new(),
                        mod_version: String::new(),
                        mods: ModList::default(),
                        caught_up: false,
                        last_recv: now,
                        last_ping: now,
                        rtt_ms: None,
                        val: PeerValidator::default(),
                        seq_out: SeqOut::default(),
                        strikes: 0,
                    });
                }
                TransportEvent::Disconnected(c, r) => {
                    if let Some(p) = self.peers.remove(&c) {
                        if p.state == State::Joined {
                            self.left(c, p.id, LeaveReason::Transport(r));
                        }
                    }
                }
                TransportEvent::Message { conn, channel, reliability, data } => self.on_message(conn, channel, reliability, data),
            }
        }
        // Timers.
        let t = self.cfg.timing.clone();
        let conns: Vec<ConnId> = self.peers.keys().copied().collect();
        for c in conns {
            let Some(p) = self.peers.get(&c) else { continue };
            match p.state {
                State::Handshaking { since } if now.saturating_sub(since) > t.handshake_timeout_ms => {
                    self.events.push(HostEvent::HandshakeRejected { conn: c, reason: RejectReason::HandshakeTimeout, name: String::new(), detail: String::new() });
                    self.peers.remove(&c);
                    self.t.disconnect(c);
                }
                State::Closing { until } if now >= until => {
                    self.peers.remove(&c);
                    self.t.disconnect(c);
                }
                State::Joined if now.saturating_sub(p.last_recv) > t.timeout_ms => {
                    let id = p.id;
                    self.peers.remove(&c);
                    self.t.disconnect(c);
                    self.left(c, id, LeaveReason::Timeout);
                }
                State::Joined if now.saturating_sub(p.last_ping) >= t.ping_interval_ms => {
                    self.peers.get_mut(&c).unwrap().last_ping = now;
                    self.send_internal(c, kind::PING, &now.to_le_bytes());
                }
                _ => {}
            }
        }
        std::mem::take(&mut self.events)
    }

    /// Closes every connection.
    pub fn shutdown(&mut self) {
        for c in self.peers.keys().copied().collect::<Vec<_>>() {
            self.t.disconnect(c);
        }
        self.peers.clear();
        self.by_id.clear();
    }
}
