//! Modern PCI VirtIO transport. Descriptor memory is BSP-owned, below 4 GiB,
//! coherent on this x86 reference; no application/stack address reaches DMA.
use super::pci::Function;
use crate::arch::cpu::mmio::*;
use core::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
pub const SIZE: usize = 64;
const AVAIL: usize = 1024;
const USED: usize = 2048;
pub const DATA: usize = 4096;
static IRQ_BASE: AtomicUsize = AtomicUsize::new(usize::MAX);
static CLAIMED: AtomicU16 = AtomicU16::new(0);
struct SlotClaim(usize);
impl SlotClaim {
    fn acquire(slot: usize) -> Result<Self, &'static str> {
        let mask = 1u16 << slot;
        if CLAIMED.fetch_or(mask, Ordering::AcqRel) & mask != 0 {
            return Err("VirtIO DMA slot already owned");
        }
        Ok(Self(slot))
    }
}
impl Drop for SlotClaim {
    fn drop(&mut self) {
        CLAIMED.fetch_and(!(1u16 << self.0), Ordering::Release);
    }
}
static ISR: [AtomicUsize; 16] = [const { AtomicUsize::new(0) }; 16];
#[cfg(not(feature = "pc-external-selftest"))]
pub fn interrupt(vector: u32) -> bool {
    let Some(i) = vector
        .checked_sub(IRQ_BASE.load(Ordering::Acquire) as u32)
        .filter(|i| *i < 16)
    else {
        return false;
    };
    let a = ISR[i as usize].load(Ordering::Acquire);
    if a == 0 {
        return false;
    }
    unsafe {
        let _ = read8(a);
    }
    true
}
pub struct Device {
    pub function: Function,
    pub common: usize,
    #[cfg(not(feature = "pc-external-selftest"))]
    pub config: usize,
    notify: usize,
    notify_length: usize,
    multiplier: u32,
    #[cfg(not(feature = "pc-external-selftest"))]
    pub vector: u16,
    pub slot: usize,
    msix: u8,
    failed: bool,
    dma: usize,
    _claim: SlotClaim,
}
impl Device {
    pub fn find(kind: u16, ordinal: usize, dma: usize, irq: u8) -> Result<Self, &'static str> {
        if dma == 0
            || !dma.is_multiple_of(0x100000)
            || dma
                .checked_add(16 * 1024 * 1024)
                .is_none_or(|end| end > u32::MAX as usize)
            || !(32..=239).contains(&irq)
        {
            return Err("VirtIO BSP DMA/IRQ reservation");
        }
        if IRQ_BASE
            .compare_exchange(
                usize::MAX,
                usize::from(irq),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err_and(|actual| actual != usize::from(irq))
        {
            return Err("VirtIO IRQ bank belongs to another BSP");
        }
        let mut n = 0;
        let f = super::pci::find(|f| {
            if f.vendor == 0x1af4 && f.device == 0x1040 + kind {
                let yes = n == ordinal;
                n += 1;
                yes
            } else {
                false
            }
        })?;
        let slot = match kind {
            1 => 0,
            2 => 1,
            4 => 2,
            18 => 3 + ordinal,
            _ => return Err("unsupported VirtIO class"),
        };
        if slot >= 16 {
            return Err("VirtIO interrupt budget");
        }
        let claim = SlotClaim::acquire(slot)?;
        f.command(2 | (1 << 10), 4);
        let vector = u16::from(irq) + slot as u16;
        let mut common = 0;
        let mut config = 0;
        let mut notify = 0;
        let mut isr = 0;
        let mut multiplier = 0;
        let mut notify_length = 0;
        let mut msix = 0;
        f.capabilities(|at, id| {
            if id == 9 {
                if at > 0xec {
                    return Err("VirtIO capability configuration bounds");
                }
                let h = f.read(at);
                let len = (h >> 16) & 255;
                let kind = (h >> 24) as u8;
                if len < 16 {
                    return Err("VirtIO capability truncated");
                };
                let bar = f.read(at + 4) as u8;
                let offset = f.read(at + 8);
                let length = f.read(at + 12);
                if matches!(kind, 1..=4) {
                    let minimum = match kind {
                        1 => 56,
                        2 => 2,
                        3 => 1,
                        4 => match f.device {
                            0x1041 => 6,
                            0x1042 => 8,
                            0x1052 => 136,
                            _ => 0,
                        },
                        _ => 0,
                    };
                    if length < minimum {
                        return Err("VirtIO capability resource truncated");
                    }
                    let a = f.map(bar, offset, length)?;
                    match kind {
                        1 => common = a,
                        2 => {
                            if len < 20 {
                                return Err("VirtIO notify capability");
                            };
                            notify = a;
                            notify_length = length as usize;
                            multiplier = f.read(at + 16)
                        }
                        3 => isr = a,
                        4 => config = a,
                        _ => {}
                    }
                }
            } else if id == 0x11 {
                msix = at;
            }
            Ok(())
        })?;
        if common == 0
            || (config == 0 && kind != 4)
            || notify == 0
            || isr == 0
            || msix == 0
            || multiplier == 0
            || multiplier > 4096
        {
            return Err("VirtIO PCI capabilities unavailable");
        }
        unsafe {
            write8(common + 20, 0);
            if read8(common + 20) != 0 {
                return Err("VirtIO ownership reset");
            }
        }
        f.enable_message_interrupt(vector as u8)?;
        ISR[slot].store(isr, Ordering::Release);
        Ok(Self {
            function: f,
            common,
            #[cfg(not(feature = "pc-external-selftest"))]
            config,
            notify,
            notify_length,
            multiplier,
            #[cfg(not(feature = "pc-external-selftest"))]
            vector,
            slot,
            msix,
            failed: false,
            dma: dma + slot * 0x100000,
            _claim: claim,
        })
    }
    pub fn start(&self, wanted: u32) -> Result<u32, &'static str> {
        unsafe {
            write8(self.common + 20, 0);
            if read8(self.common + 20) != 0 {
                return Err("VirtIO reset");
            };
            write8(self.common + 20, 3);
            write32(self.common, 1);
            if read32(self.common + 4) & 1 == 0 {
                return Err("VirtIO VERSION_1");
            };
            write32(self.common, 0);
            let features = read32(self.common + 4) & wanted;
            write32(self.common + 8, 0);
            write32(self.common + 12, features);
            write32(self.common + 8, 1);
            write32(self.common + 12, 1);
            write8(self.common + 20, 11);
            if read8(self.common + 20) & 8 == 0 {
                return Err("VirtIO feature refusal");
            };
            write16(self.common + 16, 0xffff);
            Ok(features)
        }
    }
    pub fn ready(&self) {
        self.function.command(4, 0);
        unsafe {
            write8(self.common + 20, 15);
            barrier();
        }
    }
    pub fn failed(&self) -> bool {
        self.failed
    }
    pub fn fail(&mut self) {
        self.failed = true;
        self.stop();
    }
    fn stop(&self) {
        let c = self.function.read(self.msix);
        self.function.write(self.msix, c | (1 << 30));
        self.function.command(0, 4);
        unsafe {
            write8(self.common + 20, 0);
            barrier();
        }
        ISR[self.slot].store(0, Ordering::Release);
        let mut reset = false;
        for _ in 0..1024 {
            if unsafe { read8(self.common + 20) } == 0 {
                reset = true;
                break;
            }
            core::hint::spin_loop();
        }
        // A failed reset quarantines this fixed, never-reallocated reservation.
        // Clear private payload only after reset acknowledged and DMA stopped.
        if reset && self.function.read(4) & 4 == 0 {
            unsafe {
                core::ptr::write_bytes(self.dma as *mut u8, 0, 0x100000);
            }
            barrier();
        }
    }
    pub fn queue(&self, index: u16) -> Result<Queue, &'static str> {
        if index >= 4 || index >= unsafe { read16(self.common + 18) } {
            return Err("VirtIO queue index");
        }
        let base = self.dma + usize::from(index) * 0x40000;
        unsafe {
            write16(self.common + 22, index);
            let size = read16(self.common + 24).min(SIZE as u16);
            if size < 8 || !size.is_power_of_two() {
                return Err("VirtIO queue capacity");
            };
            if read16(self.common + 28) != 0 {
                return Err("VirtIO queue already active");
            };
            core::ptr::write_bytes(base as *mut u8, 0, 0x40000);
            write16(self.common + 24, size);
            write16(self.common + 26, 0);
            if read16(self.common + 26) != 0 {
                return Err("VirtIO MSI-X unavailable");
            };
            for (offset, p) in [(32, base), (40, base + AVAIL), (48, base + USED)] {
                write32(self.common + offset, p as u32);
                write32(self.common + offset + 4, 0);
            }
            let offset = usize::from(read16(self.common + 30))
                .checked_mul(self.multiplier as usize)
                .ok_or("VirtIO notify overflow")?;
            if offset
                .checked_add(2)
                .is_none_or(|end| end > self.notify_length)
            {
                return Err("VirtIO notify outside capability");
            }
            let notify = self
                .notify
                .checked_add(offset)
                .ok_or("VirtIO notify overflow")?;
            write16(self.common + 28, 1);
            Ok(Queue {
                base,
                index,
                notify,
                available: 0,
                used: 0,
                size,
                inflight: 0,
                #[cfg(feature = "el0-selftest")]
                service: self.slot < 3,
            })
        }
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        self.stop();
    }
}
pub struct Queue {
    pub base: usize,
    index: u16,
    notify: usize,
    available: u16,
    used: u16,
    size: u16,
    inflight: u64,
    #[cfg(feature = "el0-selftest")]
    service: bool,
}
impl Queue {
    pub fn capacity(&self) -> usize {
        usize::from(self.size)
    }
    pub fn buffer(&self, index: usize) -> usize {
        assert!(index < SIZE);
        self.base + DATA + index * 2048
    }
    pub fn descriptor(&self, index: usize, address: usize, length: usize, flags: u16, next: u16) {
        assert!(index < self.capacity() && length <= 65536);
        assert!(
            address >= self.base + DATA
                && address
                    .checked_add(length)
                    .is_some_and(|end| end <= self.base + 0x40000)
        );
        assert!(flags & !3 == 0 && (flags & 1 == 0 || usize::from(next) < SIZE));
        let a = self.base + index * 16;
        unsafe {
            (a as *mut u64).write_volatile(address as u64);
            write32(a + 8, length as u32);
            write16(a + 12, flags);
            write16(a + 14, next);
        }
    }
    pub fn submit(&mut self, index: u16) {
        #[cfg(feature = "el0-selftest")]
        if self.service {
            crate::task_tests::device_io();
        }
        assert!(index < self.size);
        assert!(
            self.inflight & (1u64 << index) == 0,
            "VirtIO head already submitted"
        );
        self.inflight |= 1u64 << index;
        unsafe {
            write16(
                self.base + AVAIL + 4 + usize::from(self.available % self.size) * 2,
                index,
            );
            barrier();
            self.available = self.available.wrapping_add(1);
            write16(self.base + AVAIL + 2, self.available);
            barrier();
            write16(self.notify, self.index);
        }
    }
    pub fn take(&mut self) -> Result<Option<(usize, usize)>, &'static str> {
        unsafe {
            let seen = read16(self.base + USED + 2);
            if seen == self.used {
                return Ok(None);
            }
            if seen.wrapping_sub(self.used) > self.size {
                return Err("VirtIO used-ring overflow");
            };
            barrier();
            let a = self.base + USED + 4 + usize::from(self.used % self.size) * 8;
            let id = read32(a) as usize;
            let length = read32(a + 4) as usize;
            if id >= self.capacity() || length > 65536 || self.inflight & (1u64 << id) == 0 {
                return Err("VirtIO completion invalid");
            };
            self.used = self.used.wrapping_add(1);
            self.inflight &= !(1u64 << id);
            Ok(Some((id, length)))
        }
    }
    pub fn wait(&mut self) -> Result<(usize, usize), &'static str> {
        let deadline = crate::timer::microseconds()
            .checked_add(100_000)
            .ok_or("VirtIO deadline")?;
        loop {
            if let Some(done) = self.take()? {
                return Ok(done);
            }
            if crate::timer::microseconds() >= deadline {
                return Err("VirtIO completion timeout");
            };
            core::hint::spin_loop();
        }
    }
}
