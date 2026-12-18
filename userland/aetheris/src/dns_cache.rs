// DNS cache served by init: binds 127.0.0.1:53, answers A and AAAA queries
// from a fixed TTL-aware table, caches negative replies (NXDOMAIN/NODATA,
// RFC 2308 SOA-based TTL), forwards misses to the DHCP upstreams from
// /proc/net/pnp (never to itself). Clients are kurogane::dns resolvers that
// read /etc/resolv.conf -> nameserver 127.0.0.1.
use kurogane::dns::{self, Resp};
use kurogane::io::{self};
use kurogane::net::{self, Sockaddr, SockaddrIn};
use kurogane::process;
use kurogane::time::{self};

pub const PORT: u16 = 53;
pub const TEST_PORT: u16 = 15353;
const CACHE_SLOTS: usize = 16;
const MAX_NAME: usize = 64;
const MAX_Q: usize = MAX_NAME + 8;
const BUF: usize = 512;
const POS_TTL_MIN: u32 = 30;
const POS_TTL_MAX: u32 = 86400;
const NEG_TTL_MIN: u32 = 5;
const NEG_TTL_MAX: u32 = 900;

#[derive(Clone, Copy)]
struct Entry {
    used: bool,
    qtype: u16,
    name_len: usize,
    name: [u8; MAX_NAME],
    addr: [u8; 16],
    neg: bool,
    rcode: u8,
    expires: u64, // CLOCK_MONOTONIC seconds
}

impl Entry {
    const fn zeroed() -> Entry {
        Entry {
            used: false,
            qtype: 0,
            name_len: 0,
            name: [0; MAX_NAME],
            addr: [0; 16],
            neg: false,
            rcode: 0,
            expires: 0,
        }
    }
}

fn now_s() -> u64 {
    time::clock_gettime(1).map(|ts| ts.sec as u64).unwrap_or(0)
}

/// Question name from a query: plain labels only (clients never compress
/// the question). Returns (name, question end offset).
fn qname_of(buf: &[u8], out: &mut [u8; MAX_NAME]) -> Option<(usize, usize)> {
    let mut i = 12;
    let mut n = 0;
    loop {
        if i >= buf.len() {
            return None;
        }
        let l = buf[i] as usize;
        if l == 0 {
            return Some((n, i + 5));
        }
        if l & 0xC0 != 0 || l > 63 {
            return None;
        }
        i += 1;
        if i + l > buf.len() || n + l + 1 > out.len() {
            return None;
        }
        if n > 0 {
            out[n] = b'.';
            n += 1;
        }
        out[n..n + l].copy_from_slice(&buf[i..i + l]);
        n += l;
        i += l;
    }
}

/// Answer packet for one A or AAAA record: pointer to the echoed question at
/// offset 12, record type, class IN, remaining TTL, variable address.
fn reply_rr(
    buf: &mut [u8; BUF],
    id: u16,
    q: &[u8],
    qtype: u16,
    addr: &[u8],
    ttl: u32,
) -> Option<usize> {
    if 12 + q.len() + 12 + addr.len() > BUF {
        return None;
    }
    buf[0..2].copy_from_slice(&id.to_be_bytes());
    buf[2] = 0x84;
    buf[3] = 0x00;
    buf[4..6].copy_from_slice(&1u16.to_be_bytes());
    buf[6..8].copy_from_slice(&1u16.to_be_bytes());
    buf[8..12].fill(0);
    buf[12..12 + q.len()].copy_from_slice(q);
    let mut n = 12 + q.len();
    buf[n..n + 2].copy_from_slice(&0xC00Cu16.to_be_bytes());
    n += 2;
    buf[n..n + 2].copy_from_slice(&qtype.to_be_bytes());
    buf[n + 2..n + 4].copy_from_slice(&1u16.to_be_bytes());
    n += 4;
    buf[n..n + 4].copy_from_slice(&ttl.to_be_bytes());
    n += 4;
    buf[n..n + 2].copy_from_slice(&(addr.len() as u16).to_be_bytes());
    n += 2;
    buf[n..n + addr.len()].copy_from_slice(addr);
    Some(n + addr.len())
}

/// Reply with no answers: NODATA (rcode 0), NXDOMAIN (rcode 3), NOTIMP
/// (rcode 4) for question types the cache does not handle.
fn reply_rcode(buf: &mut [u8; BUF], id: u16, q: &[u8], rcode: u8) -> Option<usize> {
    if 12 + q.len() > BUF {
        return None;
    }
    buf[0..2].copy_from_slice(&id.to_be_bytes());
    buf[2] = 0x84;
    buf[3] = rcode & 0x0F;
    buf[4..6].copy_from_slice(&1u16.to_be_bytes());
    buf[6..12].fill(0);
    buf[12..12 + q.len()].copy_from_slice(q);
    Some(12 + q.len())
}

fn qtype_tag(qtype: u16) -> &'static [u8] {
    if qtype == dns::TYPE_A {
        b" a"
    } else {
        b" aaaa"
    }
}

fn log(prefix: &[u8], name: &[u8], tag: &[u8]) {
    let _ = io::write(io::STDOUT, prefix);
    let _ = io::write(io::STDOUT, name);
    let _ = io::write(io::STDOUT, tag);
    let _ = io::write(io::STDOUT, b"\n");
}

/// Upstream nameservers: /proc/net/pnp first, resolv.conf as a fallback,
/// minus the loopback address so the cache never forwards to itself.
fn upstreams(out: &mut [u32]) -> usize {
    let mut n = dns::pnp_nameserver4(out);
    let mut all = [0u32; 4];
    let m = dns::nameserver4(&mut all);
    for &a in &all[..m] {
        if a == net::loopback4() || out[..n].contains(&a) {
            continue;
        }
        if n < out.len() {
            out[n] = a;
            n += 1;
        }
    }
    n
}

/// Cache loop; never returns. `override_up` exists for host-side tests
/// (`aetheris dnscache-test`), where /proc/net/pnp does not exist.
pub fn run(port: u16, override_up: Option<(u32, u16)>) -> ! {
    let s = match net::socket(net::AF_INET as u32, net::SOCK_DGRAM, 0) {
        Ok(f) => f,
        Err(_) => process::exit(0),
    };
    let sa = SockaddrIn::new(net::htons(port), net::loopback4().to_be());
    let p = &sa as *const SockaddrIn as *const Sockaddr;
    if net::bind(s, p, Sockaddr::IN_LEN).is_err() {
        process::exit(0);
    }
    let mut table = [Entry::zeroed(); CACHE_SLOTS];
    let mut next = 0usize;
    let mut buf = [0u8; BUF];
    loop {
        let mut from = Sockaddr::zero();
        let mut fl: u32 = Sockaddr::IN_LEN;
        let n = match net::recvfrom(s, &mut buf, 0, &mut from, &mut fl) {
            Ok(n) if n >= 12 && n <= BUF => n,
            _ => continue,
        };
        let mut name_buf = [0u8; MAX_NAME];
        let (name_len, qlen) = match qname_of(&buf[..n], &mut name_buf) {
            Some(v) if v.0 > 0 && v.1 >= 16 && v.1 <= n && v.1 - 12 <= MAX_Q => v,
            _ => continue,
        };
        let qtype = u16::from_be_bytes([buf[qlen - 4], buf[qlen - 3]]);
        let mut q = [0u8; MAX_Q];
        let ql = qlen - 12;
        q[..ql].copy_from_slice(&buf[12..qlen]);
        let name = &name_buf[..name_len];
        let id = u16::from_be_bytes([buf[0], buf[1]]);
        let tag = qtype_tag(qtype);
        if qtype != dns::TYPE_A && qtype != dns::TYPE_AAAA {
            if let Some(rn) = reply_rcode(&mut buf, id, &q[..ql], 4) {
                let dp = &from as *const Sockaddr;
                let _ = net::sendto(s, &buf[..rn], 0, dp, fl);
            }
            continue;
        }
        let mut hit = false;
        let now = now_s();
        for e in table.iter_mut() {
            if e.used && e.qtype == qtype && e.name_len == name_len && e.name[..e.name_len] == *name
            {
                if now < e.expires {
                    let left = (e.expires - now) as u32;
                    let rn = if e.neg {
                        reply_rcode(&mut buf, id, &q[..ql], e.rcode)
                    } else if qtype == dns::TYPE_A {
                        reply_rr(&mut buf, id, &q[..ql], qtype, &e.addr[..4], left)
                    } else {
                        reply_rr(&mut buf, id, &q[..ql], qtype, &e.addr, left)
                    };
                    if let Some(rn) = rn {
                        let dp = &from as *const Sockaddr;
                        let _ = net::sendto(s, &buf[..rn], 0, dp, fl);
                        hit = true;
                        if e.neg {
                            log(b"dnscache: neg-hit ", name, tag);
                        }
                    }
                } else {
                    e.used = false;
                }
                break;
            }
        }
        if hit {
            log(b"dnscache: hit ", name, tag);
            continue;
        }
        log(b"dnscache: miss ", name, tag);
        let mut ups = [0u32; 4];
        let ups_len;
        let up_port;
        if let Some((u, pt)) = override_up {
            ups[0] = u;
            ups_len = 1;
            up_port = pt;
        } else {
            ups_len = upstreams(&mut ups);
            up_port = 53;
        }
        if ups_len == 0 {
            log(b"dnscache: no-upstream ", name, tag);
            continue;
        }
        let mut resp = Resp::NoResp;
        for &up in &ups[..ups_len] {
            resp = dns::query_rr(name, qtype, up, up_port);
            if matches!(resp, Resp::Pos(..) | Resp::Neg(..)) {
                break;
            }
        }
        match resp {
            Resp::Pos(addr, ttl) => {
                let ttl = ttl.clamp(POS_TTL_MIN, POS_TTL_MAX);
                let slot = &mut table[next];
                next = (next + 1) % CACHE_SLOTS;
                let mut nm = [0u8; MAX_NAME];
                nm[..name_len].copy_from_slice(name);
                *slot = Entry {
                    used: true,
                    qtype,
                    name_len,
                    name: nm,
                    addr,
                    neg: false,
                    rcode: 0,
                    expires: now_s() + ttl as u64,
                };
                let rn = if qtype == dns::TYPE_A {
                    reply_rr(&mut buf, id, &q[..ql], qtype, &addr[..4], ttl)
                } else {
                    reply_rr(&mut buf, id, &q[..ql], qtype, &addr, ttl)
                };
                if let Some(rn) = rn {
                    let dp = &from as *const Sockaddr;
                    let _ = net::sendto(s, &buf[..rn], 0, dp, fl);
                }
            }
            Resp::Neg(rcode, ttl) => {
                let ttl = ttl.clamp(NEG_TTL_MIN, NEG_TTL_MAX);
                let slot = &mut table[next];
                next = (next + 1) % CACHE_SLOTS;
                let mut nm = [0u8; MAX_NAME];
                nm[..name_len].copy_from_slice(name);
                *slot = Entry {
                    used: true,
                    qtype,
                    name_len,
                    name: nm,
                    addr: [0; 16],
                    neg: true,
                    rcode,
                    expires: now_s() + ttl as u64,
                };
                log(b"dnscache: neg ", name, tag);
                if let Some(rn) = reply_rcode(&mut buf, id, &q[..ql], rcode) {
                    let dp = &from as *const Sockaddr;
                    let _ = net::sendto(s, &buf[..rn], 0, dp, fl);
                }
            }
            Resp::NoResp => {
                log(b"dnscache: upstream-fail ", name, tag);
            }
        }
    }
}
