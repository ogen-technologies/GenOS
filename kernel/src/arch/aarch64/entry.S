// ARM64 assembly glue: exception level, stack, vectors, register preservation.
// No C runtime, Android loader, Linux kernel, or firmware runtime is linked.
.section .text.boot, "ax"
.global _start
.type _start, %function
_start:
    msr daifset, #0xf
    mov x19, x0
    mrs x0, mpidr_el1
    and x0, x0, #0xffffff
    cbnz x0, .Lpark
    mrs x0, CurrentEL
    cmp x0, #0x8
    b.eq .Lfrom_el2
    cmp x0, #0x4
    b.eq .Lel1
    b .Lpark
.Lfrom_el2:
    // Explicit row-scoped SIMD is EL1-only. Permit it at EL2, then trap all
    // FP/SIMD at EL1/EL0 until a bounded, non-preemptible kernel row needs it.
    mrs x0, cptr_el2
    bic x0, x0, #(1 << 10)
    msr cptr_el2, x0
    mov x0, #(1 << 31)
    msr hcr_el2, x0
.if OGEN_GIC_V3
    // Permit the architectural GICv3 CPU interface before dropping to EL1.
    // Board drivers still own distributor/redistributor security and routing.
    mrs x0, id_aa64pfr0_el1
    ubfx x0, x0, #24, #4
    cbz x0, .Lsre_done
    mrs x0, icc_sre_el2
    orr x0, x0, #1
    orr x0, x0, #8
    msr icc_sre_el2, x0
    isb
.Lsre_done:
.endif
    mov x0, #3
    msr cnthctl_el2, x0
    msr cntvoff_el2, xzr
    mov x0, #0x0800
    movk x0, #0x30d0, lsl #16
    msr sctlr_el1, x0
    adr x0, .Lel1
    msr elr_el2, x0
    mov x0, #0x3c5
    msr spsr_el2, x0
    eret
.Lel1:
    mrs x0, cpacr_el1
    bic x0, x0, #(3 << 20)
    msr cpacr_el1, x0
    isb
    msr spsel, #1
    ldr x0, =__stack_top
    mov sp, x0
    ldr x0, =__bss_start
    ldr x1, =__bss_end
.Lzero:
    cmp x0, x1
    b.hs .Lzero_done
    str xzr, [x0], #8
    b .Lzero
.Lzero_done:
    ldr x0, =exception_vectors
    msr vbar_el1, x0
    isb
    mov x0, x19
    bl kernel_main
.Lpark:
    wfe
    b .Lpark

.section .text.vectors, "ax"
.balign 2048
.global exception_vectors
exception_vectors:
    .macro vector handler
        .balign 128
        b \handler
    .endm
    // Current EL, SP0: sync / IRQ / FIQ / SError.
    vector .Lfatal
    vector .Lirq
    vector .Lfatal
    vector .Lfatal
    // Current EL, SPx.
    vector .Lfatal
    vector .Lirq
    vector .Lfatal
    vector .Lfatal
    // Lower EL, AArch64.
    vector .Luser_sync
    vector .Lirq
    vector .Lfatal
    vector .Lfatal
    // Lower EL, AArch32: unsupported.
    vector .Lfatal
    vector .Lfatal
    vector .Lfatal
    vector .Lfatal
    .balign 128
.Lfatal:
    msr daifset, #0xf
    // A bad stack must not cause recursive exceptions in the panic reporter.
    ldr x3, =__stack_top
    mov sp, x3
    mrs x0, esr_el1
    mrs x1, elr_el1
    mrs x2, far_el1
    bl fatal_exception
    b .Lpark
.macro save_frame
    sub sp, sp, #288
    stp x0, x1, [sp, #0]
    stp x2, x3, [sp, #16]
    stp x4, x5, [sp, #32]
    stp x6, x7, [sp, #48]
    stp x8, x9, [sp, #64]
    stp x10, x11, [sp, #80]
    stp x12, x13, [sp, #96]
    stp x14, x15, [sp, #112]
    stp x16, x17, [sp, #128]
    stp x18, x19, [sp, #144]
    stp x20, x21, [sp, #160]
    stp x22, x23, [sp, #176]
    stp x24, x25, [sp, #192]
    stp x26, x27, [sp, #208]
    stp x28, x29, [sp, #224]
    stp x30, xzr, [sp, #240]
    mrs x0, elr_el1
    mrs x1, spsr_el1
    stp x0, x1, [sp, #256]
    mrs x0, sp_el0
    str x0, [sp, #272]
.endm
.Lirq:
    save_frame
    mov x0, sp
    bl handle_irq_frame
    cbz x0, .Lleave_user
    mov sp, x0
    b .Lrestore_frame
.Luser_sync:
    save_frame
    mov x0, sp
    bl handle_user_exception
    cbnz x0, .Lleave_user
.Lrestore_frame:
    ldp x0, x1, [sp, #256]
    msr elr_el1, x0
    msr spsr_el1, x1
    ldr x0, [sp, #272]
    msr sp_el0, x0
    ldp x0, x1, [sp, #0]
    ldp x2, x3, [sp, #16]
    ldp x4, x5, [sp, #32]
    ldp x6, x7, [sp, #48]
    ldp x8, x9, [sp, #64]
    ldp x10, x11, [sp, #80]
    ldp x12, x13, [sp, #96]
    ldp x14, x15, [sp, #112]
    ldp x16, x17, [sp, #128]
    ldp x18, x19, [sp, #144]
    ldp x20, x21, [sp, #160]
    ldp x22, x23, [sp, #176]
    ldp x24, x25, [sp, #192]
    ldp x26, x27, [sp, #208]
    ldp x28, x29, [sp, #224]
    ldp x30, xzr, [sp, #240]
    add sp, sp, #288
    eret

// Cooperative EL1 yield uses the exact same full frame as IRQ preemption.
.global scheduler_yield
.type scheduler_yield, %function
scheduler_yield:
    save_frame
    adr x0, .Lscheduler_resume
    mrs x1, nzcv
    mrs x2, daif
    orr x1, x1, x2
    mov x2, #5
    orr x1, x1, x2
    stp x0, x1, [sp, #256]
    msr daifset, #2
    mov x0, sp
    bl scheduler_switch
    cbz x0, .Lleave_user
    mov sp, x0
    b .Lrestore_frame
.Lscheduler_resume:
    ret

// Synchronous bounded task invocation. The kernel stack is never exposed at
// EL0. Exceptions use SP_EL1 and can abandon the user frame without trusting SP_EL0.
.global enter_user
.type enter_user, %function
enter_user:
    sub sp, sp, #112
    stp x19, x20, [sp, #0]
    stp x21, x22, [sp, #16]
    stp x23, x24, [sp, #32]
    stp x25, x26, [sp, #48]
    stp x27, x28, [sp, #64]
    stp x29, x30, [sp, #80]
    mrs x4, daif
    str x4, [sp, #96]
    msr daifset, #0xf
    ldr x4, =USER_RETURN_SP
    mov x5, sp
    str x5, [x4]
    msr elr_el1, x0
    msr sp_el0, x1
    mov x4, #0x340
    msr spsr_el1, x4
    mov x0, x2
    mov x1, x3
    mov x2, xzr
    mov x3, xzr
    mov x4, xzr
    mov x5, xzr
    mov x6, xzr
    mov x7, xzr
    mov x8, xzr
    mov x9, xzr
    mov x10, xzr
    mov x11, xzr
    mov x12, xzr
    mov x13, xzr
    mov x14, xzr
    mov x15, xzr
    mov x16, xzr
    mov x17, xzr
    mov x18, xzr
    mov x19, xzr
    mov x20, xzr
    mov x21, xzr
    mov x22, xzr
    mov x23, xzr
    mov x24, xzr
    mov x25, xzr
    mov x26, xzr
    mov x27, xzr
    mov x28, xzr
    mov x29, xzr
    mov x30, xzr
    eret
.Lleave_user:
    msr daifset, #0xf
    ldr x0, =USER_RETURN_SP
    ldr x1, [x0]
    cbz x1, .Lfatal
    str xzr, [x0]
    mov sp, x1
    ldp x19, x20, [sp, #0]
    ldp x21, x22, [sp, #16]
    ldp x23, x24, [sp, #32]
    ldp x25, x26, [sp, #48]
    ldp x27, x28, [sp, #64]
    ldp x29, x30, [sp, #80]
    ldr x0, [sp, #96]
    add sp, sp, #112
    msr daif, x0
    ret
