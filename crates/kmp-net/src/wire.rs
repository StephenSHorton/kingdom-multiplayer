//! Session envelope and handshake codecs. See docs/PROTOCOL.md.
//!
//! Envelope (16 bytes, little endian), then payload:
//! `ver u8 | kind u8 | origin u16 | session u64 | seq u32 | payload...`

use crate::limits::MAX_MESSAGE;

pub const ENVELOPE_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 16;
pub const MAX_PAYLOAD: usize = MAX_MESSAGE - HEADER_LEN;

/// Our session protocol version (the handshake's `proto`). Bump on any wire change.
/// 2: forward frames (mux.rs) for a second game copy per PC.
/// 3: mods list + hash in HELLO and WELCOME, mod channel kinds MOD_RELIABLE / MOD_STATE.
pub const PROTO: u16 = 3;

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
    /// Mod channel, reliable ordered (BULK channel), both directions. Payload: [`encode_mod_msg`].
    pub const MOD_RELIABLE: u8 = 35;
    /// Mod channel, latest value (STATE channel, unreliable), host -> clients only.
    pub const MOD_STATE: u8 = 36;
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

/// Most mods one peer may list in the handshake.
pub const MAX_MODS: usize = 32;
/// Largest encoded [`ModList`].
pub const MAX_MODLIST: usize = 32 + 1 + MAX_MODS * (2 * 256);
/// Largest HELLO payload the host accepts before the peer is admitted.
pub const MAX_HELLO: usize = 2 + 32 + 1 + 255 + 1 + 255 + MAX_MODLIST;

/// One mod a peer runs, as it says in the handshake.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ModEntry {
    pub id: String,
    pub version: String,
}

/// The mods a peer runs and their hash (computed by the sender; kmp-net only carries it).
/// Encoded: `hash [32] | count u8 | (id str | version str) * count`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModList {
    pub hash: [u8; 32],
    pub mods: Vec<ModEntry>,
}

impl ModList {
    fn put(&self, v: &mut Vec<u8>) {
        v.extend_from_slice(&self.hash);
        let n = self.mods.len().min(MAX_MODS);
        v.push(n as u8);
        for m in &self.mods[..n] {
            put_str(v, &m.id);
            put_str(v, &m.version);
        }
    }
    fn read(r: &mut R) -> Result<Self, DecodeError> {
        let hash = r.take(32)?.try_into().unwrap();
        let n = r.u8()? as usize;
        if n > MAX_MODS {
            return Err(DecodeError::Malformed);
        }
        let mut mods = Vec::with_capacity(n);
        for _ in 0..n {
            let id = r.str()?;
            let version = r.str()?;
            mods.push(ModEntry { id, version });
        }
        Ok(ModList { hash, mods })
    }
}

/// The `proto` field of a HELLO payload, read before anything else so a peer on another
/// protocol (another HELLO layout) is refused as `Protocol`, not as `Malformed`.
pub fn peek_proto(hello_payload: &[u8]) -> Option<u16> {
    (hello_payload.len() >= 2).then(|| u16::from_le_bytes([hello_payload[0], hello_payload[1]]))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hello {
    pub proto: u16,
    /// sha256 of the game build (GameAssembly.dll + global-metadata.dat, see TARGET.md).
    pub game_build_hash: [u8; 32],
    pub mod_version: String,
    /// Display name (informational; never used for identity).
    pub name: String,
    /// The mods this peer runs (PROTO 3).
    pub mods: ModList,
}

impl Hello {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&self.proto.to_le_bytes());
        v.extend_from_slice(&self.game_build_hash);
        put_str(&mut v, &self.mod_version);
        put_str(&mut v, &self.name);
        self.mods.put(&mut v);
        v
    }
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = R(b);
        let proto = r.u16()?;
        let game_build_hash = r.take(32)?.try_into().unwrap();
        let mod_version = r.str()?;
        let name = r.str()?;
        let mods = ModList::read(&mut r)?;
        r.end()?;
        Ok(Hello { proto, game_build_hash, mod_version, name, mods })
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
    /// The mods the host runs (PROTO 3).
    pub host_mods: ModList,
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
        self.host_mods.put(&mut v);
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
        let host_mods = ModList::read(&mut r)?;
        r.end()?;
        Ok(Welcome { peer, session, max_peers, peers, host_mods })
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
    /// The peer's mods list differs from the host's (detail: [`ModsDiff::encode`]).
    ModsMismatch = 10,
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
            10 => ModsMismatch,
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

/// What differs between the host's mods list and a joiner's, by name (the `ModsMismatch` reject
/// detail). Lists are compared by (id, version); the hash is the sender's and only shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModsDiff {
    /// Mods the host runs and the joiner does not (missing or turned off there).
    pub only_host: Vec<String>,
    /// Mods the joiner runs and the host does not.
    pub only_client: Vec<String>,
    /// Mods both run in different versions: (id, host version, joiner version).
    pub versions: Vec<(String, String, String)>,
    /// Entries left out of an encoded detail to keep it within one string (255 bytes).
    pub more: usize,
}

impl ModsDiff {
    pub fn between(host: &ModList, client: &ModList) -> Self {
        use std::collections::BTreeMap;
        let h: BTreeMap<&str, &str> = host.mods.iter().map(|e| (e.id.as_str(), e.version.as_str())).collect();
        let c: BTreeMap<&str, &str> = client.mods.iter().map(|e| (e.id.as_str(), e.version.as_str())).collect();
        let mut d = ModsDiff::default();
        for (id, v) in &h {
            match c.get(id) {
                None => d.only_host.push(id.to_string()),
                Some(cv) if cv != v => d.versions.push((id.to_string(), v.to_string(), cv.to_string())),
                _ => {}
            }
        }
        d.only_client = c.keys().filter(|id| !h.contains_key(*id)).map(|s| s.to_string()).collect();
        d
    }

    /// Same lists (nothing left out either).
    pub fn is_empty(&self) -> bool {
        self.only_host.is_empty() && self.only_client.is_empty() && self.versions.is_empty() && self.more == 0
    }

    /// `h:a,b|c:x|v:id=1.0>2.0|n:3`, at most 255 bytes: entries that would not fit are left out
    /// and counted in `n`. Separator characters inside names are replaced by `_`.
    pub fn encode(&self) -> String {
        fn clean(s: &str) -> String {
            s.chars().map(|ch| if "|,:=>".contains(ch) || ch.is_control() { '_' } else { ch }).collect()
        }
        const MAX: usize = 255;
        const RESERVE: usize = 8; // room for "|n:NNN"
        let mut out = String::new();
        let mut more = self.more;
        let groups: [(&str, Vec<String>); 3] = [
            ("h", self.only_host.iter().map(|s| clean(s)).collect()),
            ("c", self.only_client.iter().map(|s| clean(s)).collect()),
            ("v", self.versions.iter().map(|(i, a, b)| format!("{}={}>{}", clean(i), clean(a), clean(b))).collect()),
        ];
        for (tag, items) in groups {
            let mut started = false;
            for it in items {
                let add = if started { 1 + it.len() } else { usize::from(!out.is_empty()) + tag.len() + 1 + it.len() };
                if out.len() + add + RESERVE > MAX {
                    more += 1;
                    continue;
                }
                if !started {
                    if !out.is_empty() {
                        out.push('|');
                    }
                    out.push_str(tag);
                    out.push(':');
                    started = true;
                } else {
                    out.push(',');
                }
                out.push_str(&it);
            }
        }
        if more > 0 {
            if !out.is_empty() {
                out.push('|');
            }
            out.push_str(&format!("n:{}", more.min(999)));
        }
        out
    }

    /// Reads [`encode`](Self::encode)'s format; anything it does not know is skipped.
    pub fn decode(s: &str) -> Self {
        let mut d = ModsDiff::default();
        for part in s.split('|') {
            let Some((tag, rest)) = part.split_once(':') else { continue };
            let items = rest.split(',').filter(|x| !x.is_empty());
            match tag {
                "h" => d.only_host.extend(items.map(String::from)),
                "c" => d.only_client.extend(items.map(String::from)),
                "v" => d.versions.extend(items.map(|it| {
                    let (id, vs) = it.split_once('=').unwrap_or((it, ""));
                    let (a, b) = vs.split_once('>').unwrap_or((vs, ""));
                    (id.to_string(), a.to_string(), b.to_string())
                })),
                "n" => d.more = rest.parse().unwrap_or(0),
                _ => {}
            }
        }
        d
    }
}

/// The `ModVersion` reject detail: the host's and the joiner's full loader versions (the
/// handshake's `mod_version`, e.g. `0.2.0-3da26f97`: crate version + the dll's own build id).
/// Peers must run the exact same build, so any difference is refused.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionDiff {
    pub host: String,
    pub joiner: String,
}

impl VersionDiff {
    /// `h:<host>|c:<joiner>`, each side cut to 120 bytes (on a char boundary) and with `|`
    /// replaced by `_`, so the detail stays within one 255-byte string.
    pub fn encode(&self) -> String {
        fn clean(s: &str) -> String {
            let mut out = String::new();
            for ch in s.chars().map(|ch| if ch == '|' || ch.is_control() { '_' } else { ch }) {
                if out.len() + ch.len_utf8() > 120 {
                    break;
                }
                out.push(ch);
            }
            out
        }
        format!("h:{}|c:{}", clean(&self.host), clean(&self.joiner))
    }

    /// Reads [`encode`](Self::encode)'s format; `None` for anything else (an older host's
    /// free-text detail).
    pub fn decode(s: &str) -> Option<Self> {
        let (h, c) = s.split_once('|')?;
        let host = h.strip_prefix("h:")?.to_string();
        let joiner = c.strip_prefix("c:")?.to_string();
        (!host.is_empty() && !joiner.is_empty()).then_some(VersionDiff { host, joiner })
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
/// MOD_RELIABLE / MOD_STATE payload: `mod id str | body`. The id is a string, not an index
/// into a shared list, because peers with different mod lists may share a session.
pub fn encode_mod_msg(mod_id: &str, body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(1 + mod_id.len() + body.len());
    put_str(&mut v, mod_id);
    v.extend_from_slice(body);
    v
}
/// `(mod id, body)` of a MOD_RELIABLE / MOD_STATE payload.
pub fn decode_mod_msg(b: &[u8]) -> Result<(String, &[u8]), DecodeError> {
    let mut r = R(b);
    let id = r.str()?;
    if id.is_empty() {
        return Err(DecodeError::Malformed);
    }
    Ok((id, r.0))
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
    fn version_diff_round_trips_and_bounds() {
        let d = VersionDiff { host: "0.2.0-3da26f97".into(), joiner: "0.2.0-f00e4ded".into() };
        assert_eq!(d.encode(), "h:0.2.0-3da26f97|c:0.2.0-f00e4ded");
        assert_eq!(VersionDiff::decode(&d.encode()), Some(d));
        let long = VersionDiff { host: "é|".repeat(200), joiner: "x".repeat(300) };
        let e = long.encode();
        assert!(e.len() <= 255, "{}", e.len());
        let back = VersionDiff::decode(&e).unwrap();
        assert!(back.host.starts_with("é_é_") && back.joiner.len() == 120);
        // An older host's free-text detail is no VersionDiff.
        assert_eq!(VersionDiff::decode("mod 0.2.0 != 0.1.3"), None);
        assert_eq!(VersionDiff::decode(""), None);
    }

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
        let mods = ModList { hash: [3; 32], mods: vec![ModEntry { id: "counter".into(), version: "0.2.0".into() }] };
        let h = Hello { proto: PROTO, game_build_hash: [7; 32], mod_version: "0.1.0".into(), name: "Ünïcode".into(), mods: mods.clone() };
        assert_eq!(Hello::decode(&h.encode()).unwrap(), h);
        assert!(h.encode().len() <= MAX_HELLO);
        let w = Welcome { peer: 3, session: 99, max_peers: 8, peers: vec![PeerEntry { peer: 1, name: "host".into() }], host_mods: mods };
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
    fn mods_diff_names_what_differs_and_fits_one_string() {
        let l = |v: &[(&str, &str)]| ModList { hash: [0; 32], mods: v.iter().map(|(i, v)| ModEntry { id: (*i).into(), version: (*v).into() }).collect() };
        let host = l(&[("counter", "0.2.0"), ("multiplayer", "0.2.0"), ("riders", "0.2.0")]);
        let client = l(&[("multiplayer", "0.2.0"), ("riders", "0.3.0"), ("extra", "1.0")]);
        let d = ModsDiff::between(&host, &client);
        assert_eq!(d.only_host, ["counter"]);
        assert_eq!(d.only_client, ["extra"]);
        assert_eq!(d.versions, [("riders".to_string(), "0.2.0".to_string(), "0.3.0".to_string())]);
        assert_eq!(d.encode(), "h:counter|c:extra|v:riders=0.2.0>0.3.0");
        assert_eq!(ModsDiff::decode(&d.encode()), d);
        assert!(ModsDiff::between(&host, &host).is_empty());
        // The order of the lists and the hash do not matter.
        let mut h2 = l(&[("riders", "0.2.0"), ("multiplayer", "0.2.0"), ("counter", "0.2.0")]);
        h2.hash = [9; 32];
        assert!(ModsDiff::between(&host, &h2).is_empty());
        // 32 long names on each side: within 255 bytes, the rest counted.
        let many = |p: &str| ModList { hash: [0; 32], mods: (0..MAX_MODS).map(|i| ModEntry { id: format!("{p}-mod-with-a-long-name-{i:02}"), version: "10.20.30".into() }).collect() };
        let d = ModsDiff::between(&many("host"), &many("joiner"));
        let e = d.encode();
        assert!(e.len() <= 255, "{}", e.len());
        let back = ModsDiff::decode(&e);
        assert_eq!(back.only_host.len() + back.only_client.len() + back.more, 2 * MAX_MODS);
        assert!(back.more > 0 && e.ends_with(&format!("n:{}", back.more)));
        // It survives the reject detail string (255 bytes) whole.
        let r = Reject { reason: RejectReason::ModsMismatch, detail: e.clone() };
        assert_eq!(Reject::decode(&r.encode()).unwrap().detail, e);
        // Separators inside names cannot break the format.
        let odd = ModsDiff { only_host: vec!["a|b:c".into()], ..Default::default() };
        assert_eq!(ModsDiff::decode(&odd.encode()).only_host, ["a_b_c"]);
        assert_eq!(RejectReason::from_u8(10), RejectReason::ModsMismatch);
    }

    #[test]
    fn full_mod_list_fits_and_too_many_is_malformed() {
        let long = "m".repeat(300);
        let mods = ModList { hash: [1; 32], mods: (0..MAX_MODS + 5).map(|i| ModEntry { id: format!("{long}{i}"), version: long.clone() }).collect() };
        let h = Hello { proto: PROTO, game_build_hash: [0; 32], mod_version: long.clone(), name: long.clone(), mods };
        let e = h.encode();
        assert!(e.len() <= MAX_HELLO, "{} > {}", e.len(), MAX_HELLO);
        // The encoder keeps the first MAX_MODS.
        assert_eq!(Hello::decode(&e).unwrap().mods.mods.len(), MAX_MODS);
        // A count above MAX_MODS on the wire is refused.
        let mut bad = Hello { proto: PROTO, game_build_hash: [0; 32], mod_version: String::new(), name: String::new(), mods: ModList::default() }.encode();
        let at = bad.len() - 1;
        bad[at] = (MAX_MODS + 1) as u8;
        assert!(Hello::decode(&bad).is_err());
    }

    #[test]
    fn proto_is_readable_from_any_hello_layout() {
        // A PROTO 2 HELLO (no mod list) still shows its proto.
        let mut old = 2u16.to_le_bytes().to_vec();
        old.extend_from_slice(&[0; 32]);
        put_str(&mut old, "0.2.0");
        put_str(&mut old, "old");
        assert_eq!(peek_proto(&old), Some(2));
        assert!(Hello::decode(&old).is_err());
        assert_eq!(peek_proto(&[1]), None);
    }

    #[test]
    fn mod_messages_roundtrip() {
        let b = encode_mod_msg("counter", b"\x01\x02");
        assert_eq!(decode_mod_msg(&b).unwrap(), ("counter".to_string(), &b"\x01\x02"[..]));
        assert_eq!(decode_mod_msg(&encode_mod_msg("x", b"")).unwrap().1, b"");
        assert!(decode_mod_msg(&[]).is_err());
        assert!(decode_mod_msg(&[0, 1]).is_err(), "empty id");
        assert!(decode_mod_msg(&[5, b'a']).is_err(), "short id");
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
