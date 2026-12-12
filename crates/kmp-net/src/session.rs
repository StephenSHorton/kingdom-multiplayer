//! Types shared by the host and client session layers.

use crate::limits::SendError;
use crate::transport::DisconnectReason;
use crate::validate::Rules;
use crate::wire::{ModList, PeerId, RejectReason, PROTO};

/// Why a peer (or our client) left the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaveReason {
    /// The transport closed or lost the connection.
    Transport(DisconnectReason),
    /// No traffic for `timeout_ms` (or no welcome within `handshake_timeout_ms`).
    Timeout,
    /// Rejected or kicked, with the reason sent on the wire.
    Rejected(RejectReason),
    /// A reliable-channel validation failure broke the stream.
    Violation,
    /// We closed it locally.
    Closed,
    /// A reliable send to this peer failed in the backend; its stream is broken.
    SendFailed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionError {
    UnknownKind(u8),
    /// This side may not send this kind (whitelist direction).
    NotAllowed(u8),
    TooLarge { len: usize, max: usize },
    UnknownPeer(PeerId),
    NotJoined,
    Transport(SendError),
}

impl From<SendError> for SessionError {
    fn from(e: SendError) -> Self {
        SessionError::Transport(e)
    }
}

/// Fan-out target for host sends and relays.
///
/// Policy for peers that are joined but not yet caught up (still loading the world
/// sync): `CaughtUp*` targets skip them and nothing is buffered here. Whatever they
/// miss is the caller's job to cover (the game's own catch-up sends state after the
/// world sync, then the caller calls `set_caught_up`). `Joined*` targets include them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    One(PeerId),
    CaughtUp,
    CaughtUpExcept(PeerId),
    Joined,
    JoinedExcept(PeerId),
}

/// Identity of this build, compared in the handshake.
#[derive(Clone, Debug)]
pub struct Identity {
    pub proto: u16,
    pub game_build_hash: [u8; 32],
    pub mod_version: String,
    pub name: String,
    /// The mods this side runs, sent in HELLO (client) or WELCOME (host). The host refuses a
    /// joiner whose list differs (`ModsMismatch`) unless `SessionConfig::refuse_mods_mismatch`
    /// is off.
    pub mods: ModList,
}

impl Identity {
    pub fn new(game_build_hash: [u8; 32], mod_version: &str, name: &str) -> Self {
        Identity { proto: PROTO, game_build_hash, mod_version: mod_version.into(), name: name.into(), mods: ModList::default() }
    }
    pub fn with_mods(mut self, mods: ModList) -> Self {
        self.mods = mods;
        self
    }
}

/// Timing and policy knobs. Defaults are generous: a client loading an island can
/// stall its tick for a long time, and real traffic rates are not measured yet.
#[derive(Clone, Debug)]
pub struct Timing {
    pub ping_interval_ms: u64,
    /// Any received traffic resets this.
    pub timeout_ms: u64,
    pub handshake_timeout_ms: u64,
    /// After a reject/kick, how long to keep the connection so the REJECT gets out.
    pub reject_linger_ms: u64,
    /// Unreliable-channel violations tolerated before a kick.
    pub max_strikes: u32,
}

impl Default for Timing {
    fn default() -> Self {
        Timing { ping_interval_ms: 1000, timeout_ms: 30_000, handshake_timeout_ms: 10_000, reject_linger_ms: 500, max_strikes: 16 }
    }
}

#[derive(Clone, Debug)]
pub struct SessionConfig {
    pub identity: Identity,
    pub timing: Timing,
    pub rules: Rules,
    /// Host: refuse a joiner whose mods list (ids and versions) differs from ours, with the
    /// differences in the reject detail. On by default (Stephen, 2026-12-12).
    pub refuse_mods_mismatch: bool,
}

impl SessionConfig {
    pub fn new(identity: Identity) -> Self {
        SessionConfig { identity, timing: Timing::default(), rules: Rules::default(), refuse_mods_mismatch: true }
    }
}
