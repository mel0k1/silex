use crate::errno::Errno;
use crate::io::Fd;
use crate::sys::{self, nr};

pub const AF_UNIX: u16 = 1;
pub const AF_INET: u16 = 2;
pub const AF_INET6: u16 = 10;
pub const AF_NETLINK: u16 = 16;

pub const SOCK_STREAM: u32 = 1;
pub const SOCK_DGRAM: u32 = 2;
pub const SOCK_RAW: u32 = 3;
pub const SOCK_SEQPACKET: u32 = 5;
pub const SOCK_NONBLOCK: u32 = 0o4000;
pub const SOCK_CLOEXEC: u32 = 0o2000000;

pub const MSG_OOB: u32 = 1;
pub const MSG_PEEK: u32 = 2;
pub const MSG_DONTROUTE: u32 = 4;
pub const MSG_TRUNC: u32 = 0x20;
pub const MSG_DONTWAIT: u32 = 0x40;
pub const MSG_EOR: u32 = 0x80;
pub const MSG_WAITALL: u32 = 0x100;
pub const MSG_NOSIGNAL: u32 = 0x4000;

pub const SOL_SOCKET: i32 = 1;
pub const SO_REUSEADDR: i32 = 2;
pub const SO_TYPE: i32 = 3;
pub const SO_ERROR: i32 = 4;
pub const SO_BROADCAST: i32 = 6;
pub const SO_SNDBUF: i32 = 7;
pub const SO_RCVBUF: i32 = 8;
pub const SO_KEEPALIVE: i32 = 9;
pub const SO_LINGER: i32 = 13;
pub const SO_PASSCRED: i32 = 16;
pub const SO_PEERCRED: i32 = 17;
pub const SO_RCVTIMEO: i32 = 20;
pub const SO_SNDTIMEO: i32 = 21;
pub const SO_ACCEPTCONN: i32 = 30;
pub const SO_PROTOCOL: i32 = 38;
pub const SO_DOMAIN: i32 = 39;

pub const SHUT_RD: i32 = 0;
pub const SHUT_WR: i32 = 1;
pub const SHUT_RDWR: i32 = 2;

pub const IPPROTO_IP: u32 = 0;
pub const IPPROTO_TCP: u32 = 6;
pub const IPPROTO_UDP: u32 = 17;
pub const IPPROTO_ICMP: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Sockaddr {
    pub family: u16,
    pub data: [u8; 14],
}

impl Sockaddr {
    pub const fn zero() -> Sockaddr {
        Sockaddr {
            family: 0,
            data: [0; 14],
        }
    }

    pub const UNIX_LEN: u32 = 110;
    pub const IN_LEN: u32 = 16;
    pub const IN6_LEN: u32 = 28;
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SockaddrIn {
    pub family: u16,
    pub port: u16,
    pub addr: u32,
    pub zero: [u8; 8],
}

impl SockaddrIn {
    pub const fn zeroed() -> SockaddrIn {
        SockaddrIn {
            family: AF_INET,
            port: 0,
            addr: 0,
            zero: [0; 8],
        }
    }

    pub fn new(port_be: u16, addr_be: u32) -> SockaddrIn {
        SockaddrIn {
            family: AF_INET,
            port: port_be,
            addr: addr_be,
            zero: [0; 8],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SockaddrIn6 {
    pub family: u16,
    pub port: u16,
    pub flowinfo: u32,
    pub addr: [u8; 16],
    pub scope: u32,
}

impl SockaddrIn6 {
    pub const fn zeroed() -> SockaddrIn6 {
        SockaddrIn6 {
            family: AF_INET6,
            port: 0,
            flowinfo: 0,
            addr: [0; 16],
            scope: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SockaddrUn {
    pub family: u16,
    pub path: [u8; 108],
}

impl SockaddrUn {
    pub fn new(path: &[u8]) -> SockaddrUn {
        let mut u = SockaddrUn {
            family: AF_UNIX,
            path: [0; 108],
        };
        let l = path.len().min(107);
        u.path[..l].copy_from_slice(&path[..l]);
        u
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Iovec {
    pub base: *mut u8,
    pub len: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Msghdr {
    pub name: *mut Sockaddr,
    pub namelen: u32,
    pub pad0: u32,
    pub iov: *mut Iovec,
    pub iovlen: usize,
    pub control: *mut u8,
    pub controllen: usize,
    pub flags: i32,
    pub pad1: u32,
}

impl Msghdr {
    pub const fn zeroed() -> Msghdr {
        Msghdr {
            name: core::ptr::null_mut(),
            namelen: 0,
            pad0: 0,
            iov: core::ptr::null_mut(),
            iovlen: 0,
            control: core::ptr::null_mut(),
            controllen: 0,
            flags: 0,
            pad1: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Cmsghdr {
    pub len: usize,
    pub level: i32,
    pub ty: i32,
}

pub fn socket(domain: u32, ty: u32, proto: u32) -> Result<Fd, Errno> {
    let ret = unsafe { sys::syscall3(nr::SOCKET, domain as usize, ty as usize, proto as usize) };
    sys::cvt(ret).map(|v| Fd(v as i32))
}

pub fn socketpair(domain: u32, ty: u32, proto: u32, fds: &mut [i32; 2]) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall4(nr::SOCKETPAIR, domain as usize, ty as usize, proto as usize, fds.as_mut_ptr() as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn bind(fd: Fd, addr: *const Sockaddr, len: u32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall3(nr::BIND, fd.0 as usize, addr as usize, len as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn listen(fd: Fd, backlog: i32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::LISTEN, fd.0 as usize, backlog as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn accept(fd: Fd, addr: *mut Sockaddr, len: *mut u32) -> Result<Fd, Errno> {
    let ret = unsafe { sys::syscall3(nr::ACCEPT, fd.0 as usize, addr as usize, len as usize) };
    sys::cvt(ret).map(|v| Fd(v as i32))
}

pub fn accept4(fd: Fd, addr: *mut Sockaddr, len: *mut u32, flags: u32) -> Result<Fd, Errno> {
    let ret = unsafe { sys::syscall4(nr::ACCEPT4, fd.0 as usize, addr as usize, len as usize, flags as usize) };
    sys::cvt(ret).map(|v| Fd(v as i32))
}

pub fn connect(fd: Fd, addr: *const Sockaddr, len: u32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall3(nr::CONNECT, fd.0 as usize, addr as usize, len as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn send(fd: Fd, buf: &[u8], flags: u32) -> Result<usize, Errno> {
    let ret = unsafe {
        sys::syscall6(
            nr::SENDTO,
            fd.0 as usize,
            buf.as_ptr() as usize,
            buf.len(),
            flags as usize,
            0,
            0,
        )
    };
    sys::cvt(ret)
}

pub fn recv(fd: Fd, buf: &mut [u8], flags: u32) -> Result<usize, Errno> {
    let ret = unsafe { sys::syscall6(nr::RECVFROM, fd.0 as usize, buf.as_mut_ptr() as usize, buf.len(), flags as usize, 0, 0) };
    sys::cvt(ret)
}

pub fn sendto(fd: Fd, buf: &[u8], flags: u32, addr: *const Sockaddr, len: u32) -> Result<usize, Errno> {
    let ret = unsafe {
        sys::syscall6(
            nr::SENDTO,
            fd.0 as usize,
            buf.as_ptr() as usize,
            buf.len(),
            flags as usize,
            addr as usize,
            len as usize,
        )
    };
    sys::cvt(ret)
}

pub fn recvfrom(fd: Fd, buf: &mut [u8], flags: u32, from: *mut Sockaddr, fromlen: *mut u32) -> Result<usize, Errno> {
    let ret = unsafe {
        sys::syscall6(
            nr::RECVFROM,
            fd.0 as usize,
            buf.as_mut_ptr() as usize,
            buf.len(),
            flags as usize,
            from as usize,
            fromlen as usize,
        )
    };
    sys::cvt(ret)
}

pub fn shutdown(fd: Fd, how: i32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::SHUTDOWN, fd.0 as usize, how as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn getsockname(fd: Fd, addr: *mut Sockaddr, len: *mut u32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall3(nr::GETSOCKNAME, fd.0 as usize, addr as usize, len as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn getpeername(fd: Fd, addr: *mut Sockaddr, len: *mut u32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall3(nr::GETPEERNAME, fd.0 as usize, addr as usize, len as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn setsockopt(fd: Fd, level: i32, opt: i32, val: *const u8, len: u32) -> Result<(), Errno> {
    let ret = unsafe {
        sys::syscall5(nr::SETSOCKOPT, fd.0 as usize, level as usize, opt as usize, val as usize, len as usize)
    };
    sys::cvt(ret).map(|_| ())
}

pub fn getsockopt(fd: Fd, level: i32, opt: i32, val: *mut u8, len: *mut u32) -> Result<(), Errno> {
    let ret = unsafe {
        sys::syscall5(nr::GETSOCKOPT, fd.0 as usize, level as usize, opt as usize, val as usize, len as usize)
    };
    sys::cvt(ret).map(|_| ())
}

pub fn sendmsg(fd: Fd, hdr: &Msghdr, flags: u32) -> Result<usize, Errno> {
    let ret = unsafe { sys::syscall3(nr::SENDMSG, fd.0 as usize, hdr as *const Msghdr as usize, flags as usize) };
    sys::cvt(ret)
}

pub fn recvmsg(fd: Fd, hdr: &mut Msghdr, flags: u32) -> Result<usize, Errno> {
    let ret = unsafe { sys::syscall3(nr::RECVMSG, fd.0 as usize, hdr as *mut Msghdr as usize, flags as usize) };
    sys::cvt(ret)
}

pub fn htons(v: u16) -> u16 {
    v.to_be()
}

pub fn htonl(v: u32) -> u32 {
    v.to_be()
}

pub fn ntohs(v: u16) -> u16 {
    u16::from_be(v)
}

pub fn ntohl(v: u32) -> u32 {
    u32::from_be(v)
}

pub const fn ipv4(a: u8, b: u8, c: u8, d: u8) -> u32 {
    ((a as u32) << 24) | ((b as u32) << 16) | ((c as u32) << 8) | d as u32
}

pub fn loopback4() -> u32 {
    ipv4(127, 0, 0, 1)
}

pub fn inet_pton4(src: &[u8]) -> Option<u32> {
    let mut out: u32 = 0;
    let mut octets = 0;
    let mut cur: Option<u32> = None;
    for &c in src {
        if c == b'.' {
            let v = cur.take()?;
            if v > 255 || octets >= 3 {
                return None;
            }
            out = (out << 8) | v;
            octets += 1;
        } else if c.is_ascii_digit() {
            let v = cur.unwrap_or(0) * 10 + (c - b'0') as u32;
            if v > 255 {
                return None;
            }
            cur = Some(v);
        } else {
            return None;
        }
    }
    let v = cur?;
    if octets != 3 || v > 255 {
        return None;
    }
    Some((out << 8) | v)
}

pub fn inet_ntop4(v: u32, buf: &mut [u8]) -> Option<usize> {
    let o = [
        (v >> 24) as u8,
        (v >> 16) as u8,
        (v >> 8) as u8,
        v as u8,
    ];
    let mut n = 0;
    for (i, &x) in o.iter().enumerate() {
        let mut d = [0u8; 3];
        let l = dec3(x, &mut d);
        if n + l + if i < 3 { 1 } else { 0 } > buf.len() {
            return None;
        }
        buf[n..n + l].copy_from_slice(&d[..l]);
        n += l;
        if i < 3 {
            buf[n] = b'.';
            n += 1;
        }
    }
    Some(n)
}

fn dec3(mut v: u8, d: &mut [u8; 3]) -> usize {
    if v >= 100 {
        d[0] = b'0' + v / 100;
        d[1] = b'0' + (v / 10) % 10;
        d[2] = b'0' + v % 10;
        3
    } else if v >= 10 {
        v %= 100;
        d[0] = b'0' + v / 10;
        d[1] = b'0' + v % 10;
        2
    } else {
        d[0] = b'0' + v;
        1
    }
}

pub const POLLIN: u16 = 0x1;
pub const POLLOUT: u16 = 0x4;
pub const POLLERR: u16 = 0x8;
pub const POLLHUP: u16 = 0x10;
pub const POLLNVAL: u16 = 0x20;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PollFd {
    pub fd: i32,
    pub events: u16,
    pub revents: u16,
}

pub fn poll(fds: &mut [PollFd], timeout_ms: i32) -> Result<usize, Errno> {
    let r = unsafe {
        sys::syscall3(
            sys::nr::POLL,
            fds.as_mut_ptr() as usize,
            fds.len(),
            timeout_ms as isize as usize,
        )
    };
    sys::cvt(r)
}

pub const IP_ADD_MEMBERSHIP: i32 = 35;
pub const IP_DROP_MEMBERSHIP: i32 = 36;

/// ip_mreq: octets in network (wire) order; pass `ipv4(...).to_be()` values.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct IpMreq {
    pub mr_multiaddr: u32,
    pub mr_interface: u32,
}
