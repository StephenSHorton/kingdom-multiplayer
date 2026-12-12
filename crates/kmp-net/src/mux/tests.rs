//! Mixed host + forwarding over the loopback hub (virtual time): host A1 with a local copy A2,
//! client B1 forwarding its local copy B2. Every copy runs its own kmp session end to end.

use super::*;
use crate::loopback::{Faults, Hub, LoopbackTransport};
use crate::limits::MAX_MESSAGE;
use crate::session::{Identity, LeaveReason, SessionConfig, Target};
use crate::wire::{kind, PeerId};
use crate::{ClientEvent, ClientSession, ClientState, HostEvent, HostSession};

type L = LoopbackTransport;
type M = Mux<L, L>;

const BUILD: [u8; 32] = [0x3C; 32];

fn cfg(name: &str) -> SessionConfig {
    let mut c = SessionConfig::new(Identity::new(BUILD, "0.2.0", name));
    c.timing.timeout_ms = 3000;
    c.timing.ping_interval_ms = 200;
    c.timing.handshake_timeout_ms = 2000;
    c
}

struct World {
    hub: Hub,
    now: u64,
    host: HostSession<M>,
    host_ep: u32,
    host_local_ep: u32,
    a2: Option<ClientSession<L>>,
    b1: Option<ClientSession<M>>,
    b1_local_ep: Option<u32>,
    b2: Option<ClientSession<L>>,
    hev: Vec<HostEvent>,
    a2ev: Vec<ClientEvent>,
    b1ev: Vec<ClientEvent>,
    b2ev: Vec<ClientEvent>,
    /// Peer ids by name, from PeerJoined.
    ids: Vec<(String, PeerId)>,
}

impl World {
    fn new(seed: u64, faults: Faults) -> World {
        let hub = Hub::new(seed);
        hub.set_default_faults(faults);
        let ht = hub.endpoint(true);
        let host_ep = ht.id();
        let hl = hub.endpoint(true);
        let host_local_ep = hl.id();
        let mut mux = M::new(ht);
        mux.attach_local(hl, "loopback host-local");
        World {
            host: HostSession::new(mux, cfg("A1"), 8, 0),
            hub,
            now: 0,
            host_ep,
            host_local_ep,
            a2: None,
            b1: None,
            b1_local_ep: None,
            b2: None,
            hev: vec![],
            a2ev: vec![],
            b1ev: vec![],
            b2ev: vec![],
            ids: vec![],
        }
    }

    fn join_a2(&mut self) {
        let t = self.hub.endpoint(false);
        self.a2 = Some(ClientSession::connect(t, self.host_local_ep, cfg("A2"), self.now).unwrap());
    }
    fn join_b1(&mut self) {
        let t = self.hub.endpoint(false);
        self.b1 = Some(ClientSession::connect(M::new(t), self.host_ep, cfg("B1"), self.now).unwrap());
    }
    /// B1's loader does this once welcomed.
    fn open_b1_forwarding(&mut self) {
        let l = self.hub.endpoint(true);
        self.b1_local_ep = Some(l.id());
        let b1 = self.b1.as_mut().unwrap();
        b1.transport_mut().attach_local(l, "loopback b1-local");
        b1.transport_mut().set_forwarding(true);
    }
    fn join_b2(&mut self) {
        let t = self.hub.endpoint(false);
        self.b2 = Some(ClientSession::connect(t, self.b1_local_ep.unwrap(), cfg("B2"), self.now).unwrap());
    }

    fn step(&mut self) {
        self.now += 1;
        let evs = self.host.tick(self.now);
        for e in &evs {
            match e {
                HostEvent::Message { from, kind, payload } => {
                    // Star relay, like the loader: everyone else gets it.
                    let _ = self.host.relay(*from, Target::JoinedExcept(*from), *kind, payload);
                }
                HostEvent::PeerJoined { peer, name, .. } => self.ids.push((name.clone(), *peer)),
                _ => {}
            }
        }
        self.hev.extend(evs);
        if let Some(c) = self.a2.as_mut() {
            self.a2ev.extend(c.tick(self.now));
        }
        if let Some(c) = self.b1.as_mut() {
            self.b1ev.extend(c.tick(self.now));
        }
        if let Some(c) = self.b2.as_mut() {
            self.b2ev.extend(c.tick(self.now));
        }
    }

    fn run(&mut self, ms: u64) {
        for _ in 0..ms {
            self.step();
        }
    }

    fn run_until(&mut self, max_ms: u64, mut f: impl FnMut(&World) -> bool) -> u64 {
        let t0 = self.now;
        for _ in 0..max_ms {
            if f(self) {
                return self.now - t0;
            }
            self.step();
        }
        panic!("condition not met within {max_ms} virtual ms");
    }

    fn id(&self, name: &str) -> PeerId {
        self.ids.iter().rev().find(|(n, _)| n == name).map(|(_, p)| *p).unwrap_or_else(|| panic!("{name} never joined"))
    }

    fn left(&self, p: PeerId) -> Option<LeaveReason> {
        self.hev.iter().find_map(|e| match e {
            HostEvent::PeerLeft { peer, reason } if *peer == p => Some(*reason),
            _ => None,
        })
    }

    /// All four in: A1 host, A2 host-local, B1 over the primary link, B2 forwarded by B1.
    fn four(seed: u64, faults: Faults) -> World {
        let mut w = World::new(seed, faults);
        w.join_a2();
        w.join_b1();
        w.run_until(5000, |w| w.a2.as_ref().unwrap().state() == ClientState::Joined && w.b1.as_ref().unwrap().state() == ClientState::Joined);
        w.open_b1_forwarding();
        w.join_b2();
        w.run_until(5000, |w| w.b2.as_ref().unwrap().state() == ClientState::Joined);
        w
    }
}

fn app_msgs(evs: &[ClientEvent]) -> Vec<(PeerId, Vec<u8>)> {
    evs.iter()
        .filter_map(|e| match e {
            ClientEvent::Message { origin, kind, payload } if *kind == kind::GAME => Some((*origin, payload.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn frame_codec() {
    let f = encode_fwd(op::DATA, 0x0102, b"xy");
    assert_eq!(f, vec![FWD_TAG, op::DATA, 0x02, 0x01, b'x', b'y']);
    assert_eq!(decode_fwd(&f), Some((op::DATA, 0x0102, &b"xy"[..])));
    // A normal envelope is never taken for a forward frame.
    assert_eq!(decode_fwd(&crate::wire::encode(kind::GAME, 0, 1, 0, b"p")), None);
    assert_eq!(decode_fwd(&[FWD_TAG, 1, 0]), None);
}

#[test]
fn four_players_two_per_side_distinct_peers_and_full_mesh_traffic() {
    for seed in [1, 77, 4242] {
        let mut w = World::four(seed, Faults { latency_ms: 5, jitter_ms: 5, loss: 0.05, duplicate: 0.02, ..Default::default() });
        let (a2, b1, b2) = (w.id("A2"), w.id("B1"), w.id("B2"));
        let mut all = vec![a2, b1, b2];
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 3, "three distinct peer ids");
        assert_eq!(w.host.peers().len(), 3);
        // Session conns: B1 a primary conn, A2 local, B2 a sub-peer of B1's conn.
        let (cb1, ca2, cb2) = (w.host.conn_of(b1).unwrap(), w.host.conn_of(a2).unwrap(), w.host.conn_of(b2).unwrap());
        assert!(cb1 < LOCAL_BASE);
        assert!((LOCAL_BASE..SUB_BASE).contains(&ca2));
        assert!(cb2 >= SUB_BASE);
        assert_eq!(w.host.transport().primary_conn_of(cb2), Some(cb1));
        assert_eq!(w.host.transport().sub_peers(), vec![(cb2, cb1, 1)]);
        assert_eq!(w.host.transport().local_peers(), 1);
        assert_eq!(w.b1.as_ref().unwrap().transport().local_peers(), 1);
        let log = w.b1.as_mut().unwrap().transport_mut().take_log();
        assert!(log.iter().any(|l| l.starts_with("forward: sub-peer 1 for local copy")), "{log:?}");

        // Each copy sends; every other copy gets it with the right origin.
        w.host.send(Target::Joined, kind::GAME, b"from-host").unwrap();
        w.a2.as_mut().unwrap().send(kind::GAME, b"from-a2").unwrap();
        w.b1.as_mut().unwrap().send(kind::GAME, b"from-b1").unwrap();
        w.b2.as_mut().unwrap().send(kind::GAME, b"from-b2").unwrap();
        w.run(500);
        let has = |evs: &[ClientEvent], o: PeerId, m: &[u8]| app_msgs(evs).iter().any(|(oo, p)| *oo == o && p == m);
        for (name, evs) in [("A2", &w.a2ev), ("B1", &w.b1ev), ("B2", &w.b2ev)] {
            assert!(has(evs, crate::HOST_PEER, b"from-host"), "{name} missed the host");
            if name != "A2" {
                assert!(has(evs, a2, b"from-a2"), "{name} missed A2");
            }
            if name != "B1" {
                assert!(has(evs, b1, b"from-b1"), "{name} missed B1");
            }
            if name != "B2" {
                assert!(has(evs, b2, b"from-b2"), "{name} missed B2");
            }
        }
        // B2's own messages are never handed to B1's session.
        assert!(!app_msgs(&w.b1ev).iter().any(|(o, p)| *o == 0 && p == b"from-b2"));
        assert_eq!(w.host.violations(), 0);
        let st = w.b1.as_ref().unwrap().transport().stats().clone();
        assert!(st.fwd_msgs_up > 0 && st.fwd_msgs_down > 0);
        assert_eq!(st.dropped_oversize, 0);
    }
}

#[test]
fn forwarded_copy_leaves_alone_and_rejoins_as_a_new_peer() {
    let mut w = World::four(5, Faults { latency_ms: 3, ..Default::default() });
    let (b1, b2) = (w.id("B1"), w.id("B2"));
    w.b2.as_mut().unwrap().close();
    let t = w.run_until(1000, |w| w.left(b2).is_some());
    assert!(t < 100, "B2's leave reached the host in {t} ms (no timeout)");
    assert_eq!(w.left(b2), Some(LeaveReason::Transport(DisconnectReason::ClosedByPeer)));
    assert_eq!(w.left(b1), None);
    w.run(500);
    assert_eq!(w.b1.as_ref().unwrap().state(), ClientState::Joined);
    assert_eq!(w.host.peers().len(), 2);
    assert!(w.host.transport().sub_peers().is_empty());
    assert_eq!(w.b1.as_ref().unwrap().transport().local_peers(), 0);
    // Rejoin: a new sub-peer id, a new kmp peer.
    w.join_b2();
    w.run_until(5000, |w| w.b2.as_ref().unwrap().state() == ClientState::Joined);
    let b2b = w.id("B2");
    assert_ne!(b2b, b2);
    assert_eq!(w.host.transport().sub_peers().iter().map(|s| s.2).collect::<Vec<_>>(), vec![2]);
    w.b2.as_mut().unwrap().send(kind::GAME, b"back").unwrap();
    w.run(200);
    assert!(app_msgs(&w.a2ev).iter().any(|(o, p)| *o == b2b && p == b"back"));
}

#[test]
fn relay_leaving_drops_its_forwarded_copy_at_once() {
    let mut w = World::four(9, Faults { latency_ms: 3, ..Default::default() });
    let (a2, b1, b2) = (w.id("A2"), w.id("B1"), w.id("B2"));
    w.b1.as_mut().unwrap().close();
    let t = w.run_until(1000, |w| w.left(b1).is_some() && w.left(b2).is_some());
    assert!(t < 100, "both left in {t} ms");
    assert!(w.b2ev.iter().any(|e| matches!(e, ClientEvent::Disconnected(LeaveReason::Transport(_)))), "B2 hears at once");
    assert_eq!(w.b2.as_ref().unwrap().state(), ClientState::Closed);
    assert_eq!(w.left(a2), None);
    assert!(w.host.transport().sub_peers().is_empty());
    assert_eq!(w.host.peers().iter().map(|p| p.peer).collect::<Vec<_>>(), vec![a2]);
    // A2 heard both PEER_LEFTs.
    w.run(200);
    for p in [b1, b2] {
        assert!(w.a2ev.contains(&ClientEvent::PeerLeft(p)));
    }
}

#[test]
fn host_kicking_the_relay_drops_its_sub_peer_without_waiting_for_a_timeout() {
    let mut w = World::four(11, Faults { latency_ms: 3, ..Default::default() });
    let (b1, b2) = (w.id("B1"), w.id("B2"));
    w.host.kick(b1, crate::RejectReason::Kicked, "test").unwrap();
    // The session lingers, then disconnects B1's conn with no transport event of its own;
    // the wrapper must still report B2's sub-peer gone.
    let t = w.run_until(3000, |w| w.left(b2).is_some());
    assert!(t < 1000, "B2 left {t} ms after the kick (timeout is 3000)");
    assert!(w.left(b1).is_some());
    w.run(200);
    assert_eq!(w.b2.as_ref().unwrap().state(), ClientState::Closed);
}

#[test]
fn host_kicking_a_forwarded_copy_leaves_its_relay_alone() {
    let mut w = World::four(13, Faults { latency_ms: 3, ..Default::default() });
    let (b1, b2) = (w.id("B1"), w.id("B2"));
    w.host.kick(b2, crate::RejectReason::Kicked, "test").unwrap();
    w.run(1500);
    assert!(w.b2ev.iter().any(|e| matches!(e, ClientEvent::Rejected(_))), "B2 got the REJECT before the close");
    assert_eq!(w.b2.as_ref().unwrap().state(), ClientState::Closed);
    assert_eq!(w.b1.as_ref().unwrap().state(), ClientState::Joined);
    assert_eq!(w.left(b1), None);
    assert_eq!(w.b1.as_ref().unwrap().transport().local_peers(), 0);
    let log = w.b1.as_mut().unwrap().transport_mut().take_log();
    // Either the host's close or B2's own close after the REJECT gets to B1 first.
    assert!(log.iter().any(|l| l.contains("sub-peer 1 closed (")), "{log:?}");
}

#[test]
fn local_copy_before_forwarding_opens_is_refused_then_retry_works() {
    let mut w = World::new(17, Faults { latency_ms: 2, ..Default::default() });
    w.join_b1();
    let l = w.hub.endpoint(true);
    w.b1_local_ep = Some(l.id());
    w.b1.as_mut().unwrap().transport_mut().attach_local(l, "b1-local");
    w.join_b2();
    w.run(300);
    assert_eq!(w.b2.as_ref().unwrap().state(), ClientState::Closed, "refused: B1 not forwarding yet");
    assert_eq!(w.b1.as_ref().unwrap().transport().stats().subs_refused, 1);
    w.b1.as_mut().unwrap().transport_mut().set_forwarding(true);
    w.join_b2();
    w.run_until(3000, |w| w.b2.as_ref().unwrap().state() == ClientState::Joined);
}

#[test]
fn host_caps_sub_peers_per_link_and_ignores_closed_ones() {
    let hub = Hub::new(3);
    let ht = hub.endpoint(true);
    let hid = ht.id();
    let mut host: M = M::new(ht);
    let mut c = hub.endpoint(false);
    let cc = c.connect(hid, 0).unwrap();
    for sub in 1..=4u16 {
        c.send(cc, channel::CONTROL, Reliability::ReliableOrdered, &encode_fwd(op::DATA, sub, b"hello")).unwrap();
    }
    c.send(cc, channel::CONTROL, Reliability::ReliableOrdered, &encode_fwd(op::CLOSE, 1, &[])).unwrap();
    c.send(cc, channel::CONTROL, Reliability::ReliableOrdered, &encode_fwd(op::DATA, 1, b"late")).unwrap();
    let mut evs = Vec::new();
    for t in 0..50 {
        host.poll(t, &mut evs);
        c.poll(t, &mut Vec::new());
    }
    let connected: Vec<ConnId> = evs.iter().filter_map(|e| if let TransportEvent::Connected(v) = e { Some(*v) } else { None }).collect();
    // The primary conn itself plus three sub-peers.
    assert_eq!(connected.len(), 4);
    assert_eq!(connected.iter().filter(|v| **v >= SUB_BASE).count(), 3);
    assert_eq!(host.stats().subs_refused, 1);
    assert_eq!(host.stats().dropped_closed_sub, 1, "data after close is dropped");
    let msgs = evs.iter().filter(|e| matches!(e, TransportEvent::Message { conn, .. } if *conn >= SUB_BASE)).count();
    assert_eq!(msgs, 3);
    assert!(evs.iter().any(|e| matches!(e, TransportEvent::Disconnected(v, DisconnectReason::ClosedByPeer) if *v >= SUB_BASE)));
}

#[test]
fn oversize_forwarded_reliable_message_closes_only_that_copy() {
    let hub = Hub::new(4);
    let ht = hub.endpoint(true);
    let hid = ht.id();
    let mut host: M = M::new(ht);
    let mut relay: M = M::new(hub.endpoint(false));
    let up = relay.connect(hid, 0).unwrap();
    let rl = hub.endpoint(true);
    let rlid = rl.id();
    relay.attach_local(rl, "local");
    relay.set_forwarding(true);
    let mut copy = hub.endpoint(false);
    let cc = copy.connect(rlid, 0).unwrap();
    copy.send(cc, channel::BULK, Reliability::ReliableOrdered, &vec![1u8; MAX_MESSAGE]).unwrap();
    let mut copy_evs = Vec::new();
    for t in 0..50 {
        host.poll(t, &mut Vec::new());
        relay.poll(t, &mut Vec::new());
        copy.poll(t, &mut copy_evs);
    }
    assert_eq!(relay.stats().dropped_oversize, 1);
    assert_eq!(relay.local_peers(), 0);
    assert!(copy_evs.iter().any(|e| matches!(e, TransportEvent::Disconnected(_, DisconnectReason::ClosedByPeer))));
    // The relay's own link is untouched.
    assert!(relay.send(up, channel::GAME, Reliability::ReliableOrdered, b"ok").is_ok());
}

/// The largest message the session lets anyone send must reach a forwarded copy and come back
/// from it, both reliable (GAME, BULK) and unreliable (STATE): the forward header must still fit
/// under 524288 / 1200 (wire.rs reserves it).
#[test]
fn session_size_limits_hold_through_forwarding_both_ways() {
    use crate::wire::{MAX_PAYLOAD, MAX_UNRELIABLE_PAYLOAD};
    let mut w = World::four(9, Faults { latency_ms: 2, ..Default::default() });
    let b2 = w.id("B2");
    let big = vec![0x5Au8; MAX_PAYLOAD];
    let small = vec![0xA5u8; MAX_UNRELIABLE_PAYLOAD];
    // Down: host -> everyone (B2 through B1).
    w.host.send(Target::Joined, kind::BULK, &big).unwrap();
    w.host.send(Target::Joined, kind::STATE, &small).unwrap();
    // Up: B2 -> host -> everyone else.
    w.b2.as_mut().unwrap().send(kind::GAME, &big).unwrap();
    w.b2.as_mut().unwrap().send(kind::STATE, &small).unwrap();
    // One byte more is refused by the session itself, never by the forwarding path.
    assert!(w.b2.as_mut().unwrap().send(kind::GAME, &vec![0; MAX_PAYLOAD + 1]).is_err());
    assert!(w.b2.as_mut().unwrap().send(kind::STATE, &vec![0; MAX_UNRELIABLE_PAYLOAD + 1]).is_err());
    w.run(2000);
    let got = |evs: &[ClientEvent], o: PeerId, k: u8, len: usize| {
        evs.iter().any(|e| matches!(e, ClientEvent::Message { origin, kind, payload } if *origin == o && *kind == k && payload.len() == len))
    };
    assert!(got(&w.b2ev, crate::HOST_PEER, kind::BULK, MAX_PAYLOAD), "B2 missed the host's largest reliable message");
    assert!(got(&w.b2ev, crate::HOST_PEER, kind::STATE, MAX_UNRELIABLE_PAYLOAD), "B2 missed the host's largest unreliable message");
    for (name, evs) in [("A2", &w.a2ev), ("B1", &w.b1ev)] {
        assert!(got(evs, b2, kind::GAME, MAX_PAYLOAD), "{name} missed B2's largest reliable message");
        assert!(got(evs, b2, kind::STATE, MAX_UNRELIABLE_PAYLOAD), "{name} missed B2's largest unreliable message");
    }
    for m in [&w.host.transport().stats().clone(), &w.b1.as_ref().unwrap().transport().stats().clone()] {
        assert_eq!(m.dropped_oversize, 0, "{m:?}");
    }
    assert_eq!(w.b1.as_ref().unwrap().transport().local_peers(), 1, "B2 still forwarded");
    assert_eq!(w.host.violations(), 0);
}
