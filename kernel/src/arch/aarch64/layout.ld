ENTRY(_start)

PHDRS {
    code PT_LOAD FLAGS(5);
    constant PT_LOAD FLAGS(4);
    mutable PT_LOAD FLAGS(6);
}

SECTIONS {
    . = ORIGIN(RAM);
    __kernel_start = .;
    __text_start = .;
    .text : ALIGN(4096) {
        KEEP(*(.text.boot))
        KEEP(*(.text.vectors))
        *(.text .text.*)
        . = ALIGN(4096);
    } > RAM :code
    __text_end = .;

    __rodata_start = .;
    .rodata : ALIGN(4096) {
        *(.rodata .rodata.*)
        . = ALIGN(4096);
    } > RAM :constant
    __rodata_end = .;

    __data_start = .;
    .data : ALIGN(4096) {
        *(.data .data.*)
        *(.got .got.*)
        . = ALIGN(4096);
    } > RAM :mutable
    .bss (NOLOAD) : ALIGN(4096) {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(4096);
        __bss_end = .;
    } > RAM :mutable
    __data_end = .;

    .stack (NOLOAD) : ALIGN(4096) {
        __stack_guard = .;
        . += 4096;
        __stack_bottom = .;
        . += 0x100000;
        __stack_top = .;
    } > RAM :mutable
    .service_stack (NOLOAD) : ALIGN(4096) {
        __service_stack_guard = .;
        . += 4096;
        __service_stack_bottom = .;
        . += 0x100000;
        __service_stack_top = .;
    } > RAM :mutable
    .resident_stack (NOLOAD) : ALIGN(4096) {
        __resident_stack_guard = .;
        . += 4096;
        __resident_stack_bottom = .;
        . += 0x40000;
        __resident_stack_top = .;
    } > RAM :mutable
    .interactive_stack (NOLOAD) : ALIGN(4096) {
        __interactive_stack_guard = .;
        . += 4096;
        __interactive_stack_bottom = .;
        . += 0x80000;
        __interactive_stack_top = .;
    } > RAM :mutable
    .idle_stack (NOLOAD) : ALIGN(4096) {
        __idle_stack_guard = .;
        . += 4096;
        __idle_stack_bottom = .;
        . += 0x4000;
        __idle_stack_top = .;
    } > RAM :mutable
    __kernel_end = .;

    /DISCARD/ : { *(.comment) *(.eh_frame*) *(.note*) }
}

ASSERT(__kernel_end <= ORIGIN(RAM) + LENGTH(RAM), "Kernel exceeds the BSP image reservation")
ASSERT((__text_start & 4095) == 0, "Unaligned text")
ASSERT((__stack_guard & 4095) == 0, "Unaligned stack guard")
