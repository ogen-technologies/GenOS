.ifndef OGEN_TIMER_IRQ
.equ OGEN_TIMER_IRQ, 0
.endif
.section .text.boot, "ax"
.global _start
_start:
    b .Lentry
    .word 0
    .quad 0x80000
    .quad __image_size
    .quad 0xa
    .quad 0, 0, 0
    .ascii "ARM\x64"
    .word 0
.Lentry:
    msr daifset, #0xf
    mov x19, x0
    mrs x20, CurrentEL
    mrs x22, midr_el1
    mrs x23, mpidr_el1
    mov x24, #0
    cmp x20, #8
    b.eq .Lel2
    cmp x20, #4
    b.ne .Lpark
    mrs x21, sctlr_el1
    tbnz x21, #0, .Lpark
    b .Lel1
.Lel2:
    mrs x21, sctlr_el2
    mov x1, #(1 << 31)
    msr hcr_el2, x1
.if OGEN_TIMER_IRQ
    // Architectural GIC system interface only. Enabled explicitly by a
    // checkpoint whose board/firmware preflight already proved a GICv3.
    mrs x1, id_aa64pfr0_el1
    ubfx x1, x1, #24, #4
    cbz x1, .Lsre_done
    mrs x24, icc_sre_el2
    orr x1, x24, #1
    orr x1, x1, #8
    msr icc_sre_el2, x1
    isb
    mrs x1, icc_sre_el2
    orr x24, x1, x24, lsl #32
.Lsre_done:
.endif
    mov x1, #3
    msr cnthctl_el2, x1
    msr cntvoff_el2, xzr
    mov x1, #0x0800
    movk x1, #0x30d0, lsl #16
    msr sctlr_el1, x1
    adr x1, .Lel1
    msr elr_el2, x1
    mov x1, #0x3c5
    msr spsr_el2, x1
    eret
.Lel1:
    msr spsel, #1
    ldr x1, =__stack_top
    mov sp, x1
    ldr x1, =__bss_start
    ldr x2, =__bss_end
.Lzero:
    cmp x1, x2
    b.hs .Lready
    str xzr, [x1], #8
    b .Lzero
.Lready:
    adr x1, probe_vectors
    msr vbar_el1, x1
    isb
    mov x0, x19
    mov x1, x20
    mov x2, x21
    mov x3, x22
    mov x4, x23
    mov x5, x24
    bl probe_main
.Lpark:
    wfe
    b .Lpark

.section .text.vectors, "ax"
.balign 2048
probe_vectors:
    .set ogen_vector_index, 0
    .rept 16
    .balign 128
.if OGEN_TIMER_IRQ && (ogen_vector_index % 4 == 1)
    b .Lirq
.else
    b .Lexception
.endif
    .set ogen_vector_index, ogen_vector_index + 1
    .endr
    .balign 128
.Lexception:
    ldr x3, =__stack_top
    mov sp, x3
    mrs x0, esr_el1
    mrs x1, elr_el1
    bl probe_exception
    b .Lpark
.if OGEN_TIMER_IRQ
.Lirq:
    // The soft-float target uses no FP/SIMD registers. Preserve every GPR;
    // the handler is non-nested and never allocates, logs or feeds a watchdog.
    sub sp, sp, #256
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
    str x30, [sp, #240]
    bl probe_irq_handler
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
    ldr x30, [sp, #240]
    add sp, sp, #256
    eret
.endif
