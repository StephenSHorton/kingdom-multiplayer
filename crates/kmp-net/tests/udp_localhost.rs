//! Real sockets on 127.0.0.1 (never another interface, so no firewall prompt), real
//! clock, with emulated send loss to exercise resends.

use kmp_net::udp::{UdpConfig, UdpTransport};
use kmp_net::*;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const BUILD: [u8; 32] = [0x5A; 32];

fn cfg(name: &str) -> SessionConfig {
    let mut c = SessionConfig::new(Identity::new(BUILD, "0.1.0", name));
    c.timing.ping_interval_ms = 100;
    c
}

fn udp(accept: bool, loss: f32, seed: u64) -> UdpTransport {
    UdpTransport::bind(0, UdpConfig { accept_incoming: accept, send_loss: loss, seed, ..Default::default() }).unwrap()
}

struct Clock(Instant);
impl Clock {
    fn ms(&self) -> u64 {
        self.0.elapsed().as_millis() as u64
    }
}

#[test]
fn udp_transport_full_size_message_and_cap() {
    let clock = Clock(Instant::now());
    let mut a = udp(true, 0.05, 11);
    let mut b = udp(false, 0.05, 12);
    let addr = a.local_addr().unwrap();
    assert!(addr.ip().is_loopback());
    let c = b.connect(addr, clock.ms()).unwrap();
    let big: Vec<u8> = (0..MAX_MESSAGE as u32).map(|i| (i % 253) as u8).collect();
    b.send(c, channel::BULK, Reliability::ReliableOrdered, &big).unwrap();
    b.send(c, channel::BULK, Reliability::ReliableOrdered, b"").unwrap();
    b.send(c, channel::BULK, Reliability::ReliableOrdered, b"after").unwrap();
    // Same cap, same error as every other backend.
    assert_eq!(
        b.send(c, channel::BULK, Reliability::ReliableOrdered, &vec![0; MAX_MESSAGE + 1]),
        Err(SendError::TooLarge { len: MAX_MESSAGE + 1, max: MAX_MESSAGE })
    );
    assert_eq!(b.send(c, CHANNEL_COUNT, Reliability::ReliableOrdered, b"x"), Err(SendError::BadChannel(CHANNEL_COUNT)));
    assert!(matches!(b.send(c, channel::STATE, Reliability::Unreliable, &[0; MAX_UNRELIABLE + 1]), Err(SendError::TooLarge { .. })));

    let mut got = Vec::new();
    let mut connected = false;
    let deadline = Instant::now() + Duration::from_secs(20);
    while got.len() < 3 && Instant::now() < deadline {
        let mut ev = Vec::new();
        a.poll(clock.ms(), &mut ev);
        b.poll(clock.ms(), &mut Vec::new());
        for e in ev {
            match e {
                TransportEvent::Connected(_) => connected = true,
                TransportEvent::Message { data, channel, reliability, .. } => {
                    assert_eq!((channel, reliability), (channel::BULK, Reliability::ReliableOrdered));
                    got.push(data)
                }
                TransportEvent::Disconnected(..) => panic!("unexpected disconnect"),
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(connected);
    assert_eq!(got.len(), 3, "timed out");
    assert!(got[0] == big, "full-size message intact");
    assert!(got[1].is_empty());
    assert_eq!(got[2], b"after");
    assert!(b.stats().emulated_drops > 0 && b.stats().resends > 0, "loss + resend exercised: {:?}", b.stats());

    // Close is seen by the other side.
    b.disconnect(c);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut closed = false;
    while !closed && Instant::now() < deadline {
        let mut ev = Vec::new();
        a.poll(clock.ms(), &mut ev);
        closed = ev.iter().any(|e| matches!(e, TransportEvent::Disconnected(_, DisconnectReason::ClosedByPeer)));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(closed);
}

#[test]
fn udp_connect_to_nobody_fails() {
    let clock = Clock(Instant::now());
    // Bind then drop a socket to get a port nobody listens on.
    let dead = udp(false, 0.0, 1).local_addr().unwrap();
    let mut t = UdpTransport::bind(0, UdpConfig { connect_timeout_ms: 300, ..Default::default() }).unwrap();
    let c = t.connect(dead, clock.ms()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut failed = false;
    while !failed && Instant::now() < deadline {
        let mut ev = Vec::new();
        t.poll(clock.ms(), &mut ev);
        failed = ev.contains(&TransportEvent::Disconnected(c, DisconnectReason::ConnectFailed));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(failed);
}

#[test]
fn udp_session_host_and_three_clients() {
    let clock = Clock(Instant::now());
    let ht = udp(true, 0.03, 21);
    let addr = ht.local_addr().unwrap();
    let mut host = HostSession::new(ht, cfg("host"), 8, clock.ms());
    let mut clients: Vec<ClientSession<UdpTransport>> =
        (0..3).map(|i| ClientSession::connect(udp(false, 0.03, 30 + i), addr, cfg(&format!("c{i}")), clock.ms()).unwrap()).collect();
    let mut cev: Vec<Vec<ClientEvent>> = vec![Vec::new(); 3];
    let mut hev: Vec<HostEvent> = Vec::new();

    let pump = |host: &mut HostSession<UdpTransport>, clients: &mut Vec<ClientSession<UdpTransport>>, cev: &mut Vec<Vec<ClientEvent>>, hev: &mut Vec<HostEvent>| {
        let now = clock.ms();
        for e in host.tick(now) {
            if let HostEvent::Message { from, kind, payload } = &e {
                host.relay(*from, Target::CaughtUpExcept(*from), *kind, payload).unwrap();
            }
            hev.push(e);
        }
        for (i, c) in clients.iter_mut().enumerate() {
            cev[i].extend(c.tick(now));
        }
        std::thread::sleep(Duration::from_millis(1));
    };

    let deadline = Instant::now() + Duration::from_secs(10);
    while !clients.iter().all(|c| c.state() == ClientState::Joined) {
        assert!(Instant::now() < deadline, "handshake timed out");
        pump(&mut host, &mut clients, &mut cev, &mut hev);
    }
    for p in host.peers() {
        host.set_caught_up(p.peer, true).unwrap();
    }

    // Each client: 40 game messages + one 300 KB bulk message, relayed to the others.
    let bulk = |id: u8| -> Vec<u8> { (0..300_000u32).map(|i| (i as u8) ^ id).collect() };
    for round in 0..40u8 {
        for c in clients.iter_mut() {
            let me = c.peer_id() as u8;
            c.send(kind::GAME, &[me, round]).unwrap();
            if round == 10 {
                c.send(kind::BULK, &bulk(me)).unwrap();
            }
        }
        pump(&mut host, &mut clients, &mut cev, &mut hev);
    }
    // And the host pushes a full world-sync sized chunk to everyone.
    let chunk: Vec<u8> = (0..512_000u32).map(|i| (i % 249) as u8).collect();
    assert_eq!(host.send(Target::CaughtUp, kind::BULK, &chunk).unwrap(), 3);

    let ids: Vec<PeerId> = clients.iter().map(|c| c.peer_id()).collect();
    let done = |cev: &Vec<Vec<ClientEvent>>| {
        cev.iter().all(|evs| {
            let g = evs.iter().filter(|e| matches!(e, ClientEvent::Message { kind: k, .. } if *k == kind::GAME)).count();
            let b = evs.iter().filter(|e| matches!(e, ClientEvent::Message { kind: k, .. } if *k == kind::BULK)).count();
            g == 80 && b == 3
        })
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(&cev) {
        assert!(Instant::now() < deadline, "relay timed out");
        pump(&mut host, &mut clients, &mut cev, &mut hev);
    }
    for (i, evs) in cev.iter().enumerate() {
        let mut games: HashMap<PeerId, Vec<u8>> = HashMap::new();
        let mut bulks = 0;
        for e in evs {
            if let ClientEvent::Message { origin, kind: k, payload } = e {
                if *k == kind::GAME {
                    assert_eq!(*origin as u8, payload[0]);
                    games.entry(*origin).or_default().push(payload[1]);
                } else if *k == kind::BULK {
                    bulks += 1;
                    if *origin == HOST_PEER {
                        assert!(*payload == chunk);
                    } else {
                        assert!(*payload == bulk(*origin as u8));
                    }
                }
            }
        }
        assert_eq!(bulks, 3);
        for o in &ids {
            if *o != ids[i] {
                assert_eq!(games[o], (0..40).collect::<Vec<_>>());
            }
        }
    }
    assert_eq!(host.violations(), 0);

    // A client leaving is seen by the host and the others.
    let gone = clients[0].peer_id();
    clients[0].close();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cev[1].contains(&ClientEvent::PeerLeft(gone)) {
        assert!(Instant::now() < deadline, "leave not seen");
        pump(&mut host, &mut clients, &mut cev, &mut hev);
    }
    assert!(hev.contains(&HostEvent::PeerLeft { peer: gone, reason: LeaveReason::Transport(DisconnectReason::ClosedByPeer) }));
    host.shutdown();
}
