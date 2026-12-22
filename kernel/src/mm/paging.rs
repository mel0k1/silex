
use super::{frame, p2v};
use crate::arch::cpu;

pub const P: u64 = 1;
pub const W: u64 = 1 << 1;
pub const U: u64 = 1 << 2;
pub const PWT: u64 = 1 << 3;
pub const PCD: u64 = 1 << 4;
pub const A: u64 = 1 << 5;
pub const D: u64 = 1 << 6;
pub const PS: u64 = 1 << 7;
pub const G: u64 = 1 << 8;
pub const NX: u64 = 1 << 63;
pub const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;

static mut KERNEL_PML4: u64 = 0;

#[inline(always)]
pub fn table(pa: u64) -> &'static mut [u64; 512] { unsafe { &mut *(p2v(pa) as *mut [u64; 512]) } }

/// true when the physmap covers `pa` with a present upper entry (PML4 slot
/// 256 -> PDPT GiB index); used by frame::init_high before it touches high
/// memory through the physmap
pub fn physmap_present(pa: u64) -> bool {
    let pml4_pa = crate::arch::cpu::read_cr3() & !0xfff;
    let pml4 = unsafe { &*(p2v(pml4_pa) as *const [u64; 512]) };
    if pml4[256] & 1 == 0 { return false }
    let gi = ((pa >> 30) & 0x1ff) as usize; // 512 GiB per PML4 slot
    let pdpt = unsafe { &*(p2v(pml4[256] & !0xfff) as *const [u64; 512]) };
    let e = pdpt[gi];
    if e & 1 == 0 { return false }
    // a 1-GiB entry (PS=1) is unusable when the CPU has no PDPE1GB support
    if e & (1 << 7) != 0 && !unsafe { HAS_PDPE1GB.load(core::sync::atomic::Ordering::Relaxed) } { return false }
    true
}

/// raw page-table + frame-meta state, printed from the kernel #PF handler so
/// one photo of the panic screen pins down the whole physmap story
pub fn print_physmap_debug(addr: u64) {
    let cr3 = crate::arch::cpu::read_cr3() & !0xfff;
    let pml4 = unsafe { &*(p2v(cr3) as *const [u64; 512]) };
    let p256 = pml4[256];
    let mut pd = [0u64; 6];
    if p256 & 1 != 0 {
        let pdpt = unsafe { &*(p2v(p256 & !0xfff) as *const [u64; 512]) };
        for i in 0..6 { pd[i] = pdpt[4 + i]; }
    }
    let (meta_va, npages) = crate::mm::frame::meta_debug();
    let meta_phys = meta_va.wrapping_sub(crate::mm::PHYS_OFFSET);
    let pfn_guess = if addr >= meta_va { (addr - meta_va) / 8 } else { usize::MAX };
    crate::println!(
        "physmap dbg: va={:#x} cr3={:#x} pml4[256]={:#x} pdpt[4..9]={:#x},{:#x},{:#x},{:#x},{:#x},{:#x} pdpe1gb={} META={:#x} NPAGES={} pfn?={}",
        addr, cr3, p256, pd[0], pd[1], pd[2], pd[3], pd[4], pd[5],
        unsafe { HAS_PDPE1GB.load(core::sync::atomic::Ordering::Relaxed) },
        meta_phys, npages, pfn_guess
    );
}

unsafe extern "C" { static boot_pml4: [u64; 512]; static mut boot_pd: [u64; 2048]; }


static PCIDS: crate::sync::SpinLock<[u64; 64]> = crate::sync::SpinLock::new([0; 64]);
pub static HAS_PDPE1GB: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static HAS_PCID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static HAS_INVPCID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub const CR3_NOFLUSH: u64 = 1 << 63;

#[inline(always)]
pub fn has_pcid() -> bool { HAS_PCID.load(core::sync::atomic::Ordering::Relaxed) }


pub fn alloc_pcid() -> u16 {
    if !has_pcid() { return 0 }
    let mut b = PCIDS.lock();
    for w in 0..64 {
        if b[w] != u64::MAX {
            let bit = (!b[w]).trailing_zeros() as usize;
            let id = w * 64 + bit;
            if id == 0 { b[0] |= 1; continue }
            b[w] |= 1 << bit;
            invpcid_single(id as u16);
            return id as u16;
        }
    }
    0 
}
pub fn free_pcid(id: u16) { if id != 0 { PCIDS.lock()[id as usize / 64] &= !(1 << (id % 64)); } }
pub fn invpcid_single(id: u16) {
    if HAS_INVPCID.load(core::sync::atomic::Ordering::Relaxed) {
        let desc: [u64; 2] = [id as u64, 0];
        unsafe { core::arch::asm!("invpcid {}, [{}]", in(reg) 1u64, in(reg) &desc, options(nostack)) };
    } else {
        
        unsafe {
            let cr3 = cpu::read_cr3();
            cpu::write_cr3(cr3 & !CR3_NOFLUSH);
        }
    }
}

fn overlaps_any(lo: u64, hi: u64, ranges: &[(u64, u64)]) -> bool {
    ranges.iter().any(|&(s, e)| e > s && s < hi && e > lo)
}







#[inline]
fn alloc_pt_pa(what: &str) -> u64 {
    let Some(pfn) = frame::alloc_zeroed() else { panic!("paging: out of memory allocating {}", what) };
    (pfn as u64) * 4096
}

pub fn init(max_phys: u64, ram: &[(u64, u64)], acpi: &[(u64, u64)], initrd: (u64, u64), rsdp: u64) {
    let pml4 = alloc_pt_pa("pml4");
    let t = table(pml4);
    let boot = unsafe { &boot_pml4 };
    t[511] = boot[511];
    let kr = crate::mm::kernel_phys_range();
    let rsdp_range = if rsdp != 0 { (rsdp & !0xfff, (rsdp & !0xfff) + 4096) } else { (0, 0) };
    let extra = [kr, (initrd.0, initrd.0.saturating_add(initrd.1)), rsdp_range];
    // trust the actual ranges, not the caller's max_phys: the physmap must
    // cover every GiB that RAM/ACPI/initrd reaches, or the first high-frame
    // touch faults on machines with memory above 4 GiB
    let range_top = ram.iter().chain(acpi.iter()).map(|r| r.1).max().unwrap_or(0)
        .max(initrd.0.saturating_add(initrd.1))
        .max(kr.1);
    let gib = max_phys.max(range_top).max(4 << 30).div_ceil(1 << 30);
    assert!(gib <= 512);
    let pdpt = alloc_pt_pa("pdpt");
    let pt = table(pdpt);

    
    for g in 0..4usize {
        let pd_pa = alloc_pt_pa("pd");
        let pd = table(pd_pa);
        for m in 0..512usize {
            let lo = ((g as u64) << 30) + ((m as u64) << 21);
            let hi = lo + (2 << 20);
            let map = lo == 0
                || overlaps_any(lo, hi, ram)
                || overlaps_any(lo, hi, acpi)
                || overlaps_any(lo, hi, &extra);
            if map {
                pd[m] = lo | P | W | PS | G | NX;
            }
        }
        pt[g] = pd_pa | P | W;
    }
    
    let (_, _, _, edx8k) = cpu::cpuid(0x80000001, 0);
    let pdpe1gb = (edx8k & (1 << 26)) != 0;
    unsafe { HAS_PDPE1GB.store(pdpe1gb, core::sync::atomic::Ordering::Relaxed) }
    let mut covered = 0usize;
    for i in 4..gib as usize {
        let lo = (i as u64) << 30;
        let hi = lo + (1 << 30);
        if overlaps_any(lo, hi, ram) || overlaps_any(lo, hi, acpi) || overlaps_any(lo, hi, &extra) {
            if pdpe1gb {
                pt[i] = lo | P | W | PS | G | NX;
            } else {
                // CPU rejects 1-GiB pages: fall back to 2-MiB pages via a PD,
                // the same encoding that already works below 4 GiB
                let pd_pa = alloc_pt_pa("pd-hi");
                let pd = table(pd_pa);
                for m in 0..512usize {
                    let mlo = lo + ((m as u64) << 21);
                    let mhi = mlo + (2 << 20);
                    if overlaps_any(mlo, mhi, ram) || overlaps_any(mlo, mhi, acpi) || overlaps_any(mlo, mhi, &extra) {
                        pd[m] = mlo | P | W | PS | G | NX;
                    }
                }
                pt[i] = pd_pa | P | W;
            }
            covered += 1;
        }
    }
    println!("paging: physmap spans {} GiB, {} covered above 4 GiB, pdpe1gb={}", gib, covered, pdpe1gb);
    t[256] = pdpt | P | W;
    
    for i in 257..511 {
        let p = alloc_pt_pa("kernel pdpt");
        t[i] = p | P | W;
    }
    unsafe {
        
        let (_, _, ecx1, _) = cpu::cpuid(1, 0);
        let (_, ebx7, _, _) = cpu::cpuid(7, 0);
        let pcid_ok = (ecx1 & (1 << 17)) != 0;
        let invpcid_ok = (ebx7 & (1 << 10)) != 0;
        HAS_PCID.store(pcid_ok, core::sync::atomic::Ordering::Relaxed);
        HAS_INVPCID.store(invpcid_ok, core::sync::atomic::Ordering::Relaxed);
        
        let pd = &mut *core::ptr::addr_of_mut!(boot_pd);
        for e in pd[..1024].iter_mut() { *e |= G; }
        KERNEL_PML4 = pml4;
        cpu::write_cr3(pml4);
        PCIDS.lock()[0] |= 1;
        if pcid_ok {
            cpu::write_cr4(cpu::read_cr4() | (1 << 17)); 
        }
    }
}

pub fn kernel_pml4() -> u64 { unsafe { KERNEL_PML4 } }


pub fn new_user_pml4() -> Option<u64> {
    let pa = frame::alloc_page()? as u64 * 4096;
    let t = table(pa);
    let k = table(kernel_pml4());
    t[..256].fill(0);
    t[256..].copy_from_slice(&k[256..]);
    Some(pa)
}




pub fn walk(pml4: u64, va: u64, create: bool) -> Option<&'static mut u64> {
    let pde = pde(pml4, va, create)?;
    let e = *pde;
    let t = if e & P == 0 {
        if !create { return None }
        let n = frame::alloc_zeroed()? as u64 * 4096;
        *pde = n | P | W | U;
        table(n)
    } else if e & PS != 0 {
        if va >= crate::mm::USER_END { return None }
        split_huge(pde)?;
        table(*pde & ADDR_MASK)
    } else {
        table(e & ADDR_MASK)
    };
    Some(&mut t[((va >> 12) & 511) as usize])
}


pub fn pde(pml4: u64, va: u64, create: bool) -> Option<&'static mut u64> {
    let mut t = table(pml4);
    for level in [3u32, 2] {
        let idx = ((va >> (12 + 9 * level)) & 511) as usize;
        let e = t[idx];
        if e & P == 0 {
            if !create { return None }
            let n = frame::alloc_zeroed()? as u64 * 4096;
            t[idx] = n | P | W | U;
            t = table(n);
        } else {
            if e & PS != 0 { return None }
            t = table(e & ADDR_MASK);
        }
    }
    Some(&mut t[((va >> 21) & 511) as usize])
}




pub fn read_leaf_entry(pml4: u64, va: u64) -> Option<(u64, u64)> {
    let pde = *pde(pml4, va, false)?;
    if pde & P == 0 { return None }
    if pde & PS != 0 {
        return Some(((pde & HUGE_ADDR_MASK) | (va & 0x1f_ffff), pde));
    }
    let pt = table(pde & ADDR_MASK);
    let pte = pt[((va >> 12) & 511) as usize];
    if pte & P == 0 { return None }
    Some(((pte & ADDR_MASK) | (va & 4095), pte))
}



pub fn translate_phys(pml4: u64, va: u64) -> Option<u64> {
    read_leaf_entry(pml4, va).map(|(pa, _)| pa)
}

pub const HUGE_ADDR_MASK: u64 = 0x000f_ffff_ffe0_0000;


pub fn split_huge(pde: &mut u64) -> Option<()> {
    let e = *pde;
    let pt = frame::alloc_page()? as u64 * 4096;
    let t = table(pt);
    let base = e & HUGE_ADDR_MASK;
    let flags = e & !(HUGE_ADDR_MASK | PS | (1 << 12));
    for (i, x) in t.iter_mut().enumerate() { *x = (base + ((i as u64) << 12)) | flags; }
    *pde = pt | P | W | U;
    Some(())
}


static IOREMAP_NEXT: crate::sync::SpinLock<u64> = crate::sync::SpinLock::new(0xffff_8100_0000_0000);
static KERNEL_PT_LOCK: crate::sync::SpinLock<()> = crate::sync::SpinLock::new(());
pub fn ioremap(pa: u64, len: u64, wc: bool) -> u64 {
    let off = pa & 0xfff;
    let base = pa & !0xfff;
    let n = (len + off).div_ceil(4096);
    let mut next = IOREMAP_NEXT.lock();
    let va = *next;
    *next += (n + 1) * 4096;
    drop(next);
    let _pt = KERNEL_PT_LOCK.lock();
    for i in 0..n {
        let pte = walk_kernel_locked(va + i * 4096);
        
        let cache = if wc { PWT } else { PCD | PWT };
        *pte = (base + i * 4096) | P | W | G | NX | cache;
    }
    va + off
}



pub fn vmap_pages(phys: &[u64], cache: u64) -> u64 {
    let n = phys.len() as u64;
    if n == 0 { return 0 }
    let mut next = IOREMAP_NEXT.lock();
    let va = *next;
    *next += (n + 1) * 4096;
    drop(next);
    let _pt = KERNEL_PT_LOCK.lock();
    for (i, &pa) in phys.iter().enumerate() {
        let pte = walk_kernel_locked(va + (i as u64) * 4096);
        *pte = (pa & ADDR_MASK) | P | W | G | NX | cache;
    }
    va
}


pub fn vunmap_pages(va: u64, npages: usize) {
    let base = va & !0xfff;
    if base < 0xffff_8100_0000_0000 { return }
    let _pt = KERNEL_PT_LOCK.lock();
    for i in 0..npages {
        let addr = base + (i as u64) * 4096;
        let pte = walk_kernel_locked(addr);
        *pte = 0;
        unsafe { crate::arch::cpu::invlpg(addr) };
    }
}

fn walk_kernel_locked(va: u64) -> &'static mut u64 {
    let mut t = table(kernel_pml4());
    for level in (1..4).rev() {
        let idx = ((va >> (12 + 9 * level)) & 511) as usize;
        if t[idx] & P == 0 {
            let n = alloc_pt_pa("kernel pt");
            t[idx] = n | P | W;
        }
        t = table(t[idx] & ADDR_MASK);
    }
    &mut t[((va >> 12) & 511) as usize]
}
pub fn walk_kernel(va: u64) -> &'static mut u64 {
    let _pt = KERNEL_PT_LOCK.lock();
    walk_kernel_locked(va)
}

