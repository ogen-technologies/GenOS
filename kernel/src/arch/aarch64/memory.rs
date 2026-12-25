//! Privileged kernel mappings and one private EL0 image at a time. Full TLB
//! invalidation on every task switch; no ASID reuse or shared user mappings.
use core::arch::asm;
use gen_hal::{MemoryMap, Region};

#[repr(C, align(4096))]
struct Table([u64; 512]);
impl Table {
    const ZERO: Self = Self([0; 512]);
}
static mut ROOT: Table = Table::ZERO;
static mut LEVEL2: [Table; 4] = [const { Table::ZERO }; 4];
static mut PAGES: [Table; 16] = [const { Table::ZERO }; 16];
const fn bounded_capacity(value: usize) -> usize {
    assert!(value <= 64);
    value
}
const FINE_CAPACITY: usize =
    bounded_capacity(<crate::platform::Active as gen_hal::Platform>::FINE_TABLE_PAGES);
static mut FINE: [Table; FINE_CAPACITY] = [const { Table::ZERO }; FINE_CAPACITY];
static mut USER: Table = Table::ZERO;

unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __data_start: u8;
    static __data_end: u8;
    static __stack_bottom: u8;
    static __stack_top: u8;
    static __service_stack_bottom: u8;
    static __service_stack_top: u8;
    static __resident_stack_bottom: u8;
    static __resident_stack_top: u8;
    static __interactive_stack_bottom: u8;
    static __interactive_stack_top: u8;
    static __idle_stack_bottom: u8;
    static __idle_stack_top: u8;
}

const AF: u64 = 1 << 10;
const INNER_SHAREABLE: u64 = 3 << 8;
const READ_ONLY: u64 = 1 << 7;
const PRIVILEGED_XN: u64 = 1 << 53;
const USER_XN: u64 = 1 << 54;
const XN: u64 = PRIVILEGED_XN | USER_XN;
const NORMAL_WB: u64 = 1 << 2;
const NORMAL_NC: u64 = 2 << 2;

/// # Safety
/// CPU0 with MMU disabled, exclusive initialized table storage. Reservations
/// are disjoint and validated; no descriptor becomes visible to a live walk.
unsafe fn uniform(
    level2: *mut u64,
    pool: *mut u64,
    capacity: usize,
    used: &mut usize,
    region: Region,
    attributes: u64,
) {
    unsafe {
        for chunk in gen_hal::mapping::Uniform::new(region).expect("uniform mapping") {
            let slot = level2.add(chunk.start >> 21);
            if chunk.bytes == gen_hal::mapping::BLOCK {
                assert_eq!(slot.read(), 0, "overlapping block mapping");
                slot.write(chunk.start as u64 | 1 | attributes);
                continue;
            }
            let existing = slot.read();
            let table = if existing == 0 {
                assert!(*used < capacity, "fine page table capacity");
                let table = pool.add(*used * 512);
                *used += 1;
                slot.write(table as u64 | 3);
                table
            } else {
                assert_eq!(existing & 3, 3, "block/page mapping overlap");
                let address = (existing & 0x0000_ffff_ffff_f000) as usize;
                let offset = address
                    .checked_sub(pool as usize)
                    .expect("foreign fine table");
                assert!(
                    offset.is_multiple_of(4096) && offset / 4096 < *used,
                    "foreign fine table"
                );
                address as *mut u64
            };
            let page = table.add((chunk.start >> 12) & 511);
            assert_eq!(page.read(), 0, "overlapping page mapping");
            page.write(chunk.start as u64 | 3 | attributes);
        }
    }
}

/// # Safety
/// Call exactly once on CPU0 at EL1, with interrupts and MMU disabled, after BSS
/// initialization. The board's validated reservations match the actual memory
/// and firmware handoff. The linked kernel fits entirely inside map.kernel.
pub unsafe fn init(map: MemoryMap) {
    map.validate(Region::new(gen_abi::IMAGE_BASE, 0x200000))
        .expect("board memory contract");
    FINE_CAPACITY
        .checked_sub(map.fine_tables_required().expect("mapping capacity"))
        .expect("BSP fine mapping capacity");
    // SAFETY: the startup contract above guarantees exclusive ownership. Raw
    // pointers avoid mutable references to tables subsequently read by the MMU.
    unsafe {
        let root = (&raw mut ROOT).cast::<u64>();
        let level2 = (&raw mut LEVEL2).cast::<u64>();
        let pages = (&raw mut PAGES).cast::<u64>();
        let fine = (&raw mut FINE).cast::<u64>();
        let mut fine_used = 0;
        for table in 0..4 {
            root.add(table).write(level2.add(table * 512) as u64 | 3);
        }
        for region in map.devices {
            uniform(
                level2,
                fine,
                FINE_CAPACITY,
                &mut fine_used,
                *region,
                AF | XN,
            );
        }
        let text_start = &raw const __text_start as usize;
        let text_end = &raw const __text_end as usize;
        let ro_start = &raw const __rodata_start as usize;
        let ro_end = &raw const __rodata_end as usize;
        let data_start = &raw const __data_start as usize;
        let data_end = &raw const __data_end as usize;
        let stack_bottom = &raw const __stack_bottom as usize;
        let stack_top = &raw const __stack_top as usize;
        let service_bottom = &raw const __service_stack_bottom as usize;
        let service_top = &raw const __service_stack_top as usize;
        let resident_bottom = &raw const __resident_stack_bottom as usize;
        let resident_top = &raw const __resident_stack_top as usize;
        let interactive_bottom = &raw const __interactive_stack_bottom as usize;
        let interactive_top = &raw const __interactive_stack_top as usize;
        let idle_bottom = &raw const __idle_stack_bottom as usize;
        let idle_top = &raw const __idle_stack_top as usize;
        assert!(
            map.kernel
                .contains(Region::new(text_start, idle_top - text_start)),
            "linked image outside board RAM"
        );
        for table in 0..map.kernel.size / 0x200000 {
            let base = map.kernel.start + table * 0x200000;
            level2
                .add(base >> 21)
                .write(pages.add(table * 512) as u64 | 3);
            for page in 0..512 {
                let address = base + page * 4096;
                let permissions = if (text_start..text_end).contains(&address) {
                    Some(READ_ONLY | USER_XN)
                } else if (ro_start..ro_end).contains(&address) {
                    Some(READ_ONLY | XN)
                } else if (data_start..data_end).contains(&address)
                    || (stack_bottom..stack_top).contains(&address)
                    || (service_bottom..service_top).contains(&address)
                    || (resident_bottom..resident_top).contains(&address)
                    || (interactive_bottom..interactive_top).contains(&address)
                    || (idle_bottom..idle_top).contains(&address)
                {
                    Some(XN)
                } else {
                    None
                };
                if let Some(permissions) = permissions {
                    pages
                        .add(table * 512 + page)
                        .write(address as u64 | 3 | AF | INNER_SHAREABLE | NORMAL_WB | permissions);
                }
            }
        }
        // Board-owned DMA/framebuffer reservations have a uniform NC policy.
        if let Some(heap) = <crate::platform::Active as gen_hal::Platform>::HEAP {
            assert!(
                map.ram.contains(heap) && !heap.overlaps(map.kernel) && !heap.overlaps(map.dma)
            );
            assert!(!heap.overlaps(Region::new(gen_abi::IMAGE_BASE, 0x200000)));
            assert!(map.auxiliary_dma.iter().all(|r| !heap.overlaps(*r)));
            assert!(heap.start.is_multiple_of(0x200000) && heap.size.is_multiple_of(0x200000));
            for address in (heap.start..heap.end().expect("heap bounds")).step_by(0x200000) {
                level2
                    .add(address >> 21)
                    .write(address as u64 | 1 | AF | INNER_SHAREABLE | NORMAL_WB | XN);
            }
        }
        for region in core::iter::once(map.dma).chain(map.auxiliary_dma.iter().copied()) {
            uniform(
                level2,
                fine,
                FINE_CAPACITY,
                &mut fine_used,
                region,
                AF | INNER_SHAREABLE | NORMAL_NC | XN,
            );
        }
        level2
            .add(gen_abi::IMAGE_BASE >> 21)
            .write((&raw mut USER) as u64 | 3);
        // MAIR indices: 0=device-nGnRE, 1=normal WB, 2=normal noncacheable.
        let mair = 0x44_ff_04u64;
        // 39-bit VA, 4 KiB granules, inner-shareable WB page table walks,
        // disable TTBR1 walks; the current contract rejects PA above 32 bits.
        let tcr = 25u64 | (1 << 8) | (1 << 10) | (3 << 12) | (25 << 16) | (1 << 23);
        asm!(
            "dsb sy", "msr mair_el1, {mair}", "msr tcr_el1, {tcr}",
            "msr ttbr0_el1, {root}", "isb", "tlbi vmalle1", "dsb sy", "isb",
            mair = in(reg) mair, tcr = in(reg) tcr, root = in(reg) root as u64,
            options(nostack, preserves_flags)
        );
        let mut control: u64;
        asm!("mrs {}, sctlr_el1", out(reg) control, options(nomem, nostack, preserves_flags));
        // MMU + data/instruction cache + aligned SP + write-implies-XN.
        control |= 1 | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 12) | (1 << 19);
        asm!("msr sctlr_el1, {}", "isb", in(reg) control, options(nostack, preserves_flags));
    }
}

/// # Safety
/// CPU0 at EL1, no user task executing. Backing arrays are page-aligned private
/// kernel RAM, initialized before use, and remain alive for the whole task.
pub unsafe fn activate_user(image: &gen_abi::Image, image_physical: usize, stack_physical: usize) {
    // SAFETY: the supervisor supplies validated image metadata and owns both buffers.
    unsafe {
        deactivate_user(); // Break-before-make, including prior cached permissions.
        let table = (&raw mut USER).cast::<u64>();
        for (page, flags) in image.pages.iter().enumerate() {
            if *flags == 0 {
                continue;
            }
            let mut permission = (1 << 6) | PRIVILEGED_XN;
            if flags & gen_abi::WRITE == 0 {
                permission |= READ_ONLY;
            }
            if flags & gen_abi::EXECUTE == 0 {
                permission |= USER_XN;
            }
            table.add(page).write(
                (image_physical + page * 4096) as u64
                    | 3
                    | AF
                    | INNER_SHAREABLE
                    | NORMAL_WB
                    | permission,
            );
        }
        let first = (gen_abi::STACK_BASE - gen_abi::IMAGE_BASE) / 4096;
        for page in 0..gen_abi::STACK_SIZE / 4096 {
            table.add(first + page).write(
                (stack_physical + page * 4096) as u64
                    | 3
                    | AF
                    | INNER_SHAREABLE
                    | NORMAL_WB
                    | (1 << 6)
                    | XN,
            );
        }
        asm!(
            "dsb ishst",
            "tlbi vmalle1",
            "dsb ish",
            "isb",
            options(nostack)
        );
    }
}

/// # Safety
/// CPU0 at EL1, no user task executing or kernel copy to user memory in progress.
pub unsafe fn deactivate_user() {
    // SAFETY: only this CPU changes the user page table, never from an IRQ.
    unsafe {
        let table = (&raw mut USER).cast::<u64>();
        for page in 0..512 {
            table.add(page).write(0);
        }
        asm!(
            "dsb ishst",
            "tlbi vmalle1",
            "dsb ish",
            "isb",
            options(nostack)
        );
    }
}

/// # Safety
/// Address is initialized normal RAM owned exclusively by the loader.
pub unsafe fn publish_code(address: usize, length: usize) {
    // SAFETY: use the architectural cache line size, clean writes to PoU then
    // invalidate instruction aliases before a newly loaded image can execute.
    unsafe {
        let ctr: usize;
        asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack));
        let line = 4usize << ((ctr >> 16) & 15);
        let mut at = address & !(line - 1);
        while at < address + length {
            asm!("dc cvau, {}", in(reg) at, options(nostack));
            at += line;
        }
        asm!("dsb ish", "ic iallu", "dsb ish", "isb", options(nostack));
    }
}
