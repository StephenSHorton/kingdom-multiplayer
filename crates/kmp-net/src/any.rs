//! One transport type for the loader's session: the localhost UDP backend (rig runs) or
//! the Steam backend (real players), as the primary [`Link`], wrapped in [`Mux`] for a second
//! game copy on the same PC (a local 127.0.0.1 listener on the host, forwarding on a client;
//! docs/design/TWO-COPIES-PER-PC.md). The session layer (`HostSession`/`ClientSession`) and
//! everything above it are the same code for every combination.

use crate::limits::{Reliability, SendError};
use crate::mux::Mux;
use crate::steam::{SteamApi, SteamTransport};
use crate::transport::{ConnId, Transport, TransportEvent};
use crate::udp::UdpTransport;
use std::net::SocketAddr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnyAddr {
    Udp(SocketAddr),
    Steam(u64),
}

/// The primary link: UDP (127.0.0.1) or Steam.
pub enum Link {
    Udp(UdpTransport),
    Steam(SteamTransport<SteamApi>),
}

impl Link {
    /// The bound address of a UDP link.
    pub fn udp_addr(&self) -> Option<SocketAddr> {
        match self {
            Link::Udp(t) => t.local_addr().ok(),
            _ => None,
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Link::Udp(_) => "udp",
            Link::Steam(_) => "steam",
        }
    }
    pub fn steam(&self) -> Option<&SteamTransport<SteamApi>> {
        match self {
            Link::Steam(t) => Some(t),
            _ => None,
        }
    }
    pub fn steam_mut(&mut self) -> Option<&mut SteamTransport<SteamApi>> {
        match self {
            Link::Steam(t) => Some(t),
            _ => None,
        }
    }
}

impl From<UdpTransport> for Link {
    fn from(t: UdpTransport) -> Self {
        Link::Udp(t)
    }
}

impl From<SteamTransport<SteamApi>> for Link {
    fn from(t: SteamTransport<SteamApi>) -> Self {
        Link::Steam(t)
    }
}

impl Transport for Link {
    type Addr = AnyAddr;

    fn connect(&mut self, addr: AnyAddr, now_ms: u64) -> Result<ConnId, SendError> {
        match (self, addr) {
            (Link::Udp(t), AnyAddr::Udp(a)) => t.connect(a, now_ms),
            (Link::Steam(t), AnyAddr::Steam(id)) => t.connect(id, now_ms),
            _ => Err(SendError::Backend("address does not match the transport".into())),
        }
    }

    fn send(&mut self, conn: ConnId, channel: u8, reliability: Reliability, data: &[u8]) -> Result<(), SendError> {
        match self {
            Link::Udp(t) => t.send(conn, channel, reliability, data),
            Link::Steam(t) => t.send(conn, channel, reliability, data),
        }
    }

    fn disconnect(&mut self, conn: ConnId) {
        match self {
            Link::Udp(t) => t.disconnect(conn),
            Link::Steam(t) => t.disconnect(conn),
        }
    }

    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>) {
        match self {
            Link::Udp(t) => t.poll(now_ms, out),
            Link::Steam(t) => t.poll(now_ms, out),
        }
    }
}

/// The loader's transport: the primary link plus an optional 127.0.0.1 listener.
pub type AnyTransport = Mux<Link, UdpTransport>;

impl From<UdpTransport> for AnyTransport {
    fn from(t: UdpTransport) -> Self {
        Mux::new(Link::Udp(t))
    }
}

impl From<SteamTransport<SteamApi>> for AnyTransport {
    fn from(t: SteamTransport<SteamApi>) -> Self {
        Mux::new(Link::Steam(t))
    }
}

impl AnyTransport {
    /// "udp" / "steam", with "+local" while a local listener is attached.
    pub fn kind(&self) -> &'static str {
        match (self.inner().kind(), self.local_attached()) {
            ("udp", false) => "udp",
            ("udp", true) => "udp+local",
            (_, false) => "steam",
            (_, true) => "steam+local",
        }
    }
    pub fn steam(&self) -> Option<&SteamTransport<SteamApi>> {
        self.inner().steam()
    }
    pub fn steam_mut(&mut self) -> Option<&mut SteamTransport<SteamApi>> {
        self.inner_mut().steam_mut()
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
        t.attach_local(UdpTransport::bind(0, UdpConfig { accept_incoming: true, ..Default::default() }).unwrap(), "test");
        assert_eq!(t.kind(), "udp+local");
    }
}
