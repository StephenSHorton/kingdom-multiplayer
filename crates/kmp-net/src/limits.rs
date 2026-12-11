//! Limits shared by every backend. All backends call [`check`] before sending, so a
//! test over loopback or UDP fails exactly where the Steam backend would (the PITT
//! lane lesson: a test transport that is looser than the real one hides bugs).

/// Steam's `k_cbMaxSteamNetworkingSocketsMessageSizeSend` (524288), as found in the
/// game's own Steamworks.NET `Constants`. This is the largest message
/// `ISteamNetworkingMessages::SendMessageToUser` accepts. It is a whole-message cap
/// (our envelope header included).
pub const STEAM_MAX_MESSAGE: usize = 524_288;

/// Largest message any backend will send (reliable).
pub const MAX_MESSAGE: usize = STEAM_MAX_MESSAGE;

/// Largest unreliable message. Our own cap: Steam would fragment a bigger unreliable
/// message and lose the whole thing if any fragment drops, so we keep unreliable
/// traffic to one datagram on every backend.
pub const MAX_UNRELIABLE: usize = 1200;

/// Number of logical channels. ISteamNetworkingMessages has no hard channel count;
/// this cap is ours, so every backend (and every test) uses the same fixed set.
pub const CHANNEL_COUNT: u8 = 4;

/// Logical channels.
pub mod channel {
    /// Handshake and session control (reliable, ordered).
    pub const CONTROL: u8 = 0;
    /// The game's own replication stream (reliable, ordered).
    pub const GAME: u8 = 1;
    /// Bulk transfers, e.g. world sync chunks (reliable, ordered). Separate from
    /// GAME so a big transfer does not hold up control traffic on our transports.
    pub const BULK: u8 = 2;
    /// Unreliable traffic: heartbeats, positions.
    pub const STATE: u8 = 3;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reliability {
    /// Delivered once, in order relative to other reliable messages on the same channel.
    ReliableOrdered,
    /// May be lost, duplicated or reordered.
    Unreliable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    TooLarge { len: usize, max: usize },
    BadChannel(u8),
    UnknownConn,
    /// Backend-level failure (e.g. a Steam EResult other than OK).
    Backend(String),
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SendError::TooLarge { len, max } => write!(f, "message too large: {len} > {max}"),
            SendError::BadChannel(c) => write!(f, "bad channel {c} (max {})", CHANNEL_COUNT - 1),
            SendError::UnknownConn => write!(f, "unknown connection"),
            SendError::Backend(s) => write!(f, "backend: {s}"),
        }
    }
}
impl std::error::Error for SendError {}

/// The one gate every backend calls before sending.
pub fn check(channel: u8, reliability: Reliability, len: usize) -> Result<(), SendError> {
    if channel >= CHANNEL_COUNT {
        return Err(SendError::BadChannel(channel));
    }
    let max = match reliability {
        Reliability::ReliableOrdered => MAX_MESSAGE,
        Reliability::Unreliable => MAX_UNRELIABLE,
    };
    if len > max {
        return Err(SendError::TooLarge { len, max });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn check_bounds() {
        assert!(check(0, Reliability::ReliableOrdered, MAX_MESSAGE).is_ok());
        assert_eq!(
            check(0, Reliability::ReliableOrdered, MAX_MESSAGE + 1),
            Err(SendError::TooLarge { len: MAX_MESSAGE + 1, max: MAX_MESSAGE })
        );
        assert!(check(3, Reliability::Unreliable, MAX_UNRELIABLE).is_ok());
        assert!(check(3, Reliability::Unreliable, MAX_UNRELIABLE + 1).is_err());
        assert_eq!(check(CHANNEL_COUNT, Reliability::Unreliable, 1), Err(SendError::BadChannel(CHANNEL_COUNT)));
    }
}
