//! IRQ-harvested virtio keyboard and absolute pointer. Platform-owned DMA
//! queues feed a bounded typed handoff, independent of rendering latency.
use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicU32, Ordering},
};
static INPUT_SLOTS: AtomicU32 = AtomicU32::new(0);
use crate::arch::aarch64::mmio::{barrier, read32, write32};
use gen_hal::{
    InputDevice, InputEvent, InterruptController, KeyCode, TouchPhase,
    input::{AbsolutePointer, EventQueue},
};
// QEMU's event virtqueue has only 64 descriptors and drops entire reports when
// exhausted. Recycle them from the IRQ even while a software frame is drawing.
const SIZE: usize = 64;
const AVAILABLE: usize = 0x400;
const USED: usize = 0x800;
const EVENTS: usize = 0xc00;
const _: () = {
    assert!(SIZE.is_power_of_two());
    assert!(SIZE * 16 <= AVAILABLE);
    assert!(AVAILABLE + 6 + SIZE * 2 <= USED);
    assert!(USED + 6 + SIZE * 8 <= EVENTS);
    assert!(EVENTS + SIZE * 8 <= 4096);
};
pub struct InputHub<
    const MMIO: usize,
    const DMA: usize,
    const WIDTH: u32,
    const HEIGHT: u32,
    const IRQ_BASE: u32,
> {
    next: usize,
}
struct State {
    devices: [Option<Device>; 2],
    events: EventQueue<256>,
    initialized: bool,
}
struct Shared(UnsafeCell<State>);
// SAFETY: CPU0 only. Every access masks IRQs and scheduler preemption; neither
// a Device reference nor the queue can escape with_state. No UI runs here.
unsafe impl Sync for Shared {}
static STATE: Shared = Shared(UnsafeCell::new(State {
    devices: [None, None],
    events: EventQueue::new(),
    initialized: false,
}));
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let _guard = crate::scheduler::InterruptGuard::new();
    // SAFETY: the guard excludes both interrupt harvesting and the sole reader.
    f(unsafe { &mut *STATE.0.get() })
}
struct Device {
    power: gen_hal::input::PowerButton,
    modifiers: u8,
    base: usize,
    dma: usize,
    used: u16,
    available: u16,
    failed: bool,
    irq_enabled: bool,
    pointer: Option<AbsolutePointer>,
}
fn read16(address: usize) -> u16 {
    // SAFETY: callers use aligned registers/buffers in declared platform windows.
    unsafe { core::ptr::read_volatile(address as *const u16) }
}
fn write16(address: usize, value: u16) {
    // SAFETY: aligned, exclusively owned descriptor or queue field.
    unsafe {
        core::ptr::write_volatile(address as *mut u16, value);
    }
}
fn axis(base: usize, axis: u8) -> Option<(i32, i32)> {
    // SAFETY: verified virtio-input MMIO; config writes are limited to selector
    // and subselector. Size and generation are checked before accepting values.
    unsafe {
        core::ptr::write_volatile((base + 0x100) as *mut u8, 0x12);
        core::ptr::write_volatile((base + 0x101) as *mut u8, axis);
        barrier();
        let generation = read32(base + 0xfc);
        if core::ptr::read_volatile((base + 0x102) as *const u8) < 20 {
            return None;
        }
        let min = read32(base + 0x108) as i32;
        let max = read32(base + 0x10c) as i32;
        barrier();
        if read32(base + 0xfc) != generation || min >= max {
            None
        } else {
            Some((min, max))
        }
    }
}
impl<const MMIO: usize, const DMA: usize, const WIDTH: u32, const HEIGHT: u32, const IRQ_BASE: u32>
    InputDevice for InputHub<MMIO, DMA, WIDTH, HEIGHT, IRQ_BASE>
{
    unsafe fn init() -> Result<Self, &'static str> {
        with_state(|state| {
            if state.initialized {
                return Err("input already initialized");
            }
            state.initialized = true;
            let mut count = 0;
            for slot in 0..32 {
                let base = MMIO + slot * 0x200;
                // SAFETY: platform maps the complete virtio transport window.
                let found = unsafe {
                    read32(base) == 0x74726976 && read32(base + 4) == 2 && read32(base + 8) == 18
                };
                if !found {
                    continue;
                }
                let pointer = match (axis(base, 0), axis(base, 1)) {
                    (Some(x), Some(y)) => Some(
                        AbsolutePointer::new(x, y, (WIDTH, HEIGHT))
                            .ok_or("invalid pointer axes")?,
                    ),
                    (None, None) => None,
                    _ => return Err("incomplete absolute pointer configuration"),
                };
                state.devices[count] = Some(Device::init(base, DMA + count * 4096, pointer)?);
                INPUT_SLOTS.fetch_or(1 << ((base - MMIO) / 0x200), Ordering::Release);
                count += 1;
                if count == 2 {
                    break;
                }
            }
            if count == 0 {
                Err("virtio input absent")
            } else {
                Ok(Self { next: 0 })
            }
        })
    }
    fn enable_interrupts<C: InterruptController>(&mut self) -> Result<(), &'static str> {
        with_state(|state| {
            for device in state.devices.iter_mut().flatten() {
                let slot = (device.base - MMIO) / 0x200;
                let irq = IRQ_BASE
                    .checked_add(slot as u32)
                    .ok_or("input IRQ overflow")?;
                C::enable_spi(irq, true)?;
                // Stop suppressing completion interrupts; each input report can now
                // wake the supervisor instead of waiting for the next timer frame.
                write16(device.dma + AVAILABLE, 0);
                device.irq_enabled = true;
            }
            barrier();
            Ok(())
        })
    }
    fn interrupt(irq: u32) -> bool {
        let Some(slot) = irq.checked_sub(IRQ_BASE).filter(|slot| *slot < 32) else {
            return false;
        };
        if INPUT_SLOTS.load(Ordering::Acquire) & (1 << slot) == 0 {
            return false;
        }
        let base = MMIO + slot as usize * 0x200;
        with_state(|state| {
            let Some(device) = state.devices.iter_mut().flatten().find(|d| d.base == base) else {
                return false;
            };
            if !device.acknowledge() {
                return false;
            }
            device.drain(&mut state.events);
            true
        })
    }
    fn poll(&mut self) -> Option<InputEvent> {
        self.poll_sample().map(|sample| sample.event)
    }
    fn poll_sample(&mut self) -> Option<gen_hal::InputSample> {
        with_state(|state| {
            if let Some(event) = state.events.pop_sample() {
                return Some(event);
            }
            // Also works before SPI enablement, or for a completion already pending
            // when an IRQ was acknowledged. The same guarded owner handles both.
            for _ in 0..2 {
                let index = self.next;
                self.next = (self.next + 1) % 2;
                if let Some(device) = &mut state.devices[index] {
                    // Once IRQ delivery is enabled, only its handler touches
                    // the interrupt-status register. Poll DMA to cover reports
                    // already pending at enable/ack time, without a synchronous
                    // MMIO exit under the input ownership guard every UI tick.
                    if !device.irq_enabled {
                        device.acknowledge();
                    }
                    device.drain(&mut state.events);
                    if let Some(button) = device.power.poll(crate::timer::milliseconds()) {
                        state.events.push_at(
                            InputEvent::SystemButton(button),
                            crate::timer::microseconds(),
                        );
                    }
                }
            }
            state.events.pop_sample()
        })
    }
}
impl Device {
    fn init(
        base: usize,
        dma: usize,
        pointer: Option<AbsolutePointer>,
    ) -> Result<Self, &'static str> {
        let descriptors = dma;
        let available = dma + AVAILABLE;
        let used = dma + USED;
        let events = dma + EVENTS;
        // SAFETY: each device receives a different private NC page, aligned and
        // checked by the board contract. No stack or application pointer is used.
        unsafe {
            write32(base + 0x70, 0);
            barrier();
            if read32(base + 0x70) != 0 {
                return Err("input reset failed");
            }
            write32(base + 0x70, 1);
            write32(base + 0x70, 3);
            write32(base + 0x14, 1);
            if read32(base + 0x10) & 1 == 0 {
                write32(base + 0x70, 0x80);
                return Err("virtio VERSION_1 required");
            }
            write32(base + 0x24, 0);
            write32(base + 0x20, 0);
            write32(base + 0x24, 1);
            write32(base + 0x20, 1);
            write32(base + 0x70, 11);
            if read32(base + 0x70) & 8 == 0 {
                write32(base + 0x70, 0x80);
                return Err("input features refused");
            }
            write32(base + 0x30, 0);
            if read32(base + 0x34) < SIZE as u32 {
                write32(base + 0x70, 0x80);
                return Err("input queue too small");
            }
            for offset in (0..4096).step_by(8) {
                core::ptr::write_volatile((dma + offset) as *mut u64, 0);
            }
            for index in 0..SIZE {
                let descriptor = descriptors + index * 16;
                core::ptr::write_volatile(descriptor as *mut u64, (events + index * 8) as u64);
                write32(descriptor + 8, 8);
                write16(descriptor + 12, 2);
                write16(available + 4 + index * 2, index as u16);
            }
            write16(available, 1);
            write16(available + 2, SIZE as u16);
            write32(base + 0x38, SIZE as u32);
            write32(base + 0x80, descriptors as u32);
            write32(base + 0x84, 0);
            write32(base + 0x90, available as u32);
            write32(base + 0x94, 0);
            write32(base + 0xa0, used as u32);
            write32(base + 0xa4, 0);
            barrier();
            write32(base + 0x44, 1);
            write32(base + 0x70, 15);
            write32(base + 0x50, 0);
        }
        Ok(Self {
            power: Default::default(),
            modifiers: 0,
            base,
            dma,
            used: 0,
            available: SIZE as u16,
            failed: false,
            irq_enabled: false,
            pointer,
        })
    }
    fn fail(&mut self) -> InputEvent {
        self.power.cancel();
        self.failed = true;
        // SAFETY: stop a malformed device before using further completions.
        unsafe {
            write32(self.base + 0x70, 0x80);
        }
        InputEvent::Touch {
            x: 0,
            y: 0,
            phase: TouchPhase::Cancel,
        }
    }
    fn acknowledge(&self) -> bool {
        // SAFETY: verified MMIO transport; guarded against the other owner.
        unsafe {
            let status = read32(self.base + 0x60);
            if status == 0 {
                return false;
            }
            write32(self.base + 0x64, status);
        }
        barrier();
        true
    }
    fn drain(&mut self, output: &mut EventQueue<256>) {
        if self.failed {
            return;
        }
        // The transport supplies no sensor clock: a collected batch shares
        // one timestamp. Never invent timing between coalesced reports.
        let at = crate::timer::microseconds();
        let mut emit = |event| output.push_at(event, at);
        let used = self.dma + USED;
        let available = self.dma + AVAILABLE;
        let events = self.dma + EVENTS;
        // SAFETY: validate every device-controlled length/index before accessing
        // fixed buffers, publish ownership with barriers, never trust DMA pointers.
        unsafe {
            let pending = read16(used + 2).wrapping_sub(self.used);
            if pending as usize > SIZE {
                emit(self.fail());
                return;
            }
            for _ in 0..pending {
                barrier();
                let item = used + 4 + (self.used as usize % SIZE) * 8;
                let id = read32(item) as usize;
                let length = read32(item + 4);
                if id >= SIZE || length != 8 {
                    emit(self.fail());
                    return;
                }
                let address = events + id * 8;
                let kind = read16(address);
                let code = read16(address + 2);
                let value = read32(address + 4);
                self.used = self.used.wrapping_add(1);
                write16(
                    available + 4 + (self.available as usize % SIZE) * 2,
                    id as u16,
                );
                self.available = self.available.wrapping_add(1);
                if let Some(pointer) = &mut self.pointer {
                    if let Some(event) = pointer.feed(kind, code, value) {
                        emit(event);
                    }
                } else if kind == 1 {
                    if gen_hal::input::keyboard::modifier(&mut self.modifiers, code, value) {
                        continue;
                    }
                    if matches!(code, 88 | 116) {
                        if value <= 1
                            && let Some(button) =
                                self.power.sample(value == 1, crate::timer::milliseconds())
                        {
                            emit(InputEvent::SystemButton(button));
                        }
                        continue;
                    }
                    if value == 1 || value == 2 {
                        emit(InputEvent::KeyPress(KeyCode::Physical {
                            code,
                            modifiers: self.modifiers,
                        }));
                    }
                }
            }
            if pending != 0 {
                // Publish the bounded batch once. No wait, drawing, allocation
                // or callback into application state belongs to this IRQ path.
                barrier();
                write16(available + 2, self.available);
                barrier();
                write32(self.base + 0x50, 0);
            }
        }
    }
}
