use crate::errno::Errno;
use crate::io::Fd;
use crate::sys::{self, nr};

pub const TCGETS: u64 = 0x5401;
pub const TCSETS: u64 = 0x5402;
pub const TCSETSW: u64 = 0x5403;
pub const TCSETSF: u64 = 0x5404;
pub const TIOCSCTTY: u64 = 0x540E;
pub const TIOCGPGRP: u64 = 0x540F;
pub const TIOCSPGRP: u64 = 0x5410;

pub const IGNBRK: u32 = 0o1;
pub const BRKINT: u32 = 0o2;
pub const PARMRK: u32 = 0o10;
pub const ISTRIP: u32 = 0o40;
pub const INLCR: u32 = 0o100;
pub const IGNCR: u32 = 0o200;
pub const ICRNL: u32 = 0o400;
pub const IXON: u32 = 0o2000;

pub const OPOST: u32 = 0o1;
pub const ONLCR: u32 = 0o4;

pub const ISIG: u32 = 0o1;
pub const ICANON: u32 = 0o2;
pub const ECHO: u32 = 0o10;
pub const ECHONL: u32 = 0o100;
pub const NOFLSH: u32 = 0o200;
pub const ECHOCTL: u32 = 0o1000;
pub const ECHOKE: u32 = 0o4000;
pub const IEXTEN: u32 = 0o100000;

pub const VINTR: usize = 0;
pub const VQUIT: usize = 1;
pub const VERASE: usize = 2;
pub const VKILL: usize = 3;
pub const VEOF: usize = 4;
pub const VTIME: usize = 5;
pub const VMIN: usize = 6;

pub const NCCS: usize = 19;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Termios {
    pub iflag: u32,
    pub oflag: u32,
    pub cflag: u32,
    pub lflag: u32,
    pub line: u8,
    pub cc: [u8; NCCS],
}

impl Termios {
    pub const fn zeroed() -> Termios {
        Termios {
            iflag: 0,
            oflag: 0,
            cflag: 0,
            lflag: 0,
            line: 0,
            cc: [0; NCCS],
        }
    }
}

pub unsafe fn ioctl(fd: Fd, cmd: u64, arg: usize) -> Result<usize, Errno> {
    let ret = unsafe { sys::syscall3(nr::IOCTL, fd.0 as usize, cmd as usize, arg) };
    sys::cvt(ret)
}

pub fn tcgetattr(fd: Fd) -> Result<Termios, Errno> {
    let mut t = Termios::zeroed();
    unsafe { ioctl(fd, TCGETS, &mut t as *mut Termios as usize)? };
    Ok(t)
}

pub fn tcsetattr(fd: Fd, when: u64, t: &Termios) -> Result<(), Errno> {
    unsafe { ioctl(fd, when, t as *const Termios as usize)? };
    Ok(())
}

pub fn isatty(fd: Fd) -> bool {
    let mut t = Termios::zeroed();
    unsafe { ioctl(fd, TCGETS, &mut t as *mut Termios as usize) }.is_ok()
}

pub fn tcgetpgrp(fd: Fd) -> Result<i32, Errno> {
    let mut p: i32 = 0;
    unsafe { ioctl(fd, TIOCGPGRP, &mut p as *mut i32 as usize)? };
    Ok(p)
}

pub fn tcsetpgrp(fd: Fd, pgid: i32) -> Result<(), Errno> {
    unsafe { ioctl(fd, TIOCSPGRP, &pgid as *const i32 as usize)? };
    Ok(())
}
