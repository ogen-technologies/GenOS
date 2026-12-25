//! Modern VirtIO-GPU MMIO transport. Exclusive, bounded DMA queues; no host or
//! application pointer is accepted. Synchronous waits are restricted to setup.
use crate::arch::aarch64::{
    mmio::{barrier, read32, write32},
    timer,
};
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use gen_graphics::GraphicsError as Error;
use gen_graphics::virtio::{Request, validate_batch};
static IRQ_BASE: AtomicUsize = AtomicUsize::new(0);
static IRQ_NUMBER: AtomicU32 = AtomicU32::new(u32::MAX);
pub fn interrupt(irq: u32) -> bool {
    if irq != IRQ_NUMBER.load(Ordering::Acquire) {
        return false;
    }
    let base = IRQ_BASE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    unsafe {
        let pending = read32(base + 0x60);
        write32(base + 0x64, pending);
    }
    true
}

const DESCRIPTORS: usize = 64;
const SLOTS: usize = DESCRIPTORS / 2;
const AVAIL: usize = 0x1000;
const USED: usize = 0x2000;
const BUFFERS: usize = 0x10000;
const SLOT_BYTES: usize = 0x40000;
const RESPONSE: usize = 0x3f000;
const RESPONSE_BYTES: usize = 4096;
pub const CONTEXT: u32 = 1;

fn read16(address: usize) -> u16 {
    unsafe { core::ptr::read_volatile(address as *const u16) }
}
fn write16(address: usize, value: u16) {
    unsafe { core::ptr::write_volatile(address as *mut u16, value) }
}
fn write64(address: usize, value: u64) {
    unsafe { core::ptr::write_volatile(address as *mut u64, value) }
}

#[derive(Clone, Copy, Default)]
struct Slot {
    active: bool,
    done: bool,
    written: u32,
    fence: u64,
    fenced: bool,
    request_kind: u32,
}
#[derive(Clone, Copy)]
pub struct Ticket(pub usize);
/// Board-owned addresses and IRQ routing; every range must be mapped before init.
#[derive(Clone, Copy)]
pub struct Configuration {
    pub mmio: usize,
    pub slots: usize,
    pub stride: usize,
    pub irq_base: u32,
    pub dma: usize,
}
pub struct Transport {
    base: usize,
    dma: usize,
    avail: u16,
    used: u16,
    slots: [Slot; SLOTS],
    failed: bool,
    pub irq: u32,
    pub max_texture_size: u32,
    pub copied_us: u64,
    fence_sequence: u64,
}
impl Transport {
    pub fn free_count(&self) -> usize {
        self.slots.iter().filter(|s| !s.active).count()
    }
    /// # Safety
    /// The board must map the complete configured MMIO discovery window.
    pub unsafe fn present(config: Configuration) -> bool {
        (0..config.slots).any(|slot| {
            let base = config.mmio + slot * config.stride;
            unsafe {
                read32(base) == 0x7472_6976 && read32(base + 4) == 2 && read32(base + 8) == 16
            }
        })
    }
    /// # Safety
    /// The board maps the private DMA reservation, at least 9 MiB, NC and NX.
    /// Called once; the returned object owns all transport registers and buffers.
    pub unsafe fn init(config: Configuration) -> Result<Self, Error> {
        unsafe { Self::init_features(config, true) }
    }
    /// # Safety
    /// Same exclusive mappings as init, after a verified reset of any old owner.
    pub unsafe fn init_2d(config: Configuration) -> Result<Self, Error> {
        unsafe { Self::init_features(config, false) }
    }
    unsafe fn init_features(config: Configuration, virgl: bool) -> Result<Self, Error> {
        if config.slots == 0
            || config.slots > 32
            || config.stride < 0x200
            || !config.dma.is_multiple_of(4096)
        {
            return Err(Error::Invalid);
        }
        let dma = config.dma;
        let slot = (0..config.slots)
            .find(|slot| {
                let base = config.mmio + slot * config.stride;
                unsafe {
                    read32(base) == 0x7472_6976 && read32(base + 4) == 2 && read32(base + 8) == 16
                }
            })
            .ok_or(Error::Unsupported)?;
        let base = config.mmio + slot * config.stride;
        unsafe {
            write32(base + 0x70, 0);
            barrier();
            if read32(base + 0x70) != 0 {
                return Err(Error::DeviceLost);
            }
            write32(base + 0x70, 3);
            write32(base + 0x14, 0);
            if virgl && read32(base + 0x10) & 1 == 0 {
                return Err(Error::Unsupported);
            }
            write32(base + 0x14, 1);
            if read32(base + 0x10) & 1 == 0 {
                return Err(Error::Unsupported);
            }
            write32(base + 0x24, 0);
            write32(base + 0x20, u32::from(virgl));
            write32(base + 0x24, 1);
            write32(base + 0x20, 1); // VERSION_1
            write32(base + 0x70, 11);
            if read32(base + 0x70) & 8 == 0 {
                return Err(Error::Unsupported);
            }
            write32(base + 0x30, 0);
            if read32(base + 0x34) < DESCRIPTORS as u32 {
                return Err(Error::Capacity);
            }
            core::ptr::write_bytes(dma as *mut u8, 0, BUFFERS + SLOTS * SLOT_BYTES);
            write16(dma + AVAIL, 1); // IRQ is enabled by the supervisor after timer init.
            write32(base + 0x38, DESCRIPTORS as u32);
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
            avail: 0,
            used: 0,
            slots: [Slot::default(); SLOTS],
            failed: false,
            irq: config.irq_base + slot as u32,
            max_texture_size: 0,
            copied_us: 0,
            fence_sequence: 0,
        })
    }
    pub fn enable_interrupts<C: gen_hal::InterruptController>(&mut self) -> Result<(), Error> {
        IRQ_BASE.store(self.base, Ordering::Release);
        IRQ_NUMBER.store(self.irq, Ordering::Release);
        C::enable_spi(self.irq, false).map_err(|_| Error::Unsupported)?;
        write16(self.dma + AVAIL, 0);
        barrier();
        Ok(())
    }
    pub fn stop(&mut self) -> Result<(), Error> {
        self.failed = true;
        // Stop the source before unregistering its level-triggered IRQ.
        // Otherwise preemption between the two writes could leave an asserted
        // interrupt with no handler to acknowledge it.
        let _guard = crate::scheduler::InterruptGuard::new();
        unsafe {
            write32(self.base + 0x70, 0);
            barrier();
            if read32(self.base + 0x70) != 0 {
                return Err(Error::DeviceLost);
            }
        }
        IRQ_NUMBER.store(u32::MAX, Ordering::Release);
        IRQ_BASE.store(0, Ordering::Release);
        Ok(())
    }
    pub fn acknowledge(&self) {
        unsafe {
            let status = read32(self.base + 0x60);
            if status != 0 {
                write32(self.base + 0x64, status);
            }
        }
    }
    pub fn poll(&mut self) -> Result<(), Error> {
        if self.failed {
            return Err(Error::DeviceLost);
        }
        barrier();
        let used = read16(self.dma + USED + 2);
        if used.wrapping_sub(self.used) as usize > SLOTS {
            return self.fail();
        }
        while self.used != used {
            let at = self.dma + USED + 4 + (self.used as usize % DESCRIPTORS) * 8;
            let (id, length) = unsafe { (read32(at) as usize, read32(at + 4)) };
            if id >= DESCRIPTORS || id % 2 != 0 || !(24..=RESPONSE_BYTES as u32).contains(&length) {
                return self.fail();
            }
            let slot = id / 2;
            let state = self.slots[slot];
            if !state.active || state.done {
                return self.fail();
            }
            let response = self.response(slot);
            let (kind, flags, fence) = unsafe {
                (
                    read32(response),
                    read32(response + 4),
                    core::ptr::read_volatile((response + 8) as *const u64),
                )
            };
            if gen_graphics::virtio::verify(
                state.request_kind,
                gen_graphics::virtio::Response {
                    kind,
                    flags,
                    bytes: length,
                    fence,
                },
                if state.fenced {
                    Some(state.fence)
                } else {
                    None
                },
                RESPONSE_BYTES,
            )
            .is_err()
            {
                return self.fail();
            }
            self.slots[slot].done = true;
            self.slots[slot].written = length;
            self.used = self.used.wrapping_add(1);
        }
        // After IRQ registration only the IRQ handler acknowledges MMIO.
        // Reading DMA completions needs no host MMIO roundtrip.
        if IRQ_BASE.load(Ordering::Acquire) != self.base {
            self.acknowledge();
        }
        Ok(())
    }
    fn fail<T>(&mut self) -> Result<T, Error> {
        self.failed = true;
        unsafe {
            write32(self.base + 0x70, 0x80);
        }
        Err(Error::DeviceLost)
    }
    fn response(&self, slot: usize) -> usize {
        self.dma + BUFFERS + slot * SLOT_BYTES + RESPONSE
    }
    pub fn submit(
        &mut self,
        kind: u32,
        context: u32,
        fenced: bool,
        payload: &[u32],
        tail: &[u32],
    ) -> Result<Ticket, Error> {
        let mut tickets = [None];
        self.submit_batch(
            &[Request {
                kind,
                context,
                fenced,
                payload,
                tail,
            }],
            &mut tickets,
        )?;
        Ok(tickets[0].expect("published request"))
    }
    /// Prepare a complete transaction, then publish one index and notify once.
    /// The IRQ handler only acknowledges the device: it cannot observe or mutate
    /// this exclusive producer's slots. No wait or allocation belongs here.
    pub fn submit_batch(
        &mut self,
        requests: &[Request<'_>],
        tickets: &mut [Option<Ticket>],
    ) -> Result<(), Error> {
        if tickets.len() != requests.len() {
            return Err(Error::Capacity);
        }
        self.poll()?;
        let last_fence =
            validate_batch(requests, self.free_count(), self.fence_sequence, RESPONSE)?;
        for (request, ticket) in requests.iter().zip(tickets) {
            *ticket = Some(self.stage(request));
        }
        debug_assert_eq!(self.fence_sequence, last_fence);
        // VirtIO split ring §2.7.13: all descriptors and ring entries precede
        // idx; idx precedes notification. Keeping idx private until this point
        // prevents even a polling device from seeing a partial transaction.
        barrier();
        write16(self.dma + AVAIL + 2, self.avail);
        barrier();
        unsafe {
            write32(self.base + 0x50, 0);
        }
        Ok(())
    }
    /// Infallible after batch validation, with exclusive descriptor ownership.
    fn stage(&mut self, request: &Request<'_>) -> Ticket {
        let Request {
            kind,
            context,
            fenced,
            payload,
            tail,
        } = *request;
        let size = request.bytes().expect("validated request size");
        let slot = self
            .slots
            .iter()
            .position(|s| !s.active)
            .expect("reserved batch capacity");
        let fence = if fenced {
            self.fence_sequence += 1;
            Some(self.fence_sequence)
        } else {
            None
        };
        let buffer = self.dma + BUFFERS + slot * SLOT_BYTES;
        let copy_started = timer::microseconds();
        unsafe {
            write32(buffer, kind);
            write32(buffer + 4, u32::from(fence.is_some()));
            write64(buffer + 8, fence.unwrap_or(0));
            write32(buffer + 16, context);
            write32(buffer + 20, 0);
            core::ptr::copy_nonoverlapping(
                payload.as_ptr(),
                (buffer + 24) as *mut u32,
                payload.len(),
            );
            core::ptr::copy_nonoverlapping(
                tail.as_ptr(),
                (buffer + 24 + payload.len() * 4) as *mut u32,
                tail.len(),
            );
            core::ptr::write_bytes(self.response(slot) as *mut u8, 0, RESPONSE_BYTES);
            let descriptor = self.dma + slot * 32;
            write64(descriptor, buffer as u64);
            write32(descriptor + 8, size as u32);
            write16(descriptor + 12, 1);
            write16(descriptor + 14, (slot * 2 + 1) as u16);
            write64(descriptor + 16, self.response(slot) as u64);
            write32(descriptor + 24, RESPONSE_BYTES as u32);
            write16(descriptor + 28, 2);
            write16(descriptor + 30, 0);
        }
        self.copied_us = self
            .copied_us
            .saturating_add(timer::microseconds() - copy_started);
        self.slots[slot] = Slot {
            active: true,
            done: false,
            written: 0,
            fence: fence.unwrap_or(0),
            fenced: fence.is_some(),
            request_kind: kind,
        };
        write16(
            self.dma + AVAIL + 4 + (self.avail as usize % DESCRIPTORS) * 2,
            (slot * 2) as u16,
        );
        self.avail = self.avail.wrapping_add(1);
        Ticket(slot)
    }
    pub fn done(&self, ticket: Ticket) -> bool {
        self.slots.get(ticket.0).is_some_and(|s| s.active && s.done)
    }
    pub fn word(&self, ticket: Ticket, index: usize) -> Result<u32, Error> {
        let state = self.slots.get(ticket.0).ok_or(Error::Invalid)?;
        if !state.active || !state.done || index >= state.written as usize / 4 {
            return Err(Error::Invalid);
        }
        Ok(unsafe { read32(self.response(ticket.0) + index * 4) })
    }
    pub fn release(&mut self, ticket: Ticket) -> Result<(), Error> {
        if !self.done(ticket) {
            return Err(Error::Busy);
        }
        self.slots[ticket.0] = Slot::default();
        Ok(())
    }
    pub fn wait(&mut self, ticket: Ticket) -> Result<(), Error> {
        let deadline = timer::ticks().saturating_add(timer::frequency() * 2);
        while !self.done(ticket) {
            self.poll()?;
            if timer::ticks() >= deadline {
                self.failed = true;
                return Err(Error::Timeout);
            }
            core::hint::spin_loop();
        }
        Ok(())
    }
    pub fn control(&mut self, kind: u32, context: u32, payload: &[u32]) -> Result<(), Error> {
        let ticket = self.submit(kind, context, false, payload, &[])?;
        self.wait(ticket)?;
        self.release(ticket)
    }
    pub fn execute(&mut self, words: &[u32]) -> Result<(), Error> {
        let ticket = self.submit(0x207, CONTEXT, true, &[(words.len() * 4) as u32, 0], words)?;
        self.wait(ticket)?;
        self.release(ticket)
    }
    pub fn context(&mut self) -> Result<(), Error> {
        use core::fmt::Write;
        let count = unsafe { read32(self.base + 0x10c) };
        let mut selected = None;
        for index in 0..count.min(8) {
            let cap = self.submit(0x108, 0, false, &[index, 0], &[])?;
            self.wait(cap)?;
            let id = self.word(cap, 6)?;
            let version = self.word(cap, 7)?;
            let size = self.word(cap, 8)?;
            self.release(cap)?;
            let _ = writeln!(
                crate::console::Console,
                "GPU_CAPSET: {id} version={version} bytes={size}"
            );
            if id == 2 && version >= 1 && (488..=4000).contains(&size) {
                selected = Some(version.min(2));
                break;
            }
        }
        let version = selected.ok_or(Error::Unsupported)?;
        let cap = self.submit(0x109, 0, false, &[2, version], &[])?;
        self.wait(cap)?;
        // Stable virgl_caps_v2 wire offsets, in u32 words, excluding the header.
        // Require the actual formats, instancing and native texture dimensions.
        let _ = writeln!(
            crate::console::Console,
            "GPU_CAPS sampler={:x}/{:x}/{:x} render={:x} vertex={:x} bools={:x} glsl={} targets={} attribs={} stride={} max2d={}",
            self.word(cap, 7)?,
            self.word(cap, 8)?,
            self.word(cap, 9)?,
            self.word(cap, 23)?,
            self.word(cap, 55)?,
            self.word(cap, 71)?,
            self.word(cap, 72)?,
            self.word(cap, 76)?,
            self.word(cap, 95)?,
            self.word(cap, 113)?,
            self.word(cap, 127)?
        );
        for format in [1usize, 2, 64, 67] {
            if self.word(cap, 6 + 1 + format / 32)? & (1 << (format % 32)) == 0 {
                return Err(Error::Unsupported);
            }
        }
        // Float/integer attributes, RGBA8 normalization and divisors use core
        // GL 3.3 formats. The
        // legacy divisor bit is unused by virglrenderer; vertexbuffer mask
        // advertises only optional packed formats, not baseline float inputs.
        if self.word(cap, 6 + 17)? & (1 << 1) == 0
            || self.word(cap, 6 + 65)? & (1 << 8) == 0
            || self.word(cap, 6 + 66)? < 330
            || self.word(cap, 6 + 70)? < 1
            || self.word(cap, 6 + 89)? < 8
            || self.word(cap, 6 + 107)? < gen_graphics::instance::BYTES as u32
        {
            return Err(Error::Unsupported);
        }
        let mut renderer = [0u8; 64];
        for (i, chunk) in renderer.chunks_exact_mut(4).enumerate() {
            chunk.copy_from_slice(&self.word(cap, 6 + 174 + i)?.to_le_bytes());
        }
        let end = renderer
            .iter()
            .position(|b| *b == 0)
            .unwrap_or(renderer.len());
        let _ = writeln!(
            crate::console::Console,
            "GPU_RENDERER: {}",
            core::str::from_utf8(&renderer[..end]).unwrap_or("unknown")
        );
        self.max_texture_size = self.word(cap, 6 + 121)?.min(8192);
        if self.max_texture_size < 2048 {
            return Err(Error::Unsupported);
        }
        self.release(cap)?;
        let mut name = [0; 18];
        name[0] = 6;
        name[2] = u32::from_le_bytes(*b"gen-");
        name[3] = u32::from_le_bytes(*b"ui\0\0");
        self.control(0x200, CONTEXT, &name)
    }
    pub fn resource(
        &mut self,
        id: u32,
        target: u32,
        format: u32,
        bind: u32,
        width: u32,
        height: u32,
    ) -> Result<(), Error> {
        self.control(
            0x204,
            0,
            &[
                id,
                target,
                format,
                bind,
                width,
                height,
                1,
                1,
                0,
                0,
                u32::from(target == 2),
                0,
            ],
        )?;
        self.control(0x202, CONTEXT, &[id, 0])
    }
    #[cfg(feature = "graphics-selftest")]
    pub fn scanout(&mut self, id: u32, width: u32, height: u32) -> Result<(), Error> {
        self.control(0x103, 0, &[0, 0, width, height, 0, id])?;
        self.control(0x104, 0, &[0, 0, width, height, id, 0])
    }
}
