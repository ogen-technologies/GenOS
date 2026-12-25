//! Preallocated, fallible capsule mappings. No fault, syscall or quantum grows
//! the page-table pool or accepts a virtual-to-physical translation from EL0.
use super::*;
#[path = "inference_plan.rs"]
mod plan;
pub use plan::{EXTRA_TABLES, TABLE_COUNT};
static mut POLICY: Option<plan::Plan> = None;

/// # Safety
/// CPU0's sole stopped owner, before CPL3. BSP validated every physical extent
/// against loader ownership, framebuffer, signed handoff and other reservations.
pub unsafe fn prepare(
    r: gen_boot::uefi::inference::Reservations,
    model_bytes: u64,
) -> Result<(), &'static str> {
    r.validate(handoff(), true)
        .map_err(|_| "unowned inference memory")?;
    let p = plan::Plan::new(
        (r.image_start, r.image_bytes),
        (r.private_start, r.private_bytes),
        (r.model_start, r.model_bytes),
        model_bytes,
    )?;
    unsafe {
        if let Some(old) = core::ptr::addr_of!(POLICY).read() {
            return if old == p {
                Ok(())
            } else {
                Err("inference memory policy is immutable")
            };
        }
        if USED > plan::BASELINE_TABLES {
            return Err("inference baseline table budget");
        }
        if USED
            .checked_add(p.additional_tables(
                gen_abi::IMAGE_BASE as u64,
                (gen_abi::STACK_TOP - gen_abi::IMAGE_BASE) as u64,
            )?)
            .is_none_or(|n| n > TABLE_COUNT)
        {
            return Err("inference table reservation budget");
        }
        for rule in p.rules {
            reserve(rule.address, rule.bytes)?;
        }
        reserve(
            gen_abi::IMAGE_BASE as u64,
            (gen_abi::STACK_TOP - gen_abi::IMAGE_BASE) as u64,
        )?;
        core::ptr::addr_of_mut!(POLICY).write(Some(p));
    }
    Ok(())
}
unsafe fn reserve(start: u64, bytes: u64) -> Result<(), &'static str> {
    let end = start.checked_add(bytes).ok_or("table range")?;
    unsafe {
        for va in ((start & !0x1f_ffff)..end).step_by(2 * 1024 * 1024) {
            let root = (&raw mut ROOT).cast::<u64>();
            let pdpt = try_child(root, (va as usize >> 39) & 511, false)?;
            let pd = try_child(pdpt, (va as usize >> 30) & 511, false)?;
            let _pt = try_child(pd, (va as usize >> 21) & 511, false)?;
        }
    }
    Ok(())
}
/// # Safety
/// Sole capsule owner. Range must match the exact BSP policy prepared above.
/// Interrupt/epoch gates keep every EL0 reference out of other owners.
pub unsafe fn map(
    va: usize,
    pa: usize,
    bytes: usize,
    user: bool,
    write: bool,
    execute: bool,
) -> Result<(), &'static str> {
    if !va.is_multiple_of(4096)
        || !pa.is_multiple_of(4096)
        || !bytes.is_multiple_of(4096)
        || bytes == 0
        || write && execute
    {
        return Err("inference mapping alignment/rights");
    }
    let p = unsafe { core::ptr::addr_of!(POLICY).read() }.ok_or("unprepared inference memory")?;
    if !p
        .rules
        .iter()
        .any(|r| r.allows(va as u64, pa as u64, bytes as u64, user, write, execute))
    {
        return Err("inference mapping is outside owned translation");
    }
    unsafe {
        for offset in (0..bytes).step_by(4096) {
            let address = va + offset;
            let mut table = (&raw mut ROOT).cast::<u64>();
            for shift in [39, 30, 21] {
                let slot = table.add((address >> shift) & 511);
                let e = slot.read();
                if e & PRESENT == 0 || e & (1 << 7) != 0 {
                    return Err("inference mapping was not preallocated");
                }
                if user {
                    slot.write(e | USER);
                }
                table = (e & 0x000f_ffff_ffff_f000) as *mut u64;
            }
            table.add((address >> 12) & 511).write(
                (pa + offset) as u64
                    | PRESENT
                    | if user { USER } else { 0 }
                    | if write { WRITE } else { 0 }
                    | if execute { 0 } else { NX },
            );
        }
        reload();
    }
    Ok(())
}
#[cfg(feature = "inference-selftest")]
pub fn allocated_tables() -> usize {
    unsafe { USED }
}
