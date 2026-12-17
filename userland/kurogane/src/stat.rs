use crate::errno::Errno;
use crate::sys::{self, nr};

pub const S_IFMT: u32 = 0xF000;
pub const S_IFSOCK: u32 = 0xC000;
pub const S_IFLNK: u32 = 0xA000;
pub const S_IFREG: u32 = 0x8000;
pub const S_IFBLK: u32 = 0x6000;
pub const S_IFDIR: u32 = 0x4000;
pub const S_IFCHR: u32 = 0x2000;
pub const S_IFIFO: u32 = 0x1000;

pub const S_ISUID: u32 = 0o4000;
pub const S_ISGID: u32 = 0o2000;
pub const S_ISVTX: u32 = 0o1000;

pub const RB_AUTOBOOT: u32 = 0x01234567;
pub const RB_HALT_SYSTEM: u32 = 0xCDEF0123;
pub const RB_ENABLE_CAD: u32 = 0x89ABCDEF;
pub const RB_DISABLE_CAD: u32 = 0;
pub const RB_POWER_OFF: u32 = 0x4321FEDC;
pub const RB_SW_SUSPEND: u32 = 0xD000FCE2;
pub const RB_KEXEC: u32 = 0x45584543;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Stat {
    pub dev: u64,
    pub ino: u64,
    pub nlink: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub pad0: u32,
    pub rdev: u64,
    pub size: i64,
    pub blksize: i64,
    pub blocks: i64,
    pub atime: i64,
    pub atime_ns: i64,
    pub mtime: i64,
    pub mtime_ns: i64,
    pub ctime: i64,
    pub ctime_ns: i64,
    pub unused: [i64; 3],
}

impl Stat {
    pub const fn zeroed() -> Stat {
        Stat {
            dev: 0,
            ino: 0,
            nlink: 0,
            mode: 0,
            uid: 0,
            gid: 0,
            pad0: 0,
            rdev: 0,
            size: 0,
            blksize: 0,
            blocks: 0,
            atime: 0,
            atime_ns: 0,
            mtime: 0,
            mtime_ns: 0,
            ctime: 0,
            ctime_ns: 0,
            unused: [0; 3],
        }
    }

    pub fn kind(self) -> u32 {
        self.mode & S_IFMT
    }

    pub fn is_dir(self) -> bool {
        self.kind() == S_IFDIR
    }

    pub fn is_reg(self) -> bool {
        self.kind() == S_IFREG
    }

    pub fn is_lnk(self) -> bool {
        self.kind() == S_IFLNK
    }

    pub fn mode_bits(self) -> u32 {
        self.mode & 0o7777
    }
}

pub fn stat(path: &[u8]) -> Result<Stat, Errno> {
    statx_inner(nr::STAT, path, 0)
}

pub fn lstat(path: &[u8]) -> Result<Stat, Errno> {
    statx_inner(nr::LSTAT, path, 0)
}

pub fn utimes_now(path: &[u8]) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::UTIMES, path.as_ptr() as usize, 0) };
    sys::cvt(ret).map(|_| ())
}

pub fn fstat(fd: crate::io::Fd) -> Result<Stat, Errno> {
    let mut st = Stat::zeroed();
    let ret = unsafe { sys::syscall2(nr::FSTAT, fd.0 as usize, &mut st as *mut Stat as usize) };
    sys::cvt(ret)?;
    Ok(st)
}

fn statx_inner(nrstat: usize, path: &[u8], flags: usize) -> Result<Stat, Errno> {
    let mut st = Stat::zeroed();
    let ret = unsafe {
        sys::syscall3(nrstat, path.as_ptr() as usize, &mut st as *mut Stat as usize, flags)
    };
    sys::cvt(ret)?;
    Ok(st)
}
