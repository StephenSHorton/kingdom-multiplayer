//! One transport type for the loader's session: the localhost UDP backend (rig runs) or
//! the Steam backend (real players). The session layer (`HostSession`/`ClientSession`) and
//! everything above it are the same code for both; only this enum differs.

use crate::limits::{Reliability, SendError};
use crate::steam::{SteamApi, SteamTransport};
use crate::transport::{ConnId, Transport, TransportEvent};
use crate::udp::UdpTransport;
use std::net::SocketAddr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnyAddr {
    Udp(SocketAddr),
    Steam(u64),
}

pub enum AnyTransport {
    Udp(UdpTransport),
    Steam(SteamTransport<SteamApi>),
}

impl AnyTransport {
    pub fn kind(&self) -> &'static str {
        match self {
            AnyTransport::Udp(_) => "udp",
            AnyTransport::Steam(_) => "steam",
        }
    }
    pub fn steam(&self) -> Option<&SteamTransport<SteamApi>> {
        match self {
            AnyTransport::Steam(t) => Some(t),
            _ => None,
        }
    }
    pub fn steam_mut(&mut self) -> Option<&mut SteamTransport<SteamApi>> {
        match self {
            AnyTransport::Steam(t) => Some(t),
            _ => None,
        }
    }
}

impl From<UdpTransport> for AnyTransport {
    fn from(t: UdpTransport) -> Self {
        AnyTransport::Udp(t)
    }
}

impl From<SteamTransport<SteamApi>> for AnyTransport {
    fn from(t: SteamTransport<SteamApi>) -> Self {
        AnyTransport::Steam(t)
    }
}

impl Transport for AnyTransport {
    type Addr = AnyAddr;

    fn connect(&mut self, addr: AnyAddr, now_ms: u64) -> Result<ConnId, SendError> {
        match (self, addr) {
            (AnyTransport::Udp(t), AnyAddr::Udp(a)) => t.connect(a, now_ms),
            (AnyTransport::Steam(t), AnyAddr::Steam(id)) => t.connect(id, now_ms),
            _ => Err(SendError::Backend("address does not match the transport".into())),
        }
    }

    fn send(&mut self, conn: ConnId, channel: u8, reliability: Reliability, data: &[u8]) -> Result<(), SendError> {
        match self {
            AnyTransport::Udp(t) => t.send(conn, channel, reliability, data),
            AnyTransport::Steam(t) => t.send(conn, channel, reliability, data),
        }
    }

    fn disconnect(&mut self, conn: ConnId) {
        match self {
            AnyTransport::Udp(t) => t.disconnect(conn),
            AnyTransport::Steam(t) => t.disconnect(conn),
        }
    }

    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>) {
        match self {
            AnyTransport::Udp(t) => t.poll(now_ms, out),
            AnyTransport::Steam(t) => t.poll(now_ms, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::udp::UdpConfig;

    #[test]
    fn mismatched_address_is_refused() {
        let mut t = AnyTransport::from(UdpTransport::bind(0, UdpConfig::default()).unwrap());
        assert_eq!(t.kind(), "udp");
        assert!(t.connect(AnyAddr::Steam(5), 0).is_err());
        assert!(t.steam().is_none());
    }
}
