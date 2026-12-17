use crate::errno::Errno;
use crate::sys::{self, nr};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fd(pub i32);

pub const STDIN: Fd = Fd(0);
pub const STDOUT: Fd = Fd(1);
pub const STDERR: Fd = Fd(2);

pub const O_RDONLY: i32 = 0o0;
pub const O_WRONLY: i32 = 0o1;
pub const O_RDWR: i32 = 0o2;
pub const O_CREAT: i32 = 0o100;
pub const O_TRUNC: i32 = 0o1000;
pub const O_APPEND: i32 = 0o2000;

pub fn write(fd: Fd, buf: &[u8]) -> Result<usize, Errno> {
    if buf.is_empty() {
        return Ok(0);
    }
    let ret = unsafe { sys::syscall3(nr::WRITE, fd.0 as usize, buf.as_ptr() as usize, buf.len()) };
    sys::cvt(ret)
}

pub fn read(fd: Fd, buf: &mut [u8]) -> Result<usize, Errno> {
    if buf.is_empty() {
        return Ok(0);
    }
    let ret = unsafe { sys::syscall3(nr::READ, fd.0 as usize, buf.as_mut_ptr() as usize, buf.len()) };
    sys::cvt(ret)
}

pub fn open(path: &[u8], flags: i32, mode: u32) -> Result<Fd, Errno> {
    let ret = unsafe { sys::syscall3(nr::OPEN, path.as_ptr() as usize, flags as usize, mode as usize) };
    sys::cvt(ret).map(|v| Fd(v as i32))
}

pub fn close(fd: Fd) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall1(nr::CLOSE, fd.0 as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn dup2(old: Fd, new: Fd) -> Result<Fd, Errno> {
    let ret = unsafe { sys::syscall2(nr::DUP2, old.0 as usize, new.0 as usize) };
    sys::cvt(ret).map(|v| Fd(v as i32))
}

pub fn pipe() -> Result<(Fd, Fd), Errno> {
    let mut fds = [0i32; 2];
    let ret = unsafe { sys::syscall1(nr::PIPE, fds.as_mut_ptr() as usize) };
    sys::cvt(ret).map(|_| (Fd(fds[0]), Fd(fds[1])))
}

pub fn getdents64(fd: Fd, buf: &mut [u8]) -> Result<usize, Errno> {
    if buf.is_empty() {
        return Ok(0);
    }
    let ret = unsafe { sys::syscall3(nr::GETDENTS64, fd.0 as usize, buf.as_mut_ptr() as usize, buf.len()) };
    sys::cvt(ret)
}

pub struct Dirent<'a> {
    pub ino: u64,
    pub type_: u8,
    pub name: &'a [u8],
}

pub struct Dirents<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Dirents<'a> {
    pub fn new(buf: &'a [u8]) -> Dirents<'a> {
        Dirents { buf, pos: 0 }
    }
}

impl<'a> Iterator for Dirents<'a> {
    type Item = Dirent<'a>;

    fn next(&mut self) -> Option<Dirent<'a>> {
        let rest = &self.buf[self.pos..];
        if rest.len() < 19 {
            return None;
        }
        let reclen = u16::from_ne_bytes([rest[16], rest[17]]) as usize;
        if reclen < 19 || reclen > rest.len() {
            return None;
        }
        let rec = &rest[..reclen];
        let mut ino_b = [0u8; 8];
        ino_b.copy_from_slice(&rec[0..8]);
        let raw = &rec[19..];
        let nl = raw.iter().position(|&c| c == 0).unwrap_or(0);
        let name = if nl > 0 { &raw[..nl] } else { &raw[..0] };
        self.pos += reclen;
        Some(Dirent {
            ino: u64::from_ne_bytes(ino_b),
            type_: rec[18],
            name,
        })
    }
}
