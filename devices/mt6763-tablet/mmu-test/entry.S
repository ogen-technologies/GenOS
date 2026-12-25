/* Test ELF only: deliberately no ARM64 boot-image magic or flashable header. */
.section .text.boot, "ax"
.global _start
_start:
    msr daifset, #0xf
    mrs x20, CurrentEL
    cmp x20, #8
    b.eq .Lel2
    cmp x20, #4
    b.ne .Lpark
    mrs x1, sctlr_el1
    tbnz x1, #0, .Lpark
    tbnz x1, #2, .Lpark
    b .Lel1
.Lel2:
    mrs x1, sctlr_el2
    tbnz x1, #0, .Lpark
    tbnz x1, #2, .Lpark
    mov x1, #(1 << 31)
    msr hcr_el2, x1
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
    adr x1, vectors
    msr vbar_el1, x1
    isb
    lsr x0, x20, #2
    bl mmu_main
.Lpark:
    wfe
    b .Lpark

.global probe_execute
probe_execute:
    stp x29, x30, [sp, #-16]!
    adr x9, .Lreturned
    str x9, [x1]
    blr x0
.Lreturned:
    ldp x29, x30, [sp], #16
    ret

.section .text.vectors, "ax"
.balign 2048
vectors:
    .rept 16
    .balign 128
    b .Lexception
    .endr
    .balign 128
.Lexception:
    stp x0, x1, [sp, #-160]!
    stp x2, x3, [sp, #16]
    stp x4, x5, [sp, #32]
    stp x6, x7, [sp, #48]
    stp x8, x9, [sp, #64]
    stp x10, x11, [sp, #80]
    stp x12, x13, [sp, #96]
    stp x14, x15, [sp, #112]
    stp x16, x17, [sp, #128]
    stp x18, x30, [sp, #144]
    mrs x0, esr_el1
    mrs x1, far_el1
    mrs x2, elr_el1
    bl mmu_exception
    msr elr_el1, x0
    ldp x2, x3, [sp, #16]
    ldp x4, x5, [sp, #32]
    ldp x6, x7, [sp, #48]
    ldp x8, x9, [sp, #64]
    ldp x10, x11, [sp, #80]
    ldp x12, x13, [sp, #96]
    ldp x14, x15, [sp, #112]
    ldp x16, x17, [sp, #128]
    ldp x18, x30, [sp, #144]
    ldp x0, x1, [sp], #160
    eret
