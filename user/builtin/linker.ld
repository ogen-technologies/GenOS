ENTRY(_start)
MEMORY { USER (rwx) : ORIGIN = 0x50000000, LENGTH = 64K }
PHDRS { code PT_LOAD FLAGS(5); constant PT_LOAD FLAGS(4); mutable PT_LOAD FLAGS(6); }
SECTIONS {
    .text : ALIGN(4096) { KEEP(*(.text.entry)) *(.text .text.*) . = ALIGN(4096); } > USER :code
    .rodata : ALIGN(4096) { *(.rodata .rodata.*) . = ALIGN(4096); } > USER :constant
    .data : ALIGN(4096) { *(.data .data.*) *(.got .got.*) . = ALIGN(4096); } > USER :mutable
    .bss (NOLOAD) : ALIGN(4096) { *(.bss .bss.*) *(COMMON) . = ALIGN(4096); } > USER :mutable
    /DISCARD/ : { *(.comment) *(.eh_frame*) *(.note*) }
}
