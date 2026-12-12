//! A scripted host on the kmp-net loopback hub (virtual time) drives one or two fakes through the
//! join sequence and checks what they send back.

use crate::fake::{Fake, FakeCfg, Pattern, Phase};
use crate::proto::{self, code};
use kmp_net::loopback::{Faults, Hub, LoopbackTransport};
use kmp_net::{kind, ClientSession, HostEvent, HostSession, Identity, SessionConfig, Target};
use std::collections::HashMap;

const BUILD: [u8; 32] = [0x11; 32];

#[derive(Default)]
struct PeerLog {
    codes: Vec<u8>,
    xs: Vec<(u64, f32)>,
    hb_acks: Vec<u32>,
    readies: Vec<i16>,
    raw_connect: bool,
}

struct Script {
    host: HostSession<LoopbackTransport>,
    log: HashMap<u16, PeerLog>,
    now: u64,
    hb_sent: Vec<u32>,
}

impl Script {
    fn send(&mut self, p: u16, msgs: &[Vec<u8>]) {
        let pkt = proto::packet(msgs);
        self.host.send(Target::One(p), kind::GAME, &proto::frame(0, &pkt)).unwrap();
    }

    fn tick(&mut self) {
        let evs = self.host.tick(self.now);
        for e in evs {
            let HostEvent::Message { from, kind: k, payload } = e else { continue };
            assert_eq!(k, kind::GAME);
            let l = self.log.entry(from).or_default();
            if payload[0] == proto::CTRL_CH {
                assert_eq!(payload[1], proto::OP_READY);
                l.readies.push(i16::from_le_bytes([payload[2], payload[3]]));
                continue;
            }
            let data = &payload[1..];
            if data == [proto::RAW_CONNECT] {
                l.raw_connect = true;
                self.send(from, &[vec![code::STEAM_CONNECT]]);
                continue;
            }
            let w = proto::walk(data);
            assert_eq!(w.stopped_at, None, "fake sent an unwalkable packet {data:02x?}");
            assert_eq!(w.trailing, 0);
            let mut replies: Vec<Vec<u8>> = Vec::new();
            let mut ctrl = None;
            for (o, n) in w.msgs {
                let m = &data[o..o + n];
                let l = self.log.get_mut(&from).unwrap();
                l.codes.push(m[0]);
                match m[0] {
                    code::HANDSHAKE => {
                        assert_eq!(m, proto::handshake().as_slice());
                        let mut m43 = vec![code::PLAYER_MODEL];
                        m43.extend_from_slice(&[7u8; 66]);
                        replies.push(vec![code::HANDSHAKE_ACK]);
                        replies.push(m43);
                        replies.push(proto::static_rpc(proto::SRPC_SPAWN_P2, &(-60.0f32).to_le_bytes()));
                    }
                    code::WORLD_SYNC_REQUEST => {
                        let mut ws = vec![code::WORLD_SYNC];
                        let body = [0x1f, 0x8b, 8, 0, 1, 2, 3, 4];
                        for v in [body.len() as u32, 0, body.len() as u32] {
                            ws.extend_from_slice(&v.to_le_bytes());
                        }
                        ws.extend_from_slice(&[0xff, 0xff]);
                        ws.extend_from_slice(&(body.len() as u32).to_le_bytes());
                        ws.extend_from_slice(&body);
                        replies.push(ws);
                        let mut ri = vec![code::REIGN_INFO];
                        ri.extend_from_slice(&3u16.to_le_bytes());
                        ri.extend_from_slice(b"{a}");
                        replies.push(ri);
                    }
                    code::CATCHUP_REQUEST => {
                        // Pool catch-up with one two-component item, then catch-up complete.
                        let mut p = vec![code::POOL_CATCHUP, 0x0c, 0, 1, 0];
                        p.extend_from_slice(&[0, 0, 0xd6, 4, 1, 0x76, 0xf6, 0x24, 0, 0x27, 0, 1, 2]);
                        for (name, data) in [(&b"Deer"[..], &b""[..]), (b"AB", b"\x00")] {
                            p.extend_from_slice(&(name.len() as u16).to_le_bytes());
                            p.extend_from_slice(name);
                            p.extend_from_slice(&(data.len() as u16).to_le_bytes());
                            p.extend_from_slice(data);
                        }
                        replies.push(p);
                        replies.push(vec![code::CATCHUP_COMPLETE]);
                        replies.push(vec![code::ALLOW_REROLL, 1, 0, 0, 0]);
                    }
                    code::CLIENT_READY => {
                        ctrl = Some(from);
                    }
                    code::HEARTBEAT => {
                        replies.push(proto::heartbeat_ack(proto::rd_u32(m, 1).unwrap()));
                    }
                    code::HEARTBEAT_ACK => l.hb_acks.push(proto::rd_u32(m, 1).unwrap()),
                    code::DYNAMIC_CRPC => {
                        assert_eq!(proto::rd_i16(m, 1), Some(proto::P2_MONARCH_ID));
                        assert_eq!(m[3], proto::POS_FN);
                        if let Some(x) = proto::position_x(&m[6..]) {
                            l.xs.push((self.now, x));
                        }
                    }
                    _ => {}
                }
            }
            if !replies.is_empty() {
                self.send(from, &replies);
            }
            if let Some(p) = ctrl {
                // nplayer: a puppet for another slot; the fake must answer READY.
                let mut v = vec![proto::CTRL_CH, proto::OP_PUPPET, 3];
                v.extend_from_slice(&810i16.to_le_bytes());
                v.extend_from_slice(&(-70.0f32).to_le_bytes());
                self.host.send(Target::One(p), kind::GAME, &v).unwrap();
                self.host.send(Target::One(p), kind::GAME, &[proto::CTRL_CH, proto::OP_HELLO, 2]).unwrap();
            }
        }
    }
}

fn cfg(name: &str) -> SessionConfig {
    SessionConfig::new(Identity::new(BUILD, "0.1.0", name))
}

fn setup(n: usize, pattern: Pattern) -> (Script, Vec<Fake<LoopbackTransport>>) {
    let hub = Hub::new(7);
    hub.set_default_faults(Faults { latency_ms: 5, ..Default::default() });
    let ht = hub.endpoint(true);
    let hid = ht.id();
    let host = HostSession::new(ht, cfg("host"), 8, 0);
    let mut fakes = Vec::new();
    for i in 0..n {
        let t = hub.endpoint(false);
        let s = ClientSession::connect(t, hid, cfg(&format!("f{i}")), 0).unwrap();
        fakes.push(Fake::new(s, FakeCfg { pattern, seed: i as u64 + 1, ..Default::default() }, 0));
    }
    (Script { host, log: HashMap::new(), now: 0, hb_sent: Vec::new() }, fakes)
}

fn run(s: &mut Script, fakes: &mut [Fake<LoopbackTransport>], until: u64) {
    while s.now < until {
        s.now += 1;
        // The host's own heartbeat to every peer, once a second.
        if s.now % 1000 == 0 {
            let peers: Vec<u16> = s.host.peers().iter().map(|p| p.peer).collect();
            let t = s.now as u32 * 3;
            s.hb_sent.push(t);
            for p in peers {
                s.send(p, &[proto::heartbeat(t)]);
            }
        }
        s.tick();
        for f in fakes.iter_mut() {
            f.tick(s.now);
        }
    }
}

#[test]
fn fake_runs_the_join_sequence_then_walks_and_heartbeats() {
    let (mut s, mut fakes) = setup(1, Pattern::Sweep);
    run(&mut s, &mut fakes, 30_000);
    let f = &fakes[0];
    assert_eq!(f.phase, Phase::Ready, "events {:?}", f.r.events);
    assert!(f.r.first_joiner);
    assert_eq!(f.r.spawn_x, Some(-60.0));
    assert_eq!(f.r.slot, Some(2));
    assert_eq!(f.r.puppets, vec![(3, 810)]);
    assert_eq!(f.c.partial_walks, 0);
    assert!(f.r.catchup_inferred.is_none());
    let l = &s.log[&2];
    assert!(l.raw_connect);
    // Order of the joiner's non-periodic messages, as a real first joiner sends them.
    let order: Vec<u8> = l.codes.iter().copied().filter(|c| !matches!(*c, 30 | 31 | 100)).collect();
    assert_eq!(order, vec![40, 70, 84, 42, 70, 62, 62, 46, 70]);
    assert_eq!(l.readies, vec![810]);
    // Heartbeats: about one per 1050 ms; every host heartbeat echoed.
    let hbs = l.codes.iter().filter(|c| **c == 30).count();
    assert!((25..=30).contains(&hbs), "heartbeats {hbs}");
    assert!(l.hb_acks.len() + 1 >= s.hb_sent.len() && l.hb_acks.iter().all(|a| s.hb_sent.contains(a)));
    assert!(f.c.hb_acked >= 20);
    // Movement: within spawn +- amp, steps every ~105 ms while walking, both directions.
    assert!(l.xs.len() > 50, "positions {}", l.xs.len());
    assert!(l.xs.iter().all(|(_, x)| (-65.1..=-54.9).contains(x)), "{:?}", &l.xs[..10]);
    assert!(l.xs.iter().any(|(_, x)| *x > -56.0) && l.xs.iter().any(|(_, x)| *x < -64.0));
    let gaps: Vec<u64> = l.xs.windows(2).map(|w| w[1].0 - w[0].0).filter(|g| *g < 500).collect();
    let avg = gaps.iter().sum::<u64>() as f64 / gaps.len() as f64;
    assert!((100.0..130.0).contains(&avg), "avg step gap {avg}");
}

#[test]
fn second_fake_uses_the_later_joiner_template_and_still_pattern_sends_no_walk() {
    let (mut s, mut fakes) = setup(2, Pattern::Still);
    run(&mut s, &mut fakes, 15_000);
    assert!(fakes.iter().all(|f| f.phase == Phase::Ready));
    assert!(fakes[0].r.first_joiner);
    assert!(!fakes[1].r.first_joiner);
    let l = &s.log[&3];
    let order: Vec<u8> = l.codes.iter().copied().filter(|c| !matches!(*c, 30 | 31 | 100)).collect();
    assert_eq!(order, vec![40, 70, 84, 42, 70, 46, 70]);
    // Still: only the one full-state position after ready.
    assert_eq!(l.xs.len(), 1);
}

#[test]
fn mods_option_parses_id_version_pairs() {
    let l = crate::parse_mods("multiplayer=0.2.0, counter=0.2.0").unwrap();
    assert_eq!(l.mods.iter().map(|m| (m.id.as_str(), m.version.as_str())).collect::<Vec<_>>(), [("counter", "0.2.0"), ("multiplayer", "0.2.0")]);
    assert!(crate::parse_mods("").unwrap().mods.is_empty());
    assert!(crate::parse_mods("counter").is_err());
}
