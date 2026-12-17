// DNS cache served by init: binds 127.0.0.1:53, answers A queries from a
// fixed TTL-aware table, forwards misses to the DHCP upstreams from
// /proc/net/pnp (never to itself). Clients are kurogane::dns resolvers that
// read /etc/resolv.conf -> nameserver 127.0.0.1.
use kurogane::dns;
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

#[derive(Clone, Copy)]
struct Entry {
    used: bool,
    name_len: usize,
    name: [u8; MAX_NAME],
    ip: u32,
    expires: u64, // CLOCK_MONOTONIC seconds
}

impl Entry {
    const fn zeroed() -> Entry {
        Entry {
            used: false,
            name_len: 0,
            name: [0; MAX_NAME],
            ip: 0,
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

/// Answer packet for one A record: pointer to the echoed question at
/// offset 12, type A, class IN, remaining TTL, 4-byte address.
fn reply(buf: &mut [u8; BUF], id: u16, q: &[u8], ip: u32, ttl: u32) -> Option<usize> {
    if 12 + q.len() + 16 > BUF {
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
    buf[n..n + 2].copy_from_slice(&1u16.to_be_bytes());
    buf[n + 2..n + 4].copy_from_slice(&1u16.to_be_bytes());
    n += 4;
    buf[n..n + 4].copy_from_slice(&ttl.to_be_bytes());
    n += 4;
    buf[n..n + 2].copy_from_slice(&4u16.to_be_bytes());
    n += 2;
    buf[n..n + 4].copy_from_slice(&ip.to_be_bytes());
    Some(n + 4)
}

fn log(prefix: &[u8], name: &[u8]) {
    let _ = io::write(io::STDOUT, prefix);
    let _ = io::write(io::STDOUT, name);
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
            Some(v) if v.1 <= n && v.1 - 12 <= MAX_Q => v,
            _ => continue,
        };
        let mut q = [0u8; MAX_Q];
        let ql = qlen - 12;
        q[..ql].copy_from_slice(&buf[12..qlen]);
        let name = &name_buf[..name_len];
        let id = u16::from_be_bytes([buf[0], buf[1]]);
        let mut hit = false;
        let now = now_s();
        for e in table.iter_mut() {
            if e.used && e.name_len == name_len && e.name[..e.name_len] == *name {
                if now < e.expires {
                    if let Some(rn) = reply(&mut buf, id, &q[..ql], e.ip, (e.expires - now) as u32) {
                        let dp = &from as *const Sockaddr;
                        let _ = net::sendto(s, &buf[..rn], 0, dp, fl);
                        hit = true;
                    }
                } else {
                    e.used = false;
                }
                break;
            }
        }
        if hit {
            log(b"dnscache: hit ", name);
            continue;
        }
        log(b"dnscache: miss ", name);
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
            log(b"dnscache: no-upstream ", name);
            continue;
        }
        let mut found: Option<(u32, u32)> = None;
        for &up in &ups[..ups_len] {
            if let Some((ip, ttl)) = dns::query4_ttl(name, up, up_port) {
                found = Some((ip, ttl.max(30).min(86400)));
                break;
            }
        }
        let (ip, ttl) = match found {
            Some(v) => v,
            None => {
                log(b"dnscache: upstream-fail ", name);
                continue;
            }
        };
        let slot = &mut table[next];
        next = (next + 1) % CACHE_SLOTS;
        let mut nm = [0u8; MAX_NAME];
        nm[..name_len].copy_from_slice(name);
        *slot = Entry {
            used: true,
            name_len,
            name: nm,
            ip,
            expires: now_s() + ttl as u64,
        };
        if let Some(rn) = reply(&mut buf, id, &q[..ql], ip, ttl) {
            let dp = &from as *const Sockaddr;
            let _ = net::sendto(s, &buf[..rn], 0, dp, fl);
        }
    }
}
