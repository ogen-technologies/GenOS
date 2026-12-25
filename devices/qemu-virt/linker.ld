/* QEMU loader keeps its DTB below the aligned core window. */
MEMORY { RAM (rwx) : ORIGIN = 0x40200000, LENGTH = 0x02000000 }
INCLUDE layout.ld
