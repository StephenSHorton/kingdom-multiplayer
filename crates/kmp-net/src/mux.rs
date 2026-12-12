//! Two game copies per PC (docs/design/TWO-COPIES-PER-PC.md): a transport wrapper under the
//! session layer that adds
//! - a **local listener** (127.0.0.1) next to the primary link, and
//! - **forwarding**: a client copy relays a second local copy's raw kmp traffic to the host over
//!   its own link, as sub-peer `k`; the host turns each sub-peer into a virtual connection.
//!
//! `HostSession` / `ClientSession` run unchanged on top: every copy does its own handshake end
//! to end and gets its own peer id.
//!
//! Role is implicit: after `connect()` the wrapper is a client (forwards local conns upstream);
//! before, it is a host (local conns are direct peers, sub-peer frames from primary conns are
//! demultiplexed).

use crate::limits::{channel, Reliability, SendError};
use crate::transport::{ConnId, DisconnectReason, Transport, TransportEvent};
use crate::wire::ENVELOPE_VERSION;
use std::collections::{BTreeMap, HashMap, HashSet};

/// First byte of a forward frame (never `ENVELOPE_VERSION`).
pub const FWD_TAG: u8 = 0xF7;
pub const FWD_HEADER: usize = 4;
pub mod op {
    pub const DATA: u8 = 1;
    pub const CLOSE: u8 = 2;
}
/// Sub-peers one link may carry (the host refuses more).
pub const MAX_SUBS_PER_CONN: usize = 3;
/// Session-visible id of local listener conn `c`: `LOCAL_BASE + c`.
pub const LOCAL_BASE: ConnId = 0x4000_0000;
/// Session-visible ids of host-side sub-peers start here.
pub const SUB_BASE: ConnId = 0x8000_0000;

const _: () = assert!(ENVELOPE_VERSION != FWD_TAG);
// Session messages leave room for this header (wire.rs MAX_PAYLOAD / MAX_UNRELIABLE_PAYLOAD).
const _: () = assert!(crate::wire::FWD_RESERVE == FWD_HEADER);

pub fn encode_fwd(op: u8, sub: u16, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(FWD_HEADER + payload.len());
    v.push(FWD_TAG);
    v.push(op);
    v.extend_from_slice(&sub.to_le_bytes());
    v.extend_from_slice(payload);
    v
}

/// `(op, sub, payload)` of a forward frame; `None` for anything else.
pub fn decode_fwd(b: &[u8]) -> Option<(u8, u16, &[u8])> {
    if b.len() < FWD_HEADER || b[0] != FWD_TAG {
        return None;
    }
    Some((b[1], u16::from_le_bytes([b[2], b[3]]), &b[FWD_HEADER..]))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MuxStats {
    pub subs_opened: u64,
    pub subs_closed: u64,
    pub subs_refused: u64,
    pub local_direct_opened: u64,
    pub fwd_msgs_up: u64,
    pub fwd_bytes_up: u64,
    pub fwd_msgs_down: u64,
    pub fwd_bytes_down: u64,
    /// Data for a sub-peer that is closed or unknown.
    pub dropped_closed_sub: u64,
    /// Forwarded messages that no longer fit with the 4-byte header.
    pub dropped_oversize: u64,
    /// Forward frames the role does not take (e.g. from a local conn).
    pub dropped_unexpected: u64,
}

pub struct Mux<T: Transport, L: Transport = T> {
    inner: T,
    local: Option<L>,
    local_desc: String,
    /// Client role: the conn to the host.
    upstream: Option<ConnId>,
    up_closed: bool,
    forwarding: bool,
    /// Client role: local conn <-> sub-peer id.
    fwd: BTreeMap<ConnId, u16>,
    fwd_rev: HashMap<u16, ConnId>,
    /// Client role: local conns refused (their queued messages are ignored, not re-refused).
    refused_local: HashSet<ConnId>,
    next_sub: u16,
    /// Host role: (primary conn, sub) <-> virtual conn.
    subs: HashMap<(ConnId, u16), ConnId>,
    sub_rev: BTreeMap<ConnId, (ConnId, u16)>,
    closed_subs: HashSet<(ConnId, u16)>,
    next_virtual: ConnId,
    /// Host role: local direct conns that are open.
    local_direct: HashSet<ConnId>,
    pending: Vec<TransportEvent>,
    log: Vec<String>,
    stats: MuxStats,
}

impl<T: Transport, L: Transport> Mux<T, L> {
    pub fn new(inner: T) -> Self {
        Mux {
            inner,
            local: None,
            local_desc: String::new(),
            upstream: None,
            up_closed: false,
            forwarding: false,
            fwd: BTreeMap::new(),
            fwd_rev: HashMap::new(),
            refused_local: HashSet::new(),
            next_sub: 1,
            subs: HashMap::new(),
            sub_rev: BTreeMap::new(),
            closed_subs: HashSet::new(),
            next_virtual: SUB_BASE + 1,
            local_direct: HashSet::new(),
            pending: Vec::new(),
            log: Vec::new(),
            stats: MuxStats::default(),
        }
    }

    pub fn inner(&self) -> &T {
        &self.inner
    }
    pub fn inner_mut(&mut self) -> &mut T {
        &mut self.inner
    }
    pub fn stats(&self) -> &MuxStats {
        &self.stats
    }
    /// Log lines since the last call (the loader writes them to kmp.log).
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }
    pub fn is_client(&self) -> bool {
        self.upstream.is_some()
    }
    pub fn local_attached(&self) -> bool {
        self.local.is_some()
    }
    pub fn local_desc(&self) -> &str {
        &self.local_desc
    }

    /// Attaches the local (127.0.0.1) listener. Host: its conns are direct peers. Client: its
    /// conns are forwarded once `set_forwarding(true)`.
    pub fn attach_local(&mut self, l: L, desc: &str) {
        self.local = Some(l);
        self.local_desc = desc.to_string();
        let role = if self.is_client() { "client forwards local copies from" } else { "host also listens on" };
        self.log.push(format!("local copy: {role} {desc}"));
    }

    /// Client: start (or stop) forwarding local conns. Call after our own WELCOME, so the host
    /// is known to speak this protocol.
    pub fn set_forwarding(&mut self, on: bool) {
        self.forwarding = on;
    }

    /// Local copies connected right now (host: direct local peers; client: forwarded sub-peers).
    pub fn local_peers(&self) -> usize {
        if self.is_client() {
            self.fwd.len()
        } else {
            self.local_direct.len()
        }
    }

    /// Host: sub-peers currently open, as (session conn, primary conn, sub id).
    pub fn sub_peers(&self) -> Vec<(ConnId, ConnId, u16)> {
        self.sub_rev.iter().map(|(v, (c, s))| (*v, *c, *s)).collect()
    }

    /// The primary-link conn a session conn rides on (itself for primary conns, the parent for
    /// sub-peers, `None` for local conns).
    pub fn primary_conn_of(&self, conn: ConnId) -> Option<ConnId> {
        if conn >= SUB_BASE {
            self.sub_rev.get(&conn).map(|(c, _)| *c)
        } else if conn >= LOCAL_BASE {
            None
        } else {
            Some(conn)
        }
    }

    // ---- client role

    fn close_fwd(&mut self, lc: ConnId, why: &str, tell_host: bool) {
        let Some(sub) = self.fwd.remove(&lc) else { return };
        self.fwd_rev.remove(&sub);
        self.stats.subs_closed += 1;
        if tell_host {
            if let (Some(up), false) = (self.upstream, self.up_closed) {
                let _ = self.inner.send(up, channel::CONTROL, Reliability::ReliableOrdered, &encode_fwd(op::CLOSE, sub, &[]));
            }
        }
        self.log.push(format!("forward: sub-peer {sub} closed ({why})"));
    }

    fn close_all_fwd(&mut self, why: &str) {
        let lcs: Vec<ConnId> = self.fwd.keys().copied().collect();
        for lc in lcs {
            if let Some(l) = self.local.as_mut() {
                l.disconnect(lc);
            }
            self.close_fwd(lc, why, false);
        }
    }

    fn open_fwd(&mut self, lc: ConnId) -> Option<u16> {
        if let Some(s) = self.fwd.get(&lc) {
            return Some(*s);
        }
        if self.refused_local.contains(&lc) {
            return None;
        }
        let refuse = if !self.forwarding {
            Some("forwarding not open yet")
        } else if self.up_closed {
            Some("link to the host is closed")
        } else if self.fwd.len() >= MAX_SUBS_PER_CONN {
            Some("too many local copies")
        } else if self.next_sub == 0 {
            Some("sub-peer ids used up")
        } else {
            None
        };
        if let Some(why) = refuse {
            self.stats.subs_refused += 1;
            self.refused_local.insert(lc);
            if let Some(l) = self.local.as_mut() {
                l.disconnect(lc);
            }
            self.log.push(format!("forward: local copy (local conn {lc}) refused: {why}"));
            return None;
        }
        let sub = self.next_sub;
        self.next_sub = self.next_sub.wrapping_add(1);
        self.fwd.insert(lc, sub);
        self.fwd_rev.insert(sub, lc);
        self.stats.subs_opened += 1;
        self.log.push(format!("forward: sub-peer {sub} for local copy (local conn {lc}) -> host"));
        Some(sub)
    }

    fn client_local_event(&mut self, ev: TransportEvent) {
        match ev {
            TransportEvent::Connected(lc) => {
                self.open_fwd(lc);
            }
            TransportEvent::Disconnected(lc, r) => {
                self.refused_local.remove(&lc);
                self.close_fwd(lc, &format!("local copy gone: {r:?}"), true)
            }
            TransportEvent::Message { conn: lc, channel: ch, reliability: rel, data } => {
                let Some(sub) = self.open_fwd(lc) else { return };
                let Some(up) = self.upstream else { return };
                let frame = encode_fwd(op::DATA, sub, &data);
                match self.inner.send(up, ch, rel, &frame) {
                    Ok(()) => {
                        self.stats.fwd_msgs_up += 1;
                        self.stats.fwd_bytes_up += data.len() as u64;
                    }
                    Err(e) => {
                        if matches!(e, SendError::TooLarge { .. }) {
                            self.stats.dropped_oversize += 1;
                        }
                        if rel == Reliability::ReliableOrdered {
                            // A lost reliable message breaks the copy's stream: end it cleanly.
                            if let Some(l) = self.local.as_mut() {
                                l.disconnect(lc);
                            }
                            self.close_fwd(lc, &format!("send to host failed: {e}"), true);
                        }
                    }
                }
            }
        }
    }

    fn client_inner_event(&mut self, ev: TransportEvent, out: &mut Vec<TransportEvent>) {
        let up = self.upstream;
        match ev {
            TransportEvent::Message { conn, channel: ch, reliability: rel, data } if Some(conn) == up => match decode_fwd(&data) {
                Some((op::DATA, sub, payload)) => {
                    let Some(&lc) = self.fwd_rev.get(&sub) else {
                        self.stats.dropped_closed_sub += 1;
                        return;
                    };
                    let r = match self.local.as_mut() {
                        Some(l) => l.send(lc, ch, rel, payload),
                        None => Err(SendError::UnknownConn),
                    };
                    match r {
                        Ok(()) => {
                            self.stats.fwd_msgs_down += 1;
                            self.stats.fwd_bytes_down += payload.len() as u64;
                        }
                        Err(e) if rel == Reliability::ReliableOrdered => {
                            if let Some(l) = self.local.as_mut() {
                                l.disconnect(lc);
                            }
                            self.close_fwd(lc, &format!("send to local copy failed: {e}"), true);
                        }
                        Err(_) => {}
                    }
                }
                Some((op::CLOSE, sub, _)) => {
                    if let Some(&lc) = self.fwd_rev.get(&sub) {
                        if let Some(l) = self.local.as_mut() {
                            l.disconnect(lc);
                        }
                        self.close_fwd(lc, "host closed it", false);
                    }
                }
                Some(_) => self.stats.dropped_unexpected += 1,
                None => out.push(TransportEvent::Message { conn, channel: ch, reliability: rel, data }),
            },
            TransportEvent::Disconnected(c, r) if Some(c) == up => {
                self.up_closed = true;
                self.close_all_fwd(&format!("link to the host lost: {r:?}"));
                out.push(TransportEvent::Disconnected(c, r));
            }
            other => out.push(other),
        }
    }

    // ---- host role

    fn host_inner_event(&mut self, ev: TransportEvent, out: &mut Vec<TransportEvent>) {
        match ev {
            TransportEvent::Message { conn: c, channel: ch, reliability: rel, data } => match decode_fwd(&data) {
                None => out.push(TransportEvent::Message { conn: c, channel: ch, reliability: rel, data }),
                Some((op::DATA, sub, payload)) => {
                    let key = (c, sub);
                    if self.closed_subs.contains(&key) {
                        self.stats.dropped_closed_sub += 1;
                        return;
                    }
                    let v = match self.subs.get(&key) {
                        Some(v) => *v,
                        None => {
                            let n = self.sub_rev.values().filter(|(p, _)| *p == c).count();
                            if n >= MAX_SUBS_PER_CONN || self.next_virtual == ConnId::MAX {
                                self.stats.subs_refused += 1;
                                self.closed_subs.insert(key);
                                let _ = self.inner.send(c, channel::CONTROL, Reliability::ReliableOrdered, &encode_fwd(op::CLOSE, sub, &[]));
                                self.log.push(format!("forward: sub-peer {sub} of conn {c} refused ({n} already open)"));
                                return;
                            }
                            let v = self.next_virtual;
                            self.next_virtual += 1;
                            self.subs.insert(key, v);
                            self.sub_rev.insert(v, key);
                            self.stats.subs_opened += 1;
                            self.log.push(format!("forward: sub-peer {sub} of conn {c} opened as conn 0x{v:08x}"));
                            out.push(TransportEvent::Connected(v));
                            v
                        }
                    };
                    self.stats.fwd_msgs_up += 1;
                    self.stats.fwd_bytes_up += payload.len() as u64;
                    out.push(TransportEvent::Message { conn: v, channel: ch, reliability: rel, data: payload.to_vec() });
                }
                Some((op::CLOSE, sub, _)) => {
                    let key = (c, sub);
                    self.closed_subs.insert(key);
                    if let Some(v) = self.subs.remove(&key) {
                        self.sub_rev.remove(&v);
                        self.stats.subs_closed += 1;
                        self.log.push(format!("forward: sub-peer {sub} of conn {c} closed by its relay (conn 0x{v:08x})"));
                        out.push(TransportEvent::Disconnected(v, DisconnectReason::ClosedByPeer));
                    }
                }
                Some(_) => self.stats.dropped_unexpected += 1,
            },
            TransportEvent::Disconnected(c, r) => {
                self.drop_subs_of(c, r, out);
                out.push(TransportEvent::Disconnected(c, r));
            }
            other => out.push(other),
        }
    }

    /// Every sub-peer riding on primary conn `c` goes with it.
    fn drop_subs_of(&mut self, c: ConnId, r: DisconnectReason, out: &mut Vec<TransportEvent>) {
        let vs: Vec<(ConnId, u16)> = self.sub_rev.iter().filter(|(_, (p, _))| *p == c).map(|(v, (_, s))| (*v, *s)).collect();
        for (v, sub) in vs {
            self.sub_rev.remove(&v);
            self.subs.remove(&(c, sub));
            self.stats.subs_closed += 1;
            self.log.push(format!("forward: sub-peer {sub} of conn {c} closed with its link (conn 0x{v:08x}, {r:?})"));
            out.push(TransportEvent::Disconnected(v, r));
        }
        self.closed_subs.retain(|(p, _)| *p != c);
    }

    fn host_local_event(&mut self, ev: TransportEvent, out: &mut Vec<TransportEvent>) {
        match ev {
            TransportEvent::Connected(lc) => {
                if self.local_direct.insert(lc) {
                    self.stats.local_direct_opened += 1;
                    self.log.push(format!("local copy: connected (local conn {lc}, session conn 0x{:08x})", LOCAL_BASE + lc));
                }
                out.push(TransportEvent::Connected(LOCAL_BASE + lc));
            }
            TransportEvent::Disconnected(lc, r) => {
                if self.local_direct.remove(&lc) {
                    self.log.push(format!("local copy: gone (local conn {lc}, {r:?})"));
                }
                out.push(TransportEvent::Disconnected(LOCAL_BASE + lc, r));
            }
            TransportEvent::Message { conn: lc, channel: ch, reliability: rel, data } => {
                if decode_fwd(&data).is_some() {
                    // Local copies are direct peers; they do not forward further.
                    self.stats.dropped_unexpected += 1;
                    return;
                }
                out.push(TransportEvent::Message { conn: LOCAL_BASE + lc, channel: ch, reliability: rel, data });
            }
        }
    }
}

impl<T: Transport, L: Transport> Transport for Mux<T, L> {
    type Addr = T::Addr;

    fn connect(&mut self, addr: T::Addr, now_ms: u64) -> Result<ConnId, SendError> {
        let c = self.inner.connect(addr, now_ms)?;
        debug_assert!(c < LOCAL_BASE);
        self.upstream = Some(c);
        self.up_closed = false;
        Ok(c)
    }

    fn send(&mut self, conn: ConnId, ch: u8, rel: Reliability, data: &[u8]) -> Result<(), SendError> {
        if conn >= SUB_BASE {
            let (c, sub) = *self.sub_rev.get(&conn).ok_or(SendError::UnknownConn)?;
            let r = self.inner.send(c, ch, rel, &encode_fwd(op::DATA, sub, data));
            match &r {
                Ok(()) => {
                    self.stats.fwd_msgs_down += 1;
                    self.stats.fwd_bytes_down += data.len() as u64;
                }
                Err(SendError::TooLarge { .. }) => self.stats.dropped_oversize += 1,
                Err(_) => {}
            }
            r
        } else if conn >= LOCAL_BASE && !self.is_client() {
            match self.local.as_mut() {
                Some(l) => l.send(conn - LOCAL_BASE, ch, rel, data),
                None => Err(SendError::UnknownConn),
            }
        } else {
            self.inner.send(conn, ch, rel, data)
        }
    }

    fn disconnect(&mut self, conn: ConnId) {
        if conn >= SUB_BASE {
            if let Some((c, sub)) = self.sub_rev.remove(&conn) {
                self.subs.remove(&(c, sub));
                self.closed_subs.insert((c, sub));
                self.stats.subs_closed += 1;
                let _ = self.inner.send(c, channel::CONTROL, Reliability::ReliableOrdered, &encode_fwd(op::CLOSE, sub, &[]));
                self.log.push(format!("forward: sub-peer {sub} of conn {c} closed by the host (conn 0x{conn:08x})"));
            }
        } else if conn >= LOCAL_BASE && !self.is_client() {
            let lc = conn - LOCAL_BASE;
            if let Some(l) = self.local.as_mut() {
                l.disconnect(lc);
            }
            if self.local_direct.remove(&lc) {
                self.log.push(format!("local copy: closed by the host (local conn {lc})"));
            }
        } else if Some(conn) == self.upstream {
            // Our own session ends: the forwarded copies end with it, at once.
            self.close_all_fwd("our session closed");
            self.up_closed = true;
            self.inner.disconnect(conn);
        } else {
            // A primary conn closed by the session (kick, timeout, send failure) emits no event
            // for itself, but its sub-peers must hear of it now, not after their own timeout.
            let mut evs = Vec::new();
            self.drop_subs_of(conn, DisconnectReason::ClosedByPeer, &mut evs);
            self.pending.extend(evs);
            self.inner.disconnect(conn);
        }
    }

    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>) {
        out.append(&mut self.pending);
        let mut evs = Vec::new();
        self.inner.poll(now_ms, &mut evs);
        for ev in evs {
            if self.is_client() {
                self.client_inner_event(ev, out);
            } else {
                self.host_inner_event(ev, out);
            }
        }
        let mut levs = Vec::new();
        if let Some(l) = self.local.as_mut() {
            l.poll(now_ms, &mut levs);
        }
        for ev in levs {
            if self.is_client() {
                self.client_local_event(ev);
            } else {
                self.host_local_event(ev, out);
            }
        }
    }
}

#[cfg(test)]
mod tests;
