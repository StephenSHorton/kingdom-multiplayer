//! PROTO 3: mods list + hash in the handshake, and the mod channels (MOD_STATE, MOD_RELIABLE).
//! Loopback hub, virtual time.

use kmp_net::loopback::{Faults, Hub, LoopbackTransport};
use kmp_net::validate::MAX_MOD_STATE;
use kmp_net::wire::{self, ModEntry, ModList};
use kmp_net::*;

const BUILD: [u8; 32] = [0xAB; 32];

fn mods(list: &[(&str, &str)], tag: u8) -> ModList {
    ModList { hash: [tag; 32], mods: list.iter().map(|(i, v)| ModEntry { id: (*i).into(), version: (*v).into() }).collect() }
}

fn cfg(name: &str, m: ModList) -> SessionConfig {
    let mut c = SessionConfig::new(Identity::new(BUILD, "0.2.0", name).with_mods(m));
    c.timing.handshake_timeout_ms = 2000;
    c
}

struct W {
    hub: Hub,
    now: u64,
    host: HostSession<LoopbackTransport>,
    host_ep: u32,
    hev: Vec<HostEvent>,
}

impl W {
    fn new(host_mods: ModList) -> W {
        let hub = Hub::new(5);
        hub.set_default_faults(Faults { latency_ms: 3, ..Default::default() });
        let ht = hub.endpoint(true);
        let host_ep = ht.id();
        W { host: HostSession::new(ht, cfg("host", host_mods), 8, 0), hub, now: 0, host_ep, hev: Vec::new() }
    }
    fn client(&mut self, name: &str, m: ModList) -> ClientSession<LoopbackTransport> {
        let t = self.hub.endpoint(false);
        ClientSession::connect(t, self.host_ep, cfg(name, m), self.now).unwrap()
    }
    fn run(&mut self, ms: u64, clients: &mut [&mut ClientSession<LoopbackTransport>], cev: &mut [Vec<ClientEvent>]) {
        for _ in 0..ms {
            self.now += 1;
            self.hev.extend(self.host.tick(self.now));
            for (i, c) in clients.iter_mut().enumerate() {
                cev[i].extend(c.tick(self.now));
            }
        }
    }
}

#[test]
fn the_same_list_joins_and_both_sides_see_it() {
    let hm = mods(&[("multiplayer", "0.2.0"), ("counter", "0.2.0")], 1);
    // Same mods in another order: the lists are compared, not the order.
    let cm = mods(&[("counter", "0.2.0"), ("multiplayer", "0.2.0")], 1);
    let mut w = W::new(hm.clone());
    let mut a = w.client("a", cm.clone());
    let mut cev = vec![Vec::new()];
    w.run(200, &mut [&mut a], &mut cev);
    assert_eq!(a.state(), ClientState::Joined);
    let joined = w.hev.iter().find_map(|e| match e {
        HostEvent::PeerJoined { mods, .. } => Some(mods.clone()),
        _ => None,
    });
    assert_eq!(joined, Some(cm.clone()));
    assert_eq!(w.host.peers()[0].mods, cm);
    let welcomed = cev[0].iter().find_map(|e| match e {
        ClientEvent::Welcomed { host_mods, .. } => Some(host_mods.clone()),
        _ => None,
    });
    assert_eq!(welcomed, Some(hm.clone()));
    assert_eq!(a.host_mods(), &hm);
}

/// Stephen, 2026-12-12: a joiner whose mods differ is refused at the handshake with the
/// differences by name (a mod turned off counts as missing: it is not in the list).
#[test]
fn a_different_list_is_refused_with_the_differences() {
    let hm = mods(&[("multiplayer", "0.2.0"), ("counter", "0.2.0"), ("riders", "0.2.0")], 1);
    let cm = mods(&[("multiplayer", "0.2.0"), ("riders", "0.3.0"), ("extra", "1.0.0")], 2);
    let mut w = W::new(hm.clone());
    let mut a = w.client("a", cm);
    let mut cev = vec![Vec::new()];
    w.run(200, &mut [&mut a], &mut cev);
    assert_eq!(a.state(), ClientState::Closed);
    assert_eq!(a.leave_reason(), Some(LeaveReason::Rejected(RejectReason::ModsMismatch)));
    let r = a.rejection().expect("the reject is kept").clone();
    assert_eq!(r.reason, RejectReason::ModsMismatch);
    let d = wire::ModsDiff::decode(&r.detail);
    assert_eq!(d.only_host, ["counter"]);
    assert_eq!(d.only_client, ["extra"]);
    assert_eq!(d.versions, [("riders".to_string(), "0.2.0".to_string(), "0.3.0".to_string())]);
    assert!(w.host.peers().is_empty());
    let host_saw = w.hev.iter().find_map(|e| match e {
        HostEvent::HandshakeRejected { reason, name, detail, .. } => Some((*reason, name.clone(), detail.clone())),
        _ => None,
    });
    assert_eq!(host_saw, Some((RejectReason::ModsMismatch, "a".to_string(), r.detail.clone())));
    // A client with only the turned-off mod missing (counter) is refused the same way.
    let mut b = w.client("b", mods(&[("multiplayer", "0.2.0"), ("riders", "0.2.0")], 3));
    let mut cev = vec![Vec::new()];
    w.run(200, &mut [&mut b], &mut cev);
    assert_eq!(wire::ModsDiff::decode(&b.rejection().unwrap().detail).only_host, ["counter"]);
    // The host keeps running and still admits a matching joiner.
    let mut c = w.client("c", hm.clone());
    let mut cev = vec![Vec::new()];
    w.run(200, &mut [&mut c], &mut cev);
    assert_eq!(c.state(), ClientState::Joined);
    assert_eq!(w.host.peers().len(), 1);
}

#[test]
fn a_host_with_the_policy_off_lets_a_different_list_join() {
    let hm = mods(&[("multiplayer", "0.2.0"), ("counter", "0.2.0")], 1);
    let hub = Hub::new(5);
    let ht = hub.endpoint(true);
    let host_ep = ht.id();
    let mut hc = cfg("host", hm);
    hc.refuse_mods_mismatch = false;
    let mut w = W { host: HostSession::new(ht, hc, 8, 0), hub, now: 0, host_ep, hev: Vec::new() };
    let mut a = w.client("a", mods(&[("multiplayer", "0.2.0")], 2));
    let mut cev = vec![Vec::new()];
    w.run(200, &mut [&mut a], &mut cev);
    assert_eq!(a.state(), ClientState::Joined);
}

#[test]
fn mod_state_goes_host_to_client_and_mod_reliable_both_ways() {
    let mut w = W::new(ModList::default());
    let mut a = w.client("a", ModList::default());
    let mut cev = vec![Vec::new()];
    w.run(200, &mut [&mut a], &mut cev);
    let p = a.peer_id();
    // MOD_STATE: host -> client only.
    let st = wire::encode_mod_msg("counter", &[1, 2, 3]);
    assert_eq!(w.host.send(Target::Joined, kind::MOD_STATE, &st).unwrap(), 1);
    assert_eq!(a.send(kind::MOD_STATE, &st), Err(SessionError::NotAllowed(kind::MOD_STATE)));
    // The cap leaves room for the envelope and a forward header.
    let big = vec![0u8; MAX_MOD_STATE + 1];
    assert!(matches!(w.host.send(Target::Joined, kind::MOD_STATE, &big), Err(SessionError::TooLarge { .. })));
    const _: () = assert!(MAX_MOD_STATE + wire::HEADER_LEN + kmp_net::mux::FWD_HEADER <= MAX_UNRELIABLE);
    // MOD_RELIABLE: both directions, in order.
    for i in 0..5u8 {
        w.host.send(Target::One(p), kind::MOD_RELIABLE, &wire::encode_mod_msg("m", &[i])).unwrap();
        a.send(kind::MOD_RELIABLE, &wire::encode_mod_msg("m", &[100 + i])).unwrap();
    }
    w.run(200, &mut [&mut a], &mut cev);
    let got: Vec<(u8, Vec<u8>)> = cev[0]
        .iter()
        .filter_map(|e| match e {
            ClientEvent::Message { kind: k, payload, .. } if *k == kind::MOD_STATE || *k == kind::MOD_RELIABLE => Some((*k, payload.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(got.iter().filter(|g| g.0 == kind::MOD_STATE).count(), 1);
    let rel: Vec<u8> = got.iter().filter(|g| g.0 == kind::MOD_RELIABLE).map(|g| wire::decode_mod_msg(&g.1).unwrap().1[0]).collect();
    assert_eq!(rel, vec![0, 1, 2, 3, 4]);
    let from_client: Vec<(PeerId, u8)> = w
        .hev
        .iter()
        .filter_map(|e| match e {
            HostEvent::Message { from, kind: k, payload } if *k == kind::MOD_RELIABLE => Some((*from, wire::decode_mod_msg(payload).unwrap().1[0])),
            _ => None,
        })
        .collect();
    assert_eq!(from_client, (0..5).map(|i| (p, 100 + i)).collect::<Vec<_>>());
    assert!(!w.hev.iter().any(|e| matches!(e, HostEvent::Violation { .. })));
}

/// A HELLO in an older layout (PROTO 1 and 2 had no mods list) is refused as Protocol, not
/// Malformed, so 0.1.x / 0.2.0 players hear the real reason.
#[test]
fn old_hello_layouts_are_refused_as_protocol() {
    for proto in [1u16, 2] {
        let mut w = W::new(ModList::default());
        let mut t = w.hub.endpoint(false);
        let c = t.connect(w.host_ep, 0).unwrap();
        let mut old = proto.to_le_bytes().to_vec();
        old.extend_from_slice(&BUILD);
        for s in ["0.2.0", "old"] {
            old.push(s.len() as u8);
            old.extend_from_slice(s.as_bytes());
        }
        t.send(c, channel::CONTROL, Reliability::ReliableOrdered, &wire::encode(kind::HELLO, 0, 0, 0, &old)).unwrap();
        let mut reason = None;
        for _ in 0..200 {
            w.now += 1;
            w.hev.extend(w.host.tick(w.now));
            let mut evs = Vec::new();
            t.poll(w.now, &mut evs);
            for e in evs {
                if let TransportEvent::Message { data, .. } = e {
                    let env = wire::decode(&data).unwrap();
                    if env.kind == kind::REJECT {
                        reason = Some(wire::Reject::decode(env.payload).unwrap().reason);
                    }
                }
            }
        }
        assert_eq!(reason, Some(RejectReason::Protocol), "proto {proto}");
        assert!(w.host.peers().is_empty());
    }
}
