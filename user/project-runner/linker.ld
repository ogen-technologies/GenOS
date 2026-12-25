ENTRY(_start)
MEMORY { USER (rwx) : ORIGIN = 0x50000000, LENGTH = 64K }
PHDRS { code PT_LOAD FLAGS(5); constant PT_LOAD FLAGS(4); }
SECTIONS {
    .text : ALIGN(4096) { KEEP(*(.text.entry)) *(.text .text.*) . = ALIGN(4096); } > USER :code
    .rodata : ALIGN(4096) { KEEP(*(.rodata.project)) *(.rodata .rodata.*) . = ALIGN(4096); } > USER :constant
    .data : { *(.data .data.*) *(.got .got.*) } > USER :constant
    .bss (NOLOAD) : { *(.bss .bss.*) *(COMMON) } > USER :constant
    ASSERT(SIZEOF(.data) == 0, "project runner must not retain mutable state")
    ASSERT(SIZEOF(.bss) == 0, "project runner must not retain mutable state")
    /DISCARD/ : { *(.comment) *(.eh_frame*) *(.note*) }
}
