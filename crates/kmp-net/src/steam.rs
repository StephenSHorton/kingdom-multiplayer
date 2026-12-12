//! Steam backend: `ISteamNetworkingMessages` through the flat C API exported by the
//! game's own `steam_api64.dll` (docs/design/STEAM-SESSION.md).
//!
//! STATUS: the transport logic (session-request filter, receive filter, channel mapping,
//! send-buffer back-pressure, disconnect polling) is unit-tested against a fake Steam
//! ([`SteamMessagesApi`] is the seam; `steam_fake.rs`). The real FFI has resolved and run
//! its load path in the game, but it has never carried a packet between two Steam
//! accounts: one account cannot P2P to itself. UNVERIFIED until the "Real Steam test"
//! in docs/TESTING.md has been run.
//!
//! Rules this module follows:
//! - It never loads a second copy of the DLL: `GetModuleHandleW` on the module the game
//!   already loaded. Missing module or symbol -> `Err`, never a panic.
//! - It never calls `SteamAPI_RunCallbacks` or `SteamAPI_ManualDispatch_*`: those belong to
//!   the game (Steamworks.NET runs manual dispatch). Session requests reach us three ways,
//!   any one of which is enough:
//!   1. a global function-pointer callback (`SetGlobalCallback_MessagesSessionRequest`),
//!      queued here and decided by the transport's filter on its next poll;
//!   2. `AcceptSessionWithUser` retried on every poll for allowed peers that have not
//!      connected yet (it succeeds once their request is pending);
//!   3. a probe: the side that expects a peer sends it a tiny message on the probe channel,
//!      and Steam documents that sending to a user accepts that user's session.
//!   Only peers in the allowed set (the host: members of OUR lobby; a client: the lobby
//!   owner) are ever accepted. Everyone else is ignored and counted.
//! - Identities go through the exported `SteamNetworkingIdentity_*` helpers; the only
//!   hand-written offsets are into `SteamNetworkingMessage_t` (see `MSG_*`; the `steamcheck`
//!   ctl command verifies data/size against `AllocateMessage` at runtime).
//! - Every send passes [`crate::limits::check`] before any FFI call.

use crate::limits::{self, Reliability, SendError, CHANNEL_COUNT};

/// False once the game shut the Steam API down: the cached interface and function pointers
/// are dead from then on, so every [`SteamApi`] call returns its failure value instead.
static STEAM_ALIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Marks the Steam API as shut down (call before `SteamAPI_Shutdown` runs).
pub fn mark_steam_dead() {
    STEAM_ALIVE.store(false, std::sync::atomic::Ordering::Release);
}

/// False once [`mark_steam_dead`] ran.
pub fn steam_alive() -> bool {
    STEAM_ALIVE.load(std::sync::atomic::Ordering::Acquire)
}
use crate::transport::{ConnId, DisconnectReason, Transport, TransportEvent};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::Mutex;

/// Our channels map to Steam channels BASE..BASE+CHANNEL_COUNT. The game does not use
/// ISteamNetworkingMessages at all (it uses the old ISteamNetworking P2P API); the
/// offset only keeps us clear of anything else in the process that might.
pub const STEAM_CHANNEL_BASE: i32 = 0x4B4D00;
/// Transport-level probes (never handed to the session layer).
pub const STEAM_PROBE_CHANNEL: i32 = STEAM_CHANNEL_BASE + 0x40;

// Constants (values from the Steamworks SDK / the game's Steamworks.NET).
pub const SEND_UNRELIABLE: i32 = 0;
pub const SEND_NO_NAGLE: i32 = 1;
pub const SEND_RELIABLE: i32 = 8;
pub const SEND_AUTO_RESTART_BROKEN_SESSION: i32 = 32;
pub const ERESULT_OK: i32 = 1;
/// `k_EResultLimitExceeded`: the per-session send buffer is full. Back-pressure, not a failure.
pub const ERESULT_LIMIT_EXCEEDED: i32 = 25;
pub const STATE_NONE: i32 = 0;
pub const STATE_CONNECTING: i32 = 1;
pub const STATE_CONNECTED: i32 = 3;
pub const STATE_CLOSED_BY_PEER: i32 = 4;
pub const STATE_PROBLEM_DETECTED_LOCALLY: i32 = 5;
pub const STATE_DEAD: i32 = -3;
/// `k_ESteamNetworkingConfig_SendBufferSize`.
const CONFIG_SEND_BUFFER_SIZE: i32 = 9;
/// Raised from Steam's 512 KB default: the game's world sync can be one ~512 KB packet.
pub const SEND_BUFFER_BYTES: i32 = 8 << 20;
/// Our own queue for sends Steam refused with LimitExceeded, per connection.
pub const MAX_QUEUED_BYTES: usize = 16 << 20;

/// One received message, already copied out of Steam's buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    pub from: u64,
    pub data: Vec<u8>,
    pub flags: i32,
}

/// The slice of ISteamNetworkingMessages the transport uses. The real implementation is
/// [`SteamApi`]; tests use a fake hub with Steam's session semantics.
pub trait SteamMessagesApi {
    /// `SendMessageToUser`; returns the EResult.
    fn send(&mut self, to: u64, data: &[u8], flags: i32, channel: i32) -> i32;
    /// `ReceiveMessagesOnChannel`, drained completely into `out`.
    fn receive(&mut self, channel: i32, out: &mut Vec<Received>);
    /// `AcceptSessionWithUser`.
    fn accept(&mut self, from: u64) -> bool;
    /// `CloseSessionWithUser`.
    fn close(&mut self, peer: u64) -> bool;
    /// `GetSessionConnectionInfo` state.
    fn state(&mut self, peer: u64) -> i32;
    /// Session requests seen since the last call (who wants to talk to us).
    fn take_session_requests(&mut self, out: &mut Vec<u64>);
}

/// What the filter does with a session request or a message from `from`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Accept,
    /// Not a member of our lobby (or explicitly refused): never accepted.
    Ignore,
}

/// The session-request filter: accept only allowed peers (members of our lobby on the
/// host, the lobby owner on a client), never a refused one (a vanilla member).
pub fn decide(from: u64, accept_unknown: bool, allowed: &HashSet<u64>, refused: &HashSet<u64>) -> Decision {
    if from == 0 || refused.contains(&from) {
        return Decision::Ignore;
    }
    if accept_unknown || allowed.contains(&from) {
        Decision::Accept
    } else {
        Decision::Ignore
    }
}

// ------------------------------------------------------------------ real flat API

/// `SteamNetworkingIdentity` is 136 bytes (0x88). Opaque to us; filled by helpers.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub struct Identity(pub [u8; 136]);

// SteamNetworkingMessage_t field offsets (x64, pack 8, SDK steamnetworkingtypes.h).
pub const MSG_DATA: usize = 0x0; // void* m_pData
pub const MSG_SIZE: usize = 0x8; // int m_cbSize
pub const MSG_IDENTITY: usize = 0x10; // SteamNetworkingIdentity m_identityPeer
pub const MSG_CHANNEL: usize = 0xC0; // int m_nChannel
pub const MSG_FLAGS: usize = 0xC4; // int m_nFlags

type FnAccessor = unsafe extern "C" fn() -> *mut c_void;
type FnSend = unsafe extern "C" fn(*mut c_void, *const Identity, *const c_void, u32, i32, i32) -> i32;
type FnReceive = unsafe extern "C" fn(*mut c_void, i32, *mut *mut c_void, i32) -> i32;
type FnIdentityBool = unsafe extern "C" fn(*mut c_void, *const Identity) -> bool;
type FnSessionInfo = unsafe extern "C" fn(*mut c_void, *const Identity, *mut c_void, *mut c_void) -> i32;
type FnRelease = unsafe extern "C" fn(*mut c_void);
type FnIdClear = unsafe extern "C" fn(*mut Identity);
type FnIdSet64 = unsafe extern "C" fn(*mut Identity, u64);
type FnIdGet64 = unsafe extern "C" fn(*const Identity) -> u64;
type FnUserSteamId = unsafe extern "C" fn(*mut c_void) -> u64;
type FnSetGlobalCb = unsafe extern "C" fn(*mut c_void, *const c_void) -> bool;
type FnSetGlobalInt = unsafe extern "C" fn(*mut c_void, i32, i32) -> bool;
type FnAllocate = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
type SessionRequestCb = extern "C" fn(*const Identity);

#[cfg(windows)]
mod sys {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        pub fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
}

/// Resolves exports of an already-loaded module (never loads one).
pub struct Module(*mut c_void);

impl Module {
    #[cfg(windows)]
    pub fn loaded(name: &str) -> Result<Module, LoadError> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: valid NUL-terminated wide string; GetModuleHandleW does not load anything.
        let h = unsafe { sys::GetModuleHandleW(wide.as_ptr()) };
        if h.is_null() {
            Err(LoadError::ModuleNotLoaded(name.to_string()))
        } else {
            Ok(Module(h))
        }
    }
    #[cfg(not(windows))]
    pub fn loaded(_name: &str) -> Result<Module, LoadError> {
        Err(LoadError::Unsupported)
    }
    #[cfg(windows)]
    pub fn sym(&self, name: &'static str) -> Result<*mut c_void, LoadError> {
        let c: Vec<u8> = name.bytes().chain(std::iter::once(0)).collect();
        // SAFETY: valid module handle and NUL-terminated name.
        let p = unsafe { sys::GetProcAddress(self.0, c.as_ptr()) };
        if p.is_null() {
            Err(LoadError::MissingSymbol(name))
        } else {
            Ok(p)
        }
    }
    #[cfg(not(windows))]
    pub fn sym(&self, name: &'static str) -> Result<*mut c_void, LoadError> {
        Err(LoadError::MissingSymbol(name))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    Unsupported,
    ModuleNotLoaded(String),
    MissingSymbol(&'static str),
    NullInterface,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

/// Session requests from the global callback, drained by `SteamApi::take_session_requests`.
static SESSION_REQUESTS: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static ID_GET64: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Called by Steam (inside the game's callback dispatch, main thread) for
/// `SteamNetworkingMessagesSessionRequest_t { SteamNetworkingIdentity m_identityRemote }`.
/// Only queues the requester; the transport's filter decides on its next poll.
extern "C" fn on_session_request(req: *const Identity) {
    let _ = std::panic::catch_unwind(|| {
        let f = ID_GET64.load(std::sync::atomic::Ordering::Acquire);
        if req.is_null() || f == 0 {
            return;
        }
        // SAFETY: f is SteamAPI_SteamNetworkingIdentity_GetSteamID64; req points at the identity.
        let id = unsafe { std::mem::transmute::<usize, FnIdGet64>(f)(req) };
        if let Ok(mut q) = SESSION_REQUESTS.lock() {
            if q.len() < 256 {
                q.push(id);
            }
        }
    });
}

/// Resolved flat API. All pointers come from the already-loaded module.
pub struct SteamApi {
    iface: *mut c_void,
    send: FnSend,
    receive: FnReceive,
    accept: FnIdentityBool,
    close_session: FnIdentityBool,
    session_info: FnSessionInfo,
    release: FnRelease,
    id_clear: FnIdClear,
    id_set64: FnIdSet64,
    id_get64: FnIdGet64,
    user: Option<(FnAccessor, FnUserSteamId)>,
    utils: *mut c_void,
    allocate: Option<FnAllocate>,
    /// Whether the global session-request callback was registered.
    pub callback_registered: bool,
    /// Whether the send buffer was raised to [`SEND_BUFFER_BYTES`].
    pub send_buffer_raised: bool,
}

// SAFETY: ISteamNetworkingMessages / ISteamNetworkingUtils are documented as thread-safe;
// the struct only holds interface pointers and function pointers into steam_api64.dll.
unsafe impl Send for SteamApi {}

impl SteamApi {
    /// Resolves the API from the game's already-loaded `steam_api64.dll`.
    pub fn load() -> Result<Self, LoadError> {
        Self::load_from("steam_api64.dll")
    }

    /// Same as [`load`](Self::load) with an explicit module name (tests use a bogus one).
    pub fn load_from(module: &str) -> Result<Self, LoadError> {
        let m = Module::loaded(module)?;
        // SAFETY (all transmutes): each symbol is the documented flat-API function with
        // exactly this C signature in steamworks_sdk's steam_api_flat.h.
        unsafe {
            let accessor = std::mem::transmute::<*mut c_void, FnAccessor>(m.sym("SteamAPI_SteamNetworkingMessages_SteamAPI_v002")?);
            let mut api = SteamApi {
                iface: std::ptr::null_mut(),
                send: std::mem::transmute::<*mut c_void, FnSend>(m.sym("SteamAPI_ISteamNetworkingMessages_SendMessageToUser")?),
                receive: std::mem::transmute::<*mut c_void, FnReceive>(m.sym("SteamAPI_ISteamNetworkingMessages_ReceiveMessagesOnChannel")?),
                accept: std::mem::transmute::<*mut c_void, FnIdentityBool>(m.sym("SteamAPI_ISteamNetworkingMessages_AcceptSessionWithUser")?),
                close_session: std::mem::transmute::<*mut c_void, FnIdentityBool>(m.sym("SteamAPI_ISteamNetworkingMessages_CloseSessionWithUser")?),
                session_info: std::mem::transmute::<*mut c_void, FnSessionInfo>(m.sym("SteamAPI_ISteamNetworkingMessages_GetSessionConnectionInfo")?),
                release: std::mem::transmute::<*mut c_void, FnRelease>(m.sym("SteamAPI_SteamNetworkingMessage_t_Release")?),
                id_clear: std::mem::transmute::<*mut c_void, FnIdClear>(m.sym("SteamAPI_SteamNetworkingIdentity_Clear")?),
                id_set64: std::mem::transmute::<*mut c_void, FnIdSet64>(m.sym("SteamAPI_SteamNetworkingIdentity_SetSteamID64")?),
                id_get64: std::mem::transmute::<*mut c_void, FnIdGet64>(m.sym("SteamAPI_SteamNetworkingIdentity_GetSteamID64")?),
                user: match (m.sym("SteamAPI_SteamUser_v023"), m.sym("SteamAPI_ISteamUser_GetSteamID")) {
                    (Ok(a), Ok(g)) => Some((std::mem::transmute::<*mut c_void, FnAccessor>(a), std::mem::transmute::<*mut c_void, FnUserSteamId>(g))),
                    _ => None,
                },
                utils: std::ptr::null_mut(),
                allocate: None,
                callback_registered: false,
                send_buffer_raised: false,
            };
            // Resolve every symbol first, then touch Steam.
            api.iface = accessor();
            if api.iface.is_null() {
                return Err(LoadError::NullInterface);
            }
            ID_GET64.store(api.id_get64 as usize, std::sync::atomic::Ordering::Release);
            // Optional extras: utils (global callback, send buffer, AllocateMessage self-check).
            if let Ok(u) = m.sym("SteamAPI_SteamNetworkingUtils_SteamAPI_v004") {
                let utils = std::mem::transmute::<*mut c_void, FnAccessor>(u)();
                if !utils.is_null() {
                    api.utils = utils;
                    if let Ok(f) = m.sym("SteamAPI_ISteamNetworkingUtils_SetGlobalCallback_MessagesSessionRequest") {
                        let cb: SessionRequestCb = on_session_request;
                        api.callback_registered = std::mem::transmute::<*mut c_void, FnSetGlobalCb>(f)(utils, cb as *const c_void);
                    }
                    if let Ok(f) = m.sym("SteamAPI_ISteamNetworkingUtils_SetGlobalConfigValueInt32") {
                        api.send_buffer_raised = std::mem::transmute::<*mut c_void, FnSetGlobalInt>(f)(utils, CONFIG_SEND_BUFFER_SIZE, SEND_BUFFER_BYTES);
                    }
                    if let Ok(f) = m.sym("SteamAPI_ISteamNetworkingUtils_AllocateMessage") {
                        api.allocate = Some(std::mem::transmute::<*mut c_void, FnAllocate>(f));
                    }
                }
            }
            Ok(api)
        }
    }

    fn identity(&self, steam_id: u64) -> Identity {
        let mut id = Identity([0; 136]);
        // SAFETY: id is a properly sized/aligned SteamNetworkingIdentity.
        unsafe {
            (self.id_clear)(&mut id);
            (self.id_set64)(&mut id, steam_id);
        }
        id
    }

    /// Local user's SteamID64, if the accessor resolved.
    pub fn local_steam_id(&self) -> Option<u64> {
        let (acc, get) = self.user?;
        // SAFETY: documented flat API; interface may be null before SteamAPI_Init.
        unsafe {
            let u = acc();
            if u.is_null() {
                None
            } else {
                Some(get(u))
            }
        }
    }

    /// Self-check of the hand-written `SteamNetworkingMessage_t` offsets: allocates a message
    /// of `n` bytes through Steam and reads `m_cbSize` (0x8) and `m_pData` (0x0) back, plus the
    /// identity round trip through the helpers. Returns (size_ok, data_nonnull, identity_ok).
    pub fn layout_self_check(&self, n: i32) -> Option<(bool, bool, bool)> {
        let alloc = self.allocate?;
        // SAFETY: AllocateMessage returns an owned message we release right away.
        unsafe {
            let m = alloc(self.utils, n);
            if m.is_null() {
                return None;
            }
            let base = m as *const u8;
            let size = *(base.add(MSG_SIZE) as *const i32);
            let data = *(base.add(MSG_DATA) as *const *const u8);
            (self.release)(m);
            let id = self.identity(0x0110_0001_0000_1234);
            let back = (self.id_get64)(&id);
            Some((size == n, !data.is_null(), back == 0x0110_0001_0000_1234))
        }
    }
}

impl SteamMessagesApi for SteamApi {
    fn send(&mut self, to: u64, data: &[u8], flags: i32, channel: i32) -> i32 {
        if !steam_alive() {
            return 0;
        }
        let id = self.identity(to);
        // SAFETY: valid interface, identity and buffer (length checked by the caller).
        unsafe { (self.send)(self.iface, &id, data.as_ptr() as *const c_void, data.len() as u32, flags, channel) }
    }

    fn receive(&mut self, channel: i32, out: &mut Vec<Received>) {
        if !steam_alive() {
            return;
        }
        const BATCH: usize = 32;
        let mut msgs: [*mut c_void; BATCH] = [std::ptr::null_mut(); BATCH];
        loop {
            // SAFETY: valid interface; out array has BATCH slots.
            let n = unsafe { (self.receive)(self.iface, channel, msgs.as_mut_ptr(), BATCH as i32) };
            if n <= 0 {
                break;
            }
            for &m in &msgs[..(n as usize).min(BATCH)] {
                // SAFETY: m is a live SteamNetworkingMessage_t until released below.
                unsafe {
                    let base = m as *const u8;
                    let ptr = *(base.add(MSG_DATA) as *const *const u8);
                    let len = *(base.add(MSG_SIZE) as *const i32);
                    let from = (self.id_get64)(base.add(MSG_IDENTITY) as *const Identity);
                    let flags = *(base.add(MSG_FLAGS) as *const i32);
                    let data = if ptr.is_null() || len <= 0 { Vec::new() } else { std::slice::from_raw_parts(ptr, len as usize).to_vec() };
                    (self.release)(m);
                    out.push(Received { from, data, flags });
                }
            }
            if (n as usize) < BATCH {
                break;
            }
        }
    }

    fn accept(&mut self, from: u64) -> bool {
        if !steam_alive() {
            return false;
        }
        let id = self.identity(from);
        // SAFETY: valid interface and identity.
        unsafe { (self.accept)(self.iface, &id) }
    }

    fn close(&mut self, peer: u64) -> bool {
        if !steam_alive() {
            return false;
        }
        let id = self.identity(peer);
        // SAFETY: valid interface and identity.
        unsafe { (self.close_session)(self.iface, &id) }
    }

    fn state(&mut self, peer: u64) -> i32 {
        if !steam_alive() {
            return STATE_DEAD;
        }
        let id = self.identity(peer);
        // SAFETY: valid interface and identity; null out-params are allowed.
        unsafe { (self.session_info)(self.iface, &id, std::ptr::null_mut(), std::ptr::null_mut()) }
    }

    fn take_session_requests(&mut self, out: &mut Vec<u64>) {
        if let Ok(mut q) = SESSION_REQUESTS.lock() {
            out.append(&mut q);
        }
    }
}

// ------------------------------------------------------------------ transport

struct Peer {
    steam_id: u64,
    /// Our own back-pressure queue: (flags, steam channel, bytes), sent in order.
    queued: VecDeque<(i32, i32, Vec<u8>)>,
    queued_bytes: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SteamStats {
    pub requests_accepted: u64,
    pub requests_ignored: u64,
    pub dropped_unknown: u64,
    pub probes_sent: u64,
    pub probes_received: u64,
    pub sends_queued: u64,
    pub send_errors: u64,
    pub accept_retries: u64,
}

/// `Transport` over ISteamNetworkingMessages. Addr = SteamID64.
pub struct SteamTransport<A: SteamMessagesApi = SteamApi> {
    api: A,
    conns: HashMap<ConnId, Peer>,
    by_id: HashMap<u64, ConnId>,
    allowed: HashSet<u64>,
    refused: HashSet<u64>,
    /// Allowed peers we have not heard from yet: next probe time.
    awaiting: HashMap<u64, u64>,
    accept_unknown: bool,
    next_conn: ConnId,
    events: Vec<TransportEvent>,
    next_state_check: u64,
    stats: SteamStats,
    scratch: Vec<Received>,
}

const PROBE_EVERY_MS: u64 = 1000;

impl<A: SteamMessagesApi> SteamTransport<A> {
    /// `accept_unknown`: hosts and clients both set false and [`allow`](Self::allow) the
    /// peers they expect (lobby members / the lobby owner).
    pub fn new(api: A, accept_unknown: bool) -> Self {
        SteamTransport {
            api,
            conns: HashMap::new(),
            by_id: HashMap::new(),
            allowed: HashSet::new(),
            refused: HashSet::new(),
            awaiting: HashMap::new(),
            accept_unknown,
            next_conn: 1,
            events: Vec::new(),
            next_state_check: 0,
            stats: SteamStats::default(),
            scratch: Vec::new(),
        }
    }

    pub fn api(&self) -> &A {
        &self.api
    }
    pub fn api_mut(&mut self) -> &mut A {
        &mut self.api
    }
    pub fn stats(&self) -> &SteamStats {
        &self.stats
    }
    pub fn allowed(&self) -> &HashSet<u64> {
        &self.allowed
    }

    /// Allows sessions from this user (a member of our lobby) and starts probing them so the
    /// session opens from our side too.
    pub fn allow(&mut self, steam_id: u64) {
        if steam_id == 0 || self.refused.contains(&steam_id) {
            return;
        }
        if self.allowed.insert(steam_id) && !self.by_id.contains_key(&steam_id) {
            self.awaiting.insert(steam_id, 0);
        }
    }

    /// The user left our lobby: no more sessions from them; an open connection ends with
    /// `Disconnected(ClosedByPeer)` so the session layer sees the peer leave.
    pub fn disallow(&mut self, steam_id: u64) {
        self.allowed.remove(&steam_id);
        self.awaiting.remove(&steam_id);
        if let Some(c) = self.by_id.remove(&steam_id) {
            self.conns.remove(&c);
            self.api.close(steam_id);
            self.events.push(TransportEvent::Disconnected(c, DisconnectReason::ClosedByPeer));
        }
    }

    /// Never accept this user again (a lobby member that is not running the mod).
    pub fn refuse(&mut self, steam_id: u64) {
        self.disallow(steam_id);
        self.refused.insert(steam_id);
        self.api.close(steam_id);
    }

    pub fn steam_id_of(&self, conn: ConnId) -> Option<u64> {
        self.conns.get(&conn).map(|p| p.steam_id)
    }

    fn add(&mut self, steam_id: u64) -> ConnId {
        let c = self.next_conn;
        self.next_conn += 1;
        self.conns.insert(c, Peer { steam_id, queued: VecDeque::new(), queued_bytes: 0 });
        self.by_id.insert(steam_id, c);
        self.awaiting.remove(&steam_id);
        c
    }

    fn decide(&self, from: u64) -> Decision {
        decide(from, self.accept_unknown, &self.allowed, &self.refused)
    }

    /// Sends what Steam refused earlier, in order, until it refuses again.
    fn flush_queued(&mut self) {
        let api = &mut self.api;
        let stats = &mut self.stats;
        let mut broken = Vec::new();
        for (&c, p) in self.conns.iter_mut() {
            while let Some((flags, ch, data)) = p.queued.front() {
                let r = api.send(p.steam_id, data, *flags, *ch);
                if r == ERESULT_OK {
                    p.queued_bytes -= data.len();
                    p.queued.pop_front();
                } else if r == ERESULT_LIMIT_EXCEEDED {
                    break;
                } else {
                    stats.send_errors += 1;
                    broken.push(c);
                    break;
                }
            }
        }
        for c in broken {
            if let Some(p) = self.conns.remove(&c) {
                self.by_id.remove(&p.steam_id);
                self.api.close(p.steam_id);
            }
            self.events.push(TransportEvent::Disconnected(c, DisconnectReason::Timeout));
        }
    }
}

impl<A: SteamMessagesApi> Transport for SteamTransport<A> {
    type Addr = u64;

    fn connect(&mut self, steam_id: u64, _now_ms: u64) -> Result<ConnId, SendError> {
        if let Some(&c) = self.by_id.get(&steam_id) {
            return Ok(c);
        }
        self.refused.remove(&steam_id);
        self.allowed.insert(steam_id);
        let c = self.add(steam_id);
        // Messages are connectionless; the session opens on the first send (which also
        // accepts the remote's session for us).
        self.events.push(TransportEvent::Connected(c));
        Ok(c)
    }

    fn send(&mut self, conn: ConnId, channel: u8, reliability: Reliability, data: &[u8]) -> Result<(), SendError> {
        limits::check(channel, reliability, data.len())?;
        let p = self.conns.get_mut(&conn).ok_or(SendError::UnknownConn)?;
        let flags = match reliability {
            Reliability::ReliableOrdered => SEND_RELIABLE | SEND_AUTO_RESTART_BROKEN_SESSION,
            Reliability::Unreliable => SEND_UNRELIABLE | SEND_NO_NAGLE,
        };
        let ch = STEAM_CHANNEL_BASE + channel as i32;
        if reliability == Reliability::ReliableOrdered && !p.queued.is_empty() {
            // Keep order behind what is already waiting.
            if p.queued_bytes + data.len() > MAX_QUEUED_BYTES {
                self.stats.send_errors += 1;
                return Err(SendError::Backend("steam send queue full".into()));
            }
            p.queued_bytes += data.len();
            p.queued.push_back((flags, ch, data.to_vec()));
            self.stats.sends_queued += 1;
            return Ok(());
        }
        let r = self.api.send(p.steam_id, data, flags, ch);
        match r {
            ERESULT_OK => Ok(()),
            ERESULT_LIMIT_EXCEEDED if reliability == Reliability::ReliableOrdered => {
                if p.queued_bytes + data.len() > MAX_QUEUED_BYTES {
                    self.stats.send_errors += 1;
                    return Err(SendError::Backend("steam send queue full".into()));
                }
                p.queued_bytes += data.len();
                p.queued.push_back((flags, ch, data.to_vec()));
                self.stats.sends_queued += 1;
                Ok(())
            }
            // Unreliable data may be dropped under back-pressure.
            ERESULT_LIMIT_EXCEEDED => Ok(()),
            r => {
                self.stats.send_errors += 1;
                Err(SendError::Backend(format!("SendMessageToUser EResult {r}")))
            }
        }
    }

    fn disconnect(&mut self, conn: ConnId) {
        if let Some(p) = self.conns.remove(&conn) {
            self.by_id.remove(&p.steam_id);
            self.api.close(p.steam_id);
        }
    }

    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>) {
        // 1. Session requests: the filter decides.
        let mut reqs = Vec::new();
        self.api.take_session_requests(&mut reqs);
        for from in reqs {
            match self.decide(from) {
                Decision::Accept => {
                    if self.api.accept(from) {
                        self.stats.requests_accepted += 1;
                    }
                }
                Decision::Ignore => self.stats.requests_ignored += 1,
            }
        }
        // 2. Allowed peers we have not heard from: retry accept, probe now and then.
        let due: Vec<u64> = self.awaiting.iter().filter(|(_, &t)| now_ms >= t).map(|(&id, _)| id).collect();
        for id in due {
            self.awaiting.insert(id, now_ms + PROBE_EVERY_MS);
            if self.api.accept(id) {
                self.stats.accept_retries += 1;
            }
            if self.api.send(id, &[0], SEND_UNRELIABLE | SEND_NO_NAGLE, STEAM_PROBE_CHANNEL) == ERESULT_OK {
                self.stats.probes_sent += 1;
            }
        }
        // 3. Back-pressure queue.
        self.flush_queued();
        // 4. Probes are transport-only.
        let mut buf = std::mem::take(&mut self.scratch);
        buf.clear();
        self.api.receive(STEAM_PROBE_CHANNEL, &mut buf);
        self.stats.probes_received += buf.len() as u64;
        // 5. Data.
        for ch in 0..CHANNEL_COUNT {
            buf.clear();
            self.api.receive(STEAM_CHANNEL_BASE + ch as i32, &mut buf);
            for m in buf.drain(..) {
                let conn = match self.by_id.get(&m.from) {
                    Some(&c) => c,
                    None if self.decide(m.from) == Decision::Accept => {
                        let c = self.add(m.from);
                        self.events.push(TransportEvent::Connected(c));
                        c
                    }
                    None => {
                        // Not a member of our lobby: dropped, never surfaced.
                        self.stats.dropped_unknown += 1;
                        continue;
                    }
                };
                let reliability = if m.flags & SEND_RELIABLE != 0 { Reliability::ReliableOrdered } else { Reliability::Unreliable };
                self.events.push(TransportEvent::Message { conn, channel: ch, reliability, data: m.data });
            }
        }
        self.scratch = buf;
        // 6. Liveness.
        if now_ms >= self.next_state_check {
            self.next_state_check = now_ms + 1000;
            let mut dead = Vec::new();
            for (&c, p) in &self.conns {
                let reason = match self.api.state(p.steam_id) {
                    STATE_CLOSED_BY_PEER => Some(DisconnectReason::ClosedByPeer),
                    STATE_PROBLEM_DETECTED_LOCALLY | STATE_DEAD => Some(DisconnectReason::Timeout),
                    _ => None,
                };
                if let Some(r) = reason {
                    dead.push((c, r));
                }
            }
            for (c, r) in dead {
                if let Some(p) = self.conns.remove(&c) {
                    self.by_id.remove(&p.steam_id);
                    self.api.close(p.steam_id);
                }
                self.events.push(TransportEvent::Disconnected(c, r));
            }
        }
        out.append(&mut self.events);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_module_is_an_error() {
        assert!(matches!(SteamApi::load_from("kmp_no_such_module_xyz.dll"), Err(LoadError::ModuleNotLoaded(_)) | Err(LoadError::Unsupported)));
    }

    #[cfg(windows)]
    #[test]
    fn missing_symbol_is_an_error() {
        // kernel32 is always loaded and has none of the Steam exports.
        assert!(matches!(SteamApi::load_from("kernel32.dll"), Err(LoadError::MissingSymbol(_))));
    }

    #[test]
    fn identity_and_message_layout_constants() {
        assert_eq!(std::mem::size_of::<Identity>(), 136);
        assert_eq!(MSG_IDENTITY + 136, 0x98); // next field m_nConnUserData at 0x98
        // 0x98 conn user data, 0xA0 time, 0xA8 number, 0xB0/0xB8 fn ptrs, 0xC0 channel.
        assert_eq!(MSG_CHANNEL, 0x98 + 8 * 5);
        assert_eq!(MSG_FLAGS, MSG_CHANNEL + 4);
    }

    #[test]
    fn filter_accepts_only_allowed_and_never_refused() {
        let allowed: HashSet<u64> = [10, 11].into_iter().collect();
        let refused: HashSet<u64> = [11].into_iter().collect();
        assert_eq!(decide(10, false, &allowed, &refused), Decision::Accept);
        assert_eq!(decide(11, false, &allowed, &refused), Decision::Ignore);
        assert_eq!(decide(12, false, &allowed, &refused), Decision::Ignore);
        assert_eq!(decide(12, true, &allowed, &refused), Decision::Accept);
        assert_eq!(decide(11, true, &allowed, &refused), Decision::Ignore);
        assert_eq!(decide(0, true, &allowed, &refused), Decision::Ignore);
    }
}
