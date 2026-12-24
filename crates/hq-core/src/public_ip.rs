//! Which addresses belong to the open internet. Every fetch of an address somebody else chose asks
//! here, so one list decides what counts as the owner's own network.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// True for every address that is not globally routable unicast: loopback,
/// RFC 1918, CGNAT, link-local (incl. cloud metadata), multicast, unique-local,
/// documentation and other reserved blocks, plus IPv6 forms that embed an
/// IPv4 address (mapped, compatible, NAT64, 6to4).
pub fn is_non_public_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_non_public_v4(v4),
        IpAddr::V6(v6) => is_non_public_v6(v6),
    }
}

fn is_non_public_v4(v4: &Ipv4Addr) -> bool {
    let [a, b, c, _] = v4.octets();
    v4.is_unspecified()
        || a == 0 // 0.0.0.0/8 "this network"
        || v4.is_private()
        || v4.is_loopback()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_multicast()
        || (a == 100 && (64..=127).contains(&b)) // CGNAT 100.64.0.0/10
        || (a == 192 && b == 0 && c == 0) // IETF protocol assignments
        || (a == 192 && b == 0 && c == 2) // TEST-NET-1
        || (a == 192 && b == 88 && c == 99) // 6to4 relay anycast
        || (a == 198 && (b == 18 || b == 19)) // benchmarking
        || (a == 198 && b == 51 && c == 100) // TEST-NET-2
        || (a == 203 && b == 0 && c == 113) // TEST-NET-3
        || a >= 240 // reserved 240.0.0.0/4
}

fn is_non_public_v6(v6: &Ipv6Addr) -> bool {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return is_non_public_v4(&v4);
    }
    let seg = v6.segments();
    let first = seg[0];
    let octets = v6.octets();
    let embedded = |range: std::ops::Range<usize>| {
        let o = &octets[range];
        is_non_public_v4(&Ipv4Addr::new(o[0], o[1], o[2], o[3]))
    };
    v6.is_unspecified()
        || v6.is_loopback()
        || v6.is_multicast() // ff00::/8
        || (first & 0xfe00) == 0xfc00 // unique local, fc00::/7
        || (first & 0xffc0) == 0xfe80 // link local, fe80::/10
        || (first & 0xffc0) == 0xfec0 // deprecated site local, fec0::/10
        || (seg[..6].iter().all(|s| *s == 0) && embedded(12..16)) // ::a.b.c.d, deprecated IPv4-compatible
        || (first == 0x64 && seg[1] == 0xff9b && seg[2..6].iter().all(|s| *s == 0) && embedded(12..16)) // NAT64
        || (first == 0x64 && seg[1] == 0xff9b && seg[2] == 1) // 64:ff9b:1::/48 local-use NAT64
        || (first == 0x100 && seg[1..4].iter().all(|s| *s == 0)) // discard 100::/64
        || (first & 0xfffe) == 0x2000 && seg[1] < 0x200 // 2001::/23 protocol assignments, Teredo
        || (first == 0x2001 && seg[1] == 0x0db8) // documentation
        || (seg[..4].iter().all(|s| *s == 0) && seg[4] == 0xffff && seg[5] == 0 && embedded(12..16)) // ::ffff:0:a.b.c.d, SIIT
        || (first == 0x3fff && seg[1] < 0x1000) // 3fff::/20 documentation
        || first == 0x5f00 // 5f00::/16 SRv6 SIDs
        || (first == 0x2002 && embedded(2..6)) // 6to4
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn non_public_v4_ranges_are_blocked() {
        for s in [
            "0.0.0.0",
            "0.1.2.3",
            "10.0.0.1",
            "10.255.255.255",
            "100.64.0.1",
            "100.127.255.254",
            "127.0.0.1",
            "127.255.255.254",
            "169.254.169.254",
            "169.254.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.8",
            "192.0.2.1",
            "192.168.1.1",
            "192.88.99.1",
            "198.18.0.1",
            "198.19.255.255",
            "198.51.100.1",
            "203.0.113.9",
            "224.0.0.1",
            "239.255.255.250",
            "240.0.0.1",
            "255.255.255.255",
        ] {
            assert!(is_non_public_ip(&ip(s)), "{s} must be blocked");
        }
    }

    #[test]
    fn public_v4_neighbours_are_allowed() {
        for s in [
            "8.8.8.8",
            "1.1.1.1",
            "100.63.255.255",
            "100.128.0.1",
            "172.15.255.255",
            "172.32.0.1",
            "169.253.1.1",
            "192.0.1.1",
            "192.169.0.1",
            "198.17.0.1",
            "198.20.0.1",
            "223.255.255.255",
        ] {
            assert!(!is_non_public_ip(&ip(s)), "{s} must be allowed");
        }
    }

    #[test]
    fn non_public_v6_ranges_are_blocked() {
        for s in [
            "::",
            "::1",
            "fc00::1",
            "fd12::1",
            "fe80::1",
            "febf::1",
            "fec0::1",
            "ff02::1",
            "ff0e::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:7f00:1",
            "::127.0.0.1",
            "::10.0.0.1",
            "64:ff9b::7f00:1",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b:1::1",
            "100::1",
            "2001::1",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
            "2001:db8::1",
            "2002:7f00:1::",
            "2002:a9fe:a9fe::1",
            "2002:c0a8:101::",
            "::ffff:0:7f00:1",
            "::ffff:0:a9fe:a9fe",
            "3fff::1",
            "3fff:fff::1",
            "5f00::1",
        ] {
            assert!(is_non_public_ip(&ip(s)), "{s} must be blocked");
        }
    }

    #[test]
    fn public_v6_is_allowed() {
        for s in [
            "2606:4700::1111",
            "2001:4860:4860::8888",
            "2a00:1450:4001::200e",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
            "2002:808:808::1",
            "2400:cb00::1",
        ] {
            assert!(!is_non_public_ip(&ip(s)), "{s} must be allowed");
        }
    }
}
