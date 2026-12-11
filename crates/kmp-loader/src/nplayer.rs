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
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU16, AtomicU64, AtomicUsize, Ordering};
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

/// P2's fixed CRPC ids (monarch, default horse, ruler abilities, items); NetworkPostbox constants.
pub const P2_BLOCK: [i16; 9] = [901, 924, 955, 956, 957, 958, 967, 977, 979];
/// Highest global slot with an id block (800 + 10 * 9 + 8 = 898).
pub const MAX_SLOT: u8 = 11;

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
        42 | 46 | 84 => 1,
        62 => 6,
        70 => 5 + var(3)?,
        90 | 100 => 6 + var(4)?,
        _ => return None,
    };
    (n <= m.len()).then_some(n)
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
    pub st: NpStats,
    // client
    pub my_slot: Option<u8>,
    pub puppet_queue: VecDeque<(u8, i16, f32)>,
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

    fn free_slot(&self, cap: u16) -> Option<u8> {
        let top = (cap.saturating_sub(1)).min(MAX_SLOT as u16) as u8;
        (2..=top).find(|s| !self.slots.values().any(|x| x == s))
    }

    /// Network thread: a kmp peer's bare STEAM_CONNECT. Returns true if it is the first peer
    /// (vanilla accept path), false if it was queued for admission (or refused).
    pub fn on_connect(&mut self, peer: u16, cap: u16) -> Option<bool> {
        if self.first.is_none() {
            self.first = Some(peer);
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
            if m[0] != 100 {
                continue;
            }
            let host = sigma(fslot, i16::from_le_bytes([m[1], m[2]]));
            if block_owner(host) != Some(fslot) {
                continue;
            }
            let mut hm = m.to_vec();
            hm[1..3].copy_from_slice(&host.to_le_bytes());
            for &p in self.caught.iter() {
                if p == from {
                    continue;
                }
                let pslot = self.slots.get(&p).copied().unwrap_or(1);
                match rewrite_for(pslot, self.ready.get(&p), &hm) {
                    Some(v) => {
                        per.entry(p).or_default().push(v);
                        self.st.relayed_msgs += 1;
                    }
                    None => self.st.relay_held += 1,
                }
            }
        }
        let mut out: Vec<(u16, Vec<u8>)> = per.into_iter().map(|(p, msgs)| (p, assemble(&msgs))).collect();
        out.sort_by_key(|x| x.0);
        out
    }
}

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
}

thread_local! {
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
        Some(c) if c.join => Scope::Only(c.peer),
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

fn pk_of(slot: u8) -> Option<Ptr> {
    lock(&PK).iter().find(|x| x.0 == slot).map(|x| x.1 as Ptr)
}

/// Host: every Pk by slot (M6 rules count them as monarchs).
pub fn pk_list() -> Vec<(u8, Ptr)> {
    lock(&PK).iter().map(|x| (x.0, x.1 as Ptr)).collect()
}

unsafe fn unity_class(rt: &Runtime, name: &str) -> Option<Ptr> {
    rt.class("UnityEngine.CoreModule.dll", "UnityEngine", name)
}

/// `Object.Instantiate(Object)` (the non-generic overload).
unsafe fn instantiate(rt: &Runtime, obj: Ptr) -> Result<Ptr, String> {
    let k = unity_class(rt, "Object").ok_or("UnityEngine.Object not found")?;
    let m = rt
        .methods_named(k, "Instantiate", 1)
        .into_iter()
        .find(|m| !(rt.api.il2cpp_method_is_generic)(*m))
        .ok_or("Object.Instantiate(Object) not found")?;
    let r = rt.invoke(m, std::ptr::null_mut(), &mut [obj])?;
    (!r.is_null()).then_some(r).ok_or_else(|| "Instantiate returned null".into())
}

unsafe fn component(rt: &Runtime, go: Ptr, image: &str, ns: &str, class: &str, children: bool) -> Result<Ptr, String> {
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

unsafe fn components_in_children(rt: &Runtime, go: Ptr, class: &str) -> Vec<Ptr> {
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

unsafe fn postbox(rt: &Runtime) -> Option<Ptr> {
    rt.call_static(ACS, "", "NetworkPostbox", "get_Instance", &mut []).ok().filter(|p| !p.is_null())
}

/// `NetworkPostbox.GetObjectFromID(id, Dynamic)`.
unsafe fn object_for_id(rt: &Runtime, id: i16) -> Option<Ptr> {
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
unsafe fn clone_monarch(rt: &Runtime, src: Ptr, player_id: i32, id: i16, name: &str, x: Option<f32>) -> Result<Ptr, String> {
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
    let mut gone = 0;
    if let Some(m) = unity_class(rt, "Object").and_then(|k| rt.method(k, "DestroyImmediate", 1)) {
        for c in components_in_children(rt, clone_go, "Persistent") {
            match rt.invoke(m, std::ptr::null_mut(), &mut [c]) {
                Ok(_) => gone += 1,
                Err(e) => warn!("np: {name}: DestroyImmediate(Persistent) failed: {e}"),
            }
        }
    }
    info!("np: {name}: removed {gone} Persistent component(s)");
    // Every PositionSync in the clone receives only; a child one (the cloned horse on the host)
    // is registered as the block's +1 id (default horse) so it is network-activated.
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
    if child_gos.len() == 1 {
        let mut hid = id + 1;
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
    Some((Ctx { peer, slot, join }, pk))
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
    Some((Ctx { peer, slot, join: true }, pk))
}

fn note_exc(e: &str) {
    C_DISPATCH_EXC.fetch_add(1, Ordering::Relaxed);
    *lock(&LAST_EXC) = e.to_string();
    warn!("np: managed exception during scoped dispatch: {e}");
}

/// Runs `method` on `this` through `il2cpp_runtime_invoke` (a managed exception comes back as a
/// value, so the swap is always undone) under `ctx`. The hook sees `bypass` and calls through.
unsafe fn scoped_invoke(rt: &Runtime, plan: (Ctx, Option<Ptr>), bypass: u8, method: Ptr, this: Ptr, args: &mut [*mut c_void]) -> Result<Ptr, String> {
    let guard = match catch_unwind(AssertUnwindSafe(|| enter_guard(rt, plan.0, plan.1))) {
        Ok(g) => g,
        Err(_) => return Err("enter panicked".into()),
    };
    if plan.1.is_some() {
        C_SWAPPED_DISPATCH.fetch_add(1, Ordering::Relaxed);
    }
    C_SCOPED_DISPATCH.fetch_add(1, Ordering::Relaxed);
    BYPASS.with(|b| b.set(bypass));
    let r = rt.invoke(method, this, args);
    // Clears BYPASS and leaves the scope (also on unwind).
    drop(guard);
    if let Err(e) = &r {
        let _ = catch_unwind(|| note_exc(e));
    }
    Ok(r.unwrap_or(std::ptr::null_mut()))
}

unsafe extern "C-unwind" fn h_receive(this: Ptr, bytes: Ptr, n: i32, mi: *const c_void) {
    if take_bypass(BY_RECEIVE) {
        return tramp!(T_RECEIVE, ReceiveFn)(this, bytes, n, mi);
    }
    let plan = catch_unwind(receive_plan).ok().flatten();
    let m = M_RECEIVE.load(Ordering::Acquire) as Ptr;
    if let (Some(plan), Some(s), false) = (plan, crate::shared(), m.is_null()) {
        let mut nn = n;
        if scoped_invoke(&s.rt, plan, BY_RECEIVE, m, this, &mut [bytes, &mut nn as *mut i32 as *mut c_void]).is_ok() {
            return;
        }
    }
    tramp!(T_RECEIVE, ReceiveFn)(this, bytes, n, mi)
}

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

/// Outside a join scope, with someone caught up, the game's "client present / caught up"
/// questions mean "anyone": the joiner's own flags only matter inside its join scope.
fn getter_override() -> bool {
    let on = ROUTING.load(Ordering::Relaxed) && ANY_CAUGHT.load(Ordering::Relaxed) && !in_join_scope();
    if on {
        C_GETTER_OVERRIDE.fetch_add(1, Ordering::Relaxed);
    }
    on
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
            (Some(m), Some(p)) => match crate::detour::install_into(p, h, slot) {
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
    if let Some(c) = k("NetworkPostbox") {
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
    *lock(&CUR) = Some((code, scope_for(code)));
    FLUSHED.store(false, Ordering::Release);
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
        for p in n.np.recipients(parts[0].2) {
            sends.push((p, data.to_vec()));
        }
    } else {
        let mut per: HashMap<u16, Vec<Vec<u8>>> = HashMap::new();
        for (o, l, sc) in &parts {
            let m = &data[*o..*o + *l];
            for p in n.np.recipients(*sc) {
                let slot = n.np.slots.get(&p).copied().unwrap_or(1);
                if let Some(v) = rewrite_for(slot, n.np.ready.get(&p), m) {
                    per.entry(p).or_default().push(v);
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
            coop::push_event(n, format!("peer {from}: puppet {id} ready"));
        }
        (Sess::Client(_), Some(&OP_HELLO)) if b.len() >= 2 => {
            n.np.my_slot = Some(b[1]);
            coop::push_event(n, format!("host: my global slot is {}", b[1]));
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
        n.np.caught.insert(k);
        if let Sess::Host(h) = &mut n.sess {
            let _ = h.set_caught_up(k, true);
        }
        let sk = n.np.slots.get(&k).copied().unwrap_or(1);
        let others: Vec<(u16, u8)> = n.np.caught.iter().filter(|p| **p != k).map(|p| (*p, n.np.slots.get(p).copied().unwrap_or(1))).collect();
        coop::push_event(n, format!("peer {k} (slot {sk}) caught up; {} other client(s)", others.len()));
        (sk, others)
    };
    ANY_CAUGHT.store(true, Ordering::Release);
    let mut sends = vec![(k, vec![OP_HELLO, slot_k])];
    for (p, sp) in others {
        if let Some(x) = host_x(rt, sp) {
            sends.push((k, puppet_msg(sp, sigma(slot_k, monarch_id(sp)), x)));
        }
        if let Some(x) = host_x(rt, slot_k) {
            sends.push((p, puppet_msg(slot_k, sigma(sp, monarch_id(slot_k)), x)));
        }
    }
    info!("np: peer {k} slot {slot_k} caught up; sending {} control message(s)", sends.len());
    ctrl_send(sends);
}

/// Host: admit the next queued peer (slot >= 2) through the game's own connect path.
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
    let boss = coop::static_obj(rt, "NetworkBigBoss", "get_Instance");
    let avail = boss.and_then(|b| invoke_inst(rt, b, "get_joinAvailable", &mut []).ok()).and_then(|b| rt.unbox::<u8>(b)).map(|v| v != 0);
    if avail != Some(true) {
        return wait("NetworkBigBoss.joinAvailable is false");
    }
    if slot < 2 {
        error!("np: peer {k} has no slot; dropping it from the queue");
        if let Some(n) = lock(&NET).as_mut() {
            n.np.admit_queue.pop_front();
        }
        return;
    }
    if let Some(n) = lock(&NET).as_mut() {
        n.np.admit_queue.pop_front();
    }
    REAL_P2.store(p2 as usize, Ordering::Release);
    let pk = match pk_of(slot) {
        Some(p) => p,
        None => match clone_monarch(rt, p2, 1, base(slot), &format!("Player {} (kmp)", slot + 1), None) {
            Ok(p) => {
                let h = (rt.api.il2cpp_gchandle_new)(p, false);
                lock(&PK).push((slot, p as usize, h));
                p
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
    };
    {
        let mut g = lock(&NET);
        if let Some(n) = g.as_mut() {
            n.np.admitted.insert(k);
            n.np.joining = Some(k);
            n.accepted.insert(k);
            coop::push_event(n, format!("peer {k}: admitted as slot {slot} (net id {})", base(slot)));
        }
    }
    // AcceptP2PConnection's reply to the bare STEAM_CONNECT: a batch holding NullMessage code 20.
    route_raw(k, &[1, 0, 20]);
    // Server_HandleOnConnect for the joiner: its "already connected" check reads the raw flag.
    set_bool(rt, r, "host_hasClientConnected", false);
    let guard = enter_guard(rt, Ctx { peer: k, slot, join: true }, Some(pk));
    let res = invoke_inst(rt, r, "Server_HandleOnConnect", &mut []);
    drop(guard);
    set_bool(rt, r, "host_hasClientConnected", true);
    info!("np: peer {k} slot {slot}: Server_HandleOnConnect under join scope -> {res:?}");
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
    if !ROUTING.load(Ordering::Acquire) {
        return;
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

/// Host: runs the game's session-request handler for the first peer under its join scope.
pub unsafe fn first_accept_scope<R>(rt: &Runtime, peer: u16, f: impl FnOnce() -> R) -> R {
    let guard = enter_guard(rt, Ctx { peer, slot: 1, join: true }, None);
    let r = f();
    drop(guard);
    r
}

/// Client main-thread tick: create queued puppets once the local world is up.
pub unsafe fn tick_client(rt: &Runtime) {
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
    match clone_monarch(rt, src, 2 + slot as i32, id, &format!("Player {} (kmp puppet)", slot + 1), Some(x)) {
        Ok(p) => {
            let h = (rt.api.il2cpp_gchandle_new)(p, false);
            lock(&PUPPETS).push((slot, id, p as usize, h));
            ctrl_send(vec![(kmp_net::HOST_PEER, ready_msg(id))]);
        }
        Err(e) => error!("np: puppet for slot {slot} (id {id}) failed: {e}"),
    }
}

fn ready_msg(id: i16) -> Vec<u8> {
    let mut v = vec![OP_READY];
    v.extend_from_slice(&id.to_le_bytes());
    v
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
        v.push(Json::obj().with("slot", slot as i32).with("src", what).with("x", p.and_then(|p| pos_x(rt, p)).map(|x| x as f64)));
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
}
