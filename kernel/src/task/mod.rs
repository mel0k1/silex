
pub mod sched;
pub mod wait;
pub mod signal;
pub mod exec;
pub mod process;
pub mod ptrace;
pub mod futex;
pub mod kthread;


pub const SW_SECCOMP: u8 = 1 << 0;
pub const SW_PTRACE_SYSCALL: u8 = 1 << 1;
pub const SW_PTRACE_SINGLESTEP: u8 = 1 << 2;
pub const SW_KSTRACE: u8 = 1 << 3;

use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};
use crate::arch::{cpu, gdt};
use crate::arch::trap::TrapFrame;
use crate::fs::{FdTable, Inode};
use crate::mm::{frame, p2v, vm::Mm};
use crate::sync::{LazyBrRwLock, SpinLock};
use signal::SigInfo;
use wait::WaitQueue;

#[cfg(feature = "nvidia")]
pub const KSTACK_ORDER: usize = 4; 
#[cfg(not(feature = "nvidia"))]
pub const KSTACK_ORDER: usize = 2; 
pub const KSTACK_SIZE: u64 = 4096 << KSTACK_ORDER;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum State { New = 0, Runnable = 1, Running = 2, Sleeping = 3, Stopped = 4, Dead = 5 }






pub const ON_CPU_OFF: u8 = 0;
pub const ON_CPU_ON: u8 = 1;
pub const ON_CPU_WAKE_PENDING: u8 = 2;

#[inline(always)]
pub const fn pack_sched(s: State, oc: u8) -> u32 { (s as u32) | ((oc as u32) << 8) }
#[inline(always)]
pub fn unpack_sched(v: u32) -> (State, u8) {
    let s = unsafe { core::mem::transmute::<u32, State>(v & 0xff) };
    (s, ((v >> 8) & 0xff) as u8)
}


pub const XSAVE_MAX: usize = 1024;
#[repr(C, align(64))]
#[derive(Clone)]
pub struct FpuArea(pub [u8; XSAVE_MAX]);
impl FpuArea {
    
    
    pub fn initial() -> Self {
        let mut a = FpuArea([0; XSAVE_MAX]);
        a.0[0..2].copy_from_slice(&0x37fu16.to_le_bytes());
        a.0[24..28].copy_from_slice(&0x1f80u32.to_le_bytes());
        a.0[28..32].copy_from_slice(&0xffffu32.to_le_bytes());
        a
    }
    
    pub unsafe fn write_initial(dst: *mut Self) {
        unsafe {
            let p = dst as *mut u8;
            core::ptr::write_bytes(p, 0, XSAVE_MAX);
            core::ptr::copy_nonoverlapping(&0x37fu16.to_le_bytes()[0], p, 2);
            core::ptr::copy_nonoverlapping(&0x1f80u32.to_le_bytes()[0], p.add(24), 4);
            core::ptr::copy_nonoverlapping(&0xffffu32.to_le_bytes()[0], p.add(28), 4);
        }
    }
}




#[repr(C, align(2))]
pub struct UserFlags {
    pub sig_hint: AtomicBool,
    pub need_fpu: AtomicBool,
}
impl UserFlags {
    pub const fn new() -> Self {
        Self { sig_hint: AtomicBool::new(false), need_fpu: AtomicBool::new(false) }
    }
    #[inline(always)]
    pub fn any(&self) -> bool {
        let p = self as *const Self as *const AtomicU16;
        unsafe { (*p).load(Ordering::Acquire) != 0 }
    }
}

static XSAVE_SIZE: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(512);
pub const XCR0: u64 = 0b111;
// true when the CPU tracks YMM state and XCR0 bit 2 is enabled
pub static HAS_AVX_STATE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub fn xsave_size() -> usize { XSAVE_SIZE.load(Ordering::Relaxed) }

pub fn fpu_init() {
    // XCR0 may only contain state the CPU actually tracks: on v2 CPUs
    // without AVX (pre-Westmere) bit 2 makes xsetbv #GP. Gate it on CPUID
    // so the whole kernel stays honest on the x86-64-v2 floor (Ivy Bridge).
    let (_, _, ecx1, _) = cpu::cpuid(1, 0);
    let mut xcr0: u64 = 0b11; // x87 + SSE state, supported by all xsave CPUs
    if ecx1 & (1 << 26) != 0 && ecx1 & (1 << 28) != 0 {
        xcr0 = XCR0;
        HAS_AVX_STATE.store(true, core::sync::atomic::Ordering::Relaxed);
    }
    unsafe {
        cpu::write_cr4(cpu::read_cr4() | (1 << 18));
        core::arch::asm!("xsetbv", in("ecx") 0u32, in("eax") xcr0 as u32, in("edx") (xcr0 >> 32) as u32, options(nostack));
    }
    let (_, ebx, _, _) = cpu::cpuid(0xd, 0);
    assert!(ebx as usize <= XSAVE_MAX);
    XSAVE_SIZE.store(ebx as usize, Ordering::Relaxed);
}

pub struct FsCtx {
    pub cwd: Arc<dyn Inode>,
    pub cwd_path: Vec<u8>,
    pub root: Arc<dyn Inode>,
    pub root_path: Vec<u8>,
    pub chrooted: AtomicBool,
    pub umask: u32,
}

impl FsCtx {
    pub fn new_root(root: Arc<dyn Inode>) -> Self {
        Self {
            cwd: root.clone(),
            cwd_path: b"/".to_vec(),
            root,
            root_path: b"/".to_vec(),
            chrooted: AtomicBool::new(false),
            umask: 0o022,
        }
    }
    pub fn clone_ctx(&self) -> Self {
        Self {
            cwd: self.cwd.clone(),
            cwd_path: self.cwd_path.clone(),
            root: self.root.clone(),
            root_path: self.root_path.clone(),
            chrooted: AtomicBool::new(self.chrooted.load(Ordering::Acquire)),
            umask: self.umask,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Creds {
    
    pub uid: u32,
    pub euid: u32,
    pub suid: u32,
    pub gid: u32,
    pub egid: u32,
    pub sgid: u32,
    pub cap_effective: u64,
    pub cap_permitted: u64,
    pub cap_inheritable: u64,
    pub cap_bounding: u64,
    pub keepcaps: bool,
}

impl Default for Creds {
    fn default() -> Self {
        Self {
            uid: 0,
            euid: 0,
            suid: 0,
            gid: 0,
            egid: 0,
            sgid: 0,
            cap_effective: crate::ns::CAP_FULL_SET,
            cap_permitted: crate::ns::CAP_FULL_SET,
            cap_inheritable: 0,
            cap_bounding: crate::ns::CAP_FULL_SET,
            keepcaps: false,
        }
    }
}

pub struct ThreadSig {
    pub mask: u64,
    pub pending: u64,
    
    
    last_info: (u32, SigInfo),
    extra_info: Vec<(u32, SigInfo)>,
    pub rt_queue: Vec<(u32, SigInfo)>,
    pub altstack: (u64, u64, i32), 
    pub saved_mask: Option<u64>,   
}

impl ThreadSig {
    pub const fn new() -> Self {
        Self {
            mask: 0,
            pending: 0,
            last_info: (0, SigInfo { signo: 0, errno: 0, code: 0, pid: 0, uid: 0, status: 0, addr: 0, value: 0, timerid: 0, overrun: 0, syscall: 0, arch: 0 }),
            extra_info: Vec::new(),
            rt_queue: Vec::new(),
            altstack: (0, 0, 2),
            saved_mask: None,
        }
    }
    #[inline]
    pub fn set_info(&mut self, sig: u32, si: SigInfo) {
        if self.last_info.0 == 0 || self.last_info.0 == sig {
            self.last_info = (sig, si);
            return;
        }
        if let Some((_, slot)) = self.extra_info.iter_mut().find(|(s, _)| *s == sig) {
            *slot = si;
        } else {
            self.extra_info.push((sig, si));
        }
    }
    #[inline]
    pub fn take_info(&mut self, sig: u32) -> SigInfo {
        if self.last_info.0 == sig {
            self.last_info.0 = 0;
            return self.last_info.1;
        }
        if let Some(i) = self.extra_info.iter().position(|(s, _)| *s == sig) {
            return self.extra_info.swap_remove(i).1;
        }
        SigInfo { signo: sig as i32, ..Default::default() }
    }
}

pub struct Task {
    
    pub tid: i32,
    
    pub vtid: i32,
    
    pub ns_tids: Option<alloc::boxed::Box<[(Arc<crate::ns::PidNs>, i32)]>>,
    kstack: usize,
    pub ctx_rsp: UnsafeCell<u64>,
    
    
    pub(crate) sched_state: AtomicU32,
    pub running_cpu: AtomicI32,
    pub last_cpu: AtomicU32,
    pub cpu_affinity: AtomicU64,
    pub proc: Arc<process::Process>,
    pub mm: SpinLock<Arc<Mm>>,
    pml4: AtomicU64,
    mm_ptr: AtomicPtr<Mm>,
    pub files: SpinLock<Arc<LazyBrRwLock<FdTable>>>,
    files_ptr: AtomicPtr<LazyBrRwLock<FdTable>>,
    
    
    pub files_shared: AtomicBool,
    
    pub fs_shared: AtomicBool,
    
    pub custom_vfs: AtomicBool,
    
    
    pub syscall_work: AtomicU8,
    
    pub seccomp_mode: AtomicU8,
    
    pub no_new_privs: AtomicBool,
    
    
    
    pub seccomp: SpinLock<Option<Arc<crate::seccomp::SeccompFilter>>>,
    pub seccomp_head: AtomicPtr<crate::seccomp::SeccompFilter>,
    
    pub tracer_tid: AtomicI32,
    
    pub ptrace: SpinLock<Option<alloc::boxed::Box<ptrace::PtraceState>>>,
    pub ptrace_wq: WaitQueue,
    
    pub ns: SpinLock<Arc<crate::ns::NsProxy>>,
    
    pub user_flags: UserFlags,
    
    
    pub exec_killed: AtomicBool,
    pub fs: SpinLock<Arc<SpinLock<FsCtx>>>,
    pub sig: SpinLock<ThreadSig>,
    pub fpu: UnsafeCell<MaybeUninit<FpuArea>>,
    pub fs_base: AtomicU64,
    pub gs_base: AtomicU64,
    pub clear_child_tid: AtomicU64,
    pub robust_list: AtomicU64,
    pub vfork_done: SpinLock<Option<Arc<(WaitQueue, AtomicU32)>>>,
    pub comm: SpinLock<[u8; 16]>,
    pub exit_code: AtomicI32,
    pub start_time: u64,
    pub utime_ns: AtomicU64,
    pub stime_ns: AtomicU64,
    
    pub stime_tsc: AtomicU64,
    
    pub kenter_tsc: AtomicU64,
    
    pub in_kernel: AtomicBool,
    pub minflt: AtomicU64,
    pub majflt: AtomicU64,
    pub nvcsw: AtomicU64,
    pub nivcsw: AtomicU64,
    pub last_sched_in: AtomicU64,
    pub vruntime: AtomicU64,
    
    
    pub vlag: core::sync::atomic::AtomicI64,
    
    pub sched_policy: AtomicU8,
    
    pub rt_prio: AtomicU8,
    
    pub reset_on_fork: AtomicBool,
    
    pub rt_period_start: AtomicU64,
    pub rt_runtime_ns: AtomicU64,
}
unsafe impl Sync for Task {}
unsafe impl Send for Task {}

static TASKS: SpinLock<BTreeMap<i32, Weak<Task>>> = SpinLock::new(BTreeMap::new());
static NEXT_TID: AtomicI32 = AtomicI32::new(1);

pub fn alloc_tid() -> i32 { NEXT_TID.fetch_add(1, Ordering::Relaxed) }
pub fn find_task(tid: i32) -> Option<Arc<Task>> { TASKS.lock().get(&tid).and_then(|w| w.upgrade()) }
pub fn all_tids() -> Vec<i32> { TASKS.lock().keys().copied().collect() }

impl Task {
    pub fn new(tid: i32, proc: Arc<process::Process>, mm: Arc<Mm>, files: Arc<LazyBrRwLock<FdTable>>, fs: Arc<SpinLock<FsCtx>>) -> Arc<Task> {
        let t = Self::new_uninit_fpu_ns(tid, tid, None, proc, mm, files, fs, crate::ns::init_nsproxy().clone());
        unsafe { FpuArea::write_initial(t.fpu_ptr()); }
        t
    }
    
    
    pub fn new_uninit_fpu_ns(
        tid: i32,
        vtid: i32,
        ns_tids: Option<alloc::boxed::Box<[(Arc<crate::ns::PidNs>, i32)]>>,
        proc: Arc<process::Process>,
        mm: Arc<Mm>,
        files: Arc<LazyBrRwLock<FdTable>>,
        fs: Arc<SpinLock<FsCtx>>,
        ns: Arc<crate::ns::NsProxy>,
    ) -> Arc<Task> {
        let Some(kstack) = frame::alloc_kstack(KSTACK_ORDER) else { panic!("kstack allocation failed") };
        let pml4 = mm.cr3();
        let mm_ptr = AtomicPtr::new(Arc::as_ptr(&mm) as *mut Mm);
        let files_ptr = AtomicPtr::new(Arc::as_ptr(&files) as *mut LazyBrRwLock<FdTable>);
        let custom_vfs = !ns.mnt_ns.is_init || fs.lock().chrooted.load(Ordering::Acquire);
        let init_sw = if crate::syscall::STRACE.load(Ordering::Relaxed) { SW_KSTRACE } else { 0 };
        let now = crate::time::now();
        let t = Arc::new(Task {
            tid, vtid, ns_tids, kstack, ctx_rsp: UnsafeCell::new(0),
            sched_state: AtomicU32::new(pack_sched(State::New, ON_CPU_OFF)),
            running_cpu: AtomicI32::new(-1),
            last_cpu: AtomicU32::new(0), cpu_affinity: AtomicU64::new(u64::MAX),
            proc, mm: SpinLock::new(mm), pml4: AtomicU64::new(pml4), mm_ptr,
            files: SpinLock::new(files), files_ptr, files_shared: AtomicBool::new(false),
            fs_shared: AtomicBool::new(false), custom_vfs: AtomicBool::new(custom_vfs),
            syscall_work: AtomicU8::new(init_sw),
            seccomp_mode: AtomicU8::new(0), no_new_privs: AtomicBool::new(false),
            seccomp: SpinLock::new(None), seccomp_head: AtomicPtr::new(core::ptr::null_mut()),
            tracer_tid: AtomicI32::new(0),
            ptrace: SpinLock::new(None),
            ptrace_wq: WaitQueue::new(),
            ns: SpinLock::new(ns),
            user_flags: UserFlags::new(), exec_killed: AtomicBool::new(false), fs: SpinLock::new(fs),
            sig: SpinLock::new(ThreadSig::new()),
            fpu: UnsafeCell::new(MaybeUninit::uninit()),
            fs_base: AtomicU64::new(0), gs_base: AtomicU64::new(0),
            clear_child_tid: AtomicU64::new(0), robust_list: AtomicU64::new(0),
            vfork_done: SpinLock::new(None), comm: SpinLock::new([0; 16]),
            exit_code: AtomicI32::new(0), start_time: now, utime_ns: AtomicU64::new(0),
            stime_ns: AtomicU64::new(0),
            stime_tsc: AtomicU64::new(0),
            kenter_tsc: AtomicU64::new(0),
            in_kernel: AtomicBool::new(false),
            minflt: AtomicU64::new(0),
            majflt: AtomicU64::new(0),
            nvcsw: AtomicU64::new(0),
            nivcsw: AtomicU64::new(0),
            last_sched_in: AtomicU64::new(now),
            vruntime: AtomicU64::new(sched::min_vruntime()),
            vlag: core::sync::atomic::AtomicI64::new(0),
            sched_policy: AtomicU8::new(sched::SCHED_OTHER),
            rt_prio: AtomicU8::new(0),
            reset_on_fork: AtomicBool::new(false),
            rt_period_start: AtomicU64::new(0),
            rt_runtime_ns: AtomicU64::new(0),
        });
        if tid != 0 {
            TASKS.lock().insert(tid, Arc::downgrade(&t));
            if let Some(ref chain) = t.ns_tids {
                for (pns, local) in chain.iter() {
                    pns.register_task(*local, &t);
                }
            }
        }
        t
    }
    #[inline(always)] pub fn fpu_ptr(&self) -> *mut FpuArea { self.fpu.get() as *mut FpuArea }
    #[inline(always)] pub fn need_fpu_load(&self) -> bool { self.user_flags.need_fpu.load(Ordering::Relaxed) }
    #[inline(always)] pub fn set_need_fpu(&self) { self.user_flags.need_fpu.store(true, Ordering::Release); }
    #[inline(always)] pub fn clear_need_fpu(&self) { self.user_flags.need_fpu.store(false, Ordering::Release); }

    #[inline] pub fn state(&self) -> State { unpack_sched(self.sched_state.load(Ordering::Acquire)).0 }
    #[inline] pub fn set_state(&self, s: State) {
        let mut cur = self.sched_state.load(Ordering::Relaxed);
        loop {
            let next = (cur & !0xff) | (s as u32);
            match self.sched_state.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Relaxed) {
                Ok(_) => return,
                Err(v) => cur = v,
            }
        }
    }
    
    
    #[inline] pub fn finish_wait(&self) {
        let mut cur = self.sched_state.load(Ordering::Relaxed);
        loop {
            let oc = ((cur >> 8) & 0xff) as u8;
            let next_oc = if oc == ON_CPU_WAKE_PENDING { ON_CPU_ON } else { oc };
            let next = pack_sched(State::Running, next_oc);
            match self.sched_state.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Relaxed) {
                Ok(_) => return,
                Err(v) => cur = v,
            }
        }
    }
    #[inline] pub fn kstack_top(&self) -> u64 { p2v((self.kstack as u64) << 12) + KSTACK_SIZE }
    
    #[inline] pub fn frame(&self) -> &mut TrapFrame {
        unsafe { &mut *((self.kstack_top() - core::mem::size_of::<TrapFrame>() as u64) as *mut TrapFrame) }
    }
    #[inline] pub fn mm(&self) -> Arc<Mm> { self.mm.lock().clone() }
    #[inline] pub fn mm_pml4(&self) -> u64 { self.pml4.load(Ordering::Relaxed) }
    pub fn set_mm(&self, mm: Arc<Mm>) -> Arc<Mm> {
        self.pml4.store(mm.cr3(), Ordering::Relaxed);
        let mut g = self.mm.lock();
        self.mm_ptr.store(Arc::as_ptr(&mm) as *mut Mm, Ordering::Release);
        core::mem::replace(&mut *g, mm)
    }
    
    
    
    #[inline] pub fn mm_ref(&self) -> &Mm { unsafe { &*self.mm_ptr.load(Ordering::Acquire) } }
    pub fn files(&self) -> Arc<LazyBrRwLock<FdTable>> { self.files.lock().clone() }
    
    #[inline] pub fn fdt(&self) -> &LazyBrRwLock<FdTable> { unsafe { &*self.files_ptr.load(Ordering::Acquire) } }
    
    
    #[inline(always)]
    pub fn with_fdt_fast<R>(&self, f: impl FnOnce(&FdTable) -> R) -> R {
        if !self.files_shared.load(Ordering::Acquire) {
            
            
            let tbl = unsafe { &*self.fdt().data_ptr() };
            return f(tbl);
        }
        let g = self.fdt().read();
        f(&g)
    }
    pub fn set_files(&self, f: Arc<LazyBrRwLock<FdTable>>) -> Arc<LazyBrRwLock<FdTable>> {
        let mut g = self.files.lock();
        self.files_ptr.store(Arc::as_ptr(&f) as *mut _, Ordering::Release);
        core::mem::replace(&mut *g, f)
    }
    pub fn cwd(&self) -> (Arc<dyn Inode>, Vec<u8>) { let f = self.fs.lock().clone(); let g = f.lock(); (g.cwd.clone(), g.cwd_path.clone()) }
    #[inline]
    pub fn cwd_inode(&self) -> Arc<dyn Inode> { let f = self.fs.lock().clone(); let g = f.lock(); g.cwd.clone() }
    pub fn root(&self) -> (Arc<dyn Inode>, Vec<u8>) { let f = self.fs.lock().clone(); let g = f.lock(); (g.root.clone(), g.root_path.clone()) }
    pub fn ns(&self) -> Arc<crate::ns::NsProxy> { self.ns.lock().clone() }
    
    #[inline(always)]
    pub fn has_custom_vfs(&self) -> bool {
        self.custom_vfs.load(Ordering::Relaxed)
            || (self.fs_shared.load(Ordering::Relaxed) && self.fs.lock().lock().chrooted.load(Ordering::Relaxed))
    }
    pub fn umask(&self) -> u32 { self.fs.lock().lock().umask }
    pub fn pid(&self) -> i32 { self.proc.pid }
    pub fn tid_in_ns(&self, ns: &Arc<crate::ns::PidNs>) -> i32 {
        if ns.is_init {
            return self.tid;
        }
        if let Some(ref chain) = self.ns_tids {
            for (pns, local) in chain.iter() {
                if Arc::ptr_eq(pns, ns) {
                    return *local;
                }
            }
        }
        0
    }
    
    pub fn cpu_time_ns(&self) -> u64 {
        let base = self.utime_ns.load(Ordering::Relaxed);
        if self.state() == State::Running {
            let last = self.last_sched_in.load(Ordering::Relaxed);
            base.saturating_add(crate::time::now().saturating_sub(last))
        } else {
            base
        }
    }

    
    
    #[inline(always)]
    pub fn enter_kernel_acct(&self) {
        if self.kenter_tsc.load(Ordering::Relaxed) == 0 {
            self.in_kernel.store(true, Ordering::Relaxed);
            self.kenter_tsc.store(crate::arch::cpu::rdtsc().max(1), Ordering::Relaxed);
        }
    }

    
    #[inline(always)]
    pub fn exit_kernel_acct(&self) {
        let t0 = self.kenter_tsc.load(Ordering::Relaxed);
        if t0 != 0 {
            let dt = crate::arch::cpu::rdtsc().saturating_sub(t0);
            let prev = self.stime_tsc.load(Ordering::Relaxed);
            self.stime_tsc.store(prev.wrapping_add(dt), Ordering::Relaxed);
            self.kenter_tsc.store(0, Ordering::Relaxed);
            self.in_kernel.store(false, Ordering::Relaxed);
        }
    }

    
    pub fn split_times_ns(&self) -> (u64, u64) {
        let total = self.cpu_time_ns();
        let mut st_ticks = self.stime_tsc.load(Ordering::Relaxed);
        if self.state() == State::Running {
            let kt0 = self.kenter_tsc.load(Ordering::Relaxed);
            if kt0 != 0 {
                st_ticks = st_ticks.wrapping_add(crate::arch::cpu::rdtsc().saturating_sub(kt0));
            }
        }
        let sys = crate::time::tsc_to_ns(st_ticks).min(total);
        (total.saturating_sub(sys), sys)
    }

    
    
    #[inline]
    pub fn active_rt_prio(&self, now_ns: u64) -> u8 {
        let p = self.rt_prio.load(Ordering::Relaxed);
        if p == 0 { return 0 }
        let start = self.rt_period_start.load(Ordering::Relaxed);
        if start != 0 && now_ns.saturating_sub(start) < sched::RT_PERIOD_NS
            && self.rt_runtime_ns.load(Ordering::Relaxed) >= sched::RT_RUNTIME_LIMIT_NS
        {
            return 0;
        }
        p
    }

    #[inline]
    pub fn is_idle_policy(&self) -> bool {
        self.sched_policy.load(Ordering::Relaxed) == sched::SCHED_IDLE
    }

    
    
    pub fn prime(&self, frame: &TrapFrame) {
        *self.frame() = *frame;
        let top = self.kstack_top() - core::mem::size_of::<TrapFrame>() as u64;
        let sp = top - 8 * 7;
        unsafe {
            let s = sp as *mut u64;
            for i in 0..6 { *s.add(i) = 0; }
            *s.add(6) = sched::task_entry as *const () as usize as u64;
            *self.ctx_rsp.get() = sp;
        }
    }

    
    
    pub fn prime_kthread(&self, entry: extern "C" fn(u64) -> !, arg: u64) {
        let top = self.kstack_top() - 16; 
        let sp = top - 8 * 7;
        unsafe {
            let s = sp as *mut u64;
            *s.add(0) = 0; 
            *s.add(1) = 0; 
            *s.add(2) = 0; 
            *s.add(3) = entry as *const () as usize as u64; 
            *s.add(4) = arg; 
            *s.add(5) = 0; 
            *s.add(6) = sched::kthread_trampoline as *const () as usize as u64;
            *self.ctx_rsp.get() = sp;
        }
    }

    
    pub fn save_bases(&self) {
        let irq = cpu::irq_save();
        if sched::is_base_owner(self) {
            let (fsb, gsb): (u64, u64);
            unsafe { core::arch::asm!("rdfsbase {f}", "swapgs", "rdgsbase {g}", "swapgs", f = out(reg) fsb, g = out(reg) gsb, options(nostack, nomem)) };
            self.fs_base.store(fsb, Ordering::Relaxed);
            self.gs_base.store(gsb, Ordering::Relaxed);
        }
        cpu::irq_restore(irq);
    }
    pub fn restore_bases(&self) {
        let (fsb, gsb) = (self.fs_base.load(Ordering::Relaxed), self.gs_base.load(Ordering::Relaxed));
        let irq = cpu::irq_save();
        unsafe { core::arch::asm!("wrfsbase {f}", "swapgs", "wrgsbase {g}", "swapgs", f = in(reg) fsb, g = in(reg) gsb, options(nostack, nomem)) };
        sched::set_base_owner_noirq(self);
        cpu::irq_restore(irq);
    }
    pub fn save_user_state(&self) {
        let irq = cpu::irq_save();
        unsafe {
            if sched::is_fpu_owner(self) {
                core::arch::asm!("xsaveopt64 [{}]", in(reg) self.fpu_ptr(), in("eax") XCR0 as u32, in("edx") 0u32, options(nostack));
            }
            if sched::is_base_owner(self) {
                let (fsb, gsb): (u64, u64);
                core::arch::asm!("rdfsbase {f}", "swapgs", "rdgsbase {g}", "swapgs", f = out(reg) fsb, g = out(reg) gsb, options(nostack, nomem));
                self.fs_base.store(fsb, Ordering::Relaxed);
                self.gs_base.store(gsb, Ordering::Relaxed);
            }
        }
        cpu::irq_restore(irq);
    }
    pub fn restore_user_state(&self) {
        let irq = cpu::irq_save();
        sched::claim_fpu_from(self, self.fpu_ptr());
        let (fsb, gsb) = (self.fs_base.load(Ordering::Relaxed), self.gs_base.load(Ordering::Relaxed));
        unsafe {
            core::arch::asm!("wrfsbase {f}", "swapgs", "wrgsbase {g}", "swapgs", f = in(reg) fsb, g = in(reg) gsb, options(nostack, nomem));
        }
        sched::set_base_owner_noirq(self);
        cpu::irq_restore(irq);
    }
    
    
    #[inline]
    pub fn save_fpu_into(&self, dst: &mut FpuArea) {
        let irq = cpu::irq_save();
        unsafe {
            if sched::is_fpu_owner(self) {
                core::arch::asm!("xsave64 [{}]", in(reg) dst as *mut FpuArea, in("eax") XCR0 as u32, in("edx") 0u32, options(nostack));
            } else {
                core::ptr::copy_nonoverlapping(self.fpu_ptr(), dst as *mut FpuArea, 1);
            }
        }
        cpu::irq_restore(irq);
    }
    
    #[inline]
    pub fn restore_fpu_from(&self, src: &FpuArea) {
        sched::claim_fpu_from(self, src as *const FpuArea);
    }
    
    #[inline]
    pub fn reset_fpu_live(&self) {
        static INIT_FPU: FpuArea = {
            let mut a = [0u8; XSAVE_MAX];
            a[0] = 0x7f; a[1] = 0x03;
            a[24] = 0x80; a[25] = 0x1f;
            a[28] = 0xff; a[29] = 0xff;
            FpuArea(a)
        };
        self.restore_fpu_from(&INIT_FPU);
    }

    #[inline]
    pub fn signal_pending(&self) -> bool {
        if !self.user_flags.sig_hint.load(Ordering::Acquire) { return false }
        let s = self.sig.lock();
        let shared = self.proc.shared_pending.load(Ordering::Acquire);
        let r = (s.pending | shared) & (!s.mask | signal::UNBLOCKABLE) != 0;
        if !r {
            if self.tracer_tid.load(Ordering::Acquire) != 0 {
                drop(s);
                if self.ptrace.lock().as_ref().map(|p| p.interrupt_pending).unwrap_or(false) {
                    return true;
                }
                let s = self.sig.lock();
                self.user_flags.sig_hint.store(false, Ordering::Release);
                if self.proc.shared_pending.load(Ordering::Acquire) & !s.mask != 0 {
                    self.user_flags.sig_hint.store(true, Ordering::Release);
                    return true;
                }
                return false;
            }
            self.user_flags.sig_hint.store(false, Ordering::Release);
            
            if self.proc.shared_pending.load(Ordering::Acquire) & !s.mask != 0 {
                self.user_flags.sig_hint.store(true, Ordering::Release);
                return true;
            }
        }
        r
    }
    #[inline] pub fn kick_signals(&self) { self.user_flags.sig_hint.store(true, Ordering::Release); }
    #[inline]
    pub fn set_seccomp_mode(&self, mode: u8) {
        self.seccomp_mode.store(mode, Ordering::Release);
        if mode != 0 {
            self.syscall_work.fetch_or(SW_SECCOMP, Ordering::Release);
        }
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        frame::free_kstack(self.kstack, KSTACK_ORDER);
        if let Some(ref chain) = self.ns_tids {
            for (pns, local) in chain.iter() {
                pns.unregister_task(*local);
            }
        }
        let mut t = TASKS.lock();
        if t.get(&self.tid).map(|w| w.strong_count() == 0).unwrap_or(false) { t.remove(&self.tid); }
    }
}

#[inline(always)]
pub fn current() -> &'static Task { unsafe { &*(gdt::current_ptr() as *const Task) } }
pub fn current_arc() -> Arc<Task> {
    let p = gdt::current_ptr() as *const Task;
    unsafe { Arc::increment_strong_count(p); Arc::from_raw(p) }
}




#[inline(always)]
pub fn exit_to_user_fast(f: &mut TrapFrame, irqs_enabled: bool, may_restart: bool) {
    if irqs_enabled { cpu::irq_disable(); }
    if crate::inet::pending() || sched::need_resched() || current().user_flags.any() || may_restart {
        exit_to_user_slow(f);
    }
    current().exit_kernel_acct();
}


pub fn exit_to_user(f: &mut TrapFrame) {
    exit_to_user_slow(f);
    current().exit_kernel_acct();
}

#[cold]
#[inline(never)]
fn exit_to_user_slow(f: &mut TrapFrame) {
    loop {
        if crate::inet::pending() { cpu::irq_enable(); crate::inet::softirq(); }
        cpu::irq_disable();
        if sched::need_resched() {
            cpu::irq_enable();
            crate::prof::add(crate::prof::P::Preempt, 0);
            sched::schedule();
            continue;
        }
        let cur = current();
        if cur.tracer_tid.load(Ordering::Relaxed) != 0 {
            cpu::irq_enable();
            let cur_arc = current_arc();
            if ptrace::check_pending_interrupt(&cur_arc, f) { continue }
            cpu::irq_disable();
        }
        if cur.signal_pending() {
            cpu::irq_enable();
            if signal::deliver(f) { continue }
            cpu::irq_disable();
        }
        if cur.need_fpu_load() {
            sched::load_fpu_noirq(cur);
        }
        break;
    }
    
    if f.vector == u64::MAX {
        let r = f.rax as i64;
        if r <= -512 && r >= -516 { f.rax = f.err; f.rip -= 2; f.vector = 0; }
    }
}
