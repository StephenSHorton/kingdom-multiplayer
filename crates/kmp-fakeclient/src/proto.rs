//! The game's wire protocol as seen on the wire by a joining client (docs/design/CAPTURE-NOTES.md,
//! docs/SOAK.md). Only codes, sizes and byte layouts observed in our own traffic captures; no game
//! code. All integers little endian.
//!
//! Packet: `[i16 message count][message]...`, message = `[u8 code][payload]`. The joiner's very
//! first packet is the bare byte 0x14 (STEAM_CONNECT, no count prefix).

/// The joiner's first packet: the STEAM_CONNECT code byte alone (hex 14), no count prefix.
pub const RAW_CONNECT: u8 = 0x14;

pub mod code {
    pub const STEAM_CONNECT: u8 = 20;
    pub const HEARTBEAT: u8 = 30;
    pub const HEARTBEAT_ACK: u8 = 31;
    pub const HANDSHAKE: u8 = 40;
    pub const HANDSHAKE_ACK: u8 = 41;
    pub const CATCHUP_REQUEST: u8 = 42;
    pub const PLAYER_MODEL: u8 = 43;
    pub const EMBLEM: u8 = 44;
    pub const CATCHUP_COMPLETE: u8 = 45;
    pub const CLIENT_READY: u8 = 46;
    pub const BIOME: u8 = 50;
    pub const ALLOW_REROLL: u8 = 60;
    pub const SELECT_SKIN: u8 = 62;
    pub const STATIC_RPC: u8 = 70;
    pub const DATE: u8 = 80;
    pub const ISLAND_DATE: u8 = 83;
    pub const WORLD_SYNC_REQUEST: u8 = 84;
    pub const WORLD_SYNC: u8 = 85;
    pub const REIGN_INFO: u8 = 87;
    pub const SEMISTATIC_CRPC: u8 = 90;
    pub const DYNAMIC_CRPC: u8 = 100;
    pub const POOL_CATCHUP: u8 = 110;
    pub const POOL_SPAWN: u8 = 111;
    pub const POOL_DESPAWN: u8 = 112;
    pub const RANK_UP: u8 = 120;
}

/// Handshake fields the host checks: network protocol version and the client platform
/// (2 = Windows player), as sent by a real joiner. A modded host (M7) expects
/// `kmp_net::wire::modded_game_proto(9)`; `9` is what the vanilla captures carry.
pub const HANDSHAKE_PROTOCOL: i32 = kmp_net::wire::modded_game_proto(kmp_net::wire::VANILLA_GAME_PROTO);
#[allow(dead_code)] // tests: the vanilla captures
pub const VANILLA_HANDSHAKE_PROTOCOL: i32 = kmp_net::wire::VANILLA_GAME_PROTO;
pub const HANDSHAKE_PLATFORM: i32 = 2;

/// Static RPC ids a joiner sends (observed in captures).
pub const SRPC_JOIN_INFO: u16 = 1153;
pub const SRPC_AFTER_CATCHUP: u16 = 1056;
pub const SRPC_AFTER_READY: u16 = 1028;
/// Host -> client: spawn position of the joiner's monarch (`f32 x`).
pub const SRPC_SPAWN_P2: u16 = 1003;
/// The 20-byte body of the first joiner's 1153 call (run-1796989879 i1). Later joiners send it empty.
pub const JOIN_INFO_FIRST: [u8; 20] = [
    0x17, 0x00, 0x00, 0x00, 0x00, 0x00, 0xcb, 0xc0, 0xaa, 0x47, 0x61, 0x3f, 0xa9, 0x2e, 0xa1, 0x3f, 0xff, 0xff, 0xff, 0xff,
];

/// The joiner's own monarch: P2's fixed CRPC id (the host remaps it per slot) and the position
/// sync function id.
pub const P2_MONARCH_ID: i16 = 901;
pub const POS_FN: u8 = 20;
/// Position sync flags: bit 0 = i16 x, bit 1 = u8 (seen 27/28), bit 3 = u8 facing.
pub const POS_X: u8 = 0x01;
pub const POS_B1: u8 = 0x02;
pub const POS_FACING: u8 = 0x08;
/// World x is sent as `trunc(x * 32767 / 800)`.
pub const POS_RANGE: f32 = 800.0;

/// kmp control frames ride the GAME kind with this channel byte (kmp-loader nplayer.rs).
pub const CTRL_CH: u8 = 0xFE;
pub const OP_HELLO: u8 = 1;
pub const OP_PUPPET: u8 = 2;
pub const OP_READY: u8 = 3;

pub fn rd_u16(b: &[u8], o: usize) -> Option<u16> {
    let s = b.get(o..o + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}
pub fn rd_i16(b: &[u8], o: usize) -> Option<i16> {
    rd_u16(b, o).map(|v| v as i16)
}
pub fn rd_u32(b: &[u8], o: usize) -> Option<u32> {
    let s = b.get(o..o + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
pub fn rd_f32(b: &[u8], o: usize) -> Option<f32> {
    rd_u32(b, o).map(f32::from_bits)
}

/// One pool-catchup (110) body: `[i16 pool][i16 count][item]*count`, item =
/// `[i16 index][i16 net id][u8][i32][i16][u8][u8 n]` + n x (`[u16 len][name]` `[u16 len][data]`).
fn pool_catchup_len(m: &[u8]) -> Option<usize> {
    let count = rd_i16(m, 3)?;
    if count < 0 {
        return None;
    }
    let mut p = 5;
    for _ in 0..count {
        let n = *m.get(p + 12)? as usize;
        p += 13;
        for _ in 0..n {
            p += 2 + rd_u16(m, p)? as usize;
            p += 2 + rd_u16(m, p)? as usize;
        }
        if p > m.len() {
            return None;
        }
    }
    Some(p)
}

/// Length of the message starting at `m[0]` (code byte included), or None if the code is unknown
/// or the message is cut short.
pub fn msg_len(m: &[u8]) -> Option<usize> {
    use code::*;
    let c = *m.first()?;
    let n = match c {
        STEAM_CONNECT | HANDSHAKE_ACK | CATCHUP_REQUEST | CATCHUP_COMPLETE | CLIENT_READY | WORLD_SYNC_REQUEST => 1,
        HEARTBEAT | HEARTBEAT_ACK | ALLOW_REROLL => 5,
        SELECT_SKIN => 6,
        DATE | RANK_UP => 9,
        HANDSHAKE => 9,
        POOL_SPAWN => 12,
        POOL_DESPAWN => 3,
        BIOME => 15,
        ISLAND_DATE => 22,
        EMBLEM => 57,
        PLAYER_MODEL => 67,
        STATIC_RPC => 5 + rd_u16(m, 3)? as usize,
        SEMISTATIC_CRPC | DYNAMIC_CRPC => 6 + rd_u16(m, 4)? as usize,
        REIGN_INFO => 3 + rd_u16(m, 1)? as usize,
        WORLD_SYNC => 19 + rd_u32(m, 15)? as usize,
        POOL_CATCHUP => pool_catchup_len(m)?,
        _ => return None,
    };
    (n <= m.len()).then_some(n)
}

/// A walked packet: message spans, and the code where walking stopped (if it did).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Walk {
    pub msgs: Vec<(usize, usize)>,
    /// Some(code) if an unknown or truncated message stopped the walk.
    pub stopped_at: Option<u8>,
    /// The packet's count prefix.
    pub count: i16,
    /// Bytes after the last counted message (should be 0).
    pub trailing: usize,
}

pub fn walk(data: &[u8]) -> Walk {
    let mut w = Walk::default();
    let Some(count) = rd_i16(data, 0) else {
        w.stopped_at = data.first().copied();
        return w;
    };
    w.count = count;
    let mut pos = 2;
    for _ in 0..count.max(0) {
        match data.get(pos..).and_then(msg_len) {
            Some(n) => {
                w.msgs.push((pos, n));
                pos += n;
            }
            None => {
                w.stopped_at = Some(data.get(pos).copied().unwrap_or(0));
                return w;
            }
        }
    }
    w.trailing = data.len().saturating_sub(pos);
    w
}

// ------------------------------------------------------------------ builders

/// Builds one packet from whole messages.
pub fn packet(msgs: &[Vec<u8>]) -> Vec<u8> {
    let mut v = Vec::with_capacity(2 + msgs.iter().map(|m| m.len()).sum::<usize>());
    v.extend_from_slice(&(msgs.len() as i16).to_le_bytes());
    for m in msgs {
        v.extend_from_slice(m);
    }
    v
}

pub fn heartbeat(t: u32) -> Vec<u8> {
    let mut v = vec![code::HEARTBEAT];
    v.extend_from_slice(&t.to_le_bytes());
    v
}

pub fn heartbeat_ack(echo: u32) -> Vec<u8> {
    let mut v = vec![code::HEARTBEAT_ACK];
    v.extend_from_slice(&echo.to_le_bytes());
    v
}

#[allow(dead_code)] // tests
pub fn handshake() -> Vec<u8> {
    handshake_with(HANDSHAKE_PROTOCOL)
}

pub fn handshake_with(game_proto: i32) -> Vec<u8> {
    let mut v = vec![code::HANDSHAKE];
    v.extend_from_slice(&game_proto.to_le_bytes());
    v.extend_from_slice(&HANDSHAKE_PLATFORM.to_le_bytes());
    v
}

pub fn single(c: u8) -> Vec<u8> {
    vec![c]
}

pub fn static_rpc(id: u16, body: &[u8]) -> Vec<u8> {
    let mut v = vec![code::STATIC_RPC];
    v.extend_from_slice(&id.to_le_bytes());
    v.extend_from_slice(&(body.len() as u16).to_le_bytes());
    v.extend_from_slice(body);
    v
}

pub fn select_skin(confirm: bool) -> Vec<u8> {
    let mut v = vec![code::SELECT_SKIN];
    v.extend_from_slice(&1i32.to_le_bytes());
    v.push(confirm as u8);
    v
}

pub fn x_to_wire(x: f32) -> i16 {
    (x * 32767.0 / POS_RANGE).clamp(-32768.0, 32767.0) as i16
}
#[cfg_attr(not(test), allow(dead_code))]
pub fn wire_to_x(v: i16) -> f32 {
    v as f32 * POS_RANGE / 32767.0
}

/// A dynamic CRPC (code 100): `[i16 id][u8 fn][u16 len][body]`.
pub fn dynamic_crpc(id: i16, func: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![code::DYNAMIC_CRPC];
    v.extend_from_slice(&id.to_le_bytes());
    v.push(func);
    v.extend_from_slice(&(body.len() as u16).to_le_bytes());
    v.extend_from_slice(body);
    v
}

/// The joiner's monarch position sync message.
pub fn position(x: Option<f32>, b1: Option<u8>, facing: Option<u8>) -> Vec<u8> {
    position_wire(x.map(x_to_wire), b1, facing)
}

/// Same with x already in wire units.
pub fn position_wire(x: Option<i16>, b1: Option<u8>, facing: Option<u8>) -> Vec<u8> {
    let mut flags = 0u8;
    let mut body = vec![0u8];
    if let Some(x) = x {
        flags |= POS_X;
        body.extend_from_slice(&x.to_le_bytes());
    }
    if let Some(b) = b1 {
        flags |= POS_B1;
        body.push(b);
    }
    if let Some(f) = facing {
        flags |= POS_FACING;
        body.push(f);
    }
    body[0] = flags;
    dynamic_crpc(P2_MONARCH_ID, POS_FN, &body)
}

/// Parses a position sync body; returns x if present.
#[cfg_attr(not(test), allow(dead_code))]
pub fn position_x(body: &[u8]) -> Option<f32> {
    let flags = *body.first()?;
    (flags & POS_X != 0).then(|| rd_i16(body, 1).map(wire_to_x)).flatten()
}

pub fn ctrl_ready(id: i16) -> Vec<u8> {
    let mut v = vec![CTRL_CH, OP_READY];
    v.extend_from_slice(&id.to_le_bytes());
    v
}

/// Frame for kmp-net GAME: `[steam channel][packet]`.
pub fn frame(channel: u8, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(data.len() + 1);
    v.push(channel);
    v.extend_from_slice(data);
    v
}

/// World sync header (code 85): `[u32 total][u32 offset][u32 chunk][i16][u32 len][gzip...]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldSyncChunk {
    pub total: u32,
    pub offset: u32,
    pub chunk: u32,
}

pub fn world_sync_chunk(m: &[u8]) -> Option<WorldSyncChunk> {
    (m.first() == Some(&code::WORLD_SYNC)).then_some(())?;
    Some(WorldSyncChunk { total: rd_u32(m, 1)?, offset: rd_u32(m, 5)?, chunk: rd_u32(m, 9)? })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn builders_match_captured_joiner_bytes() {
        // The bare first packet is the STEAM_CONNECT code byte (kmp-loader coop.rs matches `[20]`).
        assert_eq!(RAW_CONNECT, code::STEAM_CONNECT);
        // Packets seen from real joiners (docs/design/CAPTURE-NOTES.md, run-1796989879).
        assert_eq!(packet(&[handshake_with(VANILLA_HANDSHAKE_PROTOCOL), heartbeat(0x0007_159b)]), hex("02002809000000020000001e9b150700"));
        // The modded value: 0x4B4D0109 (1263337737) seen live with PROTO 1 (M7); PROTO 2 (two copies
        // per PC) gave 0x4B4D0209 (1263337993); PROTO 3 (mods list + mod channels) gives
        // 0x4B4D0309 (1263338249).
        assert_eq!(HANDSHAKE_PROTOCOL, 0x4B4D_0000 | ((kmp_net::wire::PROTO as i32) << 8) | 9);
        assert_eq!(HANDSHAKE_PROTOCOL, 1263338249);
        assert_eq!(packet(&[static_rpc(SRPC_JOIN_INFO, &[])]), hex("01004681040000"));
        assert_eq!(packet(&[single(code::WORLD_SYNC_REQUEST)]), hex("010054"));
        assert_eq!(packet(&[static_rpc(SRPC_AFTER_CATCHUP, &[0; 4]), single(code::CLIENT_READY)]), hex("02004620040400000000002e"));
        assert_eq!(packet(&[static_rpc(SRPC_AFTER_READY, &[0; 4])]), hex("0100460404040000000000"));
        assert_eq!(packet(&[heartbeat_ack(0x0008_0ce8)]), hex("01001fe80c0800"));
        assert_eq!(packet(&[select_skin(true)]), hex("01003e0100000001"));
        assert_eq!(
            packet(&[static_rpc(SRPC_JOIN_INFO, &JOIN_INFO_FIRST)]),
            hex("01004681041400170000000000cbc0aa47613fa92ea13fffffffff")
        );
        // Position: walking step, stop with facing, first full state.
        assert_eq!(packet(&[position_wire(Some(-3230), None, None)]), hex("01006485031403000162f3"));
        assert_eq!(packet(&[position_wire(Some(-3028), None, Some(0))]), hex("0100648503140400092cf400"));
        assert_eq!(packet(&[position(Some(-79.0), Some(0x1b), Some(0))]), hex("01006485031405000b5df31b00"));
    }

    #[test]
    fn x_scale_matches_host_reports() {
        // -79 world units went out as 0xf35d; a stop at 0xf42c read -73.93 on the host.
        assert_eq!(x_to_wire(-79.0), -3235);
        assert!((wire_to_x(-3028) + 73.93).abs() < 0.01);
        assert_eq!(position_x(&[0x09, 0x2c, 0xf4, 0x00]).map(|x| (x * 100.0).round()), Some(-7393.0));
    }

    #[test]
    fn walks_host_packets() {
        // Handshake ack batch: 41, 43 x2, ...: use a synthetic batch of known codes.
        let mut m43 = vec![code::PLAYER_MODEL];
        m43.extend_from_slice(&[0u8; 66]);
        let p = packet(&[single(41), m43.clone(), heartbeat(5), static_rpc(1003, &(-79.0f32).to_le_bytes())]);
        let w = walk(&p);
        assert_eq!(w.stopped_at, None);
        assert_eq!(w.msgs.len(), 4);
        assert_eq!(w.trailing, 0);
        // Pool catch-up with one item of two components, then a heartbeat.
        let item = hex("0000d6040176f62400270001020400446565720000020041420100ff");
        let mut m110 = hex("6e0c000100");
        m110.extend_from_slice(&item);
        let p = packet(&[m110.clone(), heartbeat(7)]);
        let w = walk(&p);
        assert_eq!(w.stopped_at, None, "{w:?}");
        assert_eq!(w.msgs[0].1, m110.len());
        // Empty pool, world sync header, reign info.
        assert_eq!(msg_len(&hex("6e01000000")), Some(5));
        let mut ws = hex("55");
        for v in [3u32, 0, 3] {
            ws.extend_from_slice(&v.to_le_bytes());
        }
        ws.extend_from_slice(&[0xff, 0xff, 3, 0, 0, 0, 1, 2, 3]);
        assert_eq!(msg_len(&ws), Some(22));
        assert_eq!(world_sync_chunk(&ws), Some(WorldSyncChunk { total: 3, offset: 0, chunk: 3 }));
        assert_eq!(msg_len(&hex("570300616263")), Some(6));
        // Unknown code stops the walk.
        let w = walk(&packet(&[heartbeat(1), vec![0x99, 1, 2]]));
        assert_eq!(w.stopped_at, Some(0x99));
        assert_eq!(w.msgs.len(), 1);
    }
}
