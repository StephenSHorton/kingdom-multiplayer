//! UDP backend bound to 127.0.0.1 only (multi-instance runs on one PC; a loopback-only
//! bind never triggers a Windows Firewall prompt). It implements its own
//! reliable-ordered channels: per-channel sequence spaces, selective acks, resend with
//! backoff, an ack-driven send window, and fragmentation up to [`limits::MAX_MESSAGE`].
//!
//! Wire format (little endian), every datagram:
//! `"KM" | ver u8 | type u8 | nonce u32 | body`. The nonce is chosen by the connecting
//! side and carried in every packet, so a restarted instance on the same port cannot
//! splice into an old stream.
//!
//! Optional send-loss emulation (`UdpConfig::send_loss`) exercises the resend path.

use crate::limits::{self, Reliability, SendError, CHANNEL_COUNT, MAX_MESSAGE, MAX_UNRELIABLE};
use crate::rng::Rng;
use crate::transport::{ConnId, DisconnectReason, Transport, TransportEvent};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};

const MAGIC: [u8; 2] = *b"KM";
const VERSION: u8 = 1;
const HDR: usize = 8;

const T_CONNECT: u8 = 1;
const T_ACCEPT: u8 = 2;
const T_DATA: u8 = 3;
const T_ACK: u8 = 4;
const T_UNREL: u8 = 5;
const T_CLOSE: u8 = 6;

/// Fragment payload size; a DATA datagram is HDR + 9 + FRAG bytes.
pub const FRAG: usize = 1150;
const DATA_HDR: usize = HDR + 1 + 4 + 2 + 2;
const MAX_FRAGS: usize = MAX_MESSAGE.div_ceil(FRAG);
const ACKS_PER_PACKET: usize = 200;
/// Receiver accepts sequence numbers at most this far ahead of the next expected one.
const RECV_SEQ_WINDOW: u32 = 4096;
/// Bound on buffered out-of-order fragment bytes per channel.
const RECV_BUF_CAP: usize = 2 * MAX_MESSAGE;

#[derive(Clone, Debug)]
pub struct UdpConfig {
    pub accept_incoming: bool,
    /// Probability of dropping any outgoing datagram (test-only emulation).
    pub send_loss: f32,
    pub seed: u64,
    pub connect_timeout_ms: u64,
    pub connect_retry_ms: u64,
    pub rto_ms: u64,
    pub max_rto_ms: u64,
    /// A reliable fragment unacked this long drops the connection (Timeout).
    pub stall_timeout_ms: u64,
    /// Max unacked fragments per channel per connection.
    pub window: usize,
}

impl Default for UdpConfig {
    fn default() -> Self {
        UdpConfig {
            accept_incoming: false,
            send_loss: 0.0,
            seed: 0,
            connect_timeout_ms: 5000,
            connect_retry_ms: 100,
            rto_ms: 40,
            max_rto_ms: 1000,
            stall_timeout_ms: 10_000,
            window: 64,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct UdpStats {
    pub datagrams_sent: u64,
    pub emulated_drops: u64,
    pub resends: u64,
}

struct Wire {
    sock: UdpSocket,
    rng: Rng,
    loss: f32,
    stats: UdpStats,
}

impl Wire {
    fn raw(&mut self, to: SocketAddr, pkt: &[u8]) {
        self.stats.datagrams_sent += 1;
        if self.rng.chance(self.loss) {
            self.stats.emulated_drops += 1;
            return;
        }
        let _ = self.sock.send_to(pkt, to);
    }
}

fn header(ty: u8, nonce: u32, cap: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(HDR + cap);
    v.extend_from_slice(&MAGIC);
    v.push(VERSION);
    v.push(ty);
    v.extend_from_slice(&nonce.to_le_bytes());
    v
}

struct Inflight {
    pkt: Vec<u8>,
    first_sent: u64,
    last_sent: u64,
    rto: u64,
}

#[derive(Default)]
struct SendChan {
    next_seq: u32,
    queue: VecDeque<(u32, Vec<u8>)>,
    inflight: BTreeMap<u32, Inflight>,
}

#[derive(Default)]
struct RecvChan {
    next: u32,
    buf: BTreeMap<u32, (u16, u16, Vec<u8>)>,
    buf_bytes: usize,
    asm: Vec<u8>,
    asm_next: u16,
    asm_count: u16,
}

struct Conn {
    addr: SocketAddr,
    nonce: u32,
    open: bool,
    client: bool,
    connect_deadline: u64,
    next_connect_try: u64,
    send: [SendChan; CHANNEL_COUNT as usize],
    recv: [RecvChan; CHANNEL_COUNT as usize],
    acks: Vec<(u8, u32)>,
}

impl Conn {
    fn new(addr: SocketAddr, nonce: u32, client: bool) -> Self {
        Conn {
            addr,
            nonce,
            open: !client,
            client,
            connect_deadline: 0,
            next_connect_try: 0,
            send: Default::default(),
            recv: Default::default(),
            acks: Vec::new(),
        }
    }

    fn flush(&mut self, wire: &mut Wire, now: u64, window: usize, rto: u64) {
        if !self.open {
            return;
        }
        for ch in self.send.iter_mut() {
            while ch.inflight.len() < window {
                let Some((seq, pkt)) = ch.queue.pop_front() else { break };
                wire.raw(self.addr, &pkt);
                ch.inflight.insert(seq, Inflight { pkt, first_sent: now, last_sent: now, rto });
            }
        }
    }

    fn flush_acks(&mut self, wire: &mut Wire) {
        for chunk in self.acks.chunks(ACKS_PER_PACKET) {
            let mut p = header(T_ACK, self.nonce, 2 + chunk.len() * 5);
            p.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
            for (ch, seq) in chunk {
                p.push(*ch);
                p.extend_from_slice(&seq.to_le_bytes());
            }
            wire.raw(self.addr, &p);
        }
        self.acks.clear();
    }

    /// Returns complete messages, or Err on a protocol violation.
    fn on_data(&mut self, ch: u8, seq: u32, idx: u16, cnt: u16, payload: &[u8], out: &mut Vec<Vec<u8>>) -> Result<(), ()> {
        let rc = &mut self.recv[ch as usize];
        let ahead = seq.wrapping_sub(rc.next);
        if ahead >= RECV_SEQ_WINDOW {
            // Behind (duplicate): ack again so the sender stops resending. Far ahead: drop.
            if ahead > u32::MAX / 2 {
                self.acks.push((ch, seq));
            }
            return Ok(());
        }
        if !rc.buf.contains_key(&seq) {
            if rc.buf_bytes + payload.len() > RECV_BUF_CAP {
                return Ok(()); // no ack: the sender resends later
            }
            rc.buf_bytes += payload.len();
            rc.buf.insert(seq, (idx, cnt, payload.to_vec()));
        }
        self.acks.push((ch, seq));
        while let Some((idx, cnt, data)) = rc.buf.remove(&rc.next) {
            rc.buf_bytes -= data.len();
            rc.next = rc.next.wrapping_add(1);
            if rc.asm_count == 0 {
                if idx != 0 || cnt == 0 || cnt as usize > MAX_FRAGS {
                    return Err(());
                }
                rc.asm_count = cnt;
                rc.asm_next = 0;
            } else if cnt != rc.asm_count || idx != rc.asm_next {
                return Err(());
            }
            if rc.asm.len() + data.len() > MAX_MESSAGE {
                return Err(());
            }
            rc.asm.extend_from_slice(&data);
            rc.asm_next += 1;
            if rc.asm_next == rc.asm_count {
                rc.asm_count = 0;
                out.push(std::mem::take(&mut rc.asm));
            }
        }
        Ok(())
    }
}

pub struct UdpTransport {
    wire: Wire,
    cfg: UdpConfig,
    now: u64,
    conns: HashMap<ConnId, Conn>,
    by_addr: HashMap<SocketAddr, ConnId>,
    next_conn: ConnId,
    events: Vec<TransportEvent>,
}

impl UdpTransport {
    /// Binds 127.0.0.1:`port` (0 = any free port). Never binds another interface.
    pub fn bind(port: u16, cfg: UdpConfig) -> io::Result<Self> {
        let sock = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))?;
        sock.set_nonblocking(true)?;
        #[cfg(windows)]
        sockopt::grow_buffers(&sock, 4 << 20);
        let rng = Rng::new(if cfg.seed != 0 { cfg.seed } else { Rng::from_entropy().next_u64() });
        Ok(UdpTransport {
            wire: Wire { sock, rng, loss: cfg.send_loss, stats: UdpStats::default() },
            cfg,
            now: 0,
            conns: HashMap::new(),
            by_addr: HashMap::new(),
            next_conn: 1,
            events: Vec::new(),
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.wire.sock.local_addr()
    }

    pub fn stats(&self) -> UdpStats {
        self.wire.stats
    }

    fn new_conn(&mut self, c: Conn) -> ConnId {
        let id = self.next_conn;
        self.next_conn += 1;
        self.by_addr.insert(c.addr, id);
        self.conns.insert(id, c);
        id
    }

    fn drop_conn(&mut self, id: ConnId, reason: Option<DisconnectReason>) {
        if let Some(c) = self.conns.remove(&id) {
            if self.by_addr.get(&c.addr) == Some(&id) {
                self.by_addr.remove(&c.addr);
            }
            if let Some(r) = reason {
                self.events.push(TransportEvent::Disconnected(id, r));
            }
        }
    }

    fn send_close(&mut self, addr: SocketAddr, nonce: u32) {
        let p = header(T_CLOSE, nonce, 0);
        for _ in 0..3 {
            self.wire.raw(addr, &p);
        }
    }

    fn handle(&mut self, pkt: &[u8], from: SocketAddr) {
        if !from.ip().is_loopback() || pkt.len() < HDR || pkt[0..2] != MAGIC || pkt[2] != VERSION {
            return;
        }
        let ty = pkt[3];
        let nonce = u32::from_le_bytes(pkt[4..8].try_into().unwrap());
        let body = &pkt[HDR..];
        let now = self.now;
        if ty == T_CONNECT {
            if !self.cfg.accept_incoming || nonce == 0 {
                return;
            }
            if let Some(&id) = self.by_addr.get(&from) {
                if self.conns[&id].nonce == nonce {
                    self.wire.raw(from, &header(T_ACCEPT, nonce, 0));
                    return;
                }
                // Same address, new nonce: the old instance is gone.
                self.drop_conn(id, Some(DisconnectReason::ClosedByPeer));
            }
            let id = self.new_conn(Conn::new(from, nonce, false));
            self.events.push(TransportEvent::Connected(id));
            self.wire.raw(from, &header(T_ACCEPT, nonce, 0));
            return;
        }
        let Some(&id) = self.by_addr.get(&from) else { return };
        let (window, rto) = (self.cfg.window, self.cfg.rto_ms);
        let c = self.conns.get_mut(&id).unwrap();
        if c.nonce != nonce {
            return;
        }
        if c.client && !c.open && matches!(ty, T_ACCEPT | T_DATA | T_UNREL | T_ACK) {
            c.open = true;
            self.events.push(TransportEvent::Connected(id));
            c.flush(&mut self.wire, now, window, rto);
        }
        match ty {
            T_DATA => {
                if body.len() < DATA_HDR - HDR {
                    return;
                }
                let ch = body[0];
                if ch >= CHANNEL_COUNT {
                    return;
                }
                let seq = u32::from_le_bytes(body[1..5].try_into().unwrap());
                let idx = u16::from_le_bytes(body[5..7].try_into().unwrap());
                let cnt = u16::from_le_bytes(body[7..9].try_into().unwrap());
                let mut msgs = Vec::new();
                let res = c.on_data(ch, seq, idx, cnt, &body[9..], &mut msgs);
                for data in msgs {
                    self.events.push(TransportEvent::Message { conn: id, channel: ch, reliability: Reliability::ReliableOrdered, data });
                }
                if res.is_err() {
                    let (addr, n) = (c.addr, c.nonce);
                    self.send_close(addr, n);
                    self.drop_conn(id, Some(DisconnectReason::ProtocolError));
                }
            }
            T_ACK => {
                if body.len() < 2 {
                    return;
                }
                let n = u16::from_le_bytes(body[0..2].try_into().unwrap()) as usize;
                let mut i = 2;
                for _ in 0..n {
                    if i + 5 > body.len() {
                        break;
                    }
                    let ch = body[i];
                    let seq = u32::from_le_bytes(body[i + 1..i + 5].try_into().unwrap());
                    i += 5;
                    if ch < CHANNEL_COUNT {
                        c.send[ch as usize].inflight.remove(&seq);
                    }
                }
                c.flush(&mut self.wire, now, window, rto);
            }
            T_UNREL => {
                if body.is_empty() || body[0] >= CHANNEL_COUNT || body.len() - 1 > MAX_UNRELIABLE {
                    return;
                }
                self.events.push(TransportEvent::Message {
                    conn: id,
                    channel: body[0],
                    reliability: Reliability::Unreliable,
                    data: body[1..].to_vec(),
                });
            }
            T_CLOSE => self.drop_conn(id, Some(DisconnectReason::ClosedByPeer)),
            _ => {}
        }
    }
}

impl Transport for UdpTransport {
    type Addr = SocketAddr;

    fn connect(&mut self, addr: SocketAddr, now_ms: u64) -> Result<ConnId, SendError> {
        if !addr.ip().is_loopback() {
            return Err(SendError::Backend("udp backend is loopback-only".into()));
        }
        self.now = self.now.max(now_ms);
        if let Some(&old) = self.by_addr.get(&addr) {
            self.drop_conn(old, None);
        }
        let mut nonce = 0;
        while nonce == 0 {
            nonce = self.wire.rng.next_u64() as u32;
        }
        let mut c = Conn::new(addr, nonce, true);
        c.connect_deadline = self.now + self.cfg.connect_timeout_ms;
        c.next_connect_try = self.now + self.cfg.connect_retry_ms;
        self.wire.raw(addr, &header(T_CONNECT, nonce, 0));
        Ok(self.new_conn(c))
    }

    fn send(&mut self, conn: ConnId, channel: u8, reliability: Reliability, data: &[u8]) -> Result<(), SendError> {
        limits::check(channel, reliability, data.len())?;
        let (now, window, rto) = (self.now, self.cfg.window, self.cfg.rto_ms);
        let c = self.conns.get_mut(&conn).ok_or(SendError::UnknownConn)?;
        match reliability {
            Reliability::Unreliable => {
                if c.open {
                    let mut p = header(T_UNREL, c.nonce, 1 + data.len());
                    p.push(channel);
                    p.extend_from_slice(data);
                    self.wire.raw(c.addr, &p);
                }
            }
            Reliability::ReliableOrdered => {
                let sc = &mut c.send[channel as usize];
                let chunks: Vec<&[u8]> = if data.is_empty() { vec![&[][..]] } else { data.chunks(FRAG).collect() };
                let cnt = chunks.len() as u16;
                for (i, chunk) in chunks.into_iter().enumerate() {
                    let seq = sc.next_seq;
                    sc.next_seq = sc.next_seq.wrapping_add(1);
                    let mut p = header(T_DATA, c.nonce, 9 + chunk.len());
                    p.push(channel);
                    p.extend_from_slice(&seq.to_le_bytes());
                    p.extend_from_slice(&(i as u16).to_le_bytes());
                    p.extend_from_slice(&cnt.to_le_bytes());
                    p.extend_from_slice(chunk);
                    sc.queue.push_back((seq, p));
                }
                c.flush(&mut self.wire, now, window, rto);
            }
        }
        Ok(())
    }

    fn disconnect(&mut self, conn: ConnId) {
        if let Some(c) = self.conns.get(&conn) {
            let (a, n) = (c.addr, c.nonce);
            self.send_close(a, n);
            self.drop_conn(conn, None);
        }
    }

    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>) {
        self.now = self.now.max(now_ms);
        let now = self.now;
        let mut buf = [0u8; 2048];
        loop {
            match self.wire.sock.recv_from(&mut buf) {
                Ok((n, from)) => {
                    let pkt = buf[..n].to_vec();
                    self.handle(&pkt, from);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                // Windows reports ICMP port-unreachable from an earlier send this way.
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
                Err(_) => break,
            }
        }
        let (window, rto0, max_rto, stall) = (self.cfg.window, self.cfg.rto_ms, self.cfg.max_rto_ms, self.cfg.stall_timeout_ms);
        let retry = self.cfg.connect_retry_ms;
        let mut dead = Vec::new();
        for (&id, c) in self.conns.iter_mut() {
            if c.client && !c.open {
                if now >= c.connect_deadline {
                    dead.push((id, DisconnectReason::ConnectFailed));
                } else if now >= c.next_connect_try {
                    c.next_connect_try = now + retry;
                    self.wire.raw(c.addr, &header(T_CONNECT, c.nonce, 0));
                }
                continue;
            }
            let mut timed_out = false;
            for ch in c.send.iter_mut() {
                for f in ch.inflight.values_mut() {
                    if now.saturating_sub(f.first_sent) > stall {
                        timed_out = true;
                    } else if now.saturating_sub(f.last_sent) >= f.rto {
                        f.last_sent = now;
                        f.rto = (f.rto * 2).min(max_rto);
                        self.wire.stats.resends += 1;
                        self.wire.raw(c.addr, &f.pkt);
                    }
                }
            }
            if timed_out {
                dead.push((id, DisconnectReason::Timeout));
                continue;
            }
            c.flush(&mut self.wire, now, window, rto0);
            c.flush_acks(&mut self.wire);
        }
        for (id, r) in dead {
            if r == DisconnectReason::Timeout {
                let c = &self.conns[&id];
                let (a, n) = (c.addr, c.nonce);
                self.send_close(a, n);
            }
            self.drop_conn(id, Some(r));
        }
        out.append(&mut self.events);
    }
}

#[cfg(windows)]
mod sockopt {
    use std::os::windows::io::AsRawSocket;
    #[link(name = "ws2_32")]
    extern "system" {
        fn setsockopt(s: usize, level: i32, optname: i32, optval: *const u8, optlen: i32) -> i32;
    }
    const SOL_SOCKET: i32 = 0xffff;
    const SO_SNDBUF: i32 = 0x1001;
    const SO_RCVBUF: i32 = 0x1002;

    /// Bigger socket buffers so a window of fragments from several peers fits. Best effort.
    pub fn grow_buffers(sock: &std::net::UdpSocket, bytes: i32) {
        let s = sock.as_raw_socket() as usize;
        let p = &bytes as *const i32 as *const u8;
        // SAFETY: valid socket handle owned by `sock`, valid 4-byte option value.
        unsafe {
            setsockopt(s, SOL_SOCKET, SO_RCVBUF, p, 4);
            setsockopt(s, SOL_SOCKET, SO_SNDBUF, p, 4);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reassembly_rejects_bad_fragment_stream() {
        let addr: SocketAddr = "127.0.0.1:1".parse().unwrap();
        let mut c = Conn::new(addr, 1, false);
        let mut out = Vec::new();
        // Out-of-order arrival is fine.
        assert!(c.on_data(1, 1, 1, 2, b"b", &mut out).is_ok());
        assert!(out.is_empty());
        assert!(c.on_data(1, 0, 0, 2, b"a", &mut out).is_ok());
        assert_eq!(out, vec![b"ab".to_vec()]);
        // Duplicate is acked again but not redelivered.
        out.clear();
        assert!(c.on_data(1, 0, 0, 2, b"a", &mut out).is_ok());
        assert!(out.is_empty());
        // A stream that starts mid-message is a protocol error.
        assert!(c.on_data(1, 2, 1, 2, b"x", &mut out).is_err());
    }

    #[test]
    fn far_ahead_sequence_is_dropped_unacked() {
        let addr: SocketAddr = "127.0.0.1:1".parse().unwrap();
        let mut c = Conn::new(addr, 1, false);
        let mut out = Vec::new();
        c.on_data(0, RECV_SEQ_WINDOW + 5, 0, 1, b"z", &mut out).unwrap();
        assert!(c.acks.is_empty());
        assert!(c.recv[0].buf.is_empty());
    }

    #[test]
    fn refuses_non_loopback() {
        let mut t = UdpTransport::bind(0, UdpConfig::default()).unwrap();
        assert!(t.local_addr().unwrap().ip().is_loopback());
        assert!(t.connect("10.0.0.1:5000".parse().unwrap(), 0).is_err());
    }
}
