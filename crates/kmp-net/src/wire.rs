//! Session envelope and handshake codecs. See docs/PROTOCOL.md.
//!
//! Envelope (16 bytes, little endian), then payload:
//! `ver u8 | kind u8 | origin u16 | session u64 | seq u32 | payload...`

use crate::limits::MAX_MESSAGE;

pub const ENVELOPE_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 16;
/// Room kept free in every session message for the forward header (mux.rs `FWD_HEADER`), so a
/// message a forwarded copy sends or receives fits the transport limits exactly like a direct
/// peer's (docs/design/TWO-COPIES-PER-PC.md).
pub const FWD_RESERVE: usize = 4;
pub const MAX_PAYLOAD: usize = MAX_MESSAGE - HEADER_LEN - FWD_RESERVE;
/// Largest payload of an unreliable session message (one datagram with the forward header).
pub const MAX_UNRELIABLE_PAYLOAD: usize = crate::limits::MAX_UNRELIABLE - HEADER_LEN - FWD_RESERVE;

/// Our session protocol version (the handshake's `proto`). Bump on any wire change.
/// 2: forward frames (mux.rs) for a second game copy per PC.
pub const PROTO: u16 = 2;

/// The game's `NetworkBigBoss.NetworkProtocolVersion` on build 27314101 (vanilla handshake).
pub const VANILLA_GAME_PROTO: i32 = 9;

/// The game protocol version a modded game uses in the game's own handshake (kmp-loader sets
/// it; kmp-fakeclient sends it): `'K' 'M' <our PROTO> <vanilla>`, so a vanilla game and a modded
/// one refuse each other.
pub const fn modded_game_proto(vanilla: i32) -> i32 {
    0x4B4D_0000 | ((PROTO as i32 & 0xFF) << 8) | (vanilla & 0xFF)
}

pub type PeerId = u16;
/// The host is always peer 1. 0 means "unset" (clients must send origin 0).
pub const HOST_PEER: PeerId = 1;

pub mod kind {
    pub const HELLO: u8 = 1;
    pub const WELCOME: u8 = 2;
    pub const REJECT: u8 = 3;
    pub const PING: u8 = 4;
    pub const PONG: u8 = 5;
    pub const PEER_JOINED: u8 = 6;
    pub const PEER_LEFT: u8 = 7;
    /// First application kind. Kinds below this are session-internal.
    pub const APP_FIRST: u8 = 32;
    /// The game's replication stream (reliable, GAME channel).
    pub const GAME: u8 = 32;
    /// Bulk transfer chunks, e.g. world sync (reliable, BULK channel).
    pub const BULK: u8 = 33;
    /// Unreliable state, e.g. monarch positions (STATE channel).
    pub const STATE: u8 = 34;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope<'a> {
    pub kind: u8,
    pub origin: PeerId,
    pub session: u64,
    pub seq: u32,
    pub payload: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Short,
    Version(u8),
    TooLarge,
    Malformed,
}

pub fn encode(kind: u8, origin: PeerId, session: u64, seq: u32, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(HEADER_LEN + payload.len());
    v.push(ENVELOPE_VERSION);
    v.push(kind);
    v.extend_from_slice(&origin.to_le_bytes());
    v.extend_from_slice(&session.to_le_bytes());
    v.extend_from_slice(&seq.to_le_bytes());
    v.extend_from_slice(payload);
    v
}

pub fn decode(b: &[u8]) -> Result<Envelope<'_>, DecodeError> {
    if b.len() < HEADER_LEN {
        return Err(DecodeError::Short);
    }
    if b[0] != ENVELOPE_VERSION {
        return Err(DecodeError::Version(b[0]));
    }
    if b.len() > MAX_MESSAGE {
        return Err(DecodeError::TooLarge);
    }
    Ok(Envelope {
        kind: b[1],
        origin: u16::from_le_bytes([b[2], b[3]]),
        session: u64::from_le_bytes(b[4..12].try_into().unwrap()),
        seq: u32::from_le_bytes(b[12..16].try_into().unwrap()),
        payload: &b[HEADER_LEN..],
    })
}

// ---- small reader/writer -------------------------------------------------------

struct R<'a>(&'a [u8]);
impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        if self.0.len() < n {
            return Err(DecodeError::Malformed);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn str(&mut self) -> Result<String, DecodeError> {
        let n = self.u8()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| DecodeError::Malformed)
    }
    fn end(&self) -> Result<(), DecodeError> {
        if self.0.is_empty() { Ok(()) } else { Err(DecodeError::Malformed) }
    }
}

fn put_str(v: &mut Vec<u8>, s: &str) {
    // Truncate at a char boundary to 255 bytes.
    let mut end = s.len().min(255);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    v.push(end as u8);
    v.extend_from_slice(&s.as_bytes()[..end]);
}

// ---- handshake -------------------------------------------------------------------

/// Largest HELLO payload the host accepts before the peer is admitted.
pub const MAX_HELLO: usize = 2 + 32 + 1 + 255 + 1 + 255;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hello {
    pub proto: u16,
    /// sha256 of the game build (GameAssembly.dll + global-metadata.dat, see TARGET.md).
    pub game_build_hash: [u8; 32],
    pub mod_version: String,
    /// Display name (informational; never used for identity).
    pub name: String,
}

impl Hello {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&self.proto.to_le_bytes());
        v.extend_from_slice(&self.game_build_hash);
        put_str(&mut v, &self.mod_version);
        put_str(&mut v, &self.name);
        v
    }
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = R(b);
        let proto = r.u16()?;
        let game_build_hash = r.take(32)?.try_into().unwrap();
        let mod_version = r.str()?;
        let name = r.str()?;
        r.end()?;
        Ok(Hello { proto, game_build_hash, mod_version, name })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerEntry {
    pub peer: PeerId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Welcome {
    pub peer: PeerId,
    pub session: u64,
    pub max_peers: u16,
    /// Everyone already in the session, host included.
    pub peers: Vec<PeerEntry>,
}

impl Welcome {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&self.peer.to_le_bytes());
        v.extend_from_slice(&self.session.to_le_bytes());
        v.extend_from_slice(&self.max_peers.to_le_bytes());
        v.extend_from_slice(&(self.peers.len() as u16).to_le_bytes());
        for p in &self.peers {
            v.extend_from_slice(&p.peer.to_le_bytes());
            put_str(&mut v, &p.name);
        }
        v
    }
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = R(b);
        let peer = r.u16()?;
        let session = r.u64()?;
        let max_peers = r.u16()?;
        let n = r.u16()?;
        let mut peers = Vec::with_capacity(n.min(256) as usize);
        for _ in 0..n {
            let peer = r.u16()?;
            let name = r.str()?;
            peers.push(PeerEntry { peer, name });
        }
        r.end()?;
        Ok(Welcome { peer, session, max_peers, peers })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum RejectReason {
    Protocol = 1,
    GameBuild = 2,
    ModVersion = 3,
    Full = 4,
    NotAccepting = 5,
    Malformed = 6,
    Kicked = 7,
    Misbehaving = 8,
    HandshakeTimeout = 9,
    Unknown = 255,
}

impl RejectReason {
    pub fn from_u8(v: u8) -> Self {
        use RejectReason::*;
        match v {
            1 => Protocol,
            2 => GameBuild,
            3 => ModVersion,
            4 => Full,
            5 => NotAccepting,
            6 => Malformed,
            7 => Kicked,
            8 => Misbehaving,
            9 => HandshakeTimeout,
            _ => Unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reject {
    pub reason: RejectReason,
    pub detail: String,
}

impl Reject {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = vec![self.reason as u8];
        put_str(&mut v, &self.detail);
        v
    }
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = R(b);
        let reason = RejectReason::from_u8(r.u8()?);
        let detail = r.str()?;
        r.end()?;
        Ok(Reject { reason, detail })
    }
}

/// PEER_JOINED payload: `peer u16 | name str`. PEER_LEFT payload: `peer u16`.
pub fn encode_peer_joined(p: &PeerEntry) -> Vec<u8> {
    let mut v = p.peer.to_le_bytes().to_vec();
    put_str(&mut v, &p.name);
    v
}
pub fn decode_peer_joined(b: &[u8]) -> Result<PeerEntry, DecodeError> {
    let mut r = R(b);
    let peer = r.u16()?;
    let name = r.str()?;
    r.end()?;
    Ok(PeerEntry { peer, name })
}
pub fn decode_u16(b: &[u8]) -> Result<u16, DecodeError> {
    let mut r = R(b);
    let v = r.u16()?;
    r.end()?;
    Ok(v)
}
pub fn decode_u64(b: &[u8]) -> Result<u64, DecodeError> {
    let mut r = R(b);
    let v = r.u64()?;
    r.end()?;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_roundtrip() {
        let b = encode(kind::GAME, 7, 0xDEAD_BEEF_0102, 42, b"hi");
        assert_eq!(b.len(), HEADER_LEN + 2);
        let e = decode(&b).unwrap();
        assert_eq!(e, Envelope { kind: kind::GAME, origin: 7, session: 0xDEAD_BEEF_0102, seq: 42, payload: b"hi" });
        assert_eq!(decode(&b[..10]), Err(DecodeError::Short));
        let mut bad = b.clone();
        bad[0] = 9;
        assert_eq!(decode(&bad), Err(DecodeError::Version(9)));
    }

    #[test]
    fn world_sync_chunk_fits() {
        // The game's world sync chunk is up to 512000 bytes; with our header it must fit.
        const _: () = assert!(512_000 + HEADER_LEN <= MAX_MESSAGE);
    }

    #[test]
    fn handshake_roundtrip() {
        let h = Hello { proto: PROTO, game_build_hash: [7; 32], mod_version: "0.1.0".into(), name: "Ünïcode".into() };
        assert_eq!(Hello::decode(&h.encode()).unwrap(), h);
        assert!(h.encode().len() <= MAX_HELLO);
        let w = Welcome { peer: 3, session: 99, max_peers: 8, peers: vec![PeerEntry { peer: 1, name: "host".into() }] };
        assert_eq!(Welcome::decode(&w.encode()).unwrap(), w);
        let r = Reject { reason: RejectReason::Full, detail: "full".into() };
        assert_eq!(Reject::decode(&r.encode()).unwrap(), r);
        // Trailing garbage and truncation are errors.
        let mut e = h.encode();
        e.push(0);
        assert!(Hello::decode(&e).is_err());
        assert!(Hello::decode(&h.encode()[..10]).is_err());
        assert_eq!(RejectReason::from_u8(200), RejectReason::Unknown);
    }

    #[test]
    fn long_strings_truncate_on_char_boundary() {
        let s = "é".repeat(200); // 400 bytes
        let mut v = Vec::new();
        put_str(&mut v, &s);
        assert!(v[0] as usize <= 255);
        assert!(std::str::from_utf8(&v[1..]).is_ok());
    }
}
