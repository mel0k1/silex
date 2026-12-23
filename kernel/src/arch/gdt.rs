


use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use super::cpu;

pub const KCS: u16 = 0x10;
pub const KDS: u16 = 0x18;
pub const UCS32: u16 = 0x23;
pub const UDS: u16 = 0x2b;
pub const UCS: u16 = 0x33;
const TSS_SEL: u16 = 0x40;

pub const IST_STACK_SIZE: usize = 16384;

#[repr(C, packed)]
pub struct Tss {
    _r0: u32,
    pub rsp: [u64; 3],
    _r1: u32, /* 0x1c..0x1f reserved: must stay 4 bytes or the CPU reads IST stacks shifted +4 (non-canonical) */
    pub ist: [u64; 7],
    _r2: [u8; 14], /* 0x58..0x65 reserved, keeps iomap at 0x66 and size at 104 */
    iomap: u16,
}
const _: () = assert!(core::mem::size_of::<Tss>() == 104);

impl Tss {
    pub const fn new() -> Self {
        Self { _r0: 0, rsp: [0; 3], _r1: 0, ist: [0; 7], _r2: [0; 14], iomap: 104 }
    }
}



#[repr(C, align(64))]
pub struct PerCpu {
    pub self_ptr: u64,            
    pub kstack_top: u64,          
    pub user_rsp: u64,            
    pub current: u64,             
    pub cpu_id: u64,              
    pub apic_id: u32,             
    pub in_irq: AtomicU32,        
    pub core_type: u8,            
    pub need_resched: AtomicBool, 
    _pad: [u8; 6],
    
    pub idle: u64,                
    pub prev_drop: u64,           
    pub fpu_owner: u64,           
    pub base_owner: u64,          
    pub active_mm: u64,           
    pub slice_end: AtomicU64,
    pub timer_armed: AtomicU64,
    pub watchdog_ns: AtomicU64,
    // the three IST stack tops this CPU's TSS must use (the BSP fills them
    // in before the SIPI; each is its own 16 KiB allocation)
    pub ist_df_top: u64,
    pub ist_nmi_top: u64,
    pub ist_mc_top: u64,
    
    pub acct_user_ns: AtomicU64,
    pub acct_sys_ns: AtomicU64,
    pub acct_idle_ns: AtomicU64,
    pub acct_irq_ns: AtomicU64,
    pub acct_last_ns: AtomicU64,
    pub acct_state: AtomicU32,    
    pub acct_ctxt: AtomicU64,
    pub acct_intr: AtomicU64,
    #[cfg(feature = "lockdep")]
    pub atomic_depth: AtomicU32,  
    #[cfg(feature = "lockdep")]
    pub lock_stack: [(u16, usize); 16], 
    #[cfg(feature = "lockdep")]
    pub lock_depth: u8,
    pub pcid_gen: [u64; 64],      
    pub gdt: [u64; 10],
    pub tss: Tss,
}

impl PerCpu {
    pub const fn new() -> Self {
        Self {
            self_ptr: 0, kstack_top: 0, user_rsp: 0, current: 0, cpu_id: 0,
            apic_id: 0, in_irq: AtomicU32::new(0), core_type: 0,
            need_resched: AtomicBool::new(false), _pad: [0; 6],
            idle: 0, prev_drop: 0, fpu_owner: 0, base_owner: 0, active_mm: 0,
            slice_end: AtomicU64::new(u64::MAX), timer_armed: AtomicU64::new(u64::MAX),
            watchdog_ns: AtomicU64::new(0),
            ist_df_top: 0, ist_nmi_top: 0, ist_mc_top: 0,
            acct_user_ns: AtomicU64::new(0),
            acct_sys_ns: AtomicU64::new(0),
            acct_idle_ns: AtomicU64::new(0),
            acct_irq_ns: AtomicU64::new(0),
            acct_last_ns: AtomicU64::new(0),
            acct_state: AtomicU32::new(1),
            acct_ctxt: AtomicU64::new(0),
            acct_intr: AtomicU64::new(0),
            #[cfg(feature = "lockdep")]
            atomic_depth: AtomicU32::new(0),
            #[cfg(feature = "lockdep")]
            lock_stack: [(0, 0); 16],
            #[cfg(feature = "lockdep")]
            lock_depth: 0,
            pcid_gen: [0; 64],
            gdt: [0; 10], tss: Tss::new(),
        }
    }
}

static mut BSP: PerCpu = PerCpu::new();
static mut BSP_DF_STACK: [u8; IST_STACK_SIZE] = [0; IST_STACK_SIZE];
static mut BSP_NMI_STACK: [u8; IST_STACK_SIZE] = [0; IST_STACK_SIZE];
static mut BSP_MC_STACK: [u8; IST_STACK_SIZE] = [0; IST_STACK_SIZE];
static GS_READY: AtomicBool = AtomicBool::new(false);

#[inline(always)]
pub fn percpu() -> &'static mut PerCpu {
    let p: u64;
    unsafe { asm!("mov {}, gs:[0]", out(reg) p, options(nostack, preserves_flags, readonly)) };
    unsafe { &mut *(p as *mut PerCpu) }
}


#[inline(always)]
pub fn current_ptr() -> u64 {
    let p: u64;
    unsafe { asm!("mov {}, gs:[24]", out(reg) p, options(nostack, preserves_flags, readonly)) };
    p
}


#[inline(always)]
pub fn cpu_id() -> u32 {
    let id: u64;
    unsafe { asm!("mov {}, gs:[32]", out(reg) id, options(nostack, preserves_flags, readonly)) };
    id as u32
}


#[inline(always)]
pub fn need_resched() -> bool {
    let v: u8;
    unsafe { asm!("mov {}, gs:[49]", out(reg_byte) v, options(nostack, preserves_flags, readonly)) };
    v != 0
}


#[inline(always)]
pub fn gs_ready() -> bool {
    GS_READY.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn cpu_id_safe() -> u32 {
    if !GS_READY.load(Ordering::Relaxed) { return 0 }
    let id: u64;
    unsafe { asm!("mov {}, gs:[32]", out(reg) id, options(nostack, preserves_flags, readonly)) };
    id as u32
}

#[inline(always)]
pub fn in_irq() -> bool {
    if !GS_READY.load(Ordering::Relaxed) { return false }
    let n: u32;
    unsafe { asm!("mov {:e}, gs:[44]", out(reg) n, options(nostack, preserves_flags, readonly)) };
    n != 0
}

#[inline(always)]
pub fn irq_enter() {
    percpu().in_irq.fetch_add(1, Ordering::Relaxed);
}

#[inline(always)]
pub fn irq_exit() {
    percpu().in_irq.fetch_sub(1, Ordering::Relaxed);
}



pub unsafe fn init_percpu(pc: &mut PerCpu, cpu_id: u32, apic_id: u32, df_top: u64, nmi_top: u64, mc_top: u64) {
    unsafe {
        pc.self_ptr = pc as *mut _ as u64;
        pc.cpu_id = cpu_id as u64;
        pc.apic_id = apic_id;
        pc.in_irq.store(0, Ordering::Relaxed);
        let g = &mut pc.gdt;
        g[0] = 0;
        g[1] = 0x00cf9a000000ffff; 
        g[2] = 0x00af9a000000ffff; 
        g[3] = 0x00cf92000000ffff; 
        g[4] = 0x00cffa000000ffff; 
        g[5] = 0x00cff2000000ffff; 
        g[6] = 0x00affa000000ffff; 
        g[7] = 0;
        let tss = &pc.tss as *const Tss as u64;
        let lim = (core::mem::size_of::<Tss>() - 1) as u64;
        g[8] = (lim & 0xffff) | ((tss & 0xffffff) << 16) | (0x89 << 40) | ((tss >> 24) & 0xff) << 56;
        g[9] = tss >> 32;
        pc.tss.ist[0] = df_top;  
        pc.tss.ist[1] = nmi_top; 
        pc.tss.ist[2] = mc_top;  
        #[repr(C, packed)]
        struct Desc { lim: u16, base: u64 }
        let d = Desc { lim: (10 * 8 - 1) as u16, base: g.as_ptr() as u64 };
        asm!("lgdt [{}]", in(reg) &d, options(nostack));
        asm!(
            "push {cs}", "lea {t}, [rip + 2f]", "push {t}", "retfq", "2:",
            "mov ds, {ds:x}", "mov es, {ds:x}", "mov ss, {ds:x}",
            cs = in(reg) KCS as u64, t = out(reg) _, ds = in(reg) KDS as u64,
        );
        asm!("ltr {:x}", in(reg) TSS_SEL, options(nostack));
        
        asm!("mov fs, {0:x}", "mov gs, {0:x}", in(reg) 0u64, options(nostack));
        cpu::wrmsr(cpu::MSR_GS_BASE, pc as *mut _ as u64);
        cpu::wrmsr(cpu::MSR_KERNEL_GS_BASE, 0);
    }
}

pub fn init_bsp() {
    unsafe {
        let pc = &mut *core::ptr::addr_of_mut!(BSP);
        let df_top = core::ptr::addr_of!(BSP_DF_STACK) as u64 + IST_STACK_SIZE as u64;
        let nmi_top = core::ptr::addr_of!(BSP_NMI_STACK) as u64 + IST_STACK_SIZE as u64;
        let mc_top = core::ptr::addr_of!(BSP_MC_STACK) as u64 + IST_STACK_SIZE as u64;
        init_percpu(pc, 0, 0, df_top, nmi_top, mc_top);
        GS_READY.store(true, Ordering::Release);
    }
}

pub fn bsp_percpu_ptr() -> *mut PerCpu { core::ptr::addr_of_mut!(BSP) }

pub fn set_kernel_stack(top: u64) {
    let pc = percpu();
    pc.kstack_top = top;
    pc.tss.rsp[0] = top;
}
