//! Address spaces (Private Network Access): what a page may reach besides its own origin.
//!
//! A page on the public web must not use the browser to read a router or a service on this
//! machine. The check belongs where the connection is made, on the resolved address: a public
//! name can point at `127.0.0.1`.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::{Host, Url};

/// Where an address is. A page reaches its own space and the wider ones, never a narrower one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AddressSpace {
    /// Globally routable.
    Public,
    /// Everything else that is not this machine: private, link-local, shared and reserved ranges.
    Private,
    /// This machine.
    Loopback,
}

impl AddressSpace {
    pub fn of(ip: IpAddr) -> AddressSpace {
        match ip {
            IpAddr::V4(ip) => v4(ip),
            IpAddr::V6(ip) => v6(ip),
        }
    }

    /// The space of a page by its URL alone. A name other than `localhost` counts as public even
    /// if it resolves to a private address: whoever owns the name chooses the address.
    pub fn of_page(url: &Url) -> AddressSpace {
        match url.host() {
            Some(Host::Ipv4(ip)) => v4(ip),
            Some(Host::Ipv6(ip)) => v6(ip),
            Some(Host::Domain(name)) => {
                let name = name.strip_suffix('.').unwrap_or(name);
                if name == "localhost" || name.ends_with(".localhost") {
                    AddressSpace::Loopback
                } else {
                    AddressSpace::Public
                }
            }
            None => AddressSpace::Public,
        }
    }

    /// Whether a page here may connect to `ip`.
    pub fn reaches(self, ip: IpAddr) -> bool {
        AddressSpace::of(ip) <= self
    }
}

fn v4(ip: Ipv4Addr) -> AddressSpace {
    let [a, b, c, _] = ip.octets();
    // 0.0.0.0 connects to this machine on Linux.
    if a == 127 || a == 0 {
        return AddressSpace::Loopback;
    }
    let reserved = ip.is_private()
        || ip.is_link_local()
        || ip.is_documentation()
        || (a == 100 && b & 0xc0 == 64) // shared (carrier NAT)
        || (a, b, c) == (192, 0, 0)
        || (a, b, c) == (192, 88, 99)
        || (a == 198 && b & 0xfe == 18) // benchmarking
        || a >= 224; // multicast, reserved, broadcast
    if reserved {
        AddressSpace::Private
    } else {
        AddressSpace::Public
    }
}

fn v6(ip: Ipv6Addr) -> AddressSpace {
    if ip.is_loopback() || ip.is_unspecified() {
        return AddressSpace::Loopback;
    }
    let s = ip.segments();
    let tail = |i: usize| {
        let ([a, b], [c, d]) = (s[i].to_be_bytes(), s[i + 1].to_be_bytes());
        v4(Ipv4Addr::new(a, b, c, d))
    };
    match s {
        // An IPv4 address in another form: mapped, compatible, NAT64 and 6to4.
        [0, 0, 0, 0, 0, 0xffff | 0, ..] | [0x64, 0xff9b, 0, 0, 0, 0, ..] => tail(6),
        [0x2002, ..] => tail(1),
        // Teredo, ORCHID and the rest of the special 2001::/23, and documentation.
        [0x2001, second, ..] if second < 0x200 || second == 0xdb8 => AddressSpace::Private,
        [0x3fff, second, ..] if second < 0x1000 => AddressSpace::Private,
        // Only 2000::/3 is global unicast.
        [first, ..] if first & 0xe000 == 0x2000 => AddressSpace::Public,
        _ => AddressSpace::Private,
    }
}

#[cfg(test)]
mod tests {
    use super::AddressSpace::{self, *};

    #[test]
    fn addresses_are_public_only_when_globally_routable() {
        for (ip, space) in [
            ("1.1.1.1", Public),
            ("172.15.0.1", Public),
            ("100.128.0.1", Public),
            ("10.0.0.1", Private),
            ("172.31.0.1", Private),
            ("192.168.1.1", Private),
            ("169.254.169.254", Private),
            ("100.64.0.1", Private),
            ("198.19.0.1", Private),
            ("224.0.0.1", Private),
            ("255.255.255.255", Private),
            ("127.8.8.8", Loopback),
            ("0.0.0.0", Loopback),
            ("2606:4700::1111", Public),
            ("::1", Loopback),
            ("::", Loopback),
            ("::ffff:127.0.0.1", Loopback),
            ("::ffff:10.0.0.1", Private),
            ("::ffff:1.1.1.1", Public),
            ("::127.0.0.1", Loopback),
            ("64:ff9b::a00:1", Private),
            ("64:ff9b:1::1", Private),
            ("2002:7f00:1::", Loopback),
            ("2002:c0a8:101::1", Private),
            ("2001::1", Private),
            ("2001:db8::1", Private),
            ("2001:4860:4860::8888", Public),
            ("fd00::1", Private),
            ("fe80::1", Private),
            ("ff02::1", Private),
        ] {
            assert_eq!(AddressSpace::of(ip.parse().unwrap()), space, "{ip}");
        }
    }

    #[test]
    fn a_page_reaches_its_own_space_and_wider_ones() {
        for (page, public, private, loopback) in [
            ("https://a.example/", true, false, false),
            ("http://intranet/", true, false, false),
            ("http://192.168.1.1/", true, true, false),
            ("http://127.0.0.1/", true, true, true),
            ("http://a.localhost/", true, true, true),
            ("http://localhost./", true, true, true),
            ("http://localhost.example/", true, false, false),
        ] {
            let space = AddressSpace::of_page(&page.parse().unwrap());
            for (ip, want) in [
                ("1.1.1.1", public),
                ("10.0.0.1", private),
                ("::1", loopback),
            ] {
                assert_eq!(space.reaches(ip.parse().unwrap()), want, "{page} {ip}");
            }
        }
    }
}
