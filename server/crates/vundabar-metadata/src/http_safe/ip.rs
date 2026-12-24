//! Public-IP policy used by the SSRF-safe HTTP client.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Whether an IP is a globally routable public address. Blocks loopback,
/// RFC1918 private, CGNAT, link-local, metadata, documentation, multicast,
/// unspecified, broadcast, IPv4-mapped IPv6 and other special-use ranges.
#[must_use]
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let blocked = o[0] == 0 // "this network" / unspecified
        || o[0] == 10 // RFC1918
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // CGNAT 100.64/10
        || o[0] == 127 // loopback
        || (o[0] == 169 && o[1] == 254) // link-local + cloud metadata 169.254.169.254
        || (o[0] == 172 && (o[1] & 0xf0) == 16) // RFC1918 172.16/12
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF protocol assignments 192.0.0.0/24
        || (o[0] == 192 && o[1] == 0 && o[2] == 2) // documentation 192.0.2.0/24
        || (o[0] == 192 && o[1] == 168) // RFC1918
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // benchmarking 198.18/15
        || (o[0] == 198 && o[1] == 51 && o[2] == 100) // documentation 198.51.100.0/24
        || (o[0] == 203 && o[1] == 0 && o[2] == 113) // documentation 203.0.113.0/24
        || o[0] >= 224; // multicast 224/4 + reserved 240/4 (incl. broadcast)
    !blocked
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let seg = ip.segments();
    // Unspecified :: and loopback ::1.
    if ip.is_unspecified() || ip.is_loopback() {
        return false;
    }
    // Unique local fc00::/7.
    if (seg[0] & 0xfe00) == 0xfc00 {
        return false;
    }
    // Link-local fe80::/10.
    if (seg[0] & 0xffc0) == 0xfe80 {
        return false;
    }
    // Multicast ff00::/8.
    if (seg[0] & 0xff00) == 0xff00 {
        return false;
    }
    // Documentation 2001:db8::/32.
    if seg[0] == 0x2001 && seg[1] == 0x0db8 {
        return false;
    }
    // Teredo 2001::/32 and 6to4 2002::/16 tunnel encodings.
    if (seg[0] == 0x2001 && seg[1] == 0x0000) || seg[0] == 0x2002 {
        return false;
    }
    // NAT64 64:ff9b::/96.
    if seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6] == [0, 0, 0, 0] {
        return false;
    }
    // IPv4-mapped ::ffff:a.b.c.d and IPv4-compatible ::a.b.c.d.
    if seg[0..5] == [0, 0, 0, 0, 0] && (seg[5] == 0xffff || seg[5] == 0x0000) {
        let v4 = Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        );
        return is_public_v4(v4);
    }
    true
}
