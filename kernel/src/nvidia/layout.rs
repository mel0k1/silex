









use core::ffi::c_void;
use core::marker::PhantomData;
use core::ptr::{read_unaligned, write_unaligned};

pub struct Field<T> {
    pub off: usize,
    _t: PhantomData<fn() -> T>,
}

impl<T> Clone for Field<T> {
    fn clone(&self) -> Self { *self }
}
impl<T> Copy for Field<T> {}

impl<T: Copy> Field<T> {
    pub const fn new(off: usize) -> Self { Field { off, _t: PhantomData } }

    
    pub const fn at(self, base: usize) -> Self { Field::new(base + self.off) }

    
    #[inline]
    pub fn get(self, b: &[u8]) -> T {
        let s = &b[self.off..self.off + size_of::<T>()];
        unsafe { read_unaligned(s.as_ptr() as *const T) }
    }

    
    #[inline]
    pub fn set(self, b: &mut [u8], v: T) {
        let s = &mut b[self.off..self.off + size_of::<T>()];
        unsafe { write_unaligned(s.as_mut_ptr() as *mut T, v) }
    }

    
    #[inline]
    pub fn ptr(self, base: *const u8) -> *mut T { base.wrapping_add(self.off) as *mut T }

    
    
    #[inline]
    pub unsafe fn read(self, base: *const u8) -> T { unsafe { read_unaligned(self.ptr(base)) } }

    
    
    #[inline]
    pub unsafe fn write(self, base: *mut u8, v: T) { unsafe { write_unaligned(self.ptr(base), v) } }
}

impl Field<*mut c_void> {
    
    
    
    
    #[inline]
    pub unsafe fn read_ptr<U>(self, base: *const u8) -> *mut U { unsafe { self.read(base) as *mut U } }

    
    
    
    
    #[inline]
    pub unsafe fn write_ptr<U>(self, base: *mut u8, v: *const U) { unsafe { self.write(base, v as *mut c_void) } }

    
    #[inline]
    pub fn set_ptr<U>(self, b: &mut [u8], v: *const U) { self.set(b, v as *mut c_void) }
}

include!(concat!(env!("OUT_DIR"), "/nv_layout.rs"));
