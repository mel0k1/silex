use core::arch::global_asm;

use crate::errno::Errno;
use crate::sys::{self, nr};

pub const SIGHUP: i32 = 1;
pub const SIGINT: i32 = 2;
pub const SIGQUIT: i32 = 3;
pub const SIGKILL: i32 = 9;
pub const SIGUSR1: i32 = 10;
pub const SIGUSR2: i32 = 12;
pub const SIGPIPE: i32 = 13;
pub const SIGTERM: i32 = 15;
pub const SIGCHLD: i32 = 17;
pub const SIGCONT: i32 = 18;
pub const SIGSTOP: i32 = 19;
pub const SIGTSTP: i32 = 20;

pub const SIG_BLOCK: i32 = 0;
pub const SIG_UNBLOCK: i32 = 1;
pub const SIG_SETMASK: i32 = 2;

pub const SA_NOCLDSTOP: u64 = 1;
pub const SA_NOCLDWAIT: u64 = 2;
pub const SA_SIGINFO: u64 = 4;
pub const SA_RESTORER: u64 = 0x0400_0000;
pub const SA_RESTART: u64 = 0x1000_0000;
pub const SA_NODEFER: u64 = 0x4000_0000;

pub const SIG_DFL: usize = 0;
pub const SIG_IGN: usize = 1;

global_asm!(
    ".text",
    ".globl __kurogane_sigreturn",
    "__kurogane_sigreturn:",
    "mov eax, 15",
    "syscall",
);

unsafe extern "C" {
    fn __kurogane_sigreturn();
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SigAction {
    pub handler: usize,
    pub flags: u64,
    pub restorer: usize,
    pub mask: u64,
}

impl SigAction {
    pub fn new(handler: extern "C" fn(i32), flags: u64) -> SigAction {
        SigAction {
            handler: handler as usize,
            flags: flags | SA_RESTORER,
            restorer: __kurogane_sigreturn as unsafe extern "C" fn() as usize,
            mask: 0,
        }
    }

    pub fn ign() -> SigAction {
        SigAction {
            handler: SIG_IGN,
            flags: SA_RESTORER,
            restorer: __kurogane_sigreturn as unsafe extern "C" fn() as usize,
            mask: 0,
        }
    }

    pub fn dfl() -> SigAction {
        SigAction {
            handler: SIG_DFL,
            flags: SA_RESTORER,
            restorer: __kurogane_sigreturn as unsafe extern "C" fn() as usize,
            mask: 0,
        }
    }
}

pub unsafe fn sigaction(sig: i32, act: &SigAction, old: Option<&mut SigAction>) -> Result<(), Errno> {
    let oldp = match old {
        Some(o) => o as *mut SigAction as usize,
        None => 0,
    };
    let ret = unsafe {
        sys::syscall4(
            nr::RT_SIGACTION,
            sig as usize,
            act as *const SigAction as usize,
            oldp,
            8,
        )
    };
    sys::cvt(ret).map(|_| ())
}

pub unsafe fn sigprocmask(how: i32, set: Option<u64>, old: Option<&mut u64>) -> Result<(), Errno> {
    let setp = match &set {
        Some(s) => s as *const u64 as usize,
        None => 0,
    };
    let oldp = match old {
        Some(o) => o as *mut u64 as usize,
        None => 0,
    };
    let ret = unsafe { sys::syscall4(nr::RT_SIGPROCMASK, how as usize, setp, oldp, 8) };
    sys::cvt(ret).map(|_| ())
}

pub fn kill(pid: i32, sig: i32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::KILL, pid as usize, sig as usize) };
    sys::cvt(ret).map(|_| ())
}
