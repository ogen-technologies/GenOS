//! Single xHCI owner. Register semantics follow Intel xHCI1.2 (May2019), not a
//! controller-specific address table. No UEFI services survive in this driver.
mod enumeration;
mod transfer;
use super::{
    HostPolicy,
    dma::{self, Ring},
    protocol::{self, Class, Endpoint, Keyboard, Speed},
    wire::{self, Arena, Cursor, SLOTS, TRBS, Trb},
};
use crate::{
    arch::cpu::mmio::*,
    drivers::pc::pci::{self, Function},
};
use core::{
    fmt::Write,
    sync::atomic::{AtomicU32, AtomicUsize, Ordering},
};
use gen_hal::{InputEvent, InputSample, KeyCode, TouchPhase};
static IRQ_VECTOR: AtomicU32 = AtomicU32::new(u32::MAX);
pub fn irq_vector() -> Option<u8> {
    let vector = IRQ_VECTOR.load(Ordering::Acquire);
    (32..=254).contains(&vector).then_some(vector as u8)
}
static IRQ_OP: AtomicUsize = AtomicUsize::new(0);
static IRQ_RT: AtomicUsize = AtomicUsize::new(0);
pub fn interrupt(vector: u32) -> bool {
    if vector != IRQ_VECTOR.load(Ordering::Acquire) {
        return false;
    }
    let op = IRQ_OP.load(Ordering::Acquire);
    let rt = IRQ_RT.load(Ordering::Acquire);
    if op == 0 || rt == 0 {
        return false;
    }
    // No ring traversal or mutable controller borrow in the interrupt handler.
    unsafe {
        write32(op + 4, 1 << 3);
        write32(rt + 0x20, 3)
    };
    true
}
const EP_CAPACITY: usize = 3;
const INPUT_CAPACITY: usize = 32;
const COMMAND_TIMEOUT: u64 = 1_000_000;
const TRANSFER_TIMEOUT: u64 = 2_000_000;
#[derive(Clone, Copy)]
pub(super) struct Pipe {
    pub descriptor: Endpoint,
    pub ring: Ring,
    pub data: usize,
    pub class: Class,
    pub pending: usize,
    pub requested: usize,
    pub completion: Option<Trb>,
    pub keyboard: Keyboard,
}
impl Pipe {
    const EMPTY: Self = Self {
        descriptor: Endpoint::EMPTY,
        ring: Ring::EMPTY,
        data: 0,
        class: Class::None,
        pending: 0,
        requested: 0,
        completion: None,
        keyboard: Keyboard::new(),
    };
}
#[derive(Clone, Copy)]
pub(super) struct Storage {
    pub input: usize,
    pub output: usize,
    pub tag: u32,
    pub sectors: u64,
    pub claimed: bool,
    pub claim_generation: u32,
    pub online: bool,
}
#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub id: u8,
    pub root: u8,
    pub route: u32,
    pub depth: u8,
    pub speed: Speed,
    pub tt_slot: u8,
    pub tt_port: u8,
    pub input: usize,
    pub output: usize,
    pub control: Ring,
    pub data: usize,
    pub control_pending: usize,
    pub control_event: Option<Trb>,
    pub control_data: usize,
    pub control_length: usize,
    pub control_data_event: Option<Trb>,
    pub pipes: [Pipe; EP_CAPACITY],
    pub pipe_count: usize,
    pub storage: Option<Storage>,
    pub vendor: u16,
    pub product: u16,
    pub hub: bool,
    pub ports: u8,
    pub think_time: u8,
}
impl Slot {
    const EMPTY: Self = Self {
        id: 0,
        root: 0,
        route: 0,
        depth: 0,
        speed: Speed::Full,
        tt_slot: 0,
        tt_port: 0,
        input: 0,
        output: 0,
        control: Ring::EMPTY,
        data: 0,
        control_pending: 0,
        control_event: None,
        control_data: 0,
        control_length: 0,
        control_data_event: None,
        pipes: [Pipe::EMPTY; EP_CAPACITY],
        pipe_count: 0,
        storage: None,
        vendor: 0,
        product: 0,
        hub: false,
        ports: 0,
        think_time: 0,
    };
}
pub(super) struct Controller {
    host: HostPolicy,
    function: Function,
    pub op: usize,
    pub runtime: usize,
    doorbells: usize,
    context_size: usize,
    arena: Arena,
    dcbaa: usize,
    commands: Ring,
    event_ring: usize,
    event_cursor: Cursor,
    command_pending: usize,
    command_event: Option<Trb>,
    ports: u8,
    slot_types: [u8; 33],
    pub slots: [Slot; SLOTS + 1],
    pub online: bool,
    enumerating: bool,
    input: [Option<InputSample>; INPUT_CAPACITY],
    input_read: usize,
    input_len: usize,
    pointer_x: i32,
    pointer_y: i32,
    pointer_down: bool,
    width: i32,
    height: i32,
    pub keyboard: bool,
    pub mouse: bool,
    pub quarantined: bool,
}
impl Drop for Controller {
    fn drop(&mut self) {
        self.retire();
    }
}
fn wait_until(timeout: u64, mut predicate: impl FnMut() -> bool) -> Result<(), &'static str> {
    let start = crate::timer::microseconds();
    loop {
        if predicate() {
            return Ok(());
        }
        if crate::timer::microseconds().saturating_sub(start) >= timeout {
            return Err("xHCI deadline");
        };
        core::hint::spin_loop()
    }
}
fn delay(us: u64) {
    let start = crate::timer::microseconds();
    while crate::timer::microseconds().saturating_sub(start) < us {
        core::hint::spin_loop()
    }
}
impl Controller {
    pub fn matches(&self, host: HostPolicy, width: u32, height: u32) -> bool {
        self.online
            && self.host == host
            && self.width as u32 == width
            && self.height as u32 == height
    }
    pub fn init(host: HostPolicy, width: u32, height: u32) -> Result<Self, &'static str> {
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err("USB pointer geometry");
        }
        let function = pci::find(|f| {
            f.class == 0x0c0330
                && f.bus == host.bus
                && f.slot == host.slot
                && f.function == host.function
                && f.vendor == host.vendor
                && f.device == host.device
        })?;
        function.command(2, 4); // memory decode, no new DMA until queues are owned.
        let base = function.map(0, 0, 32)?;
        let cap = unsafe { read32(base) };
        let length = (cap & 255) as usize;
        let version = cap >> 16;
        let hcs = unsafe { read32(base + 4) };
        let hcs2 = unsafe { read32(base + 8) };
        let hcc = unsafe { read32(base + 0x10) };
        let ports = (hcs >> 24) as u8;
        let max_slots = (hcs & 255).min(SLOTS as u32);
        if !(0x100..=0x120).contains(&version)
            || length < 32
            || ports == 0
            || ports > 32
            || max_slots == 0
        {
            return Err("unsupported xHCI capabilities");
        }
        let op = base + length;
        function.map(0, length as u32, 0x400 + u32::from(ports) * 16)?;
        let doorbell_offset = unsafe { read32(base + 0x14) } & !3;
        let runtime_offset = unsafe { read32(base + 0x18) } & !31;
        let doorbells = function.map(0, doorbell_offset, (max_slots + 1) * 4)?;
        let runtime = function.map(0, runtime_offset, 0x40)?;
        let mut slot_types = [0; 33];
        let mut extended = ((hcc >> 16) as usize) * 4;
        let mut visited = [0usize; 64];
        let mut count = 0;
        while extended != 0 {
            if count == 64
                || !(32..=0x3fff0).contains(&extended)
                || visited[..count].contains(&extended)
            {
                return Err("xHCI extended capabilities cycle/bounds");
            }
            visited[count] = extended;
            count += 1;
            let a = function.map(0, extended as u32, 16)?;
            let header = unsafe { read32(a) };
            match header & 255 {
                1 => {
                    unsafe { write32(a, header | (1 << 24)) };
                    wait_until(1_000_000, || unsafe { read32(a) } & (1 << 16) == 0)?;
                    // USBLEGSUP ownership, then disable/clear legacy SMI sources.
                    unsafe { write32(a + 4, 0xe0000000) };
                }
                2 => {
                    let p = unsafe { read32(a + 8) };
                    let first = (p & 255) as usize;
                    let n = ((p >> 8) & 255) as usize;
                    let major = header >> 24;
                    if first == 0 || first + n > usize::from(ports) + 1 || !matches!(major, 2 | 3) {
                        return Err("xHCI protocol port range");
                    }
                    // Custom PSI encodings are not guessed; native qualification
                    // must add explicit, tested speed translations for those.
                    if p >> 28 != 0 {
                        return Err("xHCI custom speed identifiers unavailable");
                    }
                    let slot_type = (unsafe { read32(a + 12) } & 31) as u8;
                    slot_types[first..first + n].fill(slot_type);
                }
                _ => {}
            }
            let next = ((header >> 8) & 255) as usize;
            extended = if next == 0 {
                0
            } else {
                extended
                    .checked_add(next * 4)
                    .ok_or("xHCI capability overflow")?
            };
        }
        wait_until(1_000_000, || unsafe { read32(op + 4) } & (1 << 11) == 0)?;
        unsafe { write32(op, 0) };
        wait_until(1_000_000, || unsafe { read32(op + 4) } & 1 != 0)?;
        unsafe { write32(op, 2) };
        wait_until(
            1_000_000,
            || unsafe { read32(op) } & 2 == 0 && unsafe { read32(op + 4) } & (1 << 11) == 0,
        )?;
        if unsafe { read32(op + 8) } & 1 == 0 {
            return Err("xHCI 4K DMA pages unavailable");
        }
        if hcc & 1 == 0 && host.dma.end().is_none_or(|end| end > 0x1_0000_0000) {
            return Err("xHCI 32bit DMA range exceeded");
        }
        dma::bind(host.dma)?;
        let mut arena =
            Arena::new(host.dma.start, host.dma.size).ok_or("USB DMA region invalid")?;
        let dcbaa = dma::allocate(&mut arena, 4096, 4096)?;
        let scratchpads = wire::scratchpads(hcs2);
        if scratchpads > 1023 {
            return Err("xHCI scratchpad bound");
        }
        if scratchpads != 0 {
            let array = dma::allocate(&mut arena, 8192, 4096)?;
            for i in 0..scratchpads {
                let page = dma::allocate(&mut arena, 4096, 4096)?;
                dma::write64(array + i * 8, page as u64)
            }
            dma::write64(dcbaa, array as u64);
        }
        let commands = Ring::new(&mut arena)?;
        let event_ring = dma::allocate(&mut arena, 4096, 4096)?;
        let erst = dma::allocate(&mut arena, 4096, 4096)?;
        dma::write64(erst, event_ring as u64);
        unsafe { write32(erst + 8, TRBS as u32) };
        IRQ_OP.store(op, Ordering::Release);
        IRQ_RT.store(runtime, Ordering::Release);
        IRQ_VECTOR.store(u32::from(host.vector), Ordering::Release);
        function.enable_message_interrupt(host.vector)?;
        // ERSTBA activation may immediately fetch its descriptor, even with
        // Run/Stop=0. All DMA pages are now exclusively owned and populated;
        // enable PCI DMA before publishing any ring activation register.
        barrier();
        function.command(6, 0);
        dma::write64(op + 0x30, dcbaa as u64);
        dma::write64(op + 0x18, commands.address as u64 | 1);
        unsafe {
            write32(op + 0x38, max_slots);
            write32(runtime + 0x24, 4000);
            write32(runtime + 0x28, 1)
        };
        dma::write64(runtime + 0x38, event_ring as u64);
        dma::write64(runtime + 0x30, erst as u64);
        unsafe {
            write32(runtime + 0x20, 3);
            write32(op + 4, 0x1c)
        };
        barrier();
        unsafe { write32(op, 1 | 4) };
        if let Err(e) = wait_until(1_000_000, || unsafe { read32(op + 4) } & 1 == 0) {
            function.command(0, 4);
            return Err(e);
        }
        let mut out = Self {
            host,
            function,
            op,
            runtime,
            doorbells,
            context_size: if hcc & 4 != 0 { 64 } else { 32 },
            arena,
            dcbaa,
            commands,
            event_ring,
            event_cursor: Cursor::new(),
            command_pending: 0,
            command_event: None,
            ports,
            slot_types,
            slots: [Slot::EMPTY; SLOTS + 1],
            online: true,
            enumerating: true,
            input: [None; INPUT_CAPACITY],
            input_read: 0,
            input_len: 0,
            pointer_x: (width / 2) as i32,
            pointer_y: (height / 2) as i32,
            pointer_down: false,
            width: width as i32,
            height: height as i32,
            keyboard: false,
            mouse: false,
            quarantined: false,
        };
        for port in 1..=ports {
            if let Err(e) = out.root_port(port) {
                let _ = writeln!(crate::console::Console, "USB port {port}: {e}");
                if !out.online {
                    return Err(e);
                }
            }
        }
        // Consume enumeration change events before making any mounted volume
        // or held input visible. No hotplug branch reuses this DMA reservation.
        out.harvest()?;
        out.enumerating = false;
        out.keyboard = out.slots.iter().any(|s| {
            s.pipes[..s.pipe_count]
                .iter()
                .any(|p| p.pending != 0 && p.class == Class::Keyboard)
        });
        out.mouse = out.slots.iter().any(|s| {
            s.pipes[..s.pipe_count]
                .iter()
                .any(|p| p.pending != 0 && p.class == Class::Mouse)
        });
        let _ = writeln!(
            crate::console::Console,
            "USB xHCI: slots={} keyboard={} mouse={}",
            out.slots.iter().filter(|s| s.id != 0).count(),
            out.keyboard,
            out.mouse
        );
        Ok(out)
    }
    fn port_address(&self, port: u8) -> usize {
        self.op + 0x400 + usize::from(port - 1) * 16
    }
    fn command(&mut self, parameter: u64, control: u32) -> Result<Trb, &'static str> {
        if !self.online || self.command_pending != 0 {
            return Err("xHCI command owner unavailable");
        }
        self.command_event = None;
        self.command_pending = self.commands.push(Trb::new(parameter, 0, control));
        unsafe { write32(self.doorbells, 0) };
        let start = crate::timer::microseconds();
        loop {
            self.harvest()?;
            if let Some(e) = self.command_event.take() {
                self.command_pending = 0;
                if e.completion() != 1 {
                    return Err("xHCI command rejected");
                }
                return Ok(e);
            }
            if crate::timer::microseconds().saturating_sub(start) >= COMMAND_TIMEOUT {
                self.fail();
                return Err("xHCI command timeout; DMA quarantined");
            }
            core::hint::spin_loop();
        }
    }
    pub fn fail(&mut self) {
        if self.online {
            self.online = false;
            self.quarantined = true;
            super::INPUT_CAPABILITIES.store(0, Ordering::Release);
            // Stop new DMA immediately. Do not free/clear any DMA-owned pages
            // until the halt observation; uncertain in-flight PCI writes remain
            // confined to the permanently reserved, never-reused arena.
            self.function.command(0, 4);
            unsafe {
                write32(self.runtime + 0x20, 1);
                write32(self.op, 0)
            };
            self.input.fill(None);
            self.input_read = 0;
            self.input_len = 0;
            for slot in &mut self.slots {
                for pipe in &mut slot.pipes[..slot.pipe_count] {
                    pipe.keyboard = Keyboard::new()
                }
            }
            self.cancel_pointer();
            for s in &mut self.slots {
                if let Some(st) = &mut s.storage {
                    st.online = false
                }
            }
        }
    }
    pub fn retire(&mut self) -> bool {
        self.fail();
        let stopped = wait_until(100_000, || unsafe { read32(self.op + 4) } & 1 != 0).is_ok();
        // Only payloads are erased after proven DMA retirement. No restart or
        // allocator reset on this controller epoch, even after a successful halt.
        if stopped {
            for s in &self.slots {
                if s.id != 0 {
                    dma::clear(s.data, 4096);
                    dma::clear(s.input, 4096);
                    dma::clear(s.output, 4096);
                    for p in &s.pipes[..s.pipe_count] {
                        dma::clear(p.data, protocol::TRANSFER_BYTES)
                    }
                }
            }
        }
        stopped
    }
    pub fn harvest(&mut self) -> Result<(), &'static str> {
        if !self.online {
            return Err("USB controller offline");
        }
        if unsafe { read32(self.op + 4) } & ((1 << 2) | (1 << 12)) != 0 {
            self.fail();
            return Err("xHCI host controller error");
        }
        for _ in 0..TRBS {
            let e = dma::read_trb(self.event_ring + self.event_cursor.next * 16);
            if e.control & 1 != u32::from(self.event_cursor.cycle) {
                break;
            }
            self.event_cursor.consumer_advance();
            match e.kind() {
                33 => {
                    if self.command_pending == 0
                        || e.parameter as usize != self.command_pending
                        || self.command_event.is_some()
                    {
                        self.fail();
                        return Err("xHCI unexpected command completion");
                    }
                    self.command_event = Some(e);
                }
                32 => self.transfer_event(e)?,
                34 => {
                    let port = ((e.parameter >> 24) & 255) as u8;
                    if port == 0 || port > self.ports {
                        self.fail();
                        return Err("xHCI invalid port event");
                    }
                    let a = self.port_address(port);
                    let state = unsafe { read32(a) };
                    unsafe { write32(a, wire::port_neutral(state) | (state & 0xfe0000)) };
                    if !self.enumerating
                        && state & 1 == 0
                        && self.slots.iter().any(|s| s.id != 0 && s.root == port)
                    {
                        self.fail();
                        return Err("USB root disconnected; DMA quarantined");
                    }
                }
                37 => {
                    self.fail();
                    return Err("xHCI event ring failure");
                }
                _ => {}
            }
            dma::write64(
                self.runtime + 0x38,
                (self.event_ring + self.event_cursor.next * 16) as u64 | 8,
            );
        }
        Ok(())
    }
}
