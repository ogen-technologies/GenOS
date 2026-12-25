//! Exclusive, identity-mapped BSP USB reservation. All buffers remain pinned
//! until the controller is stopped; an uncertain retirement quarantines them.
use super::wire::{self, Arena, Cursor, TRBS, Trb};
use crate::arch::cpu::mmio::{barrier, read32, write32};
use core::sync::atomic::{AtomicUsize, Ordering};
static START: AtomicUsize = AtomicUsize::new(0);
static END: AtomicUsize = AtomicUsize::new(0);
pub fn bind(region: gen_hal::Region) -> Result<(), &'static str> {
    if END.load(Ordering::Acquire) != 0 {
        return Err("USB DMA region already bound");
    }
    let end = region.end().ok_or("USB DMA region overflow")?;
    START.store(region.start, Ordering::Relaxed);
    END.store(end, Ordering::Release);
    Ok(())
}
fn range(address: usize, bytes: usize) -> bool {
    let end = END.load(Ordering::Acquire);
    let start = START.load(Ordering::Relaxed);
    wire::dma_range(start, end, address, bytes)
}
fn transfer(address: usize, bytes: usize) -> bool {
    let end = END.load(Ordering::Acquire);
    let start = START.load(Ordering::Relaxed);
    wire::transfer_span(start, end, address, bytes)
}

pub fn allocate(arena: &mut Arena, bytes: usize, align: usize) -> Result<usize, &'static str> {
    let p = arena
        .take(bytes, align)
        .ok_or("USB DMA reservation exhausted")?;
    // SAFETY: exclusive BSP-owned reservation, no address ever supplied by apps.
    unsafe { core::ptr::write_bytes(p as *mut u8, 0, bytes) };
    Ok(p)
}
pub fn write64(address: usize, value: u64) {
    // xHCI permits low then high 32-bit accesses to its 64-bit registers.
    unsafe {
        write32(address, value as u32);
        write32(address + 4, (value >> 32) as u32)
    }
}
pub fn read_trb(address: usize) -> Trb {
    // Producer publishes Cycle last; acquire that word before reading payload.
    let control = unsafe { read32(address + 12) };
    barrier();
    Trb::new(
        u64::from(unsafe { read32(address) }) | (u64::from(unsafe { read32(address + 4) }) << 32),
        unsafe { read32(address + 8) },
        control,
    )
}
pub fn publish(address: usize, t: Trb, cycle: bool) {
    debug_assert!(range(address, 16));
    unsafe {
        write32(address, t.parameter as u32);
        write32(address + 4, (t.parameter >> 32) as u32);
        write32(address + 8, t.status)
    }
    barrier();
    unsafe { write32(address + 12, (t.control & !1) | u32::from(cycle)) }
    barrier();
}
#[derive(Clone, Copy)]
pub struct Ring {
    pub address: usize,
    cursor: Cursor,
}
impl Ring {
    pub const EMPTY: Self = Self {
        address: 0,
        cursor: Cursor::new(),
    };
    pub fn new(arena: &mut Arena) -> Result<Self, &'static str> {
        Ok(Self {
            address: allocate(arena, 4096, 4096)?,
            cursor: Cursor::new(),
        })
    }
    /// At most one TD in flight per ring. The bounded owner enforces completion
    /// before reuse, including before wrapping the reserved Link TRB.
    pub fn push(&mut self, t: Trb) -> usize {
        let p = self.address + self.cursor.next * 16;
        publish(p, t, self.cursor.cycle);
        let cycle = self.cursor.cycle;
        if self.cursor.producer_advance() {
            publish(
                self.address + (TRBS - 1) * 16,
                Trb::new(self.address as u64, 0, (6 << 10) | 2),
                cycle,
            )
        }
        p
    }
}
pub fn copy_in(address: usize, bytes: &[u8]) -> Result<(), &'static str> {
    if !transfer(address, bytes.len()) {
        return Err("USB DMA write bounds");
    }
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len()) }
    barrier();
    Ok(())
}
pub fn copy_out(address: usize, bytes: &mut [u8]) -> Result<(), &'static str> {
    if !transfer(address, bytes.len()) {
        return Err("USB DMA read bounds");
    }
    barrier();
    unsafe { core::ptr::copy_nonoverlapping(address as *const u8, bytes.as_mut_ptr(), bytes.len()) }
    Ok(())
}
pub fn clear(address: usize, bytes: usize) {
    debug_assert!(range(address, bytes));
    unsafe { core::ptr::write_bytes(address as *mut u8, 0, bytes) }
    barrier();
}
