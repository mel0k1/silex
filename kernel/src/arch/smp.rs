





use alloc::boxed::Box;
use core::arch::global_asm;
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, AtomicU32, Ordering};
use crate::arch::{cpu, gdt, syscall, trap};
use crate::mm::{frame, p2v, paging, v2p};

pub const MAX_CPUS: usize = 64;

const TRAMPOLINE_PA: u64 = 0x8000;
const TRAMPOLINE_PAGE: u8 = (TRAMPOLINE_PA >> 12) as u8;
const MAILBOX_PA: u64 = TRAMPOLINE_PA + 0xF00;
const _: () = assert!(crate::mm::PHYS_OFFSET == 0xffff_8000_0000_0000);

#[repr(C)]
struct ApMailbox {
    boot_pml4: u64,   
    high_entry: u64,  
    stack_top: u64,   
    cpu_id: u64,      
    apic_id: u64,     
    percpu: u64,      
    ist_base: u64,    
    kernel_pml4: u64, 
}

global_asm!(r#"
.section .rodata
.balign 16
.global ap_trampoline_start
ap_trampoline_start:
.code16
    cli
    cld
    xor %ax, %ax
    mov %ax, %ds
    mov %ax, %es
    mov %ax, %ss
    lgdt (0x8000 + ap_gdtr - ap_trampoline_start)
    mov %cr0, %eax
    or $1, %eax
    mov %eax, %cr0
    ljmp $0x08, $(0x8000 + ap_pm32 - ap_trampoline_start)

.code32
.balign 8
ap_pm32:
    mov $0x10, %ax
    mov %ax, %ds
    mov %ax, %es
    mov %ax, %ss
    /* CR4: PAE | PGE | OSFXSR | OSXMMEXCPT */
    mov %cr4, %eax
    or $((1<<5) | (1<<7) | (1<<9) | (1<<10)), %eax
    mov %eax, %cr4
    /* CR3 = boot_pml4 (identity + kernel window < 4 GiB) */
    mov $0x8F00, %ebx
    mov (%ebx), %eax
    mov %eax, %cr3
    /* EFER: LME | NXE | SCE */
    mov $0xC0000080, %ecx
    rdmsr
    or $((1<<8) | (1<<11) | (1<<0)), %eax
    wrmsr
    /* CR0: PG | WP | NE | MP | PE, clear EM/TS */
    mov %cr0, %eax
    and $~((1<<2) | (1<<3)), %eax
    or $((1<<31) | (1<<16) | (1<<5) | (1<<1) | 1), %eax
    mov %eax, %cr0
    ljmpl $0x18, $(0x8000 + ap_lm64 - ap_trampoline_start)

.code64
.balign 8
ap_lm64:
    mov $0x10, %ax
    mov %ax, %ds
    mov %ax, %es
    mov %ax, %ss
    xor %ax, %ax
    mov %ax, %fs
    mov %ax, %gs
    mov $0x8F00, %ebx
    mov 8(%rbx), %rax
    jmp *%rax

.balign 8
ap_gdt:
    .quad 0x0000000000000000  /* 0x00: null */
    .quad 0x00cf9a000000ffff  /* 0x08: 32-bit code */
    .quad 0x00cf92000000ffff  /* 0x10: data */
    .quad 0x00af9a000000ffff  /* 0x18: 64-bit code */
ap_gdtr:
    .word (ap_gdtr - ap_gdt - 1)
    .long (0x8000 + ap_gdt - ap_trampoline_start)
.global ap_trampoline_end
ap_trampoline_end:

.text
.code64
.global ap_high_trampoline
ap_high_trampoline:
    /* Running in higher-half .text (mapped in both boot_pml4 and kernel_pml4).
     * Switch to full kernel_pml4 before loading the AP stack so stacks above
     * 4 GiB physical RAM are mapped. */
    movabs $0xffff800000008f00, %rbx
    mov 56(%rbx), %rax
    mov %rax, %cr3
    mov 16(%rbx), %rsp
    mov 24(%rbx), %rdi
    mov 32(%rbx), %rsi
    mov 40(%rbx), %rdx
    mov 48(%rbx), %rcx
    xor %ebp, %ebp
    call ap_rust_entry
1:  cli
    hlt
    jmp 1b
"#, options(att_syntax));

unsafe extern "C" {
    static ap_trampoline_start: u8;
    static ap_trampoline_end: u8;
    static boot_pml4: [u64; 512];
    fn ap_high_trampoline();
}

static CPUS: [AtomicPtr<gdt::PerCpu>; MAX_CPUS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; MAX_CPUS];
static APIC_IDS: [AtomicU32; MAX_CPUS] = [const { AtomicU32::new(0) }; MAX_CPUS];
static ONLINE_CPUS: AtomicU32 = AtomicU32::new(1);
static P_CORE_MASK: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static E_CORE_MASK: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static HAS_MWAIT: AtomicBool = AtomicBool::new(false);
static AP_ACK: AtomicU32 = AtomicU32::new(0);
static SMP_SCHED_READY: AtomicBool = AtomicBool::new(false);
static PANICKING: AtomicBool = AtomicBool::new(false);
static HAS_TSC_ADJUST: AtomicBool = AtomicBool::new(false);
static BSP_TSC_ADJUST: AtomicI64 = AtomicI64::new(0);

#[inline(always)]
pub fn is_panicking() -> bool { PANICKING.load(Ordering::Relaxed) }

#[inline(always)]
pub fn online_cpus() -> u32 { ONLINE_CPUS.load(Ordering::Acquire) }

#[inline(always)]
pub fn p_core_mask() -> u64 { P_CORE_MASK.load(Ordering::Relaxed) }

#[inline(always)]
pub fn e_core_mask() -> u64 { E_CORE_MASK.load(Ordering::Relaxed) }

#[inline(always)]
pub fn has_mwait() -> bool { HAS_MWAIT.load(Ordering::Relaxed) }

#[inline(always)]
pub fn online_mask() -> u64 {
    let n = online_cpus();
    if n >= 64 { u64::MAX } else { (1u64 << n) - 1 }
}

#[inline(always)]
pub fn apic_id_of(cpu: usize) -> u32 {
    APIC_IDS[cpu].load(Ordering::Acquire)
}

#[inline(always)]
pub fn percpu_of(cpu: usize) -> *mut gdt::PerCpu {
    CPUS[cpu].load(Ordering::Acquire)
}



pub fn release_aps() {
    SMP_SCHED_READY.store(true, Ordering::Release);
}


pub fn stop_other_cpus() {
    PANICKING.store(true, Ordering::SeqCst);
    if online_cpus() > 1 {
        crate::irq::send_nmi_others();
    }
}


fn detect_core_type() -> u8 {
    let (max_leaf, ..) = cpu::cpuid(0, 0);
    if max_leaf >= 0x1A {
        let (eax, ..) = cpu::cpuid(0x1A, 0);
        (eax >> 24) as u8
    } else {
        0
    }
}




pub fn init_cpu_local(cpu_id: u32) {
    let (_, _, c1, _) = cpu::cpuid(1, 0);
    let (_, b7, _, _) = cpu::cpuid(7, 0);
    let mut cr4 = cpu::read_cr4();
    if b7 & 1 != 0 { cr4 |= 1 << 16; }        
    if c1 & (1 << 17) != 0 { cr4 |= 1 << 17; } 
    cr4 |= 1 << 18;                            
    if b7 & (1 << 7) != 0 { cr4 |= 1 << 20; }  
    if b7 & (1 << 20) != 0 { cr4 |= 1 << 21; } 
    unsafe { cpu::write_cr4(cr4) };
    
    unsafe {
        core::arch::asm!(
            "xsetbv",
            in("ecx") 0u32,
            in("eax") crate::task::XCR0 as u32,
            in("edx") 0u32,
            options(nostack)
        );
    }
    
    unsafe { cpu::wrmsr(cpu::MSR_PAT, 0x0007_0406_0007_0106) };
    
    let (max_ext, ..) = cpu::cpuid(0x8000_0000, 0);
    if max_ext >= 0x8000_0001 {
        let (_, _, _, d_ext) = cpu::cpuid(0x8000_0001, 0);
        if d_ext & (1 << 27) != 0 {
            unsafe { cpu::wrmsr(cpu::MSR_TSC_AUX, cpu_id as u64) };
        }
    }
    syscall::init();
    gdt::percpu().core_type = detect_core_type();
    if cpu_id == 0 {
        if c1 & (1 << 3) != 0 {
            HAS_MWAIT.store(true, Ordering::Relaxed);
        }
        if b7 & (1 << 1) != 0 {
            HAS_TSC_ADJUST.store(true, Ordering::Relaxed);
            BSP_TSC_ADJUST.store(unsafe { cpu::rdmsr(cpu::MSR_TSC_ADJUST) as i64 }, Ordering::Relaxed);
        }
    } else if HAS_TSC_ADJUST.load(Ordering::Relaxed) {
        let adj = unsafe { cpu::rdmsr(cpu::MSR_TSC_ADJUST) as i64 };
        let bsp = BSP_TSC_ADJUST.load(Ordering::Relaxed);
        if adj != bsp {
            crate::println!("ferrite: smp: WARNING CPU {} TSC_ADJUST={} != BSP {}", cpu_id, adj, bsp);
        }
    }
}



#[unsafe(no_mangle)]
extern "C" fn ap_rust_entry(cpu_id: u64, apic_id: u64, percpu_ptr: u64, _ist_base: u64) -> ! {
    let pc = unsafe { &mut *(percpu_ptr as *mut gdt::PerCpu) };
    // the BSP sized and allocated each IST stack separately before the SIPI
    let df_top = pc.ist_df_top;
    let nmi_top = pc.ist_nmi_top;
    let mc_top = pc.ist_mc_top;
    unsafe { gdt::init_percpu(pc, cpu_id as u32, apic_id as u32, df_top, nmi_top, mc_top) };
    trap::load();
    init_cpu_local(cpu_id as u32);
    // XCR0 and CR4.OSXSAVE are per-CPU: the AP trampoline sets neither, and
    // fpu_init() only ran on the BSP. With XCR0=0 every xsaveopt64 on this
    // CPU silently saves no FPU state and the first xrstor64 of a buffer
    // saved by the BSP faults. Bring this CPU's FPU state up to the same
    // configuration the BSP booted with before it runs any task.
    crate::task::fpu_init();
    crate::irq::init_local();
    ONLINE_CPUS.fetch_add(1, Ordering::AcqRel);
    AP_ACK.store(cpu_id as u32, Ordering::Release);
    
    
    while !SMP_SCHED_READY.load(Ordering::Acquire) {
        cpu::pause();
    }
    let idle = unsafe { &*(pc.idle as *const crate::task::Task) };
    gdt::set_kernel_stack(idle.kstack_top());
    cpu::irq_enable();
    crate::task::sched::idle_loop();
}

fn delay_us(us: u64) {
    let start = crate::time::now();
    let target = start.saturating_add(us * 1_000);
    while crate::time::now() < target {
        cpu::pause();
    }
}


pub fn init(madt_apic_ids: &[u32]) {
    let bsp_apic = crate::irq::apic_id();
    gdt::percpu().apic_id = bsp_apic;
    CPUS[0].store(gdt::bsp_percpu_ptr(), Ordering::Release);
    APIC_IDS[0].store(bsp_apic, Ordering::Release);

    let mut aps = [0u32; MAX_CPUS];
    let mut nap = 0usize;
    for &id in madt_apic_ids {
        if id == bsp_apic { continue }
        if aps[..nap].contains(&id) { continue }
        if nap + 1 >= MAX_CPUS { break }
        aps[nap] = id;
        nap += 1;
    }
    if nap == 0 { return }

    
    let t_start = core::ptr::addr_of!(ap_trampoline_start) as usize;
    let t_end = core::ptr::addr_of!(ap_trampoline_end) as usize;
    let t_len = t_end - t_start;
    assert!(t_len <= 0xF00, "AP trampoline too large: {} bytes", t_len);
    unsafe {
        core::ptr::copy_nonoverlapping(t_start as *const u8, p2v(TRAMPOLINE_PA) as *mut u8, t_len);
    }

    let boot_pml4_pa = v2p(core::ptr::addr_of!(boot_pml4) as u64);
    assert!(boot_pml4_pa < (1u64 << 32), "boot_pml4 above 4 GiB: {:#x}", boot_pml4_pa);
    let kernel_pml4_pa = paging::kernel_pml4();
    let high_entry = ap_high_trampoline as *const () as usize as u64;

    
    for &apic_id in &aps[..nap] {
        crate::irq::send_init_ipi(apic_id);
    }
    delay_us(10_000);

    
    for (idx, &apic_id) in aps[..nap].iter().enumerate() {
        let cpu_id = (idx + 1) as u32;
        // The bootstrap stack and each of the three IST stacks get their own
        // 4-page (16 KiB) allocation - the same size as every task kernel
        // stack (KSTACK_SIZE). A single 4-page block for all three IST
        // stacks and a 64 KiB bootstrap stack used to push 48 KiB past the
        // allocation into whatever the frame allocator had handed out next
        // door: the AP bootstrap, the watchdog NMI (IST[1]) and the DF/MC
        // handlers then corrupted foreign allocations, which later surfaced
        // as #SS (vector 12, err=0) on any CPU >= 1 and only on real
        // hardware. IST stacks do not need to be contiguous with each
        // other, so three independent allocations keep it fragmentation-safe.
        let Some(stack_pfn) = frame::alloc_pages(4) else { panic!("ap stack") };
        let stack_top = p2v((stack_pfn as u64) << 12) + 16384;
        let Some(df_pfn) = frame::alloc_pages(4) else { panic!("ap ist stacks") };
        let Some(nmi_pfn) = frame::alloc_pages(4) else { panic!("ap ist stacks") };
        let Some(mc_pfn) = frame::alloc_pages(4) else { panic!("ap ist stacks") };
        let df_top = p2v((df_pfn as u64) << 12) + 16384;
        let nmi_top = p2v((nmi_pfn as u64) << 12) + 16384;
        let mc_top = p2v((mc_pfn as u64) << 12) + 16384;
        let pc_ptr = Box::into_raw(Box::new(gdt::PerCpu::new()));
        unsafe {
            (*pc_ptr).ist_df_top = df_top;
            (*pc_ptr).ist_nmi_top = nmi_top;
            (*pc_ptr).ist_mc_top = mc_top;
        }
        CPUS[cpu_id as usize].store(pc_ptr, Ordering::Release);
        APIC_IDS[cpu_id as usize].store(apic_id, Ordering::Release);

        unsafe {
            let mb = p2v(MAILBOX_PA) as *mut ApMailbox;
            core::ptr::write_volatile(mb, ApMailbox {
                boot_pml4: boot_pml4_pa,
                high_entry,
                stack_top,
                cpu_id: cpu_id as u64,
                apic_id: apic_id as u64,
                percpu: pc_ptr as u64,
                ist_base: df_top,
                kernel_pml4: kernel_pml4_pa,
            });
        }
        AP_ACK.store(0, Ordering::Release);
        core::sync::atomic::fence(Ordering::SeqCst);

        
        crate::irq::send_sipi(apic_id, TRAMPOLINE_PAGE);
        let t0 = crate::time::now();
        while AP_ACK.load(Ordering::Acquire) != cpu_id && crate::time::now() - t0 < 200_000 {
            cpu::pause();
        }
        if AP_ACK.load(Ordering::Acquire) != cpu_id {
            crate::irq::send_sipi(apic_id, TRAMPOLINE_PAGE);
            let t1 = crate::time::now();
            while AP_ACK.load(Ordering::Acquire) != cpu_id && crate::time::now() - t1 < 100_000_000 {
                cpu::pause();
            }
        }
        if AP_ACK.load(Ordering::Acquire) != cpu_id {
            crate::println!("ferrite: smp: WARNING CPU {} (APIC {}) did not respond", cpu_id, apic_id);
        }
    }

    let online = online_cpus();
    let total = (nap + 1) as u32;
    let (mut p_cores, mut e_cores, mut uniform) = (0u32, 0u32, 0u32);
    let (mut p_mask, mut e_mask) = (0u64, 0u64);
    for i in 0..total as usize {
        let p = CPUS[i].load(Ordering::Acquire);
        if !p.is_null() {
            match unsafe { (*p).core_type } {
                0x40 => { p_cores += 1; p_mask |= 1u64 << i; }
                0x20 => { e_cores += 1; e_mask |= 1u64 << i; }
                _ => uniform += 1,
            }
        }
    }
    
    
    if uniform > 0 && p_cores == 0 && e_cores == 0 {
        if let Some(p_req) = crate::cmdline()
            .split(' ')
            .find_map(|a| a.strip_prefix("ferrite.hybrid="))
            .and_then(|s| s.parse::<usize>().ok())
        {
            if p_req > 0 && p_req < total as usize {
                uniform = 0;
                for i in 0..total as usize {
                    let p = CPUS[i].load(Ordering::Acquire);
                    if !p.is_null() {
                        if i < p_req {
                            unsafe { (*p).core_type = 0x40; }
                            p_cores += 1;
                            p_mask |= 1u64 << i;
                        } else {
                            unsafe { (*p).core_type = 0x20; }
                            e_cores += 1;
                            e_mask |= 1u64 << i;
                        }
                    }
                }
            }
        }
    }
    P_CORE_MASK.store(p_mask, Ordering::Release);
    E_CORE_MASK.store(e_mask, Ordering::Release);
    crate::println!(
        "ferrite: smp: {}/{} CPUs online ({} P-core, {} E-core, {} uniform, mwait={})",
        online, total, p_cores, e_cores, uniform, has_mwait()
    );
}
