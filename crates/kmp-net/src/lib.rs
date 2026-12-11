//! kmp-net: transport + session layer for kingdom-multiplayer (N-player co-op).
//!
//! - [`transport::Transport`]: one interface, three backends:
//!   [`loopback`] (in-process, virtual time, fault injection),
//!   [`udp`] (127.0.0.1 only, own reliable-ordered channels with fragmentation),
//!   [`steam`] (ISteamNetworkingMessages flat API; logic unit-tested against a fake Steam,
//!   the real two-account path UNVERIFIED), and [`any::AnyTransport`] to pick one at runtime.
//! - [`mux`]: a second game copy per PC (local listener on the host, forwarding on a client).
//! - [`steam_lobby`]: our Steam lobby (tags, join gates, member tracker, flat matchmaking).
//! - [`limits`]: Steam's limits, enforced by every backend.
//! - Session: [`wire`] (envelope + handshake), [`validate`], [`host`], [`client`].
//!
//! See docs/PROTOCOL.md at the repo root.

pub mod any;
pub mod client;
pub mod host;
pub mod limits;
pub mod loopback;
pub mod mux;
pub mod rng;
pub mod session;
pub mod steam;
#[cfg(test)]
mod steam_fake;
pub mod steam_lobby;
pub mod transport;
pub mod udp;
pub mod validate;
pub mod wire;

pub use client::{ClientEvent, ClientSession, ClientState};
pub use host::{HostEvent, HostSession, PeerInfo};
pub use limits::{channel, Reliability, SendError, CHANNEL_COUNT, MAX_MESSAGE, MAX_UNRELIABLE};
pub use session::{Identity, LeaveReason, SessionConfig, SessionError, Target, Timing};
pub use transport::{ConnId, DisconnectReason, Transport, TransportEvent};
pub use wire::{kind, PeerId, RejectReason, HOST_PEER};
