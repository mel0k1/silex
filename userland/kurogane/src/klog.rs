use crate::errno::Errno;
use crate::sys::{self, nr};

pub const KLOG_CLOSE: i32 = 0;
pub const KLOG_OPEN: i32 = 1;
pub const KLOG_READ: i32 = 2;
pub const KLOG_READ_ALL: i32 = 3;
pub const KLOG_READ_CLEAR: i32 = 4;
pub const KLOG_CLEAR: i32 = 5;
pub const KLOG_CONSOLE_ON: i32 = 6;
pub const KLOG_CONSOLE_OFF: i32 = 7;
pub const KLOG_CONSOLE_LEVEL: i32 = 8;
pub const KLOG_SIZE_UNREAD: i32 = 9;
pub const KLOG_SIZE_BUFFER: i32 = 10;

pub fn syslog(action: i32, buf: &mut [u8]) -> Result<usize, Errno> {
    let ret = unsafe {
        sys::syscall3(
            nr::SYSLOG,
            action as usize,
            buf.as_mut_ptr() as usize,
            buf.len(),
        )
    };
    sys::cvt(ret).map(|v| v as usize)
}
