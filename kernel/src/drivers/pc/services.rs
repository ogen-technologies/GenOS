//! Reference PCI VirtIO owners. Each instance retains its DMA reservation and
//! deadline; no UI/IRQ borrows a mutable storage, entropy or network owner.
#[cfg(any(not(feature = "pc-external-selftest"), not(feature = "pc-e1000e")))]
use super::virtio;
#[cfg(any(not(feature = "pc-external-selftest"), not(feature = "pc-e1000e")))]
use super::virtio::SIZE;
use super::virtio::{Device, Queue};
#[cfg(any(not(feature = "pc-external-selftest"), not(feature = "pc-e1000e")))]
use crate::arch::cpu::mmio::*;
use gen_hal::services::DeviceError;
#[cfg(not(feature = "pc-rdseed"))]
use gen_hal::services::EntropySource;
#[cfg(not(feature = "pc-e1000e"))]
use gen_hal::services::NetworkDevice;
#[cfg(not(feature = "pc-e1000e"))]
static NETWORK_INTERRUPTS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
#[cfg(not(feature = "pc-external-selftest"))]
use gen_hal::{
    InputDevice, InputEvent, InputSample, KeyCode,
    services::{BlockDevice, SECTOR_SIZE},
};
#[cfg(any(not(feature = "pc-external-selftest"), not(feature = "pc-e1000e")))]
fn failure(_: &'static str) -> DeviceError {
    DeviceError::Failed
}
#[cfg(not(feature = "pc-rdseed"))]
fn initialization_failure(reason: &'static str) -> DeviceError {
    use core::fmt::Write;
    let _ = writeln!(crate::console::Console, "PCI INIT REFUSED: {reason}");
    DeviceError::Failed
}
#[cfg(not(feature = "pc-external-selftest"))]
pub struct Block<const DMA: usize, const IRQ: u8> {
    _device: Device,
    queue: Queue,
    sectors: u64,
    flush: bool,
}
#[cfg(not(feature = "pc-external-selftest"))]
impl<const DMA: usize, const IRQ: u8> Block<DMA, IRQ> {
    pub fn init() -> Result<Self, DeviceError> {
        let device = Device::find(2, 0, DMA, IRQ).map_err(failure)?;
        let features = device.start(1 << 9).map_err(failure)?;
        let queue = device.queue(0).map_err(failure)?;
        let sectors = unsafe { (device.config as *const u64).read_volatile() };
        if sectors == 0 {
            return Err(DeviceError::Bounds);
        }
        device.ready();
        Ok(Self {
            _device: device,
            queue,
            sectors,
            flush: features & (1 << 9) != 0,
        })
    }
    fn operation(
        &mut self,
        kind: u32,
        sector: u64,
        bytes: Option<&mut [u8]>,
    ) -> Result<(), DeviceError> {
        if self._device.failed() {
            return Err(DeviceError::Failed);
        }
        let base = self.queue.buffer(0);
        unsafe {
            write32(base, kind);
            write32(base + 4, 0);
            ((base + 8) as *mut u64).write_volatile(sector);
            write8(base + 16, 255);
        }
        self.queue
            .descriptor(0, base, 16, 1, if bytes.is_some() { 1 } else { 2 });
        if let Some(ref bytes) = bytes {
            if kind == 1 {
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        bytes.as_ptr(),
                        (base + 512) as *mut u8,
                        bytes.len(),
                    );
                }
            }
            self.queue.descriptor(
                1,
                base + 512,
                bytes.len(),
                1 | if kind == 0 { 2 } else { 0 },
                2,
            );
        }
        self.queue.descriptor(2, base + 16, 1, 2, 0);
        self.queue.submit(0);
        let completion = self.queue.wait();
        let expected = 1 + if kind == 0 {
            bytes.as_ref().map_or(0, |b| b.len())
        } else {
            0
        };
        let status = unsafe { read8(base + 16) };
        if !matches!(completion, Ok((0, n)) if n == expected) || status != 0 {
            use core::fmt::Write;
            let _ = writeln!(
                crate::console::Console,
                "PCI_BLOCK_FAILURE kind={kind} sector={sector} completion={completion:?} expected={expected} status={status}"
            );
            self._device.fail();
            return Err(DeviceError::Failed);
        }
        if kind == 0
            && let Some(bytes) = bytes
        {
            unsafe {
                core::ptr::copy_nonoverlapping(
                    (base + 512) as *const u8,
                    bytes.as_mut_ptr(),
                    bytes.len(),
                );
            }
        }
        unsafe {
            core::ptr::write_bytes((base + 512) as *mut u8, 0, 8192);
        }
        Ok(())
    }
}
#[cfg(not(feature = "pc-external-selftest"))]
impl<const DMA: usize, const IRQ: u8> BlockDevice for Block<DMA, IRQ> {
    fn sector_count(&self) -> u64 {
        self.sectors
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        if n >= self.sectors {
            return Err(DeviceError::Bounds);
        }
        self.operation(0, n, Some(out))
    }
    fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        if n >= self.sectors {
            return Err(DeviceError::Bounds);
        }
        let mut staging = zeroize::Zeroizing::new(*bytes);
        self.operation(1, n, Some(staging.as_mut_slice()))
    }
    fn read_sectors(&mut self, sector: u64, output: &mut [u8]) -> Result<(), DeviceError> {
        gen_hal::services::validate_block_range(sector, output.len(), self.sectors)?;
        for (i, chunk) in output.chunks_mut(8192).enumerate() {
            self.operation(0, sector + (i * 8192 / 512) as u64, Some(chunk))?;
        }
        Ok(())
    }
    fn write_sectors(&mut self, sector: u64, input: &[u8]) -> Result<(), DeviceError> {
        gen_hal::services::validate_block_range(sector, input.len(), self.sectors)?;
        let mut staging = zeroize::Zeroizing::new([0u8; 8192]);
        for (i, chunk) in input.chunks(8192).enumerate() {
            staging[..chunk.len()].copy_from_slice(chunk);
            self.operation(
                1,
                sector + (i * 8192 / 512) as u64,
                Some(&mut staging[..chunk.len()]),
            )?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        if !self.flush {
            return Err(DeviceError::Unavailable);
        }
        self.operation(4, 0, None)
    }
}
#[cfg(not(feature = "pc-rdseed"))]
pub struct Entropy<const DMA: usize, const IRQ: u8> {
    _device: Device,
    queue: Queue,
}
#[cfg(not(feature = "pc-rdseed"))]
impl<const DMA: usize, const IRQ: u8> Entropy<DMA, IRQ> {
    pub fn init() -> Result<Self, DeviceError> {
        let device = Device::find(4, 0, DMA, IRQ).map_err(initialization_failure)?;
        device.start(0).map_err(initialization_failure)?;
        let queue = device.queue(0).map_err(initialization_failure)?;
        device.ready();
        Ok(Self {
            _device: device,
            queue,
        })
    }
}
#[cfg(not(feature = "pc-rdseed"))]
impl<const DMA: usize, const IRQ: u8> EntropySource for Entropy<DMA, IRQ> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), DeviceError> {
        if self._device.failed() {
            out.fill(0);
            return Err(DeviceError::Failed);
        }
        for chunk in out.chunks_mut(256) {
            let a = self.queue.buffer(0);
            self.queue.descriptor(0, a, chunk.len(), 2, 0);
            self.queue.submit(0);
            let (id, n) = match self.queue.wait() {
                Ok(done) => done,
                Err(_) => {
                    self._device.fail();
                    out.fill(0);
                    return Err(DeviceError::Failed);
                }
            };
            if id != 0 || n != chunk.len() {
                self._device.fail();
                out.fill(0);
                return Err(DeviceError::Failed);
            }
            unsafe {
                core::ptr::copy_nonoverlapping(a as *const u8, chunk.as_mut_ptr(), n);
                core::ptr::write_bytes(a as *mut u8, 0, n);
            }
        }
        Ok(())
    }
}
#[cfg(not(feature = "pc-e1000e"))]
pub struct Net<const DMA: usize, const IRQ: u8> {
    device: Device,
    rx: Queue,
    tx: Queue,
    mac: [u8; 6],
    busy: [bool; SIZE],
    next: usize,
}
#[cfg(not(feature = "pc-e1000e"))]
impl<const DMA: usize, const IRQ: u8> Net<DMA, IRQ> {
    pub fn init() -> Result<Self, DeviceError> {
        let device = Device::find(1, 0, DMA, IRQ).map_err(failure)?;
        if device.start(1 << 5).map_err(failure)? & (1 << 5) == 0 {
            return Err(DeviceError::Unavailable);
        }
        let mut rx = device.queue(0).map_err(failure)?;
        let tx = device.queue(1).map_err(failure)?;
        let mac = core::array::from_fn(|i| unsafe { read8(device.config + i) });
        for i in 0..rx.capacity() {
            rx.descriptor(i, rx.buffer(i), 2048, 2, 0);
            rx.submit(i as u16);
        }
        device.ready();
        Ok(Self {
            device,
            rx,
            tx,
            mac,
            busy: [false; SIZE],
            next: 0,
        })
    }
    fn reclaim(&mut self) -> Result<(), DeviceError> {
        for _ in 0..SIZE {
            let Some((i, _)) = self.tx.take().map_err(failure)? else {
                break;
            };
            if !self.busy[i] {
                return Err(DeviceError::Failed);
            }
            self.busy[i] = false;
        }
        Ok(())
    }
}
#[cfg(not(feature = "pc-e1000e"))]
impl<const DMA: usize, const IRQ: u8> NetworkDevice for Net<DMA, IRQ> {
    fn address(&self) -> [u8; 6] {
        self.mac
    }
    fn can_transmit(&mut self) -> Result<bool, DeviceError> {
        self.reclaim()?;
        Ok(self.busy[..self.tx.capacity()].iter().any(|b| !*b))
    }
    fn receive(&mut self, out: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        let Some((i, n)) = self.rx.take().map_err(failure)? else {
            return Ok(None);
        };
        if !(12..=2048).contains(&n) || n - 12 > out.len() {
            return Err(DeviceError::Bounds);
        }
        let a = self.rx.buffer(i);
        unsafe {
            core::ptr::copy_nonoverlapping((a + 12) as *const u8, out.as_mut_ptr(), n - 12);
            core::ptr::write_bytes(a as *mut u8, 0, n);
        }
        self.rx.submit(i as u16);
        Ok(Some(n - 12))
    }
    fn transmit(&mut self, packet: &[u8]) -> Result<(), DeviceError> {
        if packet.len() > 1536 {
            return Err(DeviceError::Bounds);
        }
        self.reclaim()?;
        let i = (0..self.tx.capacity())
            .map(|n| (self.next + n) % self.tx.capacity())
            .find(|&i| !self.busy[i])
            .ok_or(DeviceError::Unavailable)?;
        let a = self.tx.buffer(i);
        unsafe {
            core::ptr::write_bytes(a as *mut u8, 0, 12);
            core::ptr::copy_nonoverlapping(packet.as_ptr(), (a + 12) as *mut u8, packet.len());
        }
        self.tx.descriptor(i, a, packet.len() + 12, 0, 0);
        self.busy[i] = true;
        self.next = (i + 1) % self.tx.capacity();
        self.tx.submit(i as u16);
        Ok(())
    }
    fn enable_interrupts<C: gen_hal::InterruptController>(&mut self) -> Result<(), DeviceError> {
        C::enable_spi(u32::from(self.device.vector), true).map_err(|_| DeviceError::Unavailable)
    }
    fn interrupt(irq: u32) -> bool {
        let acknowledged = irq == u32::from(IRQ) && virtio::interrupt(irq);
        if acknowledged {
            NETWORK_INTERRUPTS.fetch_add(1, core::sync::atomic::Ordering::Release);
        }
        #[cfg(feature = "pc-network-selftest")]
        if acknowledged {
            super::network_probe::acknowledged();
        }
        acknowledged
    }
    fn interrupt_count() -> Option<u64> {
        Some(NETWORK_INTERRUPTS.load(core::sync::atomic::Ordering::Acquire))
    }
}
#[cfg(not(feature = "pc-external-selftest"))]
struct Input {
    device: Device,
    queue: Queue,
    pointer: Option<gen_hal::input::AbsolutePointer>,
    keyboard: bool,
    modifiers: u8,
    power: gen_hal::input::PowerButton,
}
#[cfg(not(feature = "pc-external-selftest"))]
pub struct Inputs<const DMA: usize, const IRQ: u8> {
    devices: [Option<Input>; 2],
    next: usize,
}
#[cfg(not(feature = "pc-external-selftest"))]
impl<const DMA: usize, const IRQ: u8> Inputs<DMA, IRQ> {
    fn device(n: usize) -> Result<Input, &'static str> {
        let device = Device::find(18, n, DMA, IRQ)?;
        device.start(0)?;
        let config = device.config;
        let axis = |axis: u8| -> Option<(i32, i32)> {
            unsafe {
                write8(config, 0x12);
                write8(config + 1, axis);
                if read8(config + 2) < 20 {
                    return None;
                }
                let min = read32(config + 8) as i32;
                let max = read32(config + 12) as i32;
                (min < max).then_some((min, max))
            }
        };
        let boot = crate::platform::Active::boot();
        let pointer = axis(0).zip(axis(1)).and_then(|(x, y)| {
            gen_hal::input::AbsolutePointer::new(
                x,
                y,
                (boot.framebuffer.width, boot.framebuffer.height),
            )
        });
        let keyboard = unsafe {
            write8(config, 0x11); // VIRTIO_INPUT_CFG_EV_BITS
            write8(config + 1, 1); // EV_KEY
            read8(config + 2) >= 4 && read8(config + 8 + 30 / 8) & (1 << (30 % 8)) != 0
        };
        if pointer.is_none() && !keyboard {
            return Err("VirtIO input has no admitted pointer/keyboard reports");
        }
        let mut queue = device.queue(0)?;
        for i in 0..queue.capacity() {
            queue.descriptor(i, queue.buffer(i), 8, 2, 0);
            queue.submit(i as u16);
        }
        device.ready();
        Ok(Input {
            device,
            queue,
            pointer,
            keyboard,
            modifiers: 0,
            power: gen_hal::input::PowerButton::default(),
        })
    }
}
#[cfg(not(feature = "pc-external-selftest"))]
static INPUT_CAPABILITIES: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
#[cfg(not(feature = "pc-external-selftest"))]
pub fn input_capabilities() -> u8 {
    INPUT_CAPABILITIES.load(core::sync::atomic::Ordering::Acquire)
}
#[cfg(not(feature = "pc-external-selftest"))]
impl<const DMA: usize, const IRQ: u8> InputDevice for Inputs<DMA, IRQ> {
    unsafe fn init() -> Result<Self, &'static str> {
        let a = Self::device(0)?;
        let b = Self::device(1).ok();
        let caps = if a.keyboard || b.as_ref().is_some_and(|d| d.keyboard) {
            gen_app_contract::INPUT_KEYBOARD
        } else {
            0
        } | if a.pointer.is_some() || b.as_ref().is_some_and(|d| d.pointer.is_some()) {
            gen_app_contract::INPUT_POINTER
        } else {
            0
        };
        INPUT_CAPABILITIES.store(caps, core::sync::atomic::Ordering::Release);
        Ok(Self {
            devices: [Some(a), b],
            next: 0,
        })
    }
    fn enable_interrupts<C: gen_hal::InterruptController>(&mut self) -> Result<(), &'static str> {
        for d in self.devices.iter().flatten() {
            C::enable_spi(u32::from(d.device.vector), true)?;
        }
        Ok(())
    }
    fn interrupt(irq: u32) -> bool {
        (u32::from(IRQ) + 3..=u32::from(IRQ) + 4).contains(&irq) && virtio::interrupt(irq)
    }
    fn poll(&mut self) -> Option<InputEvent> {
        self.poll_sample().map(|s| s.event)
    }
    fn poll_sample(&mut self) -> Option<InputSample> {
        for _ in 0..2 {
            let i = self.next;
            self.next = (i + 1) % 2;
            let Some(d) = self.devices[i].as_mut() else {
                continue;
            };
            if let Some(button) = d.power.poll(crate::timer::milliseconds()) {
                return Some(InputSample::observed(
                    InputEvent::SystemButton(button),
                    crate::timer::microseconds(),
                ));
            }
            if d.device.failed() {
                continue;
            }
            for _ in 0..SIZE {
                let (slot, n) = match d.queue.take() {
                    Ok(Some(done)) => done,
                    Ok(None) => break,
                    Err(_) => {
                        d.device.fail();
                        d.power.cancel();
                        return Some(InputSample::observed(
                            InputEvent::Touch {
                                phase: gen_hal::TouchPhase::Cancel,
                                x: 0,
                                y: 0,
                            },
                            crate::timer::microseconds(),
                        ));
                    }
                };
                let a = d.queue.buffer(slot);
                let (kind, code, value) = unsafe { (read16(a), read16(a + 2), read32(a + 4)) };
                d.queue.submit(slot as u16);
                if n != 8 {
                    d.device.fail();
                    d.power.cancel();
                    return Some(InputSample::observed(
                        InputEvent::Touch {
                            phase: gen_hal::TouchPhase::Cancel,
                            x: 0,
                            y: 0,
                        },
                        crate::timer::microseconds(),
                    ));
                }
                let event = if let Some(p) = &mut d.pointer {
                    p.feed(kind, code, value)
                } else if kind == 1 {
                    if matches!(code, 88 | 116) {
                        if value <= 1
                            && let Some(button) =
                                d.power.sample(value == 1, crate::timer::milliseconds())
                        {
                            return Some(InputSample::observed(
                                InputEvent::SystemButton(button),
                                crate::timer::microseconds(),
                            ));
                        }
                        continue;
                    }
                    if gen_hal::input::keyboard::modifier(&mut d.modifiers, code, value) {
                        None
                    } else if value == 1 || value == 2 {
                        Some(InputEvent::KeyPress(KeyCode::Physical {
                            code,
                            modifiers: d.modifiers,
                        }))
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(e) = event {
                    return Some(InputSample::observed(e, crate::timer::microseconds()));
                }
            }
        }
        None
    }
}
