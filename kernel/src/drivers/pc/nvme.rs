//! Polled NVMe PCIe reader for exclusive pre-runtime bring-up. One command
//! in flight, one namespace, no metadata, single-page PRPs. The BSP supplies
//! the PCI function and an exclusive, identity-mapped, coherent DMA arena.
use super::pci::Function;
use crate::arch::cpu::mmio::{barrier, read32, write32};
use gen_hal::Region;

const PAGE: usize = 4096;
const DEPTH: usize = 4;
const DATA: usize = 4 * PAGE;

struct Queue {
    id: usize,
    sq: usize,
    cq: usize,
    cursor: usize,
    phase: u32,
    cid: u16,
}

impl Queue {
    fn new(id: usize, sq: usize, cq: usize) -> Self {
        Self {
            id,
            sq,
            cq,
            cursor: 0,
            phase: 1,
            cid: 0,
        }
    }
}

struct Controller {
    pci: Function,
    base: usize,
    stride: usize,
    timeout: u64,
    dma: usize,
}

impl Controller {
    fn register(&self, offset: usize) -> u32 {
        unsafe { read32(self.base + offset) }
    }
    fn set(&self, offset: usize, value: u32) {
        unsafe { write32(self.base + offset, value) }
    }
    fn wait_ready(&self, ready: bool) -> Result<(), &'static str> {
        let until = crate::timer::microseconds().saturating_add(self.timeout);
        loop {
            let status = self.register(0x1c);
            if ready && status & 2 != 0 {
                return Err("NVMe fatal status");
            }
            if status & 1 == u32::from(ready) {
                return Ok(());
            }
            if crate::timer::microseconds() >= until {
                return Err("NVMe ready timeout");
            }
            core::hint::spin_loop();
        }
    }
    fn disable(&self) -> Result<(), &'static str> {
        self.set(0x14, self.register(0x14) & !1);
        let stopped = self.wait_ready(false);
        self.pci.command(0, 4);
        if self.pci.read(4) & 4 != 0 {
            return Err("NVMe DMA retirement");
        }
        stopped
    }
    fn doorbell(&self, register: usize, value: usize) {
        self.set(0x1000 + self.stride * register, value as u32);
    }
    fn submit(&self, queue: &mut Queue, mut command: [u32; 16]) -> Result<u32, &'static str> {
        queue.cid = queue.cid.wrapping_add(1);
        command[0] |= u32::from(queue.cid) << 16;
        let slot = queue.cursor;
        let next = (slot + 1) % DEPTH;
        for (index, word) in command.into_iter().enumerate() {
            unsafe { write32(queue.sq + slot * 64 + index * 4, word) }
        }
        barrier();
        self.doorbell(2 * queue.id, next);
        let until = crate::timer::microseconds().saturating_add(2_000_000);
        let completion = queue.cq + slot * 16;
        let status = loop {
            let word = unsafe { read32(completion + 12) };
            if word >> 16 & 1 == queue.phase {
                break word;
            }
            if self.register(0x1c) & 2 != 0 || crate::timer::microseconds() >= until {
                return Err("NVMe command timeout or controller fault");
            }
            core::hint::spin_loop();
        };
        barrier();
        let source = unsafe { read32(completion + 8) };
        if status as u16 != queue.cid
            || status >> 17 != 0
            || source >> 16 != queue.id as u32
            || source as u16 != next as u16
        {
            return Err("NVMe rejected or foreign completion");
        }
        let result = unsafe { read32(completion) };
        queue.cursor = next;
        if next == 0 {
            queue.phase ^= 1;
        }
        barrier();
        self.doorbell(2 * queue.id + 1, next);
        Ok(result)
    }
    fn command(opcode: u8, nsid: u32, buffer: usize, cdw10: u32, cdw11: u32) -> [u32; 16] {
        let mut words = [0; 16];
        words[0] = opcode.into();
        words[1] = nsid;
        words[6] = buffer as u32;
        words[7] = (buffer as u64 >> 32) as u32;
        words[10] = cdw10;
        words[11] = cdw11;
        words
    }
    fn start(&self, nsid: u32) -> Result<Reader<'_>, &'static str> {
        self.disable()?;
        // The BSP keeps all five pages reserved, even after uncertain retirement.
        unsafe {
            core::ptr::write_bytes(self.dma as *mut u8, 0, 5 * PAGE);
        }
        let mut admin = Queue::new(0, self.dma, self.dma + PAGE);
        let io = Queue::new(1, self.dma + 2 * PAGE, self.dma + 3 * PAGE);
        let data = self.dma + DATA;
        self.set(0x24, (DEPTH as u32 - 1) * 0x1_0001);
        for (offset, addr) in [(0x28, admin.sq), (0x30, admin.cq)] {
            self.set(offset, addr as u32);
            self.set(offset + 4, (addr as u64 >> 32) as u32);
        }
        self.set(0x0c, u32::MAX);
        barrier();
        self.pci.command(4, 0);
        self.set(0x14, 1 | (6 << 16) | (4 << 20));
        self.wait_ready(true)?;
        self.submit(&mut admin, Self::command(6, 0, data, 1, 0))?;
        if unsafe { read32(data) } as u16 != self.pci.vendor {
            return Err("NVMe identify controller");
        }
        self.submit(&mut admin, Self::command(6, nsid, data, 0, 0))?;
        let info = unsafe { core::slice::from_raw_parts(data as *const u8, PAGE) };
        let sectors = u64::from_le_bytes(info[..8].try_into().unwrap());
        let index = usize::from(info[26] & 15);
        let at = 128 + index * 4;
        if sectors == 0
            || info[26] & 0x70 != 0
            || index > usize::from(info[25])
            || info[29] & 7 != 0
            || info[at..at + 2] != [0, 0]
            || !(9..=12).contains(&info[at + 2])
        {
            return Err("NVMe namespace or LBA format unsupported");
        }
        let sector_bytes = 1 << info[at + 2];
        self.submit(&mut admin, Self::command(9, 0, 0, 7, 0))?; // request one pair of I/O queues
        let queue_size = ((DEPTH as u32 - 1) << 16) | 1;
        self.submit(&mut admin, Self::command(5, 0, io.cq, queue_size, 1))?;
        self.submit(&mut admin, Self::command(1, 0, io.sq, queue_size, 0x1_0001))?;
        Ok(Reader {
            controller: self,
            io,
            nsid,
            sectors,
            sector_bytes,
            failed: false,
        })
    }
}

pub struct Reader<'a> {
    controller: &'a Controller,
    io: Queue,
    nsid: u32,
    sectors: u64,
    sector_bytes: usize,
    failed: bool,
}
impl Reader<'_> {
    pub fn sectors(&self) -> u64 {
        self.sectors
    }
    pub fn read_sector(&mut self, lba: u64) -> Result<&[u8], &'static str> {
        if self.failed || lba >= self.sectors {
            return Err("NVMe read unavailable or out of range");
        }
        let data = self.controller.dma + DATA;
        let cmd = Controller::command(2, self.nsid, data, lba as u32, (lba >> 32) as u32);
        if let Err(reason) = self.controller.submit(&mut self.io, cmd) {
            self.failed = true;
            return Err(reason);
        }
        Ok(unsafe { core::slice::from_raw_parts(data as *const u8, self.sector_bytes) })
    }
}

/// # Safety
/// Caller owns the function and five coherent identity-mapped DMA pages.
/// They remain exclusive throughout boot, including after uncertain retirement.
pub unsafe fn inspect(
    function: Function,
    region: Region,
    nsid: u32,
    visit: impl FnOnce(&mut Reader<'_>) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    if function.class != 0x010802
        || nsid == 0
        || nsid == u32::MAX
        || region.start == 0
        || !region.start.is_multiple_of(PAGE)
        || region.size != 5 * PAGE
        || region.end().is_none()
    {
        return Err("NVMe BSP resources");
    }
    function.command(2 | (1 << 10), 4);
    let base = function.map(0, 0, 0x1000)?;
    let cap_low = unsafe { read32(base) };
    let cap_high = unsafe { read32(base + 4) };
    let stride = 4u32 << (cap_high & 15);
    if cap_high & (1 << 5) == 0
        || (cap_high >> 16) & 15 != 0
        || (cap_low & 65535) + 1 < DEPTH as u32
    {
        return Err("NVMe controller capability unsupported");
    }
    function.map(0, 0x1000, stride * 3 + 4)?;
    let controller = Controller {
        pci: function,
        base,
        stride: stride as usize,
        dma: region.start,
        timeout: (u64::from(cap_low >> 24).max(1) * 500_000).min(5_000_000),
    };
    let outcome = controller
        .start(nsid)
        .and_then(|mut reader| visit(&mut reader));
    controller.disable()?;
    barrier();
    unsafe {
        core::ptr::write_bytes(region.start as *mut u8, 0, region.size);
    }
    outcome
}
