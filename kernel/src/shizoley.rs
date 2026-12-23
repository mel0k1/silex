use crate::println;
use crate::sync::SpinLock;
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use x86_64::registers::control::{Cr0, Cr3, Cr4};
use x86_64::registers::model_specific::Msr;
use x86_64::structures::paging::{PhysFrame, Size4KiB};
use x86_64::VirtAddr;
const IA32_FEATURE_CONTROL: u32 = 0x3A;
const IA32_VMX_BASIC: u32 = 0x480;
const IA32_VMX_PIN: u32 = 0x481;
const IA32_VMX_PROC: u32 = 0x482;
const IA32_VMX_EXIT: u32 = 0x483;
const IA32_VMX_ENTRY: u32 = 0x484;
const IA32_VMX_CR0_FIXED0: u32 = 0x486;
const IA32_VMX_CR0_FIXED1: u32 = 0x487;
const IA32_VMX_CR4_FIXED0: u32 = 0x488;
const IA32_VMX_CR4_FIXED1: u32 = 0x489;
const IA32_VMX_TRUE_PIN: u32 = 0x48D;
const IA32_VMX_TRUE_PROC: u32 = 0x48E;
const IA32_VMX_TRUE_EXIT: u32 = 0x48F;
const IA32_VMX_TRUE_ENTRY: u32 = 0x490;
const IA32_VMX_PROC2: u32 = 0x48B;
const IA32_VMX_EPT_VPID_CAP: u32 = 0x48C;
const IA32_VMX_MISC: u32 = 0x485;
const EPTVPID_VPID: u64 = 1 << 32;
const EPTVPID_VPID_ALL: u64 = 1 << 42;
const EPTVPID_INVEPT_ALL: u64 = 1 << 26;
const EPTVPID_EPT2M: u64 = 1 << 16;
const IDX_RAX: usize = 0;
const IDX_RCX: usize = 2;
const IDX_RDX: usize = 3;
const GUEST_ES_SEL: u64 = 0x0800;
const GUEST_CS_SEL: u64 = 0x0802;
const GUEST_SS_SEL: u64 = 0x0804;
const GUEST_DS_SEL: u64 = 0x0806;
const GUEST_FS_SEL: u64 = 0x0808;
const GUEST_GS_SEL: u64 = 0x080A;
const GUEST_LDTR_SEL: u64 = 0x080C;
const GUEST_TR_SEL: u64 = 0x080E;
const GUEST_CR0: u64 = 0x6800;
const GUEST_CR3: u64 = 0x6802;
const GUEST_CR4: u64 = 0x6804;
const HOST_ES_SEL: u64 = 0x0C00;
const HOST_CS_SEL: u64 = 0x0C02;
const HOST_SS_SEL: u64 = 0x0C04;
const HOST_DS_SEL: u64 = 0x0C06;
const HOST_FS_SEL: u64 = 0x0C08;
const HOST_GS_SEL: u64 = 0x0C0A;
const HOST_TR_SEL: u64 = 0x0C0E;
const GUEST_ES_LIMIT: u64 = 0x4800;
const GUEST_CS_LIMIT: u64 = 0x4802;
const GUEST_SS_LIMIT: u64 = 0x4804;
const GUEST_DS_LIMIT: u64 = 0x4806;
const GUEST_FS_LIMIT: u64 = 0x4808;
const GUEST_GS_LIMIT: u64 = 0x480A;
const GUEST_LDTR_LIMIT: u64 = 0x480C;
const GUEST_TR_LIMIT: u64 = 0x480E;
const GUEST_GDTR_LIMIT: u64 = 0x4810;
const GUEST_IDTR_LIMIT: u64 = 0x4812;
const GUEST_ES_AR: u64 = 0x4814;
const GUEST_CS_AR: u64 = 0x4816;
const GUEST_SS_AR: u64 = 0x4818;
const GUEST_DS_AR: u64 = 0x481A;
const GUEST_FS_AR: u64 = 0x481C;
const GUEST_GS_AR: u64 = 0x481E;
const GUEST_LDTR_AR: u64 = 0x4820;
const GUEST_TR_AR: u64 = 0x4822;
const GUEST_INTERRUPTIBILITY: u64 = 0x4824;
const GUEST_ACTIVITY_STATE: u64 = 0x4826;
const GUEST_SYSENTER_CS: u64 = 0x482A;
const VM_INSTRUCTION_ERROR: u64 = 0x4400;
const VM_EXIT_REASON: u64 = 0x4402;
const VM_EXIT_INTR_INFO: u64 = 0x4404;
const VM_EXIT_QUALIFICATION: u64 = 0x6400;
const VM_ENTRY_INTR_INFO: u64 = 0x4016;
const VM_ENTRY_EXCEPTION_ERR_CODE: u64 = 0x4018;
const VM_ENTRY_INSTRUCTION_LEN: u64 = 0x401A;
const VMX_PIN_CTLS: u64 = 0x4000;
const VMX_PROC_CTLS: u64 = 0x4002;
const VMX_EXCEPTION_BITMAP: u64 = 0x4004;
const VMX_EXIT_CTLS: u64 = 0x400C;
const VMX_ENTRY_CTLS: u64 = 0x4012;
const VMX_MSR_BITMAPS: u64 = 0x2004;
const VMX_VPID: u64 = 0x0000;
const VMX_PREEMPT_TIMER: u64 = 0x482E;
const VMX_VIRTUAL_APIC: u64 = 0x2012;
const VMX_APIC_ACCESS: u64 = 0x2014;
const VMX_POSTED_INTR_DESC: u64 = 0x2016;
const VMX_POSTED_INTR_NV: u64 = 0x0002;
const GUEST_INTR_STATUS: u64 = 0x4820;
const PIN_POSTED: u64 = 1 << 7;
const PROC2_VID: u64 = 1 << 9;
const PI_VECTOR: u64 = 0xF0;
const VAPIC_ISR: u64 = 0x100;
const VAPIC_IRR: u64 = 0x200;
const VMX_TPR_THRESHOLD: u64 = 0x401C;
const VM_EXIT_INSTRUCTION_LEN: u64 = 0x440C;
const VMX_CR4_GUEST_HOST_MASK: u64 = 0x6002;
const VMX_CR4_READ_SHADOW: u64 = 0x6006;
const VMX_EPTP: u64 = 0x201A;
const VMX_PROC_CTLS2: u64 = 0x401E;
const GUEST_PHYSICAL_ADDR: u64 = 0x2400;
const VMCS_LINK_PTR: u64 = 0x2800;
const GUEST_DEBUGCTL: u64 = 0x2802;
const GUEST_EFER: u64 = 0x2806;
const HOST_EFER: u64 = 0x2C02;
const GUEST_ES_BASE: u64 = 0x6806;
const GUEST_CS_BASE: u64 = 0x6808;
const GUEST_SS_BASE: u64 = 0x680A;
const GUEST_DS_BASE: u64 = 0x680C;
const GUEST_FS_BASE: u64 = 0x680E;
const GUEST_GS_BASE: u64 = 0x6810;
const GUEST_LDTR_BASE: u64 = 0x6812;
const GUEST_TR_BASE: u64 = 0x6814;
const GUEST_GDTR_BASE: u64 = 0x6816;
const GUEST_IDTR_BASE: u64 = 0x6818;
const GUEST_DR7: u64 = 0x681A;
const GUEST_RSP: u64 = 0x681C;
const GUEST_RIP: u64 = 0x681E;
const GUEST_RFLAGS: u64 = 0x6820;
const GUEST_PENDING_DBG: u64 = 0x6822;
const GUEST_SYSENTER_ESP: u64 = 0x6824;
const GUEST_SYSENTER_EIP: u64 = 0x6826;
const HOST_CR0: u64 = 0x6C00;
const HOST_CR3: u64 = 0x6C02;
const HOST_CR4: u64 = 0x6C04;
const HOST_FS_BASE: u64 = 0x6C06;
const HOST_GS_BASE: u64 = 0x6C08;
const HOST_TR_BASE: u64 = 0x6C0A;
const HOST_GDTR_BASE: u64 = 0x6C0C;
const HOST_IDTR_BASE: u64 = 0x6C0E;
const HOST_SYSENTER_ESP: u64 = 0x6C10;
const HOST_SYSENTER_EIP: u64 = 0x6C12;
const HOST_RSP: u64 = 0x6C14;
const HOST_RIP: u64 = 0x6C16;
const R_EXTERNAL_INT: u64 = 1;
const R_VMCALL: u64 = 18;
const R_RDMSR: u64 = 31;
const R_WRMSR: u64 = 32;
const R_IO: u64 = 30;
const R_APIC_ACCESS: u64 = 44;
const R_EPT_VIOLATION: u64 = 49;
const R_EPT_MISCONFIG: u64 = 50;
const R_PREEMPT_TIMER: u64 = 52;
const APIC_GPA: u64 = 0xFEE0_0000;
const APIC_BASE_MSR: u32 = 0x1B;
const GUEST_EFER_MSR: u32 = 0xC000_0080;
const MSR_BM_RD_LOW: usize = 0x000;
#[repr(C)]
pub struct Vcpu {
    _vmcs: u64,
    _launched: u64,
    pub gprs: [u64; 16],
    pub out: [u64; 20],
    _exit_stack_top: u64,
    _orig_rsp: u64,
    pub pi_desc: u64,
    pub vapic: u64,
    pub pi_routed: [u64; 4],
    pub pending_irq: u8,
}
const _: () = assert!(core::mem::size_of::<Vcpu>() == 376);
#[repr(C, align(16))]
struct ExitStack([u8; 4096]);
struct Guest {
    id: u64,
    owner: u64,
    ram: Vec<PhysFrame<Size4KiB>>,
    tables: Vec<PhysFrame<Size4KiB>>,
    vmcs: PhysFrame<Size4KiB>,
    exit_stack: Box<ExitStack>,
    vcpu: Vcpu,
    launched: bool,
    mode: u8,
    pi_desc: Option<PhysFrame<Size4KiB>>,
    pi_routed: [u64; 4],
    domain: Option<crate::vtd::Domain>,
    msix: Option<MsixState>,
    shm: Option<(u64, u64)>,
}
static GUESTS: SpinLock<Vec<Guest>> = SpinLock::new(Vec::new());
static NEXT_GUEST: AtomicU64 = AtomicU64::new(1);
static MSR_BM: AtomicU64 = AtomicU64::new(0);
static MSR_BM_SET: AtomicBool = AtomicBool::new(false);
static VPID_OK: AtomicBool = AtomicBool::new(false);
static INVEPT_OK: AtomicBool = AtomicBool::new(false);
static EPT2M_OK: AtomicBool = AtomicBool::new(false);
static PREEMPT_ARMED: AtomicBool = AtomicBool::new(false);
static PREEMPT_RATE: AtomicU64 = AtomicU64::new(0);
static SLICE_TICKS: AtomicU64 = AtomicU64::new(0);
static SLICE_TICKS_SET: AtomicBool = AtomicBool::new(false);
static PI_ARMED: AtomicBool = AtomicBool::new(false);
#[unsafe(no_mangle)]
static VMX_ACTIVE: AtomicU64 = AtomicU64::new(0);
#[unsafe(no_mangle)]
static VMX_G_R10: AtomicU64 = AtomicU64::new(0);
#[unsafe(no_mangle)]
static VMX_G_R11: AtomicU64 = AtomicU64::new(0);
const OFF_G_RAX: u64 = 16;
const OFF_G_RBX: u64 = 24;
const OFF_G_RCX: u64 = 32;
const OFF_G_RDX: u64 = 40;
const OFF_G_RSI: u64 = 48;
const OFF_G_RDI: u64 = 56;
const OFF_G_RBP: u64 = 64;
const OFF_G_R8: u64 = 72;
const OFF_G_R9: u64 = 80;
const OFF_G_R10: u64 = 88;
const OFF_G_R11: u64 = 96;
const OFF_G_R12: u64 = 104;
const OFF_G_R13: u64 = 112;
const OFF_G_R14: u64 = 120;
const OFF_G_R15: u64 = 128;
const OFF_ORIG_RSP: u64 = 312;
global_asm!(
    r#"
    .section .text.vmx_launch_asm, "ax"
    .p2align 4
    .globl vmx_launch_asm
vmx_launch_asm:
    # rdi = *mut Vcpu, esi = first
    push rbp
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov qword ptr [rip + VMX_ACTIVE], rdi
    mov rbx, rdi
    mov [rbx + {orig}], rsp
    mov rax, [rbx + {g_rax}]
    mov rcx, [rbx + {g_rcx}]
    mov rdx, [rbx + {g_rdx}]
    mov rsi, [rbx + {g_rsi}]
    mov r8,  [rbx + {g_r8}]
    mov r9,  [rbx + {g_r9}]
    mov r10, [rbx + {g_r10}]
    mov r11, [rbx + {g_r11}]
    mov r12, [rbx + {g_r12}]
    mov r13, [rbx + {g_r13}]
    mov r14, [rbx + {g_r14}]
    mov r15, [rbx + {g_r15}]
    mov rbp, [rbx + {g_rbp}]
    mov rdi, [rbx + {g_rdi}]
    mov rbx, [rbx + {g_rbx}]
    test esi, esi
    jnz 1f
    vmlaunch
    mov eax, 2          # vmfail: never entered the guest
    jmp 3f
1:
    vmresume
    mov eax, 3          # vmfail on resume
3:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp
    ret

    .section .text.vmx_exit_stub, "ax"
    .p2align 4
    .globl vmx_exit_stub
vmx_exit_stub:
    # all guest gprs are live in the registers; r10/r11 are our scratch, so
    # they go to side slots before we load anything else
    mov qword ptr [rip + VMX_G_R10], r10
    mov qword ptr [rip + VMX_G_R11], r11
    mov r10, qword ptr [rip + VMX_ACTIVE]
    mov [r10 + {g_rax}], rax
    mov [r10 + {g_rbx}], rbx
    mov [r10 + {g_rcx}], rcx
    mov [r10 + {g_rdx}], rdx
    mov [r10 + {g_rsi}], rsi
    mov [r10 + {g_rdi}], rdi
    mov [r10 + {g_rbp}], rbp
    mov [r10 + {g_r8}], r8
    mov [r10 + {g_r9}], r9
    mov rax, qword ptr [rip + VMX_G_R10]
    mov [r10 + {g_r10}], rax
    mov rax, qword ptr [rip + VMX_G_R11]
    mov [r10 + {g_r11}], rax
    mov [r10 + {g_r12}], r12
    mov [r10 + {g_r13}], r13
    mov [r10 + {g_r14}], r14
    mov [r10 + {g_r15}], r15
    # back onto the launch frame and into the rust handler
    mov rsp, [r10 + {orig}]
    mov rdi, r10
    call vmx_after_exit
    test rax, rax
    jnz 2f
    # resume the guest
    mov r10, qword ptr [rip + VMX_ACTIVE]
    mov rax, [r10 + {g_rax}]
    mov rcx, [r10 + {g_rcx}]
    mov rdx, [r10 + {g_rdx}]
    mov rsi, [r10 + {g_rsi}]
    mov r8,  [r10 + {g_r8}]
    mov r9,  [r10 + {g_r9}]
    mov r11, [r10 + {g_r11}]
    mov r12, [r10 + {g_r12}]
    mov r13, [r10 + {g_r13}]
    mov r14, [r10 + {g_r14}]
    mov r15, [r10 + {g_r15}]
    mov rbp, [r10 + {g_rbp}]
    mov rbx, [r10 + {g_rbx}]
    mov rdi, [r10 + {g_rdi}]
    mov r10, [r10 + {g_r10}]
    vmresume
    ud2
2:
    # stop: unwind the launch frame and return to rust
    xor eax, eax
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp
    ret
    "#,
    g_rax = const OFF_G_RAX,
    g_rbx = const OFF_G_RBX,
    g_rcx = const OFF_G_RCX,
    g_rdx = const OFF_G_RDX,
    g_rsi = const OFF_G_RSI,
    g_rdi = const OFF_G_RDI,
    g_rbp = const OFF_G_RBP,
    g_r8 = const OFF_G_R8,
    g_r9 = const OFF_G_R9,
    g_r10 = const OFF_G_R10,
    g_r11 = const OFF_G_R11,
    g_r12 = const OFF_G_R12,
    g_r13 = const OFF_G_R13,
    g_r14 = const OFF_G_R14,
    g_r15 = const OFF_G_R15,
    orig = const OFF_ORIG_RSP,
);
unsafe extern "C" {
    fn vmx_launch_asm(vcpu: *mut Vcpu, first: u32) -> u64;
    fn vmx_exit_stub();
}
#[unsafe(no_mangle)]
extern "C" fn vmx_after_exit(vcpu: *mut Vcpu) -> u64 {
    let vcpu = unsafe { &mut *vcpu };
    let reason = vmread(VM_EXIT_REASON);
    match reason {
        R_EXTERNAL_INT => {
            let info = vmread(VM_EXIT_INTR_INFO);
            let vector = (info & 0xFF) as u8;
            let ours = false;
            let v = vector as usize;
            if vcpu.pi_routed[v / 64] >> (v % 64) & 1 != 0 {
                if !ours && (32..48).contains(&vector) {
                    shim::eoi(vector);
                }
                if vcpu.pi_desc != 0 {
                    let vapic = shim::phys_to_virt(x86_64::PhysAddr::new(vcpu.vapic));
                    unsafe {
                        let isr = vapic
                            .as_mut_ptr::<u32>()
                            .add((VAPIC_ISR as usize) / 4 + v / 32);
                        isr.write_volatile(isr.read_volatile() & !(1 << (v % 32)));
                    }
                    let desc = shim::phys_to_virt(x86_64::PhysAddr::new(vcpu.pi_desc));
                    unsafe {
                        let pir = desc.as_mut_ptr::<u32>().add(v / 32);
                        pir.write_volatile(pir.read_volatile() | 1 << (v % 32));
                    }
                } else {
                    vcpu.pending_irq = vector;
                }
                vcpu.out[0] = reason;
                vcpu.out[1] = vmread(GUEST_RIP);
                vcpu.out[2] = 0;
                vcpu.out[3] = vector as u64;
                vcpu.out[4..20].copy_from_slice(&vcpu.gprs);
                return 1;
            }
            if vector as u64 == shim::TIMER_VECTOR {
                vcpu.out[0] = reason;
                vcpu.out[1] = vmread(GUEST_RIP);
                vcpu.out[2] = 0;
                vcpu.out[3] = 0;
                vcpu.out[4..20].copy_from_slice(&vcpu.gprs);
                return 1;
            }
            if !ours && (32..48).contains(&vector) {
                shim::eoi(vector);
            }
            0
        }
        R_RDMSR => {
            let msr = (vcpu.gprs[IDX_RCX] & 0xFFFF_FFFF) as u32;
            match emulate_rdmsr(msr) {
                Some(val) => {
                    vcpu.gprs[IDX_RAX] = val & 0xFFFF_FFFF;
                    vcpu.gprs[IDX_RDX] = val >> 32;
                    advance_rip();
                }
                None => inject_gp(),
            }
            0
        }
        R_WRMSR => {
            let msr = (vcpu.gprs[IDX_RCX] & 0xFFFF_FFFF) as u32;
            let val = (vcpu.gprs[IDX_RDX] << 32) | (vcpu.gprs[IDX_RAX] & 0xFFFF_FFFF);
            if emulate_wrmsr(msr, val) {
                advance_rip();
            } else {
                inject_gp();
            }
            0
        }
        R_VMCALL => {
            advance_rip();
            let qual = 0;
            vcpu.out[0] = reason;
            vcpu.out[1] = vmread(GUEST_RIP);
            vcpu.out[2] = qual;
            vcpu.out[3] = 0;
            vcpu.out[4..20].copy_from_slice(&vcpu.gprs);
            1
        }
        R_PREEMPT_TIMER => {
            vcpu.out[0] = reason;
            vcpu.out[1] = vmread(GUEST_RIP);
            vcpu.out[2] = 0;
            vcpu.out[3] = 0;
            vcpu.out[4..20].copy_from_slice(&vcpu.gprs);
            1
        }
        _ => {
            let qual = vmread(VM_EXIT_QUALIFICATION);
            // The kernel supervisor advances rip itself for PIO exits so a
            // run/resume loop does not need a control buffer per instruction.
            if reason == R_IO {
                let len = vmread(VM_EXIT_INSTRUCTION_LEN);
                let _ = vmwrite(GUEST_RIP, vmread(GUEST_RIP) + len);
            }
            vcpu.out[0] = reason;
            vcpu.out[1] = vmread(GUEST_RIP);
            vcpu.out[2] = qual;
            vcpu.out[3] = if reason == R_EPT_VIOLATION || reason == R_EPT_MISCONFIG {
                vmread(GUEST_PHYSICAL_ADDR)
            } else if reason == R_IO {
                (qual >> 16) & 0xFFFF
            } else if reason == R_APIC_ACCESS {
                qual
            } else {
                0
            };
            vcpu.out[4..20].copy_from_slice(&vcpu.gprs);
            1
        }
    }
}
fn emulate_rdmsr(msr: u32) -> Option<u64> {
    match msr {
        APIC_BASE_MSR => Some(APIC_GPA | 0x800),
        GUEST_EFER_MSR => Some(vmread(GUEST_EFER)),
        _ => None,
    }
}
fn emulate_wrmsr(msr: u32, val: u64) -> bool {
    if msr != GUEST_EFER_MSR {
        return false;
    }
    vmwrite(GUEST_EFER, val & 0x801);
    true
}
fn advance_rip() {
    let len = vmread(VM_EXIT_INSTRUCTION_LEN);
    let rip = vmread(GUEST_RIP);
    vmwrite(GUEST_RIP, rip + len);
}
fn inject_gp() {
    let len = vmread(VM_EXIT_INSTRUCTION_LEN);
    vmwrite(VM_ENTRY_INTR_INFO, 0x8000_0B0D);
    vmwrite(VM_ENTRY_EXCEPTION_ERR_CODE, 0);
    vmwrite(VM_ENTRY_INSTRUCTION_LEN, len);
}
fn vmread(field: u64) -> u64 {
    let mut val: u64;
    let mut cf: u8;
    let mut zf: u8;
    unsafe {
        asm!(
            "vmread {v}, {f}",
            "setc {c}",
            "sete {z}",
            f = in(reg) field,
            v = out(reg) val,
            c = out(reg_byte) cf,
            z = out(reg_byte) zf,
            options(nostack)
        );
    }
    if cf | zf != 0 {
        0
    } else {
        val
    }
}
fn vmwrite(field: u64, value: u64) -> bool {
    let mut cf: u8;
    let mut zf: u8;
    unsafe {
        asm!(
            "vmwrite {f}, {v}",
            "setc {c}",
            "sete {z}",
            f = in(reg) field,
            v = in(reg) value,
            c = out(reg_byte) cf,
            z = out(reg_byte) zf,
            options(nostack)
        );
    }
    cf | zf == 0
}
fn vmptrld(phys: u64) -> bool {
    let mut slot = phys;
    let mut cf: u8;
    let mut zf: u8;
    unsafe {
        asm!(
            "vmptrld [{p}]",
            "setc {c}",
            "sete {z}",
            p = in(reg) &mut slot as *mut u64,
            c = out(reg_byte) cf,
            z = out(reg_byte) zf,
            options(nostack)
        );
    }
    cf | zf == 0
}
fn vmclear(phys: u64) -> bool {
    let mut slot = phys;
    let mut cf: u8;
    unsafe {
        asm!(
            "vmclear [{p}]",
            "setc {c}",
            p = in(reg) &mut slot as *mut u64,
            c = out(reg_byte) cf,
            options(nostack)
        );
    }
    cf == 0
}
fn adjust_ctl(msr: u32, desired: u64) -> u64 {
    let v = unsafe { Msr::new(msr).read() };
    let allowed0 = v as u32 as u64;
    let allowed1 = v >> 32;
    allowed1 & (desired | !allowed0)
}
static TRUE_CTLS: AtomicBool = AtomicBool::new(false);
static VMX_READY: AtomicBool = AtomicBool::new(false);
pub fn vmx_ready() -> bool {
    VMX_READY.load(Ordering::Acquire)
}
pub fn init() {
    println!("[vmx] probe: cpuid.1.ecx = {:#x}", cpu_features_ecx());
    if !cpu_has_vmx() {
        println!("[vmx] probe: not supported by cpu");
        return;
    }
    match enter_root() {
        Ok(rev) => {
            let (ept, ept_cap, urg) = probe_ept();
            if ept && ept_cap && urg {
                let mut msr_armed = false;
                if let Some(f) = shim::alloc_frame() {
                    let v = shim::phys_to_virt(f.start_address());
                    unsafe {
                        core::ptr::write_bytes(v.as_mut_ptr::<u8>(), 0xFF, 0x1000);
                        let p = v.as_mut_ptr::<u8>();
                        *p.add(MSR_BM_RD_LOW + 2) &= !1;
                    }
                    MSR_BM.store(f.start_address().as_u64(), Ordering::Release);
                    MSR_BM_SET.store(true, Ordering::Release);
                    msr_armed = true;
                }
                let caps = unsafe { Msr::new(IA32_VMX_EPT_VPID_CAP).read() };
                VPID_OK.store(
                    caps & EPTVPID_VPID != 0 && caps & EPTVPID_VPID_ALL != 0,
                    Ordering::Relaxed,
                );
                INVEPT_OK.store(caps & EPTVPID_INVEPT_ALL != 0, Ordering::Relaxed);
                EPT2M_OK.store(caps & EPTVPID_EPT2M != 0, Ordering::Relaxed);
                let pin_msr = if TRUE_CTLS.load(Ordering::Relaxed) {
                    IA32_VMX_TRUE_PIN
                } else {
                    IA32_VMX_PIN
                };
                let pin_allowed1 = unsafe { Msr::new(pin_msr).read() } >> 32;
                if pin_allowed1 & (1 << 6) != 0 {
                    let rate = unsafe { Msr::new(IA32_VMX_MISC).read() } & 0x1F;
                    PREEMPT_RATE.store(rate, Ordering::Relaxed);
                    PREEMPT_ARMED.store(true, Ordering::Relaxed);
                }
                let proc2_allowed1 = unsafe { Msr::new(0x48B).read() } >> 32;
                // posted irq: pin bit 7 + vid bit 9 + apicv
                PI_ARMED.store(
                    pin_allowed1 & PIN_POSTED != 0
                        && proc2_allowed1 & PROC2_VID != 0
                        && proc2_allowed1 & (1 << 5) != 0,
                    Ordering::Relaxed,
                );
                VMX_READY.store(true, Ordering::Release);
                println!(
                    "[vmx] on: rev {:#x} ept {} urg {} msrbm {} vpid {} ept2m {} preempt {}(rate {}) pi {} — guest_create/vcpu_run armed",
                    rev,
                    ept,
                    urg,
                    msr_armed,
                    VPID_OK.load(Ordering::Relaxed),
                    EPT2M_OK.load(Ordering::Relaxed),
                    PREEMPT_ARMED.load(Ordering::Relaxed),
                    PREEMPT_RATE.load(Ordering::Relaxed),
                    PI_ARMED.load(Ordering::Relaxed)
                );
                println!(
                    "[vmx] on: rev {:#x} ept {} urg {} msrbm {} vpid {} ept2m {} preempt {} pi {} — vm armed",
                    rev,
                    ept,
                    urg,
                    msr_armed,
                    VPID_OK.load(Ordering::Relaxed),
                    EPT2M_OK.load(Ordering::Relaxed),
                    PREEMPT_ARMED.load(Ordering::Relaxed),
                    PI_ARMED.load(Ordering::Relaxed)
                );
            } else {
                println!(
                    "[vmx] on: rev {:#x} but ept {} ept_cap {} urg {} — guests disabled",
                    rev,
                    ept,
                    ept_cap,
                    urg
                );
                println!("[vmx] on but no ept/unrestricted-guest — guests disabled");
            }
        }
        Err(e) => {
            println!("[vmx] enter failed: {}", e);
            println!("[vmx] enter failed: {}", e);
        }
    }
}
#[inline]
fn rdtsc() -> u64 {
    let (lo, hi): (u32, u32);
    unsafe {
        asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack, nomem));
    }
    ((hi as u64) << 32) | lo as u64
}
fn calibrate_slice_ticks() -> u64 {
    // 20 ms of TSC ticks, calibrated from the kernel's TSC frequency.
    let khz = crate::time::tsc_khz().max(1);
    khz.saturating_mul(20).clamp(1 << 20, 1 << 30)
}
fn preempt_slice(rate: u64) -> u64 {
    if !SLICE_TICKS_SET.swap(true, Ordering::AcqRel) {
        SLICE_TICKS.store(calibrate_slice_ticks(), Ordering::Release);
    }
    let per_tick = SLICE_TICKS.load(Ordering::Relaxed);
    (per_tick >> rate).clamp(1, u32::MAX as u64)
}
fn sync_posted(vcpu: &mut Vcpu) {
    if vcpu.pi_desc == 0 {
        return;
    }
    let desc = shim::phys_to_virt(x86_64::PhysAddr::new(vcpu.pi_desc));
    let vapic = shim::phys_to_virt(x86_64::PhysAddr::new(vcpu.vapic));
    let mut rvi = 0u64;
    unsafe {
        let pir = desc.as_mut_ptr::<u32>();
        for w in 0..4usize {
            let mut bits = pir.add(w).read_volatile();
            while bits != 0 {
                let bit = bits.trailing_zeros();
                bits &= bits - 1;
                pir.add(w)
                    .write_volatile(pir.add(w).read_volatile() & !(1 << bit));
                let v = w * 32 + bit as usize;
                let irr = vapic
                    .as_mut_ptr::<u32>()
                    .add((VAPIC_IRR as usize) / 4 + v / 32);
                irr.write_volatile(irr.read_volatile() | 1 << (v % 32));
                let isr = vapic
                    .as_mut_ptr::<u32>()
                    .add((VAPIC_ISR as usize) / 4 + v / 32);
                isr.write_volatile(isr.read_volatile() & !(1 << (v % 32)));
                rvi = v as u64;
            }
        }
    }
    if rvi != 0 {
        let cur = vmread(GUEST_INTR_STATUS) & 0xFF00;
        let _ = vmwrite(GUEST_INTR_STATUS, cur | rvi);
    }
}
fn probe_ept() -> (bool, bool, bool) {
    unsafe {
        let proc = Msr::new(0x482).read();
        let sec_allowed = (proc >> 32) & (1 << 31) != 0;
        if !sec_allowed {
            return (false, false, false);
        }
        let c2 = Msr::new(0x48B).read();
        let ept = (c2 >> 32) & (1 << 1) != 0;
        let urg = (c2 >> 32) & (1 << 7) != 0;
        let cap = ept && Msr::new(0x48C).read() != 0;
        (ept, cap, urg)
    }
}
fn cpu_features_ecx() -> u32 {
    let mut c: u32;
    unsafe {
        asm!(
            "push rbx",
            "mov eax, 1",
            "cpuid",
            "pop rbx",
            lateout("ecx") c,
            clobber_abi("C"),
        );
    }
    c
}
fn cpu_has_vmx() -> bool {
    cpu_features_ecx() & (1 << 5) != 0
}
fn enter_root() -> Result<u32, &'static str> {
    unsafe {
        let fc = Msr::new(IA32_FEATURE_CONTROL).read();
        if fc & 1 != 0 && fc & 0b110 == 0 {
            return Err("feature control locked without vmx (bios)");
        }
        if fc & 1 == 0 {
            Msr::new(IA32_FEATURE_CONTROL).write(0b101);
        }
        let c0f0 = Msr::new(IA32_VMX_CR0_FIXED0).read();
        let c0f1 = Msr::new(IA32_VMX_CR0_FIXED1).read();
        Cr0::write_raw((Cr0::read_raw() | c0f0) & c0f1);
        let cr4 = Cr4::read_raw();
        if cr4 & (1 << 13) != 0 {
            return Err("vmxe already set");
        }
        let c4f0 = Msr::new(IA32_VMX_CR4_FIXED0).read();
        let c4f1 = Msr::new(IA32_VMX_CR4_FIXED1).read();
        Cr4::write_raw((cr4 | c4f0 | (1 << 13)) & c4f1);
    }
    let basic = unsafe { Msr::new(IA32_VMX_BASIC).read() };
    TRUE_CTLS.store(basic & (1 << 55) != 0, Ordering::Relaxed);
    let rev = basic as u32;
    let frame = shim::alloc_frame().ok_or("no frame for vmxon region")?;
    let region_virt = shim::phys_to_virt(frame.start_address());
    unsafe {
        core::ptr::write_bytes(region_virt.as_mut_ptr::<u8>(), 0, 0x1000);
        region_virt.as_mut_ptr::<u32>().write_volatile(rev);
    }
    let region_phys = frame.start_address().as_u64();
    if vmxon(region_phys) {
        Ok(rev)
    } else {
        unsafe {
            let mut cr4 = Cr4::read();
            cr4.remove(x86_64::registers::control::Cr4Flags::VIRTUAL_MACHINE_EXTENSIONS);
            Cr4::write(cr4);
        }
        Err("vmxon failed (cpu or bios locked?)")
    }
}
fn vmxon(region_phys: u64) -> bool {
    let mut slot = region_phys;
    let mut cf: u8;
    unsafe {
        asm!(
            "vmxon [{p}]",
            "setc {c}",
            p = in(reg) &mut slot as *mut u64,
            c = out(reg_byte) cf,
            options(nostack)
        );
    }
    cf == 0
}
#[repr(C, align(16))]
struct InveptDesc([u64; 2]);
fn invept_all(eptp: u64) {
    if !INVEPT_OK.load(Ordering::Relaxed) {
        return;
    }
    let mut d = InveptDesc([eptp & !0xFFF, 0]);
    unsafe {
        asm!(
            "invept {t}, [{p}]",
            t = in(reg) 2u64,
            p = in(reg) &mut d as *mut InveptDesc,
            options(nostack)
        );
    }
}
#[repr(C, align(16))]
struct InvvpidDesc([u64; 2]);
fn invvpid_all() {
    if !VPID_OK.load(Ordering::Relaxed) {
        return;
    }
    let mut d = InvvpidDesc([0, 0]);
    unsafe {
        asm!(
            "invvpid {t}, [{p}]",
            t = in(reg) 2u64,
            p = in(reg) &mut d as *mut InvvpidDesc,
            options(nostack)
        );
    }
}
const EPT_R: u64 = 1;
const EPT_W: u64 = 2;
const EPT_X: u64 = 4;
const EPT_WB: u64 = 6 << 3;
const EPT_TABLE: u64 = EPT_R | EPT_W | EPT_X;
const EPT_LEAF: u64 = EPT_R | EPT_W | EPT_X | EPT_WB;
const EPT_PS_2M: u64 = 1 << 7;
// 2m leaves for physically contiguous regions
const EPT_LEAF_2M: u64 = EPT_LEAF | EPT_PS_2M;
const EPT_MMIO: u64 = EPT_R | EPT_W;
const TWO_MIB: u64 = 2 * 1024 * 1024;

pub const GUEST_MAX_PAGES: u64 = 8192;
fn region_contiguous(ram: &[PhysFrame<Size4KiB>], start: usize) -> bool {
    let base = ram[start].start_address().as_u64();
    ram[start..start + 512]
        .iter()
        .enumerate()
        .all(|(k, f)| f.start_address().as_u64() == base + k as u64 * 0x1000)
}
pub fn guest_create(pages: u64) -> i64 {
    if !vmx_ready() {
        return -1;
    }
    if pages == 0 || pages > GUEST_MAX_PAGES {
        return -1;
    }
    let id = NEXT_GUEST.fetch_add(1, Ordering::AcqRel);
    let aligned = if EPT2M_OK.load(Ordering::Relaxed) {
        shim::alloc_frames_aligned(pages, TWO_MIB)
    } else {
        None
    };
    let ram = match aligned {
        Some(v) => v,
        None => {
            let mut v = Vec::new();
            for _ in 0..pages {
                match shim::alloc_frame() {
                    Some(f) => v.push(f),
                    None => {
                        for f in &v {
                            shim::dealloc_frame(*f);
                        }
                        return -1;
                    }
                }
            }
            v
        }
    };
    let mut tables = Vec::new();
    let npts = pages.div_ceil(512);
    for _ in 0..(3 + npts + 4) {
        match shim::alloc_frame() {
            Some(f) => {
                unsafe { zero_frame(f) };
                tables.push(f);
            }
            None => {
                for f in ram.iter() {
                    shim::dealloc_frame(*f);
                }
                for f in &tables {
                    shim::dealloc_frame(*f);
                }
                return -1;
            }
        }
    }
    let ept_pml4 = tables[0];
    let ept_pdpt = tables[1];
    let ept_pd = tables[2];
    let pts = &tables[3..3 + npts as usize];
    let apic_pd = tables[3 + npts as usize];
    let apic_pt = tables[3 + npts as usize + 1];
    let apic_access = tables[3 + npts as usize + 2];
    let virtual_apic = tables[3 + npts as usize + 3];
    let mut pi_desc: Option<PhysFrame<Size4KiB>> = None;
    if PI_ARMED.load(Ordering::Relaxed) {
        if let Some(f) = shim::alloc_frame() {
            unsafe { zero_frame(f) };
            unsafe {
                shim::phys_to_virt(f.start_address())
                    .as_mut_ptr::<u16>()
                    .add(17)
                    .write_volatile(PI_VECTOR as u16);
            }
            pi_desc = Some(f);
        } else {
            println!(
                "[vmx] no frame for pi descriptor — guest runs without posted interrupts"
            );
        }
    }
    let pi_desc_phys = pi_desc.map_or(0, |f| f.start_address().as_u64());
    unsafe {
        let wr = |frame: PhysFrame<Size4KiB>, idx: usize, val: u64| {
            let p = shim::phys_to_virt(frame.start_address()).as_mut_ptr::<u64>();
            p.add(idx).write_volatile(val);
        };
        wr(ept_pml4, 0, ept_pdpt.start_address().as_u64() | EPT_TABLE);
        wr(ept_pdpt, 0, ept_pd.start_address().as_u64() | EPT_TABLE);
        for (k, pt) in pts.iter().enumerate() {
            wr(ept_pd, k, pt.start_address().as_u64() | EPT_TABLE);
        }
        let two_m = EPT2M_OK.load(Ordering::Relaxed);
        let mut i = 0usize;
        while i < ram.len() {
            let base = ram[i].start_address().as_u64();
            if two_m
                && i.is_multiple_of(512)
                && i + 512 <= ram.len()
                && base.is_multiple_of(TWO_MIB)
                && region_contiguous(&ram, i)
            {
                wr(ept_pd, i / 512, base | EPT_LEAF_2M);
                i += 512;
            } else {
                let end = (((i / 512) + 1) * 512).min(ram.len());
                for (j, rf) in ram[i..end].iter().enumerate() {
                    wr(
                        pts[i / 512],
                        i % 512 + j,
                        rf.start_address().as_u64() | EPT_LEAF,
                    );
                }
                i = end;
            }
        }
        wr(
            ept_pdpt,
            (APIC_GPA >> 30) as usize,
            apic_pd.start_address().as_u64() | EPT_TABLE,
        );
        wr(
            apic_pd,
            ((APIC_GPA >> 21) & 0x1FF) as usize,
            apic_pt.start_address().as_u64() | EPT_TABLE,
        );
        wr(
            apic_pt,
            ((APIC_GPA >> 12) & 0x1FF) as usize,
            apic_access.start_address().as_u64() | EPT_R | EPT_W | EPT_WB,
        );
    }
    if let Some(f) = pi_desc {
        tables.push(f);
    }
    // Silex: the supervisor runs in the kernel, guest ram is reachable via p2v.
    let Some(vmcs) = shim::alloc_frame() else {
        for f in &ram {
            shim::dealloc_frame(*f);
        }
        for f in &tables {
            shim::dealloc_frame(*f);
        }
        return -1;
    };
    unsafe {
        core::ptr::write_bytes(
            shim::phys_to_virt(vmcs.start_address()).as_mut_ptr::<u8>(),
            0,
            0x1000,
        );
        let basic = Msr::new(IA32_VMX_BASIC).read();
        shim::phys_to_virt(vmcs.start_address())
            .as_mut_ptr::<u32>()
            .write_volatile(basic as u32);
    }
    if !vmptrld(vmcs.start_address().as_u64()) {
        shim::dealloc_frame(vmcs);
        for f in &ram {
            shim::dealloc_frame(*f);
        }
        for f in &tables {
            shim::dealloc_frame(*f);
        }
        return -1;
    }
    if !setup_vmcs(
        vmcs,
        ept_pml4,
        if MSR_BM_SET.load(Ordering::Acquire) {
            MSR_BM.load(Ordering::Acquire)
        } else {
            0
        },
        id,
        apic_access.start_address().as_u64(),
        virtual_apic.start_address().as_u64(),
        pi_desc_phys,
    ) {
        println!("[vmx] vmcs setup failed");
        let _ = vmclear(vmcs.start_address().as_u64());
        shim::dealloc_frame(vmcs);
        for f in &ram {
            shim::dealloc_frame(*f);
        }
        for f in &tables {
            shim::dealloc_frame(*f);
        }
        return -1;
    }
    let _ = vmclear(vmcs.start_address().as_u64());
    let vcpu = Vcpu {
        _vmcs: vmcs.start_address().as_u64(),
        _launched: 0,
        gprs: [0; 16],
        out: [0; 20],
        _exit_stack_top: 0,
        _orig_rsp: 0,
        pi_desc: pi_desc_phys,
        vapic: virtual_apic.start_address().as_u64(),
        pi_routed: [0; 4],
        pending_irq: 0,
    };
    let exit_stack = Box::new(ExitStack([0; 4096]));
    GUESTS.lock().push(Guest {
        id,
        owner: 0,
        ram,
        tables,
        vmcs,
        exit_stack,
        vcpu,
        launched: false,
        mode: 0,
        pi_desc,
        pi_routed: [0; 4],
        domain: None,
        msix: None,
        shm: None,
    });
    println!(
        "[vmx] guest {} created: pages {} eptp {:#x} vpid {} pi {}",
        id,
        pages,
        ept_pml4.start_address().as_u64(),
        id & 0xFFFF,
        pi_desc_phys != 0
    );
    // Silex: capabilities are internal; the guest handle is its id.
    id as i64
}
fn setup_vmcs(
    vmcs: PhysFrame<Size4KiB>,
    ept_pml4: PhysFrame<Size4KiB>,
    msr_bm: u64,
    vpid: u64,
    apic_access: u64,
    virtual_apic: u64,
    pi_desc: u64,
) -> bool {
    let _ = vmcs;
    let mut failed: Vec<u64> = Vec::new();
    let mut w = |f: u64, v: u64| {
        if !vmwrite(f, v) {
            failed.push(f);
        }
    };
    let (m_pin, m_proc, m_exit, m_entry) = if TRUE_CTLS.load(Ordering::Relaxed) {
        (
            IA32_VMX_TRUE_PIN,
            IA32_VMX_TRUE_PROC,
            IA32_VMX_TRUE_EXIT,
            IA32_VMX_TRUE_ENTRY,
        )
    } else {
        (IA32_VMX_PIN, IA32_VMX_PROC, IA32_VMX_EXIT, IA32_VMX_ENTRY)
    };
    let mut pin_desired = 1 | (1 << 3);
    if PREEMPT_ARMED.load(Ordering::Relaxed) {
        pin_desired |= 1 << 6;
    }
    let apicv_allowed = adjust_ctl(IA32_VMX_PROC2, 1 << 0) & (1 << 0) != 0;
    if pi_desc != 0 && apicv_allowed {
        pin_desired |= PIN_POSTED;
    }
    let pin = adjust_ctl(m_pin, pin_desired);
    w(VMX_PIN_CTLS, pin);
    if PREEMPT_ARMED.load(Ordering::Relaxed) {
        w(
            VMX_PREEMPT_TIMER,
            preempt_slice(PREEMPT_RATE.load(Ordering::Relaxed)),
        );
    }
    let mut proc2_desired = (1 << 1)
        | (1 << 7)
        | (1 << 0)
        | (1 << 8)
        | if pi_desc != 0 && apicv_allowed {
            PROC2_VID
        } else {
            0
        };
    if VPID_OK.load(Ordering::Relaxed) {
        proc2_desired |= 1 << 5;
    }
    let mut proc2 = adjust_ctl(IA32_VMX_PROC2, proc2_desired);
    let apic_virt = proc2 & (1 << 0) != 0;
    if !apic_virt {
        proc2 &= !((1 << 8) | (1 << 9));
    }
    w(VMX_PROC_CTLS2, proc2);
    if pi_desc != 0 && proc2 & PROC2_VID != 0 {
        w(VMX_POSTED_INTR_DESC, pi_desc);
        w(VMX_POSTED_INTR_NV, PI_VECTOR);
    }
    let mut proc_desired = (1 << 7) | (1 << 24) | (1 << 31);
    if msr_bm != 0 {
        proc_desired |= 1 << 28;
    }
    if apic_virt || proc2 & PROC2_VID != 0 {
        proc_desired |= 1 << 21;
    }
    let proc = adjust_ctl(m_proc, proc_desired);
    w(VMX_PROC_CTLS, proc);
    let exit_ctl = adjust_ctl(m_exit, (1 << 9) | (1 << 15) | (1 << 20) | (1 << 21));
    w(VMX_EXIT_CTLS, exit_ctl);
    let entry_ctl = adjust_ctl(m_entry, 1 << 15);
    w(VMX_ENTRY_CTLS, entry_ctl);
    w(VMX_EXCEPTION_BITMAP, (1 << 6) | (1 << 13));
    w(VMX_MSR_BITMAPS, msr_bm);
    if proc2 & (1 << 5) != 0 {
        w(VMX_VPID, vpid & 0xFFFF);
    }
    if apic_virt {
        w(VMX_APIC_ACCESS, apic_access);
        w(VMX_VIRTUAL_APIC, virtual_apic);
        w(VMX_TPR_THRESHOLD, 0);
    }
    w(HOST_CR0, Cr0::read_raw());
    // The supervisor runs on the kernel CR3; VMX restores it on every exit.
    w(HOST_CR3, Cr3::read().0.start_address().as_u64());
    w(HOST_CR4, Cr4::read_raw());
    w(HOST_RSP, 0);
    w(
        HOST_RIP,
        vmx_exit_stub as unsafe extern "C" fn() as usize as u64,
    );
    w(HOST_CS_SEL, shim::KCS as u64);
    w(HOST_SS_SEL, shim::KDS as u64);
    w(HOST_DS_SEL, shim::KDS as u64);
    w(HOST_ES_SEL, shim::KDS as u64);
    w(HOST_FS_SEL, 0);
    w(HOST_GS_SEL, 0);
    w(HOST_TR_SEL, shim::TSS as u64);
    w(HOST_FS_BASE, 0);
    w(HOST_GS_BASE, 0);
    w(HOST_TR_BASE, shim::tss_base());
    let ht = x86_64::instructions::tables::sgdt();
    let hit = x86_64::instructions::tables::sidt();
    w(HOST_GDTR_BASE, ht.base.as_u64());
    w(HOST_IDTR_BASE, hit.base.as_u64());
    w(HOST_SYSENTER_ESP, 0);
    w(HOST_SYSENTER_EIP, 0);
    w(HOST_EFER, unsafe { Msr::new(0xC000_0080).read() });
    let cr0_fixed0 = unsafe { Msr::new(IA32_VMX_CR0_FIXED0).read() };
    let cr0_fixed1 = unsafe { Msr::new(IA32_VMX_CR0_FIXED1).read() };
    let cr4_fixed0 = unsafe { Msr::new(IA32_VMX_CR4_FIXED0).read() };
    let cr4_fixed1 = unsafe { Msr::new(IA32_VMX_CR4_FIXED1).read() };
    let gcr0 = ((0x6000_0010u64 | cr0_fixed0) & cr0_fixed1) & !0x8000_0001;
    let gcr4 = (0x2000u64 | cr4_fixed0) & cr4_fixed1;
    w(GUEST_CR0, gcr0);
    w(GUEST_CR3, 0);
    w(GUEST_CR4, gcr4);
    w(VMX_CR4_GUEST_HOST_MASK, 1 << 13);
    w(VMX_CR4_READ_SHADOW, 0x2000);
    w(GUEST_DR7, 0x400);
    w(GUEST_RSP, 0);
    w(GUEST_RIP, 0);
    w(GUEST_RFLAGS, if pi_desc != 0 { 0x202 } else { 0x2 });
    w(GUEST_PENDING_DBG, 0);
    w(GUEST_SYSENTER_ESP, 0);
    w(GUEST_SYSENTER_EIP, 0);
    w(GUEST_ACTIVITY_STATE, 0);
    w(GUEST_INTERRUPTIBILITY, 0);
    w(GUEST_SYSENTER_CS, 0);
    w(GUEST_DEBUGCTL, 0);
    w(GUEST_EFER, 0);
    w(VMCS_LINK_PTR, u64::MAX);
    w(GUEST_GDTR_BASE, 0);
    w(GUEST_GDTR_LIMIT, 0xFFFF);
    w(GUEST_IDTR_BASE, 0);
    w(GUEST_IDTR_LIMIT, 0xFFFF);
    let segs: [(u64, u64, u64, u64); 6] = [
        (GUEST_CS_SEL, GUEST_CS_LIMIT, GUEST_CS_AR, GUEST_CS_BASE),
        (GUEST_SS_SEL, GUEST_SS_LIMIT, GUEST_SS_AR, GUEST_SS_BASE),
        (GUEST_DS_SEL, GUEST_DS_LIMIT, GUEST_DS_AR, GUEST_DS_BASE),
        (GUEST_ES_SEL, GUEST_ES_LIMIT, GUEST_ES_AR, GUEST_ES_BASE),
        (GUEST_FS_SEL, GUEST_FS_LIMIT, GUEST_FS_AR, GUEST_FS_BASE),
        (GUEST_GS_SEL, GUEST_GS_LIMIT, GUEST_GS_AR, GUEST_GS_BASE),
    ];
    for (sel, lim, ar, base) in segs {
        w(sel, 0);
        w(lim, 0xFFFF);
        w(ar, if ar == GUEST_CS_AR { 0x9B } else { 0x93 });
        w(base, 0);
    }
    w(GUEST_LDTR_SEL, 0);
    w(GUEST_LDTR_LIMIT, 0);
    w(GUEST_LDTR_AR, 0x1_0000);
    w(GUEST_LDTR_BASE, 0);
    w(GUEST_TR_SEL, 0);
    w(GUEST_TR_LIMIT, 0xFFFF);
    w(GUEST_TR_AR, 0x8B);
    w(GUEST_TR_BASE, 0);
    let eptp = ept_pml4.start_address().as_u64() | 3 | (6 << 3);
    w(VMX_EPTP, eptp);
    if failed.is_empty() {
        return true;
    }
    let ierr = vmread(VM_INSTRUCTION_ERROR);
    println!(
        "[vmx] vmcs write failed: fields {:?} (vm-instruction error {})",
        failed,
        ierr
    );
    false
}
pub fn guest_mode(handle: u64, mode: u64) -> i64 {
    if !vmx_ready() || mode != 1 {
        return -1;
    }
    let Some(obj) = Some(handle) else { return -1; };
    let mut guests = GUESTS.lock();
    let Some(g) = guests.iter_mut().find(|g| g.id == obj) else {
        return -1;
    };
    if g.mode == 1 {
        return 0;
    }
    if !vmptrld(g.vmcs.start_address().as_u64()) {
        return -1;
    }
    let ok = apply_long_mode();
    let _ = vmclear(g.vmcs.start_address().as_u64());
    if !ok {
        println!("[vmx] guest {}: long mode setup failed", g.id);
        return -1;
    }
    g.mode = 1;
    // vmclear reset launch state: next entry is vmlaunch
    g.launched = false;
    println!("[vmx] guest {}: long mode armed", g.id);
    0
}
fn apply_long_mode() -> bool {
    let mut ok = true;
    let mut w = |f: u64, v: u64| {
        ok &= vmwrite(f, v);
    };
    let m_entry = if TRUE_CTLS.load(Ordering::Relaxed) {
        IA32_VMX_TRUE_ENTRY
    } else {
        IA32_VMX_ENTRY
    };
    w(VMX_ENTRY_CTLS, adjust_ctl(m_entry, (1 << 15) | (1 << 9)));
    let cr0_fixed0 = unsafe { Msr::new(IA32_VMX_CR0_FIXED0).read() };
    let cr0_fixed1 = unsafe { Msr::new(IA32_VMX_CR0_FIXED1).read() };
    let cr4_fixed0 = unsafe { Msr::new(IA32_VMX_CR4_FIXED0).read() };
    let cr4_fixed1 = unsafe { Msr::new(IA32_VMX_CR4_FIXED1).read() };
    w(GUEST_CR0, (0x8005_0033u64 | cr0_fixed0) & cr0_fixed1);
    w(GUEST_CR4, ((1 << 5) | 0x2000u64 | cr4_fixed0) & cr4_fixed1);
    w(GUEST_EFER, 0x500);
    w(GUEST_CS_SEL, 0x08);
    w(GUEST_CS_LIMIT, 0xFFFF_FFFF);
    w(GUEST_CS_AR, 0xA09B);
    w(GUEST_CS_BASE, 0);
    let flat: [(u64, u64, u64, u64); 5] = [
        (GUEST_DS_SEL, GUEST_DS_LIMIT, GUEST_DS_AR, GUEST_DS_BASE),
        (GUEST_ES_SEL, GUEST_ES_LIMIT, GUEST_ES_AR, GUEST_ES_BASE),
        (GUEST_SS_SEL, GUEST_SS_LIMIT, GUEST_SS_AR, GUEST_SS_BASE),
        (GUEST_FS_SEL, GUEST_FS_LIMIT, GUEST_FS_AR, GUEST_FS_BASE),
        (GUEST_GS_SEL, GUEST_GS_LIMIT, GUEST_GS_AR, GUEST_GS_BASE),
    ];
    for (sel, lim, ar, base) in flat {
        w(sel, 0);
        w(lim, 0xFFFF_FFFF);
        w(ar, 0xC093);
        w(base, 0);
    }
    w(GUEST_GDTR_BASE, 0x5000);
    w(GUEST_GDTR_LIMIT, 0x17);
    w(GUEST_IDTR_BASE, 0x6000);
    w(GUEST_IDTR_LIMIT, 0xFFF);
    w(GUEST_RFLAGS, 0x2);
    w(GUEST_INTERRUPTIBILITY, 0);
    ok
}
const OFF_IN_FLAGS: usize = 20;
const OFF_IN_INJECT: usize = 21;
const OFF_IN_ERR: usize = 22;
const OFF_IN_LEN: usize = 23;
const OFF_IN_RIP: usize = 24;
const OFF_IN_RSP: usize = 25;
const OFF_IN_CR3: usize = 26;
const OFF_IN_GPRS: usize = 28;
const EXIT_BUF_BYTES: usize = 352;
pub fn vcpu_run(handle: u64, ctl: Option<&[u8; 192]>) -> i64 {
    if !vmx_ready() {
        return -1;
    }
    let mut guests = GUESTS.lock();
    let Some(g) = guests.iter_mut().find(|g| g.id == handle) else {
        return -1;
    };
    if !vmptrld(g.vmcs.start_address().as_u64()) {
        return -1;
    }
    g.vcpu._exit_stack_top = g.exit_stack.0.as_ptr() as u64 + 4096;
    let _ = vmwrite(HOST_RSP, g.vcpu._exit_stack_top);
    if PREEMPT_ARMED.load(Ordering::Relaxed) {
        let _ = vmwrite(
            VMX_PREEMPT_TIMER,
            preempt_slice(PREEMPT_RATE.load(Ordering::Relaxed)),
        );
    }
    g.vcpu.pi_routed = g.pi_routed;
    if g.pi_desc.is_some() {
        sync_posted(&mut g.vcpu);
    }
    let mut inj_requested = false;
    if let Some(ctl) = ctl {
        let flags = u64::from_le_bytes(ctl[0..8].try_into().unwrap());
        inj_requested = flags & 2 != 0;
        if flags & 4 != 0 {
            let rd = |off: usize| u64::from_le_bytes(ctl[off..][..8].try_into().unwrap());
            let (rip, rsp, cr3) = (rd(32), rd(40), rd(48));
            if cr3 < g.ram.len() as u64 * 0x1000 {
                let _ = vmwrite(GUEST_CR3, cr3);
                let _ = vmwrite(GUEST_RIP, rip);
                let _ = vmwrite(GUEST_RSP, rsp);
            } else {
                println!("[vmx] bad entry cr3 {:#x} — ignored", cr3);
            }
        }
        if flags & 1 != 0 {
            for (i, slot) in g.vcpu.gprs.iter_mut().enumerate() {
                let b = &ctl[64 + i * 8..][..8];
                *slot = u64::from_le_bytes(b.try_into().unwrap());
            }
        }
        if flags & 2 != 0 {
            let inj = u64::from_le_bytes(ctl[8..16].try_into().unwrap());
            let typ = (inj >> 8) & 7;
            if inj & 0x8000_0000 != 0 && (typ == 0 || typ == 2 || typ == 3) {
                vmwrite(VM_ENTRY_INTR_INFO, inj);
                if inj & (1 << 11) != 0 {
                    let err = u64::from_le_bytes(ctl[16..24].try_into().unwrap());
                    vmwrite(VM_ENTRY_EXCEPTION_ERR_CODE, err);
                }
                let mut ilen = u64::from_le_bytes(ctl[24..32].try_into().unwrap());
                if typ == 3 && ilen == 0 {
                    ilen = 1;
                }
                vmwrite(VM_ENTRY_INSTRUCTION_LEN, ilen);
            } else {
                vmwrite(VM_ENTRY_INTR_INFO, 0);
                println!("[vmx] bad injection request {:#x} — ignored", inj);
            }
        } else {
            vmwrite(VM_ENTRY_INTR_INFO, 0);
        }
    } else {
        vmwrite(VM_ENTRY_INTR_INFO, 0);
    }
    if g.vcpu.pending_irq != 0
        && !inj_requested
        && vmread(GUEST_INTERRUPTIBILITY) & 3 == 0
        && vmread(GUEST_RFLAGS) & 0x200 != 0
    {
        vmwrite(VM_ENTRY_INTR_INFO, 0x8000_0000 | g.vcpu.pending_irq as u64);
        vmwrite(VM_ENTRY_INSTRUCTION_LEN, 0);
        g.vcpu.pending_irq = 0;
    }
    // The kernel supervisor runs on the kernel CR3 already; VMX restores it
    // on every exit, so there is nothing to switch here.
    let first = !g.launched as u32;
    let vcpu_ptr: *mut Vcpu = &mut g.vcpu;
    {
        // The VM-exit host-state reload loads TR from the TSS descriptor; on
        // real silicon a BUSY descriptor (type 0xB after our own ltr) fails
        // the reload with #GP(err=selector). Mark it available before every
        // entry - the exit reload marks it busy again. TCG skips this check,
        // which is why the selftest only crashed on real hardware.
        let pc = crate::arch::gdt::percpu();
        pc.gdt[8] = (pc.gdt[8] & !(0xFu64 << 40)) | (0x9u64 << 40);
    }
    let err = unsafe { vmx_launch_asm(vcpu_ptr, first) };
    g.launched = true;
    let reason = g.vcpu.out[0];
    // MSI-X passthrough: an EPT violation inside the armed table window
    // re-arms the monitor-trap flag, lets the guest store land on the real
    // device table, and the following MTF exit re-routes the host entry.
    if reason == R_EPT_VIOLATION {
        let gpa = g.vcpu.out[3];
        let hit = g.msix.as_ref().is_some_and(|m| {
            gpa >= m.table_gpa && gpa < m.table_gpa + (m.table_pages as u64) * 0x1000
        });
        if hit {
            if let Some(m) = g.msix.as_mut() {
                m.pending = Some(gpa);
            }
            let _ = vmwrite(VMX_PROC_CTLS, vmread(VMX_PROC_CTLS) | PROC_MTF);
            ept_leaf_write_bit(g, gpa, true);
        }
    } else if reason == R_MTF {
        let _ = vmwrite(VMX_PROC_CTLS, vmread(VMX_PROC_CTLS) & !PROC_MTF);
        let pending = g.msix.as_mut().and_then(|m| m.pending.take());
        if let Some(gpa) = pending {
            msix_route_update(g, gpa);
        }
    }
    drop(guests);
    if err != 0 {
        let ierr = vmread(VM_INSTRUCTION_ERROR);
        println!("[vmx] launch/resume failed: err {} vmfail {}", err, ierr);
        return -1;
    }
    reason as i64
}
pub fn guest_map(handle: u64, count: u64) -> i64 {
    if !vmx_ready() || count == 0 {
        return -1;
    }
    let Some(obj) = Some(handle) else { return -1; };
    let mut guests = GUESTS.lock();
    let Some(g) = guests.iter_mut().find(|g| g.id == obj) else {
        return -1;
    };
    let old_len = g.ram.len() as u64;
    if old_len + count > GUEST_MAX_PAGES {
        return -1;
    }
    let mut new_ram: Vec<PhysFrame<Size4KiB>> = Vec::new();
    let aligned = if EPT2M_OK.load(Ordering::Relaxed) {
        shim::alloc_frames_aligned(count, TWO_MIB)
    } else {
        None
    };
    if let Some(v) = aligned {
        new_ram = v;
    } else {
        for _ in 0..count {
            match shim::alloc_frame() {
                Some(f) => new_ram.push(f),
                None => {
                    for f in &new_ram {
                        shim::dealloc_frame(*f);
                    }
                    return -1;
                }
            }
        }
    }
    let old_npts = old_len.div_ceil(512);
    let new_npts = (old_len + count).div_ceil(512);
    let mut new_pts: Vec<PhysFrame<Size4KiB>> = Vec::new();
    for _ in old_npts..new_npts {
        match shim::alloc_frame() {
            Some(f) => {
                unsafe { zero_frame(f) };
                new_pts.push(f);
            }
            None => {
                for f in &new_ram {
                    shim::dealloc_frame(*f);
                }
                for f in &new_pts {
                    shim::dealloc_frame(*f);
                }
                return -1;
            }
        }
    }
    let mapped: u64 = count;
    // Silex: supervisor is in the kernel, no user-space window to extend.
    g.ram.extend(new_ram);
    g.tables
        .splice(3 + old_npts as usize..3 + old_npts as usize, new_pts);
    let ept_pd = g.tables[2];
    unsafe {
        let pd_ptr = shim::phys_to_virt(ept_pd.start_address()).as_mut_ptr::<u64>();
        for (k, pt) in g.tables[3 + old_npts as usize..3 + new_npts as usize]
            .iter()
            .enumerate()
        {
            pd_ptr
                .add(old_npts as usize + k)
                .write_volatile(pt.start_address().as_u64() | EPT_TABLE);
        }
        for (i, rf) in g.ram[old_len as usize..].iter().enumerate() {
            let gi = old_len as usize + i;
            let p =
                shim::phys_to_virt(g.tables[3 + gi / 512].start_address()).as_mut_ptr::<u64>();
            p.add(gi % 512)
                .write_volatile(rf.start_address().as_u64() | EPT_LEAF);
        }
        if EPT2M_OK.load(Ordering::Relaxed) {
            let total = g.ram.len();
            for k in 0..total.div_ceil(512) {
                let start = k * 512;
                if start + 512 <= total {
                    let base = g.ram[start].start_address().as_u64();
                    if base.is_multiple_of(TWO_MIB) && region_contiguous(&g.ram, start) {
                        pd_ptr.add(k).write_volatile(base | EPT_LEAF_2M);
                    }
                }
            }
        }
    }
    let eptp = g.tables[0].start_address().as_u64();
    // Silex: no iommu mirroring yet; the EPT already covers new ram.
    drop(guests);
    invept_all(eptp);
    println!(
        "[vmx] guest {} mapped: +{} pages -> {} total",
        obj,
        count,
        old_len + count
    );
    (old_len + count) as i64
}
fn ept_read(f: PhysFrame<Size4KiB>, idx: usize) -> u64 {
    unsafe {
        core::ptr::read_volatile(
            shim::phys_to_virt(f.start_address())
                .as_ptr::<u64>()
                .add(idx),
        )
    }
}
fn frame_of(e: u64) -> PhysFrame<Size4KiB> {
    PhysFrame::containing_address(x86_64::PhysAddr::new(e & !0xFFF))
}
fn ept_write(f: PhysFrame<Size4KiB>, idx: usize, v: u64) {
    unsafe {
        core::ptr::write_volatile(
            shim::phys_to_virt(f.start_address())
                .as_mut_ptr::<u64>()
                .add(idx),
            v,
        )
    }
}
pub fn guest_mmio_map(handle: u64, sid: u64, bar: u64) -> i64 {
    if !vmx_ready() || sid > 0xFFFF || sid == 0 || bar > 5 {
        return -1;
    }
    let Some(obj) = Some(handle) else { return -1; };
    let Some((base, size)) = shim::pci_mem_bar(sid, bar as usize) else {
        println!(
            "[vmx] guest {}: bar {} of {:02x}:{:02x}.{} not a memory bar",
            obj,
            bar,
            sid >> 8,
            (sid >> 3) & 0x1F,
            sid & 7
        );
        return -1;
    };
    if base + size > 1 << 39 || size.div_ceil(0x1000) > 512 {
        println!(
            "[vmx] guest {}: bar {} too big ({} pages)",
            obj,
            bar,
            size.div_ceil(0x1000)
        );
        return -1;
    }
    let pages = size.div_ceil(0x1000);
    let mut guests = GUESTS.lock();
    let Some(g) = guests.iter_mut().find(|g| g.id == obj) else {
        return -1;
    };
    if !g.domain.as_ref().is_some_and(|d| d.holds(sid as u16)) {
        println!("[vmx] guest {}: bar {}: device not attached", obj, bar);
        return -1;
    }
    let mut misses: Vec<u8> = Vec::new();
    let mut last: (usize, usize, usize) = (usize::MAX, 0, 0);
    for i in 0..pages {
        let gpa = base + i * 0x1000;
        let i4 = ((gpa >> 39) & 511) as usize;
        let i3 = ((gpa >> 30) & 511) as usize;
        let i2 = ((gpa >> 21) & 511) as usize;
        let key = (i4, i3, i2);
        if key == last {
            continue;
        }
        last = key;
        let e4 = ept_read(g.tables[0], i4);
        if e4 & 1 == 0 {
            misses.push(0);
            misses.push(1);
            misses.push(2);
            continue;
        }
        let e3 = ept_read(frame_of(e4), i3);
        if e3 & 1 == 0 {
            misses.push(1);
            misses.push(2);
            continue;
        }
        let e2 = ept_read(frame_of(e3), i2);
        if e2 & 1 == 0 {
            misses.push(2);
        }
    }
    let mut fresh: Vec<PhysFrame<Size4KiB>> = Vec::new();
    for _ in 0..misses.len() {
        match shim::alloc_frame() {
            Some(f) => {
                unsafe { zero_frame(f) };
                fresh.push(f);
            }
            None => {
                for f in &fresh {
                    shim::dealloc_frame(*f);
                }
                return -1;
            }
        }
    }
    for i in 0..pages {
        let gpa = base + i * 0x1000;
        let i4 = ((gpa >> 39) & 511) as usize;
        let i3 = ((gpa >> 30) & 511) as usize;
        let i2 = ((gpa >> 21) & 511) as usize;
        let i1 = ((gpa >> 12) & 511) as usize;
        let e4 = ept_read(g.tables[0], i4);
        let (pdpt_f, e3) = if e4 & 1 == 0 {
            let f = fresh.remove(0);
            g.tables.push(f);
            ept_write(g.tables[0], i4, f.start_address().as_u64() | EPT_TABLE);
            (f, f.start_address().as_u64())
        } else {
            (frame_of(e4), ept_read(frame_of(e4), i3))
        };
        let (pd_f, e2) = if e3 & 1 == 0 {
            let f = fresh.remove(0);
            g.tables.push(f);
            ept_write(pdpt_f, i3, f.start_address().as_u64() | EPT_TABLE);
            (f, f.start_address().as_u64())
        } else {
            (frame_of(e3), ept_read(frame_of(e3), i2))
        };
        let pt_f = if e2 & 1 == 0 {
            let f = fresh.remove(0);
            g.tables.push(f);
            ept_write(pd_f, i2, f.start_address().as_u64() | EPT_TABLE);
            f
        } else {
            frame_of(e2)
        };
        ept_write(pt_f, i1, gpa | EPT_MMIO);
    }
    let eptp = g.tables[0].start_address().as_u64();
    drop(guests);
    invept_all(eptp);
    println!(
        "[vmx] guest {} mmio: bar {} of {:02x}:{:02x}.{} at gpa {:#x}, {} pages, uc",
        obj,
        bar,
        sid >> 8,
        (sid >> 3) & 0x1F,
        sid & 7,
        base,
        pages
    );
    size as i64
}
pub fn guest_pi(handle: u64, vector: u64) -> i64 {
    if !vmx_ready() || vector > 255 {
        return -1;
    }
    let Some(obj) = Some(handle) else { return -1; };
    let mut guests = GUESTS.lock();
    let Some(g) = guests.iter_mut().find(|g| g.id == obj) else {
        return -1;
    };
    if vector == 0 {
        g.pi_routed = [0; 4];
        println!("[vmx] guest {}: posted-interrupt routing cleared", g.id);
        return 0;
    }
    g.pi_routed[(vector >> 6) as usize] |= 1 << (vector & 63);
    if PI_ARMED.load(Ordering::Relaxed) {
        println!(
            "[vmx] guest {}: host vector {:#x} -> posted interrupts (nv {:#x})",
            g.id,
            vector,
            PI_VECTOR
        );
    } else {
        println!(
            "[vmx] guest {}: host vector {:#x} -> entry injection (no apicv/vid)",
            g.id,
            vector
        );
    }
    0
}
pub fn guest_device_attach(handle: u64, sid: u64) -> i64 {
    if sid > 0xFFFF || sid == 0 {
        return -1;
    }
    let Some(obj) = Some(handle) else { return -1; };
    let mut guests = GUESTS.lock();
    let Some(g) = guests.iter_mut().find(|g| g.id == obj) else {
        return -1;
    };
    if g.domain.is_none() {
        if !crate::vtd::present() {
            println!("[iommu] no vt-d unit — device stays host-owned");
            return -1;
        }
        let Some(mut dom) = crate::vtd::Domain::new() else {
            println!("[iommu] guest {}: no domain", obj);
            return -1;
        };
        let mut ok = true;
        for (i, f) in g.ram.iter().enumerate() {
            if !dom.map(i as u64 * 0x1000, f.start_address()) {
                println!("[iommu] guest {}: mirror failed at page {}", obj, i);
                ok = false;
                break;
            }
        }
        if !ok {
            return -1;
        }
        println!("[iommu] guest {}: domain {} mirrors {} pages", obj, dom.id, g.ram.len());
        g.domain = Some(dom);
    }
    let did = g.domain.as_mut().unwrap().id;
    match g.domain.as_mut().unwrap().attach(sid as u16) {
        true => {
            println!("[vmx] guest {}: device {:02x}:{:02x}.{} attached to iommu domain {}", g.id, sid >> 8, (sid >> 3) & 0x1F, sid & 7, did);
            0
        }
        false => -1,
    }
}
pub fn guest_device_detach(handle: u64, sid: u64) -> i64 {
    if sid > 0xFFFF || sid == 0 {
        return -1;
    }
    let Some(obj) = Some(handle) else { return -1; };
    let mut guests = GUESTS.lock();
    let Some(g) = guests.iter_mut().find(|g| g.id == obj) else {
        return -1;
    };
    match g.domain.as_mut().map(|d| d.detach(sid as u16)) {
        Some(true) => {
            println!("[vmx] guest {}: device {:02x}:{:02x}.{} detached", g.id, sid >> 8, (sid >> 3) & 0x1F, sid & 7);
            0
        }
        _ => -1,
    }
}
pub fn guest_destroy(handle: u64) -> i64 {
    let Some(obj) = Some(handle) else { return -1; };
    let mut guests = GUESTS.lock();
    let Some(pos) = guests.iter().position(|g| g.id == obj) else {
        return -1;
    };
    let mut g = guests.remove(pos);
    drop(guests);
    let nram = g.ram.len();
    let _ = g.domain.take();
    let mut freed: u64 = 0;
    for f in &g.ram {
        if shim::dealloc_frame(*f) {
            freed += 1;
        }
    }
    for f in &g.tables {
        if shim::dealloc_frame(*f) {
            freed += 1;
        }
    }
    let _ = vmclear(g.vmcs.start_address().as_u64());
    if shim::dealloc_frame(g.vmcs) {
        freed += 1;
    }
    invvpid_all();
    invept_all(g.tables[0].start_address().as_u64());
    println!(
        "[vmx] guest {} destroyed: {} ram frames, {} ept/vmcs frames freed",
        g.id,
        nram,
        freed
    );
    0
}
unsafe fn zero_frame(frame: PhysFrame<Size4KiB>) {
    let virt = shim::phys_to_virt(frame.start_address());
    core::ptr::write_bytes(virt.as_mut_ptr::<u8>(), 0, 4096);
}

// ---------------------------------------------------------------------------
// Silex adaptation layer (replaces Paparaci's caps/task/memory/interrupts).
// The supervisor is a kernel kthread: guest ram is reached through the
// kernel's phys-to-virt window, capabilities collapse to plain guest ids.
mod shim {
    use super::*;
    use crate::mm;

    pub const KCS: u16 = 0x10;
    pub const KDS: u16 = 0x18;
    pub const TSS: u16 = 0x40;
    pub const TIMER_VECTOR: u64 = 32;

    pub fn phys_to_virt(pa: x86_64::PhysAddr) -> VirtAddr {
        VirtAddr::new(mm::p2v(pa.as_u64()))
    }

    pub fn alloc_frame() -> Option<PhysFrame<Size4KiB>> {
        let pfn = mm::frame::alloc_page()?;
        PhysFrame::from_start_address(x86_64::PhysAddr::new((pfn as u64) << 12)).ok()
    }

    pub fn dealloc_frame(f: PhysFrame<Size4KiB>) -> bool {
        let pfn = (f.start_address().as_u64() >> 12) as usize;
        mm::frame::free_pages(pfn, 0);
        true
    }

    /// Contiguous, `align`-aligned run of `pages` 4 KiB frames, returned in
    /// ascending address order. Backed by the buddy allocator's order pages.
    pub fn alloc_frames_aligned(pages: u64, align: u64) -> Option<Vec<PhysFrame<Size4KiB>>> {
        let align_pages = (align >> 12).max(1);
        let mut order = 0usize;
        while (1usize << order) < pages.max(align_pages) as usize {
            order += 1;
        }
        let base = mm::frame::alloc_pages(order)?;
        let base_pa = (base as u64) << 12;
        let mut v = Vec::new();
        for i in 0..pages {
            let f = PhysFrame::from_start_address(x86_64::PhysAddr::new(base_pa + i * 0x1000)).ok()?;
            v.push(f);
        }
        Some(v)
    }

    pub fn tss_base() -> u64 {
        &crate::arch::gdt::percpu().tss as *const _ as u64
    }

    /// Guest exits on external interrupts while the host runs with IF=0 in
    /// some paths; the kernel LAPIC layer does EOI for its own vectors, and
    /// guest-side APIC state lives in the virtual APIC page, so nothing to
    /// do here for the first milestone gate.
    pub fn eoi(_vector: u8) {}

    /// Memory BAR of a host PCI device by bdf id, (addr, size).
    pub fn pci_mem_bar(sid: u64, bar: usize) -> Option<(u64, u64)> {
        if bar > 5 {
            return None;
        }
        let dev = crate::pci::find_bdf((sid >> 8) as u8, ((sid >> 3) & 0x1F) as u8, (sid & 7) as u8)?;
        let b = &dev.bars[bar];
        if !b.mmio || b.addr == 0 || b.size == 0 {
            return None;
        }
        Some((b.addr, b.size))
    }
}

const R_HLT: u64 = 12;
const R_MTF: u64 = 38;

// ---------------------------------------------------------------------------
// First milestone gate (Веха 8, шаг 1): the guest boots straight into long
// mode from a tiny firmware image and answers over port-IO exits into the
// kernel serial log.
pub fn selftest(poweroff_when_done: bool) {
    if !vmx_ready() {
        println!("shizoley: VMX unavailable on this cpu — skip");
        if poweroff_when_done {
            crate::power::poweroff(0);
        }
        return;
    }
    let h = guest_create(16);
    if h < 0 {
        println!("shizoley: FAIL guest_create");
        return;
    }
    let h = h as u64;
    if guest_mode(h, 1) != 0 {
        println!("shizoley: FAIL guest_mode");
        guest_destroy(h);
        return;
    }

    // Guest paging: identity-map the first 1 GiB with 2 MiB leaves so the
    // firmware can run with CR0.PG=1 set by apply_long_mode.
    let alloc_tbl = || -> Option<PhysFrame<Size4KiB>> {
        let f = shim::alloc_frame()?;
        unsafe { zero_frame(f) };
        Some(f)
    };
    let (Some(pml4), Some(pdpt), Some(pd)) = (alloc_tbl(), alloc_tbl(), alloc_tbl()) else {
        println!("shizoley: FAIL guest paging alloc");
        guest_destroy(h);
        return;
    };
    let wr = |f: PhysFrame<Size4KiB>, i: usize, v: u64| unsafe {
        shim::phys_to_virt(f.start_address())
            .as_mut_ptr::<u64>()
            .add(i)
            .write_volatile(v);
    };
    wr(pml4, 0, pdpt.start_address().as_u64() | 0x03);
    wr(pdpt, 0, pd.start_address().as_u64() | 0x03);
    for i in 0..512usize {
        wr(pd, i, (i as u64) << 21 | 0x83);
    }
    let cr3 = pml4.start_address().as_u64();

    // Firmware: mov dx,0x3f8; (mov al,c; out dx,al)*; cli; hlt; jmp $.
    let msg = b"SHIZOLEY GUEST OK\n";
    let mut fw: Vec<u8> = vec![0xBA, 0xF8, 0x03];
    for c in msg {
        fw.push(0xB0);
        fw.push(*c);
        fw.push(0xEE);
    }
    fw.extend_from_slice(&[0xFA, 0xF4, 0xEB, 0xFE]);

    let guests = GUESTS.lock();
    let g = match guests.iter().find(|g| g.id == h) {
        Some(g) => g,
        None => {
            drop(guests);
            println!("shizoley: FAIL guest lookup");
            return;
        }
    };
    let ram0 = shim::phys_to_virt(g.ram[0].start_address());
    drop(guests);
    unsafe {
        let dst = ram0.as_mut_ptr::<u8>();
        core::ptr::copy_nonoverlapping(fw.as_ptr(), dst, fw.len());
    }

    let mut ctl = [0u8; 192];
    ctl[0..8].copy_from_slice(&6u64.to_le_bytes()); // flags: gprs | entry state
    ctl[32..40].copy_from_slice(&0u64.to_le_bytes()); // rip = 0
    ctl[40..48].copy_from_slice(&0x20_000u64.to_le_bytes()); // rsp
    ctl[48..56].copy_from_slice(&cr3.to_le_bytes());

    let mut got = Vec::new();
    let mut ok = false;
    for _ in 0..64 {
        let reason = if first_run(&ctl) {
            vcpu_run(h, Some(&ctl))
        } else {
            vcpu_run(h, None)
        } as u64;
        let guests = GUESTS.lock();
        let out = match guests.iter().find(|g| g.id == h) {
            Some(g) => g.vcpu.out,
            None => [0; 20],
        };
        drop(guests);
        match reason {
            R_IO => {
                let port = out[3];
                if port == 0x3F8 {
                    let c = (out[4] & 0xFF) as u8;
                    got.push(c);
                }
            }
            R_HLT => {
                ok = true;
                break;
            }
            R_PREEMPT_TIMER | R_EXTERNAL_INT => {}
            other => {
                println!(
                    "shizoley: guest exit {} rip {:#x} qual {:#x} phys {:#x}",
                    other,
                    out[1],
                    out[2],
                    out[3]
                );
                break;
            }
        }
        ctl[0..8].copy_from_slice(&0u64.to_le_bytes());
    }
    let _ = guest_destroy(h);
    if ok && got.starts_with(b"SHIZOLEY GUEST OK") {
        println!("shizoley: SELFTEST PASS — guest answered in long mode over PIO");
    } else {
        println!("shizoley: SELFTEST FAIL (hlt {} out {} bytes)", ok, got.len());
    }
}

// ctl carries entry state only on the very first run.
fn first_run(ctl: &[u8; 192]) -> bool {
    let flags = u64::from_le_bytes(ctl[0..8].try_into().unwrap());
    flags & 6 != 0
}

// ---------------------------------------------------------------------------
// Guest Linux loading (Веха 8, шаг 2): parse the bzImage setup header and
// hand the decompressor its 64-bit entry (startup_64) directly, so the guest
// starts in long mode with rdi = boot_params. The decompressor switches to
// its own page tables, so a small identity map is enough to get there.
const IDX_RDI: usize = 5;

// Guest physical to byte helpers for boot_params writes.
fn wr8(g: &Guest, gpa: u64, v: u8) {
    unsafe { *shim::phys_to_virt(x86_64::PhysAddr::new(guest_frame_of(g, gpa))).as_mut_ptr::<u8>().add((gpa & 0xFFF) as usize) = v }
}
fn wr32(g: &Guest, gpa: u64, v: u32) {
    for i in 0..4u64 {
        wr8(g, gpa + i, (v >> (8 * i)) as u8);
    }
}
// Guest physical addresses map 1:1 onto the ept-leaf frames list.
fn guest_frame_of(g: &Guest, gpa: u64) -> u64 {
    let idx = (gpa >> 12) as usize;
    g.ram[idx.min(g.ram.len() - 1)].start_address().as_u64()
}
fn img_header_off(image: &[u8], off: usize) -> u64 {
    if off < image.len() { image[off] as u64 } else { 0 }
}

/// Load a Linux bzImage into the guest and start it in long mode. The image,
/// initrd and cmdline live in host memory; they are copied into guest ram.
/// Returns 0 once the guest printed its first log lines over PIO (checked by
/// the caller through the run loop), -1 on any layout error.
pub fn guest_bzimage_boot(handle: u64, image: &[u8], cmdline: &[u8], initrd: &[u8]) -> i64 {
    if !vmx_ready() || image.len() < 0x300 {
        return -1;
    }
    if &image[0x202..0x206] != b"HdrS" {
        println!("shizoley: not a bzImage (HdrS missing)");
        return -1;
    }
    let mut guests = GUESTS.lock();
    let Some(g) = guests.iter_mut().find(|g| g.id == handle) else {
        return -1;
    };
    let ram_bytes = (g.ram.len() as u64) << 12;
    let setup_sects = image[0x1F1] as usize;
    let blob_off = (setup_sects.max(1) + 1) * 512;
    if blob_off >= image.len() {
        println!("shizoley: bad bzImage setup sectors {}", setup_sects);
        return -1;
    }
    let min_align = (image[0x23A] as u64).max(11); // power of two, at least 2 MiB
    let align = 1u64 << min_align.min(21);
    let cmd_max = rd32_hdr(image, 0x238).max(2048) as usize;
    if cmdline.len() > cmd_max {
        println!("shizoley: cmdline {} > kernel limit {}", cmdline.len(), cmd_max);
        return -1;
    }
    // Layout: [boot_params 4K][cmdline 4K][blob][initrd], all aligned.
    let bp_base = 0x10_000u64; // low guest memory, well below the blob
    let cmd_base = bp_base + 0x1000;
    let kload = (cmd_base + 0x1000 + align - 1) & !(align - 1);
    let blob_end = kload + (image.len() - blob_off) as u64;
    let initrd_base = (blob_end + 0x1F_FFFF) & !0x1F_FFFF;
    let end = initrd_base + initrd.len() as u64;
    if end > ram_bytes {
        println!("shizoley: guest too small for image+initrd ({} > {})", end, ram_bytes);
        return -1;
    }
    // Copy image tail (the compressed kernel blob) into kload.
    unsafe {
        let dst = shim::phys_to_virt(x86_64::PhysAddr::new(guest_frame_of(g, kload)));
        core::ptr::copy_nonoverlapping(image[blob_off..].as_ptr(), dst.as_mut_ptr::<u8>(), image.len() - blob_off);
    }
    if !initrd.is_empty() {
        unsafe {
            let dst = shim::phys_to_virt(x86_64::PhysAddr::new(guest_frame_of(g, initrd_base)));
            core::ptr::copy_nonoverlapping(initrd.as_ptr(), dst.as_mut_ptr::<u8>(), initrd.len());
        }
    }
    // cmdline page, NUL-terminated.
    unsafe {
        let dst = shim::phys_to_virt(x86_64::PhysAddr::new(guest_frame_of(g, cmd_base)));
        let p = dst.as_mut_ptr::<u8>();
        core::ptr::write_bytes(p, 0, 0x1000);
        core::ptr::copy_nonoverlapping(cmdline.as_ptr(), p, cmdline.len().min(0xFFF));
    }
    // boot_params: zero page + setup header copy at its fixed offset.
    unsafe {
        let dst = shim::phys_to_virt(x86_64::PhysAddr::new(guest_frame_of(g, bp_base)));
        let p = dst.as_mut_ptr::<u8>();
        core::ptr::write_bytes(p, 0, 0x1000);
        core::ptr::copy_nonoverlapping(image.as_ptr().add(0x1F1), p.add(0x1F1), 0x10F);
    }
    wr32(g, bp_base + 0x228, cmd_base as u32);          // cmd_line_ptr
    wr32(g, bp_base + 0x218, initrd_base as u32);       // ramdisk_image
    wr32(g, bp_base + 0x21C, initrd.len() as u32);      // ramdisk_size
    wr32(g, bp_base + 0xC0, (initrd_base >> 32) as u32); // ext_ramdisk_image
    wr32(g, bp_base + 0xC4, ((initrd.len() as u64) >> 32) as u32);
    wr8(g, bp_base + 0x210, 0xFF);                      // loader_type: generic
    wr8(g, bp_base + 0x211, 0x80);                      // loadflags: loaded high
    // 64-bit entry: startup_64 sits 0x200 into the decompressor blob.
    let entry = kload + 0x200;
    drop(guests);

    // Identity map 1 GiB so the decompressor can run until it installs its
    // own page tables.
    let Some(cr3) = guest_identity_cr3() else {
        println!("shizoley: FAIL guest paging alloc (bzimage)");
        return -1;
    };
    guest_mode(handle, 1);
    let mut ctl = [0u8; 192];
    ctl[0..8].copy_from_slice(&7u64.to_le_bytes()); // gprs | entry state
    ctl[32..40].copy_from_slice(&entry.to_le_bytes());       // rip
    ctl[40..48].copy_from_slice(&(bp_base).to_le_bytes());   // rsp (grows down)
    ctl[48..56].copy_from_slice(&cr3.to_le_bytes());         // cr3
    let mut gprs = [0u64; 16];
    gprs[IDX_RDI] = bp_base;
    for (i, v) in gprs.iter().enumerate() {
        ctl[64 + i * 8..64 + i * 8 + 8].copy_from_slice(&v.to_le_bytes());
    }
    println!("shizoley: guest linux entry {:#x} bp {:#x} initrd {:#x}({}B) cmdline {:?}", entry, bp_base, initrd_base, initrd.len(), core::str::from_utf8(cmdline).unwrap_or(""));
    let got = guest_pio_run(handle, &ctl, 60000, 20_000_000_000);
    if window(&got, b"Booting the kernel") || window(&got, b"Booting Linux") {
        0
    } else {
        -1
    }
}

// substring search over the collected guest log
fn window(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn rd32_hdr(image: &[u8], off: usize) -> u32 {
    let mut v = 0u32;
    for i in 0..4 {
        v |= (img_header_off(image, off + i) as u32) << (8 * i);
    }
    v
}

// Identity page tables shared by firmware and linux guests.
fn guest_identity_cr3() -> Option<u64> {
    let alloc_tbl = || -> Option<PhysFrame<Size4KiB>> {
        let f = shim::alloc_frame()?;
        unsafe { zero_frame(f) };
        Some(f)
    };
    let pml4 = alloc_tbl()?;
    let pdpt = alloc_tbl()?;
    let pd = alloc_tbl()?;
    let wr = |f: PhysFrame<Size4KiB>, i: usize, v: u64| unsafe {
        shim::phys_to_virt(f.start_address())
            .as_mut_ptr::<u64>()
            .add(i)
            .write_volatile(v);
    };
    wr(pml4, 0, pdpt.start_address().as_u64() | 0x03);
    wr(pdpt, 0, pd.start_address().as_u64() | 0x03);
    for i in 0..512usize {
        wr(pd, i, (i as u64) << 21 | 0x83);
    }
    Some(pml4.start_address().as_u64())
}

// Run the guest until it stops printing, hits hlt, or the iteration/time
// budget runs out; collect the bytes it wrote to the serial port.
fn guest_pio_run(handle: u64, first_ctl: &[u8; 192], max_exits: usize, budget_ns: u64) -> Vec<u8> {
    let t0 = rdtsc();
    let khz = crate::time::tsc_khz().max(1);
    let mut got = Vec::new();
    for i in 0..max_exits {
        let reason = if i == 0 {
            vcpu_run(handle, Some(first_ctl))
        } else {
            vcpu_run(handle, None)
        } as u64;
        let guests = GUESTS.lock();
        let out = match guests.iter().find(|g| g.id == handle) {
            Some(g) => g.vcpu.out,
            None => [0; 20],
        };
        drop(guests);
        match reason {
            R_IO => {
                if out[3] == 0x3F8 {
                    got.push((out[4] & 0xFF) as u8);
                }
            }
            R_HLT => break,
            R_EPT_VIOLATION | R_EPT_MISCONFIG => {
                println!(
                    "shizoley: guest ept exit rip {:#x} gpa {:#x}",
                    out[1], out[3]
                );
                break;
            }
            R_MTF => { /* handled in the exit path; keep running */ }
            _ => {}
        }
        if (rdtsc() - t0) / khz > budget_ns / 1_000_000 {
            break;
        }
    }
    got
}


// ---------------------------------------------------------------------------
// MSI/MSI-X passthrough (Веха 8, шаг 3): the guest programs MSI-X entries of
// an assigned device; its stores land on the real device table through an
// MTF single-stepped write-trap, and each unmasked entry is re-routed onto a
// host MSI vector that injects the guest vector back through entry injection.
const PROC_MTF: u64 = 1 << 14;

pub struct MsixState {
    sid: u16,
    bar: usize,
    table_gpa: u64,
    table_pages: u32,
    pending: Option<u64>,
    routes: Vec<(usize, u8)>,
}

/// Arm a write-trap on a device MSI-X table so guest vector programming is
/// intercepted and re-routed. Requires guest_mmio_map for the BAR first.
pub fn guest_msix_arm(handle: u64, sid: u64, bar: u64, table_off: u64, table_size: u64) -> i64 {
    if !vmx_ready() || bar > 5 || table_size == 0 {
        return -1;
    }
    let Some((base, size)) = shim::pci_mem_bar(sid, bar as usize) else {
        println!("[vmx] msix: no mem bar {} of device {:02x}:{:02x}.{}", bar, sid >> 8, (sid >> 3) & 0x1F, sid & 7);
        return -1;
    };
    if table_off + table_size > size {
        return -1;
    }
    let pages = table_size.div_ceil(0x1000) as u32;
    let mut guests = GUESTS.lock();
    let Some(g) = guests.iter_mut().find(|g| g.id == handle) else {
        return -1;
    };
    if !g.domain.as_ref().is_some_and(|d| d.holds(sid as u16)) {
        println!("[vmx] msix: device {:02x}:{:02x}.{} not attached", sid >> 8, (sid >> 3) & 0x1F, sid & 7);
        return -1;
    }
    let table_gpa = base + table_off;
    for p in 0..pages {
        let gpa = table_gpa + p as u64 * 0x1000;
        ept_leaf_write_bit(g, gpa, false);
    }
    g.msix = Some(MsixState {
        sid: sid as u16,
        bar: bar as usize,
        table_gpa,
        table_pages: pages,
        pending: None,
        routes: Vec::new(),
    });
    println!(
        "[vmx] guest {}: msix armed at gpa {:#x} ({} pages, device {:02x}:{:02x}.{})",
        g.id, table_gpa, pages, sid >> 8, (sid >> 3) & 0x1F, sid & 7
    );
    0
}

// Find (creating if needed) the EPT 4 KiB leaf slot for gpa.
fn ept_leaf_slot(g: &Guest, gpa: u64, create: bool) -> Option<*mut u64> {
    let i4 = ((gpa >> 39) & 511) as usize;
    let i3 = ((gpa >> 30) & 511) as usize;
    let i2 = ((gpa >> 21) & 511) as usize;
    let i1 = ((gpa >> 12) & 511) as usize;
    let mut walk = g.tables[0];
    for (idx, need) in [(i4, false), (i3, false), (i2, true)] {
        let cur = unsafe {
            shim::phys_to_virt(walk.start_address())
                .as_mut_ptr::<u64>()
                .add(idx)
                .read_volatile()
        };
        if cur & 1 == 0 {
            if !create {
                return None;
            }
            let f = shim::alloc_frame()?;
            unsafe { zero_frame(f) };
            unsafe {
                shim::phys_to_virt(walk.start_address())
                    .as_mut_ptr::<u64>()
                    .add(idx)
                    .write_volatile(f.start_address().as_u64() | EPT_TABLE);
            }
            walk = f;
        } else {
            let phys = cur & 0x000F_FFFF_FFFF_F000;
            walk = PhysFrame::from_start_address(x86_64::PhysAddr::new(phys)).ok()?;
        }
        let _ = need;
    }
    Some(unsafe {
        shim::phys_to_virt(walk.start_address())
            .as_mut_ptr::<u64>()
            .add(i1)
    })
}

// Toggle EPT_W on the 4 KiB leaf covering gpa.
fn ept_leaf_write_bit(g: &Guest, gpa: u64, allow: bool) {
    if let Some(slot) = ept_leaf_slot(g, gpa, allow) {
        unsafe {
            let e = slot.read_volatile();
            if e & 1 == 0 {
                return;
            }
            if allow {
                slot.write_volatile(e | EPT_W);
            } else {
                slot.write_volatile(e & !EPT_W);
            }
        }
        let _ = vmclear(g.vmcs.start_address().as_u64());
        invept_all(g.tables[0].start_address().as_u64());
    }
}

// After the guest's store reached the device: read the entry back from the
// host table and program the host route that injects the guest vector.
fn msix_route_update(g: &mut Guest, gpa: u64) {
    let Some(m) = g.msix.as_ref() else { return };
    let index = ((gpa - m.table_gpa) >> 4) as usize;
    let Some(dev) = crate::pci::find_bdf((m.sid >> 8) as u8, ((m.sid >> 3) & 0x1F) as u8, (m.sid & 7) as u8) else {
        return;
    };
    let Some((addr_lo, addr_hi, data, ctl)) = host_msix_read(&dev, m.bar, m.table_gpa as usize - 0, index, m.table_gpa) else {
        return;
    };
    let _ = (addr_lo, addr_hi);
    if ctl & (1 << 31) != 0 {
        return; // entry masked, nothing to route
    }
    let guest_vec = (data & 0xFF) as u8;
    let ctx = ((g.id as usize) << 16) | guest_vec as usize;
    let Some(host_vec) = crate::irq::alloc_msi_ctx(msix_irq, ctx) else {
        println!("[vmx] msix: no host vector for guest vec {}", guest_vec);
        return;
    };
    host_msix_route(&dev, m.bar, m.table_gpa, index, host_vec);
    let m = g.msix.as_mut().unwrap();
    if let Some((_, old)) = m.routes.iter_mut().find(|(i, _)| *i == index) {
        crate::irq::free_msi(*old);
        *old = host_vec;
    } else {
        m.routes.push((index, host_vec));
    }
    println!(
        "[vmx] guest {}: msix entry {} routed: guest vec {} -> host vec {}",
        g.id, index, guest_vec, host_vec
    );
}

// Read one 16-byte MSI-X entry from the host device table.
fn host_msix_read(
    dev: &alloc::sync::Arc<crate::pci::Dev>,
    bar: usize,
    _table_gpa_host_marker: usize,
    index: usize,
    table_gpa: u64,
) -> Option<(u32, u32, u32, u32)> {
    let Some(c) = dev.cap(0x11) else { return None };
    let t = dev.r32(c + 4);
    let bir = (t & 7) as usize;
    let off = (t & !7u32) as u64;
    let n = ((dev.r16(c + 2) & 0x7ff) + 1) as usize;
    if index >= n {
        return None;
    }
    let _ = (bar, table_gpa);
    let table = dev.map_bar(bir, off, n as u64 * 16);
    let e = (table + index as u64 * 16) as *const u32;
    unsafe {
        Some((
            core::ptr::read_volatile(e),
            core::ptr::read_volatile(e.add(1)),
            core::ptr::read_volatile(e.add(2)),
            core::ptr::read_volatile(e.add(3)),
        ))
    }
}

// Overwrite one host MSI-X entry with a route to a host vector.
fn host_msix_route(dev: &alloc::sync::Arc<crate::pci::Dev>, _bar: usize, _table_gpa: u64, index: usize, vec: u8) {
    let Some(c) = dev.cap(0x11) else { return };
    let t = dev.r32(c + 4);
    let bir = (t & 7) as usize;
    let off = (t & !7u32) as u64;
    let n = ((dev.r16(c + 2) & 0x7ff) + 1) as usize;
    if index >= n {
        return;
    }
    let table = dev.map_bar(bir, off, n as u64 * 16);
    let (addr, data) = crate::irq::msi_message(vec);
    let e = (table + index as u64 * 16) as *mut u32;
    unsafe {
        core::ptr::write_volatile(e, addr as u32);
        core::ptr::write_volatile(e.add(1), (addr >> 32) as u32);
        core::ptr::write_volatile(e.add(2), data);
        core::ptr::write_volatile(e.add(3), 0);
    }
}

// Host interrupt handler for a routed MSI-X entry: re-inject the guest vector.
fn msix_irq(_vec: u8, ctx: usize) {
    let handle = (ctx >> 16) as u64;
    let guest_vec = (ctx & 0xFFFF) as u64;
    let mut guests = GUESTS.lock();
    if let Some(g) = guests.iter_mut().find(|g| g.id == handle) {
        g.vcpu.pending_irq = guest_vec as u8;
    }
}

// ---------------------------------------------------------------------------
// execbuf/scanout channel (Веха 8, шаг 4): a shared-memory ring plus a
// scanout region carved out of the guest's tail ram; the guest pokes the host
// with a vmmcall and the supervisor drains the ring from the kernel side.
pub const EXECBUF_MAGIC: u32 = 0x5348_4558; // "SHEX"
pub const EXECBUF_SLOTS: usize = 16;

/// Reserve a ring + scanout window at the tail of guest ram; returns
/// (ring_gpa, scanout_gpa).
pub fn guest_shm_attach(handle: u64, ring_pages: u64, scanout_pages: u64) -> i64 {
    if !vmx_ready() || ring_pages == 0 || scanout_pages == 0 {
        return -1;
    }
    let mut guests = GUESTS.lock();
    let Some(g) = guests.iter_mut().find(|g| g.id == handle) else {
        return -1;
    };
    let need = (ring_pages + scanout_pages) as usize;
    if need >= g.ram.len() {
        return -1;
    }
    let ring_gpa = ((g.ram.len() - need) as u64) << 12;
    let scanout_gpa = ring_gpa + ring_pages * 0x1000;
    unsafe {
        let hdr = shim::phys_to_virt(x86_64::PhysAddr::new(guest_frame_of(g, ring_gpa))).as_mut_ptr::<u32>();
        core::ptr::write_volatile(hdr, EXECBUF_MAGIC);
        core::ptr::write_volatile(hdr.add(1), 0); // head (guest produces)
        core::ptr::write_volatile(hdr.add(2), 0); // tail (host consumes)
        core::ptr::write_volatile(hdr.add(3), EXECBUF_SLOTS as u32);
    }
    println!(
        "[vmx] guest {}: execbuf ring {:#x} scanout {:#x} ({}+{} pages)",
        g.id, ring_gpa, scanout_gpa, ring_pages, scanout_pages
    );
    g.shm = Some((ring_gpa, scanout_gpa));
    0
}

/// One drained execbuf message (the guest fills slot bytes; vmcall arg0 is
/// echoed in msg[0]).
pub fn execbuf_poll(handle: u64) -> Option<([u64; 8], u64)> {
    let mut guests = GUESTS.lock();
    let g = guests.iter_mut().find(|g| g.id == handle)?;
    let (ring_gpa, scanout_gpa) = g.shm?;
    let v = unsafe {
        shim::phys_to_virt(x86_64::PhysAddr::new(guest_frame_of(g, ring_gpa))).as_mut_ptr::<u32>()
    };
    let magic = unsafe { core::ptr::read_volatile(v) };
    if magic != EXECBUF_MAGIC {
        return None;
    }
    let head = unsafe { core::ptr::read_volatile(v.add(1)) } as usize;
    let tail = unsafe { core::ptr::read_volatile(v.add(2)) } as usize;
    if ((head.wrapping_sub(tail)) as usize) % (EXECBUF_SLOTS * 2) >= EXECBUF_SLOTS {
        return None;
    }
    if head == tail {
        return None;
    }
    let slot = (tail % EXECBUF_SLOTS) as u64;
    let base = shim::phys_to_virt(x86_64::PhysAddr::new(guest_frame_of(g, ring_gpa)));
    let mut msg = [0u64; 8];
    unsafe {
        let p = base.as_mut_ptr::<u64>().add(4 + slot as usize * 8);
        for (i, m) in msg.iter_mut().enumerate() {
            *m = core::ptr::read_volatile(p.add(i));
        }
        core::ptr::write_volatile(v.add(2), (tail.wrapping_add(1)) as u32);
    }
    Some((msg, scanout_gpa))
}

/// Copy the guest scanout region into a host framebuffer (32bpp linear).
pub fn scanout_blit(handle: u64, fb_base: u64, fb_stride: u64, w: u64, h: u64) -> bool {
    let mut guests = GUESTS.lock();
    let Some(g) = guests.iter_mut().find(|g| g.id == handle) else {
        return false;
    };
    let Some((_, scanout_gpa)) = g.shm else {
        return false;
    };
    let src = shim::phys_to_virt(x86_64::PhysAddr::new(guest_frame_of(g, scanout_gpa))).as_u64();
    let mut dst = fb_base;
    let mut srcp = src;
    unsafe {
        for _ in 0..h.min(4096) {
            let n = (w.min(fb_stride / 4) * 4) as usize;
            core::ptr::copy_nonoverlapping(srcp as *const u8, dst as *mut u8, n);
            srcp += w * 4;
            dst += fb_stride;
        }
    }
    true
}

/// Kernel-side Linux guest boot, driven by shizoley-guest=... on the kernel
/// command line. Reads the bzImage (and optional initrd) from the root fs,
/// starts the guest in long mode and mirrors its serial log into the kernel
/// log. Intended for real hardware or KVM hosts; in TCG qemu there is no VMX.
/// Find an AMD VGA-class device for automatic attach (vendor 0x1002).
fn find_amd_vga() -> Option<(u8, u8, u8)> {
    for bus in 0..=255u8 {
        for dev in 0..32u8 {
            for func in 0..8u8 {
                if let Some(d) = crate::pci::find_bdf(bus, dev, func) {
                    if d.vendor == 0x1002 && (d.class >> 8) & 0xFFFF == 0x0300 {
                        return Some((bus, dev, func));
                    }
                }
            }
        }
    }
    None
}

pub fn guest_boot_kthread(image_path: &[u8], initrd_path: Option<Vec<u8>>, cmdline: Vec<u8>, poweroff_when_done: bool, attach: Option<u64>) {
    if !vmx_ready() {
        println!("shizoley: no VMX on this cpu — guest boot skipped");
        return;
    }
    let Ok(inode) = crate::fs::resolve_inode(None, image_path, true) else {
        println!(
            "shizoley: guest image {} not found",
            core::str::from_utf8(image_path).unwrap_or("?")
        );
        return;
    };
    let st = inode.stat();
    let mut img = alloc::vec![0u8; st.size as usize];
    let mut off = 0u64;
    while (off as usize) < img.len() {
        let n = {
            let mut b = &mut img[off as usize..];
            inode.read_at(off, &mut crate::fs::IoBuf::K(&mut b), None).unwrap_or(0)
        };
        if n == 0 {
            break;
        }
        off += n as u64;
    }
    if off < img.len() as u64 {
        println!("shizoley: short read of {} ({}/{})", core::str::from_utf8(image_path).unwrap_or("?"), off, img.len());
        return;
    }
    let mut initrd = Vec::new();
    if let Some(p) = &initrd_path {
        match crate::fs::resolve_inode(None, p, true) {
            Ok(i) => {
                let s = i.stat();
                initrd = alloc::vec![0u8; s.size as usize];
                let mut o = 0u64;
                while (o as usize) < initrd.len() {
                    let n = {
                        let mut b = &mut initrd[o as usize..];
                        i.read_at(o, &mut crate::fs::IoBuf::K(&mut b), None).unwrap_or(0)
                    };
                    if n == 0 { break; }
                    o += n as u64;
                }
            }
            Err(_) => println!("shizoley: initrd {} not found — booting without", core::str::from_utf8(p).unwrap_or("?")),
        }
    }
    let ram_pages = ((img.len() + initrd.len() + 8 * 1024 * 1024 + 0xFFF) / 0x1000) as u64;
    let h = guest_create(ram_pages.clamp(16, GUEST_MAX_PAGES));
    if h < 0 {
        println!("shizoley: guest_create failed for linux guest");
        return;
    }
    let h = h as u64;
    // resolve the device to hand to the guest: explicit sid or auto-detect
    let sid = match attach {
        Some(sid) if sid > 0 => Some(sid),
        Some(_) | None => find_amd_vga().map(|(b, d, f)| ((b as u64) << 8) | ((d as u64) << 3) | f as u64),
    };
    match sid {
        Some(sid) => {
            if guest_device_attach(h, sid) == 0 {
                for bar in 0..6u64 {
                    let r = guest_mmio_map(h, sid, bar);
                    if r == 0 {
                        println!("shizoley: guest bar {} of {:02x}:{:02x}.{} mapped", bar, sid >> 8, (sid >> 3) & 0x1F, sid & 7);
                    }
                }
                // MSI-X write-traps so guest vector programming re-routes
                let _ = guest_msix_arm(h, sid, 0, 0, 0x1000);
            } else {
                println!("shizoley: guest device attach failed — booting guest without the card");
            }
        }
        None => println!("shizoley: no AMD VGA device found — guest boots without a card"),
    }
    let got = guest_bzimage_boot(h, &img, &cmdline, &initrd);
    if got == 0 {
        println!("shizoley: guest linux booting — first log lines above");
    } else {
        println!("shizoley: guest linux boot FAILED (no decompressor output)");
    }
    let _ = guest_destroy(h);
    if poweroff_when_done {
        crate::power::poweroff(if got == 0 { 0 } else { 1 });
    }
}
