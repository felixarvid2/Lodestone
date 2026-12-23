//! The addresses a fetcher may connect to, checked on every answer of the resolver.
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use crate::AddressSpace;

/// The addresses a fetcher may connect to.
#[derive(Clone, Debug, Default)]
pub(crate) struct Reach {
    /// All when `None`.
    limit: Option<AddressSpace>,
    /// Of a fetcher for one origin: where its host was found so far. Whoever owns the name of a
    /// page can give it another address at any time. A page that came from the public web must
    /// not become "same-origin" with this machine or its network that way (DNS rebinding).
    pin: Option<Arc<Mutex<Option<AddressSpace>>>>,
}

impl Reach {
    pub(crate) fn within(limit: AddressSpace) -> Reach {
        Reach {
            limit: Some(limit),
            pin: None,
        }
    }

    /// For requests to one host, which stays in the address space it is found in.
    pub(crate) fn pinned(limit: Option<AddressSpace>) -> Reach {
        Reach {
            limit,
            pin: Some(Arc::default()),
        }
    }

    /// For another host, and at most `space`.
    pub(crate) fn elsewhere(&self, space: AddressSpace) -> Reach {
        Reach::within(self.limit.map_or(space, |limit| limit.min(space)))
    }

    /// Leaves the addresses that may be used. Of an answer with a public and a local address
    /// only the public one counts.
    pub(crate) fn admit(&self, found: &mut Vec<SocketAddr>) {
        let mut pin = (self.pin.as_ref()).map(|p| p.lock().unwrap_or_else(PoisonError::into_inner));
        let mut limit = self.limit;
        if let Some(pinned) = pin.as_deref().copied().flatten() {
            limit = Some(limit.map_or(pinned, |limit| limit.min(pinned)));
        }
        found.retain(|a| limit.is_none_or(|limit| limit.reaches(a.ip())));
        if let Some(pin) = &mut pin
            && let Some(widest) = found.iter().map(|a| AddressSpace::of(a.ip())).min()
        {
            **pin = Some(widest);
            found.retain(|a| widest.reaches(a.ip()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Reach;
    use crate::AddressSpace::*;

    #[test]
    fn a_pinned_host_never_moves_closer() {
        let admit = |reach: &Reach, ips: &[&str]| {
            let mut found = ips
                .iter()
                .map(|ip| (ip.parse::<std::net::IpAddr>().unwrap(), 80).into())
                .collect();
            reach.admit(&mut found);
            found.iter().map(|a| a.ip().to_string()).collect::<Vec<_>>()
        };
        let host = Reach::pinned(None);
        // An intranet name works, and may move within its network and to the public web.
        assert_eq!(admit(&host, &["10.0.0.1"]), ["10.0.0.1"]);
        assert_eq!(admit(&host, &["10.0.0.2"]), ["10.0.0.2"]);
        assert!(admit(&host, &["127.0.0.1"]).is_empty());
        assert_eq!(admit(&host, &["127.0.0.1", "1.1.1.1"]), ["1.1.1.1"]);
        // The same host for a WebSocket.
        let socket = host.clone();
        assert!(admit(&socket, &["10.0.0.1"]).is_empty());
        assert!(admit(&host, &["::1", "192.168.0.1"]).is_empty());
        assert_eq!(admit(&host, &["1.0.0.1"]), ["1.0.0.1"]);
        let local = Reach::pinned(Some(Loopback));
        assert_eq!(admit(&local, &["127.0.0.1"]), ["127.0.0.1"]);
        assert_eq!(
            admit(&local.elsewhere(Public), &["127.0.0.1", "1.1.1.1"]),
            ["1.1.1.1"]
        );
        assert!(admit(&Reach::pinned(Some(Public)), &["10.0.0.1"]).is_empty());
        // Without a pin every request stands alone.
        let any = Reach::default();
        assert_eq!(admit(&any, &["1.1.1.1", "::1"]).len(), 2);
        assert_eq!(admit(&any, &["::1"]).len(), 1);
    }
}
