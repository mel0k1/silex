use crate::errno::Errno;
use crate::sys::{self, nr};

pub fn mount(src: &[u8], target: &[u8], fstype: &[u8], flags: u64, data: &[u8]) -> Result<(), Errno> {
    let srcp = if src.is_empty() { 0 } else { src.as_ptr() as usize };
    let datap = if data.is_empty() { 0 } else { data.as_ptr() as usize };
    let ret = unsafe {
        sys::syscall5(
            nr::MOUNT,
            srcp,
            target.as_ptr() as usize,
            fstype.as_ptr() as usize,
            flags as usize,
            datap,
        )
    };
    sys::cvt(ret).map(|_| ())
}

pub fn umount2(target: &[u8], flags: i32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::UMOUNT2, target.as_ptr() as usize, flags as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn chdir(path: &[u8]) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall1(nr::CHDIR, path.as_ptr() as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn getcwd(buf: &mut [u8]) -> Result<usize, Errno> {
    let ret = unsafe { sys::syscall2(nr::GETCWD, buf.as_mut_ptr() as usize, buf.len()) };
    sys::cvt(ret)
}

pub fn mkdir(path: &[u8], mode: u32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::MKDIR, path.as_ptr() as usize, mode as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn pivot_root(new_root: &[u8], put_old: &[u8]) -> Result<(), Errno> {
    let ret = unsafe {
        sys::syscall2(nr::PIVOT_ROOT, new_root.as_ptr() as usize, put_old.as_ptr() as usize)
    };
    sys::cvt(ret).map(|_| ())
}

pub fn chroot(path: &[u8]) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall1(nr::CHROOT, path.as_ptr() as usize) };
    sys::cvt(ret).map(|_| ())
}

pub const AT_REMOVEDIR: usize = 0x200;

pub fn rename(old: &[u8], new: &[u8]) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::RENAME, old.as_ptr() as usize, new.as_ptr() as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn unlink(path: &[u8]) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall1(nr::UNLINK, path.as_ptr() as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn rmdir(path: &[u8]) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::UNLINKAT, path.as_ptr() as usize, AT_REMOVEDIR) };
    sys::cvt(ret).map(|_| ())
}

pub fn sync() -> Result<(), Errno> {
    let ret = unsafe { sys::syscall0(nr::SYNC) };
    sys::cvt(ret).map(|_| ())
}

pub fn link(old: &[u8], new: &[u8]) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::LINK, old.as_ptr() as usize, new.as_ptr() as usize) };
    sys::cvt(ret).map(|_| ())
}

pub fn symlink(target: &[u8], linkpath: &[u8]) -> Result<(), Errno> {
    let ret = unsafe {
        sys::syscall2(nr::SYMLINK, target.as_ptr() as usize, linkpath.as_ptr() as usize)
    };
    sys::cvt(ret).map(|_| ())
}

pub fn readlink(path: &[u8], buf: &mut [u8]) -> Result<usize, Errno> {
    let ret = unsafe {
        sys::syscall3(
            nr::READLINK,
            path.as_ptr() as usize,
            buf.as_mut_ptr() as usize,
            buf.len(),
        )
    };
    sys::cvt(ret)
}

pub fn chmod(path: &[u8], mode: u32) -> Result<(), Errno> {
    let ret = unsafe { sys::syscall2(nr::CHMOD, path.as_ptr() as usize, mode as usize) };
    sys::cvt(ret).map(|_| ())
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StatFs {
    pub f_type: i64,
    pub f_bsize: i64,
    pub f_blocks: u64,
    pub f_bfree: u64,
    pub f_bavail: u64,
    pub f_files: u64,
    pub f_ffree: u64,
    pub f_fsid: [u32; 2],
    pub f_namelen: i64,
    pub f_frsize: i64,
    pub f_flags: i64,
    pub f_spare: [i64; 4],
}

pub fn statfs(path: &[u8]) -> Result<StatFs, Errno> {
    let mut sf = StatFs {
        f_type: 0,
        f_bsize: 0,
        f_blocks: 0,
        f_bfree: 0,
        f_bavail: 0,
        f_files: 0,
        f_ffree: 0,
        f_fsid: [0; 2],
        f_namelen: 0,
        f_frsize: 0,
        f_flags: 0,
        f_spare: [0; 4],
    };
    let ret = unsafe { sys::syscall2(nr::STATFS, path.as_ptr() as usize, &mut sf as *mut StatFs as usize) };
    sys::cvt(ret)?;
    Ok(sf)
}
