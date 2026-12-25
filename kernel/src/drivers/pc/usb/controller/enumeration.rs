//! Device enumeration and USB2 hub topology, outside input/render/IRQ work.
use super::*;
impl Controller {
    pub(super) fn root_port(&mut self, port: u8) -> Result<(), &'static str> {
        let a = self.port_address(port);
        let state = unsafe { read32(a) };
        if state & 1 == 0 {
            return Ok(());
        }
        if state & (1 << 9) == 0 {
            unsafe { write32(a, wire::port_neutral(state) | (1 << 9)) };
            delay(20_000)
        }
        delay(100_000);
        let state = unsafe { read32(a) };
        if state & 1 == 0 {
            return Err("USB attach did not debounce");
        }
        if state & 2 == 0 {
            unsafe { write32(a, wire::port_neutral(state) | (1 << 4)) };
            wait_until(1_000_000, || {
                let p = unsafe { read32(a) };
                p & (1 << 4) == 0 && p & 2 != 0
            })?;
        }
        let state = unsafe { read32(a) };
        let speed =
            Speed::from_id(((state >> 10) & 15) as u8).map_err(|_| "USB speed unavailable")?;
        unsafe { write32(a, wire::port_neutral(state) | (state & 0xfe0000)) };
        delay(10_000);
        self.enumerate(port, 0, 0, speed, 0, 0)
    }
    fn slot_context(&self, slot: usize, entries: u8) {
        let s = &self.slots[slot];
        let a = s.input + self.context_size;
        unsafe {
            write32(
                a,
                s.route
                    | (u32::from(s.speed as u8) << 20)
                    | (u32::from(s.hub) << 26)
                    | (u32::from(entries) << 27),
            );
            write32(
                a + 4,
                (u32::from(s.root) << 16) | (u32::from(s.ports) << 24),
            );
            write32(
                a + 8,
                u32::from(s.tt_slot)
                    | (u32::from(s.tt_port) << 8)
                    | (u32::from(s.think_time) << 16),
            )
        };
    }
    fn endpoint_context(
        &self,
        input: usize,
        dci: u8,
        ring: Ring,
        e: Endpoint,
        speed: Speed,
        control: bool,
    ) -> Result<(), &'static str> {
        let a = input + (usize::from(dci) + 1) * self.context_size;
        let interval = e
            .xhci_interval(speed)
            .map_err(|_| "USB endpoint interval")?;
        let kind = if control {
            4
        } else {
            e.kind + if e.input() { 4 } else { 0 }
        };
        unsafe {
            write32(a, u32::from(interval) << 16);
            write32(
                a + 4,
                (3 << 1)
                    | (u32::from(kind) << 3)
                    | (u32::from(e.burst) << 8)
                    | (u32::from(e.packet) << 16),
            )
        };
        dma::write64(a + 8, ring.address as u64 | 1);
        unsafe {
            write32(
                a + 16,
                if control { 8 } else { u32::from(e.packet) }
                    | if e.kind == 3 {
                        u32::from(e.packet) << 16
                    } else {
                        0
                    },
            )
        };
        Ok(())
    }
    fn enumerate(
        &mut self,
        root: u8,
        route: u32,
        depth: u8,
        speed: Speed,
        tt_slot: u8,
        tt_port: u8,
    ) -> Result<(), &'static str> {
        let e = self.command(
            0,
            (9 << 10) | (u32::from(self.slot_types[usize::from(root)]) << 16),
        )?;
        let slot = usize::from(e.slot());
        if slot == 0 || slot > SLOTS || self.slots[slot].id != 0 {
            return Err("xHCI slot capacity");
        }
        let input = dma::allocate(&mut self.arena, 4096, 4096)?;
        let output = dma::allocate(&mut self.arena, 4096, 4096)?;
        let control = Ring::new(&mut self.arena)?;
        let data = dma::allocate(&mut self.arena, 4096, 4096)?;
        self.slots[slot] = Slot {
            id: slot as u8,
            root,
            route,
            depth,
            speed,
            tt_slot,
            tt_port,
            input,
            output,
            control,
            data,
            ..Slot::EMPTY
        };
        dma::write64(self.dcbaa + slot * 8, output as u64);
        unsafe { write32(input + 4, 3) };
        self.slot_context(slot, 1);
        self.endpoint_context(
            input,
            1,
            control,
            Endpoint {
                packet: speed.control_packet(),
                ..Endpoint::EMPTY
            },
            speed,
            true,
        )?;
        self.command(input as u64, (11 << 10) | ((slot as u32) << 24))?;
        let mut descriptor = [0u8; 18];
        self.control(slot, 0x80, 6, 0x100, 0, &mut descriptor[..8])?;
        if descriptor[0] != 18 || descriptor[1] != 1 {
            return Err("USB device descriptor");
        }
        let packet = speed
            .packet(descriptor[7])
            .map_err(|_| "USB default endpoint packet")?;
        if packet != speed.control_packet() {
            dma::clear(input, 4096);
            unsafe {
                write32(input + 4, 2);
                write32(input + 2 * self.context_size + 4, u32::from(packet) << 16)
            };
            self.command(input as u64, (13 << 10) | ((slot as u32) << 24))?;
        }
        self.control(slot, 0x80, 6, 0x100, 0, &mut descriptor)?;
        if descriptor[17] == 0 {
            return Err("USB configuration absent");
        }
        self.slots[slot].vendor = u16::from_le_bytes([descriptor[8], descriptor[9]]);
        self.slots[slot].product = u16::from_le_bytes([descriptor[10], descriptor[11]]);
        let mut bytes = [0u8; protocol::CONFIGURATION_BYTES];
        self.control(slot, 0x80, 6, 0x200, 0, &mut bytes[..9])?;
        if bytes[0] != 9 || bytes[1] != 2 {
            return Err("USB configuration header");
        }
        let length = usize::from(u16::from_le_bytes([bytes[2], bytes[3]]));
        if !(9..=bytes.len()).contains(&length) {
            return Err("USB configuration length");
        }
        self.control(slot, 0x80, 6, 0x200, 0, &mut bytes[..length])?;
        let config = protocol::configuration(&bytes[..length], speed)
            .map_err(|_| "USB configuration not admitted")?;
        if config.count == 0 {
            return Err("USB class unavailable (only boot HID/BOT/USB2 hubs)");
        }
        dma::clear(input, 4096);
        let mut flags = 1u32;
        let mut highest = 1u8;
        for iface in &config.interfaces[..config.count] {
            if iface.class == Class::Hub {
                if speed == Speed::Super {
                    return Err("USB3 hub unavailable");
                }
                let hub = self.read_hub(slot)?;
                self.slots[slot].hub = true;
                self.slots[slot].ports = hub.ports;
                self.slots[slot].think_time = hub.think_time;
            }
            for descriptor in &iface.endpoints[..iface.count] {
                let count = self.slots[slot].pipe_count;
                if count == EP_CAPACITY || flags & (1 << descriptor.dci()) != 0 {
                    return Err("USB endpoint capacity/collision");
                }
                let ring = Ring::new(&mut self.arena)?;
                let data = dma::allocate(&mut self.arena, protocol::TRANSFER_BYTES, 65536)?;
                self.endpoint_context(input, descriptor.dci(), ring, *descriptor, speed, false)?;
                self.slots[slot].pipes[count] = Pipe {
                    descriptor: *descriptor,
                    ring,
                    data,
                    class: iface.class,
                    ..Pipe::EMPTY
                };
                self.slots[slot].pipe_count += 1;
                flags |= 1 << descriptor.dci();
                highest = highest.max(descriptor.dci());
            }
        }
        self.slot_context(slot, highest);
        unsafe { write32(input + 4, flags) };
        self.command(input as u64, (12 << 10) | ((slot as u32) << 24))?;
        self.control(slot, 0, 9, u16::from(config.value), 0, &mut [])?;
        for iface in &config.interfaces[..config.count] {
            match iface.class {
                Class::Keyboard | Class::Mouse => {
                    self.control(slot, 0x21, 11, 0, u16::from(iface.number), &mut [])?;
                    if iface.class == Class::Keyboard {
                        self.control(slot, 0x21, 10, 0, u16::from(iface.number), &mut [])?;
                        self.keyboard = true
                    } else {
                        self.mouse = true
                    }
                }
                Class::Storage => {
                    let input = self.slots[slot].pipes[..self.slots[slot].pipe_count]
                        .iter()
                        .position(|p| p.class == Class::Storage && p.descriptor.input())
                        .ok_or("USB BOT IN absent")?;
                    let output = self.slots[slot].pipes[..self.slots[slot].pipe_count]
                        .iter()
                        .position(|p| p.class == Class::Storage && !p.descriptor.input())
                        .ok_or("USB BOT OUT absent")?;
                    if self.slots[slot].storage.is_some() {
                        return Err("USB multiple storage interfaces unavailable");
                    }
                    self.slots[slot].storage = Some(Storage {
                        input,
                        output,
                        tag: 0,
                        sectors: 0,
                        claimed: false,
                        claim_generation: 0,
                        online: true,
                    });
                    self.storage_init(slot)?;
                }
                _ => {}
            }
        }
        if self.slots[slot].hub {
            self.hub_children(slot)?
        }
        for i in 0..self.slots[slot].pipe_count {
            if self.slots[slot].pipes[i].class != Class::Storage {
                self.arm_input(slot, i)?
            }
        }
        let _ = writeln!(
            crate::console::Console,
            "USB slot {slot}: root={root} route={route:x} speed={} vid={:04x} pid={:04x}",
            speed as u8,
            self.slots[slot].vendor,
            self.slots[slot].product
        );
        Ok(())
    }
    fn hub_children(&mut self, slot: usize) -> Result<(), &'static str> {
        let parent = self.slots[slot];
        if parent.depth >= 5 {
            return Err("USB hub depth limit");
        }
        let hub = self.read_hub(slot)?;
        for port in 1..=hub.ports {
            self.control(slot, 0x23, 3, 8, u16::from(port), &mut [])?;
        }
        delay(u64::from(hub.power_delay_ms.max(100)) * 1000);
        for port in 1..=hub.ports {
            let mut state = [0; 4];
            self.control(slot, 0xa3, 0, 0, u16::from(port), &mut state)?;
            let status = u16::from_le_bytes([state[0], state[1]]);
            if status & 1 != 0 {
                delay(100_000);
                self.control(slot, 0x23, 3, 4, u16::from(port), &mut [])?;
                let start = crate::timer::microseconds();
                loop {
                    self.control(slot, 0xa3, 0, 0, u16::from(port), &mut state)?;
                    let status = u16::from_le_bytes([state[0], state[1]]);
                    if status & 2 != 0 && status & 16 == 0 {
                        break;
                    }
                    if crate::timer::microseconds().saturating_sub(start) > 1_000_000 {
                        return Err("USB hub port reset timeout");
                    }
                    delay(10_000)
                }
                let status = u16::from_le_bytes([state[0], state[1]]);
                let speed = if status & (1 << 10) != 0 {
                    Speed::High
                } else if status & (1 << 9) != 0 {
                    Speed::Low
                } else {
                    Speed::Full
                };
                let route = protocol::route(parent.route, parent.depth, port)
                    .map_err(|_| "USB route bounds")?;
                let (tt_slot, tt_port) = if matches!(speed, Speed::Full | Speed::Low) {
                    if parent.speed == Speed::High {
                        (slot as u8, port)
                    } else {
                        (parent.tt_slot, parent.tt_port)
                    }
                } else {
                    (0, 0)
                };
                delay(10_000);
                self.enumerate(
                    parent.root,
                    route,
                    parent.depth + 1,
                    speed,
                    tt_slot,
                    tt_port,
                )?;
            }
            // Clear all five USB2 port change selectors after observing status.
            for feature in 16..=20 {
                if u16::from_le_bytes([state[2], state[3]]) & (1 << (feature - 16)) != 0 {
                    self.control(slot, 0x23, 1, feature, u16::from(port), &mut [])?;
                }
            }
        }
        Ok(())
    }
    fn read_hub(&mut self, slot: usize) -> Result<protocol::Hub, &'static str> {
        let mut descriptor = [0u8; 64];
        self.control(slot, 0xa0, 6, 0x2900, 0, &mut descriptor[..7])?;
        let length = usize::from(descriptor[0]);
        if !(9..=64).contains(&length) {
            return Err("USB hub descriptor length");
        }
        self.control(slot, 0xa0, 6, 0x2900, 0, &mut descriptor[..length])?;
        protocol::hub(&descriptor[..length]).map_err(|_| "USB hub descriptor")
    }
}
