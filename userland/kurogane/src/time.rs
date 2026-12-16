use crate::errno::Errno;
use crate::sys::{self, nr};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Timespec {
    pub sec: i64,
    pub nsec: i64,
}

impl Timespec {
    pub const fn from_millis(ms: u64) -> Timespec {
        Timespec {
            sec: (ms / 1000) as i64,
            nsec: ((ms % 1000) * 1_000_000) as i64,
        }
    }
}

pub fn nanosleep(dur: &Timespec) -> Result<(), Errno> {
    let mut rem = Timespec { sec: 0, nsec: 0 };
    let ret = unsafe {
        sys::syscall2(
            nr::NANOSLEEP,
            dur as *const Timespec as usize,
            &mut rem as *mut Timespec as usize,
        )
    };
    sys::cvt(ret).map(|_| ())
}
