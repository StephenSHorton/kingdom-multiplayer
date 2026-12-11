//! Steam backend: `ISteamNetworkingMessages` through the flat C API exported by the
//! game's own `steam_api64.dll`.
//!
//! STATUS: UNVERIFIED. Compiles and its load-failure paths are unit-tested, but it has
//! never sent a packet. It can only be live-tested with two Steam accounts on two PCs
//! (one account cannot P2P to itself).
//!
//! Rules this module follows:
//! - It never loads a second copy of the DLL: `GetModuleHandleW` on the module the game
//!   already loaded. Missing module or symbol -> `Err`, never a panic.
//! - It never calls `SteamAPI_RunCallbacks` or `SteamAPI_ManualDispatch_*`: those would
//!   consume the game's own callbacks. That means we never see
//!   `SteamNetworkingMessagesSessionRequest_t`. Instead the host calls
//!   `AcceptSessionWithUser` for peers it has allowed (lobby members), and both sides
//!   rely on the documented rule that sending to a user auto-accepts their session.
//!   Whether `AcceptSessionWithUser` works before the request arrives is the main
//!   unverified piece.
//! - Identities go through the exported `SteamNetworkingIdentity_*` helpers; the only
//!   hand-written offsets are into `SteamNetworkingMessage_t` (see `MSG_*` below; they
//!   match the game's Steamworks.NET struct layout, still unverified at runtime).
//! - Every send passes [`crate::limits::check`] before any FFI call.

use crate::limits::{self, Reliability, SendError, CHANNEL_COUNT};
use crate::transport::{ConnId, DisconnectReason, Transport, TransportEvent};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;

/// Our channels map to Steam channels BASE..BASE+CHANNEL_COUNT. The game does not use
/// ISteamNetworkingMessages at all (it uses the old ISteamNetworking P2P API); the
/// offset only keeps us clear of anything else in the process that might.
pub const STEAM_CHANNEL_BASE: i32 = 0x4B4D00;

// Constants (values from the game's Steamworks.NET).
const SEND_UNRELIABLE: i32 = 0;
const SEND_NO_NAGLE: i32 = 1;
const SEND_RELIABLE: i32 = 8;
const SEND_AUTO_RESTART_BROKEN_SESSION: i32 = 32;
const ERESULT_OK: i32 = 1;
const STATE_CLOSED_BY_PEER: i32 = 4;
const STATE_PROBLEM_DETECTED_LOCALLY: i32 = 5;
const STATE_DEAD: i32 = -3;

/// `SteamNetworkingIdentity` is 136 bytes (0x88). Opaque to us; filled by helpers.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub struct Identity([u8; 136]);

// SteamNetworkingMessage_t field offsets (x64, pack 8). UNVERIFIED at runtime.
const MSG_DATA: usize = 0x0; // void* m_pData
const MSG_SIZE: usize = 0x8; // int m_cbSize
const MSG_IDENTITY: usize = 0x10; // SteamNetworkingIdentity m_identityPeer
const MSG_FLAGS: usize = 0xC4; // int m_nFlags

type FnAccessor = unsafe extern "C" fn() -> *mut c_void;
type FnSend = unsafe extern "C" fn(*mut c_void, *const Identity, *const c_void, u32, i32, i32) -> i32;
type FnReceive = unsafe extern "C" fn(*mut c_void, i32, *mut *mut c_void, i32) -> i32;
type FnIdentityBool = unsafe extern "C" fn(*mut c_void, *const Identity) -> bool;
type FnCloseChannel = unsafe extern "C" fn(*mut c_void, *const Identity, i32) -> bool;
type FnSessionInfo = unsafe extern "C" fn(*mut c_void, *const Identity, *mut c_void, *mut c_void) -> i32;
type FnRelease = unsafe extern "C" fn(*mut c_void);
type FnIdClear = unsafe extern "C" fn(*mut Identity);
type FnIdSet64 = unsafe extern "C" fn(*mut Identity, u64);
type FnIdGet64 = unsafe extern "C" fn(*const Identity) -> u64;
type FnUserAccessor = unsafe extern "C" fn() -> *mut c_void;
type FnUserSteamId = unsafe extern "C" fn(*mut c_void) -> u64;

#[cfg(windows)]
mod sys {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        pub fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
}

/// Resolved flat API. All pointers come from the already-loaded module.
pub struct SteamApi {
    iface: *mut c_void,
    send: FnSend,
    receive: FnReceive,
    accept: FnIdentityBool,
    close_session: FnIdentityBool,
    #[allow(dead_code)]
    close_channel: FnCloseChannel,
    session_info: FnSessionInfo,
    release: FnRelease,
    id_clear: FnIdClear,
    id_set64: FnIdSet64,
    id_get64: FnIdGet64,
    user: Option<(FnUserAccessor, FnUserSteamId)>,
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

impl SteamApi {
    /// Resolves the API from the game's already-loaded `steam_api64.dll`.
    pub fn load() -> Result<Self, LoadError> {
        Self::load_from("steam_api64.dll")
    }

    /// Same as [`load`](Self::load) with an explicit module name (tests use a bogus one).
    #[cfg(windows)]
    pub fn load_from(module: &str) -> Result<Self, LoadError> {
        let wide: Vec<u16> = module.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: valid NUL-terminated wide string; GetModuleHandleW does not load anything.
        let h = unsafe { sys::GetModuleHandleW(wide.as_ptr()) };
        if h.is_null() {
            return Err(LoadError::ModuleNotLoaded(module.to_string()));
        }
        let sym = |name: &'static str| -> Result<*mut c_void, LoadError> {
            let c: Vec<u8> = name.bytes().chain(std::iter::once(0)).collect();
            // SAFETY: valid module handle and NUL-terminated name.
            let p = unsafe { sys::GetProcAddress(h, c.as_ptr()) };
            if p.is_null() { Err(LoadError::MissingSymbol(name)) } else { Ok(p) }
        };
        // SAFETY (all transmutes): each symbol is the documented flat-API function with
        // exactly this C signature in steamworks_sdk's steam_api_flat.h.
        unsafe {
            let accessor = std::mem::transmute::<*mut c_void, FnAccessor>(sym("SteamAPI_SteamNetworkingMessages_SteamAPI_v002")?);
            let api = SteamApi {
                iface: std::ptr::null_mut(),
                send: std::mem::transmute::<*mut c_void, FnSend>(sym("SteamAPI_ISteamNetworkingMessages_SendMessageToUser")?),
                receive: std::mem::transmute::<*mut c_void, FnReceive>(sym("SteamAPI_ISteamNetworkingMessages_ReceiveMessagesOnChannel")?),
                accept: std::mem::transmute::<*mut c_void, FnIdentityBool>(sym("SteamAPI_ISteamNetworkingMessages_AcceptSessionWithUser")?),
                close_session: std::mem::transmute::<*mut c_void, FnIdentityBool>(sym("SteamAPI_ISteamNetworkingMessages_CloseSessionWithUser")?),
                close_channel: std::mem::transmute::<*mut c_void, FnCloseChannel>(sym("SteamAPI_ISteamNetworkingMessages_CloseChannelWithUser")?),
                session_info: std::mem::transmute::<*mut c_void, FnSessionInfo>(sym("SteamAPI_ISteamNetworkingMessages_GetSessionConnectionInfo")?),
                release: std::mem::transmute::<*mut c_void, FnRelease>(sym("SteamAPI_SteamNetworkingMessage_t_Release")?),
                id_clear: std::mem::transmute::<*mut c_void, FnIdClear>(sym("SteamAPI_SteamNetworkingIdentity_Clear")?),
                id_set64: std::mem::transmute::<*mut c_void, FnIdSet64>(sym("SteamAPI_SteamNetworkingIdentity_SetSteamID64")?),
                id_get64: std::mem::transmute::<*mut c_void, FnIdGet64>(sym("SteamAPI_SteamNetworkingIdentity_GetSteamID64")?),
                user: match (sym("SteamAPI_SteamUser_v023"), sym("SteamAPI_ISteamUser_GetSteamID")) {
                    (Ok(a), Ok(g)) => Some((std::mem::transmute::<*mut c_void, FnUserAccessor>(a), std::mem::transmute::<*mut c_void, FnUserSteamId>(g))),
                    _ => None,
                },
            };
            let iface = accessor();
            if iface.is_null() {
                return Err(LoadError::NullInterface);
            }
            Ok(SteamApi { iface, ..api })
        }
    }

    #[cfg(not(windows))]
    pub fn load_from(_module: &str) -> Result<Self, LoadError> {
        Err(LoadError::Unsupported)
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
            if u.is_null() { None } else { Some(get(u)) }
        }
    }
}

struct Peer {
    steam_id: u64,
    identity: Identity,
}

/// `Transport` over ISteamNetworkingMessages. Addr = SteamID64. UNVERIFIED.
pub struct SteamTransport {
    api: SteamApi,
    conns: HashMap<ConnId, Peer>,
    by_id: HashMap<u64, ConnId>,
    allowed: HashSet<u64>,
    accept_unknown: bool,
    next_conn: ConnId,
    events: Vec<TransportEvent>,
    next_state_check: u64,
}

impl SteamTransport {
    /// `accept_unknown`: hosts set false and [`allow`](Self::allow) lobby members.
    pub fn new(api: SteamApi, accept_unknown: bool) -> Self {
        SteamTransport {
            api,
            conns: HashMap::new(),
            by_id: HashMap::new(),
            allowed: HashSet::new(),
            accept_unknown,
            next_conn: 1,
            events: Vec::new(),
            next_state_check: 0,
        }
    }

    /// Allows (and pre-accepts) sessions from this user, e.g. a member of our lobby.
    pub fn allow(&mut self, steam_id: u64) {
        self.allowed.insert(steam_id);
        let id = self.api.identity(steam_id);
        // SAFETY: valid interface pointer and identity.
        unsafe { (self.api.accept)(self.api.iface, &id) };
    }

    pub fn disallow(&mut self, steam_id: u64) {
        self.allowed.remove(&steam_id);
        if let Some(&c) = self.by_id.get(&steam_id) {
            self.disconnect(c);
        }
    }

    pub fn steam_id_of(&self, conn: ConnId) -> Option<u64> {
        self.conns.get(&conn).map(|p| p.steam_id)
    }

    fn add(&mut self, steam_id: u64) -> ConnId {
        let c = self.next_conn;
        self.next_conn += 1;
        let identity = self.api.identity(steam_id);
        self.conns.insert(c, Peer { steam_id, identity });
        self.by_id.insert(steam_id, c);
        c
    }
}

impl Transport for SteamTransport {
    type Addr = u64;

    fn connect(&mut self, steam_id: u64, _now_ms: u64) -> Result<ConnId, SendError> {
        if let Some(&c) = self.by_id.get(&steam_id) {
            return Ok(c);
        }
        self.allowed.insert(steam_id);
        let c = self.add(steam_id);
        // Messages are connectionless; the session opens on first send.
        self.events.push(TransportEvent::Connected(c));
        Ok(c)
    }

    fn send(&mut self, conn: ConnId, channel: u8, reliability: Reliability, data: &[u8]) -> Result<(), SendError> {
        limits::check(channel, reliability, data.len())?;
        let p = self.conns.get(&conn).ok_or(SendError::UnknownConn)?;
        let flags = match reliability {
            Reliability::ReliableOrdered => SEND_RELIABLE | SEND_AUTO_RESTART_BROKEN_SESSION,
            Reliability::Unreliable => SEND_UNRELIABLE | SEND_NO_NAGLE,
        };
        // SAFETY: valid interface, identity and buffer (len checked above, fits u32).
        let r = unsafe {
            (self.api.send)(self.api.iface, &p.identity, data.as_ptr() as *const c_void, data.len() as u32, flags, STEAM_CHANNEL_BASE + channel as i32)
        };
        if r == ERESULT_OK { Ok(()) } else { Err(SendError::Backend(format!("SendMessageToUser EResult {r}"))) }
    }

    fn disconnect(&mut self, conn: ConnId) {
        if let Some(p) = self.conns.remove(&conn) {
            self.by_id.remove(&p.steam_id);
            // SAFETY: valid interface and identity.
            unsafe { (self.api.close_session)(self.api.iface, &p.identity) };
        }
    }

    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>) {
        const BATCH: usize = 32;
        let mut msgs: [*mut c_void; BATCH] = [std::ptr::null_mut(); BATCH];
        for ch in 0..CHANNEL_COUNT {
            loop {
                // SAFETY: valid interface; out array has BATCH slots.
                let n = unsafe { (self.api.receive)(self.api.iface, STEAM_CHANNEL_BASE + ch as i32, msgs.as_mut_ptr(), BATCH as i32) };
                if n <= 0 {
                    break;
                }
                for &m in &msgs[..n as usize] {
                    // SAFETY: m is a live SteamNetworkingMessage_t until released below.
                    let (sid, data, flags) = unsafe {
                        let base = m as *const u8;
                        let ptr = *(base.add(MSG_DATA) as *const *const u8);
                        let len = *(base.add(MSG_SIZE) as *const i32);
                        let sid = (self.api.id_get64)(base.add(MSG_IDENTITY) as *const Identity);
                        let flags = *(base.add(MSG_FLAGS) as *const i32);
                        let data = if ptr.is_null() || len <= 0 { Vec::new() } else { std::slice::from_raw_parts(ptr, len as usize).to_vec() };
                        (self.api.release)(m);
                        (sid, data, flags)
                    };
                    let conn = match self.by_id.get(&sid) {
                        Some(&c) => c,
                        None if self.accept_unknown || self.allowed.contains(&sid) => {
                            let c = self.add(sid);
                            self.events.push(TransportEvent::Connected(c));
                            c
                        }
                        None => continue, // not ours: dropped
                    };
                    let reliability = if flags & SEND_RELIABLE != 0 { Reliability::ReliableOrdered } else { Reliability::Unreliable };
                    self.events.push(TransportEvent::Message { conn, channel: ch, reliability, data });
                }
                if (n as usize) < BATCH {
                    break;
                }
            }
        }
        if now_ms >= self.next_state_check {
            self.next_state_check = now_ms + 1000;
            let mut dead = Vec::new();
            for (&c, p) in &self.conns {
                // SAFETY: valid interface and identity; null out-params are allowed.
                let st = unsafe { (self.api.session_info)(self.api.iface, &p.identity, std::ptr::null_mut(), std::ptr::null_mut()) };
                let reason = match st {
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
    }
}
