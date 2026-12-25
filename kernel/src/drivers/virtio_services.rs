//! Small, exclusive modern VirtIO queues for entropy and durable block I/O.
//! DMA buffers are fixed platform reservations; untrusted pointers never enter
//! a descriptor. Only one request is in flight per queue, with a bounded deadline.
use crate::{
    arch::aarch64::mmio::{barrier, read32, write32},
    timer,
};
use gen_hal::services::{
    BlockDevice, DeviceError, EntropySource, SECTOR_SIZE, validate_block_range,
};
const SIZE: usize = 8;
const AVAIL: usize = 0x100;
const USED: usize = 0x200;
const DATA: usize = 0x400;
const HEADER: usize = 0x300;
const STATUS: usize = 0x320;
const BLOCK_BYTES: usize = 4096 - DATA;
const _: () = assert!(
    USED + 4 + SIZE * 8 <= HEADER
        && HEADER + 16 <= STATUS
        && STATUS < DATA
        && BLOCK_BYTES.is_multiple_of(SECTOR_SIZE)
);
fn read16(p: usize) -> u16 {
    unsafe { core::ptr::read_volatile(p as *const u16) }
}
fn write16(p: usize, v: u16) {
    unsafe { core::ptr::write_volatile(p as *mut u16, v) }
}
fn read8(p: usize) -> u8 {
    unsafe { core::ptr::read_volatile(p as *const u8) }
}
fn write8(p: usize, v: u8) {
    unsafe { core::ptr::write_volatile(p as *mut u8, v) }
}
fn write64(p: usize, v: u64) {
    unsafe { core::ptr::write_volatile(p as *mut u64, v) }
}
struct Queue {
    base: usize,
    dma: usize,
    index: u16,
    failed: bool,
}
impl Queue {
    /// # Safety
    /// Caller owns the entire aligned NC DMA page and mapped MMIO window.
    unsafe fn init(
        mmio: usize,
        dma: usize,
        device: u32,
        required: u32,
    ) -> Result<Self, DeviceError> {
        let base = (0..32)
            .map(|i| mmio + i * 0x200)
            .find(|base| unsafe {
                read32(*base) == 0x74726976 && read32(*base + 4) == 2 && read32(*base + 8) == device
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
            let features = read32(base + 0x10);
            if features & required != required || (device == 2 && features & (1 << 5) != 0) {
                write32(base + 0x70, 0x80);
                return Err(DeviceError::ReadOnly);
            }
            write32(base + 0x14, 1);
            if read32(base + 0x10) & 1 == 0 {
                write32(base + 0x70, 0x80);
                return Err(DeviceError::Failed);
            }
            write32(base + 0x24, 0);
            write32(base + 0x20, required);
            write32(base + 0x24, 1);
            write32(base + 0x20, 1);
            write32(base + 0x70, 11);
            if read32(base + 0x70) & 8 == 0 {
                return Err(DeviceError::Failed);
            }
            write32(base + 0x30, 0);
            if read32(base + 0x34) < SIZE as u32 {
                return Err(DeviceError::Failed);
            }
            for offset in (0..4096).step_by(8) {
                write64(dma + offset, 0);
            }
            write16(dma + AVAIL, 1); // bounded synchronous polling, no device ISR ownership.
            write32(base + 0x38, SIZE as u32);
            for (register, address) in [(0x80, dma), (0x90, dma + AVAIL), (0xa0, dma + USED)] {
                write32(base + register, address as u32);
                write32(base + register + 4, (address as u64 >> 32) as u32);
            }
            barrier();
            write32(base + 0x44, 1);
            write32(base + 0x70, 15);
        }
        Ok(Self {
            base,
            dma,
            index: 0,
            failed: false,
        })
    }
    fn descriptor(&mut self, index: usize, address: usize, length: u32, flags: u16, next: u16) {
        debug_assert!(
            index < SIZE && address >= self.dma && address + length as usize <= self.dma + 4096
        );
        let p = self.dma + index * 16;
        write64(p, address as u64);
        unsafe {
            write32(p + 8, length);
        }
        write16(p + 12, flags);
        write16(p + 14, next);
    }
    fn fail(&mut self, error: DeviceError) -> DeviceError {
        self.failed = true;
        unsafe {
            write32(self.base + 0x70, 0x80);
        }
        error
    }
    fn submit(&mut self, max_written: u32) -> Result<u32, DeviceError> {
        #[cfg(feature = "el0-selftest")]
        crate::task_tests::device_io();
        if self.failed {
            return Err(DeviceError::Failed);
        }
        write16(self.dma + AVAIL + 4 + (self.index as usize % SIZE) * 2, 0);
        barrier();
        let next = self.index.wrapping_add(1);
        write16(self.dma + AVAIL + 2, next);
        barrier();
        unsafe {
            write32(self.base + 0x50, 0);
        }
        let deadline = timer::ticks().saturating_add(timer::frequency().saturating_mul(2));
        loop {
            barrier();
            let used = read16(self.dma + USED + 2);
            if used != self.index {
                if used != next {
                    return Err(self.fail(DeviceError::Failed));
                }
                let item = self.dma + USED + 4 + (self.index as usize % SIZE) * 8;
                let (id, length) = unsafe { (read32(item), read32(item + 4)) };
                if id != 0 || length > max_written {
                    return Err(self.fail(DeviceError::Failed));
                }
                self.index = next;
                return Ok(length);
            }
            if timer::ticks() >= deadline {
                return Err(self.fail(DeviceError::Timeout));
            }
            core::hint::spin_loop();
        }
    }
}
pub struct Entropy<const MMIO: usize, const DMA: usize> {
    queue: Queue,
}
impl<const MMIO: usize, const DMA: usize> Entropy<MMIO, DMA> {
    /// # Safety
    /// Once per physical device; exclusive platform MMIO and NC DMA page.
    pub unsafe fn init() -> Result<Self, DeviceError> {
        Ok(Self {
            queue: unsafe { Queue::init(MMIO, DMA, 4, 0)? },
        })
    }
}
impl<const MMIO: usize, const DMA: usize> EntropySource for Entropy<MMIO, DMA> {
    fn fill(&mut self, output: &mut [u8]) -> Result<(), DeviceError> {
        for chunk in output.chunks_mut(1024) {
            self.queue
                .descriptor(0, DMA + DATA, chunk.len() as u32, 2, 0);
            let length = self.queue.submit(chunk.len() as u32)? as usize;
            // Partial entropy is never silently accepted; the whole request fails closed.
            if length != chunk.len() {
                return Err(self.queue.fail(DeviceError::Failed));
            }
            for (i, b) in chunk.iter_mut().enumerate() {
                *b = read8(DMA + DATA + i);
                write8(DMA + DATA + i, 0);
            }
        }
        Ok(())
    }
}
pub struct Block<const MMIO: usize, const DMA: usize> {
    queue: Queue,
    sectors: u64,
}
impl<const MMIO: usize, const DMA: usize> Block<MMIO, DMA> {
    /// # Safety
    /// Once per physical device; exclusive platform MMIO and NC DMA page.
    pub unsafe fn init() -> Result<Self, DeviceError> {
        let queue = unsafe { Queue::init(MMIO, DMA, 2, 1 << 9)? };
        let sectors = unsafe {
            let generation = read32(queue.base + 0xfc);
            let count =
                read32(queue.base + 0x100) as u64 | ((read32(queue.base + 0x104) as u64) << 32);
            barrier();
            if generation != read32(queue.base + 0xfc) {
                return Err(DeviceError::Failed);
            }
            count
        };
        if sectors == 0 || sectors > u64::MAX / SECTOR_SIZE as u64 {
            return Err(DeviceError::Bounds);
        }
        Ok(Self { queue, sectors })
    }
    fn operation(
        &mut self,
        kind: u32,
        sector: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), DeviceError> {
        if self.queue.failed {
            return Err(DeviceError::Failed);
        }
        let bytes = match kind {
            0 if input.is_empty() => output.len(),
            1 if output.is_empty() => input.len(),
            4 if input.is_empty() && output.is_empty() && sector == 0 => 0,
            _ => return Err(DeviceError::Bounds),
        };
        if kind != 4 {
            validate_block_range(sector, bytes, self.sectors)?;
            if bytes == 0 || bytes > BLOCK_BYTES {
                return Err(DeviceError::Bounds);
            }
        }
        write64(DMA + HEADER, kind as u64);
        write64(DMA + HEADER + 8, sector);
        write8(DMA + STATUS, 255);
        self.queue
            .descriptor(0, DMA + HEADER, 16, 1, if kind == 4 { 2 } else { 1 });
        if kind != 4 {
            if kind == 1 {
                for (i, b) in input.iter().enumerate() {
                    write8(DMA + DATA + i, *b);
                }
            }
            self.queue.descriptor(
                1,
                DMA + DATA,
                bytes as u32,
                if kind == 0 { 3 } else { 1 },
                2,
            );
        }
        self.queue.descriptor(2, DMA + STATUS, 1, 2, 0);
        let expected = if kind == 0 { bytes as u32 + 1 } else { 1 };
        let length = self.queue.submit(expected)?;
        if length != expected || read8(DMA + STATUS) != 0 {
            return Err(self.queue.fail(DeviceError::Failed));
        }
        if kind == 0 {
            for (i, b) in output.iter_mut().enumerate() {
                *b = read8(DMA + DATA + i);
            }
        }
        for i in 0..bytes {
            write8(DMA + DATA + i, 0);
        }
        Ok(())
    }
}
impl<const MMIO: usize, const DMA: usize> BlockDevice for Block<MMIO, DMA> {
    fn sector_count(&self) -> u64 {
        self.sectors
    }
    fn read_sector(&mut self, sector: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.read_sectors(sector, out)
    }
    fn write_sector(&mut self, sector: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.write_sectors(sector, bytes)
    }
    fn read_sectors(&mut self, sector: u64, out: &mut [u8]) -> Result<(), DeviceError> {
        validate_block_range(sector, out.len(), self.sectors)?;
        for (i, chunk) in out.chunks_mut(BLOCK_BYTES).enumerate() {
            self.operation(
                0,
                sector + (i * (BLOCK_BYTES / SECTOR_SIZE)) as u64,
                &[],
                chunk,
            )?;
        }
        Ok(())
    }
    fn write_sectors(&mut self, sector: u64, bytes: &[u8]) -> Result<(), DeviceError> {
        validate_block_range(sector, bytes.len(), self.sectors)?;
        for (i, chunk) in bytes.chunks(BLOCK_BYTES).enumerate() {
            self.operation(
                1,
                sector + (i * (BLOCK_BYTES / SECTOR_SIZE)) as u64,
                chunk,
                &mut [],
            )?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.operation(4, 0, &[], &mut [])
    }
}
