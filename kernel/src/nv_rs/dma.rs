






use crate::mm::{frame, p2v};

pub struct Dma { pa: u64, len: usize }

impl Dma {
    
    pub fn new(len: u64) -> Option<Self> {
        let pages = len.div_ceil(4096).max(1) as usize;
        let order = pages.next_power_of_two().trailing_zeros() as usize;
        let pfn = frame::alloc_pages(order)?;
        frame::zero_pages(pfn, 1 << order);
        Some(Self { pa: (pfn as u64) << 12, len: len as usize })
    }
    
    pub fn with(bytes: &[u8]) -> Option<Self> {
        let d = Self::new(bytes.len() as u64)?;
        d.bytes().copy_from_slice(bytes);
        Some(d)
    }
    pub fn addr(&self) -> u64 { self.pa }
    pub fn len(&self) -> usize { self.len }
    #[allow(clippy::mut_from_ref)]
    pub fn bytes(&self) -> &mut [u8] { unsafe { core::slice::from_raw_parts_mut(p2v(self.pa) as *mut u8, self.len) } }
    pub fn rd32(&self, off: u64) -> u32 {
        let v = unsafe { core::ptr::read_volatile((p2v(self.pa) + off) as *const u32) };
        core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
        v
    }
    pub fn wr32(&self, off: u64, v: u32) {
        core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
        unsafe { core::ptr::write_volatile((p2v(self.pa) + off) as *mut u32, v) }
    }
}


#[allow(clippy::mut_from_ref)]
pub fn phys(pa: u64, len: usize) -> &'static mut [u8] { unsafe { core::slice::from_raw_parts_mut(p2v(pa) as *mut u8, len) } }
