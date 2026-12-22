






core::arch::global_asm!(
    r#"
.set KVMA, 0xffffffff80000000

.section .note.pvh, "a"
.balign 4
.long 4
.long 8
.long 18
.asciz "Xen"
.balign 4
.quad _pvh_start - KVMA

.section .boot.text, "ax"
.code32
.global _pvh_start
_pvh_start:
    cli
    cld
    /* In: ebx = start_info (physical, < 4 GiB). It carries the kernel
       relocation plan: at +56 src, +64 dst, +72 size, +80 delta (all u64,
       values < 4 GiB). The loader stages the image high because real
       firmware often occupies the linked base (0x200000) itself; this stub
       adjusts every linked physical address by delta and, once boot
       services are gone, copies the image to its linked location and jumps
       into the copy. */
    mov %ebx, %esi
    movl 80(%esi), %ebx        /* delta = staging - linked base */
    mov $0x3f8, %edx
    mov $'1', %al
    out %al, %dx
    mov $(boot_stack_top - KVMA), %esp
    add %ebx, %esp

    /* zero .bss (boot tables and stack live outside it) */
    mov $(__bss_start - KVMA), %edi
    add %ebx, %edi
    mov $(__bss_end - KVMA), %ecx
    add %ebx, %ecx
    sub %edi, %ecx
    xor %eax, %eax
    rep stosb

    /* 2048 x 2 MiB PD entries = 4 GiB (leaf entries hold physical frame
       numbers, which stay correct under any staging address) */
    mov $(boot_pd - KVMA), %edi
    add %ebx, %edi
    xor %ecx, %ecx
1:  mov %ecx, %eax
    shl $21, %eax
    or $0x83, %eax
    mov %eax, (%edi,%ecx,8)
    movl $0, 4(%edi,%ecx,8)
    inc %ecx
    cmp $2048, %ecx
    jb 1b

    /* CR4: PAE | PGE | OSFXSR | OSXMMEXCPT */
    mov %cr4, %eax
    or $((1<<5) | (1<<7) | (1<<9) | (1<<10)), %eax
    mov %eax, %cr4
    /* The static PML4/PDPT pointer entries were linked at the old base:
       retarget every "boot_pd - KVMA + flags" pointer at the staging copy
       before turning paging on. */
    mov $(boot_pml4 - KVMA), %eax
    add %ebx, %eax
    mov (%eax), %edx
    add %ebx, %edx
    mov %edx, (%eax)
    mov 2048(%eax), %edx
    add %ebx, %edx
    mov %edx, 2048(%eax)
    mov 4088(%eax), %edx
    add %ebx, %edx
    mov %edx, 4088(%eax)
    mov $(boot_pdpt_low - KVMA), %eax
    add %ebx, %eax
    mov $4, %ecx
p1: mov (%eax), %edx
    add %ebx, %edx
    mov %edx, (%eax)
    add $8, %eax
    dec %ecx
    jnz p1
    mov $(boot_pdpt_high - KVMA), %eax
    add $4080, %eax
    add %ebx, %eax
    mov (%eax), %edx
    add %ebx, %edx
    mov %edx, (%eax)
    mov 8(%eax), %edx
    add %ebx, %edx
    mov %edx, 8(%eax)
    mov $(boot_pml4 - KVMA), %eax
    add %ebx, %eax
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
    /* GDTR base field points at the linked copy of the GDT: patch it to the
       staging address (the patched descriptor is copied along with the
       image; the second entry reloads nothing, so it stays correct). */
    mov $(boot_gdtr - KVMA), %eax
    add %ebx, %eax
    add %ebx, 2(%eax)
    lgdt (%eax)
    /* early fault guard: real firmware can leave the loader running with
       no usable IDT once boot services are gone; any exception in the stub
       or before the kernel's trap::init would triple-fault into an instant
       reset (the machine boots back into Windows with no message). Install
       our own IDT so every fault prints to COM1 and paints the screen red. */
    mov $(early_idtr - KVMA), %eax
    add %ebx, %eax
    add %ebx, 2(%eax)
    movl 88(%esi), %edx        /* start_info->fb_paddr */
    mov $(early_fb_paddr - KVMA), %edi
    add %ebx, %edi
    mov %edx, (%edi)
    movl 96(%esi), %edx        /* pitch */
    mov %edx, 8(%edi)
    movl 104(%esi), %edx       /* width */
    mov %edx, 16(%edi)
    movl 112(%esi), %edx       /* height */
    mov %edx, 24(%edi)
    movl 120(%esi), %edx       /* bpp */
    mov %edx, 32(%edi)
    /* build the early IDT at run time: 32 trampolines (push $vec; jmp
       ehcommon) in early_idt_gen plus one interrupt gate each in
       early_idt_tbl. All addresses are staging-relative (+delta); the
       image copy carries both to the linked base, and IDTR keeps pointing
       at the staging table whose gates reach staging code via rel32. */
    mov $(early_idt_tbl - KVMA), %ebp
    add %ebx, %ebp             /* gate table (staging) */
    mov $(early_idt_gen - KVMA), %edi
    add %ebx, %edi             /* trampoline code (staging) */
    xor %ecx, %ecx             /* vector */
idtloop: movb $0x68, (%edi)         /* push imm32 (sign-extended in 64-bit) */
    mov %ecx, %eax
    mov %eax, 1(%edi)
    movb $0xE9, 5(%edi)        /* jmp rel32 */
    mov $(ehcommon - KVMA), %eax
    add %ebx, %eax             /* ehcommon (staging) */
    lea 10(%edi), %edx
    sub %edx, %eax
    mov %eax, 6(%edi)
    mov %edi, %eax             /* trampoline address */
    mov %ecx, %edx
    shl $4, %edx
    add %ebp, %edx             /* gate entry */
    mov %ax, (%edx)
    movw $0x0008, 2(%edx)
    movb $0, 4(%edx)
    movb $0x8E, 5(%edx)
    mov %ax, 6(%edx)
    movl $0, 8(%edx)           /* staging lives below 4 GiB */
    movl $0, 12(%edx)
    add $10, %edi
    inc %ecx
    cmp $32, %ecx
    jb idtloop
    mov $(early_idtr - KVMA), %eax
    add %ebx, %eax
    lidt (%eax)
    /* far jump through memory: the immediate form would carry the linked
       address, which is wrong while we still run in the staging copy */
    mov $(long_entry - KVMA), %eax
    add %ebx, %eax
    pushl $0x10
    pushl %eax
    mov $'2', %al
    out %al, %dx
    lret

.code64
long_entry:
    mov $0x18, %eax
    mov %eax, %ds
    mov %eax, %es
    mov %eax, %ss
    xor %eax, %eax
    mov %eax, %fs
    mov %eax, %gs
    test %ebx, %ebx
    jz 3f
    /* first entry, still in the staging copy: temporary stack there, then
       copy the image down to its linked location and jump into the copy */
    movabs $(boot_stack_top - KVMA), %rsp
    add %rbx, %rsp
    mov %esi, %r12d            /* start_info */
    movl 56(%r12), %esi        /* staging src */
    movl 64(%r12), %edi        /* linked dst */
    movl 72(%r12), %ecx        /* image size */
    mov $'3', %al
    out %al, %dx
    rep movsb
    mov $'4', %al
    out %al, %dx
    /* the copy's table pointers still carry the staging bias: point them
       back at the linked locations */
    mov $(boot_pml4 - KVMA), %eax
    mov (%eax), %rdx
    sub %rbx, %rdx
    mov %rdx, (%eax)
    mov 2048(%eax), %rdx
    sub %rbx, %rdx
    mov %rdx, 2048(%eax)
    mov 4088(%eax), %rdx
    sub %rbx, %rdx
    mov %rdx, 4088(%eax)
    mov $(boot_pdpt_low - KVMA), %eax
    mov $4, %ecx
q1: mov (%eax), %rdx
    sub %rbx, %rdx
    mov %rdx, (%eax)
    add $8, %eax
    dec %ecx
    jnz q1
    mov $(boot_pdpt_high - KVMA), %eax
    add $4080, %eax
    mov (%eax), %rdx
    sub %rbx, %rdx
    mov %rdx, (%eax)
    mov 8(%eax), %rdx
    sub %rbx, %rdx
    mov %rdx, 8(%eax)
    mov %r12d, %esi            /* start_info back where the linked path expects it */
    movabs $(long_entry - KVMA), %rax   /* now occupied by the copy */
    xor %ebx, %ebx
    jmp *%rax
    /* 32 long-mode interrupt gates so any early exception lands in the
       diagnostic handler instead of resetting the machine. */
ehcommon:
    cli
    mov %cr2, %r8
    mov (%rsp), %r11           /* pushed vector */
    mov 8(%rsp), %r9           /* error code or RIP depending on vector */
    mov 16(%rsp), %r10         /* RIP or error code */
    mov $0x3f8, %dx
    mov $'E', %al
    out %al, %dx
    mov $'F', %al
    out %al, %dx
    mov $' ', %al
    out %al, %dx
    mov %r11, %rax
    mov $2, %r11d
    call phex
    mov $' ', %al
    out %al, %dx
    mov $'R', %al
    out %al, %dx
    mov $'I', %al
    out %al, %dx
    mov $'P', %al
    out %al, %dx
    mov %r10, %rax
    mov $16, %r11d
    call phex
    mov $' ', %al
    out %al, %dx
    mov $'C', %al
    out %al, %dx
    mov $'2', %al
    out %al, %dx
    mov %r8, %rax
    mov $16, %r11d
    call phex
    /* paint the top of the framebuffer red so the fault is visible on a
       machine without serial (identity map covers only < 4 GiB) */
    movabs $(early_fb_paddr - KVMA), %rax
    mov (%rax), %r12
    movabs $(early_fb_bpp - KVMA), %rax
    mov (%rax), %rcx
    cmp $32, %ecx
    jne 5f
    test %r12, %r12
    jz 5f
    movabs $0x100000000, %rax
    cmp %rax, %r12
    jae 5f
    movabs $(early_fb_pitch - KVMA), %rax
    mov (%rax), %r13
    movabs $(early_fb_width - KVMA), %rax
    mov (%rax), %r14
    movabs $(early_fb_height - KVMA), %rax
    mov (%rax), %r15
    mov $48, %rax
    cmp %r15, %rax
    jb 6f
    mov %r15, %rax
6:  mov %rax, %r15             /* rows to paint */
    test %r14, %r14
    jz 5f
    mov %r13, %rax
    shr $3, %rax               /* pitch / 8 */
    mov %rax, %r13             /* qwords per row */
    movabs $0xFFFF0000FFFF0000, %rax
7:  mov %r12, %rdi
    mov %r13, %rcx
    rep stosq
    add %r13, %r13
    add %r13, %r13
    add %r13, %r13
    add %r13, %r12             /* next row: += qwords * 8 */
    dec %r15
    jnz 7b
5:  hlt
    jmp 5b
phex:
    /* print the low %r11d nibbles of %rax as hex to COM1 (%dx = port) */
    shl $2, %r11d
    mov $64, %ecx
    sub %r11d, %ecx
    mov %r11b, %cl
    rol %cl, %rax
phx1:
    rol $4, %rax
    mov %rax, %rcx
    and $0x0F, %cl
    mov $'0', %al
    cmp $10, %cl
    jb phx2
    add $'a'-'0'-10, %al
phx2:
    add %cl, %al
    out %al, %dx
    dec %r11d
    jnz phx1
    ret

3:  /* second entry: the linked copy, standard boot path */
    mov %esi, %edi             /* start_info for kmain */
    movabs $boot_stack_top, %rsp
    mov $'5', %al
    mov $0x3f8, %edx
    out %al, %dx
    xor %ebp, %ebp
    movabs $kmain, %rax
    call *%rax
2:  hlt
    jmp 2b

.section .data.boot, "aw"
.balign 4096
.global boot_pml4
boot_pml4:
    .quad boot_pdpt_low - KVMA + 3
    .fill 255, 8, 0
    .quad boot_pdpt_low - KVMA + 3
    .fill 254, 8, 0
    .quad boot_pdpt_high - KVMA + 3
boot_pdpt_low:
    .quad boot_pd - KVMA + 0x0003
    .quad boot_pd - KVMA + 0x1003
    .quad boot_pd - KVMA + 0x2003
    .quad boot_pd - KVMA + 0x3003
    .fill 508, 8, 0
boot_pdpt_high:
    .fill 510, 8, 0
    .quad boot_pd - KVMA + 0x0003
    .quad boot_pd - KVMA + 0x1003
boot_gdt:
    .quad 0
    .quad 0
    .quad 0x00af9a000000ffff
    .quad 0x00cf92000000ffff
boot_gdtr:
    .word boot_gdtr - boot_gdt - 1
    .quad boot_gdt - KVMA

.section .noinit, "aw", @nobits
early_idt_tbl:
    .skip 32 * 16
early_idt_gen:
    .skip 32 * 10
.balign 4096
.global boot_pd
boot_pd:
    .skip 4096 * 4
.global boot_stack_bottom
boot_stack_bottom:
    .skip 65536
.global boot_stack_top
boot_stack_top:

    .section .data.boot, "aw"
early_idtr:
    .word 32 * 16 - 1
    .quad early_idt_tbl - KVMA
early_fb_paddr: .quad 0
early_fb_pitch: .quad 0
early_fb_width: .quad 0
early_fb_height: .quad 0
early_fb_bpp:   .quad 0
.text
"#,
    options(att_syntax)
);
