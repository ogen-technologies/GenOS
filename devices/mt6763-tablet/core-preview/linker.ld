/* Aligned core inside LK's verified 0x40080000..0x4c880000 carveout. */
MEMORY { RAM (rwx) : ORIGIN = 0x40200000, LENGTH = 0x02000000 }
INCLUDE layout.ld
