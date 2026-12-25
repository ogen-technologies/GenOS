ENTRY(_start)
MEMORY { RAM (rwx) : ORIGIN = 0x40080000, LENGTH = 0x00180000 }
PHDRS { code PT_LOAD FLAGS(5); constant PT_LOAD FLAGS(4); mutable PT_LOAD FLAGS(6); }
SECTIONS {
    . = ORIGIN(RAM);
    .text : ALIGN(4096) {
        __text_start = .; KEEP(*(.text.boot)) KEEP(*(.text.vectors)) *(.text .text.*)
        . = ALIGN(4096); __text_end = .;
    } > RAM :code
    .rodata : ALIGN(4096) {
        __rodata_start = .; *(.rodata .rodata.*) . = ALIGN(4096); __rodata_end = .;
    } > RAM :constant
    .data : ALIGN(4096) { __data_start = .; *(.data .data.*) *(.got .got.*) } > RAM :mutable
    .bss (NOLOAD) : ALIGN(4096) {
        __bss_start = .; *(.bss .bss.*) *(COMMON)
        . = ALIGN(4096); __bss_end = .; __data_end = .;
    } > RAM :mutable
    .stack (NOLOAD) : ALIGN(4096) {
        __stack_guard = .; . += 4096; __stack_bottom = .;
        . += 65536; __stack_top = .;
    } > RAM :mutable
    __image_size = . - ORIGIN(RAM);
    /DISCARD/ : { *(.comment) *(.eh_frame*) *(.note*) }
}
ASSERT(__stack_top <= 0x40200000, "Memory diagnostic exceeds the observed native load window")
