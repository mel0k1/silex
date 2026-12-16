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
