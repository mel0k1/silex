use core::mem::size_of;
use core::slice;

pub struct Args {
    base: usize,
    count: usize,
}

impl Args {
    pub unsafe fn from_sp(sp: usize) -> Args {
        let count = unsafe { *(sp as *const usize) };
        Args {
            base: sp + size_of::<usize>(),
            count,
        }
    }

    pub fn argc(&self) -> usize {
        self.count
    }

    pub unsafe fn arg(&self, i: usize) -> Option<&'static [u8]> {
        if i >= self.count {
            return None;
        }
        let p = unsafe { *((self.base + i * size_of::<usize>()) as *const *const u8) };
        if p.is_null() {
            return None;
        }
        let mut len = 0usize;
        unsafe {
            while *p.add(len) != 0 {
                len += 1;
            }
        }
        Some(unsafe { slice::from_raw_parts(p, len) })
    }

    pub unsafe fn has(&self, needle: &[u8]) -> bool {
        let mut i = 0;
        while i < self.count {
            if unsafe { self.arg(i) } == Some(needle) {
                return true;
            }
            i += 1;
        }
        false
    }
}
