//! The transport interface every backend implements.
//!
//! Time is passed in by the caller (`now_ms`, any monotonic millisecond clock), so the
//! loopback backend runs on virtual time and tests need no sleeps.

pub use crate::limits::{Reliability, SendError};

/// A backend-local connection handle. Not meaningful across machines.
pub type ConnId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisconnectReason {
    /// The remote side closed the connection.
    ClosedByPeer,
    /// No progress for too long (unacked reliable data, or the backend reported a problem).
    Timeout,
    /// An outgoing connect never completed.
    ConnectFailed,
    /// The remote broke the wire protocol (bad fragment stream, etc.).
    ProtocolError,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportEvent {
    Connected(ConnId),
    Disconnected(ConnId, DisconnectReason),
    Message { conn: ConnId, channel: u8, reliability: Reliability, data: Vec<u8> },
}

pub trait Transport {
    /// Backend address type (loopback endpoint id, socket address, Steam id).
    type Addr;

    /// Starts an outgoing connection. Messages may be queued before `Connected`.
    fn connect(&mut self, addr: Self::Addr, now_ms: u64) -> Result<ConnId, SendError>;

    /// Sends one message. Every backend calls [`crate::limits::check`] first.
    fn send(&mut self, conn: ConnId, channel: u8, reliability: Reliability, data: &[u8]) -> Result<(), SendError>;

    /// Closes a connection. The remote gets `Disconnected(ClosedByPeer)`; no local event.
    fn disconnect(&mut self, conn: ConnId);

    /// Advances timers and appends events that are due.
    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>);
}
