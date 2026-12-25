//! Intel 82574L (8086:10d3), one legacy RX/TX ring and one CPU0 MSI-X vector.
//! Reference: Intel 82574 datasheet rev3.3 §§4.6,7.1,7.4,10.2. No Linux
//! driver state is reused. QEMU evidence never qualifies a physical adapter.
use super::pci::Function;
use crate::arch::cpu::mmio::*;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use gen_hal::services::{DeviceError, NetworkDevice};
const SIZE: usize = 32;
const CAUSES: u32 = (1 << 20) | (1 << 22) | (1 << 24) | 0xd5;
static IRQ_BASE: AtomicUsize = AtomicUsize::new(0);
static INTERRUPTS: AtomicU64 = AtomicU64::new(0);
pub struct Net<const DMA: usize, const VECTOR: u8> {
    function: Function,
    registers: usize,
    mac: [u8; 6],
    rx: usize,
    tx: usize,
    pending: [bool; SIZE],
    submitted: [u64; SIZE],
    failed: bool,
}
impl<const DMA: usize, const VECTOR: u8> Net<DMA, VECTOR> {
    pub fn init(address: (u8, u8, u8)) -> Result<Self, DeviceError> {
        if !DMA.is_multiple_of(4096)
            || DMA
                .checked_add(4 * 1024 * 1024)
                .is_none_or(|end| end > u32::MAX as usize)
            || !(32..=254).contains(&VECTOR)
        {
            return Err(DeviceError::Bounds);
        }
        let function = super::pci::find(|f| {
            (f.bus, f.slot, f.function) == address
                && f.vendor == 0x8086
                && f.device == 0x10d3
                && f.class >> 8 == 0x0200
        })
        .map_err(|_| DeviceError::Unavailable)?;
        function.command(2 | (1 << 10), 4);
        let registers = function.map(0, 0, 65536).map_err(|_| DeviceError::Bounds)?;
        let mut owner = Self {
            function,
            registers,
            mac: [0; 6],
            rx: 0,
            tx: 0,
            pending: [false; SIZE],
            submitted: [0; SIZE],
            failed: false,
        };
        owner.write(0xd8, u32::MAX);
        owner.write(0, owner.read(0) | (1 << 26));
        if !owner.wait(0, 1 << 26, 0, 100_000) {
            return Err(DeviceError::Failed);
        }
        owner.write(0xd8, u32::MAX);
        if !owner.wait(0x10, 1 << 9, 1 << 9, 100_000) {
            return Err(DeviceError::Failed);
        }
        let lo = owner.read(0x5400);
        let hi = owner.read(0x5404);
        owner.mac = [
            lo as u8,
            (lo >> 8) as u8,
            (lo >> 16) as u8,
            (lo >> 24) as u8,
            hi as u8,
            (hi >> 8) as u8,
        ];
        if hi & (1 << 31) == 0 || owner.mac == [0; 6] || owner.mac[0] & 1 != 0 {
            return Err(DeviceError::Failed);
        }
        unsafe {
            core::ptr::write_bytes(DMA as *mut u8, 0, 4 * 1024 * 1024);
        }
        for i in 0..SIZE {
            unsafe {
                ((DMA + i * 16) as *mut u64).write_volatile(Self::buffer(false, i) as u64);
                (((DMA + 4096) + i * 16) as *mut u64).write_volatile(Self::buffer(true, i) as u64);
                write8((DMA + 4096) + i * 16 + 12, 1);
            }
        }
        for (at, value) in [
            (0x2800, DMA as u32),
            (0x2804, 0),
            (0x2808, (SIZE * 16) as u32),
            (0x2810, 0),
            (0x2818, (SIZE - 1) as u32),
            (0x2820, 0),
            (0x2828, 1 << 24),
            (0x282c, 0),
            (0x3800, (DMA + 4096) as u32),
            (0x3804, 0),
            (0x3808, (SIZE * 16) as u32),
            (0x3810, 0),
            (0x3818, 0),
            (0x3828, (1 << 24) | (1 << 16)),
            (0x410, 0x60200a),
            (0x5008, 0),
            (0x5000, 0),
            (0xdc, 0),
            (0xe0, 0),
            (0xe4, 0x0008_0808),
            (0xe8, 500),
        ] {
            owner.write(at, value);
        }
        for i in 0..128 {
            owner.write(0x5200 + i * 4, 0);
        }
        owner.write(0x5b00, owner.read(0x5b00) | (1 << 22));
        // Keep PHY auto-negotiation. No forced speed/duplex or offload assumptions.
        owner.write(0, (owner.read(0) | (1 << 6)) & !((1 << 11) | (1 << 12)));
        owner.write(0x100, 2 | (1 << 15) | (1 << 26)); // 2048-byte legacy buffers, strip CRC
        owner.write(0x400, 2 | 8 | (15 << 4) | (63 << 12));
        function
            .enable_message_interrupt(VECTOR)
            .map_err(|_| DeviceError::Unavailable)?;
        barrier();
        function.command(4, 0);
        Ok(owner)
    }
    fn buffer(tx: bool, i: usize) -> usize {
        DMA + if tx { 0x30000 } else { 0x10000 } + i * 2048
    }
    fn read(&self, offset: usize) -> u32 {
        unsafe { read32(self.registers + offset) }
    }
    fn write(&self, offset: usize, value: u32) {
        unsafe {
            write32(self.registers + offset, value);
        }
    }
    fn wait(&self, offset: usize, mask: u32, value: u32, duration: u64) -> bool {
        let end = crate::timer::microseconds().saturating_add(duration);
        for _ in 0..10_000_000 {
            if self.read(offset) & mask == value {
                return true;
            }
            if crate::timer::microseconds() >= end {
                return false;
            }
            core::hint::spin_loop();
        }
        false
    }
    fn stop(&mut self) {
        self.failed = true;
        self.write(0xd8, u32::MAX);
        IRQ_BASE.store(0, Ordering::Release);
        self.write(0x100, 0);
        self.write(0x400, 0);
        self.function.command(0, 4);
        self.write(0, self.read(0) | (1 << 26));
        if self.wait(0, 1 << 26, 0, 100_000) && self.function.read(4) & 4 == 0 {
            unsafe {
                core::ptr::write_bytes(DMA as *mut u8, 0, 4 * 1024 * 1024);
            }
            barrier();
        }
    }
    fn reclaim(&mut self) -> Result<(), DeviceError> {
        if self.failed {
            return Err(DeviceError::Failed);
        }
        for i in 0..SIZE {
            if !self.pending[i] {
                continue;
            }
            if unsafe { read8((DMA + 4096) + i * 16 + 12) } & 1 != 0 {
                self.pending[i] = false;
                unsafe {
                    core::ptr::write_bytes(Self::buffer(true, i) as *mut u8, 0, 2048);
                }
            } else if crate::timer::microseconds().saturating_sub(self.submitted[i]) >= 1_000_000 {
                self.stop();
                return Err(DeviceError::Failed);
            }
        }
        Ok(())
    }
}
impl<const DMA: usize, const VECTOR: u8> Drop for Net<DMA, VECTOR> {
    fn drop(&mut self) {
        self.stop();
    }
}
impl<const DMA: usize, const VECTOR: u8> NetworkDevice for Net<DMA, VECTOR> {
    fn address(&self) -> [u8; 6] {
        self.mac
    }
    fn can_transmit(&mut self) -> Result<bool, DeviceError> {
        self.reclaim()?;
        Ok(!self.pending[self.tx] && self.read(8) & 2 != 0)
    }
    fn receive(&mut self, out: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        if self.failed {
            return Err(DeviceError::Failed);
        }
        let d = DMA + self.rx * 16;
        let status = unsafe { read8(d + 12) };
        if status & 1 == 0 {
            return Ok(None);
        }
        barrier();
        let length = usize::from(unsafe { read16(d + 8) });
        let errors = unsafe { read8(d + 13) };
        if status & 2 == 0 || errors != 0 || !(14..=1536).contains(&length) || length > out.len() {
            self.stop();
            return Err(DeviceError::Bounds);
        }
        unsafe {
            core::ptr::copy_nonoverlapping(
                Self::buffer(false, self.rx) as *const u8,
                out.as_mut_ptr(),
                length,
            );
            core::ptr::write_bytes(Self::buffer(false, self.rx) as *mut u8, 0, 2048);
            write32(d + 8, 0);
            write32(d + 12, 0);
        }
        barrier();
        self.write(0x2818, self.rx as u32);
        self.rx = (self.rx + 1) % SIZE;
        Ok(Some(length))
    }
    fn transmit(&mut self, packet: &[u8]) -> Result<(), DeviceError> {
        if !(14..=1536).contains(&packet.len()) {
            return Err(DeviceError::Bounds);
        }
        if !self.can_transmit()? {
            return Err(DeviceError::Unavailable);
        }
        let i = self.tx;
        let d = (DMA + 4096) + i * 16;
        unsafe {
            core::ptr::copy_nonoverlapping(
                packet.as_ptr(),
                Self::buffer(true, i) as *mut u8,
                packet.len(),
            );
            write16(d + 8, packet.len() as u16);
            write8(d + 10, 0);
            write8(d + 11, 0x0b);
            write32(d + 12, 0);
        }
        self.pending[i] = true;
        self.submitted[i] = crate::timer::microseconds();
        self.tx = (i + 1) % SIZE;
        barrier();
        self.write(0x3818, self.tx as u32);
        Ok(())
    }
    fn enable_interrupts<C: gen_hal::InterruptController>(&mut self) -> Result<(), DeviceError> {
        C::enable_spi(u32::from(VECTOR), true).map_err(|_| DeviceError::Unavailable)?;
        IRQ_BASE.store(self.registers, Ordering::Release);
        self.write(0xc0, u32::MAX);
        self.write(0xd0, CAUSES);
        Ok(())
    }
    fn interrupt(irq: u32) -> bool {
        if irq != u32::from(VECTOR) {
            return false;
        }
        let base = IRQ_BASE.load(Ordering::Acquire);
        if base == 0 {
            return false;
        }
        unsafe {
            let cause = read32(base + 0xc0);
            write32(base + 0xc0, cause);
            if cause & CAUSES == 0 {
                return false;
            }
        }
        #[cfg(feature = "pc-network-selftest")]
        super::network_probe::acknowledged();
        INTERRUPTS.fetch_add(1, Ordering::Release);
        true
    }
    fn interrupt_count() -> Option<u64> {
        Some(INTERRUPTS.load(Ordering::Acquire))
    }
}
