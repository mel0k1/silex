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
