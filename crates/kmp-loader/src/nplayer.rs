//! M4: more than one client on the host, and puppet monarchs on clients
//! (docs/design/N-PLAYER.md; this is the minimal host-side subset, see STATUS.md M4 notes).
//!
//! Host model. The game keeps ONE connection whose target is the first peer's synthetic id
//! (`G`). Every kmp peer's packets are handed to the game as if they came from `G`, and:
//! - inbound dispatch (`SteamNetworkConnection.Receive`) runs under a per-peer context; for a peer
//!   in slot >= 2 `Kingdom.playerTwo` is swapped to that peer's own monarch (Pk) for the call;
//! - `NetworkPostbox.RecvCRPCDynamic` remaps object ids with the per-slot involution `sigma`
//!   (P2's fixed-id block <-> the slot's block at 800 + 10 * (slot - 2));
//! - outbound game messages are recorded per message in `SteamNetworkConnection.Send` with a
//!   scope (joiner only / reply / broadcast to caught-up peers / everyone), and at flush
//!   (`SendP2PPacket`) the batch is split and rebuilt per recipient with that recipient's ids;
//! - joins are serialized: one peer at a time goes through the game's own handshake, world sync
//!   and catch-up under a join scope (the two client flag getters answer vanilla, per joiner,
//!   inside it and "someone is caught up" outside it);
//! - client monarch position CRPCs are relayed by the network thread to the other caught-up
//!   peers, which show them on a puppet (a clone of their own `playerTwo`).
//!
//! Everything that touches the game runs on the Unity main thread. Hook bodies run in
//! `catch_unwind`; trampolines and `il2cpp_runtime_invoke` calls stay outside it.

use crate::coop::{self, field_addr, fake_user, get_bool, invoke_inst, kingdom, lock, player, pos_x, router, set_bool, Sess, ACS, NET};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;
use crate::win::*;
use kmp_net::Target;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicI16, AtomicI64, AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

// ------------------------------------------------------------------ ids (pure)

/// kmp control messages ride the GAME kind with this Steam-channel byte (never a game channel).
pub const CTRL_CH: u8 = 0xFE;
/// host -> client: `[op][u8 your global slot]`
pub const OP_HELLO: u8 = 1;
/// host -> client: `[op][u8 global slot][i16 wire id][f32 x]`
pub const OP_PUPPET: u8 = 2;
/// client -> host: `[op][i16 wire id]` (puppet registered; relays for it may start)
pub const OP_READY: u8 = 3;
/// host -> client: `[op][u8 global slot][i32 MonarchType]` (that player's chosen skin)
pub const OP_SKIN: u8 = 4;
/// host -> client: `[op][u8 global slot][i16 wire id]` (that player left; remove its puppet)
pub const OP_GONE: u8 = 5;
/// host -> client: `[op]` game over (the host lost; see rules.rs `relay_lose`)
pub const OP_LOSE: u8 = 6;
/// host -> client: `[op]` your turn to join: enter the game's lobby now (no other join is in
/// progress). Clients of an N-player session wait for it after the kmp welcome, because the
/// game's own connect gives up 20 s after the lobby enter and a join queued behind another
/// peer's catch-up can wait longer (protocol 2).
pub const OP_GO: u8 = 7;
/// Host -> client: every player past the host, for the loading screen (riders.rs).
pub const OP_ROSTER: u8 = 8;

/// P2's fixed CRPC ids (monarch, default horse, ruler abilities, items); NetworkPostbox constants.
pub const P2_BLOCK: [i16; 9] = [901, 924, 955, 956, 957, 958, 967, 977, 979];
/// Highest global slot with an id block (800 + 10 * 9 + 8 = 898).
pub const MAX_SLOT: u8 = 11;
/// Hard player cap (host included): one id block per slot, slots 0..=MAX_SLOT. `max_players` in
/// kmp.toml is clamped to this; a higher cap needs more id blocks, not just a bigger number.
pub const MAX_PLAYERS: u16 = MAX_SLOT as u16 + 1;

/// First id of slot `s`'s block (s >= 2).
pub fn base(slot: u8) -> i16 {
    800 + 10 * (slot as i16 - 2)
}

/// Host-side id of a slot's monarch (slot 1 is the real P2).
pub fn monarch_id(slot: u8) -> i16 {
    if slot <= 1 {
        P2_BLOCK[0]
    } else {
        base(slot)
    }
}

/// The per-slot involution: swaps P2's block with the slot's block; identity for slots 0/1.
pub fn sigma(slot: u8, id: i16) -> i16 {
    if !(2..=MAX_SLOT).contains(&slot) {
        return id;
    }
    let b = base(slot);
    if let Some(i) = P2_BLOCK.iter().position(|&x| x == id) {
        return b + i as i16;
    }
    if id >= b && id < b + P2_BLOCK.len() as i16 {
        return P2_BLOCK[(id - b) as usize];
    }
    id
}

/// Which player's block a host-side id belongs to: 1 for P2's ids, s for slot s's block.
pub fn block_owner(id: i16) -> Option<u8> {
    if P2_BLOCK.contains(&id) {
        return Some(1);
    }
    if (800..900).contains(&id) {
        let (s, off) = ((id - 800) / 10, (id - 800) % 10);
        if off < P2_BLOCK.len() as i16 && s + 2 <= MAX_SLOT as i16 {
            return Some(s as u8 + 2);
        }
    }
    None
}

/// A wire id that only exists on a client once its puppet is registered.
pub fn is_puppet_id(id: i16) -> bool {
    matches!(block_owner(id), Some(s) if s >= 2)
}

// ------------------------------------------------------------------ game packets (pure)

fn rd_i16(b: &[u8], o: usize) -> Option<i16> {
    let s = b.get(o..o + 2)?;
    Some(i16::from_le_bytes([s[0], s[1]]))
}

/// Length of the message starting at `m[0]`, for the codes whose layout the M3 capture confirmed
/// (docs/design/CAPTURE-NOTES.md). None for any other code.
pub fn msg_len(m: &[u8]) -> Option<usize> {
    let code = *m.first()?;
    let var = |o: usize| rd_i16(m, o).filter(|v| *v >= 0).map(|v| v as usize);
    let n = match code {
        30 | 31 => 5,
        20 => 1,
        // 41 handshake ack, 42 catch-up request, 45 catch-up complete, 46 client ready, 84 world
        // sync request: code only. Sizes below are the ones seen in our captures
        // (kmp-fakeclient proto.rs walks every recorded capture.bin with the same table).
        41 | 42 | 45 | 46 | 84 => 1,
        // 40 client handshake: i32 protocol version, i32 platform.
        40 => 9,
        60 => 5,
        43 => 67,
        62 => 6,
        // Host only: emblem, biome, dates, reign info, world sync chunk, challenge rank.
        44 => 57,
        50 => 15,
        80 | 120 => 9,
        83 => 22,
        87 => 3 + var(1)?,
        85 => 19 + i32::from_le_bytes(m.get(15..19)?.try_into().ok()?).max(0) as usize,
        110 => pool_catchup_len(m)?,
        // Pool spawn / despawn (from a client: of an object it made, a coin it drops).
        111 => 12,
        112 => 3,
        70 => 5 + var(3)?,
        90 | 100 => 6 + var(4)?,
        _ => return None,
    };
    (n <= m.len()).then_some(n)
}

/// One pool catch-up (110): `[code][i16 pool][i16 count][item]*count`, item = 12 bytes, a blob
/// count and that many `[len][name][len][data]` pairs (kmp-fakeclient proto.rs has the same).
fn pool_catchup_len(m: &[u8]) -> Option<usize> {
    let mut p = 5;
    for _ in 0..rd_i16(m, 3).filter(|c| *c >= 0)? {
        let n = *m.get(p + 12)?;
        p += 13;
        for _ in 0..2 * n as usize {
            p += 2 + rd_i16(m, p)? as u16 as usize;
        }
    }
    Some(p)
}

/// What is left of a packet after a managed exception: the messages that start at or after the
/// reader's position `pos` (a message is read whole before it is dispatched, so the one that
/// threw ends there), as a packet of their own. None when nothing is left, or when a message the
/// walk does not know hides where the next one starts (`Err` = how many messages are then lost).
pub fn rest_after(data: &[u8], pos: usize) -> Result<Option<Vec<u8>>, usize> {
    let count = rd_i16(data, 0).unwrap_or(0).max(0) as usize;
    let (spans, complete) = walk(data);
    match spans.iter().position(|s| s.0 >= pos.max(3)) {
        Some(i) => {
            let mut v = ((count - i) as i16).to_le_bytes().to_vec();
            v.extend_from_slice(&data[spans[i].0..]);
            Ok(Some(v))
        }
        None if complete => Ok(None),
        // Right behind the last message the walk knows: the unknown one is the next.
        None if spans.len() < count && spans.last().is_some_and(|s| s.0 + s.1 == pos) => {
            let mut v = ((count - spans.len()) as i16).to_le_bytes().to_vec();
            v.extend_from_slice(&data[pos..]);
            Ok(Some(v))
        }
        None => Err(count.saturating_sub(spans.len() + 1)),
    }
}

/// Walks a packet `[i16 count][msg]...` through known codes. Returns the message spans walked and
/// whether the whole packet was covered.
pub fn walk(data: &[u8]) -> (Vec<(usize, usize)>, bool) {
    let mut out = Vec::new();
    let Some(count) = rd_i16(data, 0) else { return (out, false) };
    let mut pos = 2;
    for _ in 0..count.max(0) {
        match data.get(pos..).and_then(msg_len) {
            Some(n) => {
                out.push((pos, n));
                pos += n;
            }
            None => return (out, false),
        }
    }
    (out, pos == data.len())
}

/// Who an outgoing message goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// One peer: everything sent inside its join scope, and its heartbeat acks.
    Only(u16),
    /// Caught-up peers (the joining peer too while nobody is caught up yet: vanilla 1-client).
    Bcast,
    /// Every admitted peer (heartbeats).
    All,
}

#[derive(Clone, Copy, Debug)]
pub struct Rec {
    pub code: u8,
    pub len: usize,
    pub scope: Scope,
}

/// Splits a batch by the per-message records taken in `SteamNetworkConnection.Send`. `tail` is
/// the scope of a message that is being sent with this very flush (not recorded yet).
pub fn split_by_recs(data: &[u8], recs: &[Rec], tail: Option<(u8, Scope)>) -> Option<Vec<(usize, usize, Scope)>> {
    let count = rd_i16(data, 0)? as usize;
    let mut out = Vec::with_capacity(count);
    let mut pos = 2;
    for r in recs {
        if pos + r.len > data.len() || data[pos] != r.code {
            return None;
        }
        out.push((pos, r.len, r.scope));
        pos += r.len;
    }
    match (count.checked_sub(recs.len())?, tail) {
        (0, _) if pos == data.len() => Some(out),
        (1, Some((code, scope))) if pos < data.len() && data[pos] == code => {
            out.push((pos, data.len() - pos, scope));
            Some(out)
        }
        _ => None,
    }
}

/// One message as recipient `slot` must see it: code-100 object ids through `sigma(slot)`.
/// None when it names a puppet that recipient has not registered yet.
pub fn rewrite_for(slot: u8, ready: Option<&HashSet<i16>>, msg: &[u8]) -> Option<Vec<u8>> {
    let mut v = msg.to_vec();
    if v.first() == Some(&100) && v.len() >= 3 {
        let id = i16::from_le_bytes([v[1], v[2]]);
        let w = sigma(slot, id);
        if is_puppet_id(w) && !ready.is_some_and(|r| r.contains(&w)) {
            return None;
        }
        v[1..3].copy_from_slice(&w.to_le_bytes());
    }
    Some(v)
}

/// `Wallet.ReceiveSuckCoinRPC` on a monarch: the payload is the net id of the coin it collects.
const FN_SUCK: u8 = 13;
/// The monarch's position stream: only the newest matters.
const FN_MONARCH_POS: u8 = 20;
/// Most messages held for one puppet (sucks are never thrown away, see [`suck_coin`]).
const HOLD_MAX: usize = 512;
/// A puppet that is not READY this long after its first held message is not coming: its held
/// pickups become despawns. Longer than a join, during which the host is paused.
const HOLD_EXPIRE_MS: u64 = 60_000;
/// Most messages kept for a joiner between its world sync and its catch-up. Only state messages
/// are dropped past it, never a spawn or despawn (these stop at four times as many).
const GAP_MAX: usize = 4096;

/// The pool id of a spawn (111) or despawn (112) message.
fn pool_id(m: &[u8]) -> Option<i16> {
    let off = match m.first()? {
        111 => 3,
        112 => 1,
        _ => return None,
    };
    Some(i16::from_le_bytes([*m.get(off)?, *m.get(off + 1)?]))
}

/// The coin id of a wallet pickup CRPC `[100][id][fn 13][len 2][coin]`.
fn suck_coin(m: &[u8]) -> Option<i16> {
    (m.len() >= 8 && m[0] == 100 && m[3] == FN_SUCK).then(|| i16::from_le_bytes([m[6], m[7]]))
}

/// Adds a rewritten message to a batch; [`NpNet::supersede`] may have put a 3-byte despawn in
/// front of a spawn, and a batch counts messages.
fn push_msg(batch: &mut Vec<Vec<u8>>, m: Vec<u8>) {
    if m.len() > 3 && m[0] == 112 {
        batch.push(m[..3].to_vec());
        batch.push(m[3..].to_vec());
    } else {
        batch.push(m);
    }
}

/// A pool despawn (code 112) of `id`.
fn despawn_msg(id: i16) -> Vec<u8> {
    let b = id.to_le_bytes();
    vec![112, b[0], b[1]]
}

pub fn assemble(msgs: &[Vec<u8>]) -> Vec<u8> {
    let mut v = Vec::with_capacity(2 + msgs.iter().map(|m| m.len()).sum::<usize>());
    v.extend_from_slice(&(msgs.len() as i16).to_le_bytes());
    for m in msgs {
        v.extend_from_slice(m);
    }
    v
}

// ------------------------------------------------------------------ shared state (under coop::NET)

#[derive(Default)]
pub struct NpStats {
    pub routed_pkts: u64,
    pub route_fallback: u64,
    pub relayed_msgs: u64,
    pub relay_held: u64,
    pub partial_walks: u64,
    pub ready_msgs: u64,
    pub dropped_before_admit: u64,
    /// World traffic (dynamic CRPCs, pool messages) held back from a joiner before its world sync.
    pub held_prewsync: u64,
    /// Broadcast PLAYER_MODEL (43) messages not sent to clients in slot >= 2 (they are about P2).
    pub p2model_filtered: u64,
    /// Inbound client-range ids (>= 15000) outside the sender's id window.
    pub id_window_violations: u64,
    pub leaves: u64,
    /// Client pool spawn/despawn messages relayed to the other clients.
    pub relayed_pool: u64,
    /// Messages kept for a joiner between its world sync and its catch-up.
    pub gap_msgs: u64,
    /// Other world messages broadcast in that time, which it does not get: (code, count).
    pub gap_passed: Vec<(u8, u64)>,
}

#[derive(Default)]
pub struct NpNet {
    // host
    /// The peer whose synthetic id the game's connection targets (`G`).
    pub first: Option<u16>,
    pub slots: HashMap<u16, u8>,
    pub admitted: HashSet<u16>,
    pub caught: HashSet<u16>,
    pub joining: Option<u16>,
    pub admit_queue: VecDeque<u16>,
    /// Puppet wire ids each peer has registered.
    pub ready: HashMap<u16, HashSet<i16>>,
    /// Host: messages about a monarch whose puppet the peer has not registered yet, as that peer
    /// must see them, by (peer, puppet wire id). Sent in order when the peer reports it READY.
    pub held: HashMap<(u16, i16), Vec<Vec<u8>>>,
    /// When each `held` queue got its first message (ms).
    held_since: HashMap<(u16, i16), u64>,
    /// Every pooled object spawned or despawned since the joiner's world sync, by the host or by
    /// another client, and the messages about the objects spawned since: its snapshot may predate
    /// them and broadcasts do not reach it yet. Sent, in order, when it is caught up.
    join_gap: Vec<Vec<u8>>,
    /// Ids spawned (and still there) in `join_gap`.
    gap_ids: HashSet<i16>,
    /// Peers that have been sent their world sync (code 85); world traffic waits for it.
    pub wsync_sent: HashSet<u16>,
    /// Peers that left (kmp), for the main thread's per-peer teardown.
    pub left_queue: VecDeque<u16>,
    pub st: NpStats,
    // client
    pub my_slot: Option<u8>,
    /// Client: the host's player cap (sizes the client id windows).
    pub cap: u16,
    pub puppet_queue: VecDeque<(u8, i16, f32)>,
    /// Client in a slot >= 2: its own horse has its own id now ([`own_horse`], once a session),
    /// and the id it had, which is player 2's horse's, until that puppet takes it.
    pub own_horse_done: bool,
    /// Client: the host has counted this game caught up (its second HELLO), skin select included.
    pub in_play: bool,
    pub p2_horse: Option<i16>,
    /// Client: (slot, MonarchType) skins to apply to puppets.
    pub skin_queue: VecDeque<(u8, i32)>,
    /// Client: slots whose puppet must go.
    pub gone_queue: VecDeque<u8>,
    /// Client: the host said game over (OP_LOSE), for the main thread.
    pub lose_pending: bool,
    /// Host: slots whose wallet counts go out again (a peer's puppet of them became ready, so it
    /// missed every earlier count).
    pub wallet_resend: VecDeque<u8>,
}

impl NpNet {
    pub fn recipients(&self, scope: Scope) -> Vec<u16> {
        let mut v: Vec<u16> = match scope {
            Scope::Only(p) => self.admitted.contains(&p).then_some(p).into_iter().collect(),
            Scope::Bcast if self.caught.is_empty() => self.joining.into_iter().collect(),
            Scope::Bcast => self.caught.iter().copied().collect(),
            Scope::All => self.admitted.iter().copied().collect(),
        };
        v.sort_unstable();
        v
    }

    /// Lowest free client slot. Slot 1 (the real P2) is offered again once its peer left.
    fn free_slot(&self, cap: u16) -> Option<u8> {
        let top = (cap.saturating_sub(1)).min(MAX_SLOT as u16) as u8;
        (1..=top).find(|s| !self.slots.values().any(|x| x == s))
    }

    /// `m` as peer `p` must see it, or None when it has to wait for a puppet: a message about a
    /// monarch is then held, not lost. A wallet pickup comes as "coin N is taken" on the coin
    /// plus "monarch M takes coin N" on the monarch; a peer that got only the first kept a
    /// frozen coin (live 3-player run: another player stood on coins while it joined).
    fn rewrite_or_hold(&mut self, p: u16, m: &[u8]) -> Option<Vec<u8>> {
        let slot = self.slots.get(&p).copied().unwrap_or(1);
        if let Some(v) = rewrite_for(slot, self.ready.get(&p), m) {
            return Some(self.supersede(p, v));
        }
        self.st.relay_held += 1;
        let host = i16::from_le_bytes([m[1], m[2]]);
        // Only monarchs are announced and reported READY; the rest of a block (its steed) is
        // driven by the puppet itself.
        if !self.caught.contains(&p) || !block_owner(host).is_some_and(|o| monarch_id(o) == host) {
            return None;
        }
        let w = sigma(slot, host);
        let mut v = m.to_vec();
        v[1..3].copy_from_slice(&w.to_le_bytes());
        self.held_since.entry((p, w)).or_insert_with(tick_ms);
        let q = self.held.entry((p, w)).or_default();
        if m.get(3) == Some(&FN_MONARCH_POS) {
            q.retain(|x| x[3] != FN_MONARCH_POS);
        }
        if q.len() >= HOLD_MAX {
            if let Some(i) = q.iter().position(|x| suck_coin(x).is_none()) {
                q.remove(i);
            }
        }
        q.push(v);
        None
    }

    /// A spawn or despawn of coin N makes a held pickup of N stale: flushed later, it would
    /// collect the new coin under that id. Before a spawn the peer's old copy goes first, so the
    /// result may be two messages; [`push_msg`] splits them.
    fn supersede(&mut self, p: u16, m: Vec<u8>) -> Vec<u8> {
        let Some(id) = pool_id(&m) else { return m };
        let mut hit = false;
        for ((q, _), v) in self.held.iter_mut() {
            if *q == p {
                let n = v.len();
                v.retain(|x| suck_coin(x) != Some(id));
                hit |= v.len() != n;
            }
        }
        if hit && m[0] == 111 {
            let mut two = despawn_msg(id);
            two.extend_from_slice(&m);
            return two;
        }
        m
    }

    /// Held queues whose puppet never came: their pickups as despawns, (recipient, message).
    fn expire_held(&mut self, now: u64) -> Vec<(u16, Vec<u8>)> {
        let old: Vec<(u16, i16)> = self.held_since.iter().filter(|(_, t)| now.saturating_sub(**t) > HOLD_EXPIRE_MS).map(|(k, _)| *k).collect();
        let mut out = Vec::new();
        for k in old {
            self.held_since.remove(&k);
            let q = self.held.remove(&k).unwrap_or_default();
            out.extend(q.iter().filter_map(|m| suck_coin(m)).map(|c| (k.0, despawn_msg(c))));
        }
        out
    }

    /// Host: `id` lies in the window of a connected client other than slot `slot`.
    fn owned_by_other(&self, slot: u8, id: i16) -> bool {
        let cap = self.cap_or_default();
        id >= 16000
            && self.slots.values().any(|&s| {
                let (a, b) = id_window(s, cap);
                s != slot && id >= a && id <= b
            })
    }

    /// Takes the messages held for a puppet that is now READY.
    fn take_held(&mut self, p: u16, w: i16) -> Vec<Vec<u8>> {
        self.held_since.remove(&(p, w));
        self.held.remove(&(p, w)).unwrap_or_default()
    }

    /// Keeps one broadcast message for the joiner if it is about an object spawned or despawned
    /// since its world sync. True = kept: the joiner must not get it now (with nobody else caught
    /// up a broadcast would go straight to it, into a world it has not built yet).
    fn gap_take(&mut self, m: &[u8]) -> bool {
        if !self.joining.is_some_and(|j| self.wsync_sent.contains(&j)) {
            return false;
        }
        let n = self.join_gap.len();
        match (m.first(), pool_id(m)) {
            (Some(111), Some(id)) if n < 4 * GAP_MAX => {
                self.gap_ids.insert(id);
            }
            (Some(112), Some(id)) if n < 4 * GAP_MAX => {
                self.gap_ids.remove(&id);
            }
            (Some(100), _) if rd_i16(m, 1).is_some_and(|id| self.gap_ids.contains(&id)) => {
                if n >= GAP_MAX {
                    return true;
                }
            }
            _ => return false,
        }
        self.join_gap.push(m.to_vec());
        self.st.gap_msgs += 1;
        true
    }

    /// The joiner is caught up: the pool messages it missed. A replayed spawn follows a despawn
    /// of its id, because the snapshot may already hold that object.
    fn take_join_gap(&mut self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        self.gap_ids.clear();
        for m in std::mem::take(&mut self.join_gap) {
            if let (111, Some(id)) = (m[0], pool_id(&m)) {
                out.push(despawn_msg(id));
            }
            out.push(m);
        }
        out
    }

    /// The puppets of `slot` will never be READY for their peers (the player left): the coins it
    /// was collecting are taken out of their worlds instead. Returns (recipient, message).
    fn drop_held_for(&mut self, slot: u8) -> Vec<(u16, Vec<u8>)> {
        let slots = &self.slots;
        let mut out = Vec::new();
        self.held.retain(|(p, w), q| {
            let ps = slots.get(p).copied().unwrap_or(1);
            if block_owner(sigma(ps, *w)) != Some(slot) {
                return true;
            }
            out.extend(q.iter().filter_map(|m| suck_coin(m)).map(|c| (*p, despawn_msg(c))));
            false
        });
        let held = &self.held;
        self.held_since.retain(|k, _| held.contains_key(k));
        out
    }

    /// The player cap the id windows are cut for (host: config; client: from HELLO).
    fn cap_or_default(&self) -> u16 {
        if self.cap >= 2 {
            self.cap
        } else {
            crate::config_max_players()
        }
    }

    /// Network thread: forget a peer (kmp leave or timeout). Returns its slot if it had one.
    /// The main thread does the game-side teardown from `left_queue`.
    pub fn on_left(&mut self, peer: u16) -> Option<u8> {
        let slot = self.slots.get(&peer).copied();
        self.admit_queue.retain(|p| *p != peer);
        if slot.is_some() && self.admitted.contains(&peer) {
            self.left_queue.push_back(peer);
        } else {
            // Never admitted: nothing exists in the game for it yet.
            self.slots.remove(&peer);
        }
        self.st.leaves += 1;
        slot
    }

    /// Recipient filter for one message: world traffic waits for the joiner's world sync, and
    /// broadcast PLAYER_MODEL messages (about the real P2) reach only slot-1 clients.
    fn keep_for(&mut self, p: u16, code: u8, scope: Scope) -> bool {
        if code == 85 {
            // A new snapshot: what was kept before it (or for a joiner that gave up) is in it.
            if self.wsync_sent.insert(p) {
                self.join_gap.clear();
                self.gap_ids.clear();
                GAP_OPEN.store(true, Ordering::Release);
            }
            return true;
        }
        if self.joining == Some(p) && !self.wsync_sent.contains(&p) && matches!(code, 90 | 100 | 110 | 111 | 112) {
            self.st.held_prewsync += 1;
            return false;
        }
        if code == 43 && scope == Scope::Bcast && self.slots.get(&p).copied().unwrap_or(1) >= 2 {
            self.st.p2model_filtered += 1;
            return false;
        }
        true
    }

    /// Network thread: a kmp peer's bare STEAM_CONNECT. Returns true if it is the first peer
    /// (vanilla accept path), false if it was queued for admission (or refused).
    pub fn on_connect(&mut self, peer: u16, cap: u16) -> Option<bool> {
        if self.first.is_none() {
            self.first = Some(peer);
            self.wsync_sent.remove(&peer);
            self.slots.insert(peer, 1);
            self.admitted.insert(peer);
            self.joining = Some(peer);
            ROUTING.store(true, Ordering::Release);
            return Some(true);
        }
        if self.slots.contains_key(&peer) {
            return None;
        }
        let s = self.free_slot(cap)?;
        self.slots.insert(peer, s);
        self.admit_queue.push_back(peer);
        Some(false)
    }

    /// Network thread: relay a caught-up peer's own-object CRPCs (monarch position and the rest
    /// of its id block) to the other caught-up peers. Returns (recipient, packet).
    pub fn relay(&mut self, from: u16, data: &[u8]) -> Vec<(u16, Vec<u8>)> {
        let Some(&fslot) = self.slots.get(&from) else { return vec![] };
        if !self.admitted.contains(&from) {
            return vec![];
        }
        let (spans, complete) = walk(data);
        if !complete {
            self.st.partial_walks += 1;
        }
        let mut per: HashMap<u16, Vec<Vec<u8>>> = HashMap::new();
        for (o, l) in spans {
            let m = &data[o..o + l];
            if m[0] == 111 || m[0] == 112 {
                // A pooled object the client made (a dropped coin): the host learns it from this
                // message and broadcasts its later CRPCs under the client's id, but vanilla never
                // tells another client it exists. Client ids are disjoint per client (id windows),
                // so the spawn/despawn goes to the other clients unchanged.
                let off = if m[0] == 111 { 3 } else { 1 };
                let id = i16::from_le_bytes([m[off], m[off + 1]]);
                if id < 15000 {
                    // A host object (a coin the client picked up): the host despawns it and
                    // tells everyone itself.
                    continue;
                }
                let (a, b) = id_window(fslot, self.cap_or_default());
                if id < a || id > b {
                    self.st.id_window_violations += 1;
                    if m[0] == 111 && self.st.id_window_violations <= 5 {
                        warn!("np: slot {fslot} made a pooled object under id {id}, outside its window {a}..={b}; not relayed");
                    }
                    continue;
                }
                if m[0] == 111 {
                    note_client_drop(fslot, id);
                }
                for p in self.caught.iter().copied().collect::<Vec<_>>() {
                    if p != from {
                        let v = self.supersede(p, m.to_vec());
                        push_msg(per.entry(p).or_default(), v);
                        self.st.relayed_pool += 1;
                    }
                }
                if self.joining != Some(from) {
                    self.gap_take(m);
                }
                continue;
            }
            if m[0] != 100 {
                continue;
            }
            let host = sigma(fslot, i16::from_le_bytes([m[1], m[2]]));
            if block_owner(host) != Some(fslot) {
                continue;
            }
            let mut hm = m.to_vec();
            hm[1..3].copy_from_slice(&host.to_le_bytes());
            for p in self.caught.iter().copied().collect::<Vec<_>>() {
                if p == from {
                    continue;
                }
                if let Some(v) = self.rewrite_or_hold(p, &hm) {
                    push_msg(per.entry(p).or_default(), v);
                    self.st.relayed_msgs += 1;
                }
            }
        }
        let mut out: Vec<(u16, Vec<u8>)> = per.into_iter().map(|(p, msgs)| (p, assemble(&msgs))).collect();
        out.sort_by_key(|x| x.0);
        out
    }
}

/// Host: a joiner is between its world sync and its catch-up. The game announces no object it
/// spawns then (`Pool.AttemptSpawnSync` sends only to a client that has caught up, and the spawns
/// it does keep wait for a replay that never runs, N-PLAYER section 1.3): live, a first joiner
/// never saw a Troll and an archer of the wave that came in with it. With another client in, only
/// what is spawned inside the joiner's own join scope is lost that way. [`WorldSend`] makes the
/// game send all of them, and [`NpNet::gap_take`] keeps them for the joiner.
static GAP_OPEN: AtomicBool = AtomicBool::new(false);
/// Host routing on (a first peer exists). Read on hot paths.
pub static ROUTING: AtomicBool = AtomicBool::new(false);
/// Host: at least one peer is caught up (the flag getters may answer for it).
static ANY_CAUGHT: AtomicBool = AtomicBool::new(false);
/// Host: peer of the packet the game read last (set in ReadP2PPacket, used by Receive).
pub static LAST_READ_PEER: AtomicU16 = AtomicU16::new(0);

// ------------------------------------------------------------------ main-thread context

#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    pub peer: u16,
    pub slot: u8,
    pub join: bool,
    /// Every send made inside goes to `peer` only (replies such as its own PLAYER_MODEL).
    pub reply: bool,
}

thread_local! {
    static RECV_DEPTH: Cell<u32> = const { Cell::new(0) };
    static CTX: RefCell<Vec<Ctx>> = const { RefCell::new(Vec::new()) };
    static BYPASS: Cell<u8> = const { Cell::new(0) };
}
static SWAP_DEPTH: AtomicUsize = AtomicUsize::new(0);
/// The real P2 (`Kingdom.playerTwo` outside any swap), for the per-tick invariant.
static REAL_P2: AtomicUsize = AtomicUsize::new(0);
static OFF_P2: AtomicUsize = AtomicUsize::new(0);

fn ctx_top() -> Option<Ctx> {
    CTX.with(|c| c.borrow().last().copied())
}

fn in_join_scope() -> bool {
    ctx_top().is_some_and(|c| c.join)
}

pub fn scope_for(code: u8) -> Scope {
    match ctx_top() {
        Some(c) if c.join || c.reply => Scope::Only(c.peer),
        Some(c) if code == 31 => Scope::Only(c.peer),
        _ if code == 30 => Scope::All,
        _ => Scope::Bcast,
    }
}

struct Tok {
    swap: Option<(Ptr, usize, Ptr)>,
}

/// Pushes a context and, for a slot >= 2 peer, swaps `Kingdom.playerTwo` to its monarch.
unsafe fn enter(rt: &Runtime, ctx: Ctx, pk: Option<Ptr>) -> Tok {
    CTX.with(|c| c.borrow_mut().push(ctx));
    let mut tok = Tok { swap: None };
    if let (Some(pk), Some(k)) = (pk, kingdom(rt)) {
        if let Some(addr) = p2_addr(rt, k) {
            let orig = *(addr as *const Ptr);
            rt.set_ref_field(k, addr, pk);
            SWAP_DEPTH.fetch_add(1, Ordering::AcqRel);
            tok.swap = Some((k, addr, orig));
        }
    }
    tok
}

unsafe fn leave(rt: &Runtime, tok: Tok) {
    if let Some((k, addr, orig)) = tok.swap {
        rt.set_ref_field(k, addr, orig);
        SWAP_DEPTH.fetch_sub(1, Ordering::AcqRel);
    }
    CTX.with(|c| {
        c.borrow_mut().pop();
    });
}

/// Leaves the scope when dropped, so a panic (or a foreign unwind) between `enter` and the end of
/// the scoped call can never leave `playerTwo` swapped or a context pushed: the per-tick
/// invariant only repairs `playerTwo` while `SWAP_DEPTH` is 0, so a leaked swap would never heal.
struct ScopeGuard<'a> {
    rt: &'a Runtime,
    tok: Option<Tok>,
}

impl Drop for ScopeGuard<'_> {
    fn drop(&mut self) {
        BYPASS.with(|b| b.set(0));
        if let Some(t) = self.tok.take() {
            unsafe { leave(self.rt, t) };
        }
    }
}

unsafe fn enter_guard(rt: &Runtime, ctx: Ctx, pk: Option<Ptr>) -> ScopeGuard<'_> {
    ScopeGuard { rt, tok: Some(enter(rt, ctx, pk)) }
}

unsafe fn p2_addr(rt: &Runtime, kingdom: Ptr) -> Option<usize> {
    let off = OFF_P2.load(Ordering::Relaxed);
    if off != 0 {
        return Some(kingdom as usize + off);
    }
    let a = field_addr(rt, kingdom, "playerTwo")?;
    OFF_P2.store(a - kingdom as usize, Ordering::Relaxed);
    Some(a)
}

fn take_bypass(id: u8) -> bool {
    BYPASS.with(|b| {
        if b.get() == id {
            b.set(0);
            true
        } else {
            false
        }
    })
}

// ------------------------------------------------------------------ host monarchs (Pk) and puppets

/// Host: slot -> Pk (Player component), plus its GC handle.
static PK: Mutex<Vec<(u8, usize, usize)>> = Mutex::new(Vec::new());
/// Client: (global slot, wire id, Player component, GC handle).
static PUPPETS: Mutex<Vec<(u8, i16, usize, usize)>> = Mutex::new(Vec::new());

pub(crate) fn pk_of(slot: u8) -> Option<Ptr> {
    lock(&PK).iter().find(|x| x.0 == slot).map(|x| x.1 as Ptr)
}

/// Host: every Pk by slot (M6 rules count them as monarchs).
pub fn pk_list() -> Vec<(u8, Ptr)> {
    lock(&PK).iter().map(|x| (x.0, x.1 as Ptr)).collect()
}

/// Every monarch this instance shows, by global slot, with whether it is this instance's own:
/// host (or solo) = P1 local, then P2 for slot 1 and the Pk monarch for slot 2+ of each
/// caught-up client; client = the host's P1, its own P2 (local, at its slot) and every puppet.
pub unsafe fn seen_monarchs(rt: &Runtime) -> Vec<crate::players::SeenPlayer> {
    use crate::players::SeenPlayer;
    let (host, my_slot, caught) = {
        let g = lock(&NET);
        match g.as_ref() {
            Some(n) => {
                let host = matches!(n.sess, Sess::Host(_));
                let mut c: Vec<u8> = if host { n.np.caught.iter().filter_map(|p| n.np.slots.get(p).copied()).collect() } else { Vec::new() };
                c.sort_unstable();
                (host, n.np.my_slot, c)
            }
            None => (true, None, Vec::new()),
        }
    };
    let mut v = Vec::new();
    let mut add = |slot: u8, p: Option<Ptr>, local: bool| {
        if let Some(p) = p.filter(|p| crate::overlay::alive(rt, *p)) {
            v.push(SeenPlayer { slot, monarch: p as usize, local });
        }
    };
    if host {
        add(0, player(rt, false), true);
        let pk = pk_list();
        for s in caught {
            let m = if s == 1 { player(rt, true) } else { pk.iter().find(|x| x.0 == s).map(|x| x.1) };
            add(s, m, false);
        }
    } else {
        add(0, player(rt, false), false);
        add(my_slot.unwrap_or(1), player(rt, true), true);
        let pp: Vec<(u8, usize)> = lock(&PUPPETS).iter().map(|x| (x.0, x.2)).collect();
        for (s, p) in pp {
            add(s, Some(p as Ptr), false);
        }
    }
    v
}

/// Whether a monarch is one of ours (Pk on the host, a puppet on a client), not the game's own.
pub(crate) fn is_clone(p: Ptr) -> bool {
    lock(&PK).iter().any(|x| x.1 == p as usize) || lock(&PUPPETS).iter().any(|x| x.2 == p as usize)
}

/// Host: every monarch there is, also one nobody plays now (P2 hidden after its player left) or
/// whose player is still joining.
pub(crate) unsafe fn host_monarchs(rt: &Runtime) -> Vec<Ptr> {
    let own = [player(rt, false), player(rt, true)].into_iter().flatten();
    own.chain(pk_list().into_iter().map(|x| x.1)).filter(|p| crate::overlay::alive(rt, *p)).collect()
}

/// The global slot of a monarch on the host: a clone's own, else the game's player number.
pub(crate) unsafe fn rider_slot(rt: &Runtime, p: Ptr) -> i32 {
    let pk = lock(&PK).iter().find(|x| x.1 == p as usize).map(|x| x.0 as i32);
    pk.or_else(|| rt.get_field::<i32>(p, "playerId")).unwrap_or(0)
}

/// Host: the global slot of a peer.
pub(crate) fn slot_of(peer: u16) -> Option<u8> {
    lock(&NET).as_ref().and_then(|n| n.np.slots.get(&peer).copied())
}

/// Host: global slot -> player name, of every peer that has a slot.
pub(crate) fn slot_names() -> std::collections::BTreeMap<u8, String> {
    let names = crate::modnet::peer_names();
    lock(&NET).as_ref().map(|n| n.np.slots.iter().filter_map(|(p, s)| Some((*s, names.get(p)?.clone()))).collect()).unwrap_or_default()
}

pub(crate) unsafe fn unity_class(rt: &Runtime, name: &str) -> Option<Ptr> {
    rt.class("UnityEngine.CoreModule.dll", "UnityEngine", name)
}

/// `Object.Instantiate(Object)` (the non-generic overload).
pub(crate) unsafe fn instantiate(rt: &Runtime, obj: Ptr) -> Result<Ptr, String> {
    let k = unity_class(rt, "Object").ok_or("UnityEngine.Object not found")?;
    let m = rt
        .methods_named(k, "Instantiate", 1)
        .into_iter()
        .find(|m| !(rt.api.il2cpp_method_is_generic)(*m))
        .ok_or("Object.Instantiate(Object) not found")?;
    let r = rt.invoke(m, std::ptr::null_mut(), &mut [obj])?;
    (!r.is_null()).then_some(r).ok_or_else(|| "Instantiate returned null".into())
}

pub(crate) unsafe fn component(rt: &Runtime, go: Ptr, image: &str, ns: &str, class: &str, children: bool) -> Result<Ptr, String> {
    let k = rt.class(image, ns, class).ok_or_else(|| format!("{class} not found"))?;
    let t = rt.type_object(k).ok_or("type object")?;
    let r = if children {
        let mut inactive: u8 = 1;
        invoke_inst(rt, go, "GetComponentInChildren", &mut [t, &mut inactive as *mut u8 as *mut c_void])?
    } else {
        invoke_inst(rt, go, "GetComponent", &mut [t])?
    };
    (!r.is_null()).then_some(r).ok_or_else(|| format!("{class} component missing"))
}

pub(crate) unsafe fn components_in_children(rt: &Runtime, go: Ptr, class: &str) -> Vec<Ptr> {
    let Some(k) = rt.class(ACS, "", class) else { return vec![] };
    let Some(t) = rt.type_object(k) else { return vec![] };
    let mut inactive: u8 = 1;
    let Ok(arr) = invoke_inst(rt, go, "GetComponentsInChildren", &mut [t, &mut inactive as *mut u8 as *mut c_void]) else { return vec![] };
    if arr.is_null() {
        return vec![];
    }
    let n = (rt.api.il2cpp_array_length)(arr) as usize;
    (0..n.min(64)).map(|i| *((arr as usize + 0x20 + i * 8) as *const Ptr)).filter(|p| !p.is_null()).collect()
}

unsafe fn go_name(rt: &Runtime, obj: Ptr) -> String {
    invoke_inst(rt, obj, "get_name", &mut []).ok().and_then(|s| rt.read_string(s)).unwrap_or_default()
}

/// The Dynamic net id a component's GameObject is registered under
/// (`GetHeaderFromDynamicObject(go, tolerate)`), or None.
pub(crate) unsafe fn net_id_of(rt: &Runtime, comp: Ptr) -> Option<i16> {
    let go = invoke_inst(rt, comp, "get_gameObject", &mut []).ok().filter(|p| !p.is_null())?;
    let mut tolerate: u8 = 1;
    let h = invoke_inst(rt, postbox(rt)?, "GetHeaderFromDynamicObject", &mut [go, &mut tolerate as *mut u8 as *mut c_void]).ok().filter(|p| !p.is_null())?;
    invoke_inst(rt, h, "get_NetID", &mut []).ok().and_then(|b| rt.unbox::<i16>(b))
}

/// `RegisterObject(go, id, Dynamic)` of a component's GameObject.
pub(crate) unsafe fn register(rt: &Runtime, comp: Ptr, id: i16) -> Result<(), String> {
    let go = invoke_inst(rt, comp, "get_gameObject", &mut [])?;
    let (mut id, mut ty) = (id, 1i32);
    let h = invoke_inst(rt, postbox(rt).ok_or("no postbox")?, "RegisterObject", &mut [go, &mut id as *mut i16 as *mut c_void, &mut ty as *mut i32 as *mut c_void])?;
    // Refused without an exception: the id is taken, or the object's parts still hold a header.
    (!h.is_null()).then_some(()).ok_or_else(|| format!("the game did not register it under {id}"))
}

/// Gives a registered component's GameObject another Dynamic net id, with the game's own call for
/// it (`HandleHostReclamation`). Taking it out and registering it again does not work: its parts
/// keep the old header and the game then registers nothing.
pub(crate) unsafe fn rename(rt: &Runtime, comp: Ptr, to: i16) -> Result<i16, String> {
    let was = net_id_of(rt, comp).ok_or("it is not registered")?;
    if was == to {
        return Ok(was);
    }
    if object_for_id(rt, to).is_some() {
        return Err(format!("net id {to} is taken"));
    }
    let (mut ty, mut host, mut client) = (1i32, to, was);
    invoke_inst(rt, postbox(rt).ok_or("no postbox")?, "HandleHostReclamation", &mut [&mut ty as *mut i32 as *mut c_void, &mut host as *mut i16 as *mut c_void, &mut client as *mut i16 as *mut c_void])?;
    if net_id_of(rt, comp) != Some(to) {
        return Err(format!("the game did not move it from {was} to {to}"));
    }
    Ok(was)
}

/// Takes a component's GameObject out of the net id table, whatever id it has.
pub(crate) unsafe fn deregister(rt: &Runtime, comp: Ptr) -> Option<i16> {
    let id = net_id_of(rt, comp)?;
    let go = invoke_inst(rt, comp, "get_gameObject", &mut []).ok()?;
    let (mut i, mut ty) = (id, 1i32);
    invoke_inst(rt, postbox(rt)?, "DeregisterObject", &mut [go, &mut i as *mut i16 as *mut c_void, &mut ty as *mut i32 as *mut c_void]).ok()?;
    Some(id)
}

unsafe fn postbox(rt: &Runtime) -> Option<Ptr> {
    rt.call_static(ACS, "", "NetworkPostbox", "get_Instance", &mut []).ok().filter(|p| !p.is_null())
}

/// `NetworkPostbox.GetObjectFromID(id, Dynamic)`.
pub(crate) unsafe fn object_for_id(rt: &Runtime, id: i16) -> Option<Ptr> {
    let pb = postbox(rt)?;
    let mut sid = id;
    let mut ty: i32 = 1;
    invoke_inst(rt, pb, "GetObjectFromID", &mut [&mut sid as *mut i16 as *mut c_void, &mut ty as *mut i32 as *mut c_void]).ok().filter(|p| !p.is_null())
}

unsafe fn set_x(rt: &Runtime, comp: Ptr, x: f32) -> Result<(), String> {
    let tr = invoke_inst(rt, comp, "get_transform", &mut [])?;
    let boxed = invoke_inst(rt, tr, "get_position", &mut [])?;
    let mut v = rt.unbox::<[f32; 3]>(boxed).ok_or("position")?;
    v[0] = x;
    invoke_inst(rt, tr, "set_position", &mut [v.as_mut_ptr() as *mut c_void]).map(|_| ())
}

/// Clones `src`'s monarch GameObject and makes the clone a remote-driven monarch registered under
/// `id`. Used for Pk on the host (player id 1, "P2-class") and for puppets on clients (id >= 2).
unsafe fn clone_monarch(rt: &Runtime, src: Ptr, player_id: i32, id: i16, horse: Option<i16>, name: &str, x: Option<f32>) -> Result<Ptr, String> {
    let go = invoke_inst(rt, src, "get_gameObject", &mut [])?;
    let before = object_for_id(rt, P2_BLOCK[0]);
    let clone_go = instantiate(rt, go)?;
    let p = component(rt, clone_go, ACS, "", "Player", false)?;
    let nm = rt.new_string(name);
    let _ = invoke_inst(rt, clone_go, "set_name", &mut [nm]);
    if let Some(a) = field_addr(rt, p, "playerId") {
        *(a as *mut i32) = player_id;
    }
    set_bool(rt, p, "hasLocalAuthority", false);
    // `Player._steed` is not serialized, so Instantiate leaves it null in the clone even though
    // the ridden horse came along as a child; Player.Update, OverrideActionState (from
    // PositionSync) and the coat-of-arms handler all dereference it. Point it at the cloned horse.
    let steeds = components_in_children(rt, clone_go, "Steed");
    match (steeds.first(), field_addr(rt, p, "_steed")) {
        (Some(&st), Some(addr)) if steeds.len() == 1 => {
            rt.set_ref_field(p, addr, st);
            info!("np: {name}: _steed -> cloned '{}'", go_name(rt, invoke_inst(rt, st, "get_gameObject", &mut []).unwrap_or(std::ptr::null_mut())));
        }
        _ => warn!("np: {name}: {} Steed component(s) in the clone; _steed left as is", steeds.len()),
    }
    // Out of the island save and the world-sync stream (probe answered live: without this the
    // world sync serialized Pk and its Player.GetAppearance threw). Persistent unregisters itself
    // in OnDisable/OnDestroy; DestroyImmediate runs them now.
    // The horse keeps its own: the game switches it off on a ridden steed and needs it when the
    // horse is let go and somebody else gets on it (`Steed.SetMode` threw without one).
    let mut gone = 0;
    if let Some(m) = unity_class(rt, "Object").and_then(|k| rt.method(k, "DestroyImmediate", 1)) {
        let go_of = |c: Ptr| invoke_inst(rt, c, "get_gameObject", &mut []).ok();
        let horses: Vec<Option<Ptr>> = steeds.iter().map(|s| go_of(*s)).collect();
        for c in components_in_children(rt, clone_go, "Persistent").into_iter().filter(|c| !horses.contains(&go_of(*c))) {
            match rt.invoke(m, std::ptr::null_mut(), &mut [c]) {
                Ok(_) => gone += 1,
                Err(e) => warn!("np: {name}: DestroyImmediate(Persistent) failed: {e}"),
            }
        }
    }
    info!("np: {name}: removed {gone} Persistent component(s)");
    // Every PositionSync in the clone receives only; a child one (the cloned horse on the host)
    // is registered (`horse`, or the block's +1 id) so it is network-activated.
    let mut child_gos: Vec<Ptr> = Vec::new();
    for ps in components_in_children(rt, clone_go, "PositionSync") {
        let (mut send, mut rb) = (0u8, 1u8);
        if let Err(e) = invoke_inst(rt, ps, "SetLocalSyncState", &mut [&mut send as *mut u8 as *mut c_void, &mut rb as *mut u8 as *mut c_void]) {
            warn!("np: {name}: SetLocalSyncState failed: {e}");
        }
        if let Ok(g) = invoke_inst(rt, ps, "get_gameObject", &mut []) {
            if g != clone_go {
                child_gos.push(g);
            }
        }
    }
    let pb = postbox(rt).ok_or("NetworkPostbox.Instance is null")?;
    let mut sid = id;
    let mut ty: i32 = 1;
    invoke_inst(rt, pb, "RegisterObject", &mut [clone_go, &mut sid as *mut i16 as *mut c_void, &mut ty as *mut i32 as *mut c_void])?;
    let mut hid = horse.unwrap_or(id + 1);
    if child_gos.len() == 1 && object_for_id(rt, hid).is_some_and(|g| crate::overlay::alive(rt, g)) {
        // The horse that player left for another one is still out there under this id.
        info!("np: {name}: id {hid} is a free horse's; the clone's own horse has none");
    } else if child_gos.len() == 1 {
        let r = invoke_inst(rt, pb, "RegisterObject", &mut [child_gos[0], &mut hid as *mut i16 as *mut c_void, &mut ty as *mut i32 as *mut c_void]);
        info!("np: {name}: child PositionSync object '{}' registered as {hid}: {:?}", go_name(rt, child_gos[0]), r.map(|_| ()));
    } else if !child_gos.is_empty() {
        warn!("np: {name}: {} child PositionSync objects; none registered", child_gos.len());
    }
    if let Some(x) = x {
        let _ = set_x(rt, p, x);
    }
    // Probe (advisor item 8): the clone must not have taken over P2's registered id.
    let after = object_for_id(rt, P2_BLOCK[0]);
    let mine = object_for_id(rt, id);
    info!(
        "np: cloned {} -> '{name}' (player id {player_id}, net id {id}); id 901 object unchanged={} ; id {id} -> clone={}",
        rt.class_name_of(src),
        before == after,
        mine == Some(clone_go)
    );
    Ok(p)
}

unsafe fn host_x(rt: &Runtime, slot: u8) -> Option<f32> {
    match slot {
        0 => player(rt, false).and_then(|p| pos_x(rt, p)),
        1 => player(rt, true).and_then(|p| pos_x(rt, p)),
        s => pk_of(s).and_then(|p| pos_x(rt, p)),
    }
}

// ------------------------------------------------------------------ hooks

macro_rules! tramp {
    ($slot:ident, $ty:ty) => {
        std::mem::transmute::<usize, $ty>($slot.load(Ordering::Acquire))
    };
}

static T_RECEIVE: AtomicUsize = AtomicUsize::new(0);
static T_CATCHUP: AtomicUsize = AtomicUsize::new(0);
static T_WSYNC: AtomicUsize = AtomicUsize::new(0);
static T_CRPC: AtomicUsize = AtomicUsize::new(0);
static T_PRESENT: AtomicUsize = AtomicUsize::new(0);
static T_CAUGHT: AtomicUsize = AtomicUsize::new(0);
static T_P2STATE: AtomicUsize = AtomicUsize::new(0);
static T_FINAL: AtomicUsize = AtomicUsize::new(0);
static M_RECEIVE: AtomicUsize = AtomicUsize::new(0);
static T_READER: AtomicUsize = AtomicUsize::new(0);
/// `NetworkReader._reader.m_Context.m_ReadByteIndex`, from the object.
static OFF_READ_POS: AtomicUsize = AtomicUsize::new(0);
/// Packets whose dispatch went on behind a message that threw, and messages lost all the same.
pub static C_PKT_RESUMED: AtomicU64 = AtomicU64::new(0);
pub static C_MSGS_LOST: AtomicU64 = AtomicU64::new(0);
thread_local! {
    /// Where [`dispatch_all`] wants the next packet's `NetworkReader` (its own stack slot, so the
    /// game's garbage collector, which scans stacks, keeps the object).
    static READER: Cell<*mut Ptr> = const { Cell::new(std::ptr::null_mut()) };
}
type ReaderCtorFn = unsafe extern "C-unwind" fn(Ptr, Ptr, i32, *const c_void);

/// `NetworkReader(ref byte[], int)`: made by `SteamNetworkConnection.Receive` only, one a packet.
unsafe extern "C-unwind" fn h_reader(this: Ptr, buf: Ptr, n: i32, mi: *const c_void) {
    let slot = READER.with(|r| r.replace(std::ptr::null_mut()));
    if !slot.is_null() {
        std::ptr::write_volatile(slot, this);
    }
    tramp!(T_READER, ReaderCtorFn)(this, buf, n, mi)
}

/// Receive's whole loop runs inside one call, so a managed exception in one message cost every
/// message behind it in the packet: live (run-1797107078) a call on an object the game had
/// already destroyed threw, and the spawn of a Troll a few messages later was never seen by that
/// client. Runs `once` (Receive on `bytes`), and after each exception again on what is left
/// behind the message that threw. The buffer is the connection's own receive buffer.
unsafe fn dispatch_all(bytes: Ptr, n: i32, mut once: impl FnMut(i32) -> bool) {
    let mut n = n;
    loop {
        let mut reader: Ptr = std::ptr::null_mut();
        READER.with(|r| r.set(&mut reader));
        let threw = once(n);
        READER.with(|r| r.set(std::ptr::null_mut()));
        if !threw || n < 2 || bytes.is_null() {
            return;
        }
        let reader = std::ptr::read_volatile(&reader);
        let off = OFF_READ_POS.load(Ordering::Relaxed);
        let cap = (*((bytes as usize + 0x18) as *const usize)).min(n as usize);
        let data = std::slice::from_raw_parts_mut((bytes as usize + 0x20) as *mut u8, cap);
        let pos = if reader.is_null() || off == 0 { 0 } else { *((reader as usize + off) as *const i32) };
        match rest_after(data, pos.max(0) as usize) {
            // Always shorter: the message that threw is gone.
            Ok(Some(rest)) if pos > 2 && rest.len() < data.len() => {
                C_PKT_RESUMED.fetch_add(1, Ordering::Relaxed);
                let _ = catch_unwind(|| info!("np: packet of {} bytes goes on behind the message that threw (byte {pos}): {} left", data.len(), rest.len()));
                data[..rest.len()].copy_from_slice(&rest);
                n = rest.len() as i32;
            }
            Ok(None) => return,
            r => {
                let lost = r.err().unwrap_or(0);
                C_MSGS_LOST.fetch_add(lost.max(1) as u64, Ordering::Relaxed);
                let _ = catch_unwind(|| warn!("np: cannot tell where the next message starts (byte {pos} of {}): about {lost} message(s) lost", data.len()));
                return;
            }
        }
    }
}
static M_CATCHUP: AtomicUsize = AtomicUsize::new(0);
static M_WSYNC: AtomicUsize = AtomicUsize::new(0);
pub static INSTALLED: AtomicBool = AtomicBool::new(false);

const BY_RECEIVE: u8 = 1;
const BY_CATCHUP: u8 = 2;
const BY_WSYNC: u8 = 3;

pub static C_SWAPPED_DISPATCH: AtomicU64 = AtomicU64::new(0);
pub static C_SCOPED_DISPATCH: AtomicU64 = AtomicU64::new(0);
pub static C_DISPATCH_EXC: AtomicU64 = AtomicU64::new(0);
pub static C_CRPC_REMAP: AtomicU64 = AtomicU64::new(0);
pub static C_CRPC_DROP: AtomicU64 = AtomicU64::new(0);
pub static C_GETTER_OVERRIDE: AtomicU64 = AtomicU64::new(0);
pub static C_P2STATE_SKIP: AtomicU64 = AtomicU64::new(0);
pub static C_FINAL_CATCHUP: AtomicU64 = AtomicU64::new(0);
pub static C_INVARIANT: AtomicU64 = AtomicU64::new(0);
pub static C_REC_MISMATCH: AtomicU64 = AtomicU64::new(0);
pub static C_EXC_RELOGGED: AtomicU64 = AtomicU64::new(0);
pub static C_STALE_CUR: AtomicU64 = AtomicU64::new(0);
static LAST_EXC: Mutex<String> = Mutex::new(String::new());

type ReceiveFn = unsafe extern "C-unwind" fn(Ptr, Ptr, i32, *const c_void);
type MoveNextFn = unsafe extern "C-unwind" fn(Ptr, *const c_void) -> bool;
type CrpcFn = unsafe extern "C-unwind" fn(Ptr, i16, u8, *const c_void);
type StaticBoolFn = unsafe extern "C-unwind" fn(*const c_void) -> bool;
type P2StateFn = unsafe extern "C-unwind" fn(Ptr, bool, *const c_void);
type EnumFn = unsafe extern "C-unwind" fn(Ptr, *const c_void) -> Ptr;

/// The context (and swap target) for dispatching the packet the game just read.
fn receive_plan() -> Option<(Ctx, Option<Ptr>)> {
    if !ROUTING.load(Ordering::Acquire) {
        return None;
    }
    let peer = LAST_READ_PEER.load(Ordering::Acquire);
    let g = lock(&NET);
    let n = g.as_ref()?;
    if !matches!(n.sess, Sess::Host(_)) {
        return None;
    }
    let slot = *n.np.slots.get(&peer)?;
    let join = n.np.joining == Some(peer);
    drop(g);
    let pk = if slot >= 2 { Some(pk_of(slot)?) } else { None };
    Some((Ctx { peer, slot, join, reply: false }, pk))
}

/// The join scope for the joiner's catch-up / world-sync coroutines.
fn join_plan() -> Option<(Ctx, Option<Ptr>)> {
    if !ROUTING.load(Ordering::Acquire) {
        return None;
    }
    let g = lock(&NET);
    let n = g.as_ref()?;
    let peer = n.np.joining?;
    let slot = *n.np.slots.get(&peer)?;
    drop(g);
    let pk = if slot >= 2 { Some(pk_of(slot)?) } else { None };
    Some((Ctx { peer, slot, join: true, reply: false }, pk))
}

fn note_exc(e: &str) {
    C_DISPATCH_EXC.fetch_add(1, Ordering::Relaxed);
    *lock(&LAST_EXC) = e.to_string();
    warn!("np: managed exception during scoped dispatch (re-logged to Player.log): {e}");
}

/// Runs `method` on `this` through `il2cpp_runtime_invoke` (a managed exception comes back as a
/// value, so the swap is always undone) under `ctx`. The hook sees `bypass` and calls through.
unsafe fn scoped_invoke(rt: &Runtime, plan: (Ctx, Option<Ptr>), bypass: u8, method: Ptr, this: Ptr, args: &mut [*mut c_void]) -> Result<Ptr, String> {
    scoped_invoke_ex(rt, plan, bypass, method, this, args).map(|r| r.0)
}

/// [`scoped_invoke`], with whether the method threw.
unsafe fn scoped_invoke_ex(rt: &Runtime, plan: (Ctx, Option<Ptr>), bypass: u8, method: Ptr, this: Ptr, args: &mut [*mut c_void]) -> Result<(Ptr, bool), String> {
    let guard = match catch_unwind(AssertUnwindSafe(|| enter_guard(rt, plan.0, plan.1))) {
        Ok(g) => g,
        Err(_) => return Err("enter panicked".into()),
    };
    if plan.1.is_some() {
        C_SWAPPED_DISPATCH.fetch_add(1, Ordering::Relaxed);
    }
    C_SCOPED_DISPATCH.fetch_add(1, Ordering::Relaxed);
    BYPASS.with(|b| b.set(bypass));
    let r = rt.invoke_ex(method, this, args);
    // Clears BYPASS and leaves the scope (also on unwind).
    drop(guard);
    if let Err((e, exc)) = &r {
        let _ = catch_unwind(|| note_exc(e));
        // il2cpp_runtime_invoke swallowed it: hand it to Unity's logger as vanilla would have.
        if rt.log_exception(*exc) {
            C_EXC_RELOGGED.fetch_add(1, Ordering::Relaxed);
        }
    }
    let threw = r.is_err();
    Ok((r.unwrap_or(std::ptr::null_mut()), threw))
}

unsafe extern "C-unwind" fn h_receive(this: Ptr, bytes: Ptr, n: i32, mi: *const c_void) {
    // Marks "inside a received message" for the client pool-id check (any mode, any path).
    struct Depth;
    impl Drop for Depth {
        fn drop(&mut self) {
            RECV_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
        }
    }
    RECV_DEPTH.with(|d| d.set(d.get() + 1));
    let _depth = Depth;
    if take_bypass(BY_RECEIVE) {
        return tramp!(T_RECEIVE, ReceiveFn)(this, bytes, n, mi);
    }
    let plan = catch_unwind(receive_plan).ok().flatten();
    let m = M_RECEIVE.load(Ordering::Acquire) as Ptr;
    if let (Some(plan), Some(s), false) = (plan, crate::shared(), m.is_null()) {
        let mut entered = true;
        let mut first = true;
        dispatch_all(bytes, n, |mut nn| match scoped_invoke_ex(&s.rt, plan, BY_RECEIVE, m, this, &mut [bytes, &mut nn as *mut i32 as *mut c_void]) {
            Ok((_, threw)) => {
                first = false;
                threw
            }
            // Only the first run may fall back to the plain call below: after it the buffer holds
            // the rest of the packet, not `n` bytes of it.
            Err(_) => {
                entered = !first;
                false
            }
        });
        if entered {
            return;
        }
    }
    // Client: Receive runs inside the async UNetRouter.PollMessages, and one managed exception there
    // ends that task for good (no more reads, no batch flush, so no sends: the host times us out).
    // Run it through il2cpp_runtime_invoke so a throw costs the message that threw, not the session.
    let client = coop::CLIENT.load(Ordering::Acquire) && coop::session_active();
    if let (true, Some(s), false) = (client, crate::shared(), m.is_null()) {
        dispatch_all(bytes, n, |mut nn| {
            BYPASS.with(|b| b.set(BY_RECEIVE));
            let r = s.rt.invoke_ex(m, this, &mut [bytes, &mut nn as *mut i32 as *mut c_void]);
            BYPASS.with(|b| b.set(0));
            if let Err((e, exc)) = &r {
                C_CLIENT_RECV_EXC.fetch_add(1, Ordering::Relaxed);
                let _ = catch_unwind(|| note_exc(e));
                if s.rt.log_exception(*exc) {
                    C_EXC_RELOGGED.fetch_add(1, Ordering::Relaxed);
                }
            }
            r.is_err()
        });
        return;
    }
    tramp!(T_RECEIVE, ReceiveFn)(this, bytes, n, mi)
}

/// Client: managed exceptions caught around Receive (each would have ended the poll loop).
pub static C_CLIENT_RECV_EXC: AtomicU64 = AtomicU64::new(0);

unsafe fn movenext_scoped(this: Ptr, mi: *const c_void, by: u8, t: &AtomicUsize, m: &AtomicUsize) -> bool {
    let tr = std::mem::transmute::<usize, MoveNextFn>(t.load(Ordering::Acquire));
    if take_bypass(by) {
        return tr(this, mi);
    }
    let plan = catch_unwind(join_plan).ok().flatten();
    let mp = m.load(Ordering::Acquire) as Ptr;
    if let (Some(plan), Some(s), false) = (plan, crate::shared(), mp.is_null()) {
        if let Ok(r) = scoped_invoke(&s.rt, plan, by, mp, this, &mut []) {
            return s.rt.unbox::<u8>(r).map(|v| v != 0).unwrap_or(false);
        }
    }
    tr(this, mi)
}

unsafe extern "C-unwind" fn h_catchup_next(this: Ptr, mi: *const c_void) -> bool {
    let r = movenext_scoped(this, mi, BY_CATCHUP, &T_CATCHUP, &M_CATCHUP);
    // Edge: the coroutine sets host_hasClientCaughtUp right before Server_OnClientCaughtUp.
    // Checked by the outer call only (no context left), so the swap is already undone.
    let _ = catch_unwind(|| {
        if ctx_top().is_some() {
            return;
        }
        if let Some(s) = crate::shared() {
            check_caught_up(&s.rt);
        }
    });
    r
}

unsafe extern "C-unwind" fn h_wsync_next(this: Ptr, mi: *const c_void) -> bool {
    movenext_scoped(this, mi, BY_WSYNC, &T_WSYNC, &M_WSYNC)
}

/// `NetworkPostbox.RecvCRPCDynamic(objectID, functionID)` under a peer context: sigma remap.
unsafe extern "C-unwind" fn h_crpc(this: Ptr, id: i16, f: u8, mi: *const c_void) {
    let r = catch_unwind(|| {
        let c = ctx_top()?;
        // A CRPC on another client's object (its relayed coin, simulated as a copy here) is an
        // echo: that client owns the object and drives it. Dropped, not dispatched.
        if id >= 16000 && !check_window(c.slot, id) {
            return Some(None);
        }
        let host = sigma(c.slot, id);
        match block_owner(host) {
            // A peer may only drive its own block (its view of another player is a puppet).
            Some(s) if s != c.slot => Some(None),
            _ => Some(Some(host)),
        }
    });
    match r {
        Ok(Some(None)) => {
            C_CRPC_DROP.fetch_add(1, Ordering::Relaxed);
        }
        Ok(Some(Some(h))) => {
            if h != id {
                C_CRPC_REMAP.fetch_add(1, Ordering::Relaxed);
            }
            tramp!(T_CRPC, CrpcFn)(this, h, f, mi)
        }
        _ => tramp!(T_CRPC, CrpcFn)(this, id, f, mi),
    }
}

/// Host: a client-range id from slot `slot` must lie in that slot's window (all clients run the
/// mod and reseed their counters); anything else is counted and logged.
pub static C_FOREIGN_ECHO: AtomicU64 = AtomicU64::new(0);

fn check_window(slot: u8, id: i16) -> bool {
    let (a, b) = id_window(slot, crate::config_max_players());
    let ok = id >= a && id <= b;
    if !ok && id >= 16000 {
        // Inside another client's window: an echo of that client's object (counted, dropped).
        let n = C_FOREIGN_ECHO.fetch_add(1, Ordering::Relaxed);
        if n < 5 {
            info!("np: slot {slot} sent a CRPC on another client's object {id}; dropped (echo)");
        }
    } else if !ok {
        let mut g = lock(&NET);
        if let Some(n) = g.as_mut() {
            n.np.st.id_window_violations += 1;
            if n.np.st.id_window_violations <= 5 {
                warn!("np: slot {slot} sent client id {id} outside its window {a}..={b}");
            }
        }
    }
    ok
}

/// Outside a join scope, with someone caught up, the game's "client present / caught up"
/// questions mean "anyone": the joiner's own flags only matter inside its join scope.
/// The kmp session ended (any path): the game's own state is authoritative again.
pub(crate) fn session_ended() {
    ROUTING.store(false, Ordering::Release);
    ANY_CAUGHT.store(false, Ordering::Release);
    GAP_OPEN.store(false, Ordering::Release);
    crate::riders::session_ended();
}

fn getter_override() -> bool {
    let on = coop::session_active() && ROUTING.load(Ordering::Relaxed) && (FORCE_SEND.with(|f| f.get()) || (ANY_CAUGHT.load(Ordering::Relaxed) && !in_join_scope()));
    if on {
        C_GETTER_OVERRIDE.fetch_add(1, Ordering::Relaxed);
    }
    on
}

thread_local! {
    /// Inside a [`WorldSend`]: "has the client caught up" is yes.
    static FORCE_SEND: Cell<bool> = const { Cell::new(false) };
}
/// While a joiner's gap is open: what the game sends inside goes to everyone (the joiner's copy is
/// kept for it), also from inside the join scope.
struct WorldSend {
    prev: bool,
}
impl WorldSend {
    fn begin(wanted: impl FnOnce() -> bool) -> Option<WorldSend> {
        if !GAP_OPEN.load(Ordering::Acquire) || !wanted() {
            return None;
        }
        CTX.with(|c| c.borrow_mut().push(Ctx { peer: 0, slot: 0, join: false, reply: false }));
        Some(WorldSend { prev: FORCE_SEND.with(|f| f.replace(true)) })
    }
}
impl Drop for WorldSend {
    fn drop(&mut self) {
        let _ = FORCE_SEND.try_with(|f| f.set(self.prev));
        let _ = CTX.try_with(|c| c.borrow_mut().pop());
    }
}

static T_PB_SPAWN: AtomicUsize = AtomicUsize::new(0);
static T_PB_DESPAWN: AtomicUsize = AtomicUsize::new(0);
static T_HDR_REMOTE: AtomicUsize = AtomicUsize::new(0);
static T_SPAWN_SYNC: AtomicUsize = AtomicUsize::new(0);
static T_DESPAWN_OR: AtomicUsize = AtomicUsize::new(0);
/// `CRPCHeader.netID`, from the object.
static OFF_HDR_ID: AtomicUsize = AtomicUsize::new(0);
type PbSpawnFn = unsafe extern "C-unwind" fn(Ptr, *const c_void, *const c_void);
type HdrRemoteFn = unsafe extern "C-unwind" fn(Ptr, i32, *const c_void);
type SpawnSyncFn = unsafe extern "C-unwind" fn(Ptr, Ptr, i16, u8, u8, *const c_void) -> Ptr;
type DespawnOrFn = unsafe extern "C-unwind" fn(Ptr, f32, *const c_void);

/// `Pool.AttemptSpawnSync(newObj, NetIDOverride, syncReceipt, activateAfterRegistration)`: registers
/// a pooled object and announces it to a client that has caught up, then wakes it.
unsafe extern "C-unwind" fn h_spawn_sync(this: Ptr, obj: Ptr, id: i16, receipt: u8, activate: u8, mi: *const c_void) -> Ptr {
    let _f = catch_unwind(|| WorldSend::begin(|| true)).ok().flatten();
    tramp!(T_SPAWN_SYNC, SpawnSyncFn)(this, obj, id, receipt, activate, mi)
}

/// `Pool.DespawnOrDestroy(clone, delay)` (static): the one despawn that asks whether the client caught up.
unsafe extern "C-unwind" fn h_despawn_or(obj: Ptr, delay: f32, mi: *const c_void) {
    let _f = catch_unwind(|| WorldSend::begin(|| true)).ok().flatten();
    tramp!(T_DESPAWN_OR, DespawnOrFn)(obj, delay, mi)
}

/// `NetworkPostbox.SendPoolSpawn(PoolSpawn)` (a struct over 8 bytes: by pointer).
unsafe extern "C-unwind" fn h_pool_send_spawn(this: Ptr, s: *const c_void, mi: *const c_void) {
    let _f = catch_unwind(|| {
        WorldSend::begin(|| {
            // Known at once: the object's first state messages follow before this one is flushed.
            if let Some(n) = lock(&NET).as_mut().filter(|_| !s.is_null()) {
                n.np.gap_ids.insert(*((s as usize + 2) as *const i16));
            }
            true
        })
    })
    .ok()
    .flatten();
    tramp!(T_PB_SPAWN, PbSpawnFn)(this, s, mi)
}

/// `NetworkPostbox.SendPoolDespawn(PoolDespawn)` (a 2-byte struct: the net id).
unsafe extern "C-unwind" fn h_pool_send_despawn(this: Ptr, id: i16, mi: *const c_void) {
    let _f = catch_unwind(|| WorldSend::begin(|| true)).ok().flatten();
    tramp!(T_PB_DESPAWN, PoolDespawnFn)(this, id, mi)
}

/// `CRPCHeader.CallMethodRemotely(int)`: the state messages of an object spawned in the gap.
unsafe extern "C-unwind" fn h_hdr_remote(this: Ptr, f: i32, mi: *const c_void) {
    let _f = catch_unwind(|| {
        WorldSend::begin(|| {
            let off = OFF_HDR_ID.load(Ordering::Relaxed);
            let id = if off == 0 || this.is_null() { return false } else { *((this as usize + off) as *const i32) };
            lock(&NET).as_ref().is_some_and(|n| n.np.gap_ids.contains(&(id as i16)))
        })
    })
    .ok()
    .flatten();
    tramp!(T_HDR_REMOTE, HdrRemoteFn)(this, f, mi)
}

unsafe extern "C-unwind" fn h_present(mi: *const c_void) -> bool {
    if catch_unwind(getter_override).unwrap_or(false) {
        return true;
    }
    tramp!(T_PRESENT, StaticBoolFn)(mi)
}

unsafe extern "C-unwind" fn h_caught(mi: *const c_void) -> bool {
    if catch_unwind(getter_override).unwrap_or(false) {
        return true;
    }
    tramp!(T_CAUGHT, StaticBoolFn)(mi)
}

/// `Game.P2StateChanged(bool)`: the single P2 join/leave event. Under a slot >= 2 swap it would
/// put Pk into `_activePlayers[1]` (and re-run P2 join handlers); skip it there.
unsafe extern "C-unwind" fn h_p2state(this: Ptr, joined: bool, mi: *const c_void) {
    if SWAP_DEPTH.load(Ordering::Acquire) > 0 {
        C_P2STATE_SKIP.fetch_add(1, Ordering::Relaxed);
        let _ = catch_unwind(|| info!("np: Game.P2StateChanged({joined}) skipped under a slot>=2 swap"));
        return;
    }
    tramp!(T_P2STATE, P2StateFn)(this, joined, mi)
}

/// Probe (N-PLAYER.md OPEN 1): does `NetworkPostbox.FinalCatchup` ever run?
unsafe extern "C-unwind" fn h_final(this: Ptr, mi: *const c_void) -> Ptr {
    C_FINAL_CATCHUP.fetch_add(1, Ordering::Relaxed);
    let _ = catch_unwind(|| info!("np: PROBE NetworkPostbox.FinalCatchup called"));
    tramp!(T_FINAL, EnumFn)(this, mi)
}

pub unsafe fn install(rt: &Runtime) -> Vec<String> {
    let mut report = Vec::new();
    let mut ok = true;
    let mut hook = |class: Ptr, cname: &str, method: &str, argc: i32, h: usize, slot: &'static AtomicUsize, mi_slot: Option<&'static AtomicUsize>| {
        let m = rt.method(class, method, argc);
        let ptr = m.and_then(|m| rt.method_pointer(m)).filter(|p| rt.in_module(*p));
        match (m, ptr) {
            (Some(m), Some(p)) => match crate::detour::hook(p, crate::mods::MULTIPLAYER, h, slot) {
                Ok(hk) => {
                    if let Some(ms) = mi_slot {
                        ms.store(m as usize, Ordering::Release);
                    }
                    let line = format!("{cname}.{method} at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
                    info!("np: hooked {line}");
                    report.push(line);
                }
                Err(e) => {
                    ok = false;
                    error!("np: cannot hook {cname}.{method}: {e}");
                }
            },
            _ => {
                ok = false;
                error!("np: {cname}.{method}/{argc} not found");
            }
        }
    };
    let k = |n: &str| rt.class(ACS, "", n);
    if let Some(c) = k("SteamNetworkConnection") {
        hook(c, "SteamNetworkConnection", "Receive", 2, h_receive as *const () as usize, &T_RECEIVE, Some(&M_RECEIVE));
    }
    if let Some(r) = k("UNetRouter") {
        match rt.nested_class(r, "<SendCatchup>d__") {
            Some(c) => hook(c, "UNetRouter+<SendCatchup>", "MoveNext", 0, h_catchup_next as *const () as usize, &T_CATCHUP, Some(&M_CATCHUP)),
            None => error!("np: UNetRouter+<SendCatchup> not found"),
        }
        match rt.nested_class(r, "<SendWorldSyncRoutine>d__") {
            Some(c) => hook(c, "UNetRouter+<SendWorldSyncRoutine>", "MoveNext", 0, h_wsync_next as *const () as usize, &T_WSYNC, Some(&M_WSYNC)),
            None => error!("np: UNetRouter+<SendWorldSyncRoutine> not found"),
        }
    }
    if let Some(c) = k("NetworkReader") {
        hook(c, "NetworkReader", ".ctor", 2, h_reader as *const () as usize, &T_READER, None);
        // DataStreamReader { byte* m_BufferPtr; Context { int m_ReadByteIndex, ... } } at `_reader`.
        if let Some(f) = rt.field(c, "_reader") {
            OFF_READ_POS.store((rt.api.il2cpp_field_get_offset)(f) + 8, Ordering::Relaxed);
        }
    }
    if let Some(c) = k("CRPCHeader") {
        hook(c, "CRPCHeader", "CallMethodRemotely", 1, h_hdr_remote as *const () as usize, &T_HDR_REMOTE, None);
        if let Some(f) = rt.field(c, "netID") {
            OFF_HDR_ID.store((rt.api.il2cpp_field_get_offset)(f), Ordering::Relaxed);
        }
    }
    if let Some(c) = k("NetworkPostbox") {
        hook(c, "NetworkPostbox", "SendPoolSpawn", 1, h_pool_send_spawn as *const () as usize, &T_PB_SPAWN, None);
        hook(c, "NetworkPostbox", "SendPoolDespawn", 1, h_pool_send_despawn as *const () as usize, &T_PB_DESPAWN, None);
        hook(c, "NetworkPostbox", "RecvCRPCDynamic", 2, h_crpc as *const () as usize, &T_CRPC, None);
        hook(c, "NetworkPostbox", "FinalCatchup", 0, h_final as *const () as usize, &T_FINAL, None);
    }
    if let Some(c) = k("NetworkBigBoss") {
        hook(c, "NetworkBigBoss", "get_IsClientPresent", 0, h_present as *const () as usize, &T_PRESENT, None);
        hook(c, "NetworkBigBoss", "get_HasClientCaughtUp", 0, h_caught as *const () as usize, &T_CAUGHT, None);
    }
    if let Some(c) = k("Game") {
        hook(c, "Game", "P2StateChanged", 1, h_p2state as *const () as usize, &T_P2STATE, None);
    }
    report.extend(install_m5(rt));
    // The loading-screen riders are their own mod (riders.rs, `riders`), loaded after this one.
    // All of them or none: a partial set would route traffic without the matching context.
    let all = ok && [&T_RECEIVE, &T_CATCHUP, &T_WSYNC, &T_CRPC, &T_PRESENT, &T_CAUGHT, &T_P2STATE].iter().all(|t| t.load(Ordering::Acquire) != 0);
    INSTALLED.store(all, Ordering::Release);
    if !all {
        error!("np: N-player hooks incomplete; third and later peers will be refused");
    }
    report
}

// ------------------------------------------------------------------ outbound per-message records

static RECS: Mutex<Vec<Rec>> = Mutex::new(Vec::new());
/// The message being sent by `SteamNetworkConnection.Send` right now (code, scope).
static CUR: Mutex<Option<(u8, Scope)>> = Mutex::new(None);
static FLUSHED: AtomicBool = AtomicBool::new(false);

pub fn conn_send_begin(code: u8) {
    if lock(&CUR).replace((code, scope_for(code))).is_some() {
        // A previous Send threw before its end ran (the guard should have cleared it).
        C_STALE_CUR.fetch_add(1, Ordering::Relaxed);
    }
    FLUSHED.store(false, Ordering::Release);
}

/// Called by the Send hook's drop guard: if the real Send threw, its record never ended, and a
/// later flush must not take this message for the batch tail.
pub fn conn_send_abort() {
    if lock(&CUR).take().is_some() {
        C_STALE_CUR.fetch_add(1, Ordering::Relaxed);
        FLUSHED.store(false, Ordering::Release);
    }
}

pub fn conn_send_end(code: u8, before: (i16, i32), after: (i16, i32)) {
    let cur = lock(&CUR).take();
    let scope = cur.map(|c| c.1).unwrap_or(Scope::Bcast);
    let flushed = FLUSHED.swap(false, Ordering::AcqRel);
    let mut recs = lock(&RECS);
    if !flushed && after.0 == before.0 + 1 && after.1 > before.1 {
        recs.push(Rec { code, len: (after.1 - before.1) as usize, scope });
    } else if flushed && after.0 == 1 && after.1 > 2 {
        recs.clear();
        recs.push(Rec { code, len: (after.1 - 2) as usize, scope });
    } else if flushed && after.0 == 0 {
        // sent together with the flush (routed as the tail there)
    } else {
        C_REC_MISMATCH.fetch_add(1, Ordering::Relaxed);
        recs.clear();
    }
}

/// `SendP2PPacket` to a synthetic id on the host: split the batch and send each recipient its
/// own copy. None = not ours (client, or no first peer yet).
pub fn route_send(ch: i32, data: &[u8]) -> Option<bool> {
    if !ROUTING.load(Ordering::Acquire) {
        return None;
    }
    let recs = std::mem::take(&mut *lock(&RECS));
    let tail = *lock(&CUR);
    if tail.is_some() {
        FLUSHED.store(true, Ordering::Release);
    }
    let mut g = lock(&NET);
    let n = g.as_mut()?;
    let Sess::Host(_) = &n.sess else { return None };
    let parts = match split_by_recs(data, &recs, tail) {
        Some(p) => p,
        None => {
            n.np.st.route_fallback += 1;
            // Whole packet, unsplit, to the scope of the current context.
            let sc = scope_for(data.get(2).copied().unwrap_or(0));
            vec![(0usize, usize::MAX, sc)]
        }
    };
    let mut sends: Vec<(u16, Vec<u8>)> = Vec::new();
    if parts.len() == 1 && parts[0].1 == usize::MAX {
        let code = data.get(2).copied().unwrap_or(0);
        for p in n.np.recipients(parts[0].2) {
            if n.np.keep_for(p, code, parts[0].2) {
                sends.push((p, data.to_vec()));
            }
        }
    } else {
        let mut per: HashMap<u16, Vec<Vec<u8>>> = HashMap::new();
        for (o, l, sc) in &parts {
            let m = &data[*o..*o + *l];
            let kept = *sc == Scope::Bcast && n.np.gap_take(m);
            if *sc == Scope::Bcast && !kept && matches!(m[0], 70 | 90 | 100) && n.np.joining.is_some_and(|j| n.np.wsync_sent.contains(&j)) {
                match n.np.st.gap_passed.iter_mut().find(|x| x.0 == m[0]) {
                    Some(x) => x.1 += 1,
                    None => n.np.st.gap_passed.push((m[0], 1)),
                }
            }
            for p in n.np.recipients(*sc) {
                if (kept && n.np.joining == Some(p)) || !n.np.keep_for(p, m[0], *sc) {
                    continue;
                }
                if let Some(v) = n.np.rewrite_or_hold(p, m) {
                    push_msg(per.entry(p).or_default(), v);
                }
            }
        }
        let mut keys: Vec<u16> = per.keys().copied().collect();
        keys.sort_unstable();
        for p in keys {
            let msgs = per.remove(&p).unwrap_or_default();
            sends.push((p, assemble(&msgs)));
        }
    }
    let mut ok = true;
    let mut caps = Vec::new();
    if let Sess::Host(h) = &mut n.sess {
        for (p, bytes) in sends {
            match h.send(Target::One(p), kmp_net::kind::GAME, &coop::frame(ch, &bytes)) {
                Ok(_) => {
                    n.stats.pkts_out += 1;
                    n.stats.bytes_out += bytes.len() as u64;
                    caps.push((p, bytes));
                }
                Err(_) => {
                    n.stats.send_errors += 1;
                    ok = false;
                }
            }
        }
    }
    n.np.st.routed_pkts += 1;
    drop(g);
    for (p, b) in caps {
        coop::capture(true, fake_user(p), ch, &b, "");
    }
    Some(ok)
}

// ------------------------------------------------------------------ control messages

/// Host, under the NET lock: game messages straight to one peer, outside the game's own batch.
fn send_game(n: &mut coop::Net, p: u16, msgs: &[Vec<u8>], note: &str) {
    if msgs.is_empty() {
        return;
    }
    let bytes = assemble(msgs);
    let Sess::Host(h) = &mut n.sess else { return };
    if h.send(Target::One(p), kmp_net::kind::GAME, &coop::frame(0, &bytes)).is_ok() {
        coop::capture(true, fake_user(p), 0, &bytes, note);
    } else {
        n.stats.send_errors += 1;
    }
}

fn ctrl_send(sends: Vec<(u16, Vec<u8>)>) {
    let mut g = lock(&NET);
    let Some(n) = g.as_mut() else { return };
    for (p, body) in sends {
        let mut payload = vec![CTRL_CH];
        payload.extend_from_slice(&body);
        let r = match &mut n.sess {
            Sess::Host(h) => h.send(Target::One(p), kmp_net::kind::GAME, &payload).map(|_| ()),
            Sess::Client(c) => c.send(kmp_net::kind::GAME, &payload),
        };
        if r.is_err() {
            n.stats.send_errors += 1;
        }
    }
}

/// Network thread: a kmp control message (channel byte CTRL_CH already stripped).
pub(crate) fn on_ctrl(n: &mut coop::Net, from: u16, b: &[u8]) {
    match (&n.sess, b.first()) {
        (Sess::Host(_), Some(&OP_READY)) if b.len() >= 3 => {
            let id = i16::from_le_bytes([b[1], b[2]]);
            n.np.ready.entry(from).or_default().insert(id);
            n.np.st.ready_msgs += 1;
            let rslot = n.np.slots.get(&from).copied().unwrap_or(1);
            if let Some(s) = block_owner(sigma(rslot, id)) {
                n.np.wallet_resend.push_back(s);
            }
            // Under the same lock: everything routed from here on comes after these.
            let held = n.np.take_held(from, id);
            let sucks = held.iter().filter(|m| suck_coin(m).is_some()).count();
            send_game(n, from, &held, "held");
            coop::push_event(n, format!("peer {from}: puppet {id} ready ({} held message(s), {sucks} coin pickup(s))", held.len()));
        }
        (Sess::Client(_), Some(&OP_HELLO)) if b.len() >= 2 => {
            let first = n.np.my_slot.is_none();
            n.np.in_play |= !first;
            n.np.my_slot = Some(b[1]);
            if let Some(&c) = b.get(2) {
                n.np.cap = c as u16;
            }
            if first {
                coop::push_event(n, format!("host: my global slot is {} (cap {})", b[1], n.np.cap));
            }
        }
        (Sess::Client(_), Some(&OP_SKIN)) if b.len() >= 6 => {
            let mt = i32::from_le_bytes([b[2], b[3], b[4], b[5]]);
            n.np.skin_queue.push_back((b[1], mt));
            coop::push_event(n, format!("host: slot {} skin is MonarchType {mt}", b[1]));
        }
        (Sess::Client(_), Some(&OP_GO)) => {
            if !n.go {
                n.go = true;
                coop::push_event(n, "host: your turn to join".to_string());
            }
        }
        (Sess::Client(_), Some(&OP_ROSTER)) => {
            if !crate::riders::on_roster(b) {
                coop::push_event(n, "host: malformed roster".to_string());
            }
        }
        (Sess::Client(_), Some(&OP_LOSE)) => {
            n.np.lose_pending = true;
            coop::push_event(n, "host: game over".to_string());
        }
        (Sess::Client(_), Some(&OP_GONE)) if b.len() >= 2 => {
            n.np.gone_queue.push_back(b[1]);
            coop::push_event(n, format!("host: slot {} left", b[1]));
        }
        (Sess::Client(_), Some(&OP_PUPPET)) if b.len() >= 8 => {
            let id = i16::from_le_bytes([b[2], b[3]]);
            let x = f32::from_le_bytes([b[4], b[5], b[6], b[7]]);
            // A puppet may only take an id from a P3+ block: registering it under any other id
            // (901, a world object) would replace that object in NetworkPostbox.
            if !is_puppet_id(id) || b[1] > MAX_SLOT || Some(b[1]) == n.np.my_slot {
                coop::push_event(n, format!("host: puppet for slot {} as id {id} refused (not a puppet id / own slot)", b[1]));
                return;
            }
            n.np.puppet_queue.push_back((b[1], id, x));
            coop::push_event(n, format!("host: puppet for slot {} as id {id} at x {x:.2}", b[1]));
        }
        _ => coop::push_event(n, format!("peer {from}: unknown control message {:?}", b.first())),
    }
}

/// Host: global slots of every admitted player, the joiner included.
pub(crate) fn admitted_slots() -> Vec<u8> {
    lock(&NET).as_ref().map(|n| n.np.admitted.iter().filter_map(|p| n.np.slots.get(p).copied()).collect()).unwrap_or_default()
}

/// Client: this player's global slot.
pub(crate) fn client_slot() -> Option<u8> {
    lock(&NET).as_ref().and_then(|n| n.np.my_slot)
}

/// Host: the loading screen roster to every admitted peer.
unsafe fn send_roster(rt: &Runtime) {
    let msg = crate::riders::roster_msg(&crate::riders::host_roster(rt));
    let peers: Vec<u16> = lock(&NET).as_ref().map(|n| n.np.admitted.iter().copied().collect()).unwrap_or_default();
    ctrl_send(peers.into_iter().map(|p| (p, msg.clone())).collect());
}

/// Host: one control message to every caught-up peer. Returns how many it went to.
pub fn ctrl_to_caught(msg: Vec<u8>) -> usize {
    let peers: Vec<u16> = match lock(&NET).as_ref() {
        Some(n) if matches!(n.sess, Sess::Host(_)) => {
            let mut v: Vec<u16> = n.np.caught.iter().copied().collect();
            v.sort_unstable();
            v
        }
        _ => return 0,
    };
    let k = peers.len();
    ctrl_send(peers.into_iter().map(|p| (p, msg.clone())).collect());
    k
}

fn skin_msg(slot: u8, mt: i32) -> Vec<u8> {
    let mut v = vec![OP_SKIN, slot];
    v.extend_from_slice(&mt.to_le_bytes());
    v
}

fn puppet_msg(slot: u8, id: i16, x: f32) -> Vec<u8> {
    let mut v = vec![OP_PUPPET, slot];
    v.extend_from_slice(&id.to_le_bytes());
    v.extend_from_slice(&x.to_le_bytes());
    v
}

// ------------------------------------------------------------------ main-thread ticks

static ADMIT_WAIT_LOGGED: AtomicI64 = AtomicI64::new(0);

/// Host: the joiner's catch-up finished (raw `host_hasClientCaughtUp` set by its SendCatchup).
unsafe fn check_caught_up(rt: &Runtime) {
    if !ROUTING.load(Ordering::Acquire) {
        return;
    }
    let Some(j) = lock(&NET).as_ref().and_then(|n| n.np.joining) else { return };
    let Some(r) = router(rt) else { return };
    if get_bool(rt, r, "host_hasClientCaughtUp") != Some(true) {
        return;
    }
    on_caught_up(rt, j);
}

unsafe fn on_caught_up(rt: &Runtime, k: u16) {
    let (slot_k, others) = {
        let mut g = lock(&NET);
        let Some(n) = g.as_mut() else { return };
        if n.np.joining != Some(k) {
            return;
        }
        n.np.joining = None;
        GAP_OPEN.store(false, Ordering::Release);
        // First thing it gets as a caught-up peer, under the lock every other send takes.
        let gap = n.np.take_join_gap();
        if !gap.is_empty() {
            coop::push_event(n, format!("peer {k}: {} message(s) about objects spawned or gone during its join replayed", gap.len()));
        }
        send_game(n, k, &gap, "join gap");
        n.np.caught.insert(k);
        // A READY from before the slot's last player left must not count for this one: the
        // others answer the PUPPET sent below again.
        let sk = n.np.slots.get(&k).copied().unwrap_or(1);
        let slots = n.np.slots.clone();
        for (p, set) in n.np.ready.iter_mut() {
            let ps = slots.get(p).copied().unwrap_or(1);
            if *p != k && ps != sk {
                set.remove(&sigma(ps, monarch_id(sk)));
            }
        }
        if let Sess::Host(h) = &mut n.sess {
            let _ = h.set_caught_up(k, true);
        }
        let sk = n.np.slots.get(&k).copied().unwrap_or(1);
        // The game keeps a leaving P2's purse on the host but sends its count only when it
        // changes, so a rejoining slot-1 player saw an empty bag: send it again now.
        if sk == 1 {
            n.np.wallet_resend.push_back(1);
        }
        let others: Vec<(u16, u8)> = n.np.caught.iter().filter(|p| **p != k).map(|p| (*p, n.np.slots.get(p).copied().unwrap_or(1))).collect();
        coop::push_event(n, format!("peer {k} (slot {sk}) caught up; {} other client(s)", others.len()));
        (sk, others)
    };
    ANY_CAUGHT.store(true, Ordering::Release);
    let cap = crate::config_max_players().min(255) as u8;
    let mut sends = vec![(k, vec![OP_HELLO, slot_k, cap])];
    for (p, sp) in others {
        if let Some(x) = host_x(rt, sp) {
            sends.push((k, puppet_msg(sp, sigma(slot_k, monarch_id(sp)), x)));
            if let Some(mt) = skin_of(rt, sp) {
                sends.push((k, skin_msg(sp, mt)));
            }
        }
        if let Some(x) = host_x(rt, slot_k) {
            sends.push((p, puppet_msg(slot_k, sigma(sp, monarch_id(slot_k)), x)));
            if let Some(mt) = skin_of(rt, slot_k) {
                sends.push((p, skin_msg(slot_k, mt)));
            }
        }
    }
    info!("np: peer {k} slot {slot_k} caught up; sending {} control message(s)", sends.len());
    ctrl_send(sends);
    send_roster(rt);
}

/// Host: admit the next queued peer through the game's own connect path. Slot >= 2 gets a
/// host monarch (Pk) and runs under the playerTwo swap; slot 1 (the real P2, offered again once
/// its first peer left) runs the vanilla path without a swap.
unsafe fn admit_next(rt: &Runtime) {
    let (k, slot) = {
        let g = lock(&NET);
        let Some(n) = g.as_ref() else { return };
        if n.np.joining.is_some() || n.np.caught.is_empty() {
            return;
        }
        let Some(&k) = n.np.admit_queue.front() else { return };
        (k, n.np.slots.get(&k).copied().unwrap_or(0))
    };
    let now = tick_ms() as i64;
    let wait = |why: &str| {
        if now - ADMIT_WAIT_LOGGED.load(Ordering::Relaxed) > 5000 {
            ADMIT_WAIT_LOGGED.store(now, Ordering::Relaxed);
            info!("np: peer {k} waits for admission: {why}");
        }
    };
    if !INSTALLED.load(Ordering::Acquire) {
        return wait("N-player hooks not installed");
    }
    let (Some(r), Some(p2)) = (router(rt), player(rt, true)) else { return wait("no router / no playerTwo") };
    if join_available(rt) != Some(true) {
        return wait("NetworkBigBoss.joinAvailable is false (unjoinable segment: cave, sail, exit)");
    }
    if slot < 1 {
        error!("np: peer {k} has no slot; dropping it from the queue");
        if let Some(n) = lock(&NET).as_mut() {
            n.np.admit_queue.pop_front();
        }
        return;
    }
    if let Some(n) = lock(&NET).as_mut() {
        n.np.admit_queue.pop_front();
    }
    if slot >= 2 {
        REAL_P2.store(p2 as usize, Ordering::Release);
    }
    let pk = if slot < 2 {
        None
    } else {
        match pk_of(slot) {
            Some(p) => Some(p),
            None => match clone_monarch(rt, p2, 1, base(slot), None, &format!("Player {} (kmp)", slot + 1), None) {
                Ok(p) => {
                    let h = (rt.api.il2cpp_gchandle_new)(p, false);
                    lock(&PK).push((slot, p as usize, h));
                    crate::steeds::on_new_monarch(rt, slot, p);
                    if let Some(mt) = skins_get(slot) {
                        let _ = apply_model(rt, p, mt);
                    }
                    Some(p)
                }
                Err(e) => {
                    // The peer is already off the queue: free its slot so it does not stay reserved
                    // forever (the peer stays connected but is never admitted).
                    error!("np: cannot create the host monarch for slot {slot}: {e}; peer {k} not admitted");
                    if let Some(n) = lock(&NET).as_mut() {
                        n.np.slots.remove(&k);
                        coop::push_event(n, format!("peer {k}: refused (no host monarch for slot {slot})"));
                    }
                    return;
                }
            },
        }
    };
    {
        let mut g = lock(&NET);
        if let Some(n) = g.as_mut() {
            n.np.admitted.insert(k);
            n.np.joining = Some(k);
            n.np.wsync_sent.remove(&k);
            n.accepted.insert(k);
            coop::push_event(n, format!("peer {k}: admitted as slot {slot} (net id {})", monarch_id(slot)));
        }
    }
    // The slot first (the client sizes its id window from it before its world loads), then
    // AcceptP2PConnection's reply to the bare STEAM_CONNECT: a batch holding NullMessage code 20.
    send_hello(k, slot);
    send_roster(rt);
    route_raw(k, &[1, 0, 20]);
    // Server_HandleOnConnect for the joiner: its "already connected" check reads the raw flag.
    // The raw caught-up flag still says "the previous joiner is caught up"; inside the join
    // scope the getters answer from it, so clear it (vanilla: false until this joiner's catch-up
    // sets it). Without this the host sent world CRPCs to a joiner that had no world yet.
    set_bool(rt, r, "host_hasClientConnected", false);
    set_bool(rt, r, "host_hasClientCaughtUp", false);
    // Server_OnClientConnected sets NetworkBigBoss.allowClientApperanceReroll from the campaign's
    // `player2SelectedAppearance`, and the catch-up sends it as ALLOW_REROLL: the joiner shows its
    // skin select only when it is set. For a slot >= 2 player the question is whether *that*
    // slot has picked, not whether the real P2 has.
    let sel = if slot >= 2 { p2_selected_addr(rt) } else { None };
    let saved_sel = sel.map(|a| {
        let old = *(a as *const u8);
        *(a as *mut u8) = skins_get(slot).is_some() as u8;
        old
    });
    let guard = enter_guard(rt, Ctx { peer: k, slot, join: true, reply: false }, pk);
    let res = invoke_inst(rt, r, "Server_HandleOnConnect", &mut []);
    drop(guard);
    if let (Some(a), Some(old)) = (sel, saved_sel) {
        *(a as *mut u8) = old;
    }
    set_bool(rt, r, "host_hasClientConnected", true);
    info!("np: peer {k} slot {slot}: Server_HandleOnConnect under join scope -> {res:?}");
}

pub(crate) unsafe fn join_available(rt: &Runtime) -> Option<bool> {
    crate::joinable::available(rt)
}

/// Host: tells peer `k` it may enter the game's lobby now.
pub(crate) fn send_go(k: u16) {
    ctrl_send(vec![(k, vec![OP_GO])]);
}

/// Host: tells peer `k` its global slot and the player cap (client id windows, status).
pub(crate) fn send_hello(k: u16, slot: u8) {
    let cap = crate::config_max_players().min(255) as u8;
    ctrl_send(vec![(k, vec![OP_HELLO, slot, cap])]);
}

fn route_raw(p: u16, bytes: &[u8]) {
    let mut g = lock(&NET);
    let Some(n) = g.as_mut() else { return };
    if let Sess::Host(h) = &mut n.sess {
        if h.send(Target::One(p), kmp_net::kind::GAME, &coop::frame(0, bytes)).is_err() {
            n.stats.send_errors += 1;
        }
    }
    drop(g);
    coop::capture(true, fake_user(p), 0, bytes, "np-accept");
}

/// Host main-thread tick.
pub unsafe fn tick_host(rt: &Runtime) {
    process_leaves(rt);
    tick_pay(rt);
    crate::rules::tick_host();
    resend_wallets(rt);
    if !ROUTING.load(Ordering::Acquire) {
        return;
    }
    if let Some(n) = lock(&NET).as_mut() {
        if !n.np.held_since.is_empty() {
            for (p, m) in n.np.expire_held(tick_ms()) {
                coop::push_event(n, format!("peer {p}: a puppet never became ready; coin {:?} despawned there", pool_id(&m)));
                send_game(n, p, &[m], "held coin, no puppet");
            }
        }
    }
    admit_next(rt);
    // Invariant: outside a dispatch, playerTwo is the real P2.
    let real = REAL_P2.load(Ordering::Acquire);
    if real != 0 && SWAP_DEPTH.load(Ordering::Acquire) == 0 {
        if let Some(k) = kingdom(rt) {
            if let Some(a) = p2_addr(rt, k) {
                let cur = *(a as *const Ptr) as usize;
                if cur != real && cur != 0 {
                    C_INVARIANT.fetch_add(1, Ordering::Relaxed);
                    error!("np: INVARIANT playerTwo is not the real P2 outside a dispatch; restoring");
                    rt.set_ref_field(k, a, real as Ptr);
                }
            }
        }
    }
}

/// Host: the game sends a monarch's wallet counts only when they change, so a puppet built later
/// showed a stale purse. When a peer's puppet of slot `s` becomes ready, the host sends `s`'s
/// coin and gem counts again (`Player.SendWalletCurrencyCount`, broadcast; caught-up peers that
/// already had them get the same value).
unsafe fn resend_wallets(rt: &Runtime) {
    let slots: Vec<u8> = match lock(&NET).as_mut() {
        Some(n) => n.np.wallet_resend.drain(..).collect(),
        None => return,
    };
    let mut done: Vec<u8> = Vec::new();
    for s in slots {
        if done.contains(&s) {
            continue;
        }
        done.push(s);
        let p = if s == 1 { player(rt, true) } else { pk_of(s) };
        let Some(p) = p else { continue };
        for mut ct in [0i32, 1i32] {
            if let Err(e) = invoke_inst(rt, p, "SendWalletCurrencyCount", &mut [&mut ct as *mut i32 as *mut c_void]) {
                warn!("np: wallet resend slot {s} currency {ct}: {e}");
            }
        }
        C_WALLET_RESEND.fetch_add(1, Ordering::Relaxed);
    }
}

pub static C_WALLET_RESEND: AtomicU64 = AtomicU64::new(0);

/// Host: runs the game's session-request handler for the first peer under its join scope.
pub unsafe fn first_accept_scope<R>(rt: &Runtime, peer: u16, f: impl FnOnce() -> R) -> R {
    let guard = enter_guard(rt, Ctx { peer, slot: 1, join: true, reply: false }, None);
    let r = f();
    drop(guard);
    r
}

/// Client main-thread tick: create queued puppets once the local world is up.
pub unsafe fn tick_client(rt: &Runtime) {
    if tick_leave(rt) {
        return;
    }
    tick_client_m5(rt);
    crate::riders::tick(rt);
    own_horse(rt);
    let next = lock(&NET).as_mut().and_then(|n| n.np.puppet_queue.front().copied());
    let Some((slot, id, x)) = next else { return };
    let Some(src) = player(rt, true) else { return };
    if let Some(n) = lock(&NET).as_mut() {
        n.np.puppet_queue.pop_front();
    }
    if lock(&PUPPETS).iter().any(|p| p.1 == id) {
        ctrl_send(vec![(kmp_net::HOST_PEER, ready_msg(id))]);
        return;
    }
    // A client's puppet must never be player 0 or 1 (those are the host and the local monarch).
    // (The puppets come in any order: player 2's need not be the first.)
    let horse = if slot == 1 { lock(&NET).as_mut().and_then(|n| n.np.p2_horse.take()) } else { None };
    match clone_monarch(rt, src, 2 + slot as i32, id, horse, &format!("Player {} (kmp puppet)", slot + 1), Some(x)) {
        Ok(p) => {
            let h = (rt.api.il2cpp_gchandle_new)(p, false);
            lock(&PUPPETS).push((slot, id, p as usize, h));
            if let Some(mt) = lock(&CLIENT_SKINS).as_ref().and_then(|m| m.get(&slot).copied()) {
                match apply_model(rt, p, mt) {
                    Ok(()) => info!("np: puppet slot {slot} built with MonarchType {mt}"),
                    Err(e) => warn!("np: puppet slot {slot} skin {mt} failed: {e}"),
                }
            }
            ctrl_send(vec![(kmp_net::HOST_PEER, ready_msg(id))]);
        }
        Err(e) => error!("np: puppet for slot {slot} (id {id}) failed: {e}"),
    }
}

/// Client in a slot >= 2, once, when it has caught up: the world it loaded is player 2's, so its
/// own horse has player 2's horse's id, while on the host it is the slot's own (base + 1, which
/// this client reads as [`P2_DEFAULT_HORSE`]). The horse takes that id here too, and player 2's
/// puppet gets the one it had: else a message about player 2's horse, such as the payment of
/// whoever gets on it next, is about this player's horse here. Only once: a steed this player
/// bought later keeps the world's id, also when the first puppet comes after that.
unsafe fn own_horse(rt: &Runtime) {
    if client_slot().is_none_or(|s| s < 2) || lock(&NET).as_ref().is_none_or(|n| n.np.own_horse_done) {
        return;
    }
    // The slot comes before the host's world loads, and the skin select after the game's own
    // catch-up makes the monarch a new horse: only once the host has counted this game in (live
    // run-1797146898: renamed at the game's catch-up, the skin select's new horse had 988 again).
    if lock(&NET).as_ref().is_none_or(|n| !n.np.in_play) {
        return;
    }
    let Some(st) = player(rt, true).and_then(|me| rt.get_field::<Ptr>(me, "_steed")).filter(|s| !s.is_null()) else { return };
    let was = match net_id_of(rt, st) {
        Some(id) if id != P2_DEFAULT_HORSE => {
            let r = rename(rt, st, P2_DEFAULT_HORSE);
            info!("np: own horse is {P2_DEFAULT_HORSE} now; player 2's had its id: {r:?}");
            r.ok()
        }
        _ => None,
    };
    if let Some(n) = lock(&NET).as_mut() {
        (n.np.own_horse_done, n.np.p2_horse) = (true, was);
    }
}

fn ready_msg(id: i16) -> Vec<u8> {
    let mut v = vec![OP_READY];
    v.extend_from_slice(&id.to_le_bytes());
    v
}

// ------------------------------------------------------------------ M5: skins, id windows, leave

/// Host: slot (>= 2) -> MonarchType that player picked. Slot 1's skin is the real P2's
/// appearance in the campaign save.
static SKINS: Mutex<Option<HashMap<u8, i32>>> = Mutex::new(None);

/// Host: forget every picked look. A slot (>= 2) whose look is still here is told it already has
/// one (ALLOW_REROLL 0), so a look left over from players who are gone would take the skin select
/// from the next player in that slot and dress them as the old one.
pub(crate) fn clear_host_skins() {
    *lock(&SKINS) = None;
}

fn skins_get(slot: u8) -> Option<i32> {
    lock(&SKINS).as_ref().and_then(|m| m.get(&slot).copied())
}

fn skins_set(slot: u8, mt: i32) {
    lock(&SKINS).get_or_insert_with(HashMap::new).insert(slot, mt);
}

/// `CampaignSaveData.current.player2Appearance` (an inline 0x58-byte struct; model at +0).
unsafe fn p2_appearance_addr(rt: &Runtime) -> Option<usize> {
    let c = coop::static_obj(rt, "CampaignSaveData", "get_current")?;
    field_addr(rt, c, "player2Appearance")
}

const APPEARANCE_LEN: usize = 0x58;

/// `CampaignSaveData.current.player2SelectedAppearance` (bool).
unsafe fn p2_selected_addr(rt: &Runtime) -> Option<usize> {
    let c = coop::static_obj(rt, "CampaignSaveData", "get_current")?;
    field_addr(rt, c, "player2SelectedAppearance")
}

/// Host: the MonarchType of a slot's player as everyone should see it.
pub(crate) unsafe fn skin_of(rt: &Runtime, slot: u8) -> Option<i32> {
    match slot {
        0 => None,
        1 => p2_appearance_addr(rt).map(|a| *(a as *const i32)),
        s => skins_get(s),
    }
}

/// Puts `mt` on a monarch object the way its own setup does: `Player._model`, then
/// `SetupPlayerModel` (rider visual on the steed, crown, torch, colours). No steed is created.
unsafe fn apply_model(rt: &Runtime, p: Ptr, mt: i32) -> Result<(), String> {
    let a = field_addr(rt, p, "_model").ok_or("Player._model not found")?;
    *(a as *mut i32) = mt;
    invoke_inst(rt, p, "SetupPlayerModel", &mut []).map(|_| ())
}

pub(crate) unsafe fn model_of(rt: &Runtime, p: Ptr) -> Option<i32> {
    field_addr(rt, p, "_model").map(|a| *(a as *const i32))
}

/// Host: tell every caught-up client except `skip` that `slot` now wears `mt`.
fn broadcast_skin(slot: u8, mt: i32, skip: u16) {
    let targets: Vec<u16> = lock(&NET).as_ref().map(|n| n.np.caught.iter().copied().filter(|p| *p != skip).collect()).unwrap_or_default();
    ctrl_send(targets.into_iter().map(|p| (p, skin_msg(slot, mt))).collect());
}

static T_SKIN: AtomicUsize = AtomicUsize::new(0);
static T_REFRESH: AtomicUsize = AtomicUsize::new(0);
static T_LEAVENOW: AtomicUsize = AtomicUsize::new(0);
static T_DISCONNECT: AtomicUsize = AtomicUsize::new(0);
static T_PAYSTATE: AtomicUsize = AtomicUsize::new(0);
pub static C_SKIN_SLOT2: AtomicU64 = AtomicU64::new(0);
pub static C_LEAVENOW_SKIPPED: AtomicU64 = AtomicU64::new(0);
pub static C_DISCONNECT_SKIPPED: AtomicU64 = AtomicU64::new(0);
pub static C_WINDOW_RESEED: AtomicU64 = AtomicU64::new(0);

type ReaderFn = unsafe extern "C-unwind" fn(Ptr, Ptr, *const c_void);
type DisconnectFn = unsafe extern "C-unwind" fn(Ptr, Ptr, bool, *const c_void);
type PayStateFn = unsafe extern "C-unwind" fn(Ptr, bool, bool, bool, *const c_void);
type VoidFn = unsafe extern "C-unwind" fn(Ptr, *const c_void);

/// Host: `UNetRouter.RecvP2SelectSkin(reader)`. Vanilla writes the pick into the campaign's P2
/// appearance and broadcasts both player models. For a slot >= 2 peer that would re-skin the real
/// P2 everywhere, so: run it with every send going to that peer only (it needs the PLAYER_MODEL
/// reply for its own monarch), take the pick out of the campaign save, put P2's appearance back,
/// and give the pick to Pk and to the other clients' puppets.
unsafe extern "C-unwind" fn h_skin(this: Ptr, reader: Ptr, mi: *const c_void) {
    let tr = tramp!(T_SKIN, ReaderFn);
    let c = catch_unwind(|| ctx_top().filter(|_| ROUTING.load(Ordering::Acquire))).ok().flatten();
    let Some(c) = c else { return tr(this, reader, mi) };
    let Some(s) = crate::shared() else { return tr(this, reader, mi) };
    let rt = &s.rt;
    if c.slot >= 2 {
        // Vanilla would write the pick into the campaign's P2 appearance and re-skin
        // `playerTwo` (here Pk) through Player.set_model -> OverrideAppearance -> Ride, which
        // throws on the clone's steed and leaves the real P2's saved appearance overwritten. So
        // the message is read here and the vanilla handler does not run for slot >= 2.
        let r = catch_unwind(AssertUnwindSafe(|| skin_pick(rt, this, reader, c)));
        match r {
            Ok(Ok(())) => {}
            Ok(Err(e)) => warn!("np: slot {} skin select not handled: {e}", c.slot),
            Err(_) => error!("np: slot {} skin select panicked", c.slot),
        }
        return;
    }
    tr(this, reader, mi);
    let _ = catch_unwind(|| {
        if c.slot == 1 {
            if let Some(mt) = skin_of(rt, 1) {
                // The other clients see P2 as a puppet; they never apply PLAYER_MODEL about P2.
                broadcast_skin(1, mt, c.peer);
            }
        }
    });
}

/// Host, slot >= 2: reads a SELECT_SKIN message (MonarchType model, bool isFinal) through the
/// game's own `SkinSelectMessage.Deserialize`, gives the pick to Pk and the other clients, and
/// answers the picker with the PLAYER_MODEL it expects, built from the campaign data with P2's
/// model set to the pick for the duration of the send (P2's real appearance is put back).
unsafe fn skin_pick(rt: &Runtime, router: Ptr, reader: Ptr, c: Ctx) -> Result<(), String> {
    let k = rt.class(ACS, "", "SkinSelectMessage").ok_or("SkinSelectMessage not found")?;
    let msg = rt.new_object(k)?;
    let de = rt.method(k, "Deserialize", 1).ok_or("SkinSelectMessage.Deserialize not found")?;
    rt.invoke(de, msg, &mut [reader])?;
    let mt = rt.get_field::<i32>(msg, "model").ok_or("SkinSelectMessage.model")?;
    let fin = rt.get_field::<u8>(msg, "isFinal").map(|v| v != 0).unwrap_or(false);
    C_SKIN_SLOT2.fetch_add(1, Ordering::Relaxed);
    skins_set(c.slot, mt);
    if let Some(pk) = pk_of(c.slot) {
        if let Err(e) = apply_model(rt, pk, mt) {
            warn!("np: slot {} skin {mt} on Pk failed: {e}", c.slot);
        }
    }
    // The reply: PLAYER_MODEL from the campaign, with P2's model = the pick, to this peer only.
    if let Some(a) = p2_appearance_addr(rt) {
        let mut b = [0u8; APPEARANCE_LEN];
        std::ptr::copy_nonoverlapping(a as *const u8, b.as_mut_ptr(), APPEARANCE_LEN);
        *(a as *mut i32) = mt;
        let guard = enter_guard(rt, Ctx { reply: true, join: false, ..c }, None);
        let r = invoke_inst(rt, router, "SendPlayerData", &mut []);
        drop(guard);
        std::ptr::copy_nonoverlapping(b.as_ptr(), a as *mut u8, APPEARANCE_LEN);
        if let Err(e) = r {
            warn!("np: slot {} PLAYER_MODEL reply failed: {e}", c.slot);
        }
    }
    info!("np: slot {} skin select MonarchType {mt} (final {fin}); P2's campaign appearance untouched", c.slot);
    if fin {
        broadcast_skin(c.slot, mt, c.peer);
    }
    Ok(())
}

/// Client id window for `slot` (1..cap-1): client-created dynamic and semi-static ids are drawn
/// from `[start, end]`, so objects made by different clients never share an id on the host.
pub fn id_window(slot: u8, cap: u16) -> (i16, i16) {
    let cap = cap.clamp(2, MAX_PLAYERS) as i32;
    let slot = (slot.max(1) as i32).min(cap - 1);
    let w = (32767 - 16000) / (cap - 1);
    let start = 16000 + (slot - 1) * w;
    (start as i16, (start + w - 1) as i16)
}

/// Host: the ids of everything `slot`'s client spawns itself (its dropped coins).
pub(crate) fn client_window(slot: usize) -> Option<(i16, i16)> {
    let slot = u8::try_from(slot).ok().filter(|s| *s > 0)?;
    lock(&NET).as_ref().map(|n| id_window(slot, n.np.cap_or_default()))
}

/// The id counters, each with the dictionary its ids live in.
const ID_COUNTERS: [(&str, &str); 2] = [("NextDynamicID", "DynamicObjects"), ("NextSemiStaticID", "SemiStaticObjects")];
/// Client: the last in-window value seen of each counter (0: none yet).
static LAST_ID: [AtomicI16; 2] = [AtomicI16::new(0), AtomicI16::new(0)];

/// The first id in `[start, end]` that is not taken, looking from `from` up and then from `start`.
fn free_id(from: i16, start: i16, end: i16, taken: impl Fn(i16) -> bool) -> Option<i16> {
    let from = if from < start || from > end { start } else { from };
    (from..=end).chain(start..from).find(|id| !taken(*id))
}

/// This client's id window, None on a host or before the welcome.
fn my_window() -> Option<(u8, i16, i16)> {
    if coop::steam_down() || !coop::CLIENT.load(Ordering::Acquire) {
        return None;
    }
    let g = lock(&NET);
    let n = g.as_ref().filter(|n| matches!(n.sess, Sess::Client(_)))?;
    let slot = n.np.my_slot?;
    let (a, b) = id_window(slot, n.np.cap.max(2));
    Some((slot, a, b))
}

/// Client: keeps NetworkPostbox's id counters inside this client's window. Runs after every
/// `RefreshStorage` (island load, world sync) and on each tick.
///
/// The game keeps a counter on a free id and never checks it again: a taken one makes every
/// later local spawn throw in `RegisterObject` ("same key", the counter does not move on), and
/// the spawned coin stays on the ground unregistered. So a counter that left the window goes
/// back to a free id, never just to the window start.
unsafe fn reseed_window(rt: &Runtime, why: &str) {
    // `my_window` gates lock-free first: this runs from the game's RefreshStorage, also during
    // quit.
    let Some((slot, start, end)) = my_window() else { return };
    let Some(pb) = postbox(rt) else { return };
    for (i, (f, dict)) in ID_COUNTERS.iter().enumerate() {
        let Some(a) = field_addr(rt, pb, f) else { continue };
        let cur = *(a as *const i16);
        // Only client-range counters (RefreshStorage gives a client 16000, a host 1000): the
        // game's own single-player world after a leave keeps its host ids.
        if cur < 15000 {
            continue;
        }
        if cur >= start && cur <= end {
            LAST_ID[i].store(cur, Ordering::Relaxed);
            continue;
        }
        let d = rt.get_field::<Ptr>(pb, dict).filter(|d| !d.is_null());
        let taken = |id: i16| {
            let Some(d) = d else { return false };
            let mut k = id;
            invoke_inst(rt, d, "ContainsKey", &mut [&mut k as *mut i16 as *mut c_void]).ok().and_then(|b| rt.unbox::<u8>(b)).is_some_and(|v| v != 0)
        };
        let next = free_id(LAST_ID[i].load(Ordering::Relaxed), start, end, taken).unwrap_or_else(|| {
            warn!("np: {f}: no free id in slot {slot} window {start}..={end}");
            start
        });
        *(a as *mut i16) = next;
        LAST_ID[i].store(next, Ordering::Relaxed);
        C_WINDOW_RESEED.fetch_add(1, Ordering::Relaxed);
        info!("np: {f} {cur} -> {next} (slot {slot} window {start}..={end}, {why})");
    }
}

/// Host: pooled objects (coins) each slot's client spawned itself lately: (slot, id, tick ms).
static CLIENT_DROPS: Mutex<Vec<(u8, i16, u64)>> = Mutex::new(Vec::new());
/// The game's own `Droppable._exceptDropperCooldown` default.
const DROPPER_COOLDOWN_MS: u64 = 1500;

fn note_client_drop(slot: u8, id: i16) {
    let now = tick_ms();
    let mut v = lock(&CLIENT_DROPS);
    v.retain(|x| now.saturating_sub(x.2) < DROPPER_COOLDOWN_MS);
    v.push((slot, id, now));
}

/// Ids `slot`'s client spawned within the dropper cooldown.
pub fn recent_client_drops(slot: u8, now: u64) -> Vec<i16> {
    lock(&CLIENT_DROPS).iter().filter(|x| x.0 == slot && now.saturating_sub(x.2) < DROPPER_COOLDOWN_MS).map(|x| x.1).collect()
}

static T_PICKUP: AtomicUsize = AtomicUsize::new(0);
pub static C_PICKUP_REFUSED: AtomicU64 = AtomicU64::new(0);
type PickupFn = unsafe extern "C-unwind" fn(Ptr, Ptr, *const c_void) -> u8;

/// `Wallet.TryToGrabCurrency(pickupObject)`: every automatic coin pickup (the wallet trigger's
/// OnTriggerEnter2D/Stay2D) and the touch pickup (`Player.TryPickupCoin`) go through it. (The
/// first version of this hook sat on `TryPickupCoin`, which only the touch input calls, so it
/// never ran.)
/// - Client: a puppet is a clone of the local monarch, so its wallet ran the local pickup and
///   collected (and despawned) coins near another player's monarch. Puppet wallets never pick up;
///   the host decides and the result arrives as for any remote monarch.
/// - Host: a coin a slot >= 2 client drops arrives as that client's own pool spawn, without the
///   dropper the game's cooldown keys on, so Pk's wallet collected it at once (the drop came back
///   to the wallet, no recruit). Pk does not pick up a coin its own client spawned within the
///   game's dropper cooldown (keyed on the spawned id; every other coin is picked up as usual).
unsafe extern "C-unwind" fn h_pickup(this: Ptr, obj: Ptr, mi: *const c_void) -> u8 {
    let refuse = catch_unwind(|| {
        if this.is_null() || obj.is_null() {
            return false;
        }
        let puppets: Vec<usize> = lock(&PUPPETS).iter().map(|x| x.2).collect();
        let pks: Vec<(u8, usize)> = lock(&PK).iter().map(|x| (x.0, x.1)).collect();
        if puppets.is_empty() && pks.is_empty() {
            return false;
        }
        let Some(rt) = crate::shared().map(|s| &s.rt) else { return false };
        let wallet_of = |p: usize| invoke_inst(rt, p as Ptr, "get_wallet", &mut []).ok();
        if puppets.iter().any(|&p| wallet_of(p) == Some(this)) {
            return true;
        }
        let Some(sl) = pks.iter().find(|x| wallet_of(x.1) == Some(this)).map(|x| x.0) else { return false };
        let ids = recent_client_drops(sl, tick_ms());
        ids.iter().any(|&id| object_for_id(rt, id) == Some(obj))
    })
    .unwrap_or(false);
    if refuse {
        C_PICKUP_REFUSED.fetch_add(1, Ordering::Relaxed);
        return 0;
    }
    tramp!(T_PICKUP, PickupFn)(this, obj, mi)
}

static T_POOLDESPAWN: AtomicUsize = AtomicUsize::new(0);
pub static C_STALE_DESPAWN: AtomicU64 = AtomicU64::new(0);
/// Despawns for an id with no object (dropped; the game would throw).
pub static C_MISSING_DESPAWN: AtomicU64 = AtomicU64::new(0);
type PoolDespawnFn = unsafe extern "C-unwind" fn(Ptr, i16, *const c_void);

/// Host: `NetworkBigBoss.HandleRecvPoolDespawn(PoolDespawn)` (a 2-byte struct: the net id).
/// Every client despawns its own copy of a host object (a coin that was picked up) and tells
/// the host; with N clients the host got N-1 extra despawns of an object already back in its
/// pool ("Trying to despawn ... already in pool"). A client's despawn of a host object
/// (id < 15000) that is no longer active on the host is dropped. So is its despawn of an object
/// another connected client owns: the owner sends its own, and a late echo would take away the
/// next coin the owner made under that id.
unsafe extern "C-unwind" fn h_pool_despawn(this: Ptr, id: i16, mi: *const c_void) {
    // 0 = pass through, 1 = no such object, 2 = stale host object or another client's object.
    let verdict = catch_unwind(|| {
        if !coop::session_active() {
            return 0u8;
        }
        let Some(rt) = crate::shared().map(|s| &s.rt) else { return 0 };
        // Any side: with no object for the id the game calls Pool.Despawn(null), which throws an
        // ArgumentNullException inside Receive (live run 1: it ended the client's poll loop).
        if let Some(c) = ctx_top() {
            if lock(&NET).as_ref().is_some_and(|n| n.np.owned_by_other(c.slot, id)) {
                return 2;
            }
        }
        let Some(go) = object_for_id(rt, id) else { return 1 };
        if id >= 15000 || ctx_top().is_none() {
            return 0;
        }
        if invoke_inst(rt, go, "get_activeSelf", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)) == Some(0) {
            2
        } else {
            0
        }
    })
    .unwrap_or(0);
    if verdict == 1 {
        C_MISSING_DESPAWN.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if verdict == 2 {
        C_STALE_DESPAWN.fetch_add(1, Ordering::Relaxed);
        return;
    }
    tramp!(T_POOLDESPAWN, PoolDespawnFn)(this, id, mi)
}

static T_POOLREG: AtomicUsize = AtomicUsize::new(0);
pub static C_POOL_REID: AtomicU64 = AtomicU64::new(0);
/// Client: registrations of another client's id that would have moved the local counter.
pub static C_COUNTER_HELD: AtomicU64 = AtomicU64::new(0);

/// Before a pool registration under `id`: the dynamic counter's address and value, when `id` is
/// another client's and the counter is inside this client's window (so it is worth keeping).
unsafe fn hold_counter(id: i16) -> Option<(usize, i16)> {
    if id < 16000 {
        return None;
    }
    let (_, start, end) = my_window()?;
    if id >= start && id <= end {
        return None;
    }
    let rt = &crate::shared()?.rt;
    let a = field_addr(rt, postbox(rt)?, "NextDynamicID")?;
    let v = *(a as *const i16);
    (v >= start && v <= end).then_some((a, v))
}

type PoolRegFn = unsafe extern "C-unwind" fn(Ptr, Ptr, i16, *const c_void) -> Ptr;

/// Client: `Pool.RegisterPoolInstance(obj, netIdOverride)`. A pooled instance keeps the net id it
/// last had, and a spawn the client makes itself reuses a client-range id as is. With one client
/// every client-range id was its own; here an instance may carry another client's id (its coin,
/// seen and despawned into this pool), so a local spawn would announce an id that already names
/// another object on the host. Local spawns with a client id outside this client's window take a
/// fresh id from the window instead. Spawns the host asked for (inside a received message) keep
/// theirs, but registering an id above the local counter moves that counter to id + 1
/// (`RegisterObject(obj, id, type)`): another client's coin would push it out of this window and a
/// local spawn before the next tick would take that client's ids. The counter is put back.
unsafe extern "C-unwind" fn h_poolreg(this: Ptr, obj: Ptr, ovr: i16, mi: *const c_void) -> Ptr {
    let id = catch_unwind(|| {
        if ovr < 15000 || RECV_DEPTH.with(|d| d.get()) > 0 {
            return ovr;
        }
        let (slot, cap) = match lock(&NET).as_ref() {
            Some(n) if matches!(n.sess, Sess::Client(_)) => match n.np.my_slot {
                Some(s) => (s, n.np.cap.max(2)),
                None => return ovr,
            },
            _ => return ovr,
        };
        let (a, b) = id_window(slot, cap);
        if ovr >= a && ovr <= b {
            return ovr;
        }
        let n = C_POOL_REID.fetch_add(1, Ordering::Relaxed);
        if n < 10 {
            info!("np: local pool spawn reused client id {ovr} (outside window {a}..={b}); taking a fresh id");
        }
        -1
    })
    .unwrap_or(ovr);
    let held = catch_unwind(|| hold_counter(id)).unwrap_or(None);
    let r = tramp!(T_POOLREG, PoolRegFn)(this, obj, id, mi);
    if let Some((a, v)) = held {
        if *(a as *const i16) != v {
            *(a as *mut i16) = v;
            C_COUNTER_HELD.fetch_add(1, Ordering::Relaxed);
        }
    }
    r
}

static T_FASTSPAWN: AtomicUsize = AtomicUsize::new(0);
static T_ISHOSTID: AtomicUsize = AtomicUsize::new(0);
/// Pooled instances of another client's that a local spawn left alone.
pub static C_FOREIGN_SKIPPED: AtomicU64 = AtomicU64::new(0);
/// `FastSpawn(Vector3, Quaternion, Transform, short netID, bool syncReceipt)`: the two structs
/// go by pointer.
type FastSpawnFn = unsafe extern "C-unwind" fn(Ptr, *const c_void, *const c_void, Ptr, i16, u8, *const c_void) -> Ptr;
type IsHostIdFn = unsafe extern "C-unwind" fn(i16, *const c_void) -> u8;

thread_local! {
    /// This client's window while the game picks an instance for a spawn of its own.
    static SPAWN_WINDOW: Cell<Option<(i16, i16)>> = const { Cell::new(None) };
}

struct SpawnWindow(Option<(i16, i16)>);
impl Drop for SpawnWindow {
    fn drop(&mut self) {
        let prev = self.0;
        let _ = SPAWN_WINDOW.try_with(|w| w.set(prev));
    }
}

/// `Pool.FastSpawn`: a client's own spawn (not one the host asked for) takes any cached instance that does
/// not carry a host id, and keeps that instance's id. With more clients the pool also holds
/// coins other clients made: reusing one announced the new coin under their id, and the host
/// dropped every later message about it as an echo, so nobody could ever pick it up (live
/// 3-player run, campfire payment). See [`h_ishostid`].
unsafe extern "C-unwind" fn h_fastspawn(this: Ptr, pos: *const c_void, rot: *const c_void, parent: Ptr, id: i16, receipt: u8, mi: *const c_void) -> Ptr {
    // `receipt`: the host asked for this spawn, and the game then never asks IsHostNetId.
    let win = if receipt == 0 { catch_unwind(my_window).ok().flatten().map(|(_, a, b)| (a, b)) } else { None };
    let _scope = SpawnWindow(SPAWN_WINDOW.with(|w| w.replace(win)));
    tramp!(T_FASTSPAWN, FastSpawnFn)(this, pos, rot, parent, id, receipt, mi)
}

/// A pooled instance a client with this window must not take for a spawn of its own.
fn foreign_client_id(id: i16, window: Option<(i16, i16)>) -> bool {
    window.is_some_and(|(a, b)| id >= 16000 && (id < a || id > b))
}

/// `NetworkPostbox.IsHostNetId(short)` while the game picks an instance for a client's own
/// spawn: another client's id is as little this client's to use as a host id. FastSpawn then
/// skips the instance and clones a fresh one when nothing else is cached. Unchanged elsewhere.
unsafe extern "C-unwind" fn h_ishostid(id: i16, mi: *const c_void) -> u8 {
    if foreign_client_id(id, SPAWN_WINDOW.with(|w| w.get())) {
        C_FOREIGN_SKIPPED.fetch_add(1, Ordering::Relaxed);
        return 1;
    }
    tramp!(T_ISHOSTID, IsHostIdFn)(id, mi)
}

unsafe extern "C-unwind" fn h_refresh(this: Ptr, mi: *const c_void) {
    tramp!(T_REFRESH, VoidFn)(this, mi);
    let _ = catch_unwind(|| {
        if let Some(s) = crate::shared() {
            reseed_window(&s.rt, "RefreshStorage");
        }
    });
}

/// Host: `UNetRouter.RecvLeaveNow` makes the host leave the whole session. With other clients
/// still playing, a client's LEAVE_NOW only ends that client: the kmp leave handles it.
unsafe extern "C-unwind" fn h_leavenow(this: Ptr, reader: Ptr, mi: *const c_void) {
    let skip = catch_unwind(|| {
        let c = ctx_top()?;
        let others = lock(&NET).as_ref().map(|n| n.np.admitted.iter().any(|p| *p != c.peer)).unwrap_or(false);
        others.then_some(c.peer)
    });
    if let Ok(Some(peer)) = skip {
        C_LEAVENOW_SKIPPED.fetch_add(1, Ordering::Relaxed);
        let _ = catch_unwind(|| info!("np: LEAVE_NOW from peer {peer} with other clients present: that peer only"));
        return;
    }
    tramp!(T_LEAVENOW, ReaderFn)(this, reader, mi)
}

/// Host: `UNetRouter.Disconnect(callback, intentional)` from inside a join scope (the joiner's
/// catch-up timed out) would end the session for every client. Drop that joiner only.
unsafe extern "C-unwind" fn h_disconnect(this: Ptr, cb: Ptr, intentional: bool, mi: *const c_void) {
    let skip = catch_unwind(|| {
        let c = ctx_top().filter(|c| c.join)?;
        if !ROUTING.load(Ordering::Acquire) {
            return None;
        }
        let others = lock(&NET).as_ref().map(|n| n.np.caught.iter().any(|p| *p != c.peer)).unwrap_or(false);
        others.then_some(c.peer)
    });
    if let Ok(Some(peer)) = skip {
        C_DISCONNECT_SKIPPED.fetch_add(1, Ordering::Relaxed);
        let _ = catch_unwind(|| {
            warn!("np: UNetRouter.Disconnect inside peer {peer}'s join scope (catch-up timeout?) with other clients playing: dropping that peer only");
            kick_peer(peer);
        });
        return;
    }
    tramp!(T_DISCONNECT, DisconnectFn)(this, cb, intentional, mi)
}

fn kick_peer(peer: u16) {
    let mut g = lock(&NET);
    let Some(n) = g.as_mut() else { return };
    if let Sess::Host(h) = &mut n.sess {
        let _ = h.kick(peer, kmp_net::RejectReason::Kicked, "join failed");
    }
    n.np.on_left(peer);
    coop::push_event(n, format!("peer {peer}: kicked (join failed)"));
}

// --- pay driver: the real input path with the pay key held (test drivers)

struct PayHold {
    /// Frames of it so far: in the first the key is still up, so that the game selects what the
    /// monarch stands at now (it keeps its selection while the key is down).
    frame: u32,
    /// When the game last ran the pay state. It does not while it waits for a first real input (a
    /// host that booted a saved campaign on the rig): `tick_pay` runs it then.
    seen: u64,
    driven: bool,
    player: usize,
    until: u64,
    down_sent: bool,
    /// The payable selected when the hold began: once it is no longer selected (paid, built,
    /// replaced) the key is released, as a person lets go.
    target: usize,
}
static PAY_HOLD: Mutex<Option<PayHold>> = Mutex::new(None);

/// `UnityEngine.Object` bool conversion: false for a destroyed object.
unsafe fn unity_alive(rt: &Runtime, o: Ptr) -> bool {
    let Some(k) = unity_class(rt, "Object") else { return true };
    let Some(m) = rt.methods_named(k, "op_Implicit", 1).into_iter().next() else { return true };
    rt.invoke(m, std::ptr::null_mut(), &mut [o]).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0).unwrap_or(true)
}
pub static C_PAY_FRAMES: AtomicU64 = AtomicU64::new(0);

/// `Player.UpdatePayState(payKey, payKeyDown, usingTouch)`, called by the player's own update
/// with the input state. While `pay` is armed for this monarch, the pay key reads as held.
unsafe extern "C-unwind" fn h_paystate(this: Ptr, key: bool, down: bool, touch: bool, mi: *const c_void) {
    let forced = catch_unwind(AssertUnwindSafe(|| {
        let mut g = lock(&PAY_HOLD);
        let h = g.as_mut()?;
        if h.player != this as usize {
            return None;
        }
        if tick_ms() > h.until {
            *g = None;
            return None;
        }
        h.seen = tick_ms();
        h.frame += 1;
        if h.frame == 1 {
            return Some((false, false));
        }
        if h.frame == 2 {
            h.target = crate::shared().and_then(|s| invoke_inst(&s.rt, this, "get_selectedPayable", &mut []).ok()).unwrap_or(std::ptr::null_mut()) as usize;
        }
        if h.down_sent && h.target != 0 {
            let cur = crate::shared().and_then(|s| invoke_inst(&s.rt, this, "get_selectedPayable", &mut []).ok()).unwrap_or(std::ptr::null_mut());
            // A payable that was just built is replaced (its object destroyed, Unity's "fake
            // null"): holding the key into that frame threw inside UpdatePayState.
            let alive = !cur.is_null() && crate::shared().map(|s| unity_alive(&s.rt, cur)).unwrap_or(false);
            if cur as usize != h.target || !alive {
                info!("np: pay: selected payable changed after {} frames; key released", C_PAY_FRAMES.load(Ordering::Relaxed));
                *g = None;
                return None;
            }
        }
        let first = !h.down_sent;
        h.down_sent = true;
        C_PAY_FRAMES.fetch_add(1, Ordering::Relaxed);
        Some((true, first))
    }))
    .ok()
    .flatten();
    let (key, down) = forced.unwrap_or((key, down));
    tramp!(T_PAYSTATE, PayStateFn)(this, key, down, touch, mi)
}

/// Test only: a `pay` the game does not run by itself (see [`PayHold::seen`]).
unsafe fn tick_pay(rt: &Runtime) {
    let p = lock(&PAY_HOLD).as_ref().filter(|h| tick_ms().saturating_sub(h.seen) > 200 || h.frame > 0 && h.driven).map(|h| h.player);
    let Some(p) = p else { return };
    if let Some(h) = lock(&PAY_HOLD).as_mut() {
        h.driven = true;
    }
    let (mut a, mut b, mut c) = (0u8, 0u8, 0u8);
    let _ = invoke_inst(rt, p as Ptr, "UpdatePayState", &mut [&mut a as *mut u8 as *mut c_void, &mut b as *mut u8 as *mut c_void, &mut c as *mut u8 as *mut c_void]);
}

// --- steeds (every player rides their own steed; see docs/design/N-PLAYER.md 3.5)

static T_RIDE: AtomicUsize = AtomicUsize::new(0);
static T_STEEDCODE: AtomicUsize = AtomicUsize::new(0);
pub static C_PK_RIDES: AtomicU64 = AtomicU64::new(0);
pub static C_STEED_REMAP: AtomicU64 = AtomicU64::new(0);
type RideFn = unsafe extern "C-unwind" fn(Ptr, Ptr, u8, u8, *const c_void);
type SteedCodeFn = unsafe extern "C-unwind" fn(i32, *const c_void) -> i16;

thread_local! {
    /// Host: the slot (>= 2) whose monarch is inside `Player.Ride` right now.
    static RIDE_SLOT: Cell<u8> = const { Cell::new(0) };
    /// Host: the steed it is getting on.
    static RIDE_STEED: Cell<usize> = const { Cell::new(0) };
}

/// P2's default horse code and the slot block offset it maps to (`P2_BLOCK[1]`).
const P2_DEFAULT_HORSE: i16 = 924;

/// Host: `Player.Ride(steed, replace, applyToCampaign)` on a slot >= 2 monarch (Pk).
/// - The host re-registers the ridden steed under `SteedTypeToCode(type)`. For P2's default
///   horse that is 924, which is the real P2's horse: Pk's horse takes its own block id
///   (base + 1) instead (the `SteedTypeToCode` hook below, while RIDE_SLOT is set).
/// - `applyToCampaign` is forced off: the campaign keeps one steed record per vanilla player,
///   and Pk is not P2.
unsafe extern "C-unwind" fn h_ride(this: Ptr, steed: Ptr, replace: u8, apply: u8, mi: *const c_void) {
    // A content-pack steed keeps its net id, or gets its rider's (content.rs `h_code`).
    let _pack = catch_unwind(AssertUnwindSafe(|| {
        let rt = &crate::shared()?.rt;
        crate::content::RideScope::enter(rt, rider_slot(rt, this), steed)
    }))
    .ok()
    .flatten();
    let slot = catch_unwind(|| {
        let me = this as usize;
        let s = lock(&PK).iter().find(|x| x.1 == me).map(|x| x.0)?;
        let ty = crate::shared().and_then(|sh| sh.rt.get_field::<i32>(steed, "steedType")).unwrap_or(-1);
        let n = C_PK_RIDES.fetch_add(1, Ordering::Relaxed);
        if n < 50 {
            info!("np: slot {s} monarch rides steed type {ty} (replace {replace}, applyToCampaign {apply} -> 0)");
        }
        Some(s)
    })
    .ok()
    .flatten();
    let freed = catch_unwind(AssertUnwindSafe(|| {
        // Client: the horse a puppet gets off stays in the world, and is the host's to move then.
        if replace != 0 || !lock(&PUPPETS).iter().any(|x| x.2 == this as usize) {
            return None;
        }
        let rt = &crate::shared()?.rt;
        rt.get_field::<Ptr>(this, "_steed").filter(|o| !o.is_null() && *o != steed).and_then(|o| net_id_of(rt, o)).filter(|id| is_puppet_id(*id))
    }))
    .ok()
    .flatten();
    if let Some(id) = freed {
        ctrl_send(vec![(kmp_net::HOST_PEER, ready_msg(id))]);
    }
    match slot {
        Some(s) => {
            // Cleared by Drop, so a managed exception unwinding out of Ride cannot leave the
            // slot set (every later SteedTypeToCode, the real P2's included, would be remapped).
            struct RideScope(u8);
            impl Drop for RideScope {
                fn drop(&mut self) {
                    RIDE_SLOT.with(|c| c.set(self.0));
                }
            }
            let prev = RIDE_SLOT.with(|c| c.replace(s));
            RIDE_STEED.with(|c| c.set(steed as usize));
            let _scope = RideScope(prev);
            let old = catch_unwind(AssertUnwindSafe(|| crate::shared()?.rt.get_field::<Ptr>(this, "_steed").filter(|o| !o.is_null()))).ok().flatten();
            tramp!(T_RIDE, RideFn)(this, steed, replace, 0, mi);
            // The horse it got off was driven by its player like the rest of the clone; free, it is
            // the host's, which tells the others where it goes.
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let Some(rt) = crate::shared().map(|s| &s.rt) else { return };
                let Some(go) = old.filter(|o| replace == 0 && *o != steed && crate::overlay::alive(rt, *o)).and_then(|o| invoke_inst(rt, o, "get_gameObject", &mut []).ok()) else { return };
                for ps in components_in_children(rt, go, "PositionSync") {
                    let (mut send, mut rb) = (1u8, 1u8);
                    let _ = invoke_inst(rt, ps, "SetLocalSyncState", &mut [&mut send as *mut u8 as *mut c_void, &mut rb as *mut u8 as *mut c_void]);
                }
            }));
        }
        None => tramp!(T_RIDE, RideFn)(this, steed, replace, apply, mi),
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(rt) = crate::shared().map(|s| &s.rt).filter(|_| is_clone(this)) {
            refresh_highlight(rt, this);
        }
    }));
}

/// A monarch can be paid, so the game keeps a list of the renderers under it that light up when
/// another one stands next to it. It is made once, and a clone's was made with the horse it came
/// with: when that horse was gone, selecting the monarch threw. The list is filled with what is
/// under the clone now (as far as it has room).
unsafe fn refresh_highlight(rt: &Runtime, clone: Ptr) {
    let Ok(go) = invoke_inst(rt, clone, "get_gameObject", &mut []) else { return };
    let Ok(payable) = component(rt, go, ACS, "", "PayablePlayer", true) else { return };
    let Some(list) = rt.get_field::<Ptr>(payable, "_spriteFXs").filter(|l| !l.is_null()) else { return };
    let now = components_in_children(rt, go, "SpriteRendererFX");
    if now.is_empty() {
        return;
    }
    for i in 0..(rt.api.il2cpp_array_length)(list) as usize {
        rt.set_ref_field(list, list as usize + 0x20 + i * 8, now[i % now.len()]);
    }
}

unsafe extern "C-unwind" fn h_steedcode(ty: i32, mi: *const c_void) -> i16 {
    let code = tramp!(T_STEEDCODE, SteedCodeFn)(ty, mi);
    let s = RIDE_SLOT.with(|c| c.get());
    if s < 2 {
        return code;
    }
    // Each vanilla steed type has one id. When another monarch's steed of the type holds it, this
    // one takes the slot's own horse id too.
    let taken = code == P2_DEFAULT_HORSE
        || catch_unwind(|| {
            let rt = &crate::shared()?.rt;
            let go = object_for_id(rt, code).filter(|g| crate::overlay::alive(rt, *g))?;
            let mine = invoke_inst(rt, RIDE_STEED.with(|c| c.get()) as Ptr, "get_gameObject", &mut []).ok()?;
            Some(code < 700 || go == mine)
        })
        .ok()
        .flatten()
            == Some(false);
    if taken {
        C_STEED_REMAP.fetch_add(1, Ordering::Relaxed);
        return sigma(s, P2_DEFAULT_HORSE);
    }
    code
}

static T_STEEDPAY: AtomicUsize = AtomicUsize::new(0);
pub static C_STEED_PAY_REFUSED: AtomicU64 = AtomicU64::new(0);
type SteedPayFn = unsafe extern "C-unwind" fn(Ptr, Ptr, *const c_void) -> u8;

/// `Steed.CanPay(player)`: a steed is offered for payment when the game thinks nobody rides it.
/// A slot >= 2 monarch (Pk on the host, a puppet on a client) is a clone whose steed the game
/// does not count as ridden, so the host paid for P3's steed and both monarchs ended up on it
/// (with an NRE in Steed.SetMode). Refuse a steed that any other monarch rides.
unsafe extern "C-unwind" fn h_steed_canpay(this: Ptr, payer: Ptr, mi: *const c_void) -> u8 {
    let r = tramp!(T_STEEDPAY, SteedPayFn)(this, payer, mi);
    if r == 0 {
        return r;
    }
    let ridden = catch_unwind(AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return false };
        let rt = &sh.rt;
        let mut ms: Vec<Ptr> = Vec::new();
        ms.extend(player(rt, false));
        ms.extend(player(rt, true));
        ms.extend(lock(&PK).iter().map(|x| x.1 as Ptr));
        ms.extend(lock(&PUPPETS).iter().map(|x| x.2 as Ptr));
        ms.into_iter().filter(|m| !m.is_null() && *m != payer).any(|m| rt.get_field::<Ptr>(m, "_steed") == Some(this))
    }))
    .unwrap_or(false);
    if ridden {
        if C_STEED_PAY_REFUSED.fetch_add(1, Ordering::Relaxed) < 5 {
            info!("np: Steed.CanPay refused: another monarch rides this steed");
        }
        return 0;
    }
    r
}

// --- who paid (Payable.RecvPay)

/// In a payment message, "player 100 + slot" names the payer by global slot. The game writes 0 for
/// the host and 1 for its one client, and reads every other number as its own playerTwo.
const PAYER_BASE: i32 = 100;

static T_RECVPAY: AtomicUsize = AtomicUsize::new(0);
/// Client: another player's payments played on that player's monarch here.
pub static C_PAY_FOR_OTHER: AtomicU64 = AtomicU64::new(0);

/// The next int the game will read from a received message (`ByteBuffer`), in place.
unsafe fn next_int(rt: &Runtime) -> Option<*mut i32> {
    let k = rt.class(ACS, "", "ByteBuffer")?;
    let at = rt.get_static_field::<i16>(k, "index").filter(|i| *i >= 0)? as usize;
    let buf = rt.get_static_field::<usize>(k, "internalBuffer")? as Ptr;
    if buf.is_null() || at + 4 > (rt.api.il2cpp_array_length)(buf) as usize {
        return None;
    }
    Some((buf as usize + 0x20 + at) as *mut i32)
}

/// What a client makes of the payer in an approved (or denied) payment.
#[derive(Debug, PartialEq, Eq)]
enum Payer {
    /// As the game sent it: the host, nobody.
    Game,
    Me,
    Slot(u8),
}

fn payer_of(id: i32, me: Option<u8>) -> Payer {
    match u8::try_from(id.saturating_sub(PAYER_BASE)) {
        Ok(s) if Some(s) == me => Payer::Me,
        Ok(s) if (1..=MAX_SLOT).contains(&s) => Payer::Slot(s),
        _ => Payer::Game,
    }
}

/// `Payable.RecvPay()`: a client asks the host to approve a payment, and the host tells everyone
/// what it decided; on an approval every copy runs `Pay` for the payer, which for a steed is the
/// payer's `Ride`. The message carries the game's player number, 1 for every client, so each of
/// the others took the payment for its own (it got on the steed player 2 had bought, and a denied
/// payment would have paid it back). The host now writes the payer's slot into the request before
/// the game reads it, and the answer carries it along. The payer reads it as "1" again; another
/// client runs the message with the payer's puppet as its playerTwo.
unsafe extern "C-unwind" fn h_recvpay(this: Ptr, mi: *const c_void) {
    struct Swap(Ptr, usize, Ptr);
    impl Drop for Swap {
        fn drop(&mut self) {
            if let Some(s) = crate::shared() {
                unsafe { s.rt.set_ref_field(self.0, self.1, self.2) };
            }
        }
    }
    // Some(swap): go on; None: there is nobody here to do it for.
    let r = catch_unwind(AssertUnwindSafe(|| {
        let Some(rt) = crate::shared().map(|s| &s.rt).filter(|_| coop::session_active()) else { return Some(None) };
        let Some(id) = next_int(rt) else { return Some(None) };
        if let Some(c) = ctx_top() {
            if std::ptr::read_unaligned(id) == 1 {
                std::ptr::write_unaligned(id, PAYER_BASE + c.slot as i32);
            }
            return Some(None);
        }
        match payer_of(std::ptr::read_unaligned(id), client_slot()) {
            Payer::Game => Some(None),
            Payer::Me => {
                std::ptr::write_unaligned(id, 1);
                Some(None)
            }
            Payer::Slot(s) => {
                let puppet = lock(&PUPPETS).iter().find(|x| x.0 == s).map(|x| x.2 as Ptr);
                let (Some(p), Some(k)) = (puppet, kingdom(rt)) else {
                    info!("np: slot {s} paid for a {}, but has no puppet here", rt.class_name_of(this));
                    // Only a steed acts on the payer alone; the rest is for the world to see.
                    return (rt.class_name_of(this) != "Steed").then_some(None);
                };
                let a = p2_addr(rt, k)?;
                let swap = Swap(k, a, *(a as *const Ptr));
                rt.set_ref_field(k, a, p);
                C_PAY_FOR_OTHER.fetch_add(1, Ordering::Relaxed);
                Some(Some(swap))
            }
        }
    }))
    .unwrap_or(Some(None));
    if let Some(_swap) = r {
        tramp!(T_RECVPAY, VoidFn)(this, mi);
    }
}

// --- island arrival (host): P3+ land with everyone else

static T_STARTPOS: AtomicUsize = AtomicUsize::new(0);
pub static C_PK_PLACED: AtomicU64 = AtomicU64::new(0);
type StartPosFn = unsafe extern "C-unwind" fn(Ptr, Ptr, Ptr, Ptr, Ptr, u8, u8, u8, *const c_void);

/// Host: `CampaignSaveData.ApplyStartPosition(p1, p2, boat, wreck, sailingIn, newReign, newIsland)`
/// places the two vanilla monarchs on an island (load, arrival by boat). Every slot >= 2 monarch
/// (Pk) is put at P2's spot (P1's when P2 is absent) so all players start the island together;
/// the client then drives its Pk from there.
unsafe extern "C-unwind" fn h_startpos(this: Ptr, p1: Ptr, p2: Ptr, boat: Ptr, wreck: Ptr, sail: u8, reign: u8, newi: u8, mi: *const c_void) {
    tramp!(T_STARTPOS, StartPosFn)(this, p1, p2, boat, wreck, sail, reign, newi, mi);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(sh) = crate::shared() else { return };
        let rt = &sh.rt;
        let anchor = if !p2.is_null() { p2 } else { p1 };
        if anchor.is_null() {
            return;
        }
        let Some(x) = pos_x(rt, anchor) else { return };
        let pks: Vec<(u8, usize)> = lock(&PK).iter().map(|x| (x.0, x.1)).collect();
        for (slot, pk) in pks {
            let r = set_x(rt, pk as Ptr, x);
            C_PK_PLACED.fetch_add(1, Ordering::Relaxed);
            info!("np: island start (sailingIn {sail}, newIsland {newi}): slot {slot} monarch placed at x={x:.1} -> {r:?}");
        }
    }));
}

pub unsafe fn install_m5(rt: &Runtime) -> Vec<String> {
    let mut report = Vec::new();
    let mut hook = |class: &str, method: &str, argc: i32, h: usize, slot: &'static AtomicUsize| {
        let ptr = rt.class(ACS, "", class).and_then(|k| rt.method(k, method, argc)).and_then(|m| rt.method_pointer(m)).filter(|p| rt.in_module(*p));
        match ptr {
            Some(p) => match crate::detour::hook(p, crate::mods::MULTIPLAYER, h, slot) {
                Ok(hk) => {
                    let line = format!("{class}.{method} at GameAssembly+0x{:X} (stole {})", p - rt.base, hk.stolen);
                    info!("np: hooked {line}");
                    report.push(line);
                }
                Err(e) => error!("np: cannot hook {class}.{method}: {e}"),
            },
            None => error!("np: {class}.{method}/{argc} not found"),
        }
    };
    hook("UNetRouter", "RecvP2SelectSkin", 1, h_skin as *const () as usize, &T_SKIN);
    hook("NetworkPostbox", "RefreshStorage", 0, h_refresh as *const () as usize, &T_REFRESH);
    hook("Pool", "RegisterPoolInstance", 2, h_poolreg as *const () as usize, &T_POOLREG);
    hook("NetworkPostbox", "IsHostNetId", 1, h_ishostid as *const () as usize, &T_ISHOSTID);
    hook("Pool", "AttemptSpawnSync", 4, h_spawn_sync as *const () as usize, &T_SPAWN_SYNC);
    hook("Pool", "DespawnOrDestroy", 2, h_despawn_or as *const () as usize, &T_DESPAWN_OR);
    hook("Pool", "FastSpawn", 5, h_fastspawn as *const () as usize, &T_FASTSPAWN);
    hook("NetworkBigBoss", "HandleRecvPoolDespawn", 1, h_pool_despawn as *const () as usize, &T_POOLDESPAWN);
    hook("Wallet", "TryToGrabCurrency", 1, h_pickup as *const () as usize, &T_PICKUP);
    hook("UNetRouter", "RecvLeaveNow", 1, h_leavenow as *const () as usize, &T_LEAVENOW);
    hook("UNetRouter", "Disconnect", 2, h_disconnect as *const () as usize, &T_DISCONNECT);
    hook("Player", "UpdatePayState", 3, h_paystate as *const () as usize, &T_PAYSTATE);
    hook("Player", "Ride", 3, h_ride as *const () as usize, &T_RIDE);
    hook("NetworkPostbox", "SteedTypeToCode", 1, h_steedcode as *const () as usize, &T_STEEDCODE);
    hook("CampaignSaveData", "ApplyStartPosition", 7, h_startpos as *const () as usize, &T_STARTPOS);
    hook("Steed", "CanPay", 1, h_steed_canpay as *const () as usize, &T_STEEDPAY);
    hook("Payable", "RecvPay", 0, h_recvpay as *const () as usize, &T_RECVPAY);
    report
}

// --- per-peer leave (host)

/// Deactivates and destroys a cloned monarch, taking its ids out of NetworkPostbox first.
unsafe fn destroy_clone(rt: &Runtime, p: Ptr, id: i16, name: &str) {
    for m in ["CancelTransaction", "DropFloatingCurrency"] {
        if let Err(e) = invoke_inst(rt, p, m, &mut []) {
            warn!("np: {name}: {m} failed: {e}");
        }
    }
    let mut force: u8 = 0;
    let _ = invoke_inst(rt, p, "DumpPassenger", &mut [&mut force as *mut u8 as *mut c_void]);
    let Ok(go) = invoke_inst(rt, p, "get_gameObject", &mut []) else { return };
    if let Some(pb) = postbox(rt) {
        let mut ty: i32 = 1;
        let mut sid = id;
        let r = invoke_inst(rt, pb, "DeregisterObject", &mut [go, &mut sid as *mut i16 as *mut c_void, &mut ty as *mut i32 as *mut c_void]);
        // Its steed, under the block's +1 id or, for a steed it got later, that one's own.
        let steeds: Vec<i16> = components_in_children(rt, go, "Steed").into_iter().filter_map(|st| deregister(rt, st)).collect();
        info!("np: {name}: deregistered id {id} (steed ids {steeds:?}) -> {:?}", r.map(|_| ()));
    }
    let mut off: u8 = 0;
    let _ = invoke_inst(rt, go, "SetActive", &mut [&mut off as *mut u8 as *mut c_void]);
    if let Some(m) = unity_class(rt, "Object").and_then(|k| rt.methods_named(k, "Destroy", 1).into_iter().next()) {
        let _ = rt.invoke(m, std::ptr::null_mut(), &mut [go]);
    }
    info!("np: {name}: removed");
}

/// A player left: its clone goes. A slot >= 2 player leaves a steed it paid for in the world, and
/// the horse it started on and left for that one goes with it: its id is the slot's, and the next
/// player in that slot needs it. (Player 2's monarch stays on the host, so its steeds do too.)
unsafe fn remove_player(rt: &Runtime, slot: u8, p: Ptr, id: i16, name: &str) {
    if slot >= 2 {
        crate::steeds::leave_behind(rt, p, name);
    }
    destroy_clone(rt, p, id, name);
    let Some(go) = object_for_id(rt, id + 1).filter(|g| slot >= 2 && crate::overlay::alive(rt, *g)) else { return };
    let Ok(tr) = invoke_inst(rt, go, "get_transform", &mut []) else { return };
    // Somebody else may have bought it.
    let ridden = seen_monarchs(rt).iter().filter_map(|m| rt.get_field::<Ptr>(m.monarch as Ptr, "_steed")).any(|s| !s.is_null() && invoke_inst(rt, s, "get_gameObject", &mut []).ok() == Some(go));
    if !ridden {
        deregister(rt, tr);
        crate::overlay::destroy(rt, go);
        info!("np: slot {slot}: the horse it left behind is gone too (id {})", id + 1);
    }
}

/// Host main thread: game-side teardown for peers that left.
unsafe fn process_leaves(rt: &Runtime) {
    loop {
        let item = {
            let mut g = lock(&NET);
            let Some(n) = g.as_mut() else { return };
            let Some(peer) = n.np.left_queue.pop_front() else { return };
            let slot = n.np.slots.remove(&peer);
            let was_joining = n.np.joining == Some(peer);
            n.np.admitted.remove(&peer);
            n.np.caught.remove(&peer);
            n.np.ready.remove(&peer);
            n.np.wsync_sent.remove(&peer);
            n.np.held.retain(|(p, _), _| *p != peer);
            n.np.held_since.retain(|(p, _), _| *p != peer);
            n.accepted.remove(&peer);
            if was_joining {
                n.np.joining = None;
                n.np.join_gap.clear();
                n.np.gap_ids.clear();
                GAP_OPEN.store(false, Ordering::Release);
            }
            // The others' puppets of this player are gone: hold traffic about its block for them
            // again until a rejoin's puppet is ready (else the new Pk's first CRPCs reach clients
            // with no object for that id).
            if let Some(sl) = slot {
                for (p, m) in n.np.drop_held_for(sl) {
                    send_game(n, p, &[m], "held coin, player left");
                }
                let slots = n.np.slots.clone();
                for (p, set) in n.np.ready.iter_mut() {
                    let ps = slots.get(p).copied().unwrap_or(1);
                    set.retain(|w| block_owner(sigma(ps, *w)) != Some(sl));
                }
            }
            // Others must forget this player's puppet (ids as each of them sees them).
            let others: Vec<(u16, u8)> = n.np.caught.iter().map(|p| (*p, n.np.slots.get(p).copied().unwrap_or(1))).collect();
            let remaining = n.np.admitted.len();
            coop::push_event(n, format!("peer {peer} (slot {slot:?}) leaving; {remaining} client(s) remain"));
            (peer, slot, was_joining, others, remaining)
        };
        let (peer, slot, was_joining, others, remaining) = item;
        ANY_CAUGHT.store(lock(&NET).as_ref().map(|n| !n.np.caught.is_empty()).unwrap_or(false), Ordering::Release);
        if let Some(sl) = slot {
            let gone: Vec<(u16, Vec<u8>)> = others
                .iter()
                .map(|(p, ps)| {
                    let mut v = vec![OP_GONE, sl];
                    v.extend_from_slice(&sigma(*ps, monarch_id(sl)).to_le_bytes());
                    (*p, v)
                })
                .collect();
            ctrl_send(gone);
            send_roster(rt);
        }
        let router = router(rt);
        if remaining == 0 {
            // Last client gone: the vanilla single-client teardown, then a clean slate so the
            // next client takes the vanilla first-peer path again.
            if let Some(r) = router {
                let res = invoke_inst(rt, r, "Server_HandleOnDisconnect", &mut []);
                info!("np: last client (peer {peer}) left: Server_HandleOnDisconnect -> {res:?}");
            }
            let pks: Vec<(u8, usize, usize)> = std::mem::take(&mut *lock(&PK));
            for (s, p, h) in pks {
                remove_player(rt, s, p as Ptr, base(s), &format!("Player {} (kmp)", s + 1));
                (rt.api.il2cpp_gchandle_free)(h);
            }
            clear_host_skins();
            if let Some(n) = lock(&NET).as_mut() {
                n.np.first = None;
                n.np.slots.clear();
                n.np.joining = None;
                n.np.admit_queue.clear();
            }
            GAP_OPEN.store(false, Ordering::Release);
            ROUTING.store(false, Ordering::Release);
            ANY_CAUGHT.store(false, Ordering::Release);
            continue;
        }
        match slot {
            Some(1) => {
                // The real P2's client left while others play: the vanilla per-client part of
                // the disconnect (P2 hidden, its transaction cancelled, P2StateChanged(false)),
                // not Server_HandleOnDisconnect (that one ends the whole connection).
                let boss = coop::static_obj(rt, "NetworkBigBoss", "get_Instance");
                let res = boss.map(|b| invoke_inst(rt, b, "Server_OnClientDisconnected", &mut []));
                info!("np: slot 1 (peer {peer}) left: Server_OnClientDisconnected -> {res:?}");
            }
            Some(s) if s >= 2 => {
                let entry = {
                    let mut pk = lock(&PK);
                    let i = pk.iter().position(|x| x.0 == s);
                    i.map(|i| pk.remove(i))
                };
                if let Some((_, p, h)) = entry {
                    remove_player(rt, s, p as Ptr, base(s), &format!("Player {} (kmp)", s + 1));
                    (rt.api.il2cpp_gchandle_free)(h);
                }
                lock(&SKINS).as_mut().map(|m| m.remove(&s));
            }
            _ => {}
        }
        if was_joining {
            // Its catch-up / world-sync routines may still run for nobody; the raw flags go back
            // to "someone is connected and caught up" for the remaining clients.
            if let Some(r) = router {
                set_bool(rt, r, "host_hasClientConnected", true);
                set_bool(rt, r, "host_hasClientCaughtUp", true);
            }
            warn!("np: peer {peer} left during its join");
        }
    }
}

// --- client: puppets leave, skins, id windows

unsafe fn tick_client_m5(rt: &Runtime) {
    let (gone, skins, lose) = {
        let mut g = lock(&NET);
        let Some(n) = g.as_mut() else { return };
        (n.np.gone_queue.drain(..).collect::<Vec<u8>>(), std::mem::take(&mut n.np.skin_queue), std::mem::take(&mut n.np.lose_pending))
    };
    if lose {
        crate::rules::client_lose(rt);
    }
    for slot in gone {
        let entry = {
            let mut pp = lock(&PUPPETS);
            pp.iter().position(|x| x.0 == slot).map(|i| pp.remove(i))
        };
        if let Some((_, id, p, h)) = entry {
            remove_player(rt, slot, p as Ptr, id, &format!("Player {} (kmp puppet)", slot + 1));
            (rt.api.il2cpp_gchandle_free)(h);
        }
        lock(&CLIENT_SKINS).as_mut().map(|m| m.remove(&slot));
    }
    let mut keep = VecDeque::new();
    for (slot, mt) in skins {
        lock(&CLIENT_SKINS).get_or_insert_with(HashMap::new).insert(slot, mt);
        let p = lock(&PUPPETS).iter().find(|x| x.0 == slot).map(|x| x.2 as Ptr);
        match p {
            Some(p) => match apply_model(rt, p, mt) {
                Ok(()) => info!("np: puppet slot {slot} now MonarchType {mt}"),
                Err(e) => warn!("np: puppet slot {slot} skin {mt} failed: {e}"),
            },
            // The puppet is not built yet: tick_client applies CLIENT_SKINS when it is.
            None => keep.push_back((slot, mt)),
        }
    }
    drop(keep);
    reseed_window(rt, "tick");
}

/// Client: slot -> MonarchType for puppets (applied when the puppet is created).
static CLIENT_SKINS: Mutex<Option<HashMap<u8, i32>>> = Mutex::new(None);

// --- client leave (test driver and the graceful path)

static LEAVE_AT: AtomicU64 = AtomicU64::new(0);

/// Client: destroy every puppet and forget the session's per-player state.
unsafe fn clear_client_state(rt: &Runtime) {
    let pp: Vec<(u8, i16, usize, usize)> = std::mem::take(&mut *lock(&PUPPETS));
    for (s, id, p, h) in pp {
        destroy_clone(rt, p as Ptr, id, &format!("Player {} (kmp puppet)", s + 1));
        (rt.api.il2cpp_gchandle_free)(h);
    }
    *lock(&CLIENT_SKINS) = None;
}

/// Main thread, client: `leave` armed -> the game's own disconnect now, the kmp session close a
/// few seconds later (so the game's last messages go out first).
pub unsafe fn tick_leave(rt: &Runtime) -> bool {
    let at = LEAVE_AT.load(Ordering::Acquire);
    if at == 0 || tick_ms() < at {
        return false;
    }
    LEAVE_AT.store(0, Ordering::Release);
    clear_client_state(rt);
    if let Some(mut n) = lock(&NET).take() {
        if let Sess::Client(c) = &mut n.sess {
            c.close();
        }
    }
    coop::session_closed();
    info!("np: left: kmp session closed, puppets removed");
    true
}

// --- test drivers (ctl)

fn err(e: impl Into<String>) -> Json {
    Json::obj().with("ok", false).with("error", e.into())
}

unsafe fn local_player(rt: &Runtime) -> Option<Ptr> {
    let client = lock(&NET).as_ref().map(|n| matches!(n.sess, Sess::Client(_))).unwrap_or(false);
    player(rt, client)
}

unsafe fn wallet_coins(rt: &Runtime, p: Ptr) -> Option<i32> {
    let w = invoke_inst(rt, p, "get_wallet", &mut []).ok().filter(|w| !w.is_null())?;
    let mut c: i32 = 0;
    invoke_inst(rt, w, "GetCurrency", &mut [&mut c as *mut i32 as *mut c_void]).ok().and_then(|b| rt.unbox::<i32>(b))
}

fn cmd_leave(_: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    unsafe {
        let client = lock(&NET).as_ref().map(|n| matches!(n.sess, Sess::Client(_))).unwrap_or(false);
        if !client {
            return err("not a kmp client");
        }
        let r = leave_game(rt);
        coop::auto_pause_after_leave();
        Json::obj().with("game_disconnect", r)
    }
}

/// Client: the game's own disconnect now, the kmp session close 3 s later (main thread).
pub(crate) unsafe fn leave_game(rt: &Runtime) -> String {
    let boss = coop::static_obj(rt, "NetworkBigBoss", "get_Instance");
    let r = boss.map(|b| invoke_inst(rt, b, "Disconnect", &mut [std::ptr::null_mut()]));
    arm_leave_close(3000);
    info!("np: leave: NetworkBigBoss.Disconnect(null) -> {r:?}; kmp session closes in 3 s");
    format!("{r:?}")
}

/// Close the kmp client session (and remove puppets) `ms` from now, unless already armed.
pub(crate) fn arm_leave_close(ms: u64) {
    let _ = LEAVE_AT.compare_exchange(0, tick_ms() + ms, Ordering::AcqRel, Ordering::Relaxed);
}

/// `pay {ms?}`: holds the local monarch's pay key (the real input path) for `ms`.
fn cmd_pay(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    unsafe {
        let Some(p) = local_player(rt) else { return err("local monarch not found") };
        let ms = req.num("ms").unwrap_or(4000.0) as u64;
        let sel = invoke_inst(rt, p, "get_selectedPayable", &mut []).ok().filter(|x| !x.is_null());
        let sel_name = sel.map(|x| format!("{} at x {:?}", rt.class_name_of(x), pos_x(rt, x)));
        *lock(&PAY_HOLD) = Some(PayHold { player: p as usize, until: tick_ms() + ms, frame: 0, seen: tick_ms(), driven: false, down_sent: false, target: sel.map(|x| x as usize).unwrap_or(0) });
        info!("np: pay: holding the pay key for {ms} ms (selected payable {sel_name:?}, coins {:?})", wallet_coins(rt, p));
        Json::obj().with("selected", sel_name).with("coins", wallet_coins(rt, p)).with("x", pos_x(rt, p).map(|x| x as f64))
    }
}

/// `payables {class?}`: the nearest Payable objects to the local monarch (class, x, distance).
/// `coins`: every DroppableCurrency with its pickup state (x, fake, policy, droppedBy, dropper,
/// active), for recruit debugging.
fn cmd_coins(_: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    unsafe {
        let Some(k) = rt.class(ACS, "", "DroppableCurrency") else { return err("DroppableCurrency not found") };
        let Some(t) = rt.type_object(k) else { return err("type object") };
        let Some(ok) = unity_class(rt, "Object") else { return err("UnityEngine.Object") };
        let Some(m) = rt.methods_named(ok, "FindObjectsOfType", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)) else { return err("FindObjectsOfType") };
        let arr = match rt.invoke(m, std::ptr::null_mut(), &mut [t]) {
            Ok(a) if !a.is_null() => a,
            _ => return err("FindObjectsOfType failed"),
        };
        let n = (rt.api.il2cpp_array_length)(arr) as usize;
        let mut out = Vec::new();
        for i in 0..n.min(200) {
            let o = *((arr as usize + 0x20 + i * 8) as *const Ptr);
            let dropper = rt.get_field::<Ptr>(o, "dropper").filter(|p| !p.is_null()).map(|g| go_name(rt, g)).unwrap_or_default();
            out.push(
                Json::obj()
                    .with("x", pos_x(rt, o).map(|x| (x as f64 * 100.0).round() / 100.0).unwrap_or(f64::NAN))
                    .with("fake", rt.get_field::<u8>(o, "_fake").map(|v| v != 0))
                    .with("policy", rt.get_field::<i32>(o, "_currentPolicy").map(|v| v as i64))
                    .with("dropped_by", rt.get_field::<i32>(o, "droppedBy").map(|v| v as i64))
                    .with("not_dropper", rt.get_field::<u8>(o, "notDropperTarget").map(|v| v != 0))
                    .with("dropper", dropper),
            );
        }
        Json::obj().with("count", n).with("coins", Json::Arr(out))
    }
}

fn cmd_payables(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    let class = req.str("class").unwrap_or("Payable");
    unsafe {
        let Some(k) = rt.class(ACS, "", class) else { return err(format!("{class} not found")) };
        let Some(t) = rt.type_object(k) else { return err("type object") };
        let Some(ok) = unity_class(rt, "Object") else { return err("UnityEngine.Object") };
        let Some(m) = rt.methods_named(ok, "FindObjectsOfType", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)) else { return err("FindObjectsOfType") };
        let arr = match rt.invoke(m, std::ptr::null_mut(), &mut [t]) {
            Ok(a) if !a.is_null() => a,
            _ => return err("FindObjectsOfType failed"),
        };
        let me = local_player(rt).and_then(|p| pos_x(rt, p)).unwrap_or(0.0);
        let n = (rt.api.il2cpp_array_length)(arr) as usize;
        let mut v: Vec<(f32, String, f32)> = Vec::new();
        for i in 0..n.min(2000) {
            let o = *((arr as usize + 0x20 + i * 8) as *const Ptr);
            if let Some(x) = pos_x(rt, o) {
                v.push(((x - me).abs(), rt.class_name_of(o), x));
            }
        }
        v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let top: Vec<Json> = v.iter().take(req.num("n").unwrap_or(15.0) as usize).map(|(d, c, x)| Json::obj().with("class", c.clone()).with("x", (*x as f64 * 100.0).round() / 100.0).with("dist", (*d as f64 * 100.0).round() / 100.0)).collect();
        Json::obj().with("count", n).with("me_x", me as f64).with("nearest", top)
    }
}

/// `ids {from, to}`: which ids in [from, to] NetworkPostbox has registered (both id types), plus
/// the local id counters. The probe for the P3+ fixed-id blocks (800-898).
fn cmd_ids(req: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    let from = req.num("from").unwrap_or(700.0) as i32;
    let to = req.num("to").unwrap_or(899.0) as i32;
    unsafe {
        let Some(pb) = postbox(rt) else { return err("NetworkPostbox.Instance is null") };
        let mut out = Json::obj();
        for dict in ["SemiStaticObjects", "DynamicObjects"] {
            let Some(d) = rt.get_field::<Ptr>(pb, dict).filter(|p| !p.is_null()) else {
                out.set(dict, "missing");
                continue;
            };
            let count = invoke_inst(rt, d, "get_Count", &mut []).ok().and_then(|b| rt.unbox::<i32>(b));
            let mut hits = Vec::new();
            for id in from..=to {
                let mut k = id as i16;
                let has = invoke_inst(rt, d, "ContainsKey", &mut [&mut k as *mut i16 as *mut c_void]).ok().and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0);
                if has == Some(true) {
                    hits.push(Json::from(id));
                }
            }
            out.set(dict, Json::obj().with("count", count).with("ids_in_range", hits));
        }
        // What this game shows: the dynamic objects in range that are in the scene now.
        if req.bool("active") == Some(true) {
            let mut v = Vec::new();
            for id in from..=to {
                let Some(go) = object_for_id(rt, id as i16) else { continue };
                if !unity_alive(rt, go) {
                    v.push(Json::from(format!("{id}:<destroyed>")));
                } else if invoke_inst(rt, go, "get_activeInHierarchy", &mut []).ok().and_then(|b| rt.unbox::<u8>(b)) == Some(1) {
                    v.push(Json::from(format!("{id}:{}", go_name(rt, go))));
                }
            }
            out.set("active", v);
        }
        for f in ["NextDynamicID", "NextSemiStaticID"] {
            out.set(f, rt.get_field::<i16>(pb, f).map(|v| v as i32));
        }
        let (slot, cap) = lock(&NET).as_ref().map(|n| (n.np.my_slot, n.np.cap)).unwrap_or((None, 0));
        if let Some(sl) = slot {
            let (a, b) = id_window(sl, cap.max(2));
            out.set("window", format!("{a}..={b}"));
        }
        out
    }
}

/// `inject {slot, hex}` (host, test only): one batch of raw game messages to that slot's player,
/// as if the game had sent them (a message that throws there, followed by others).
fn cmd_inject(req: &Json) -> Json {
    let Some(slot) = req.num("slot").map(|s| s as u8) else { return err("need slot") };
    let hex: Vec<u8> = req.str("hex").unwrap_or("").bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let body: Option<Vec<u8>> = hex.chunks(2).map(|c| std::str::from_utf8(c).ok().and_then(|s| u8::from_str_radix(s, 16).ok())).collect();
    let Some(body) = body.filter(|b| !b.is_empty() && hex.len() % 2 == 0) else { return err("need hex: whole messages, without the count") };
    let mut pkt = vec![0x7f, 0x7f];
    pkt.extend_from_slice(&body);
    let (spans, _) = walk(&pkt);
    if spans.iter().map(|s| s.1).sum::<usize>() != body.len() {
        return err("the messages do not parse");
    }
    let msgs: Vec<Vec<u8>> = spans.iter().map(|(o, l)| pkt[*o..*o + *l].to_vec()).collect();
    let mut g = lock(&NET);
    let Some(n) = g.as_mut().filter(|n| matches!(n.sess, Sess::Host(_))) else { return err("not a host") };
    let Some(p) = n.np.slots.iter().find(|x| *x.1 == slot).map(|x| *x.0) else { return err("no player in that slot") };
    send_game(n, p, &msgs, "inject");
    Json::obj().with("peer", p).with("messages", msgs.len())
}

/// `throwtest`: runs a managed method that throws (Int32.Parse of a non-number) through the
/// scoped dispatch, so the re-logging of swallowed exceptions can be checked in Player.log.
fn cmd_throwtest(_: &Json) -> Json {
    let Some(s) = crate::shared() else { return err("runtime not up") };
    let rt = &s.rt;
    unsafe {
        let Some(k) = rt.class("mscorlib.dll", "System", "Int32") else { return err("System.Int32 not found") };
        let Some(m) = rt.methods_named(k, "Parse", 1).into_iter().find(|m| rt.param_type_name(*m, 0) == "System.String") else { return err("Int32.Parse(String) not found") };
        let before = C_EXC_RELOGGED.load(Ordering::Relaxed);
        let arg = rt.new_string("kmp-throwtest-not-a-number");
        let r = scoped_invoke(rt, (Ctx { peer: 0, slot: 1, join: false, reply: false }, None), 0, m, std::ptr::null_mut(), &mut [arg]);
        Json::obj().with("scoped_invoke", format!("{:?}", r.map(|_| ()))).with("relogged", C_EXC_RELOGGED.load(Ordering::Relaxed) - before).with("last_exception", lock(&LAST_EXC).clone())
    }
}

pub fn register_commands() {
    for c in [
        crate::ctl::Command { name: "leave", main_thread: true, handler: cmd_leave, help: "client: leave the co-op session (game disconnect, then kmp close after 3 s)" },
        crate::ctl::Command { name: "pay", main_thread: true, handler: cmd_pay, help: "{ms?}: hold the local monarch's pay key (Player.UpdatePayState input) for ms" },
        crate::ctl::Command { name: "coins", main_thread: true, handler: cmd_coins, help: "every DroppableCurrency: x, fake, policy, droppedBy, dropper (recruit debugging)" },
        crate::ctl::Command { name: "payables", main_thread: true, handler: cmd_payables, help: "{class?, n?}: nearest Payable objects to the local monarch" },
        crate::ctl::Command { name: "ids", main_thread: true, handler: cmd_ids, help: "{from?, to?, active?}: registered NetworkPostbox ids in a range + id counters; active: also id:name of the dynamic ones in the scene" },
        crate::ctl::Command { name: "inject", main_thread: false, handler: cmd_inject, help: "{slot, hex}: host: raw game messages to one player in one packet (tests a message that throws there)" },
        crate::ctl::Command { name: "throwtest", main_thread: true, handler: cmd_throwtest, help: "throw a managed exception through the scoped dispatch (re-log check)" },
    ] {
        crate::ctl::register(c);
    }
}

// ------------------------------------------------------------------ status

/// Every player's x by GLOBAL slot (0 = host, 1 = first client, 2.. = later clients), as this
/// instance sees them.
pub unsafe fn players_json(rt: &Runtime) -> Json {
    let (host, my_slot) = {
        let g = lock(&NET);
        match g.as_ref() {
            Some(n) => (matches!(n.sess, Sess::Host(_)), n.np.my_slot),
            None => (true, None),
        }
    };
    let mut v: Vec<Json> = Vec::new();
    let mut add = |slot: u8, what: &str, p: Option<Ptr>| {
        v.push(
            Json::obj()
                .with("slot", slot as i32)
                .with("src", what)
                .with("x", p.and_then(|p| pos_x(rt, p)).map(|x| x as f64))
                .with("coins", p.and_then(|p| wallet_coins(rt, p)))
                .with("model", p.and_then(|p| model_of(rt, p)))
                .with("steed", p.and_then(|p| rt.get_field::<Ptr>(p, "_steed")).filter(|s| !s.is_null()).and_then(|s| rt.get_field::<i32>(s, "steedType")))
                .with("steed_obj", p.and_then(|p| rt.get_field::<Ptr>(p, "_steed")).filter(|s| !s.is_null()).map(|s| format!("{:x}", s as usize & 0xffffff))),
        );
    };
    add(0, if host { "playerOne (local)" } else { "playerOne (host)" }, player(rt, false));
    if host {
        add(1, "playerTwo (remote)", player(rt, true));
        let pk: Vec<(u8, usize)> = lock(&PK).iter().map(|x| (x.0, x.1)).collect();
        for (s, p) in pk {
            add(s, "Pk (remote)", Some(p as Ptr));
        }
    } else {
        add(my_slot.unwrap_or(1), "playerTwo (local)", player(rt, true));
        let pp: Vec<(u8, usize)> = lock(&PUPPETS).iter().map(|x| (x.0, x.2)).collect();
        for (s, p) in pp {
            add(s, "puppet", Some(p as Ptr));
        }
    }
    Json::Arr(v)
}

pub(crate) fn net_json(n: &coop::Net) -> Json {
    let np = &n.np;
    let mut slots: Vec<(u16, u8)> = np.slots.iter().map(|(p, s)| (*p, *s)).collect();
    slots.sort_unstable();
    let mut j = Json::obj()
        .with("routing", ROUTING.load(Ordering::Relaxed))
        .with("hooks", INSTALLED.load(Ordering::Relaxed))
        .with("first", np.first)
        .with("joining", np.joining)
        .with("my_slot", np.my_slot.map(|s| s as i32))
        .with("cap", np.cap)
        .with(
            "peers",
            slots
                .iter()
                .map(|(p, s)| {
                    let mut r: Vec<i32> = np.ready.get(p).map(|r| r.iter().map(|x| *x as i32).collect()).unwrap_or_default();
                    r.sort_unstable();
                    Json::obj()
                        .with("peer", *p)
                        .with("slot", *s as i32)
                        .with("admitted", np.admitted.contains(p))
                        .with("caught_up", np.caught.contains(p))
                        .with("puppets_ready", r.into_iter().map(Json::from).collect::<Vec<_>>())
                })
                .collect::<Vec<_>>(),
        )
        .with("admit_queue", np.admit_queue.len());
    j.set(
        "counters",
        Json::obj()
            .with("routed_pkts", np.st.routed_pkts)
            .with("route_fallback", np.st.route_fallback)
            .with("rec_mismatch", C_REC_MISMATCH.load(Ordering::Relaxed))
            .with("relayed_msgs", np.st.relayed_msgs)
            .with("relay_held", np.st.relay_held)
            .with("partial_walks", np.st.partial_walks)
            .with("ready_msgs", np.st.ready_msgs)
            .with("dropped_before_admit", np.st.dropped_before_admit)
            .with("held_prewsync", np.st.held_prewsync)
            .with("p2model_filtered", np.st.p2model_filtered)
            .with("id_window_violations", np.st.id_window_violations)
            .with("leaves", np.st.leaves)
            .with("relayed_pool", np.st.relayed_pool)
            .with("join_gap_msgs", np.st.gap_msgs)
            .with("join_gap_passed", np.st.gap_passed.iter().map(|(c, n)| Json::from(format!("{c}:{n}"))).collect::<Vec<_>>())
            .with("packets_resumed", C_PKT_RESUMED.load(Ordering::Relaxed))
            .with("messages_lost", C_MSGS_LOST.load(Ordering::Relaxed))
            .with("exceptions_relogged", C_EXC_RELOGGED.load(Ordering::Relaxed))
            .with("stale_send_records", C_STALE_CUR.load(Ordering::Relaxed))
            .with("skin_picks_slot2plus", C_SKIN_SLOT2.load(Ordering::Relaxed))
            .with("leavenow_skipped", C_LEAVENOW_SKIPPED.load(Ordering::Relaxed))
            .with("disconnect_skipped", C_DISCONNECT_SKIPPED.load(Ordering::Relaxed))
            .with("window_reseeds", C_WINDOW_RESEED.load(Ordering::Relaxed))
            .with("pool_reids", C_POOL_REID.load(Ordering::Relaxed))
            .with("foreign_skipped", C_FOREIGN_SKIPPED.load(Ordering::Relaxed))
            .with("counter_held", C_COUNTER_HELD.load(Ordering::Relaxed))
            .with("pickups_refused", C_PICKUP_REFUSED.load(Ordering::Relaxed))
            .with("foreign_echoes", C_FOREIGN_ECHO.load(Ordering::Relaxed))
            .with("stale_despawns", C_STALE_DESPAWN.load(Ordering::Relaxed))
            .with("missing_despawns", C_MISSING_DESPAWN.load(Ordering::Relaxed))
            .with("client_recv_exceptions", C_CLIENT_RECV_EXC.load(Ordering::Relaxed))
            .with("wallet_resends", C_WALLET_RESEND.load(Ordering::Relaxed))
            .with("pk_rides", C_PK_RIDES.load(Ordering::Relaxed))
            .with("steed_remaps", C_STEED_REMAP.load(Ordering::Relaxed))
            .with("pk_placed", C_PK_PLACED.load(Ordering::Relaxed))
            .with("steed_pay_refused", C_STEED_PAY_REFUSED.load(Ordering::Relaxed))
            .with("pay_for_other", C_PAY_FOR_OTHER.load(Ordering::Relaxed))
            .with("pay_frames", C_PAY_FRAMES.load(Ordering::Relaxed))
            .with("scoped_dispatch", C_SCOPED_DISPATCH.load(Ordering::Relaxed))
            .with("swapped_dispatch", C_SWAPPED_DISPATCH.load(Ordering::Relaxed))
            .with("dispatch_exceptions", C_DISPATCH_EXC.load(Ordering::Relaxed))
            .with("last_exception", lock(&LAST_EXC).clone())
            .with("crpc_remapped", C_CRPC_REMAP.load(Ordering::Relaxed))
            .with("crpc_dropped", C_CRPC_DROP.load(Ordering::Relaxed))
            .with("getter_overrides", C_GETTER_OVERRIDE.load(Ordering::Relaxed))
            .with("p2state_skipped", C_P2STATE_SKIP.load(Ordering::Relaxed))
            .with("final_catchup_calls", C_FINAL_CATCHUP.load(Ordering::Relaxed))
            .with("invariant_fires", C_INVARIANT.load(Ordering::Relaxed)),
    );
    j
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_payment_names_its_payer() {
        // The game's own numbers pass through: the host, nobody, and "1" from a client.
        for id in [-1, 0, 1, 2, 99, PAYER_BASE, PAYER_BASE + 12, 999, i32::MIN, i32::MAX] {
            assert_eq!(payer_of(id, Some(2)), Payer::Game, "{id}");
        }
        assert_eq!(payer_of(PAYER_BASE + 2, Some(2)), Payer::Me);
        assert_eq!(payer_of(PAYER_BASE + 1, Some(2)), Payer::Slot(1));
        assert_eq!(payer_of(PAYER_BASE + MAX_SLOT as i32, Some(1)), Payer::Slot(MAX_SLOT));
    }

    #[test]
    fn sigma_is_an_involution_and_swaps_blocks() {
        for s in 0..=MAX_SLOT {
            for id in [0i16, 900, 901, 923, 924, 955, 979, 800, 808, 809, 810, 818, 890, 898, 899, 1000, 16000] {
                assert_eq!(sigma(s, sigma(s, id)), id, "slot {s} id {id}");
            }
        }
        assert_eq!(sigma(1, 901), 901);
        assert_eq!(sigma(2, 901), 800);
        assert_eq!(sigma(2, 800), 901);
        assert_eq!(sigma(2, 924), 801);
        assert_eq!(sigma(3, 901), 810);
        assert_eq!(sigma(3, 800), 800); // slot 2's block is untouched by slot 3's view
        assert_eq!(sigma(2, 900), 900); // the host's monarch is the same id everywhere
        assert_eq!(sigma(2, 809), 809); // reserved offset 9 is not part of the block
    }

    #[test]
    fn block_owner_and_puppet_ids() {
        assert_eq!(block_owner(901), Some(1));
        assert_eq!(block_owner(979), Some(1));
        assert_eq!(block_owner(900), None);
        assert_eq!(block_owner(800), Some(2));
        assert_eq!(block_owner(808), Some(2));
        assert_eq!(block_owner(809), None);
        assert_eq!(block_owner(890), Some(11));
        assert!(is_puppet_id(810));
        assert!(!is_puppet_id(901));
    }

    #[test]
    fn walk_follows_captured_layouts() {
        // From the M3 capture: one code-100 (P2 position), heartbeat + code 100, static RPC 70.
        let a = [0x01, 0x00, 0x64, 0x85, 0x03, 0x14, 0x03, 0x00, 0x01, 0x6c, 0xf3];
        assert_eq!(walk(&a), (vec![(2, 9)], true));
        let b = [0x02, 0x00, 0x64, 0x85, 0x03, 0x14, 0x03, 0x00, 0x01, 0xba, 0xf3, 0x1e, 0xcb, 0xf1, 0x01, 0x00];
        assert_eq!(walk(&b), (vec![(2, 9), (11, 5)], true));
        let c = [0x01, 0x00, 0x46, 0x20, 0x04, 0x04, 0x00, 0, 0, 0, 0];
        assert_eq!(walk(&c), (vec![(2, 9)], true));
        let d = [0x02, 0x00, 0x2e, 0x46, 0x04, 0x04, 0x04, 0x00, 0, 0, 0, 0];
        assert_eq!(walk(&d), (vec![(2, 1), (3, 9)], true));
        // Unknown code stops the walk.
        let e = [0x02, 0x00, 0x64, 0x85, 0x03, 0x14, 0x00, 0x00, 0x99, 0x01];
        assert_eq!(walk(&e), (vec![(2, 6)], false));
    }

    #[test]
    fn split_by_records_with_and_without_tail() {
        let pkt = [0x02, 0x00, 0x1e, 1, 2, 3, 4, 0x64, 0x85, 0x03, 0x14, 0x01, 0x00, 0x07];
        let recs = [Rec { code: 30, len: 5, scope: Scope::All }, Rec { code: 100, len: 7, scope: Scope::Bcast }];
        assert_eq!(split_by_recs(&pkt, &recs, None), Some(vec![(2, 5, Scope::All), (7, 7, Scope::Bcast)]));
        assert_eq!(split_by_recs(&pkt, &recs[..1], Some((100, Scope::Only(3)))), Some(vec![(2, 5, Scope::All), (7, 7, Scope::Only(3))]));
        assert_eq!(split_by_recs(&pkt, &recs[..1], None), None);
        let bad = [Rec { code: 31, len: 5, scope: Scope::All }, Rec { code: 100, len: 7, scope: Scope::Bcast }];
        assert_eq!(split_by_recs(&pkt, &bad, None), None);
    }

    #[test]
    fn rewrite_holds_puppet_ids_until_ready() {
        let m = [0x64, 0x85, 0x03, 0x14, 0x00, 0x00]; // id 901
        assert_eq!(rewrite_for(1, None, &m), Some(m.to_vec()));
        assert_eq!(rewrite_for(2, None, &m), None); // 901 is slot 2's puppet 800, not ready
        let ready: HashSet<i16> = [800].into_iter().collect();
        let w = rewrite_for(2, Some(&ready), &m).unwrap();
        assert_eq!(i16::from_le_bytes([w[1], w[2]]), 800);
        let own = [0x64, 0x20, 0x03, 0x14, 0x00, 0x00]; // id 800 = Pk of slot 2 -> its own 901
        let w = rewrite_for(2, None, &own).unwrap();
        assert_eq!(i16::from_le_bytes([w[1], w[2]]), 901);
    }

    #[test]
    fn relay_goes_to_other_caught_up_peers_with_their_ids() {
        let mut np = NpNet::default();
        assert_eq!(np.on_connect(5, 4), Some(true));
        assert_eq!(np.on_connect(6, 4), Some(false));
        assert_eq!(np.slots.get(&6), Some(&2));
        np.admitted.insert(6);
        np.caught.extend([5, 6]);
        np.joining = None;
        // Peer 6 (slot 2) moves its own monarch (wire 901): relayed to peer 5 as 800 once ready.
        let pkt = [0x01, 0x00, 0x64, 0x85, 0x03, 0x14, 0x03, 0x00, 0x01, 0x6c, 0xf3];
        assert!(np.relay(6, &pkt).is_empty());
        assert_eq!(np.st.relay_held, 1);
        np.ready.entry(5).or_default().insert(800);
        let out = np.relay(6, &pkt);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 5);
        assert_eq!(&out[0].1[..2], &[1, 0]);
        assert_eq!(i16::from_le_bytes([out[0].1[3], out[0].1[4]]), 800);
        // Peer 5 (slot 1, the real P2) moves: relayed to peer 6 as 800 once 6 has that puppet.
        assert!(np.relay(5, &pkt).is_empty());
        np.ready.entry(6).or_default().insert(800);
        let out = np.relay(5, &pkt);
        assert_eq!(out[0].0, 6);
        assert_eq!(i16::from_le_bytes([out[0].1[3], out[0].1[4]]), 800);
        // Heartbeats and other objects are never relayed.
        assert!(np.relay(5, &[0x01, 0x00, 0x1e, 1, 2, 3, 4]).is_empty());
    }

    #[test]
    fn recipients_by_scope() {
        let mut np = NpNet::default();
        np.on_connect(5, 4);
        assert_eq!(np.recipients(Scope::Bcast), vec![5]); // nobody caught up: the joiner
        np.caught.insert(5);
        np.joining = None;
        np.on_connect(6, 4);
        np.admitted.insert(6);
        np.joining = Some(6);
        assert_eq!(np.recipients(Scope::Bcast), vec![5]);
        assert_eq!(np.recipients(Scope::All), vec![5, 6]);
        assert_eq!(np.recipients(Scope::Only(6)), vec![6]);
        assert_eq!(np.recipients(Scope::Only(9)), Vec::<u16>::new());
    }

    #[test]
    fn slot_cap_follows_max_players() {
        let mut np = NpNet::default();
        np.on_connect(1, 3);
        assert_eq!(np.on_connect(2, 3), Some(false));
        assert_eq!(np.on_connect(3, 3), None); // cap 3 = host + 2 clients
    }

    #[test]
    fn hard_cap_is_the_id_block_capacity() {
        assert_eq!(MAX_PLAYERS, 12);
        assert_eq!(base(MAX_SLOT) + P2_BLOCK.len() as i16 - 1, 898); // last id block fits below 900
        assert!(block_owner(base(MAX_SLOT)).is_some());
        assert!(block_owner(base(MAX_SLOT) + 10).is_none());
        // Even with a cap above the hard limit, slot MAX_SLOT is the last one handed out.
        let mut np = NpNet::default();
        np.on_connect(1, 64);
        for p in 2..=MAX_SLOT as u16 {
            assert_eq!(np.on_connect(p, 64), Some(false), "peer {p}");
        }
        assert_eq!(np.on_connect(100, 64), None); // a 13th player gets no slot
    }

    #[test]
    fn walk_knows_the_client_handshake_code_40() {
        // A joiner's handshake packet as captured (handshake 40 + heartbeat 30); the same bytes
        // kmp-fakeclient's proto tests send.
        let pkt = [0x02, 0x00, 0x28, 0x09, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x1e, 0x9b, 0x15, 0x07, 0x00];
        assert_eq!(walk(&pkt), (vec![(2, 9), (11, 5)], true));
    }

    /// Live 3-player run: slot 2's coins pushed slot 1's counter to 18396 and the reseed put it
    /// back on 16000, which was taken, so every later coin failed to register.
    #[test]
    fn reseed_takes_a_free_id() {
        let used = [16000i16, 16001, 16002, 16005];
        let taken = |id: i16| used.contains(&id);
        let (a, b) = id_window(1, 8);
        assert_eq!((a, b), (16000, 18394));
        assert_eq!(free_id(0, a, b, taken), Some(16003)); // nothing remembered
        assert_eq!(free_id(16005, a, b, taken), Some(16006)); // from the last good value
        assert_eq!(free_id(18396, a, b, taken), Some(16003)); // remembered in another window
        assert_eq!(free_id(18394, a, b, |id| id == 18394 || taken(id)), Some(16003)); // wraps
        assert_eq!(free_id(a, a, b, |_| true), None);
    }

    /// Live 3-player run 1797107078: message 48 of 108 (a call on a destroyed object) threw, and
    /// the spawn at 54 was lost with the rest of the packet.
    #[test]
    fn a_message_that_throws_costs_only_itself() {
        let bad = vec![100, 100, 0, 13, 0, 0];
        let pos = vec![100, 0x0a, 0x04, 18, 3, 0, 1, 2, 3];
        let spawn = vec![111, 21, 0, 0x39, 0x06, 0xaf, 0xe7, 0x23, 0, 0, 0, 0];
        let pkt = assemble(&[pos.clone(), bad.clone(), spawn.clone(), pos.clone()]);
        let end_of_bad = 2 + pos.len() + bad.len();
        assert_eq!(rest_after(&pkt, end_of_bad), Ok(Some(assemble(&[spawn.clone(), pos.clone()]))));
        // A reader that stopped inside the bad message: the next whole message.
        assert_eq!(rest_after(&pkt, end_of_bad - 2), Ok(Some(assemble(&[spawn.clone(), pos.clone()]))));
        // The last message threw: nothing left. So does a packet of one.
        assert_eq!(rest_after(&pkt, pkt.len()), Ok(None));
        assert_eq!(rest_after(&assemble(&[bad.clone()]), 8), Ok(None));
        // An unknown code further on goes along as it is; the count covers it.
        let odd = assemble(&[bad.clone(), spawn.clone(), vec![0x99, 1, 2]]);
        assert_eq!(rest_after(&odd, 8), Ok(Some(assemble(&[spawn.clone(), vec![0x99, 1, 2]]))));
        let next_odd = assemble(&[bad.clone(), vec![0x99, 1, 2]]);
        assert_eq!(rest_after(&next_odd, 8), Ok(Some(assemble(&[vec![0x99, 1, 2]]))));
        // The unknown one itself threw: where the next starts is not known.
        let hidden = assemble(&[bad, vec![0x99, 1, 2], spawn]);
        assert_eq!(rest_after(&hidden, 11), Err(1));
    }

    #[test]
    fn host_spawns_during_a_join_are_kept_for_the_joiner() {
        let mut np = NpNet { cap: 8, joining: Some(3), ..Default::default() };
        np.slots.insert(3, 2);
        np.admitted.insert(3);
        let spawn = vec![111, 21, 0, 0x39, 0x06, 0, 0, 0, 0, 0, 0, 0];
        let init = vec![100, 0x39, 0x06, 11, 1, 0, 0];
        let other = vec![100, 0x3a, 0x06, 11, 1, 0, 0];
        let gone = despawn_msg(0x063b);
        assert!(!np.gap_take(&spawn), "before its world sync the snapshot will have it");
        assert!(np.keep_for(3, 85, Scope::Only(3)));
        assert!(np.gap_take(&spawn) && np.gap_take(&init) && np.gap_take(&gone));
        assert!(!np.gap_take(&other), "an object the snapshot has");
        assert!(np.gap_take(&despawn_msg(0x0639)) && !np.gap_take(&init), "gone again");
        assert_eq!(np.take_join_gap(), vec![despawn_msg(0x0639), spawn.clone(), init.clone(), gone, despawn_msg(0x0639)]);
        // Nothing of a join that failed is left for the next one's snapshot.
        assert!(np.gap_take(&spawn));
        np.wsync_sent.remove(&3);
        assert!(np.keep_for(3, 85, Scope::Only(3)) && np.keep_for(3, 85, Scope::Only(3)));
        assert!(np.take_join_gap().is_empty() && !np.gap_take(&init));
        // State messages stop at the cap, spawns do not.
        assert!(np.gap_take(&spawn));
        while np.join_gap.len() < GAP_MAX {
            assert!(np.gap_take(&init));
        }
        assert!(np.gap_take(&init));
        assert_eq!(np.join_gap.len(), GAP_MAX);
        assert!(np.gap_take(&spawn));
        assert_eq!(np.join_gap.len(), GAP_MAX + 1);
        np.joining = None;
        assert!(!np.gap_take(&spawn));
    }

    /// Coins a client drops while another one joins reach the joiner when it is caught up.
    #[test]
    fn client_coins_made_during_a_join_are_replayed() {
        let mut np = NpNet { cap: 8, joining: Some(3), ..Default::default() };
        for (p, s) in [(2u16, 1u8), (3, 2)] {
            np.slots.insert(p, s);
            np.admitted.insert(p);
        }
        np.caught.insert(2);
        let mut spawn = vec![111, 10, 0];
        spawn.extend_from_slice(&16004i16.to_le_bytes());
        spawn.extend_from_slice(&[0; 7]);
        np.relay(2, &assemble(&[spawn.clone()]));
        assert!(np.join_gap.is_empty()); // before its world sync: the snapshot will have it
        np.wsync_sent.insert(3);
        assert!(np.relay(2, &assemble(&[spawn.clone(), despawn_msg(16005)])).is_empty());
        assert_eq!(np.take_join_gap(), vec![despawn_msg(16004), spawn, despawn_msg(16005)]);
        assert!(np.join_gap.is_empty());
        // A despawn echo from the other client is not the owner's word.
        assert!(np.owned_by_other(2, 16004) && !np.owned_by_other(1, 16004));
        assert!(!np.owned_by_other(2, 1172));
        np.slots.remove(&2);
        assert!(!np.owned_by_other(2, 16004)); // the owner left
    }

    /// Live 3-player run: slot 2 paid with a pooled coin that still carried slot 1's id 16001.
    #[test]
    fn local_spawns_leave_other_clients_instances_alone() {
        let w = id_window(2, 8);
        assert!(foreign_client_id(16001, Some(w)));
        assert!(!foreign_client_id(w.0, Some(w)) && !foreign_client_id(w.1, Some(w)));
        assert!(foreign_client_id(w.1 + 1, Some(w)));
        assert!(!foreign_client_id(1172, Some(w))); // a host id: the game's own rule
        assert!(!foreign_client_id(16001, None)); // host, or a spawn the host asked for
    }

    /// Live 3-player run: peer 2 (slot 1) collected coin 1172 after peer 3 was caught up but
    /// before peer 3 had built peer 2's puppet.
    #[test]
    fn a_pickup_waits_for_the_collectors_puppet() {
        let mut np = NpNet { cap: 8, ..Default::default() };
        for (p, s) in [(2u16, 1u8), (3, 2)] {
            np.slots.insert(p, s);
            np.admitted.insert(p);
            np.caught.insert(p);
        }
        let crpc = |id: i16, f: u8, pl: &[u8]| {
            let mut v = vec![100];
            v.extend_from_slice(&id.to_le_bytes());
            v.push(f);
            v.extend_from_slice(&(pl.len() as i16).to_le_bytes());
            v.extend_from_slice(pl);
            v
        };
        let suck = crpc(901, 13, &1172i16.to_le_bytes());
        assert_eq!(suck_coin(&suck), Some(1172));
        assert!(np.rewrite_or_hold(3, &crpc(1172, 3, &[1])).is_some());
        assert_eq!(np.rewrite_or_hold(3, &crpc(901, 20, &[1, 1, 1])), None);
        assert_eq!(np.rewrite_or_hold(3, &suck), None);
        assert_eq!(np.rewrite_or_hold(3, &crpc(901, 20, &[2, 2, 2])), None);
        assert_eq!(np.rewrite_or_hold(3, &crpc(924, 7, &[0, 0, 0])), None); // steed: not held
        let sucked = crpc(800, 13, &1172i16.to_le_bytes());
        assert_eq!(np.held.len(), 1);
        assert_eq!(np.held[&(3, 800)], vec![sucked, crpc(800, 20, &[2, 2, 2])]);
        // The owner itself needs no puppet.
        assert_eq!(np.rewrite_or_hold(2, &suck), Some(suck.clone()));
        // The collector leaves before its puppet was built: the coin goes instead.
        assert_eq!(np.drop_held_for(2), vec![]);
        assert_eq!(np.drop_held_for(1), vec![(3, despawn_msg(1172))]);
        assert!(np.held.is_empty());
        assert_eq!(walk(&assemble(&[despawn_msg(1172)])), (vec![(2, 3)], true));
        // The coin's id is reused, or the coin goes, before the puppet is there.
        let spawn = |id: i16| {
            let mut v = vec![111, 10, 0];
            v.extend_from_slice(&id.to_le_bytes());
            v.extend_from_slice(&[0; 7]);
            v
        };
        for m in [spawn(1172), despawn_msg(1172)] {
            np.rewrite_or_hold(3, &suck);
            let mut batch = vec![];
            push_msg(&mut batch, np.rewrite_or_hold(3, &m).unwrap());
            assert_eq!(batch, if m[0] == 111 { vec![despawn_msg(1172), m.clone()] } else { vec![m.clone()] });
            assert!(np.drop_held_for(1).is_empty(), "stale pickup kept");
            assert!(np.held_since.is_empty());
        }
        assert_eq!(np.rewrite_or_hold(3, &spawn(1173)), Some(spawn(1173)));
        // The puppet never comes.
        np.rewrite_or_hold(3, &suck);
        let t = np.held_since[&(3, 800)];
        assert!(np.expire_held(t + HOLD_EXPIRE_MS).is_empty());
        assert_eq!(np.expire_held(t + HOLD_EXPIRE_MS + 1), vec![(3, despawn_msg(1172))]);
        assert!(np.held.is_empty() && np.held_since.is_empty());
        // Pickups survive a full queue.
        np.rewrite_or_hold(3, &suck);
        for _ in 0..HOLD_MAX + 10 {
            np.rewrite_or_hold(3, &crpc(901, 2, &[0]));
        }
        assert_eq!(np.held[&(3, 800)].len(), HOLD_MAX);
        assert!(suck_coin(&np.held[&(3, 800)][0]).is_some());
    }

    #[test]
    fn id_windows_are_disjoint_and_fit_i16() {
        for cap in [2u16, 3, 4, 5, 8, 12] {
            let mut prev_end = 15999i32;
            for slot in 1..cap {
                let (a, b) = id_window(slot as u8, cap);
                assert!(a as i32 > prev_end, "cap {cap} slot {slot}");
                assert!(b >= a);
                prev_end = b as i32;
            }
            assert!(prev_end <= 32767);
        }
        assert_eq!(id_window(1, 4).0, 16000); // slot 1 keeps the vanilla client start
        assert_eq!(id_window(2, 4), (21589, 27177));
    }

    #[test]
    fn joiner_gets_no_world_traffic_before_its_world_sync() {
        let mut np = NpNet::default();
        np.on_connect(5, 4);
        np.caught.insert(5);
        np.joining = None;
        np.on_connect(6, 4);
        np.admitted.insert(6);
        np.joining = Some(6);
        assert!(!np.keep_for(6, 100, Scope::Only(6)));
        assert!(!np.keep_for(6, 110, Scope::Only(6)));
        assert!(np.keep_for(6, 41, Scope::Only(6))); // handshake ack passes
        assert!(np.keep_for(6, 85, Scope::Only(6))); // the world sync itself
        assert!(np.keep_for(6, 100, Scope::Only(6))); // after it, world traffic flows
        assert_eq!(np.st.held_prewsync, 2);
        // A broadcast PLAYER_MODEL (about P2) skips slot-2 clients.
        assert!(np.keep_for(5, 43, Scope::Bcast));
        assert!(!np.keep_for(6, 43, Scope::Bcast));
        assert!(np.keep_for(6, 43, Scope::Only(6)));
    }

    #[test]
    fn leave_frees_the_slot_for_a_rejoin() {
        let mut np = NpNet::default();
        np.on_connect(5, 4);
        np.caught.insert(5);
        np.joining = None;
        assert_eq!(np.on_connect(6, 4), Some(false));
        np.admitted.insert(6);
        // Queued but never admitted: forgotten at once, no teardown.
        assert_eq!(np.on_connect(7, 4), Some(false));
        assert_eq!(np.on_left(7), Some(3));
        assert!(np.left_queue.is_empty());
        assert!(!np.slots.contains_key(&7));
        // Admitted: queued for the main thread's teardown.
        assert_eq!(np.on_left(6), Some(2));
        assert_eq!(np.left_queue.front(), Some(&6));
        np.slots.remove(&6);
        np.admitted.remove(&6);
        // Slot 1's peer leaving frees slot 1 for the next joiner.
        np.slots.remove(&5);
        assert_eq!(np.on_connect(8, 4), Some(false));
        assert_eq!(np.slots.get(&8), Some(&1));
    }

    #[test]
    fn client_pool_spawns_reach_the_other_clients() {
        let mut np = NpNet::default();
        np.cap = 6;
        np.on_connect(2, 6);
        np.caught.insert(2);
        np.joining = None;
        np.on_connect(3, 6);
        np.admitted.insert(3);
        np.caught.insert(3);
        np.joining = None;
        // As captured: peer 3 (slot 2) drops a coin, pool spawn of id 19353 (window 19353..).
        let spawn = [0x01, 0x00, 0x6f, 0x0a, 0x00, 0x99, 0x4b, 0x1e, 0xff, 0x44, 0x00, 0x27, 0x00, 0x01];
        let out = np.relay(3, &spawn);
        assert_eq!(out, vec![(2, spawn.to_vec())]);
        let despawn = [0x01, 0x00, 0x70, 0x99, 0x4b];
        assert_eq!(np.relay(3, &despawn), vec![(2, despawn.to_vec())]);
        assert_eq!(np.st.partial_walks, 0);
        // An id outside the sender's window is not relayed.
        let foreign = [0x01, 0x00, 0x70, 0x80, 0x3e];
        assert!(np.relay(3, &foreign).is_empty());
        assert_eq!(np.st.id_window_violations, 1);
        // A host coin the client picked up (host id) is the host's to announce: not relayed,
        // not a violation.
        let pickup = [0x01, 0x00, 0x70, 0xd2, 0x04];
        assert!(np.relay(3, &pickup).is_empty());
        assert_eq!(np.st.id_window_violations, 1);
    }
}
