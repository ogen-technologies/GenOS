//! One RX and one TX buffer, exclusively owned by the retained shared link.
//! Modern VirtIO without offload: every received Ethernet packet is validated by
//! the IP stack. The device has no DMA mapping into user memory or the key vault.
use crate::arch::aarch64::mmio::{barrier, read32, write32};
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use gen_hal::services::{DeviceError, NetworkDevice};
static IRQ_DEVICE: AtomicUsize = AtomicUsize::new(0);
static IRQ_NUMBER: AtomicU32 = AtomicU32::new(u32::MAX);
static IRQ_COUNT: AtomicU64 = AtomicU64::new(0);
const AVAIL: usize = 0x100;
const USED: usize = 0x200;
const DATA: usize = 0x400;
fn r16(p: usize) -> u16 {
    unsafe { core::ptr::read_volatile(p as *const u16) }
}
fn w16(p: usize, v: u16) {
    unsafe { core::ptr::write_volatile(p as *mut u16, v) }
}
fn r8(p: usize) -> u8 {
    unsafe { core::ptr::read_volatile(p as *const u8) }
}
fn w8(p: usize, v: u8) {
    unsafe { core::ptr::write_volatile(p as *mut u8, v) }
}
fn w64(p: usize, v: u64) {
    unsafe { core::ptr::write_volatile(p as *mut u64, v) }
}
struct Ring {
    page: usize,
    posted: u16,
    used: u16,
}
impl Ring {
    unsafe fn init(base: usize, page: usize, index: u32) -> Result<Self, DeviceError> {
        unsafe {
            write32(base + 0x30, index);
            if read32(base + 0x34) < 8 {
                return Err(DeviceError::Failed);
            }
            for offset in (0..4096).step_by(8) {
                w64(page + offset, 0);
            }
            w16(page + AVAIL, 1);
            write32(base + 0x38, 8);
            for (reg, addr) in [(0x80, page), (0x90, page + AVAIL), (0xa0, page + USED)] {
                write32(base + reg, addr as u32);
                write32(base + reg + 4, (addr as u64 >> 32) as u32);
            }
            barrier();
            write32(base + 0x44, 1);
        }
        Ok(Self {
            page,
            posted: 0,
            used: 0,
        })
    }
    fn post(&mut self, base: usize, index: u32, length: u32, write: bool) {
        w64(self.page, (self.page + DATA) as u64);
        unsafe {
            write32(self.page + 8, length);
        }
        w16(self.page + 12, if write { 2 } else { 0 });
        w16(self.page + 14, 0);
        w16(self.page + AVAIL + 4 + (self.posted as usize % 8) * 2, 0);
        barrier();
        self.posted = self.posted.wrapping_add(1);
        w16(self.page + AVAIL + 2, self.posted);
        barrier();
        unsafe {
            write32(base + 0x50, index);
        }
    }
    fn completed(&mut self, max: u32) -> Result<Option<u32>, DeviceError> {
        barrier();
        let index = r16(self.page + USED + 2);
        if index == self.used {
            return Ok(None);
        }
        if index != self.used.wrapping_add(1) || index != self.posted {
            return Err(DeviceError::Failed);
        }
        let entry = self.page + USED + 4 + (self.used as usize % 8) * 8;
        let (id, length) = unsafe { (read32(entry), read32(entry + 4)) };
        if id != 0 || length > max {
            return Err(DeviceError::Failed);
        }
        self.used = index;
        Ok(Some(length))
    }
}
pub struct Net<const MMIO: usize, const DMA: usize, const IRQ_BASE: u32> {
    base: usize,
    rx: Ring,
    tx: Ring,
    address: [u8; 6],
    failed: bool,
}
impl<const MMIO: usize, const DMA: usize, const IRQ_BASE: u32> Net<MMIO, DMA, IRQ_BASE> {
    /// # Safety
    /// Exclusive ownership of this device and both reserved NC DMA pages; no
    /// earlier instance may remain alive, including inside a suspended future.
    pub unsafe fn init() -> Result<Self, DeviceError> {
        let base = (0..32)
            .map(|i| MMIO + i * 0x200)
            .find(|p| unsafe {
                read32(*p) == 0x74726976 && read32(*p + 4) == 2 && read32(*p + 8) == 1
            })
            .ok_or(DeviceError::Unavailable)?;
        unsafe {
            write32(base + 0x70, 0);
            barrier();
            if read32(base + 0x70) != 0 {
                return Err(DeviceError::Failed);
            }
            write32(base + 0x70, 3);
            write32(base + 0x14, 0);
            if read32(base + 0x10) & (1 << 5) == 0 {
                return Err(DeviceError::Failed);
            }
            write32(base + 0x14, 1);
            if read32(base + 0x10) & 1 == 0 {
                return Err(DeviceError::Failed);
            }
            write32(base + 0x24, 0);
            write32(base + 0x20, 1 << 5);
            write32(base + 0x24, 1);
            write32(base + 0x20, 1);
            write32(base + 0x70, 11);
            if read32(base + 0x70) & 8 == 0 {
                return Err(DeviceError::Failed);
            }
            let rx = Ring::init(base, DMA, 0)?;
            let tx = Ring::init(base, DMA + 4096, 1)?;
            let generation = read32(base + 0xfc);
            let mut address = [0; 6];
            for (i, b) in address.iter_mut().enumerate() {
                *b = r8(base + 0x100 + i);
            }
            barrier();
            if generation != read32(base + 0xfc) || address == [0; 6] || address[0] & 1 != 0 {
                return Err(DeviceError::Failed);
            }
            write32(base + 0x70, 15);
            let mut result = Self {
                base,
                rx,
                tx,
                address,
                failed: false,
            };
            result.rx.post(base, 0, 1526, true);
            Ok(result)
        }
    }
    fn fail(&mut self) -> DeviceError {
        self.failed = true;
        unsafe {
            write32(self.base + 0x70, 0x80);
        }
        DeviceError::Failed
    }
}
impl<const MMIO: usize, const DMA: usize, const IRQ_BASE: u32> NetworkDevice
    for Net<MMIO, DMA, IRQ_BASE>
{
    fn enable_interrupts<C: gen_hal::InterruptController>(&mut self) -> Result<(), DeviceError> {
        let slot = self
            .base
            .checked_sub(MMIO)
            .filter(|offset| offset.is_multiple_of(0x200))
            .map(|offset| offset / 0x200)
            .filter(|slot| *slot < 32)
            .ok_or(DeviceError::Failed)?;
        let irq = IRQ_BASE
            .checked_add(slot as u32)
            .ok_or(DeviceError::Failed)?;
        let _guard = crate::scheduler::InterruptGuard::new();
        if self.failed || IRQ_DEVICE.load(Ordering::Acquire) != 0 {
            return Err(DeviceError::Failed);
        }
        // Publish immutable routing before enabling the level-triggered line.
        // ISR code never borrows the mutable ring owner or copies packet bytes.
        IRQ_NUMBER.store(irq, Ordering::Relaxed);
        IRQ_COUNT.store(0, Ordering::Relaxed);
        IRQ_DEVICE.store(self.base, Ordering::Release);
        if C::enable_spi(irq, false).is_err() {
            IRQ_DEVICE.store(0, Ordering::Release);
            IRQ_NUMBER.store(u32::MAX, Ordering::Relaxed);
            return Err(DeviceError::Failed);
        }
        w16(self.rx.page + AVAIL, 0);
        w16(self.tx.page + AVAIL, 0);
        barrier();
        Ok(())
    }
    fn interrupt(irq: u32) -> bool {
        let base = IRQ_DEVICE.load(Ordering::Acquire);
        if base == 0 || IRQ_NUMBER.load(Ordering::Relaxed) != irq {
            return false;
        }
        // SAFETY: the sole live owner published this mapped MMIO window while
        // IRQs were masked. Drop withdraws it before resetting the device.
        unsafe {
            let status = read32(base + 0x60) & 3;
            if status == 0 {
                return false;
            }
            write32(base + 0x64, status);
            barrier();
        }
        // The handler is the sole writer on CPU0; initialization also masks IRQ.
        // Saturation preserves monotonic diagnostics instead of wrapping.
        IRQ_COUNT.store(
            IRQ_COUNT.load(Ordering::Relaxed).saturating_add(1),
            Ordering::Relaxed,
        );
        true
    }
    fn interrupt_count() -> Option<u64> {
        (IRQ_DEVICE.load(Ordering::Acquire) != 0).then(|| IRQ_COUNT.load(Ordering::Relaxed))
    }
    fn address(&self) -> [u8; 6] {
        self.address
    }
    fn can_transmit(&mut self) -> Result<bool, DeviceError> {
        if self.failed {
            return Err(DeviceError::Failed);
        }
        if self.tx.used == self.tx.posted {
            return Ok(true);
        }
        match self.tx.completed(0) {
            Ok(v) => Ok(v.is_some()),
            Err(_) => Err(self.fail()),
        }
    }
    fn receive(&mut self, output: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        if self.failed {
            return Err(DeviceError::Failed);
        }
        let Some(length) = self.rx.completed(1526).map_err(|_| self.fail())? else {
            return Ok(None);
        };
        let length = length as usize;
        if length < 26
            || length - 12 > output.len()
            || r8(DMA + DATA) != 0
            || r8(DMA + DATA + 1) != 0
            || r16(DMA + DATA + 10) > 1
        {
            return Err(self.fail());
        }
        for (i, b) in output[..length - 12].iter_mut().enumerate() {
            *b = r8(DMA + DATA + 12 + i);
        }
        self.rx.post(self.base, 0, 1526, true);
        Ok(Some(length - 12))
    }
    fn transmit(&mut self, bytes: &[u8]) -> Result<(), DeviceError> {
        if !crate::service::operation_current() {
            return Err(DeviceError::Unavailable);
        }
        if !(14..=1514).contains(&bytes.len()) || !self.can_transmit()? {
            return Err(DeviceError::Bounds);
        }
        for i in 0..12 {
            w8(DMA + 4096 + DATA + i, 0);
        }
        for (i, b) in bytes.iter().enumerate() {
            w8(DMA + 4096 + DATA + 12 + i, *b);
        }
        // Linearize revocation against publishing the prepared descriptor.
        let _guard = crate::scheduler::InterruptGuard::new();
        if !crate::service::operation_current() {
            return Err(DeviceError::Unavailable);
        }
        self.tx.post(self.base, 1, (bytes.len() + 12) as u32, false);
        Ok(())
    }
}
impl<const MMIO: usize, const DMA: usize, const IRQ_BASE: u32> Drop for Net<MMIO, DMA, IRQ_BASE> {
    fn drop(&mut self) {
        let _guard = crate::scheduler::InterruptGuard::new();
        if IRQ_DEVICE.load(Ordering::Acquire) == self.base {
            IRQ_DEVICE.store(0, Ordering::Release);
            IRQ_NUMBER.store(u32::MAX, Ordering::Relaxed);
        }
        unsafe {
            write32(self.base + 0x70, 0);
            barrier();
        }
    }
}
