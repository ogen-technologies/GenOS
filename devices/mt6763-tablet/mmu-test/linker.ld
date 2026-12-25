/* QEMU verification of T40 paging only, not a tablet boot-image contract. */
ENTRY(_start)
MEMORY { RAM (rwx) : ORIGIN = 0x40080000, LENGTH = 0x180000 }
PHDRS { code PT_LOAD FLAGS(5); constant PT_LOAD FLAGS(4); mutable PT_LOAD FLAGS(6); }
SECTIONS {
    . = ORIGIN(RAM);
    __text_start = .;
    .text : ALIGN(4096) { KEEP(*(.text.boot)) KEEP(*(.text.vectors)) *(.text .text.*) . = ALIGN(4096); } > RAM :code
    __text_end = .;
    __ro_start = .;
    .rodata : ALIGN(4096) { *(.rodata .rodata.*) . = ALIGN(4096); } > RAM :constant
    __ro_end = .;
    __data_start = .;
    .data : ALIGN(4096) { *(.data .data.*) *(.got .got.*) . = ALIGN(4096); } > RAM :mutable
    .bss (NOLOAD) : ALIGN(4096) {
        __bss_start = .; *(.bss .bss.*) *(COMMON) . = ALIGN(4096); __bss_end = .;
    } > RAM :mutable
    __data_end = .;
    .stack (NOLOAD) : ALIGN(4096) {
        __stack_guard = .; . += 4096; __stack_bottom = .; . += 65536; __stack_top = .;
    } > RAM :mutable
    /DISCARD/ : { *(.comment) *(.eh_frame*) *(.note*) }
}
ASSERT(__stack_top <= 0x40200000, "Self-test exceeds bounded RAM")
