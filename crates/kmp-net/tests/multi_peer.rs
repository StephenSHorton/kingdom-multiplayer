//! In-process multi-peer tests over the loopback hub, on virtual time (no sleeps).

use kmp_net::loopback::{Faults, Hub, LoopbackTransport};
use kmp_net::wire::{self, MAX_PAYLOAD};
use kmp_net::*;
use std::collections::HashMap;

const BUILD: [u8; 32] = [0xAB; 32];

fn cfg(name: &str) -> SessionConfig {
    let mut c = SessionConfig::new(Identity::new(BUILD, "0.1.0", name));
    c.timing.timeout_ms = 3000;
    c.timing.ping_interval_ms = 200;
    c.timing.handshake_timeout_ms = 2000;
    c
}

struct Net {
    hub: Hub,
    now: u64,
    host: HostSession<LoopbackTransport>,
    host_ep: u32,
    clients: Vec<ClientSession<LoopbackTransport>>,
    client_eps: Vec<u32>,
    host_events: Vec<HostEvent>,
    client_events: Vec<Vec<ClientEvent>>,
    /// Host relays every app message from a client to the other caught-up clients.
    relay: bool,
    /// Host greets each new peer in the same tick it joins (GAME + BULK + STATE).
    greet: bool,
}

impl Net {
    fn new(seed: u64, faults: Faults, max_peers: u16) -> Net {
        let hub = Hub::new(seed);
        hub.set_default_faults(faults);
        let ht = hub.endpoint(true);
        let host_ep = ht.id();
        Net {
            host: HostSession::new(ht, cfg("host"), max_peers, 0),
            hub,
            now: 0,
            host_ep,
            clients: Vec::new(),
            client_eps: Vec::new(),
            host_events: Vec::new(),
            client_events: Vec::new(),
            relay: true,
            greet: false,
        }
    }

    fn add_client(&mut self, c: SessionConfig) -> usize {
        let t = self.hub.endpoint(false);
        self.client_eps.push(t.id());
        self.clients.push(ClientSession::connect(t, self.host_ep, c, self.now).unwrap());
        self.client_events.push(Vec::new());
        self.clients.len() - 1
    }

    fn run(&mut self, ms: u64) {
        for _ in 0..ms {
            self.now += 1;
            let evs = self.host.tick(self.now);
            for e in &evs {
                if let (true, HostEvent::Message { from, kind, payload }) = (self.relay, e) {
                    self.host.relay(*from, Target::CaughtUpExcept(*from), *kind, payload).unwrap();
                }
                if let (true, HostEvent::PeerJoined { peer, .. }) = (self.greet, e) {
                    self.host.send(Target::One(*peer), kind::GAME, b"greet").unwrap();
                    self.host.send(Target::One(*peer), kind::BULK, &[7; 100_000]).unwrap();
                    self.host.send(Target::One(*peer), kind::STATE, b"pos").unwrap();
                }
            }
            self.host_events.extend(evs);
            for (i, c) in self.clients.iter_mut().enumerate() {
                let evs = c.tick(self.now);
                self.client_events[i].extend(evs);
            }
        }
    }

    fn run_until(&mut self, max_ms: u64, mut f: impl FnMut(&Net) -> bool) {
        for _ in 0..max_ms {
            if f(self) {
                return;
            }
            self.run(1);
        }
        panic!("condition not met within {max_ms} virtual ms");
    }
}

fn messages(evs: &[ClientEvent], k: u8) -> Vec<(PeerId, Vec<u8>)> {
    evs.iter()
        .filter_map(|e| match e {
            ClientEvent::Message { origin, kind, payload } if *kind == k => Some((*origin, payload.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn host_plus_eight_clients_with_faults() {
    for seed in [42, 7, 1234, 99_999] {
        eight_clients(seed);
    }
}

fn eight_clients(seed: u64) {
    let faults = Faults { latency_ms: 15, jitter_ms: 25, loss: 0.1, duplicate: 0.05 };
    let mut net = Net::new(seed, faults, 9);
    for i in 0..8 {
        net.add_client(cfg(&format!("p{i}")));
    }
    net.run_until(3000, |n| n.clients.iter().all(|c| c.state() == ClientState::Joined));
    let ids: Vec<PeerId> = net.clients.iter().map(|c| c.peer_id()).collect();
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted, (2..=9).collect::<Vec<_>>(), "unique peer ids 2..=9");
    assert!(net.clients.iter().all(|c| c.session_id() == net.host.session_id()));
    assert_eq!(net.host.peers().len(), 8);
    net.run(200);
    // Everyone knows everyone: welcome list + later PEER_JOINED.
    for (i, evs) in net.client_events.iter().enumerate() {
        let mut known: Vec<PeerId> = Vec::new();
        for e in evs {
            match e {
                ClientEvent::Welcomed { peers, .. } => known.extend(peers.iter().map(|p| p.peer)),
                ClientEvent::PeerJoined(p) => known.push(p.peer),
                _ => {}
            }
        }
        known.push(ids[i]);
        known.sort();
        assert_eq!(known, (1..=9).collect::<Vec<_>>(), "client {i} peer list");
    }
    for id in &ids {
        net.host.set_caught_up(*id, true).unwrap();
    }

    // Each client sends 60 reliable game messages and some unreliable state; a stall
    // freezes client 3 mid-stream (shorter than the timeout).
    const N: u8 = 60;
    for round in 0..N {
        for c in net.clients.iter_mut() {
            let me = c.peer_id() as u8;
            c.send(kind::GAME, &[me, round]).unwrap();
            c.send(kind::STATE, &[me, round]).unwrap();
        }
        if round == 20 {
            net.hub.stall_endpoint(net.client_eps[3], net.now + 1500);
        }
        net.run(7);
    }
    net.run(2500);

    for (i, evs) in net.client_events.iter().enumerate() {
        let got = messages(evs, kind::GAME);
        let mut per: HashMap<PeerId, Vec<u8>> = HashMap::new();
        for (origin, p) in got {
            assert_eq!(origin as u8, p[0], "origin stamped by host matches sender");
            per.entry(origin).or_default().push(p[1]);
        }
        for other in &ids {
            if *other == ids[i] {
                assert!(!per.contains_key(other), "no echo to sender");
                continue;
            }
            assert_eq!(per.get(other).cloned().unwrap_or_default(), (0..N).collect::<Vec<_>>(), "client {i} from {other}: all, in order");
        }
        // Unreliable: some got through, never more than sent per origin, no stale ones.
        let st = messages(evs, kind::STATE);
        assert!(!st.is_empty());
        let mut last: HashMap<PeerId, u8> = HashMap::new();
        for (o, p) in st {
            if let Some(l) = last.get(&o) {
                assert!(p[1] > *l, "stale unreliable delivered");
            }
            last.insert(o, p[1]);
        }
    }
    assert!(net.hub.dropped_unreliable() > 0, "loss was exercised");
    assert_eq!(net.host.violations(), 0);
    assert!(net.host_events.iter().all(|e| !matches!(e, HostEvent::PeerLeft { .. } | HostEvent::Violation { .. })));

    // Bulk: a full game world-sync chunk (512000 bytes) to everyone.
    let chunk: Vec<u8> = (0..512_000u32).map(|i| (i * 7 % 251) as u8).collect();
    assert_eq!(net.host.send(Target::CaughtUp, kind::BULK, &chunk).unwrap(), 8);
    net.run(500);
    for evs in &net.client_events {
        let b = messages(evs, kind::BULK);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0], (HOST_PEER, chunk.clone()));
    }
    // One byte over the session cap is refused before it reaches the transport.
    assert!(matches!(net.host.send(Target::CaughtUp, kind::BULK, &vec![0; MAX_PAYLOAD + 1]), Err(SessionError::TooLarge { .. })));

    // RTT measured on both sides via heartbeats.
    assert!(net.clients.iter().all(|c| c.rtt_ms().is_some()));
    assert!(net.host.peers().iter().all(|p| p.rtt_ms.is_some()));

    // A ninth client is refused: full.
    let extra = net.add_client(cfg("late"));
    net.run(500);
    assert!(net.client_events[extra].iter().any(|e| matches!(e, ClientEvent::Rejected(r) if r.reason == RejectReason::Full)));
    assert_eq!(net.clients[extra].state(), ClientState::Closed);
}

#[test]
fn handshake_rejections() {
    let mut net = Net::new(1, Faults { latency_ms: 5, ..Default::default() }, 8);
    let mut bad_proto = cfg("a");
    bad_proto.identity.proto = 999;
    let mut bad_build = cfg("b");
    bad_build.identity.game_build_hash = [0; 32];
    let mut bad_mod = cfg("c");
    bad_mod.identity.mod_version = "9.9.9".into();
    let a = net.add_client(bad_proto);
    let b = net.add_client(bad_build);
    let c = net.add_client(bad_mod);
    net.run(300);
    let reason = |n: &Net, i: usize| {
        n.client_events[i].iter().find_map(|e| match e {
            ClientEvent::Rejected(r) => Some(r.reason),
            _ => None,
        })
    };
    assert_eq!(reason(&net, a), Some(RejectReason::Protocol));
    assert_eq!(reason(&net, b), Some(RejectReason::GameBuild));
    assert_eq!(reason(&net, c), Some(RejectReason::ModVersion));
    // The detail names both full versions, so the joiner's line can say "host runs X, you run Y".
    let detail = net.client_events[c].iter().find_map(|e| match e {
        ClientEvent::Rejected(r) => Some(r.detail.clone()),
        _ => None,
    });
    assert_eq!(detail.and_then(|d| kmp_net::wire::VersionDiff::decode(&d)), Some(kmp_net::wire::VersionDiff { host: "0.1.0".into(), joiner: "9.9.9".into() }));
    assert!(net.host.peers().is_empty());

    net.host.set_accepting(false);
    let d = net.add_client(cfg("d"));
    net.run(300);
    assert_eq!(reason(&net, d), Some(RejectReason::NotAccepting));
    assert_eq!(net.host_events.iter().filter(|e| matches!(e, HostEvent::HandshakeRejected { .. })).count(), 4);
}

#[test]
fn origin_is_taken_from_the_connection() {
    let mut net = Net::new(2, Faults { latency_ms: 3, ..Default::default() }, 4);
    let a = net.add_client(cfg("a"));
    let b = net.add_client(cfg("b"));
    net.run(100);
    let (ida, idb) = (net.clients[a].peer_id(), net.clients[b].peer_id());
    net.host.set_caught_up(ida, true).unwrap();
    net.host.set_caught_up(idb, true).unwrap();
    // Client a claims to be the host, then claims to be b.
    net.clients[a].send_with_origin(kind::GAME, HOST_PEER, b"spoof1").unwrap();
    net.clients[a].send_with_origin(kind::GAME, idb, b"spoof2").unwrap();
    net.run(100);
    let host_saw: Vec<PeerId> = net
        .host_events
        .iter()
        .filter_map(|e| match e {
            HostEvent::Message { from, .. } => Some(*from),
            _ => None,
        })
        .collect();
    assert_eq!(host_saw, vec![ida, ida]);
    assert_eq!(messages(&net.client_events[b], kind::GAME), vec![(ida, b"spoof1".to_vec()), (ida, b"spoof2".to_vec())]);
}

#[test]
fn not_caught_up_peers_skip_caught_up_fanout() {
    let mut net = Net::new(3, Faults { latency_ms: 3, ..Default::default() }, 4);
    net.relay = false;
    let a = net.add_client(cfg("a"));
    let b = net.add_client(cfg("b"));
    net.run(100);
    net.host.set_caught_up(net.clients[a].peer_id(), true).unwrap();
    assert_eq!(net.host.send(Target::CaughtUp, kind::GAME, b"live").unwrap(), 1);
    assert_eq!(net.host.send(Target::Joined, kind::GAME, b"all").unwrap(), 2);
    let idb = net.clients[b].peer_id();
    assert_eq!(net.host.send(Target::JoinedExcept(idb), kind::GAME, b"not-b").unwrap(), 1);
    assert_eq!(net.host.send(Target::One(idb), kind::GAME, b"only-b").unwrap(), 1);
    assert!(matches!(net.host.send(Target::One(77), kind::GAME, b"x"), Err(SessionError::UnknownPeer(77))));
    net.run(50);
    let pa: Vec<Vec<u8>> = messages(&net.client_events[a], kind::GAME).into_iter().map(|m| m.1).collect();
    let pb: Vec<Vec<u8>> = messages(&net.client_events[b], kind::GAME).into_iter().map(|m| m.1).collect();
    assert_eq!(pa, vec![b"live".to_vec(), b"all".to_vec(), b"not-b".to_vec()]);
    assert_eq!(pb, vec![b"all".to_vec(), b"only-b".to_vec()]);
}

#[test]
fn silent_peer_times_out_and_others_are_told() {
    let mut net = Net::new(4, Faults { latency_ms: 5, jitter_ms: 5, ..Default::default() }, 4);
    let a = net.add_client(cfg("a"));
    let b = net.add_client(cfg("b"));
    net.run(200);
    let ida = net.clients[a].peer_id();
    net.hub.cut(net.client_eps[a]);
    net.run(3500);
    assert!(net.host_events.contains(&HostEvent::PeerLeft { peer: ida, reason: LeaveReason::Timeout }));
    assert!(net.client_events[b].contains(&ClientEvent::PeerLeft(ida)));
    assert_eq!(net.host.peers().len(), 1);
    // b stayed healthy through it (heartbeats).
    assert_eq!(net.clients[b].state(), ClientState::Joined);
    // The cut client notices too (its own timeout).
    assert!(net.client_events[a].contains(&ClientEvent::Disconnected(LeaveReason::Timeout)));
}

#[test]
fn reliable_violation_kicks_and_unreliable_violations_strike() {
    let mut net = Net::new(5, Faults { latency_ms: 2, ..Default::default() }, 4);
    let a = net.add_client(cfg("a"));
    let b = net.add_client(cfg("b"));
    net.run(100);
    let (ida, idb) = (net.clients[a].peer_id(), net.clients[b].peer_id());
    let session = net.host.session_id();

    // b: unreliable junk (unknown kind on STATE) -> violations, not an instant kick.
    for i in 0..3u32 {
        let raw = wire::encode(200, 0, session, 1000 + i, b"junk");
        net.clients[b].transport_mut().send(1, channel::STATE, Reliability::Unreliable, &raw).unwrap();
    }
    // a: a reliable GAME message with a sequence gap -> stream broken -> kicked.
    let raw = wire::encode(kind::GAME, 0, session, 55, b"gap");
    net.clients[a].transport_mut().send(1, channel::GAME, Reliability::ReliableOrdered, &raw).unwrap();
    net.run(1000);

    let viol: Vec<PeerId> = net
        .host_events
        .iter()
        .filter_map(|e| match e {
            HostEvent::Violation { peer, .. } => Some(*peer),
            _ => None,
        })
        .collect();
    assert_eq!(viol.iter().filter(|p| **p == idb).count(), 3);
    assert_eq!(viol.iter().filter(|p| **p == ida).count(), 1);
    assert!(net.host_events.contains(&HostEvent::PeerLeft { peer: ida, reason: LeaveReason::Rejected(RejectReason::Misbehaving) }));
    assert!(net.client_events[a].iter().any(|e| matches!(e, ClientEvent::Rejected(r) if r.reason == RejectReason::Misbehaving)));
    assert_eq!(net.clients[b].state(), ClientState::Joined);
    assert_eq!(net.host.peers().len(), 1);
}

#[test]
fn connection_that_never_says_hello_is_dropped() {
    let mut net = Net::new(6, Faults { latency_ms: 2, ..Default::default() }, 4);
    let mut raw = net.hub.endpoint(false);
    raw.connect(net.host_ep, 0).unwrap();
    net.run(2500);
    assert!(net.host_events.iter().any(|e| matches!(e, HostEvent::HandshakeRejected { reason: RejectReason::HandshakeTimeout, .. })));
    let mut evs = Vec::new();
    raw.poll(net.now, &mut evs);
    assert!(evs.iter().any(|e| matches!(e, TransportEvent::Disconnected(_, DisconnectReason::ClosedByPeer))));
}

#[test]
fn garbage_before_hello_is_rejected() {
    let mut net = Net::new(7, Faults { latency_ms: 2, ..Default::default() }, 4);
    let mut raw = net.hub.endpoint(false);
    let c = raw.connect(net.host_ep, 0).unwrap();
    raw.send(c, channel::GAME, Reliability::ReliableOrdered, &wire::encode(kind::GAME, 0, 0, 0, b"hi")).unwrap();
    net.run(1000);
    assert!(net.host_events.iter().any(|e| matches!(e, HostEvent::HandshakeRejected { reason: RejectReason::Malformed, .. })));
    assert!(net.host.peers().is_empty());
}

#[test]
fn messages_sent_right_after_welcome_do_not_break_the_join() {
    // Reliable order is per channel, so GAME/BULK sent in the same tick as WELCOME can
    // overtake it. The client must hold them until WELCOME, not fail the join.
    for seed in 0..20 {
        let mut net = Net::new(seed, Faults { latency_ms: 5, jitter_ms: 40, loss: 0.0, duplicate: 0.0 }, 9);
        net.greet = true;
        for i in 0..4 {
            net.add_client(cfg(&format!("p{i}")));
        }
        net.run(500);
        for (i, c) in net.clients.iter().enumerate() {
            assert_eq!(c.state(), ClientState::Joined, "seed {seed} client {i}: {:?}", net.client_events[i]);
            let evs = &net.client_events[i];
            assert!(matches!(evs[0], ClientEvent::Welcomed { .. }), "welcome first");
            assert_eq!(messages(evs, kind::GAME), vec![(HOST_PEER, b"greet".to_vec())]);
            assert_eq!(messages(evs, kind::BULK).len(), 1);
            assert!(!evs.iter().any(|e| matches!(e, ClientEvent::Violation(_))));
        }
    }
}

/// Loopback wrapper whose sends to one connection fail once `fail_conn` is set.
struct Flaky {
    inner: LoopbackTransport,
    fail_conn: Option<ConnId>,
}

impl Transport for Flaky {
    type Addr = u32;
    fn connect(&mut self, addr: u32, now_ms: u64) -> Result<ConnId, SendError> {
        self.inner.connect(addr, now_ms)
    }
    fn send(&mut self, conn: ConnId, channel: u8, reliability: Reliability, data: &[u8]) -> Result<(), SendError> {
        if Some(conn) == self.fail_conn {
            return Err(SendError::Backend("injected".into()));
        }
        self.inner.send(conn, channel, reliability, data)
    }
    fn disconnect(&mut self, conn: ConnId) {
        self.inner.disconnect(conn)
    }
    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>) {
        self.inner.poll(now_ms, out)
    }
}

#[test]
fn fan_out_survives_one_failing_peer() {
    let hub = Hub::new(8);
    hub.set_default_faults(Faults { latency_ms: 2, ..Default::default() });
    let ht = hub.endpoint(true);
    let hid = ht.id();
    let mut host = HostSession::new(Flaky { inner: ht, fail_conn: None }, cfg("host"), 8, 0);
    let mut clients: Vec<_> = (0..3).map(|i| ClientSession::connect(hub.endpoint(false), hid, cfg(&format!("c{i}")), 0).unwrap()).collect();
    let mut cev: Vec<Vec<ClientEvent>> = vec![Vec::new(); 3];
    let mut hev = Vec::new();
    let mut now = 0;
    let mut run = |host: &mut HostSession<Flaky>, clients: &mut Vec<ClientSession<LoopbackTransport>>, cev: &mut Vec<Vec<ClientEvent>>, hev: &mut Vec<HostEvent>, ms: u64| {
        for _ in 0..ms {
            now += 1;
            hev.extend(host.tick(now));
            for (i, c) in clients.iter_mut().enumerate() {
                cev[i].extend(c.tick(now));
            }
        }
    };
    run(&mut host, &mut clients, &mut cev, &mut hev, 100);
    assert_eq!(host.peers().len(), 3);
    // Host-side conn ids are 1..=3 in connect order; break the middle one.
    let victim = clients[1].peer_id();
    let victim_conn = hev
        .iter()
        .filter_map(|e| match e {
            HostEvent::PeerJoined { peer, .. } => Some(*peer),
            _ => None,
        })
        .position(|p| p == victim)
        .unwrap() as ConnId
        + 1;
    host.transport_mut().fail_conn = Some(victim_conn);
    assert_eq!(host.send(Target::Joined, kind::GAME, b"x").unwrap(), 2);
    run(&mut host, &mut clients, &mut cev, &mut hev, 50);
    assert!(hev.contains(&HostEvent::PeerLeft { peer: victim, reason: LeaveReason::SendFailed }));
    for i in [0, 2] {
        assert_eq!(messages(&cev[i], kind::GAME), vec![(HOST_PEER, b"x".to_vec())]);
        assert!(cev[i].contains(&ClientEvent::PeerLeft(victim)));
    }
    assert_eq!(host.peers().len(), 2);
}
