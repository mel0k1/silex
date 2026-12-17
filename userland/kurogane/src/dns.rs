// DNS A-record resolver over UDP:53.
// Nameservers come from /proc/net/pnp (guest, populated by DHCP) or
// /etc/resolv.conf (host runs).
use crate::io::{self};
use crate::net::{self, PollFd, Sockaddr, SockaddrIn};

const DNS_PORT: u16 = 53;
const QUERY_TIMEOUT_MS: i32 = 2000;

fn trim(s: &[u8]) -> &[u8] {
    let mut a = 0;
    let mut b = s.len();
    while a < b && (s[a] == b' ' || s[a] == b'\t' || s[a] == b'\r') {
        a += 1;
    }
    while b > a && (s[b - 1] == b' ' || s[b - 1] == b'\t' || s[b - 1] == b'\r') {
        b -= 1;
    }
    &s[a..b]
}

fn scan_nameservers(buf: &[u8], out: &mut [u32]) -> usize {
    let mut i = 0;
    while i < buf.len() {
        let e = match buf[i..].iter().position(|&c| c == b'\n') {
            Some(p) => i + p,
            None => buf.len(),
        };
        let line = &buf[i..e];
        i = if e < buf.len() { e + 1 } else { buf.len() };
        if !line.starts_with(b"nameserver ") && !line.starts_with(b"nameserver\t") {
            continue;
        }
        let v = trim(&line[10..]);
        if v.is_empty() {
            continue;
        }
        if let Some(ip) = net::inet_pton4(v) {
            if out.iter().position(|&x| x == ip).is_none() {
                if let Some(slot) = out.iter_mut().find(|x| **x == 0) {
                    *slot = ip;
                }
            }
        }
    }
    out.iter().position(|&x| x == 0).unwrap_or(out.len())
}

fn read_nameservers(path: &[u8], out: &mut [u32]) -> usize {
    let fd = match io::open(path, io::O_RDONLY, 0) {
        Ok(f) => f,
        Err(_) => return 0,
    };
    let mut buf = [0u8; 2048];
    let mut tot = 0;
    loop {
        if tot >= buf.len() {
            break;
        }
        match io::read(fd, &mut buf[tot..]) {
            Ok(0) => break,
            Ok(n) => tot += n,
            Err(e) if e.0 == 4 => continue,
            Err(_) => break,
        }
    }
    let _ = io::close(fd);
    scan_nameservers(&buf[..tot], out)
}

/// Up to `out.len()` nameserver addresses (host-order, `net::ipv4` form):
/// /etc/resolv.conf first (host resolver or the local dnscache), then
/// /proc/net/pnp as fallback.
pub fn nameserver4(out: &mut [u32]) -> usize {
    let n = read_nameservers(b"/etc/resolv.conf\0", out);
    if n < out.len() {
        read_nameservers(b"/proc/net/pnp\0", &mut out[n..]) + n
    } else {
        n
    }
}

/// Nameservers from /proc/net/pnp only (DHCP-supplied upstreams).
pub fn pnp_nameserver4(out: &mut [u32]) -> usize {
    read_nameservers(b"/proc/net/pnp\0", out)
}

fn rdtsc16() -> u16 {
    let lo: u32;
    unsafe {
        core::arch::asm!("rdtsc", out("eax") lo, out("edx") _, options(nomem, nostack));
    }
    lo as u16
}

fn build_query(name: &[u8], id: u16, buf: &mut [u8; 512]) -> Option<usize> {
    if name.is_empty() || name.len() > 253 {
        return None;
    }
    buf[0..2].copy_from_slice(&id.to_be_bytes());
    buf[2] = 0x01;
    buf[3] = 0x00;
    buf[4] = 0;
    buf[5] = 1;
    buf[6..12].fill(0);
    let mut n = 12usize;
    let mut start = 0usize;
    for i in 0..=name.len() {
        if i == name.len() || name[i] == b'.' {
            let lbl = &name[start..i];
            start = i + 1;
            if lbl.is_empty() {
                continue;
            }
            if lbl.len() > 63 || n + 1 + lbl.len() + 4 > buf.len() {
                return None;
            }
            buf[n] = lbl.len() as u8;
            n += 1;
            buf[n..n + lbl.len()].copy_from_slice(lbl);
            n += lbl.len();
        }
    }
    if n + 5 > buf.len() {
        return None;
    }
    buf[n] = 0;
    n += 1;
    buf[n..n + 2].copy_from_slice(&1u16.to_be_bytes());
    buf[n + 2..n + 4].copy_from_slice(&1u16.to_be_bytes());
    Some(n + 4)
}

fn skip_name(buf: &[u8], mut i: usize) -> Option<usize> {
    let mut hops = 0;
    loop {
        if i >= buf.len() || hops > 32 {
            return None;
        }
        let b = buf[i];
        if b & 0xC0 == 0xC0 {
            return Some(i + 2);
        }
        if b == 0 {
            return Some(i + 1);
        }
        i += 1 + b as usize;
        hops += 1;
    }
}

/// First A record: (address in `net::ipv4` form, TTL in seconds).
pub fn parse_a(buf: &[u8; 512], qlen: usize) -> Option<(u32, u32)> {
    if qlen < 12 || buf[3] & 0x0F != 0 {
        return None;
    }
    let ancount = u16::from_be_bytes([buf[6], buf[7]]) as usize;
    let mut i = qlen;
    for _ in 0..ancount {
        i = skip_name(buf, i)?;
        if i + 10 > buf.len() {
            return None;
        }
        let ty = u16::from_be_bytes([buf[i], buf[i + 1]]);
        let ttl = u32::from_be_bytes([buf[i + 4], buf[i + 5], buf[i + 6], buf[i + 7]]);
        let rdlen = u16::from_be_bytes([buf[i + 8], buf[i + 9]]) as usize;
        let rdata = i + 10;
        if ty == 1 && rdlen == 4 && rdata + 4 <= buf.len() {
            let ip = net::ipv4(buf[rdata], buf[rdata + 1], buf[rdata + 2], buf[rdata + 3]);
            return Some((ip, ttl));
        }
        i = rdata + rdlen;
    }
    None
}

/// A-record lookup against one nameserver (host-order `net::ipv4` form),
/// also returning the record TTL.
pub fn query4_ttl(name: &[u8], ns: u32, port: u16) -> Option<(u32, u32)> {
    let s = net::socket(net::AF_INET as u32, net::SOCK_DGRAM, 0).ok()?;
    let r = query4_on(s, name, ns, port);
    let _ = io::close(s);
    r
}

/// A-record lookup against one nameserver (host-order `net::ipv4` form).
pub fn query4(name: &[u8], ns: u32, port: u16) -> Option<u32> {
    query4_ttl(name, ns, port).map(|(ip, _)| ip)
}

fn query4_on(s: crate::io::Fd, name: &[u8], ns: u32, port: u16) -> Option<(u32, u32)> {
    let sa = SockaddrIn::new(0, 0);
    let p = &sa as *const SockaddrIn as *const Sockaddr;
    net::bind(s, p, Sockaddr::IN_LEN).ok()?;
    let mut q = [0u8; 512];
    let qlen = build_query(name, rdtsc16(), &mut q)?;
    let dst = SockaddrIn::new(net::htons(port), ns.to_be());
    let dp = &dst as *const SockaddrIn as *const Sockaddr;
    net::sendto(s, &q[..qlen], 0, dp, Sockaddr::IN_LEN).ok()?;
    let mut pfd = [PollFd {
        fd: s.0,
        events: net::POLLIN,
        revents: 0,
    }];
    let r = net::poll(&mut pfd, QUERY_TIMEOUT_MS).ok()?;
    if r == 0 {
        return None;
    }
    let mut buf = [0u8; 512];
    let mut from = Sockaddr::zero();
    let mut fromlen: u32 = Sockaddr::IN_LEN;
    let n = net::recvfrom(s, &mut buf, 0, &mut from, &mut fromlen).ok()?;
    if n > 512 {
        return None;
    }
    parse_a(&buf, qlen)
}

/// Resolve `name` to an IPv4 address: dotted quad first, then DNS
/// via /proc/net/pnp or /etc/resolv.conf nameservers.
pub fn resolve4(name: &[u8]) -> Option<u32> {
    if let Some(a) = net::inet_pton4(name) {
        return Some(a);
    }
    let mut nss = [0u32; 4];
    let n = nameserver4(&mut nss);
    for &ns in &nss[..n] {
        if let Some(ip) = query4(name, ns, DNS_PORT) {
            return Some(ip);
        }
    }
    None
}
