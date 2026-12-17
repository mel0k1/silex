use crate::errno::Errno;
use crate::sys::{self, nr};

pub fn getpid() -> u32 {
    let ret = unsafe { sys::syscall0(nr::GETPID) };
    ret as u32
}

pub fn getppid() -> u32 {
    let ret = unsafe { sys::syscall0(nr::GETPPID) };
    ret as u32
}

pub fn reboot(cmd: u32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall3(nr::REBOOT, 0xfee1dead, 672274793, cmd as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn sethostname(name: &[u8]) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::SETHOSTNAME, name.as_ptr() as usize, name.len()) };
    sys::cvt(ret).map(|_| ())
}

pub fn exit(code: i32) -> ! {
    unsafe { sys::syscall1(nr::EXIT_GROUP, code as usize) };
    loop {}
}

pub unsafe fn fork() -> Result<u32, Errno> {
    let ret = unsafe { sys::syscall0(nr::FORK) };
    if ret == 0 {
        Ok(0)
    } else {
        sys::cvt(ret).map(|v| v as u32)
    }
}

pub unsafe fn execve(path: &[u8], argv: &[*const u8], envp: &[*const u8]) -> Result<(), Errno> {
    let ret = unsafe {
        sys::syscall3(
            nr::EXECVE,
            path.as_ptr() as usize,
            argv.as_ptr() as usize,
            envp.as_ptr() as usize,
        )
    };
    sys::cvt(ret).map(|_| ())
}

pub fn wait4(pid: i32, flags: i32) -> Result<(i32, i32), Errno> {
    let mut status: i32 = 0;
    let ret = unsafe {
        sys::syscall4(
            nr::WAIT4,
            pid as usize,
            &mut status as *mut i32 as usize,
            flags as usize,
            0,
        )
    };
    sys::cvt(ret).map(|r| (r as i32, status))
}

pub fn setpgid(pid: i32, pgid: i32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::SETPGID, pid as usize, pgid as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn setsid() -> Result<u32, Errno> {
    let ret = unsafe { sys::syscall0(nr::SETSID) };
    sys::cvt(ret).map(|v| v as u32)
}

pub fn exit_code(status: i32) -> i32 {
    (status >> 8) & 0xff
}

pub fn kill(pid: i32, sig: i32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::KILL, pid as usize, sig as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn signaled(status: i32) -> bool {
    status & 0x7f != 0
}
