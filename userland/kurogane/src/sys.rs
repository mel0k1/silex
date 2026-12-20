use core::arch::asm;

use crate::errno::Errno;

pub type Raw = isize;

pub mod nr {
    pub const READ: usize = 0;
    pub const WRITE: usize = 1;
    pub const OPEN: usize = 2;
    pub const CLOSE: usize = 3;
    pub const STAT: usize = 4;
    pub const FSTAT: usize = 5;
    pub const LSTAT: usize = 6;
    pub const POLL: usize = 7;
    pub const IOCTL: usize = 16;
    pub const RT_SIGACTION: usize = 13;
    pub const RT_SIGPROCMASK: usize = 14;
    pub const NANOSLEEP: usize = 35;
    pub const CLOCK_GETTIME: usize = 228;
    pub const GETPID: usize = 39;
    pub const PIPE: usize = 22;
    pub const DUP2: usize = 33;
    pub const FORK: usize = 57;
    pub const EXECVE: usize = 59;
    pub const EXIT: usize = 60;
    pub const WAIT4: usize = 61;
    pub const KILL: usize = 62;
    pub const SOCKET: usize = 41;
    pub const CONNECT: usize = 42;
    pub const ACCEPT: usize = 43;
    pub const SENDTO: usize = 44;
    pub const RECVFROM: usize = 45;
    pub const SENDMSG: usize = 46;
    pub const RECVMSG: usize = 47;
    pub const SHUTDOWN: usize = 48;
    pub const BIND: usize = 49;
    pub const LISTEN: usize = 50;
    pub const GETSOCKNAME: usize = 51;
    pub const GETPEERNAME: usize = 52;
    pub const SOCKETPAIR: usize = 53;
    pub const SETSOCKOPT: usize = 54;
    pub const GETSOCKOPT: usize = 55;
    pub const ACCEPT4: usize = 288;
    pub const CHDIR: usize = 80;
    pub const GETCWD: usize = 79;
    pub const SETPGID: usize = 109;
    pub const SETSID: usize = 112;
    pub const MKDIR: usize = 83;
    pub const GETPPID: usize = 110;
    pub const PIVOT_ROOT: usize = 155;
    pub const CHROOT: usize = 161;
    pub const MOUNT: usize = 165;
    pub const UMOUNT2: usize = 166;
    pub const GETDENTS64: usize = 217;
    pub const RENAME: usize = 82;
    pub const UNLINKAT: usize = 84;
    pub const UNLINK: usize = 87;
    pub const LINK: usize = 86;
    pub const SYMLINK: usize = 88;
    pub const READLINK: usize = 89;
    pub const CHMOD: usize = 90;
    pub const STATFS: usize = 137;
    pub const UNAME: usize = 63;
    pub const SYSLOG: usize = 103;
    pub const SYNC: usize = 162;
    pub const UTIMES: usize = 235;
    pub const REBOOT: usize = 169;
    pub const SETHOSTNAME: usize = 170;
    pub const EXIT_GROUP: usize = 231;
}

pub const ERRNO_MAX: Raw = -4095;

#[inline]
pub unsafe fn syscall0(n: usize) -> Raw {
    let ret: Raw;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n as Raw => ret,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack)
        );
    }
    ret
}

#[inline]
pub unsafe fn syscall1(n: usize, a1: usize) -> Raw {
    let ret: Raw;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n as Raw => ret,
            inlateout("rdi") a1 as Raw => _,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack)
        );
    }
    ret
}

#[inline]
pub unsafe fn syscall2(n: usize, a1: usize, a2: usize) -> Raw {
    let ret: Raw;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n as Raw => ret,
            inlateout("rdi") a1 as Raw => _,
            inlateout("rsi") a2 as Raw => _,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack)
        );
    }
    ret
}

#[inline]
pub unsafe fn syscall3(n: usize, a1: usize, a2: usize, a3: usize) -> Raw {
    let ret: Raw;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n as Raw => ret,
            inlateout("rdi") a1 as Raw => _,
            inlateout("rsi") a2 as Raw => _,
            inlateout("rdx") a3 as Raw => _,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack)
        );
    }
    ret
}

#[inline]
pub unsafe fn syscall4(n: usize, a1: usize, a2: usize, a3: usize, a4: usize) -> Raw {
    let ret: Raw;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n as Raw => ret,
            inlateout("rdi") a1 as Raw => _,
            inlateout("rsi") a2 as Raw => _,
            inlateout("rdx") a3 as Raw => _,
            inlateout("r10") a4 as Raw => _,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack)
        );
    }
    ret
}

#[inline]
pub unsafe fn syscall5(n: usize, a1: usize, a2: usize, a3: usize, a4: usize, a5: usize) -> Raw {
    let ret: Raw;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n as Raw => ret,
            inlateout("rdi") a1 as Raw => _,
            inlateout("rsi") a2 as Raw => _,
            inlateout("rdx") a3 as Raw => _,
            inlateout("r10") a4 as Raw => _,
            inlateout("r8") a5 as Raw => _,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack)
        );
    }
    ret
}

pub fn cvt(ret: Raw) -> Result<usize, Errno> {
    if ret < 0 && ret >= ERRNO_MAX {
        Err(Errno((-ret) as u32))
    } else {
        Ok(ret as usize)
    }
}

#[inline]
pub unsafe fn syscall6(n: usize, a1: usize, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize) -> Raw {
    let ret: Raw;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n as Raw => ret,
            inlateout("rdi") a1 as Raw => _,
            inlateout("rsi") a2 as Raw => _,
            inlateout("rdx") a3 as Raw => _,
            inlateout("r10") a4 as Raw => _,
            inlateout("r8") a5 as Raw => _,
            inlateout("r9") a6 as Raw => _,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack)
        );
    }
    ret
}
