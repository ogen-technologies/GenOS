//! CPU0 identity supervisor mappings plus an isolated low user window. No
//! firmware runtime regions are reclaimed; only loader-owned pages are mapped.
use core::arch::asm;
use core::sync::atomic::{AtomicUsize, Ordering};
use gen_hal::{MemoryMap, Region};
static BOOT: AtomicUsize = AtomicUsize::new(0);
/// # Safety
/// BSP validates the signed handoff and its owned, permanent memory before CPU
/// mappings are enabled. Exactly one installation is accepted on CPU0.
pub unsafe fn install_handoff(handoff: &'static gen_boot::uefi::Handoff) {
    assert!(
        BOOT.compare_exchange(
            0,
            handoff as *const _ as usize,
            Ordering::Release,
            Ordering::Relaxed
        )
        .is_ok()
    );
}
/// # Safety
/// Called on the boot processor with the validated UEFI map, before switching
/// away from the firmware identity mapping or reclaiming ACPI memory.
pub unsafe fn boot_topology(
    handoff: &gen_boot::uefi::Handoff,
) -> Result<gen_boot::acpi::Topology, gen_boot::Error> {
    use gen_boot::{Error, Region as PhysicalRegion, acpi};
    let regions = handoff
        .memory
        .get(..handoff.memory_count as usize)
        .ok_or(Error::Limit)?;
    acpi::discover(handoff.rsdp, |addr, len| {
        let span = PhysicalRegion::new(addr, len as u64)?;
        if addr == 0
            || addr + span.size > 1 << 47
            || !regions
                .iter()
                .any(|m| matches!(m.kind, 9 | 10) && m.region().is_ok_and(|r| r.contains(span)))
        {
            return Err(Error::Missing);
        }
        Ok(unsafe { core::slice::from_raw_parts(addr as *const u8, len) })
    })
}
fn handoff() -> &'static gen_boot::uefi::Handoff {
    let p = BOOT.load(Ordering::Acquire);
    assert_ne!(p, 0);
    unsafe { &*(p as *const gen_boot::uefi::Handoff) }
}
const PRESENT: u64 = 1;
const WRITE: u64 = 2;
const USER: u64 = 4;
const NX: u64 = 1 << 63;
const DEVICE: u64 = (1 << 4) | (1 << 3);
#[repr(C, align(4096))]
struct Table([u64; 512]);
static mut ROOT: Table = Table([0; 512]);
static mut TABLES: [Table; 512] = [const { Table([0; 512]) }; 512];
#[cfg(feature = "native-inference")]
static mut INFERENCE_TABLES: [Table; inference_memory::EXTRA_TABLES] =
    [const { Table([0; 512]) }; inference_memory::EXTRA_TABLES];
static mut USED: usize = 0;
#[cfg(feature = "native-inference")]
#[path = "inference_memory.rs"]
mod inference_memory;
#[cfg(feature = "inference-selftest")]
pub use inference_memory::allocated_tables as inference_table_count;
#[cfg(feature = "native-inference")]
pub use inference_memory::{map as inference_map, prepare as inference_prepare};
unsafe fn child(table: *mut u64, index: usize, user: bool) -> *mut u64 {
    unsafe { try_child(table, index, user).expect("supervisor page table arena exhausted") }
}
unsafe fn try_child(table: *mut u64, index: usize, user: bool) -> Result<*mut u64, &'static str> {
    unsafe {
        let slot = table.add(index);
        let entry = slot.read();
        if entry & PRESENT != 0 {
            if entry & (1 << 7) != 0 {
                return Err("unsupported large table leaf");
            }
            if user {
                slot.write(entry | USER);
            }
            return Ok((entry & 0x000f_ffff_ffff_f000) as *mut u64);
        }
        let n = USED;
        #[cfg(not(feature = "native-inference"))]
        let maximum = 512;
        #[cfg(feature = "native-inference")]
        let maximum = inference_memory::TABLE_COUNT;
        if n >= maximum {
            return Err("page table arena exhausted");
        }
        #[cfg(not(feature = "native-inference"))]
        let p = (&raw mut TABLES).cast::<Table>().add(n).cast::<u64>();
        #[cfg(feature = "native-inference")]
        let p = if n < 512 {
            (&raw mut TABLES).cast::<Table>().add(n).cast::<u64>()
        } else {
            (&raw mut INFERENCE_TABLES)
                .cast::<Table>()
                .add(n - 512)
                .cast::<u64>()
        };
        USED = n + 1;
        slot.write(p as u64 | PRESENT | WRITE | if user { USER } else { 0 });
        Ok(p)
    }
}
/// # Safety
/// CPU0, the stopped capsule owns every page in this public virtual interval.
#[cfg(feature = "native-inference")]
pub unsafe fn inference_unmap(start: usize, bytes: usize) {
    unsafe {
        assert!(start.is_multiple_of(4096) && bytes.is_multiple_of(4096));
        let end = start
            .checked_add(bytes)
            .expect("admitted inference interval");
        let mut va = start;
        while va < end {
            let mut table = (&raw mut ROOT).cast::<u64>();
            let mut valid = true;
            for shift in [39, 30, 21] {
                let entry = table.add((va >> shift) & 511).read();
                if entry & PRESENT == 0 {
                    valid = false;
                    break;
                }
                table = (entry & 0x000f_ffff_ffff_f000) as *mut u64;
            }
            let count = ((end - va) / 4096).min(512 - ((va >> 12) & 511));
            if valid {
                core::ptr::write_bytes(table.add((va >> 12) & 511), 0, count);
            }
            va += count * 4096;
        }
        reload();
    }
}
/// # Safety
/// Sole stopped/running inference owner, IRQ masked. Toggle access at the PDE
/// boundary, retaining private PTEs across quanta without exposing any of them
/// to the next legacy EL0 invocation. These windows never contain legacy pages.
#[cfg(feature = "native-inference")]
pub unsafe fn inference_access(enabled: bool, model_enabled: bool) {
    unsafe {
        let windows = [
            (gen_inference::capsule::BASE, gen_inference::IMAGE_BYTES),
            (gen_inference::capsule::STACK, gen_inference::STACK_BYTES),
        ];
        for (start, bytes) in windows {
            let first = start & !0x1f_ffff;
            let end = (start + bytes + 0x1f_ffff) & !0x1f_ffff;
            for va in (first..end).step_by(2 * 1024 * 1024) {
                let mut table = (&raw mut ROOT).cast::<u64>();
                let mut valid = true;
                for shift in [39, 30] {
                    let entry = table.add((va as usize >> shift) & 511).read();
                    if entry & PRESENT == 0 {
                        valid = false;
                        break;
                    }
                    table = (entry & 0x000f_ffff_ffff_f000) as *mut u64;
                }
                if valid {
                    let slot = table.add((va as usize >> 21) & 511);
                    let entry = slot.read();
                    if entry & PRESENT != 0 {
                        slot.write(if enabled { entry | USER } else { entry & !USER });
                    }
                }
            }
        }
        window_access(
            gen_inference::capsule::PRIVATE,
            gen_inference::PRIVATE_BYTES,
            enabled,
        );
        model_access(enabled && model_enabled);
        reload();
    }
}
/// # Safety
/// CPU0 owns the active capsule and IRQ is masked or execution is inside its
/// syscall gate. This only changes the separate public-model virtual window.
#[cfg(feature = "native-inference")]
pub unsafe fn inference_model_access(enabled: bool) {
    unsafe {
        model_access(enabled);
        reload();
    }
}
#[cfg(feature = "native-inference")]
unsafe fn model_access(enabled: bool) {
    // The exclusive public model window starts on a 1-GiB boundary. Changing
    // its two PDPT gates is constant work; munmap never walks 300K file pages.
    unsafe {
        window_access(
            gen_inference::capsule::MODEL,
            gen_inference::capsule::MODEL_WINDOW_BYTES,
            enabled,
        );
    }
}
#[cfg(feature = "native-inference")]
unsafe fn window_access(start: u64, bytes: u64, enabled: bool) {
    const UNIT: u64 = 1024 * 1024 * 1024;
    assert!(start.is_multiple_of(UNIT) && bytes.is_multiple_of(UNIT));
    let end = start.checked_add(bytes).expect("admitted user window");
    assert!(end < 1u64 << 47);
    unsafe {
        let root = (&raw mut ROOT).cast::<u64>();
        for va in (start..end).step_by(UNIT as usize) {
            let parent = root.add((va as usize >> 39) & 511).read();
            if parent & PRESENT != 0 {
                let table = (parent & 0x000f_ffff_ffff_f000) as *mut u64;
                let slot = table.add((va as usize >> 30) & 511);
                let entry = slot.read();
                if entry & PRESENT != 0 {
                    slot.write(if enabled { entry | USER } else { entry & !USER });
                }
            }
        }
    }
}
unsafe fn page(va: usize, pa: usize, flags: u64) {
    unsafe {
        let root = (&raw mut ROOT).cast::<u64>();
        let pdpt = child(root, (va >> 39) & 511, flags & USER != 0);
        let pd = child(pdpt, (va >> 30) & 511, flags & USER != 0);
        let pt = child(pd, (va >> 21) & 511, flags & USER != 0);
        pt.add((va >> 12) & 511).write(pa as u64 | PRESENT | flags);
    }
}
pub unsafe fn device(region: Region) -> Result<(), &'static str> {
    if region.size == 0 || !region.start.is_multiple_of(4096) || region.end().is_none() {
        return Err("invalid MMIO reservation");
    };
    let pages = region.size.div_ceil(4096);
    if pages > 65536 {
        return Err("MMIO mapping budget");
    };
    let end = region
        .start
        .checked_add(pages * 4096)
        .ok_or("MMIO range overflow")?;
    if region.start < 4096 || end > 0x0000_8000_0000_0000 {
        return Err("MMIO outside identity address space");
    }
    let region = Region::new(region.start, end - region.start);
    #[cfg(feature = "native-inference")]
    if gen_inference::capsule::overlaps_virtual(region.start as u64, region.size as u64) {
        return Err("MMIO aliases inference userspace");
    }
    let user = Region::new(
        gen_abi::IMAGE_BASE,
        gen_abi::STACK_BASE + gen_abi::STACK_SIZE - gen_abi::IMAGE_BASE,
    );
    if region.start < user.end().ok_or("user range")? && user.start < end {
        return Err("MMIO aliases userspace");
    }
    let boot = handoff();
    for descriptor in &boot.memory[..boot.memory_count as usize] {
        // Never remap RAM, firmware code/data, ACPI or persistent memory as a
        // device. A malformed BAR cannot overwrite private WB mappings.
        if matches!(descriptor.kind, 1..=7 | 9 | 10 | 14) {
            let other_end = descriptor
                .start
                .checked_add(descriptor.pages.checked_mul(4096).ok_or("UEFI range")?)
                .ok_or("UEFI range")?;
            if (region.start as u64) < other_end && descriptor.start < end as u64 {
                return Err("MMIO aliases reserved RAM");
            }
        }
    }
    unsafe {
        for i in 0..pages {
            page(
                region.start + i * 4096,
                region.start + i * 4096,
                WRITE | NX | DEVICE,
            );
        }
        reload();
    }
    Ok(())
}
unsafe fn reload() {
    unsafe {
        asm!("mov cr3, {}",in(reg)(&raw const ROOT as usize),options(nostack,preserves_flags));
    }
}
unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __stack_guard: u8;
    static __service_stack_guard: u8;
    static __resident_stack_guard: u8;
    static __interactive_stack_guard: u8;
    static __idle_stack_guard: u8;
}
/// # Safety
/// CPU0 before allocation/user execution; the signed loader reserved the exact
/// owned region, and the BSP validated its final UEFI map before this call.
pub unsafe fn init(map: MemoryMap) {
    unsafe {
        let mut fpu_cr0: usize;
        asm!("mov {}, cr0",out(reg)fpu_cr0,options(nomem,nostack,preserves_flags));
        asm!("mov cr0, {}",in(reg)fpu_cr0&!12usize,options(nostack,preserves_flags));
        let mut cr4: usize;
        asm!("mov {}, cr4",out(reg)cr4,options(nomem,nostack,preserves_flags));
        asm!("mov cr4, {}",in(reg)(cr4|(1<<9))&!(1<<16),options(nostack,preserves_flags));
        for msr in [0xc000_0100u32, 0xc000_0101, 0xc000_0102] {
            asm!("wrmsr",in("ecx")msr,in("eax")0u32,in("edx")0u32,options(nostack));
        }
        asm!(
            "fninit",
            "pxor xmm0,xmm0",
            "pxor xmm1,xmm1",
            "pxor xmm2,xmm2",
            "pxor xmm3,xmm3",
            "pxor xmm4,xmm4",
            "pxor xmm5,xmm5",
            "pxor xmm6,xmm6",
            "pxor xmm7,xmm7",
            "pxor xmm8,xmm8",
            "pxor xmm9,xmm9",
            "pxor xmm10,xmm10",
            "pxor xmm11,xmm11",
            "pxor xmm12,xmm12",
            "pxor xmm13,xmm13",
            "pxor xmm14,xmm14",
            "pxor xmm15,xmm15",
            options(nostack)
        );
        asm!("mov cr0, {}",in(reg)fpu_cr0|12usize,options(nostack,preserves_flags));
        let boot = handoff();
        boot.validate().expect("UEFI handoff reservations");
        let text = Region::new(
            &raw const __text_start as usize,
            &raw const __text_end as usize - &raw const __text_start as usize,
        );
        let ro = Region::new(
            &raw const __rodata_start as usize,
            &raw const __rodata_end as usize - &raw const __rodata_start as usize,
        );
        let guards = [
            &raw const __stack_guard as usize,
            &raw const __service_stack_guard as usize,
            &raw const __resident_stack_guard as usize,
            &raw const __interactive_stack_guard as usize,
            &raw const __idle_stack_guard as usize,
        ];
        for a in (boot.owned_start as usize..boot.owned_end as usize).step_by(4096) {
            if guards.contains(&a) {
                continue;
            }
            let flags = if text.contains(Region::new(a, 4096)) {
                0
            } else if ro.contains(Region::new(a, 4096)) {
                NX
            } else {
                WRITE | NX
            };
            page(a, a, flags);
        }
        let fb = boot.framebuffer;
        let bytes = (fb.bytes as usize).div_ceil(4096) * 4096;
        #[cfg(feature = "native-inference")]
        assert!(
            !gen_inference::capsule::overlaps_virtual(fb.start, bytes as u64),
            "GOP aliases inference userspace"
        );
        for a in (fb.start as usize..fb.start as usize + bytes).step_by(4096) {
            page(a, a, WRITE | NX | DEVICE)
        }
        map.validate_with(
            Region::new(
                gen_abi::IMAGE_BASE,
                gen_abi::STACK_BASE + gen_abi::STACK_SIZE - gen_abi::IMAGE_BASE,
            ),
            gen_hal::MappingLimits {
                kernel_bytes: 64 * 1024 * 1024,
                physical_end: 1u64 << 47,
                kernel_alignment: 4096,
            },
        )
        .expect("BSP memory map");
        for region in map.devices {
            #[cfg(feature = "native-inference")]
            assert!(
                !gen_inference::capsule::overlaps_virtual(region.start as u64, region.size as u64),
                "BSP MMIO aliases inference userspace"
            );
            for a in (region.start..region.end().expect("MMIO bounds")).step_by(4096) {
                page(a, a, WRITE | NX | DEVICE);
            }
        }
        let eax: u32;
        let edx: u32;
        asm!("rdmsr",in("ecx")0xc0000080u32,out("eax")eax,out("edx")edx,options(nostack));
        asm!("wrmsr",in("ecx")0xc0000080u32,in("eax")eax|(1<<11),in("edx")edx,options(nostack));
        reload();
        let mut cr0: usize;
        asm!("mov {}, cr0",out(reg)cr0,options(nomem,nostack,preserves_flags));
        cr0 |= 1 << 16;
        asm!("mov cr0, {}",in(reg)cr0,options(nostack,preserves_flags));
    }
}
/// # Safety
/// Exclusive task owner; bounded ELF permissions and private initialized backing.
pub unsafe fn activate_user(image: &gen_abi::Image, image_physical: usize, stack_physical: usize) {
    unsafe {
        deactivate_user();
        for i in 0..gen_abi::IMAGE_PAGES {
            let permission = image.pages[i];
            if permission == 0 {
                continue;
            }
            page(
                gen_abi::IMAGE_BASE + i * 4096,
                image_physical + i * 4096,
                USER | if permission & gen_abi::WRITE != 0 {
                    WRITE
                } else {
                    0
                } | if permission & gen_abi::EXECUTE == 0 {
                    NX
                } else {
                    0
                },
            );
        }
        for i in 0..gen_abi::STACK_SIZE / 4096 {
            page(
                gen_abi::STACK_BASE + i * 4096,
                stack_physical + i * 4096,
                USER | WRITE | NX,
            )
        }
        reload();
    }
}
pub unsafe fn deactivate_user() {
    unsafe {
        for region in [
            Region::new(gen_abi::IMAGE_BASE, gen_abi::IMAGE_SIZE),
            Region::new(gen_abi::STACK_BASE, gen_abi::STACK_SIZE),
        ] {
            for va in (region.start..region.start + region.size).step_by(4096) {
                let mut p = (&raw mut ROOT).cast::<u64>();
                let mut valid = true;
                for shift in [39, 30, 21] {
                    let entry = p.add((va >> shift) & 511).read();
                    if entry & PRESENT == 0 {
                        valid = false;
                        break;
                    }
                    p = (entry & 0x000f_ffff_ffff_f000) as *mut u64;
                }
                if valid {
                    p.add((va >> 12) & 511).write(0);
                }
            }
        }
        reload();
    }
}

pub unsafe fn publish_code(_address: usize, _length: usize) {
    super::mmio::barrier();
}
