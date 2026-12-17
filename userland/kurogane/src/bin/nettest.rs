#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicUsize, Ordering};
use kurogane::env::Args;
use kurogane::io::{self, Fd};
use kurogane::net::{self, Sockaddr, SockaddrIn};
use kurogane::process;
use kurogane::signal::{self, SigAction};

global_asm!(
    ".globl _start",
    "_start:",
    "mov [{init_rsp}], rsp",
    "call {rust_main}",
    init_rsp = sym INIT_RSP,
    rust_main = sym rust_main,
);

static INIT_RSP: AtomicUsize = AtomicUsize::new(0);

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    process::exit(101)
}

fn out(b: &[u8]) {
    let _ = io::write(io::STDOUT, b);
}

fn ck(c: bool) {
    if !c {
        out(b"KURO_NET_FAIL\n");
        process::exit(1)
    }
}

fn sa_bytes(sa: &SockaddrIn) -> (*const Sockaddr, u32) {
    (sa as *const SockaddrIn as *const Sockaddr, Sockaddr::IN_LEN)
}

fn pipe_u16() -> (Fd, Fd) {
    io::pipe().unwrap()
}

fn put_port(w: Fd, port: u16) {
    io::write(w, &port.to_ne_bytes()).unwrap();
}

fn get_port(r: Fd) -> u16 {
    let mut b = [0u8; 2];
    let mut got = 0;
    while got < 2 {
        let n = io::read(r, &mut b[got..]).unwrap();
        if n == 0 {
            out(b"KURO_NET_FAIL\n");
            process::exit(1)
        }
        got += n;
    }
    u16::from_ne_bytes(b)
}

fn bound_port4(s: Fd) -> u16 {
    let mut la = Sockaddr::zero();
    let mut ll: u32 = Sockaddr::IN_LEN;
    net::getsockname(s, &mut la, &mut ll).unwrap();
    ck(la.family == net::AF_INET);
    ck(u16::from_be_bytes([la.data[0], la.data[1]]) != 0);
    u16::from_ne_bytes([la.data[0], la.data[1]])
}

fn reap(p: u32) {
    loop {
        match process::wait4(p as i32, 0) {
            Ok((_, st)) => {
                ck(st == 0);
                return;
            }
            Err(e) if e.0 == 4 => continue,
            Err(_) => ck(false),
        }
    }
}

fn tcp_loopback() {
    let (pr, pw) = pipe_u16();
    match unsafe { process::fork() } {
        Ok(0) => {
            let _ = io::close(pr);
            let s = net::socket(net::AF_INET as u32, net::SOCK_STREAM, 0).unwrap();
            let sa = SockaddrIn::new(0, 0);
            let (p, l) = sa_bytes(&sa);
            net::bind(s, p, l).unwrap();
            net::listen(s, 8).unwrap();
            let port = bound_port4(s);
            put_port(pw, port);
            let _ = io::close(pw);
            let c = net::accept(s, core::ptr::null_mut(), core::ptr::null_mut()).unwrap();
            let mut buf = [0u8; 32];
            let n = net::recv(c, &mut buf, 0).unwrap();
            ck(&buf[..n] == b"ping-kuro");
            ck(net::send(c, b"pong-kuro", 0).unwrap() == 9);
            let _ = io::close(c);
            let _ = io::close(s);
            process::exit(0)
        }
        Ok(p) => {
            let _ = io::close(pw);
            let s = net::socket(net::AF_INET as u32, net::SOCK_STREAM, 0).unwrap();
            let sa = SockaddrIn::new(get_port(pr), 0);
            let (p2, l2) = sa_bytes(&sa);
            net::connect(s, p2, l2).unwrap();
            ck(net::send(s, b"ping-kuro", 0).unwrap() == 9);
            let mut buf = [0u8; 32];
            let n = net::recv(s, &mut buf, 0).unwrap();
            ck(&buf[..n] == b"pong-kuro");
            let _ = io::close(s);
            let _ = io::close(pr);
            reap(p);
        }
        Err(_) => ck(false),
    }
}

fn udp_loopback() {
    let (pr, pw) = pipe_u16();
    match unsafe { process::fork() } {
        Ok(0) => {
            let _ = io::close(pr);
            let s = net::socket(net::AF_INET as u32, net::SOCK_DGRAM, 0).unwrap();
            let sa = SockaddrIn::new(0, 0);
            let (p, l) = sa_bytes(&sa);
            net::bind(s, p, l).unwrap();
            let port = bound_port4(s);
            put_port(pw, port);
            let _ = io::close(pw);
            let mut buf = [0u8; 32];
            let mut from = Sockaddr::zero();
            let mut fromlen: u32 = Sockaddr::IN_LEN;
            let n = net::recvfrom(s, &mut buf, 0, &mut from, &mut fromlen).unwrap();
            ck(&buf[..n] == b"udp-ping");
            ck(from.family == net::AF_INET);
            ck(net::sendto(s, b"udp-pong", 0, &from, fromlen).unwrap() == 8);
            let _ = io::close(s);
            process::exit(0)
        }
        Ok(p) => {
            let _ = io::close(pw);
            let s = net::socket(net::AF_INET as u32, net::SOCK_DGRAM, 0).unwrap();
            let sa = SockaddrIn::new(get_port(pr), 0);
            let (p2, l2) = sa_bytes(&sa);
            ck(net::sendto(s, b"udp-ping", 0, p2, l2).unwrap() == 8);
            let mut buf = [0u8; 32];
            let mut from = Sockaddr::zero();
            let mut fromlen: u32 = Sockaddr::IN_LEN;
            let n = net::recvfrom(s, &mut buf, 0, &mut from, &mut fromlen).unwrap();
            ck(&buf[..n] == b"udp-pong");
            ck(from.family == net::AF_INET);
            let _ = io::close(s);
            let _ = io::close(pr);
            reap(p);
        }
        Err(_) => ck(false),
    }
}

fn unix_pair() {
    let mut fds = [0i32; 2];
    net::socketpair(net::AF_UNIX as u32, net::SOCK_STREAM, 0, &mut fds).unwrap();
    let a = Fd(fds[0]);
    let b = Fd(fds[1]);
    ck(net::send(a, b"unix-hello", 0).unwrap() == 10);
    let mut buf = [0u8; 32];
    let n = net::recv(b, &mut buf, 0).unwrap();
    ck(&buf[..n] == b"unix-hello");
    net::shutdown(a, net::SHUT_WR).ok();
    ck(net::send(a, b"nope", 0).is_err());
    let _ = io::close(a);
    let _ = io::close(b);
}

fn inet_parse() {
    let a = net::inet_pton4(b"192.168.7.9").unwrap();
    ck(a == net::ipv4(192, 168, 7, 9));
    let mut b = [0u8; 16];
    let n = net::inet_ntop4(a, &mut b).unwrap();
    ck(&b[..n] == b"192.168.7.9");
    ck(net::inet_pton4(b"999.1.1.1").is_none());
    ck(net::inet_pton4(b"1.2.3").is_none());
    ck(net::inet_pton4(b"1.2.3.x").is_none());
    let s = net::socket(net::AF_INET as u32, net::SOCK_STREAM, 0).unwrap();
    let v: i32 = 1;
    net::setsockopt(
        s,
        net::SOL_SOCKET,
        net::SO_REUSEADDR,
        &v as *const i32 as *const u8,
        4,
    )
    .unwrap();
    let mut out = [0u8; 4];
    let mut ol: u32 = 4;
    net::getsockopt(s, net::SOL_SOCKET, net::SO_TYPE, out.as_mut_ptr(), &mut ol).unwrap();
    ck(ol == 4);
    let ty = i32::from_ne_bytes([out[0], out[1], out[2], out[3]]);
    ck(ty == net::SOCK_STREAM as i32);
    let _ = io::close(s);
}

fn mc_miss(s: Fd, why: &[u8]) {
    out(b"KURO_NET_MC_MISS(");
    out(why);
    out(b")\n");
    let _ = io::close(s);
}

fn mcast_loopback() {
    let grp = net::ipv4(224, 0, 0, 251);
    let s = net::socket(net::AF_INET as u32, net::SOCK_DGRAM, 0).unwrap();
    let mreq = net::IpMreq {
        mr_multiaddr: grp.to_be(),
        mr_interface: 0,
    };
    if net::setsockopt(
        s,
        net::IPPROTO_IP as i32,
        net::IP_ADD_MEMBERSHIP,
        &mreq as *const net::IpMreq as *const u8,
        8,
    )
    .is_err()
    {
        mc_miss(s, b"join");
        return;
    }
    let sa = SockaddrIn::new(0, 0);
    let (p, l) = sa_bytes(&sa);
    if net::bind(s, p, l).is_err() {
        mc_miss(s, b"bind");
        return;
    }
    let port = bound_port4(s);
    let dst = SockaddrIn::new(port, grp.to_be());
    let (dp, dl) = sa_bytes(&dst);
    if net::sendto(s, b"mc-ping", 0, dp, dl).is_err() {
        mc_miss(s, b"snd");
        return;
    }
    let mut pfd = [net::PollFd {
        fd: s.0,
        events: net::POLLIN,
        revents: 0,
    }];
    match net::poll(&mut pfd, 2000) {
        Ok(n) if n > 0 => {
            let mut buf = [0u8; 64];
            let mut from = Sockaddr::zero();
            let mut fl: u32 = Sockaddr::IN_LEN;
            match net::recvfrom(s, &mut buf, 0, &mut from, &mut fl) {
                Ok(k) if &buf[..k] == b"mc-ping" => out(b"KURO_NET_MC_OK\n"),
                _ => mc_miss(s, b"recv"),
            }
        }
        _ => {
            let mut buf2 = [0u8; 64];
            let mut from2 = Sockaddr::zero();
            let mut fl2: u32 = Sockaddr::IN_LEN;
            match net::recvfrom(s, &mut buf2, net::MSG_DONTWAIT, &mut from2, &mut fl2) {
                Ok(_) => out(b"KURO_NET_MC_MISS(pollbug: recv got data)\n"),
                Err(e) if e.0 == 11 => mc_miss(s, b"tmo"),
                Err(_) => mc_miss(s, b"tmo-err"),
            }
        }
    }
    let _ = io::close(s);
}

fn dns_test(ns: u32, port: u16) {
    match kurogane::dns::query4(b"kuro-net-test.example", ns, port) {
        Some(ip) => ck(ip == net::ipv4(1, 2, 3, 4)),
        None => ck(false),
    }
}

fn rust_main() -> ! {
    let ign = SigAction::ign();
    unsafe { signal::sigaction(signal::SIGPIPE, &ign, None) }.ok();
    let args = unsafe { Args::from_sp(INIT_RSP.load(Ordering::Relaxed)) };
    let mut dns_ns: Option<(u32, u16)> = None;
    let mut auto_name = [0u8; 64];
    let mut auto_len = 0usize;
    let argc = args.argc();
    let mut i = 1;
    while i < argc {
        if let Some(a) = unsafe { args.arg(i) } {
            if a == b"dnsauto" {
                if let Some(v) = unsafe { args.arg(i + 1) } {
                    let l = v.len().min(64);
                    auto_name[..l].copy_from_slice(&v[..l]);
                    auto_len = l;
                }
                i += 1;
            } else if a == b"dns" {
                if let Some(v) = unsafe { args.arg(i + 1) } {
                    let colon = v.iter().position(|&c| c == b':');
                    let (host, port) = match colon {
                        Some(p) => (&v[..p], {
                            let mut pv: u16 = 0;
                            for &c in &v[p + 1..] {
                                if !c.is_ascii_digit() {
                                    break;
                                }
                                pv = pv.saturating_mul(10).saturating_add((c - b'0') as u16);
                            }
                            pv
                        }),
                        None => (&v[..], 53),
                    };
                    if let Some(ip) = net::inet_pton4(host) {
                        dns_ns = Some((ip, if port == 0 { 53 } else { port }));
                    }
                }
                i += 1;
            }
        }
        i += 1;
    }
    if let Some((ns, port)) = dns_ns {
        dns_test(ns, port);
        out(b"KURO_NET_OK\n");
        process::exit(0)
    }
    if auto_len > 0 {
        match kurogane::dns::resolve4(&auto_name[..auto_len]) {
            Some(_) => out(b"KURO_DNSAUTO_OK\n"),
            None => ck(false),
        }
        process::exit(0)
    }
    let basic = unsafe { args.has(b"basic") };
    if !basic {
        tcp_loopback();
        udp_loopback();
    }
    mcast_loopback();
    unix_pair();
    inet_parse();
    out(b"KURO_NET_OK\n");
    process::exit(0)
}
