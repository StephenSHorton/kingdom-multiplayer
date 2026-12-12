//! Client session: sends HELLO, waits for WELCOME/REJECT, then validates everything
//! from the host. Traffic from any connection other than the host is refused.

use crate::limits::{channel, Reliability, SendError};
use crate::session::{LeaveReason, SessionConfig, SessionError};
use crate::transport::{ConnId, Transport, TransportEvent};
use crate::validate::{PeerValidator, SeqOut, Verdict, Violation};
use crate::wire::{self, kind, Hello, ModList, PeerEntry, PeerId, Reject, RejectReason, Welcome};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientEvent {
    /// `host_mods`: what the host says it runs (PROTO 3).
    Welcomed { peer: PeerId, session: u64, max_peers: u16, peers: Vec<PeerEntry>, host_mods: ModList },
    Rejected(Reject),
    PeerJoined(PeerEntry),
    PeerLeft(PeerId),
    /// An application message. `origin` is the peer the host says it came from
    /// (the host stamps it; clients only accept traffic from the host).
    Message { origin: PeerId, kind: u8, payload: Vec<u8> },
    Violation(Violation),
    Disconnected(LeaveReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientState {
    Handshaking,
    Joined,
    Closed,
}

pub struct ClientSession<T: Transport> {
    t: T,
    cfg: SessionConfig,
    host: ConnId,
    state: ClientState,
    peer: PeerId,
    session: u64,
    started: u64,
    now: u64,
    last_recv: u64,
    last_ping: u64,
    rtt_ms: Option<u64>,
    val: PeerValidator,
    seq_out: SeqOut,
    strikes: u32,
    events: Vec<ClientEvent>,
    /// Reliable non-CONTROL messages that overtook WELCOME (ordering is per channel).
    early: Vec<(u8, Vec<u8>)>,
    early_bytes: usize,
    /// Why the session ended (None while it runs or after a local `close`).
    leave_reason: Option<LeaveReason>,
    /// Everyone in the session as the host announced it (host included), and its cap.
    roster: Vec<PeerEntry>,
    max_peers: u16,
    /// The host's mods from WELCOME.
    host_mods: ModList,
    /// The host's REJECT (reason and detail), when it refused or kicked us.
    rejection: Option<Reject>,
}

/// Bound on messages held before WELCOME.
const EARLY_MAX_MSGS: usize = 256;
const EARLY_MAX_BYTES: usize = 4 * crate::limits::MAX_MESSAGE;

impl<T: Transport> ClientSession<T> {
    /// Connects and queues the HELLO at once.
    pub fn connect(mut transport: T, addr: T::Addr, cfg: SessionConfig, now_ms: u64) -> Result<Self, SendError> {
        let host = transport.connect(addr, now_ms)?;
        let id = &cfg.identity;
        let hello = Hello { proto: id.proto, game_build_hash: id.game_build_hash, mod_version: id.mod_version.clone(), name: id.name.clone(), mods: id.mods.clone() };
        let mut seq_out = SeqOut::default();
        let seq = seq_out.next(channel::CONTROL, Reliability::ReliableOrdered);
        transport.send(host, channel::CONTROL, Reliability::ReliableOrdered, &wire::encode(kind::HELLO, 0, 0, seq, &hello.encode()))?;
        Ok(ClientSession {
            t: transport,
            cfg,
            host,
            state: ClientState::Handshaking,
            peer: 0,
            session: 0,
            started: now_ms,
            now: now_ms,
            last_recv: now_ms,
            last_ping: now_ms,
            rtt_ms: None,
            val: PeerValidator::default(),
            seq_out,
            strikes: 0,
            events: Vec::new(),
            early: Vec::new(),
            early_bytes: 0,
            leave_reason: None,
            roster: Vec::new(),
            max_peers: 0,
            host_mods: ModList::default(),
            rejection: None,
        })
    }

    pub fn state(&self) -> ClientState {
        self.state
    }
    pub fn peer_id(&self) -> PeerId {
        self.peer
    }
    pub fn session_id(&self) -> u64 {
        self.session
    }
    pub fn rtt_ms(&self) -> Option<u64> {
        self.rtt_ms
    }
    pub fn transport(&self) -> &T {
        &self.t
    }
    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.t
    }

    /// Sends an application message to the host.
    pub fn send(&mut self, kind: u8, payload: &[u8]) -> Result<(), SessionError> {
        self.send_with_origin(kind, 0, payload)
    }

    /// Test hook: sends with an arbitrary origin field (the host must ignore it).
    #[doc(hidden)]
    pub fn send_with_origin(&mut self, kind: u8, origin: PeerId, payload: &[u8]) -> Result<(), SessionError> {
        if self.state != ClientState::Joined {
            return Err(SessionError::NotJoined);
        }
        let rule = *self.cfg.rules.get(kind).ok_or(SessionError::UnknownKind(kind))?;
        if !rule.from_client || kind < kind::APP_FIRST {
            return Err(SessionError::NotAllowed(kind));
        }
        if payload.len() > rule.max_payload {
            return Err(SessionError::TooLarge { len: payload.len(), max: rule.max_payload });
        }
        let seq = self.seq_out.next(rule.channel, rule.reliability);
        self.t.send(self.host, rule.channel, rule.reliability, &wire::encode(kind, origin, self.session, seq, payload))?;
        Ok(())
    }

    fn send_internal(&mut self, kind: u8, payload: &[u8]) {
        let Some(rule) = self.cfg.rules.get(kind).copied() else { return };
        let seq = self.seq_out.next(rule.channel, rule.reliability);
        let _ = self.t.send(self.host, rule.channel, rule.reliability, &wire::encode(kind, 0, self.session, seq, payload));
    }

    pub fn close(&mut self) {
        if self.state != ClientState::Closed {
            self.t.disconnect(self.host);
            self.state = ClientState::Closed;
        }
    }

    /// The session as the host announced it: every peer (host included) and the cap.
    pub fn roster(&self) -> (&[PeerEntry], u16) {
        (&self.roster, self.max_peers)
    }

    /// The mods the host said it runs (empty before WELCOME).
    pub fn host_mods(&self) -> &ModList {
        &self.host_mods
    }

    /// The host's REJECT with its detail (for `ModsMismatch`, a [`crate::wire::ModsDiff`]).
    pub fn rejection(&self) -> Option<&Reject> {
        self.rejection.as_ref()
    }

    /// Why the session ended: rejected (with the host's reason), timed out, transport loss.
    pub fn leave_reason(&self) -> Option<LeaveReason> {
        self.leave_reason
    }

    fn fail(&mut self, reason: LeaveReason) {
        if self.state != ClientState::Closed {
            self.t.disconnect(self.host);
            self.state = ClientState::Closed;
            self.leave_reason = Some(reason);
            self.events.push(ClientEvent::Disconnected(reason));
        }
    }

    fn on_message(&mut self, ch: u8, rel: Reliability, data: &[u8]) {
        self.last_recv = self.now;
        let env = match wire::decode(data) {
            Ok(e) => e,
            Err(_) => {
                self.events.push(ClientEvent::Violation(Violation::Malformed));
                return self.fail(LeaveReason::Violation);
            }
        };
        if self.state == ClientState::Handshaking && ch != channel::CONTROL {
            // Sent by the host after WELCOME but overtook it on another channel.
            if rel == Reliability::ReliableOrdered {
                self.early_bytes += data.len();
                self.early.push((ch, data.to_vec()));
                if self.early.len() > EARLY_MAX_MSGS || self.early_bytes > EARLY_MAX_BYTES {
                    self.events.push(ClientEvent::Violation(Violation::Malformed));
                    self.fail(LeaveReason::Violation);
                }
            }
            // Unreliable before WELCOME: dropped quietly.
            return;
        }
        if self.state == ClientState::Handshaking {
            let ok_frame = ch == channel::CONTROL && rel == Reliability::ReliableOrdered && env.seq == 0;
            match env.kind {
                kind::WELCOME if ok_frame => match Welcome::decode(env.payload) {
                    Ok(w) if w.session == env.session && w.session != 0 => {
                        self.state = ClientState::Joined;
                        self.peer = w.peer;
                        self.session = w.session;
                        self.last_ping = self.now;
                        // WELCOME consumed seq 0 on CONTROL.
                        self.val.accept_hello();
                        self.roster = w.peers.clone();
                        self.max_peers = w.max_peers;
                        self.host_mods = w.host_mods.clone();
                        self.events.push(ClientEvent::Welcomed { peer: w.peer, session: w.session, max_peers: w.max_peers, peers: w.peers, host_mods: w.host_mods });
                        // Replay what overtook WELCOME, in arrival order (per channel order holds).
                        let early = std::mem::take(&mut self.early);
                        self.early_bytes = 0;
                        for (ch, d) in early {
                            if self.state == ClientState::Joined {
                                self.on_message(ch, Reliability::ReliableOrdered, &d);
                            }
                        }
                    }
                    _ => {
                        self.events.push(ClientEvent::Violation(Violation::Malformed));
                        self.fail(LeaveReason::Violation);
                    }
                },
                kind::REJECT if ok_frame => {
                    let r = Reject::decode(env.payload).unwrap_or(Reject { reason: RejectReason::Unknown, detail: String::new() });
                    let reason = r.reason;
                    self.rejection = Some(r.clone());
                    self.events.push(ClientEvent::Rejected(r));
                    self.fail(LeaveReason::Rejected(reason));
                }
                _ => {
                    self.events.push(ClientEvent::Violation(Violation::Malformed));
                    self.fail(LeaveReason::Violation);
                }
            }
            return;
        }
        if self.state != ClientState::Joined {
            return;
        }
        match self.val.check(&self.cfg.rules, true, &env, ch, rel, self.session, self.now) {
            Ok(Verdict::Stale) => {}
            Ok(Verdict::Deliver) => match env.kind {
                kind::PING => {
                    let pl = env.payload.to_vec();
                    self.send_internal(kind::PONG, &pl);
                }
                kind::PONG => {
                    if let Ok(t) = wire::decode_u64(env.payload) {
                        self.rtt_ms = Some(self.now.saturating_sub(t));
                    }
                }
                kind::PEER_JOINED => match wire::decode_peer_joined(env.payload) {
                    Ok(p) => {
                        self.roster.retain(|e| e.peer != p.peer);
                        self.roster.push(p.clone());
                        self.events.push(ClientEvent::PeerJoined(p))
                    }
                    Err(_) => self.events.push(ClientEvent::Violation(Violation::Malformed)),
                },
                kind::PEER_LEFT => match wire::decode_u16(env.payload) {
                    Ok(p) => {
                        self.roster.retain(|e| e.peer != p);
                        self.events.push(ClientEvent::PeerLeft(p))
                    }
                    Err(_) => self.events.push(ClientEvent::Violation(Violation::Malformed)),
                },
                kind::REJECT => {
                    let r = Reject::decode(env.payload).unwrap_or(Reject { reason: RejectReason::Kicked, detail: String::new() });
                    let reason = r.reason;
                    self.rejection = Some(r.clone());
                    self.events.push(ClientEvent::Rejected(r));
                    self.fail(LeaveReason::Rejected(reason));
                }
                k if k >= kind::APP_FIRST => {
                    self.events.push(ClientEvent::Message { origin: env.origin, kind: k, payload: env.payload.to_vec() });
                }
                _ => {}
            },
            Err(v) => {
                self.events.push(ClientEvent::Violation(v.clone()));
                self.strikes += 1;
                if v.breaks_stream(rel) || self.strikes >= self.cfg.timing.max_strikes {
                    self.fail(LeaveReason::Violation);
                }
            }
        }
    }

    pub fn tick(&mut self, now_ms: u64) -> Vec<ClientEvent> {
        self.now = self.now.max(now_ms);
        let now = self.now;
        let mut evs = Vec::new();
        self.t.poll(now, &mut evs);
        for ev in evs {
            match ev {
                TransportEvent::Connected(_) => {}
                TransportEvent::Disconnected(c, r) if c == self.host => {
                    if self.state != ClientState::Closed {
                        self.state = ClientState::Closed;
                        self.leave_reason = Some(LeaveReason::Transport(r));
                        self.events.push(ClientEvent::Disconnected(LeaveReason::Transport(r)));
                    }
                }
                TransportEvent::Disconnected(..) => {}
                TransportEvent::Message { conn, channel, reliability, data } => {
                    if conn != self.host {
                        // Only the host may talk to us.
                        self.t.disconnect(conn);
                        self.events.push(ClientEvent::Violation(Violation::NotFromHost));
                    } else if self.state != ClientState::Closed {
                        self.on_message(channel, reliability, &data);
                    }
                }
            }
        }
        let (hs_to, to, ping) = (self.cfg.timing.handshake_timeout_ms, self.cfg.timing.timeout_ms, self.cfg.timing.ping_interval_ms);
        match self.state {
            ClientState::Handshaking if now.saturating_sub(self.started) > hs_to => self.fail(LeaveReason::Timeout),
            ClientState::Joined if now.saturating_sub(self.last_recv) > to => self.fail(LeaveReason::Timeout),
            ClientState::Joined if now.saturating_sub(self.last_ping) >= ping => {
                self.last_ping = now;
                self.send_internal(kind::PING, &now.to_le_bytes());
            }
            _ => {}
        }
        std::mem::take(&mut self.events)
    }
}
