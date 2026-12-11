//! Test-only fake of ISteamNetworkingMessages with Steam's session rules, so the Steam
//! transport and the session layer run end to end without Steam:
//!
//! - Sending to a user accepts that user's session on the sender's side.
//! - The first message from a user whose session we have not accepted raises a session
//!   request; their messages wait until `AcceptSessionWithUser`, and are never delivered if
//!   we never accept.
//! - `AcceptSessionWithUser` without a pending request fails.
//! - `CloseSessionWithUser` makes the remote see `ClosedByPeer`.
//! - A per-user send budget emulates `k_EResultLimitExceeded`.

use crate::steam::{Received, SteamMessagesApi, ERESULT_LIMIT_EXCEEDED, ERESULT_OK, STATE_CLOSED_BY_PEER, STATE_CONNECTED, STATE_CONNECTING, STATE_NONE};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

#[derive(Default)]
struct Session {
    accepted: bool,
    pending: Vec<(i32, Received)>,
}

#[derive(Default)]
struct User {
    inbox: HashMap<i32, VecDeque<Received>>,
    sessions: HashMap<u64, Session>,
    requests: Vec<u64>,
    closed_by: HashSet<u64>,
    budget: Option<usize>,
    /// Emulates a Steam whose global session-request callback never fires.
    suppress_requests: bool,
}

#[derive(Default)]
struct HubState {
    users: HashMap<u64, User>,
}

#[derive(Clone, Default)]
pub struct FakeHub(Rc<RefCell<HubState>>);

impl FakeHub {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn user(&self, id: u64) -> FakeSteam {
        self.0.borrow_mut().users.entry(id).or_default();
        FakeSteam { hub: self.clone(), me: id }
    }
    pub fn set_budget(&self, id: u64, bytes: Option<usize>) {
        self.0.borrow_mut().users.entry(id).or_default().budget = bytes;
    }
    pub fn suppress_requests(&self, id: u64, on: bool) {
        self.0.borrow_mut().users.entry(id).or_default().suppress_requests = on;
    }
}

pub struct FakeSteam {
    hub: FakeHub,
    me: u64,
}

impl SteamMessagesApi for FakeSteam {
    fn send(&mut self, to: u64, data: &[u8], flags: i32, channel: i32) -> i32 {
        let mut h = self.hub.0.borrow_mut();
        {
            let me = h.users.entry(self.me).or_default();
            if let Some(b) = me.budget.as_mut() {
                if *b < data.len() {
                    return ERESULT_LIMIT_EXCEEDED;
                }
                *b -= data.len();
            }
            // Sending accepts the remote's session on our side.
            me.sessions.entry(to).or_default().accepted = true;
            me.closed_by.remove(&to);
        }
        let msg = Received { from: self.me, data: data.to_vec(), flags };
        let Some(dst) = h.users.get_mut(&to) else { return ERESULT_OK };
        dst.closed_by.remove(&self.me);
        let new = !dst.sessions.contains_key(&self.me);
        let s = dst.sessions.entry(self.me).or_default();
        if s.accepted {
            dst.inbox.entry(channel).or_default().push_back(msg);
        } else {
            s.pending.push((channel, msg));
            if new && !dst.suppress_requests {
                dst.requests.push(self.me);
            }
        }
        ERESULT_OK
    }

    fn receive(&mut self, channel: i32, out: &mut Vec<Received>) {
        let mut h = self.hub.0.borrow_mut();
        if let Some(q) = h.users.get_mut(&self.me).and_then(|u| u.inbox.get_mut(&channel)) {
            out.extend(q.drain(..));
        }
    }

    fn accept(&mut self, from: u64) -> bool {
        let mut h = self.hub.0.borrow_mut();
        let u = h.users.entry(self.me).or_default();
        match u.sessions.get_mut(&from) {
            Some(s) if !s.accepted => {
                s.accepted = true;
                let pending = std::mem::take(&mut s.pending);
                for (ch, m) in pending {
                    u.inbox.entry(ch).or_default().push_back(m);
                }
                true
            }
            _ => false,
        }
    }

    fn close(&mut self, peer: u64) -> bool {
        let mut h = self.hub.0.borrow_mut();
        let had = h.users.entry(self.me).or_default().sessions.remove(&peer).is_some();
        if had {
            if let Some(p) = h.users.get_mut(&peer) {
                if p.sessions.contains_key(&self.me) {
                    p.closed_by.insert(self.me);
                    p.sessions.remove(&self.me);
                }
            }
        }
        had
    }

    fn state(&mut self, peer: u64) -> i32 {
        let h = self.hub.0.borrow();
        let Some(u) = h.users.get(&self.me) else { return STATE_NONE };
        if u.closed_by.contains(&peer) {
            return STATE_CLOSED_BY_PEER;
        }
        match u.sessions.get(&peer) {
            Some(s) if s.accepted => STATE_CONNECTED,
            Some(_) => STATE_CONNECTING,
            None => STATE_NONE,
        }
    }

    fn take_session_requests(&mut self, out: &mut Vec<u64>) {
        let mut h = self.hub.0.borrow_mut();
        out.append(&mut h.users.entry(self.me).or_default().requests);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steam::SteamTransport;
    use crate::transport::{DisconnectReason, Transport, TransportEvent};
    use crate::*;

    const BUILD: [u8; 32] = [0x4A; 32];
    const HOST: u64 = 0x0110_0001_0000_0001;
    const A: u64 = 0x0110_0001_0000_000A;
    const B: u64 = 0x0110_0001_0000_000B;
    const C: u64 = 0x0110_0001_0000_000C;

    fn cfg(name: &str) -> SessionConfig {
        let mut c = SessionConfig::new(Identity::new(BUILD, "0.1.0", name));
        c.timing.handshake_timeout_ms = 2000;
        c.timing.timeout_ms = 3000;
        c.timing.ping_interval_ms = 200;
        c
    }

    struct World {
        now: u64,
        host: HostSession<SteamTransport<FakeSteam>>,
        clients: Vec<(u64, ClientSession<SteamTransport<FakeSteam>>)>,
        hev: Vec<HostEvent>,
        cev: HashMap<u64, Vec<ClientEvent>>,
    }

    impl World {
        fn new(hub: &FakeHub, max: u16) -> World {
            let t = SteamTransport::new(hub.user(HOST), false);
            World { now: 0, host: HostSession::new(t, cfg("host"), max, 0), clients: vec![], hev: vec![], cev: HashMap::new() }
        }
        /// A lobby member's client: its transport accepts only the lobby owner.
        fn join(&mut self, hub: &FakeHub, id: u64) {
            let mut t = SteamTransport::new(hub.user(id), false);
            t.allow(HOST);
            let c = ClientSession::connect(t, HOST, cfg(&format!("c{id:x}")), self.now).unwrap();
            self.clients.push((id, c));
        }
        fn run(&mut self, ms: u64) {
            for _ in 0..ms {
                self.now += 1;
                self.hev.extend(self.host.tick(self.now));
                for (id, c) in self.clients.iter_mut() {
                    let e = c.tick(self.now);
                    self.cev.entry(*id).or_default().extend(e);
                }
            }
        }
        fn welcomed(&self, id: u64) -> bool {
            self.cev.get(&id).map(|v| v.iter().any(|e| matches!(e, ClientEvent::Welcomed { .. }))).unwrap_or(false)
        }
    }

    #[test]
    fn lobby_members_join_and_exchange_game_traffic() {
        let hub = FakeHub::new();
        let mut w = World::new(&hub, 4);
        w.host.transport_mut().allow(A);
        w.host.transport_mut().allow(B);
        w.join(&hub, A);
        w.join(&hub, B);
        w.run(300);
        assert!(w.welcomed(A) && w.welcomed(B));
        assert_eq!(w.host.peers().len(), 2);
        let pa = w.host.peers().iter().find(|p| p.name == format!("c{A:x}")).unwrap().peer;
        w.host.send(Target::One(pa), kind::GAME, b"world").unwrap();
        w.clients[1].1.send(kind::GAME, b"hi from b").unwrap();
        w.run(50);
        assert!(w.cev[&A].iter().any(|e| matches!(e, ClientEvent::Message { kind: k, payload, .. } if *k == kind::GAME && payload == b"world")));
        assert!(w.hev.iter().any(|e| matches!(e, HostEvent::Message { payload, .. } if payload == b"hi from b")));
        assert!(w.host.transport().stats().requests_accepted + w.host.transport().stats().accept_retries >= 2);
    }

    #[test]
    fn non_member_session_request_is_ignored_and_never_joins() {
        let hub = FakeHub::new();
        let mut w = World::new(&hub, 4);
        w.host.transport_mut().allow(A);
        w.join(&hub, C); // not in our lobby
        w.run(3000);
        assert!(!w.welcomed(C));
        assert!(w.host.peers().is_empty());
        assert!(!w.hev.iter().any(|e| matches!(e, HostEvent::PeerJoined { .. })));
        assert!(w.host.transport().stats().requests_ignored >= 1);
        // The client gives up on its own (handshake timeout).
        assert!(w.cev[&C].iter().any(|e| matches!(e, ClientEvent::Disconnected(_))));
    }

    #[test]
    fn refused_member_is_never_accepted_even_if_allowed_again() {
        let hub = FakeHub::new();
        let mut w = World::new(&hub, 4);
        w.host.transport_mut().refuse(A);
        w.host.transport_mut().allow(A);
        w.join(&hub, A);
        w.run(2500);
        assert!(!w.welcomed(A));
        assert!(!w.host.transport().allowed().contains(&A));
    }

    #[test]
    fn member_beyond_the_cap_is_rejected_full() {
        let hub = FakeHub::new();
        let mut w = World::new(&hub, 2); // host + 1
        w.host.transport_mut().allow(A);
        w.host.transport_mut().allow(B);
        w.join(&hub, A);
        w.run(200);
        w.join(&hub, B);
        w.run(400);
        assert!(w.welcomed(A));
        assert!(w.cev[&B].iter().any(|e| matches!(e, ClientEvent::Rejected(r) if r.reason == RejectReason::Full)));
    }

    #[test]
    fn accept_retry_and_probe_work_without_the_request_callback() {
        let hub = FakeHub::new();
        hub.suppress_requests(HOST, true);
        hub.suppress_requests(A, true);
        let mut w = World::new(&hub, 4);
        w.host.transport_mut().allow(A);
        w.join(&hub, A);
        w.run(1500);
        assert!(w.welcomed(A));
        assert_eq!(w.host.transport().stats().requests_accepted, 0);
        assert!(w.host.transport().stats().probes_sent >= 1);
    }

    #[test]
    fn leaving_the_lobby_ends_the_peer() {
        let hub = FakeHub::new();
        let mut w = World::new(&hub, 4);
        w.host.transport_mut().allow(A);
        w.join(&hub, A);
        w.run(200);
        assert_eq!(w.host.peers().len(), 1);
        w.host.transport_mut().disallow(A);
        w.run(50);
        assert!(w.hev.iter().any(|e| matches!(e, HostEvent::PeerLeft { .. })));
        assert!(w.host.peers().is_empty());
    }

    #[test]
    fn host_close_is_seen_by_the_client_as_closed_by_peer() {
        let hub = FakeHub::new();
        let mut a = SteamTransport::new(hub.user(A), false);
        let mut h = SteamTransport::new(hub.user(HOST), false);
        h.allow(A);
        let c = a.connect(HOST, 0).unwrap();
        a.send(c, 0, Reliability::ReliableOrdered, b"x").unwrap();
        let mut ev = vec![];
        h.poll(0, &mut ev);
        let hc = ev.iter().find_map(|e| if let TransportEvent::Connected(c) = e { Some(*c) } else { None }).unwrap();
        h.disconnect(hc);
        let mut ev = vec![];
        a.poll(5000, &mut ev);
        assert!(ev.contains(&TransportEvent::Disconnected(c, DisconnectReason::ClosedByPeer)));
    }

    #[test]
    fn limit_exceeded_queues_in_order_instead_of_dropping_the_peer() {
        let hub = FakeHub::new();
        let mut a = SteamTransport::new(hub.user(A), false);
        let mut h = SteamTransport::new(hub.user(HOST), false);
        h.allow(A);
        let c = a.connect(HOST, 0).unwrap();
        hub.set_budget(A, Some(10));
        for i in 0..5u8 {
            a.send(c, 1, Reliability::ReliableOrdered, &[i; 8]).unwrap();
        }
        assert!(a.stats().sends_queued >= 4);
        hub.set_budget(A, None);
        let mut ev = vec![];
        a.poll(1, &mut ev); // flushes the queue
        h.poll(1, &mut ev);
        let got: Vec<u8> = ev.iter().filter_map(|e| if let TransportEvent::Message { data, .. } = e { Some(data[0]) } else { None }).collect();
        assert_eq!(got, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn limits_are_steams() {
        let hub = FakeHub::new();
        let mut a = SteamTransport::new(hub.user(A), false);
        let c = a.connect(HOST, 0).unwrap();
        assert!(a.send(c, 1, Reliability::ReliableOrdered, &vec![0; limits::MAX_MESSAGE]).is_ok());
        assert!(matches!(a.send(c, 1, Reliability::ReliableOrdered, &vec![0; limits::MAX_MESSAGE + 1]), Err(SendError::TooLarge { .. })));
        assert!(matches!(a.send(c, CHANNEL_COUNT, Reliability::ReliableOrdered, b"x"), Err(SendError::BadChannel(_))));
    }

    #[test]
    fn a_client_ignores_traffic_from_anyone_but_the_lobby_owner() {
        let hub = FakeHub::new();
        let mut a = SteamTransport::new(hub.user(A), false);
        let _ = a.connect(HOST, 0).unwrap();
        let mut stranger = hub.user(C);
        stranger.send(A, b"spoof", crate::steam::SEND_RELIABLE, crate::steam::STEAM_CHANNEL_BASE + 1);
        let mut ev = vec![];
        a.poll(0, &mut ev);
        assert!(!ev.iter().any(|e| matches!(e, TransportEvent::Message { .. })));
        assert_eq!(a.stats().requests_ignored, 1);
    }
}
