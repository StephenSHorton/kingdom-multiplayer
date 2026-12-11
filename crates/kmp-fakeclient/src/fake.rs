//! One fake joining client: kmp-net session + the game's joiner sequence, heartbeats and a
//! moving monarch. Generic over the transport so tests run it on the loopback hub.

use crate::proto::{self, code};
use kmp_net::{kind, ClientEvent, ClientSession, ClientState, Transport, HOST_PEER};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// Heartbeats only, the monarch never moves.
    Still,
    /// Walk to one end, stop, pause, walk back (like a player walking about).
    Sweep,
    /// Walk back and forth without pausing (worst case sustained position traffic).
    Pace,
    /// Short walks to random points within the range.
    Wander,
}

impl Pattern {
    pub fn parse(s: &str) -> Option<Pattern> {
        Some(match s {
            "still" => Pattern::Still,
            "sweep" => Pattern::Sweep,
            "pace" => Pattern::Pace,
            "wander" => Pattern::Wander,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Pattern::Still => "still",
            Pattern::Sweep => "sweep",
            Pattern::Pace => "pace",
            Pattern::Wander => "wander",
        }
    }
}

#[derive(Clone, Debug)]
pub struct FakeCfg {
    pub pattern: Pattern,
    /// Half width of the walking range around the spawn x (world units).
    pub amp: f32,
    /// Walk speed (world units/s; a real monarch walked about 2.9).
    pub speed: f32,
    /// Pause at each end (Sweep) in ms.
    pub pause_ms: u64,
    /// Position message interval while walking (real client: ~105 ms).
    pub step_ms: u64,
    /// Heartbeat interval (real client: ~1050 ms).
    pub hb_ms: u64,
    /// Batch flush interval (one packet per "frame").
    pub frame_ms: u64,
    /// Delay between ready and the first walk.
    pub move_delay_ms: u64,
    /// Spawn x if the host never sends one.
    pub default_x: f32,
    /// Send the skin select pair when we are the first joiner (as a real first joiner does).
    pub skin: bool,
    /// Game protocol version in the handshake (a modded host expects the modded value).
    pub game_proto: i32,
    /// Send client-ready anyway if no catch-up-complete was seen this long after the request.
    pub catchup_timeout_ms: u64,
    pub seed: u64,
}

impl Default for FakeCfg {
    fn default() -> Self {
        FakeCfg {
            pattern: Pattern::Sweep,
            amp: 5.0,
            speed: 2.9,
            pause_ms: 2000,
            step_ms: 105,
            hb_ms: 1050,
            frame_ms: 16,
            move_delay_ms: 1000,
            default_x: -79.0,
            skin: true,
            game_proto: proto::HANDSHAKE_PROTOCOL,
            catchup_timeout_ms: 90_000,
            seed: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    /// kmp-net handshake (HELLO/WELCOME).
    Kmp,
    /// Sent the raw connect byte; waiting for the host's STEAM_CONNECT (queued peers wait here).
    AwaitConnect,
    AwaitHandshakeAck,
    AwaitWorldSync,
    AwaitCatchup,
    Ready,
    Failed,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Kmp => "kmp",
            Phase::AwaitConnect => "await_connect",
            Phase::AwaitHandshakeAck => "await_handshake_ack",
            Phase::AwaitWorldSync => "await_world_sync",
            Phase::AwaitCatchup => "await_catchup",
            Phase::Ready => "ready",
            Phase::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Counters {
    pub pkts_out: u64,
    pub bytes_out: u64,
    pub msgs_out: u64,
    pub pkts_in: u64,
    pub bytes_in: u64,
    pub msgs_in: u64,
    pub ctrl_in: u64,
    pub hb_sent: u64,
    pub hb_acked: u64,
    pub hb_recv: u64,
    pub pos_sent: u64,
    /// Code-100 messages for objects in the P3+ puppet blocks (relayed monarch traffic).
    pub relayed_in: u64,
    pub crpc_in: u64,
    pub partial_walks: u64,
    pub send_errors: u64,
}

impl Counters {
    pub fn minus(&self, o: &Counters) -> Counters {
        Counters {
            pkts_out: self.pkts_out - o.pkts_out,
            bytes_out: self.bytes_out - o.bytes_out,
            msgs_out: self.msgs_out - o.msgs_out,
            pkts_in: self.pkts_in - o.pkts_in,
            bytes_in: self.bytes_in - o.bytes_in,
            msgs_in: self.msgs_in - o.msgs_in,
            ctrl_in: self.ctrl_in - o.ctrl_in,
            hb_sent: self.hb_sent - o.hb_sent,
            hb_acked: self.hb_acked - o.hb_acked,
            hb_recv: self.hb_recv - o.hb_recv,
            pos_sent: self.pos_sent - o.pos_sent,
            relayed_in: self.relayed_in - o.relayed_in,
            crpc_in: self.crpc_in - o.crpc_in,
            partial_walks: self.partial_walks - o.partial_walks,
            send_errors: self.send_errors - o.send_errors,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub phase_times: Vec<(Phase, u64)>,
    pub peer: u16,
    pub slot: Option<u8>,
    pub first_joiner: bool,
    pub fail: Option<String>,
    pub world_sync_bytes: u64,
    pub world_sync_chunks: u32,
    pub catchup_inferred: Option<&'static str>,
    pub spawn_x: Option<f32>,
    pub x: f32,
    pub kmp_rtt_ms: Option<u64>,
    pub hb_rtt_ms: Vec<u64>,
    pub puppets: Vec<(u8, i16)>,
    pub codes_in: BTreeMap<u8, u64>,
    pub partial_by_code: BTreeMap<u8, u64>,
    pub relayed_by_id: BTreeMap<i16, u64>,
    pub events: Vec<String>,
}

pub struct Fake<T: Transport> {
    pub sess: ClientSession<T>,
    pub cfg: FakeCfg,
    pub phase: Phase,
    pub c: Counters,
    pub r: Report,
    t0: u64,
    now: u64,
    clock_base: u32,
    batch: Vec<Vec<u8>>,
    last_flush: u64,
    last_hb: u64,
    phase_at: u64,
    ready_at: Option<u64>,
    pub ready_counters: Option<Counters>,
    // movement
    x: f32,
    spawn: Option<f32>,
    target: Option<f32>,
    dir_right: bool,
    last_step: u64,
    pause_until: u64,
    sent_full: bool,
    rng: u64,
}

impl<T: Transport> Fake<T> {
    pub fn new(sess: ClientSession<T>, cfg: FakeCfg, now: u64) -> Self {
        let rng = cfg.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let x = cfg.default_x;
        Fake {
            sess,
            phase: Phase::Kmp,
            c: Counters::default(),
            r: Report { phase_times: vec![(Phase::Kmp, 0)], x, ..Default::default() },
            t0: now,
            now,
            clock_base: (rng >> 40) as u32 & 0x00FF_FFFF,
            batch: Vec::new(),
            last_flush: now,
            last_hb: now,
            phase_at: now,
            ready_at: None,
            ready_counters: None,
            x,
            spawn: None,
            target: None,
            dir_right: true,
            last_step: now,
            pause_until: 0,
            sent_full: false,
            rng,
            cfg,
        }
    }

    fn clock(&self) -> u32 {
        self.clock_base.wrapping_add((self.now - self.t0) as u32)
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 11) as f32 / (1u64 << 53) as f32
    }

    fn set_phase(&mut self, p: Phase) {
        if self.phase == p {
            return;
        }
        self.phase = p;
        self.phase_at = self.now;
        self.r.phase_times.push((p, self.now - self.t0));
        if p == Phase::Ready {
            self.ready_at = Some(self.now);
            self.ready_counters = Some(self.c.clone());
        }
    }

    fn event(&mut self, s: String) {
        if self.r.events.len() < 200 {
            self.r.events.push(format!("{} {s}", self.now - self.t0));
        }
    }

    fn fail(&mut self, why: String) {
        if self.phase != Phase::Failed {
            self.event(format!("FAILED: {why}"));
            self.r.fail = Some(why);
            self.set_phase(Phase::Failed);
        }
    }

    fn send_raw(&mut self, payload: &[u8]) {
        match self.sess.send(kind::GAME, payload) {
            Ok(()) => {}
            Err(e) => {
                self.c.send_errors += 1;
                self.event(format!("send failed: {e:?}"));
            }
        }
    }

    fn push(&mut self, m: Vec<u8>) {
        self.batch.push(m);
    }

    fn flush(&mut self) {
        if self.batch.is_empty() {
            return;
        }
        let msgs = std::mem::take(&mut self.batch);
        let pkt = proto::packet(&msgs);
        self.c.pkts_out += 1;
        self.c.msgs_out += msgs.len() as u64;
        self.c.bytes_out += pkt.len() as u64;
        self.send_raw(&proto::frame(0, &pkt));
    }

    /// One step: tick the session, react, move, flush. Returns false once the fake is finished.
    pub fn tick(&mut self, now: u64) -> bool {
        self.now = now.max(self.now);
        let evs = self.sess.tick(self.now);
        for e in evs {
            self.on_event(e);
        }
        if self.sess.state() == ClientState::Closed && self.phase != Phase::Failed {
            self.fail("kmp session closed".into());
        }
        if self.phase == Phase::Failed {
            return false;
        }
        let joined = self.sess.state() == ClientState::Joined;
        if joined && self.phase >= Phase::AwaitHandshakeAck && self.now - self.last_hb >= self.cfg.hb_ms {
            self.last_hb = self.now;
            let t = self.clock();
            self.push(proto::heartbeat(t));
            self.c.hb_sent += 1;
        }
        if self.phase == Phase::AwaitCatchup && self.now - self.phase_at > self.cfg.catchup_timeout_ms {
            self.r.catchup_inferred = Some("timeout");
            self.on_caught_up();
        }
        if self.phase == Phase::Ready {
            self.step_movement();
        }
        if joined && self.now - self.last_flush >= self.cfg.frame_ms {
            self.last_flush = self.now;
            self.flush();
        }
        self.r.kmp_rtt_ms = self.sess.rtt_ms();
        self.r.x = self.x;
        true
    }

    /// Ends the session (sends nothing game-level: a vanilla client just goes away).
    pub fn close(&mut self) {
        self.flush();
        self.sess.close();
    }

    fn on_event(&mut self, e: ClientEvent) {
        match e {
            ClientEvent::Welcomed { peer, peers, max_peers, .. } => {
                self.r.peer = peer;
                self.r.first_joiner = peers.iter().all(|p| p.peer == HOST_PEER);
                self.event(format!("welcomed as peer {peer} (max {max_peers}, {} in session)", peers.len()));
                // The joiner's first game packet: the bare connect byte, no count prefix.
                self.c.pkts_out += 1;
                self.c.bytes_out += 1;
                self.send_raw(&proto::frame(0, &[proto::RAW_CONNECT]));
                self.set_phase(Phase::AwaitConnect);
            }
            ClientEvent::Rejected(r) => self.fail(format!("rejected: {:?} {}", r.reason, r.detail)),
            ClientEvent::Disconnected(r) => self.fail(format!("disconnected: {r:?}")),
            ClientEvent::Violation(v) => self.event(format!("violation: {v:?}")),
            ClientEvent::PeerJoined(p) => self.event(format!("peer joined: {} {}", p.peer, p.name)),
            ClientEvent::PeerLeft(p) => self.event(format!("peer left: {p}")),
            ClientEvent::Message { kind: k, payload, .. } if k == kind::GAME && !payload.is_empty() => {
                if payload[0] == proto::CTRL_CH {
                    self.on_ctrl(&payload[1..]);
                } else {
                    self.on_packet(&payload[1..]);
                }
            }
            ClientEvent::Message { kind: k, .. } => self.event(format!("unexpected kmp kind {k}")),
        }
    }

    fn on_ctrl(&mut self, b: &[u8]) {
        self.c.ctrl_in += 1;
        match b.first() {
            Some(&proto::OP_HELLO) if b.len() >= 2 => {
                self.r.slot = Some(b[1]);
                self.event(format!("host: my slot is {}", b[1]));
            }
            Some(&proto::OP_PUPPET) if b.len() >= 8 => {
                let id = i16::from_le_bytes([b[2], b[3]]);
                self.r.puppets.push((b[1], id));
                self.event(format!("host: puppet slot {} id {id}", b[1]));
                let ready = proto::ctrl_ready(id);
                self.send_raw(&ready);
            }
            other => self.event(format!("unknown control op {other:?}")),
        }
    }

    fn on_packet(&mut self, data: &[u8]) {
        self.c.pkts_in += 1;
        self.c.bytes_in += data.len() as u64;
        let w = proto::walk(data);
        if let Some(code) = w.stopped_at {
            self.c.partial_walks += 1;
            *self.r.partial_by_code.entry(code).or_default() += 1;
        }
        for &(o, n) in &w.msgs {
            self.on_msg(&data[o..o + n]);
        }
        // A catch-up-complete hidden behind an unknown message: the host's post-catch-up
        // messages (reroll, dates, reign info) only come after it.
        if self.phase == Phase::AwaitCatchup && w.stopped_at.is_some() {
            if let Some(&c) = data.get(2) {
                if matches!(c, code::ALLOW_REROLL | code::DATE | code::ISLAND_DATE | code::REIGN_INFO | code::RANK_UP) {
                    self.r.catchup_inferred = Some("post-catchup message");
                    self.on_caught_up();
                }
            }
        }
    }

    fn on_msg(&mut self, m: &[u8]) {
        self.c.msgs_in += 1;
        let c = m[0];
        *self.r.codes_in.entry(c).or_default() += 1;
        match c {
            code::STEAM_CONNECT if self.phase == Phase::AwaitConnect => {
                self.push(proto::handshake_with(self.cfg.game_proto));
                let t = self.clock();
                self.push(proto::heartbeat(t));
                self.c.hb_sent += 1;
                self.last_hb = self.now;
                self.set_phase(Phase::AwaitHandshakeAck);
                self.flush();
            }
            code::HANDSHAKE_ACK if self.phase == Phase::AwaitHandshakeAck => {
                let body: &[u8] = if self.r.first_joiner { &proto::JOIN_INFO_FIRST } else { &[] };
                self.push(proto::static_rpc(proto::SRPC_JOIN_INFO, body));
                self.flush();
                self.push(proto::single(code::WORLD_SYNC_REQUEST));
                self.set_phase(Phase::AwaitWorldSync);
                self.flush();
            }
            code::WORLD_SYNC => {
                self.r.world_sync_bytes += m.len() as u64;
                self.r.world_sync_chunks += 1;
                if let Some(ch) = proto::world_sync_chunk(m) {
                    let done = ch.offset as u64 + ch.chunk as u64 >= ch.total as u64;
                    if ch.chunk as usize + 19 != m.len() || ch.offset != 0 {
                        self.event(format!("world sync chunk total {} offset {} chunk {} (multi-chunk: unverified layout)", ch.total, ch.offset, ch.chunk));
                    }
                    if done && self.phase == Phase::AwaitWorldSync {
                        self.push(proto::single(code::CATCHUP_REQUEST));
                        self.set_phase(Phase::AwaitCatchup);
                        self.flush();
                    }
                }
            }
            code::CATCHUP_COMPLETE if self.phase == Phase::AwaitCatchup => self.on_caught_up(),
            code::HEARTBEAT => {
                self.c.hb_recv += 1;
                if let Some(t) = proto::rd_u32(m, 1) {
                    self.push(proto::heartbeat_ack(t));
                }
            }
            code::HEARTBEAT_ACK => {
                if let Some(t) = proto::rd_u32(m, 1) {
                    self.c.hb_acked += 1;
                    let rtt = self.clock().wrapping_sub(t) as u64;
                    if rtt < 600_000 && self.r.hb_rtt_ms.len() < 100_000 {
                        self.r.hb_rtt_ms.push(rtt);
                    }
                }
            }
            code::STATIC_RPC => {
                if proto::rd_u16(m, 1) == Some(proto::SRPC_SPAWN_P2) {
                    if let Some(x) = proto::rd_f32(m, 5).filter(|x| x.is_finite() && x.abs() < 790.0) {
                        self.r.spawn_x = Some(x);
                        if self.phase < Phase::Ready {
                            self.x = x;
                        }
                        self.event(format!("spawn x {x:.2}"));
                    }
                }
            }
            code::DYNAMIC_CRPC => {
                self.c.crpc_in += 1;
                if let Some(id) = proto::rd_i16(m, 1) {
                    if (800..900).contains(&id) {
                        self.c.relayed_in += 1;
                        *self.r.relayed_by_id.entry(id).or_default() += 1;
                    }
                }
            }
            _ => {}
        }
    }

    fn on_caught_up(&mut self) {
        if self.phase != Phase::AwaitCatchup {
            return;
        }
        self.push(proto::static_rpc(proto::SRPC_AFTER_CATCHUP, &[0; 4]));
        if self.r.first_joiner && self.cfg.skin {
            self.flush();
            self.push(proto::select_skin(false));
            self.flush();
            self.push(proto::select_skin(true));
            self.flush();
        }
        self.push(proto::single(code::CLIENT_READY));
        self.flush();
        self.push(proto::static_rpc(proto::SRPC_AFTER_READY, &[0; 4]));
        self.set_phase(Phase::Ready);
        self.flush();
    }

    fn step_movement(&mut self) {
        let Some(ready) = self.ready_at else { return };
        if !self.sent_full && self.now - ready >= 100 {
            self.sent_full = true;
            self.spawn = Some(self.x);
            self.push(proto::position(Some(self.x), Some(0x1b), Some(0)));
            self.c.pos_sent += 1;
        }
        if self.cfg.pattern == Pattern::Still || self.now - ready < self.cfg.move_delay_ms || self.now < self.pause_until {
            return;
        }
        let spawn = self.spawn.unwrap_or(self.x);
        if self.target.is_none() {
            let t = match self.cfg.pattern {
                Pattern::Wander => spawn + (self.rand() * 2.0 - 1.0) * self.cfg.amp,
                _ => {
                    if self.dir_right {
                        spawn + self.cfg.amp
                    } else {
                        spawn - self.cfg.amp
                    }
                }
            };
            self.target = Some(t);
            self.dir_right = t >= self.x;
            self.last_step = self.now;
        }
        if self.now - self.last_step < self.cfg.step_ms {
            return;
        }
        let dt = (self.now - self.last_step) as f32 / 1000.0;
        self.last_step = self.now;
        let t = self.target.unwrap_or(self.x);
        let d = self.cfg.speed * dt;
        if (t - self.x).abs() <= d {
            self.x = t;
            let facing = if self.dir_right { 0 } else { 1 };
            self.push(proto::position(Some(self.x), None, Some(facing)));
            self.c.pos_sent += 1;
            self.target = None;
            self.dir_right = !self.dir_right;
            let pause = match self.cfg.pattern {
                Pattern::Pace => 0,
                Pattern::Wander => (300.0 + self.rand() * 1500.0) as u64,
                _ => self.cfg.pause_ms,
            };
            self.pause_until = self.now + pause;
        } else {
            self.x += if t > self.x { d } else { -d };
            self.push(proto::position(Some(self.x), None, None));
            self.c.pos_sent += 1;
        }
    }
}
