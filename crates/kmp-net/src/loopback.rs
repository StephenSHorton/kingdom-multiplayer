//! In-process loopback hub with fault injection, on virtual time.
//!
//! Every endpoint shares one [`Hub`]. Sends are scheduled with latency + jitter;
//! reliable-ordered messages on a (link, channel) never overtake each other, while
//! unreliable ones may be lost, duplicated and reordered. Stalls hold a link (or a
//! whole endpoint) until a time; `cut` black-holes an endpoint with no disconnect
//! events, so session-level timeouts can be tested.
//!
//! Limits are enforced through [`crate::limits::check`] exactly like the Steam backend.

use crate::limits::{self, Reliability, SendError};
use crate::rng::Rng;
use crate::transport::{ConnId, DisconnectReason, Transport, TransportEvent};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

pub type EndpointId = u32;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Faults {
    pub latency_ms: u64,
    pub jitter_ms: u64,
    /// Loss probability for unreliable messages (reliable ones are never lost).
    pub loss: f32,
    /// Duplication probability for unreliable messages.
    pub duplicate: f32,
}

struct Pending {
    to: EndpointId,
    /// Which connection (on `to`) this belongs to; dropped if it no longer exists.
    conn: ConnId,
    ev: TransportEvent,
}

#[derive(Default)]
struct EpState {
    listening: bool,
    next_conn: ConnId,
    /// local conn -> (remote endpoint, remote conn)
    conns: HashMap<ConnId, (EndpointId, ConnId)>,
    stalled_until: u64,
    cut: bool,
}

#[derive(Default)]
struct LinkState {
    faults: Option<Faults>,
    stalled_until: u64,
    /// Latest scheduled delivery per reliable channel (keeps order).
    last_reliable: [u64; limits::CHANNEL_COUNT as usize],
    /// Latest scheduled delivery of anything (disconnect goes after it).
    last_any: u64,
    /// Time the Connected event reaches the receiver (nothing may arrive before it).
    floor: u64,
}

struct HubInner {
    now: u64,
    rng: Rng,
    default_faults: Faults,
    eps: Vec<EpState>,
    links: HashMap<(EndpointId, EndpointId), LinkState>,
    queue: BTreeMap<(u64, u64), Pending>,
    order: u64,
    /// Counters for tests.
    pub dropped_unreliable: u64,
}

/// Shared hub. Clone is cheap (same hub).
#[derive(Clone)]
pub struct Hub(Rc<RefCell<HubInner>>);

impl Hub {
    pub fn new(seed: u64) -> Self {
        Hub(Rc::new(RefCell::new(HubInner {
            now: 0,
            rng: Rng::new(seed),
            default_faults: Faults::default(),
            eps: Vec::new(),
            links: HashMap::new(),
            queue: BTreeMap::new(),
            order: 0,
            dropped_unreliable: 0,
        })))
    }

    /// Creates an endpoint. `listening` endpoints accept incoming connects.
    pub fn endpoint(&self, listening: bool) -> LoopbackTransport {
        let mut h = self.0.borrow_mut();
        let id = h.eps.len() as EndpointId;
        h.eps.push(EpState { listening, next_conn: 1, ..Default::default() });
        LoopbackTransport { hub: self.clone(), id }
    }

    pub fn set_default_faults(&self, f: Faults) {
        self.0.borrow_mut().default_faults = f;
    }

    /// Faults for the directed link a -> b.
    pub fn set_link_faults(&self, a: EndpointId, b: EndpointId, f: Faults) {
        self.0.borrow_mut().links.entry((a, b)).or_default().faults = Some(f);
    }

    /// Holds everything sent on a -> b until `until_ms` (unreliable sends during the stall are lost).
    pub fn stall_link(&self, a: EndpointId, b: EndpointId, until_ms: u64) {
        self.0.borrow_mut().links.entry((a, b)).or_default().stalled_until = until_ms;
    }

    /// Holds everything to and from `ep` until `until_ms` (a peer frozen while loading).
    pub fn stall_endpoint(&self, ep: EndpointId, until_ms: u64) {
        self.0.borrow_mut().eps[ep as usize].stalled_until = until_ms;
    }

    /// Black-holes an endpoint: nothing in or out, and no disconnect events (a pulled cable).
    pub fn cut(&self, ep: EndpointId) {
        self.0.borrow_mut().eps[ep as usize].cut = true;
    }

    pub fn dropped_unreliable(&self) -> u64 {
        self.0.borrow().dropped_unreliable
    }

    pub fn in_flight(&self) -> usize {
        self.0.borrow().queue.len()
    }
}

impl HubInner {
    fn faults(&self, a: EndpointId, b: EndpointId) -> Faults {
        self.links.get(&(a, b)).and_then(|l| l.faults).unwrap_or(self.default_faults)
    }

    fn push(&mut self, at: u64, p: Pending) {
        self.order += 1;
        let o = self.order;
        self.queue.insert((at, o), p);
    }

    fn stall_floor(&self, a: EndpointId, b: EndpointId) -> u64 {
        let l = self.links.get(&(a, b)).map(|l| l.stalled_until).unwrap_or(0);
        l.max(self.eps[a as usize].stalled_until).max(self.eps[b as usize].stalled_until)
    }

    fn base_delay(&mut self, a: EndpointId, b: EndpointId) -> u64 {
        let f = self.faults(a, b);
        f.latency_ms + self.rng.upto(f.jitter_ms)
    }
}

pub struct LoopbackTransport {
    hub: Hub,
    id: EndpointId,
}

impl LoopbackTransport {
    pub fn id(&self) -> EndpointId {
        self.id
    }
    pub fn hub(&self) -> &Hub {
        &self.hub
    }
}

impl Transport for LoopbackTransport {
    type Addr = EndpointId;

    fn connect(&mut self, addr: EndpointId, now_ms: u64) -> Result<ConnId, SendError> {
        let mut h = self.hub.0.borrow_mut();
        h.now = h.now.max(now_ms);
        let me = self.id;
        let local = {
            let ep = &mut h.eps[me as usize];
            let c = ep.next_conn;
            ep.next_conn += 1;
            c
        };
        let now = h.now;
        let ok = (addr as usize) < h.eps.len() && h.eps[addr as usize].listening && addr != me;
        let cut = h.eps[me as usize].cut || (ok && h.eps[addr as usize].cut);
        if !ok || cut {
            // Report failure after a "timeout"; the conn exists only until then.
            h.eps[me as usize].conns.insert(local, (u32::MAX, 0));
            h.push(now + 1000, Pending { to: me, conn: local, ev: TransportEvent::Disconnected(local, DisconnectReason::ConnectFailed) });
            return Ok(local);
        }
        let remote = {
            let ep = &mut h.eps[addr as usize];
            let c = ep.next_conn;
            ep.next_conn += 1;
            c
        };
        h.eps[me as usize].conns.insert(local, (addr, remote));
        h.eps[addr as usize].conns.insert(remote, (me, local));
        // Remote learns of us after one trip, we learn of acceptance after the round trip.
        let d1 = h.base_delay(me, addr).max(h.stall_floor(me, addr).saturating_sub(now));
        let at_remote = now + d1;
        let d2 = h.base_delay(addr, me);
        let at_local = (at_remote + d2).max(h.stall_floor(addr, me));
        h.links.entry((me, addr)).or_default().floor = at_remote;
        {
            let l = h.links.entry((me, addr)).or_default();
            l.last_any = l.last_any.max(at_remote);
        }
        {
            let l = h.links.entry((addr, me)).or_default();
            l.floor = at_local;
            l.last_any = l.last_any.max(at_local);
        }
        h.push(at_remote, Pending { to: addr, conn: remote, ev: TransportEvent::Connected(remote) });
        h.push(at_local, Pending { to: me, conn: local, ev: TransportEvent::Connected(local) });
        Ok(local)
    }

    fn send(&mut self, conn: ConnId, channel: u8, reliability: Reliability, data: &[u8]) -> Result<(), SendError> {
        limits::check(channel, reliability, data.len())?;
        let mut h = self.hub.0.borrow_mut();
        let me = self.id;
        let (to, rconn) = *h.eps[me as usize].conns.get(&conn).ok_or(SendError::UnknownConn)?;
        if to == u32::MAX {
            return Ok(()); // connect pending failure; silently lost like a real transport
        }
        if h.eps[me as usize].cut || h.eps[to as usize].cut {
            return Ok(());
        }
        let now = h.now;
        let stall = h.stall_floor(me, to);
        let f = h.faults(me, to);
        match reliability {
            Reliability::ReliableOrdered => {
                let d = h.base_delay(me, to);
                let l = h.links.entry((me, to)).or_default();
                let at = (now + d).max(stall).max(l.floor).max(l.last_reliable[channel as usize]);
                l.last_reliable[channel as usize] = at;
                l.last_any = l.last_any.max(at);
                h.push(at, Pending { to, conn: rconn, ev: TransportEvent::Message { conn: rconn, channel, reliability, data: data.to_vec() } });
            }
            Reliability::Unreliable => {
                if stall > now || h.rng.chance(f.loss) {
                    h.dropped_unreliable += 1;
                    return Ok(());
                }
                let copies = if h.rng.chance(f.duplicate) { 2 } else { 1 };
                for _ in 0..copies {
                    let d = h.base_delay(me, to);
                    let l = h.links.entry((me, to)).or_default();
                    let at = (now + d).max(l.floor);
                    l.last_any = l.last_any.max(at);
                    h.push(at, Pending { to, conn: rconn, ev: TransportEvent::Message { conn: rconn, channel, reliability, data: data.to_vec() } });
                }
            }
        }
        Ok(())
    }

    fn disconnect(&mut self, conn: ConnId) {
        let mut h = self.hub.0.borrow_mut();
        let me = self.id;
        let Some((to, rconn)) = h.eps[me as usize].conns.remove(&conn) else { return };
        if to == u32::MAX || h.eps[me as usize].cut || h.eps[to as usize].cut {
            return;
        }
        let now = h.now;
        let d = h.base_delay(me, to);
        let stall = h.stall_floor(me, to);
        let l = h.links.entry((me, to)).or_default();
        let at = (now + d).max(l.last_any).max(stall);
        l.last_any = at;
        h.push(at, Pending { to, conn: rconn, ev: TransportEvent::Disconnected(rconn, DisconnectReason::ClosedByPeer) });
    }

    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>) {
        let mut h = self.hub.0.borrow_mut();
        h.now = h.now.max(now_ms);
        let me = self.id;
        if h.eps[me as usize].cut {
            return;
        }
        let due: Vec<(u64, u64)> = h
            .queue
            .range(..=(now_ms, u64::MAX))
            .filter(|(_, p)| p.to == me)
            .map(|(k, _)| *k)
            .collect();
        for k in due {
            let p = h.queue.remove(&k).unwrap();
            if !h.eps[me as usize].conns.contains_key(&p.conn) {
                continue;
            }
            if let TransportEvent::Disconnected(c, _) = p.ev {
                h.eps[me as usize].conns.remove(&c);
            }
            out.push(p.ev);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::{channel, MAX_MESSAGE};

    fn pair(f: Faults, seed: u64) -> (Hub, LoopbackTransport, LoopbackTransport, ConnId) {
        let hub = Hub::new(seed);
        hub.set_default_faults(f);
        let a = hub.endpoint(true);
        let mut b = hub.endpoint(false);
        let c = b.connect(a.id(), 0).unwrap();
        (hub, a, b, c)
    }

    #[test]
    fn reliable_order_survives_jitter() {
        let (_h, mut a, mut b, c) = pair(Faults { latency_ms: 20, jitter_ms: 40, loss: 0.5, duplicate: 0.5 }, 7);
        for i in 0..500u32 {
            b.send(c, channel::GAME, Reliability::ReliableOrdered, &i.to_le_bytes()).unwrap();
        }
        let mut ev = Vec::new();
        for t in 0..2000 {
            a.poll(t, &mut ev);
        }
        let got: Vec<u32> = ev
            .iter()
            .filter_map(|e| match e {
                TransportEvent::Message { data, .. } => Some(u32::from_le_bytes(data[..4].try_into().unwrap())),
                _ => None,
            })
            .collect();
        assert_eq!(got, (0..500).collect::<Vec<_>>());
        assert!(matches!(ev[0], TransportEvent::Connected(_)));
    }

    #[test]
    fn unreliable_loses_and_reorders() {
        let (h, mut a, mut b, c) = pair(Faults { latency_ms: 10, jitter_ms: 30, loss: 0.2, duplicate: 0.0 }, 9);
        let mut ev = Vec::new();
        // Wait for the connection first.
        for t in 0..100 {
            a.poll(t, &mut ev);
            b.poll(t, &mut Vec::new());
        }
        ev.clear();
        let mut t = 100;
        for i in 0..1000u32 {
            b.poll(t, &mut Vec::new());
            b.send(c, channel::STATE, Reliability::Unreliable, &i.to_le_bytes()).unwrap();
            a.poll(t, &mut ev);
            t += 1;
        }
        for _ in 0..100 {
            a.poll(t, &mut ev);
            t += 1;
        }
        let got: Vec<u32> = ev
            .iter()
            .filter_map(|e| match e {
                TransportEvent::Message { data, .. } => Some(u32::from_le_bytes(data[..4].try_into().unwrap())),
                _ => None,
            })
            .collect();
        assert!(got.len() < 950 && got.len() > 650, "loss off: {}", got.len());
        assert!(got.windows(2).any(|w| w[1] < w[0]), "expected some reordering");
        assert!(h.dropped_unreliable() > 0);
    }

    #[test]
    fn limits_enforced() {
        let (_h, _a, mut b, c) = pair(Faults::default(), 1);
        assert!(b.send(c, 0, Reliability::ReliableOrdered, &vec![0; MAX_MESSAGE]).is_ok());
        assert!(matches!(b.send(c, 0, Reliability::ReliableOrdered, &vec![0; MAX_MESSAGE + 1]), Err(SendError::TooLarge { .. })));
        assert!(matches!(b.send(c, 9, Reliability::ReliableOrdered, &[1]), Err(SendError::BadChannel(9))));
        assert!(matches!(b.send(c, 3, Reliability::Unreliable, &[0; 1201]), Err(SendError::TooLarge { .. })));
    }

    #[test]
    fn stall_holds_then_releases_in_order() {
        let (h, mut a, mut b, c) = pair(Faults { latency_ms: 5, ..Default::default() }, 3);
        let mut ev = Vec::new();
        for t in 0..20 {
            a.poll(t, &mut ev);
            b.poll(t, &mut Vec::new());
        }
        ev.clear();
        h.stall_endpoint(b.id(), 500);
        for i in 0..10u8 {
            b.send(c, channel::GAME, Reliability::ReliableOrdered, &[i]).unwrap();
        }
        for t in 20..499 {
            a.poll(t, &mut ev);
        }
        assert!(ev.is_empty());
        a.poll(520, &mut ev);
        assert_eq!(ev.len(), 10);
    }

    #[test]
    fn disconnect_after_messages() {
        let (_h, mut a, mut b, c) = pair(Faults { latency_ms: 5, jitter_ms: 20, ..Default::default() }, 5);
        for i in 0..20u8 {
            b.send(c, channel::GAME, Reliability::ReliableOrdered, &[i]).unwrap();
        }
        b.disconnect(c);
        let mut ev = Vec::new();
        for t in 0..200 {
            a.poll(t, &mut ev);
        }
        assert_eq!(ev.len(), 22);
        assert!(matches!(ev.last(), Some(TransportEvent::Disconnected(_, DisconnectReason::ClosedByPeer))));
    }

    #[test]
    fn connect_to_non_listener_fails() {
        let hub = Hub::new(1);
        let a = hub.endpoint(false);
        let mut b = hub.endpoint(false);
        let c = b.connect(a.id(), 0).unwrap();
        let mut ev = Vec::new();
        b.poll(2000, &mut ev);
        assert_eq!(ev, vec![TransportEvent::Disconnected(c, DisconnectReason::ConnectFailed)]);
    }
}
